//! A layer's picture lit sixteen pixels side by side: what `light_at` and `shadow_at`
//! give each point, over again, but
//!
//! - only where the picture holds anything (`stretches`);
//! - without the layers that can throw no shadow there. Where one's shadow can fall on
//!   a plane is a figure with straight sides: the four edges of its map as the light
//!   throws them, and the line where the plane comes out in front of it. Seen in the
//!   picture straight lines stay straight, so a row of pixels meets the figure from one
//!   column to one other (`Cast::reach`);
//! - with what is the same at every point out of all shadows worked out once.
//!
//! Every number is what a point by itself is given, but for where on the plane it lies:
//! that is divided once, not twice (a last bit of 53, of which 24 are kept).

use super::*;
use crate::stretches::{self, LOT};

type Lanes = [f32; LOT];
/// Every bit of a lane's set where it is so, or none.
type On = [u32; LOT];

#[derive(Clone, Copy)]
struct Many {
    x: Lanes,
    y: Lanes,
    z: Lanes,
}

#[inline(always)]
fn lanes(of: impl Fn(usize) -> f32) -> Lanes {
    let mut out = [0.0; LOT];
    for (k, out) in out.iter_mut().enumerate() {
        *out = of(k);
    }
    out
}

#[inline(always)]
fn where_so(of: impl Fn(usize) -> bool) -> On {
    let mut out = [0; LOT];
    for (k, out) in out.iter_mut().enumerate() {
        *out = u32::from(of(k)).wrapping_neg();
    }
    out
}

#[inline(always)]
fn both(a: &On, b: &On) -> On {
    let mut out = [0; LOT];
    for (k, out) in out.iter_mut().enumerate() {
        *out = a[k] & b[k];
    }
    out
}

#[inline(always)]
fn any(on: &On) -> bool {
    on.iter().fold(0, |all, on| all | on) != 0
}

/// `a` where every bit of `on` is set, `b` where none is.
#[inline(always)]
fn pick(on: u32, a: f32, b: f32) -> f32 {
    f32::from_bits(a.to_bits() & on | b.to_bits() & !on)
}

impl Many {
    #[inline(always)]
    fn all(v: V3) -> Many {
        Many { x: [v.x; LOT], y: [v.y; LOT], z: [v.z; LOT] }
    }
    #[inline(always)]
    fn of(of: impl Fn(usize) -> V3) -> Many {
        let mut out = Many::all(V3::new(0.0, 0.0, 0.0));
        for k in 0..LOT {
            let v = of(k);
            (out.x[k], out.y[k], out.z[k]) = (v.x, v.y, v.z);
        }
        out
    }
    #[inline(always)]
    fn at(&self, k: usize) -> V3 {
        V3::new(self.x[k], self.y[k], self.z[k])
    }
    #[inline(always)]
    fn length(&self) -> Lanes {
        lanes(|k| long(self.at(k)))
    }
    /// So much of `v` more, where it is wanted.
    #[inline(always)]
    fn gain(&mut self, on: &On, v: impl Fn(usize) -> V3) {
        for k in 0..LOT {
            let v = v(k);
            self.x[k] += pick(on[k], v.x, 0.0);
            self.y[k] += pick(on[k], v.y, 0.0);
            self.z[k] += pick(on[k], v.z, 0.0);
        }
    }
}

/// hypot3, both ways worked out and one taken.
#[inline(always)]
fn long(v: V3) -> f32 {
    let (a, b, c) = (v.x.abs(), v.y.abs(), v.z.abs());
    let (a, b) = if b > a { (b, a) } else { (a, b) };
    let (a, c) = if c > a { (c, a) } else { (a, c) };
    let (p, q) = (b / a, c / a);
    let far = a * (1.0 + p * p + q * q).sqrt();
    let little = a * f32::EPSILON;
    if (little >= b) & (little >= c) {
        a
    } else {
        far
    }
}

/// falloff_at of so many distances.
#[inline(always)]
fn falloff(light: &Light, distance: &Lanes) -> Lanes {
    match light.falloff {
        1 => {
            let per = max2(1.0, light.reach);
            lanes(|k| {
                let x = (distance[k] - light.radius) / per;
                let left = if x >= 1.0 { 0.0 } else { 1.0 - x * x * (3.0 - 2.0 * x) };
                if distance[k] <= light.radius {
                    1.0
                } else {
                    left
                }
            })
        }
        2 => {
            let r = max2(1.0, light.radius);
            lanes(|k| {
                let left = r / distance[k];
                if distance[k] <= r {
                    1.0
                } else {
                    left * left
                }
            })
        }
        _ => [1.0; LOT],
    }
}

/// cone_at of so many directions.
#[inline(always)]
fn cone(light: &Light, cosine: &Lanes) -> Lanes {
    let wide = light.cone_inner - light.cone_outer;
    lanes(|k| {
        let x = (cosine[k] - light.cone_outer) / wide;
        let part = x * x * (3.0 - 2.0 * x);
        let part = if cosine[k] >= light.cone_inner { 1.0 } else { part };
        if cosine[k] <= light.cone_outer {
            0.0
        } else {
            part
        }
    })
}

/// read_map of so many places, those `wanted`: nothing of the others.
#[inline(always)]
fn read(map: *const u8, stride: isize, (w, h): (i32, i32), x: &Lanes, y: &Lanes, wanted: &On) -> Lanes {
    let (wide, high) = (w as f32, h as f32);
    let within = both(wanted, &where_so(|k| (x[k] > -1.0) & (y[k] > -1.0) & (x[k] < wide) & (y[k] < high)));
    if map.is_null() || !any(&within) {
        return [0.0; LOT];
    }
    let held = |v: &Lanes| lanes(|k| pick(within[k], v[k], 0.0));
    let (x, y) = (held(x), held(y));
    let whole = |v: &Lanes| -> [i32; LOT] {
        let mut out = [0; LOT];
        for (out, v) in out.iter_mut().zip(v) {
            // SAFETY: from -1 to the map's side.
            let cut = unsafe { v.to_int_unchecked::<i32>() };
            *out = cut - i32::from(cut as f32 > *v);
        }
        out
    };
    let (x0, y0) = (whole(&x), whole(&y));
    let ends = |v: &[i32; LOT]| v.iter().fold((i32::MAX, i32::MIN), |(a, b), &v| (if v < a { v } else { a }, if v > b { v } else { b }));
    let ((left, right), (top, foot)) = (ends(&x0), ends(&y0));
    // The four samples round each, a byte each.
    let mut four = [0u32; LOT];
    if left >= 0 && top >= 0 && right + 1 < w && foot + 1 < h {
        for (k, four) in four.iter_mut().enumerate() {
            // SAFETY: both of both rows are the map's.
            let (a, b) = unsafe {
                let p = map.offset(y0[k] as isize * stride + x0[k] as isize);
                ((p as *const [u8; 2]).read_unaligned(), (p.offset(stride) as *const [u8; 2]).read_unaligned())
            };
            *four = u32::from_le_bytes([a[0], a[1], b[0], b[1]]);
        }
    } else {
        for (k, four) in four.iter_mut().enumerate() {
            let at = |px: i32, py: i32| {
                if px < 0 || py < 0 || px >= w || py >= h {
                    return 0;
                }
                // SAFETY: a sample of the map.
                unsafe { *map.offset(py as isize * stride + px as isize) }
            };
            let (px, py) = (x0[k], y0[k]);
            *four = u32::from_le_bytes([at(px, py), at(px + 1, py), at(px, py + 1), at(px + 1, py + 1)]);
        }
    }
    lanes(|k| {
        let (fx, fy) = (x[k] - x0[k] as f32, y[k] - y0[k] as f32);
        let at = |shift: u32| ((four[k] >> shift) & 255) as i32 as f32 / 255.0;
        let v = (at(0) * (1.0 - fx) + at(8) * fx) * (1.0 - fy) + (at(16) * (1.0 - fx) + at(24) * fx) * fy;
        pick(within[k], v, 0.0)
    })
}

/// soft_coverage of so many places, those `wanted`.
#[inline(always)]
fn soft(maps: &[Soft], u: &Lanes, v: &Lanes, radius: &Lanes, wanted: &On) -> Lanes {
    let read = |m: &Soft, on: &On| {
        let (x, y) = (lanes(|k| (u[k] - m.left) * m.resolution - 0.5), lanes(|k| (v[k] - m.top) * m.resolution - 0.5));
        read(m.map, m.width as isize, (m.width, m.height), &x, &y, on)
    };
    // The first of them that is more blurred than it is there.
    let mut past = [maps.len() as u32; LOT];
    for (at, map) in maps.iter().enumerate().rev() {
        for k in 0..LOT {
            past[k] = if map.radius > radius[k] { at as u32 } else { past[k] };
        }
    }
    let (mut first, mut last) = (u32::MAX, 0);
    for k in 0..LOT {
        let (a, b) = (past[k] | !wanted[k], past[k] & wanted[k]);
        first = if a < first { a } else { first };
        last = if b > last { b } else { last };
    }
    let mut covered = [0.0; LOT];
    // (Most often the same two for all of them.)
    for at in first..=last {
        let here = both(wanted, &where_so(|k| past[k] == at));
        if !any(&here) {
            continue;
        }
        let part = match (at.checked_sub(1).map(|at| &maps[at as usize]), maps.get(at as usize)) {
            (None, _) => read(&maps[0], &here),
            (Some(sharp), None) => {
                let read = read(sharp, &here);
                lanes(|k| {
                    let thinner = sharp.radius / max2(radius[k], 1e-6);
                    read[k] * thinner * thinner
                })
            }
            (Some(sharp), Some(soft)) => {
                let (near, far) = (sharp.radius * sharp.radius, soft.radius * soft.radius);
                let (sharp, soft) = (read(sharp, &here), read(soft, &here));
                lanes(|k| {
                    let much = (radius[k] * radius[k] - near) / (far - near);
                    let (a, b) = (sharp[k] * (1.0 - much), soft[k] * much);
                    (if much < 1.0 { a } else { 0.0 }) + if much > 0.0 { b } else { 0.0 }
                })
            }
        };
        for k in 0..LOT {
            covered[k] = pick(here[k], part[k], covered[k]);
        }
    }
    covered
}

/// One straight side of where a shadow can fall in the picture: at a height `y` it is
/// to the right of `slope y + at` (`way` 1), to the left of it (-1), or anywhere while
/// that is above nought (0).
#[derive(Clone, Copy, Default)]
struct Side {
    way: i32,
    slope: f64,
    at: f64,
}

/// A layer that may throw a shadow on the plane, from one light.
struct Cast<'a> {
    light: usize,
    of: &'a Caster,
    /// How much of a sun's way to it goes along its normal.
    along: f32,
    /// What its maps hold of its own plane, left, top, right and bottom, a sample and
    /// more to spare.
    holds: [f32; 4],
    sides: [Side; 5],
    many: usize,
}

/// One of them, and from which column to which its shadow can fall.
#[derive(Clone, Copy)]
struct Near {
    cast: usize,
    from: f64,
    to: f64,
}

impl Cast<'_> {
    /// From which column to which its shadow can fall in the rows from `top` to `foot`:
    /// the middles of pixels, in the frame.
    #[inline(always)]
    fn reach(&self, top: f64, foot: f64) -> [f64; 2] {
        let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
        for side in &self.sides[..self.many] {
            let (a, b) = (side.slope * top + side.at, side.slope * foot + side.at);
            let (low, high) = if a < b { (a, b) } else { (b, a) };
            match side.way {
                1 => from = if low > from { low } else { from },
                -1 => to = if high < to { high } else { to },
                _ if high <= 0.0 => return [0.0, -1.0],
                _ => {}
            }
        }
        [from, to]
    }
}

/// A sum over the columns, the rows and one of a picture: a x + b y + c.
type Sum = [f64; 3];

fn sum(parts: &[(f64, &Sum)]) -> Sum {
    let mut all = [0.0; 3];
    for (much, part) in parts {
        for (all, part) in all.iter_mut().zip(*part) {
            *all += much * part;
        }
    }
    all
}

fn wide_dot(a: V3, b: V3) -> f64 {
    f64::from(a.x) * f64::from(b.x) + f64::from(a.y) * f64::from(b.y) + f64::from(a.z) * f64::from(b.z)
}

fn size(v: V3) -> f64 {
    f64::from(v.x).abs() + f64::from(v.y).abs() + f64::from(v.z).abs()
}

/// How a picture sees the plane, for the box of it that is lit: a point of the plane
/// times how far it is, and that, are sums over the picture.
struct View {
    /// The picture's own box, in the frame: left, top, right and bottom.
    corners: [[f64; 2]; 4],
    /// The point's three parts, each times `ahead`.
    point: [Sum; 3],
    ahead: Sum,
    /// No point of it is farther from the scene's middle.
    most: f64,
}

impl View {
    /// None where part of it lies behind the eye, or nearly.
    fn of(plane: &Plane, [x0, y0, x1, y1]: [f64; 4]) -> Option<View> {
        let t = &plane.to_local;
        let corners = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]];
        let mut parts = [[t[0], t[3], t[6]], [t[1], t[4], t[7]], [t[2], t[5], t[8]]];
        let at = |sum: &Sum, c: &[f64; 2]| sum[0] * c[0] + sum[1] * c[1] + sum[2];
        if at(&parts[2], &corners[0]) < 0.0 {
            parts = parts.map(|part| part.map(|v| -v));
        }
        let [across, down, ahead] = parts;
        let far = corners.map(|c| at(&ahead, &c));
        let (least, greatest) = far.iter().fold((f64::INFINITY, 0.0f64), |(a, b), v| (a.min(*v), b.max(*v)));
        // (`!` for what is no number.)
        if !(least > 1e-11 && least > greatest * 1e-6 && greatest.is_finite()) {
            return None;
        }
        let part = |of: fn(V3) -> f32| sum(&[(f64::from(of(plane.corner)), &ahead), (f64::from(of(plane.across)), &across), (f64::from(of(plane.down)), &down)]);
        let point = [part(|v| v.x), part(|v| v.y), part(|v| v.z)];
        let most = corners.iter().fold(0.0f64, |most, c| {
            let far = at(&ahead, c);
            most.max(size(plane.corner) + (at(&across, c) / far).abs() * size(plane.across) + (at(&down, c) / far).abs() * size(plane.down))
        });
        most.is_finite().then_some(View { corners, point, ahead, most })
    }

    /// The greatest that `sum` is of what the picture sees, over how far that is: at one of
    /// its corners, as of any two such sums.
    fn greatest(&self, sum: &Sum) -> f64 {
        let at = |sum: &Sum, c: &[f64; 2]| sum[0] * c[0] + sum[1] * c[1] + sum[2];
        self.corners.iter().fold(f64::NEG_INFINITY, |most, c| most.max(at(sum, c) / at(&self.ahead, c)))
    }

    /// Nowhere in it do two pixels beside one another lie farther apart on the plane than
    /// this, in the scene (`Scene::grain`).
    fn coarsest(&self, plane: &Plane) -> f64 {
        let t = &plane.to_local;
        let at = |sum: &Sum, c: &[f64; 2]| sum[0] * c[0] + sum[1] * c[1] + sum[2];
        let least = self.corners.iter().fold(f64::INFINITY, |least, c| least.min(at(&self.ahead, c)));
        let apart = |k: usize| {
            // How far a step to the side, or down, goes along one side of the plane: a sum
            // over the picture, over the square of how far it is.
            let along = |side: usize| {
                let sum = sum(&[(t[k + side], &[t[2], t[5], t[8]]), (-t[k + 2], &[t[side], t[3 + side], t[6 + side]])]);
                self.corners.iter().fold(0.0f64, |most, c| most.max(at(&sum, c).abs())) / (least * least)
            };
            along(0) * wide_dot(plane.across, plane.across).sqrt() + along(1) * wide_dot(plane.down, plane.down).sqrt()
        };
        (apart(0) * apart(3)).sqrt()
    }

    /// `v` times the point.
    fn dot(&self, v: [f64; 3]) -> Sum {
        sum(&[(v[0], &self.point[0]), (v[1], &self.point[1]), (v[2], &self.point[2])])
    }
}

/// How far a number worked out in 24 bits may be off, times its size.
const OFF: f64 = 1.0 / 16777216.0;

/// The sides of where `c`'s shadow can fall, each a sum that is above nought inside:
/// with room for all that 24 bits may be off, so nothing out of them is ever in its
/// shadow. None where that cannot be told.
fn sides_of(light: &Light, c: &Caster, seen: &View, holds: [f64; 4]) -> Option<[Sum; 5]> {
    let three = |v: V3| [f64::from(v.x), f64::from(v.y), f64::from(v.z)];
    let ahead = &seen.ahead;
    if !c.depth.is_null() {
        // A model's map, seen from its lamp.
        let (right, up, deep) = (seen.dot(three(c.right)), seen.dot(three(c.up)), seen.dot(three(c.ahead)));
        let from = |part: &Sum, way: V3| sum(&[(1.0, part), (-wide_dot(c.eye, way), ahead)]);
        let (right, up, deep) = (from(&right, c.right), from(&up, c.up), from(&deep, c.ahead));
        let (focal, middle, room) = (f64::from(c.focal), f64::from(c.middle), f64::from(c.spread) + 4.0);
        let (low, high) = (middle + room, f64::from(c.size) + room - middle);
        let under = if c.parallel != 0 { ahead } else { &deep };
        let off = 256.0 * OFF * (size(c.eye) + seen.most) * (focal.abs() + low.abs() + high.abs());
        let side = |part: &Sum, much: f64, room: f64| sum(&[(much * focal, part), (room, under), (off, ahead)]);
        return Some([
            side(&right, 1.0, low),
            side(&right, -1.0, high),
            side(&up, 1.0, low),
            side(&up, -1.0, high),
            if c.parallel != 0 { *ahead } else { sum(&[(1.0, &deep), (256.0 * OFF * (size(c.eye) + seen.most), ahead)]) },
        ]);
    }
    // The scene into the layer's own plane, as `map` takes it.
    let m = c.to_local.map(f64::from);
    let (x, y) = match c.to_local_flags {
        0 => ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]),
        1..4 => ([m[0], 0.0, 0.0, m[12]], [0.0, m[5], 0.0, m[13]]),
        4..8 => ([m[0], m[4], 0.0, m[12]], [m[1], m[5], 0.0, m[13]]),
        _ if [m[3], m[7], m[11], m[15]] == [0.0, 0.0, 0.0, 1.0] => ([m[0], m[4], m[8], m[12]], [m[1], m[5], m[9], m[13]]),
        _ => return None,
    };
    let normal = c.normal;
    let steep = wide_dot(normal, normal).sqrt();
    let (on_it, along) = (wide_dot(c.point, normal), seen.dot(three(normal)));
    // How far the point is in front of the layer, against its normal.
    let before = sum(&[(on_it, ahead), (-1.0, &along)]);
    let shades = |under: &Sum, place: &dyn Fn(&[f64; 4]) -> Sum, first: Sum, off: f64, farthest: f64| {
        let side = |row: &[f64; 4], low: f64, high: f64| {
            let size = row[0].abs() + row[1].abs() + row[2].abs();
            let off = 4.0 * (size * off + 8.0 * OFF * (size * farthest + row[3].abs()));
            let place = place(row);
            [sum(&[(1.0, &place), (off - low, under)]), sum(&[(-1.0, &place), (high + off, under)])]
        };
        let ([left, right], [top, foot]) = (side(&x, holds[0], holds[2]), side(&y, holds[1], holds[3]));
        [first, left, right, top, foot]
    };
    let dot = |row: &[f64; 4], v: [f64; 3]| row[0] * v[0] + row[1] * v[1] + row[2] * v[2];
    if light.kind == SUN {
        let ray = light.direction.negated().times(1e7);
        let to_it = wide_dot(ray, normal);
        let slant = wide_dot(ray, ray).sqrt() * steep / to_it.abs();
        let far = size(c.point) + seen.most;
        // How much of the ray's length it is to the layer: `part` over `ahead`.
        let part = sum(&[(1.0 / to_it, &before)]);
        let place = |row: &[f64; 4]| sum(&[(1.0, &seen.dot([row[0], row[1], row[2]])), (dot(row, three(ray)), &part), (row[3], ahead)]);
        let first = sum(&[(1.0, &part), (64.0 * OFF * far * steep / to_it.abs() - 5e-9, ahead)]);
        let sides = shades(ahead, &place, first, 64.0 * OFF * far * slant, seen.most + far * slant);
        return (to_it != 0.0 && slant.is_finite()).then_some(sides);
    }
    // A lamp: it lies `apart` in front of the layer, as `before` has it.
    let lamp = light.position;
    let apart = wide_dot(lamp, normal) - on_it;
    let far = size(lamp) + size(c.point) + seen.most;
    let off = 64.0 * OFF * far * steep;
    if !(apart.abs() > 1000.0 * off) {
        return None;
    }
    let sign = apart.signum();
    // From the point to the lamp along the normal, times `ahead`: above nought, times
    // `sign`, wherever the layer lies between the two.
    let under = sum(&[(sign * wide_dot(lamp, normal), ahead), (-sign, &along)]);
    let place = |row: &[f64; 4]| {
        sum(&[(sign * apart, &seen.dot([row[0], row[1], row[2]])), (sign * dot(row, three(lamp)), &before), (row[3], &under)])
    };
    let first = sum(&[(sign, &before), (off, ahead)]);
    let reach = size(lamp) + seen.most;
    Some(shades(&under, &place, first, reach * off / apart.abs() + 16.0 * OFF * reach, reach))
}

/// No softer than this is `c`'s shadow anywhere in the picture (the radius `through` has it
/// read with), with room for all that 24 bits may be off.
fn softest(light: &Light, c: &Caster, plane: &Plane, seen: &View) -> f64 {
    let (normal, ahead) = (c.normal, &seen.ahead);
    let steep = wide_dot(normal, normal).sqrt();
    let on_it = wide_dot(c.point, normal);
    let along = seen.dot([f64::from(normal.x), f64::from(normal.y), f64::from(normal.z)]);
    // How far behind the layer a point is, along the way to the light.
    let behind = if light.kind == SUN {
        let ray = light.direction.negated().times(1e7);
        let to_it = wide_dot(ray, normal);
        let part = seen.greatest(&sum(&[(on_it / to_it, ahead), (-1.0 / to_it, &along)])).max(0.0);
        (part + 64.0 * OFF * (size(c.point) + seen.most) * steep / to_it.abs()) * wide_dot(ray, ray).sqrt()
    } else {
        let lamp = light.position;
        let apart = wide_dot(lamp, normal) - on_it;
        let off = 64.0 * OFF * (size(lamp) + size(c.point) + seen.most) * steep;
        let sign = apart.signum();
        // Of the way to the lamp, no more than so much of it; and that is no longer than
        // from one of the corners.
        let before = seen.greatest(&sum(&[(sign * on_it, ahead), (-sign, &along)])).max(0.0) + off;
        let part = if apart.abs() > 1000.0 * off { before / (before + apart.abs() - off) } else { 1.0 };
        let three = [f64::from(lamp.x), f64::from(lamp.y), f64::from(lamp.z)];
        let far = seen.corners.iter().fold(0.0f64, |most, c| {
            let at = |sum: &Sum| sum[0] * c[0] + sum[1] * c[1] + sum[2];
            let apart = |k: usize| three[k] - at(&seen.point[k]) / at(ahead);
            most.max((apart(0) * apart(0) + apart(1) * apart(1) + apart(2) * apart(2)).sqrt())
        });
        part.min(1.0) * (far + 64.0 * OFF * (size(lamp) + seen.most))
    };
    let units = f64::from(c.units).abs();
    let behind = f64::from(light.softness).abs() + f64::from(light.diffusion).abs() * units * behind;
    let pixel = seen.coarsest(plane) * units;
    (behind * behind + pixel * pixel / 3.0).sqrt() * 1.001 + 1e-6
}

/// What so many points are given (`Amount`).
struct Given {
    multiply: Many,
    add: Many,
}

/// Where so many pixels see the plane, and how far apart they lie there, worked out
/// when it is asked.
struct Seen {
    /// The furthest left and the furthest right of them.
    from: f64,
    to: f64,
    at: Many,
    u: [f64; LOT],
    v: [f64; LOT],
    per: [f64; LOT],
    grain: Option<Lanes>,
}

/// The lights on one plane.
struct Scene<'a> {
    plane: &'a Plane,
    lights: &'a [Light],
    /// Those that may throw a shadow in the picture, light by light in their order.
    casts: Vec<Cast<'a>>,
    eye: V3,
    /// Its normal on the side the eye is on, where that is one side for all of it.
    facing: Option<V3>,
    shine: f32,
    gloss: f32,
    shows: Shows,
    /// Whether how far apart the pixels lie counts (`Light::exact`).
    exact: bool,
    /// What every point out of all shadows is given, where that is one thing.
    even: Option<Amount>,
}

impl<'a> Scene<'a> {
    /// `within`: the picture's box in the frame, with what is asked beyond its edges.
    #[allow(clippy::too_many_arguments)]
    fn new(lighting: &'a Lighting, plane: &'a Plane, within: [f64; 4], shine: f32, gloss: f32, own: i32, shows: Shows, exact: bool) -> Scene<'a> {
        let lights = lighting.lights();
        let seen = View::of(plane, within);
        let mut casts = Vec::new();
        for (light_at, light) in lights.iter().enumerate() {
            if light.kind == AMBIENT || light.kind == ENVIRONMENT {
                continue;
            }
            let ray = light.direction.negated().times(1e7);
            for c in light.casters() {
                let along = V3::dot(ray, c.normal);
                if c.layer == own || (c.depth.is_null() && light.kind == SUN && along.abs() < 1e-9) {
                    continue;
                }
                // (No number, where it cannot be told: then any of its maps may be read.)
                let softest = seen.as_ref().map_or(f64::NAN, |seen| softest(light, c, plane, seen));
                let holds = holds_of(c, softest);
                let mut cast = Cast { light: light_at, of: c, along, holds: holds.map(|v| v as f32), sides: Default::default(), many: 0 };
                if let Some((seen, sides)) = seen.as_ref().and_then(|seen| Some((seen, sides_of(light, c, seen, holds)?))) {
                    let mut out = false;
                    for (side, sum) in cast.sides.iter_mut().zip(&sides) {
                        let greatest = seen.corners.iter().fold(f64::NEG_INFINITY, |most, c| most.max(sum[0] * c[0] + sum[1] * c[1] + sum[2]));
                        out |= greatest <= 0.0;
                        let [a, b, c] = *sum;
                        // (One that leans less than its own rounding is level.)
                        let level = a.abs() * 1e9 < b.abs() + c.abs() * 1e-4;
                        *side = if level {
                            Side { way: 0, slope: b, at: c + a.abs() * seen.corners.iter().fold(0.0f64, |most, c| most.max(c[0].abs())) }
                        } else {
                            Side { way: if a > 0.0 { 1 } else { -1 }, slope: -b / a, at: -c / a }
                        };
                    }
                    if out {
                        continue;
                    }
                    if cast.sides.iter().all(|side| side.slope.is_finite() && side.at.is_finite()) {
                        cast.many = cast.sides.len();
                    }
                }
                casts.push(cast);
            }
        }
        // Its side the eye is on: beyond doubt, for every point of the box.
        let facing = seen.as_ref().and_then(|seen| {
            let away = wide_dot(plane.normal, lighting.eye) - wide_dot(plane.normal, plane.corner);
            let sure = away.abs() > 1e-3 && away.abs() > 1e-4 * (size(lighting.eye) + seen.most);
            sure.then(|| if away < 0.0 { plane.normal.negated() } else { plane.normal })
        });
        let mut scene = Scene { plane, lights, casts, eye: lighting.eye, facing, shine, gloss, shows, exact, even: None };
        // Out of its shadows a catcher shows nothing. Suns and light from every side
        // alone, and no highlight, are the same everywhere.
        let same = lights.iter().all(|l| l.kind == AMBIENT || (shine <= 0.0 && facing.is_some() && (l.kind == ENVIRONMENT || l.kind == SUN)));
        if shows != Shows::Lit {
            scene.even = Some(Amount::default());
        } else if same {
            let mut seen = scene.seen(&[within[0]; LOT], within[1]);
            let given = scene.light(&mut seen, &[]);
            scene.even = Some(Amount { multiply: given.multiply.at(0), add: given.add.at(0) });
        }
        scene
    }

    /// Those whose shadow can fall in the rows from `top` to `foot`, between two columns.
    #[inline(always)]
    fn near(&self, [top, foot]: [f64; 2], [left, right]: [f64; 2], into: &mut Vec<Near>) {
        into.clear();
        for (cast, of) in self.casts.iter().enumerate() {
            let [from, to] = of.reach(top, foot);
            // (A pixel to spare.)
            let (from, to) = (from - 1.0, to + 1.0);
            if from <= to && from <= right && to >= left {
                into.push(Near { cast, from, to });
            }
        }
    }

    /// Where pixels see the plane, `x` and `y` their middles in the frame.
    #[inline(always)]
    fn seen(&self, x: &[f64; LOT], y: f64) -> Seen {
        let (t, plane) = (&self.plane.to_local, self.plane);
        let (across, down, ahead) = (t[3] * y, t[4] * y, t[5] * y);
        let (mut u, mut v, mut per) = ([0.0; LOT], [0.0; LOT], [0.0; LOT]);
        for k in 0..LOT {
            let w = t[2] * x[k] + ahead + t[8];
            let safe = if w.abs() < 1e-12 { 1e-12 } else { w };
            per[k] = 1.0 / safe;
            u[k] = (t[0] * x[k] + across + t[6]) * per[k];
            v[k] = (t[1] * x[k] + down + t[7]) * per[k];
        }
        let part = |corner: f32, across: f32, down: f32| lanes(|k| corner + across * (u[k] as f32) + down * (v[k] as f32));
        let at = Many {
            x: part(plane.corner.x, plane.across.x, plane.down.x),
            y: part(plane.corner.y, plane.across.y, plane.down.y),
            z: part(plane.corner.z, plane.across.z, plane.down.z),
        };
        let (from, to) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (if x < a { x } else { a }, if x > b { x } else { b }));
        Seen { from, to, at, u, v, per, grain: None }
    }

    /// How far apart the pixels lie there (`Plane::seen_at`).
    #[inline(always)]
    fn grain(&self, seen: &mut Seen) -> Lanes {
        if !self.exact {
            return [0.0; LOT];
        }
        if let Some(known) = seen.grain {
            return known;
        }
        let (t, plane) = (&self.plane.to_local, self.plane);
        let (u, v, per) = (&seen.u, &seen.v, &seen.per);
        let apart = |k: usize| {
            let (mut du, mut dv) = ([0.0; LOT], [0.0; LOT]);
            for at in 0..LOT {
                du[at] = ((t[k] - u[at] * t[k + 2]) * per[at]) as f32;
                dv[at] = ((t[k + 1] - v[at] * t[k + 2]) * per[at]) as f32;
            }
            lanes(|at| long(plane.across.times(du[at]).plus(plane.down.times(dv[at]))))
        };
        let (a, b) = (apart(0), apart(3));
        let grain = lanes(|k| (a[k] * b[k]).sqrt());
        seen.grain = Some(grain);
        grain
    }

    /// gets_through, of so many points: `way` from each to the lamp, `far` its length.
    #[inline(always)]
    fn through(&self, light: &Light, near: &[Near], seen: &mut Seen, way: &Many, far: &Lanes, live: &On) -> Lanes {
        let least = if light.kind == SUN { 5e-9 } else { 1e-5 };
        let mut through = [1.0f32; LOT];
        for near in near {
            if near.to < seen.from || near.from > seen.to {
                continue;
            }
            let cast = &self.casts[near.cast];
            let c = cast.of;
            let p = seen.at;
            let covered = if !c.depth.is_null() {
                let mut covered = [0.0; LOT];
                for k in 0..LOT {
                    if live[k] != 0 {
                        covered[k] = solid_coverage(c, p.at(k));
                    }
                }
                covered
            } else {
                let along = if light.kind == SUN { [cast.along; LOT] } else { lanes(|k| V3::dot(way.at(k), c.normal)) };
                let at = lanes(|k| V3::dot(c.point.minus(p.at(k)), c.normal) / along[k]);
                // Between the point and the lamp, neither beside it nor edge on to it.
                let between = both(live, &where_so(|k| (at[k] > least) & (at[k] < 1.0f32 - 1e-5f32) & (along[k].abs() >= 1e-9)));
                if !any(&between) {
                    continue;
                }
                let on_it = Many::of(|k| map(&c.to_local, c.to_local_flags, p.at(k).plus(way.at(k).times(at[k]))));
                let [left, top, right, foot] = cast.holds;
                let (u, v) = (&on_it.x, &on_it.y);
                let within = both(&between, &where_so(|k| (u[k] > left) & (v[k] > top) & (u[k] < right) & (v[k] < foot)));
                if !any(&within) {
                    continue;
                }
                let maps = c.soft();
                if maps.is_empty() {
                    let (x, y) = (lanes(|k| (u[k] - c.bounds_left) * c.resolution - 0.5), lanes(|k| (v[k] - c.bounds_top) * c.resolution - 0.5));
                    read(c.map, c.map_stride as isize, (c.map_width, c.map_height), &x, &y, &within)
                } else {
                    let grain = self.grain(seen);
                    let radius = lanes(|k| {
                        let behind = light.softness + light.diffusion * c.units * at[k] * far[k];
                        let pixel = grain[k] * c.units;
                        (behind * behind + pixel * pixel / 3.0).sqrt()
                    });
                    soft(maps, u, v, &radius, &within)
                }
            };
            for k in 0..LOT {
                let less = through[k] * (1.0 - covered[k] * c.opacity * light.shadow_darkness);
                let less = if less <= 1e-4 { 0.0 } else { less };
                through[k] = if covered[k] <= 0.0 { through[k] } else { less };
            }
        }
        through
    }

    /// Light by light: `each` has which, the way to it of every point, how strong it
    /// lands there before any shadow and on which (`live`), how much gets through, and
    /// the points; `even` the light from every side, its colour at each.
    #[inline(always)]
    fn each_light(&self, seen: &mut Seen, near: &[Near], n: &Many, asks: impl Fn(&Light) -> bool, mut even: impl FnMut(&Light, &Many), mut each: impl FnMut(&Light, &Many, &Lanes, &Lanes, &On, &Lanes)) {
        let mut next = 0;
        for (at, light) in self.lights.iter().enumerate() {
            let first = next;
            while near.get(next).is_some_and(|near| self.casts[near.cast].light == at) {
                next += 1;
            }
            if !asks(light) {
                continue;
            }
            if light.kind == AMBIENT {
                even(light, &Many::all(light.colour));
                continue;
            }
            if light.kind == ENVIRONMENT {
                let colours = match self.facing {
                    Some(n) => Many::all(environment_light(light, n)),
                    None => Many::of(|k| environment_light(light, n.at(k))),
                };
                even(light, &colours);
                continue;
            }
            let (way, far, to_it, strength);
            let mut live = [u32::MAX; LOT];
            if light.kind == SUN {
                let ray = light.direction.negated().times(1e7);
                (way, far) = (Many::all(ray), [ray.length(); LOT]);
                (to_it, strength) = (Many::all(light.direction.negated()), [1.0; LOT]);
            } else {
                way = Many::of(|k| light.position.minus(seen.at.at(k)));
                far = way.length();
                to_it = Many::of(|k| way.at(k).over(far[k]));
                let mut left = falloff(light, &far);
                if light.kind == SPOT {
                    let within = cone(light, &lanes(|k| -V3::dot(to_it.at(k), light.direction)));
                    left = lanes(|k| left[k] * within[k]);
                }
                strength = left;
                live = where_so(|k| (far[k] >= 1e-6) & !(strength[k] <= 0.0));
            }
            let diffuse = lanes(|k| V3::dot(n.at(k), to_it.at(k)));
            live = both(&live, &where_so(|k| !(diffuse[k] <= 0.0)));
            if !any(&live) {
                continue;
            }
            let through = if first == next { [1.0; LOT] } else { self.through(light, &near[first..next], seen, &way, &far, &live) };
            each(light, &to_it, &diffuse, &strength, &live, &through);
        }
    }

    /// The way from each point to the eye, one long, and the normal on its side.
    #[inline(always)]
    fn eye_and_normal(&self, seen: &Seen) -> (Many, Many) {
        if let (Some(n), true) = (self.facing, self.shine <= 0.0 || self.shows != Shows::Lit) {
            return (Many::all(V3::new(0.0, 0.0, 0.0)), Many::all(n));
        }
        let to_eye = Many::of(|k| self.eye.minus(seen.at.at(k)));
        let far = to_eye.length();
        let v = Many::of(|k| {
            let v = to_eye.at(k).over(far[k]);
            let near = where_near(far[k]);
            V3::new(pick(near, 0.0, v.x), pick(near, 0.0, v.y), pick(near, -1.0, v.z))
        });
        let n = match self.facing {
            Some(n) => Many::all(n),
            None => Many::of(|k| {
                let n = self.plane.normal;
                // (Asked of the way as long as it is where only shadows show: shadow_at.)
                let toward = if self.shows == Shows::Lit || far[k] <= 1e-6 { v.at(k) } else { to_eye.at(k) };
                let away = u32::from(V3::dot(n, toward) < 0.0) << 31;
                let turned = |v: f32| f32::from_bits(v.to_bits() ^ away);
                V3::new(turned(n.x), turned(n.y), turned(n.z))
            }),
        };
        (v, n)
    }

    /// light_at, of so many points.
    #[inline(always)]
    fn light(&self, seen: &mut Seen, near: &[Near]) -> Given {
        let none = Many::all(V3::new(0.0, 0.0, 0.0));
        let (v, n) = self.eye_and_normal(seen);
        let (shine, exponent) = (self.shine, 2.0f32 + self.gloss * self.gloss * 254.0);
        let (multiply, add) = (std::cell::Cell::new(none), std::cell::Cell::new(none));
        self.each_light(
            seen,
            near,
            &n,
            |_| true,
            #[inline(always)]
            |light, colour| {
                let mut all = multiply.get();
                all.gain(&[u32::MAX; LOT], |k| colour.at(k));
                multiply.set(all);
                if light.kind == ENVIRONMENT && shine > 0.0 {
                    let mut all = add.get();
                    all.gain(&[u32::MAX; LOT], |k| {
                        let (n, v) = (n.at(k), v.at(k));
                        let mirrored = n.times(2.0 * V3::dot(n, v)).minus(v);
                        environment_reflection(light, mirrored, self.gloss).times(shine)
                    });
                    add.set(all);
                }
            },
            #[inline(always)]
            |light, l, diffuse, strength, live, through| {
                let mut all = multiply.get();
                if light.tints() {
                    let shaded = both(live, &where_so(|k| through[k] < 1.0));
                    all.gain(&shaded, |k| {
                        let (held, by) = (1.0 - through[k], diffuse[k] * strength[k]);
                        let left = |light: f32, shadow: f32| light * by * held * shadow;
                        V3::new(left(light.colour.x, light.shadow_colour.x), left(light.colour.y, light.shadow_colour.y), left(light.colour.z, light.shadow_colour.z))
                    });
                }
                let strength = lanes(|k| strength[k] * through[k]);
                let live = both(live, &where_so(|k| !(strength[k] <= 0.0)));
                all.gain(&live, |k| light.colour.times(diffuse[k] * strength[k]));
                multiply.set(all);
                if shine > 0.0 {
                    let h = Many::of(|k| l.at(k).plus(v.at(k)));
                    let length = h.length();
                    let nh = lanes(|k| V3::dot(n.at(k), h.at(k)) / length[k]);
                    let mut power = [0.0; LOT];
                    let mut shines = both(&live, &where_so(|k| (length[k] > 1e-6) & (nh[k] > 0.0)));
                    for k in 0..LOT {
                        if shines[k] != 0 {
                            // SAFETY: the C runtime's.
                            power[k] = unsafe { powf(nh[k], exponent) };
                        }
                    }
                    shines = both(&shines, &live);
                    let mut all = add.get();
                    all.gain(&shines, |k| light.colour.times(shine * power[k] * strength[k]));
                    add.set(all);
                }
            },
        );
        Given { multiply: multiply.get(), add: add.get() }
    }

    /// shadow_at, of so many points.
    #[inline(always)]
    fn shadow(&self, seen: &mut Seen, near: &[Near]) -> Given {
        let (_, n) = self.eye_and_normal(seen);
        let weighed = |v: V3| v.x * 0.2126 + v.y * 0.7152 + v.z * 0.0722;
        let reaching = std::cell::Cell::new([0.0f32; LOT]);
        let (mut held, mut tint) = ([0.0f32; LOT], Many::all(V3::new(0.0, 0.0, 0.0)));
        self.each_light(
            seen,
            near,
            &n,
            |light| !(weighed(light.colour) <= 0.0),
            #[inline(always)]
            |_, colour| {
                let all = reaching.get();
                reaching.set(lanes(|k| all[k] + weighed(colour.at(k))));
            },
            #[inline(always)]
            |light, _, diffuse, strength, live, through| {
                let bright = weighed(light.colour);
                let lands = lanes(|k| bright * diffuse[k] * strength[k]);
                let all = reaching.get();
                reaching.set(lanes(|k| all[k] + pick(live[k], lands[k], 0.0)));
                let back = lanes(|k| lands[k] * (1.0 - through[k]));
                held = lanes(|k| held[k] + pick(live[k], back[k], 0.0));
                if light.tints() {
                    tint.gain(live, |k| light.shadow_colour.times(back[k]));
                }
            },
        );
        let reaching = reaching.get();
        let part = |v: &Lanes| {
            lanes(|k| {
                let part = clamp(v[k] / reaching[k], 0.0, 1.0);
                if reaching[k] > 1e-6 {
                    part
                } else {
                    0.0
                }
            })
        };
        let shadow = part(&held);
        Given { multiply: Many { x: shadow, y: shadow, z: shadow }, add: Many { x: part(&tint.x), y: part(&tint.y), z: part(&tint.z) } }
    }

    /// amount_of, of so many points of the row whose middle is at `y`.
    #[inline(always)]
    fn given(&self, x: &[f64; LOT], y: f64, near: &[Near]) -> Given {
        let mut seen = self.seen(x, y);
        if self.shows == Shows::Lit {
            self.light(&mut seen, near)
        } else {
            self.shadow(&mut seen, near)
        }
    }
}

/// Every bit set where a point is as good as at the eye.
#[inline(always)]
fn where_near(far: f32) -> u32 {
    u32::from(!(far > 1e-6)).wrapping_neg()
}

/// What a caster's maps hold of its own plane, where none of its shadow is softer than
/// `softest`: beyond this nothing is read of any that is read at all. (Each is softer than
/// the one before it, and wider; the softest are wider than any picture.)
fn holds_of(c: &Caster, softest: f64) -> [f64; 4] {
    let one = |left: f32, top: f32, resolution: f32, width: i32, height: i32| {
        let per = 1.0 / f64::from(resolution);
        let (left, top, room) = (f64::from(left), f64::from(top), 2.0 * per);
        [left - room, top - room, left + f64::from(width) * per + room, top + f64::from(height) * per + room]
    };
    let maps = c.soft();
    if maps.is_empty() {
        return one(c.bounds_left, c.bounds_top, c.resolution, c.map_width, c.map_height);
    }
    // (Read are the last of them that is no softer than a place has it, and the next.)
    let read = maps.iter().position(|m| f64::from(m.radius) > softest).map_or(maps, |next| &maps[..=next]);
    read.iter().map(|m| one(m.left, m.top, m.resolution, m.width, m.height)).fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |a, b| {
        [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
    })
}

/// Sixteen premultiplied pixels, eight bits a channel (alpha the top byte, red and
/// blue where `R` and `B` say), as `Format::paint` shows each. `leave`: where one with
/// no alpha is not touched.
#[inline(always)]
fn paint<const R: u32, const B: u32>(shows: Shows, pixels: &mut [u32; LOT], leave: &On, multiply: impl Fn(usize) -> V3, add: impl Fn(usize) -> V3) {
    // (Cut as it stands: between nought and full, whatever came in.)
    let byte = |v: f32, most: f32| -> u32 {
        let v = if v >= 0.0 { v } else { 0.0 };
        let v = if most < v { most } else { v };
        // SAFETY: from 0.5 to 255.5.
        unsafe { (v + 0.5).to_int_unchecked::<i32>() as u32 }
    };
    // (One loop for each, not one that asks which at every pixel: those are not made to go
    // side by side.)
    #[inline(always)]
    fn each(pixels: &mut [u32; LOT], leave: &On, new: impl Fn(usize, u32, f32) -> u32) {
        for k in 0..LOT {
            let was = pixels[k];
            let new = new(k, was, (was >> 24) as i32 as f32);
            let leave = leave[k] & u32::from(was >> 24 == 0).wrapping_neg();
            pixels[k] = was & leave | new & !leave;
        }
    }
    let channel = |was: u32, shift: u32| ((was >> shift) & 255) as i32 as f32;
    match shows {
        Shows::Lit => each(
            pixels,
            leave,
            #[inline(always)]
            |k, was, a| {
                let (m, more) = (multiply(k), add(k));
                let one = |shift: u32, m: f32, more: f32| byte(channel(was, shift) * m + a * more, a) << shift;
                let lit = one(R, m.x, more.x) | one(8, m.y, more.y) | one(B, m.z, more.z) | was & 0xff00_0000;
                if was >> 24 == 0 {
                    was
                } else {
                    lit
                }
            },
        ),
        Shows::Shadows => each(
            pixels,
            leave,
            #[inline(always)]
            |k, _, a| {
                let (m, more) = (multiply(k), add(k));
                let one = |shift: u32, part: f32| (if part > 0.0 { byte(a * clamp(part, 0.0, 1.0), a) } else { 0 }) << shift;
                one(R, more.x) | one(8, more.y) | one(B, more.z) | byte(a * clamp(m.x, 0.0, 1.0), a) << 24
            },
        ),
        Shows::InShadow => each(
            pixels,
            leave,
            #[inline(always)]
            |k, was, _| {
                let much = clamp(multiply(k).x, 0.0, 1.0);
                let one = |shift: u32| byte(channel(was, shift) * much, 255.0) << shift;
                one(R) | one(8) | one(B) | one(24)
            },
        ),
    }
}

/// `work` on sixteen of these pixels, or the few there are of them.
#[inline(always)]
fn on_lot(pixels: &mut [[u8; 4]], work: impl FnOnce(&mut [u32; LOT])) {
    let mut lot = [0u32; LOT];
    for (lot, pixel) in lot.iter_mut().zip(pixels.iter()) {
        *lot = u32::from_le_bytes(*pixel);
    }
    work(&mut lot);
    for (pixel, lot) in pixels.iter_mut().zip(lot) {
        *pixel = lot.to_le_bytes();
    }
}

/// The columns of a lot that starts at `x`, as the middles of pixels in the frame.
#[inline(always)]
fn columns_at(x: f64) -> [f64; LOT] {
    let mut all = [0.0; LOT];
    for (k, all) in all.iter_mut().enumerate() {
        *all = x + k as i32 as f64;
    }
    all
}

/// The box, in the frame, the points of a picture's light are asked in.
fn within(plane: &Plane, width: i32, height: i32, beyond: f64) -> [f64; 4] {
    let (x, y) = (f64::from(plane.origin_x), f64::from(plane.origin_y));
    [x - beyond, y - beyond, x + f64::from(width) + beyond, y + f64::from(height) + beyond]
}

/// light_layer where every pixel is worked out by itself.
///
/// # Safety
/// As light_layer, its pixels four bytes each.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn every_pixel<const R: u32, const B: u32>(
    pixels: *mut u8, stride: isize, width: i32, height: i32, lighting: &Lighting, plane: &Plane, shine: f32, gloss: f32, own: i32, shows: Shows,
    rows: Parallel,
) {
    let scene = Scene::new(lighting, plane, within(plane, width, height, 1.0), shine, gloss, own, shows, true);
    let px = Out(pixels);
    let (left, top) = (f64::from(plane.origin_x) + 0.5, f64::from(plane.origin_y) + 0.5);
    let scene = &scene;
    share(rows, height, &{
        #[inline(always)]
        |from, to| {
            let (mut near, mut runs) = (Vec::with_capacity(scene.casts.len()), Vec::new());
            for y in from..to {
                // SAFETY: row y, this worker's.
                let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(stride * y as isize) as *mut [u8; 4], width as usize) };
                light_row_of::<R, B>(scene, row, left, f64::from(y) + top, &mut near, &mut runs);
            }
        }
    });
}

/// One row of it: its first pixel's middle at (`left`, `y`) in the frame.
#[inline(always)]
fn light_row_of<const R: u32, const B: u32>(scene: &Scene, row: &mut [[u8; 4]], left: f64, y: f64, near: &mut Vec<Near>, runs: &mut Vec<(usize, usize)>) {
    runs.clear();
    stretches::each::<4>(row.as_flattened(), |from, to| runs.push((from, to)));
    if runs.is_empty() {
        return;
    }
    scene.near([y, y], [left, left + row.len() as f64], near);
    for &(from, to) in runs.iter() {
        let mut x = from;
        while x < to {
            // Whether a shadow can fall here, and if not from where on one can.
            let at = left + x as f64;
            let mut free = to as f64;
            let mut shaded = false;
            for near in near.iter() {
                if near.to >= at {
                    shaded |= near.from <= at;
                    free = free.min(near.from - left);
                }
            }
            match scene.even {
                Some(all) if !shaded => {
                    // (Up to the last pixel before it; one at the least, for one that starts between two.)
                    let end = (free.ceil() as usize).clamp(x + 1, to);
                    for lot in row[x..end].chunks_mut(LOT) {
                        on_lot(lot, #[inline(always)] |lot| paint::<R, B>(scene.shows, lot, &[u32::MAX; LOT], |_| all.multiply, |_| all.add));
                    }
                    x = end;
                }
                _ => {
                    let end = (x + LOT).min(to);
                    let given = scene.given(&columns_at(at), y, if shaded || free < end as f64 { near } else { &[] });
                    on_lot(&mut row[x..end], #[inline(always)] |lot| paint::<R, B>(scene.shows, lot, &[u32::MAX; LOT], |k| given.multiply.at(k), |k| given.add.at(k)));
                    x = end;
                }
            }
        }
    }
}

/// The light is asked at every so many-th pixel across and down, and blended between.
const CELL: usize = 4;
/// Between four points no second difference of which passes this it is blended: an
/// eighth of it is half of one 8-bit step.
const SHARPEST: f32 = 0.016;

/// A picture's light asked every fourth pixel, a point to spare all round: a line of
/// points after another, of each its six numbers one after another.
struct Grid {
    columns: usize,
    points: Vec<f32>,
    /// How much it bends at each point.
    bend: Vec<f32>,
}

impl Grid {
    #[inline(always)]
    fn line(&self, line: usize, part: usize) -> &[f32] {
        let at = (line * 6 + part) * self.columns;
        &self.points[at..at + self.columns]
    }
}

/// light_layer where the light is asked on a grid, laid on the frame, and pixel by
/// pixel only where it bends too sharply for that. The grid is only laid where there is
/// something to light, and not at all where that is out of all shadows and the light
/// the same everywhere.
///
/// # Safety
/// As light_layer, its pixels four bytes each.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn by_grid<const R: u32, const B: u32>(
    pixels: *mut u8, stride: isize, width: i32, height: i32, lighting: &Lighting, plane: &Plane, shine: f32, gloss: f32, own: i32, shows: Shows,
    on_frame: [i32; 2], rows: Parallel,
) {
    let room = 3.0 * CELL as f64;
    let scene = Scene::new(lighting, plane, within(plane, width, height, room), shine, gloss, own, shows, false);
    let scene = &scene;
    let cell = CELL as i32;
    // How far into its cell the picture's first pixel is, across and down.
    let (into_x, into_y) = (on_frame[0].rem_euclid(cell) as usize, on_frame[1].rem_euclid(cell) as usize);
    let (wide, high) = (width as usize, height as usize);
    let (across, down) = ((wide + into_x).div_ceil(CELL), (high + into_y).div_ceil(CELL));
    let (left, top) = (f64::from(plane.origin_x) + 0.5, f64::from(plane.origin_y) + 0.5);
    // The middle, in the frame, of the first pixel of a cell.
    let x_of = move |cell: i32| left + f64::from(cell * CELL as i32 - into_x as i32);
    let y_of = move |cell: i32| top + f64::from(cell * CELL as i32 - into_y as i32);
    let px = Out(pixels);
    // SAFETY: row y of the picture, its worker's.
    let row_at = move |y: usize| unsafe { std::slice::from_raw_parts_mut(px.at().offset(stride * y as isize) as *mut [u8; 4], wide) };
    let rows_of = move |cy: usize| (cy * CELL).max(into_y) - into_y..((cy + 1) * CELL - into_y).min(high);

    // Which cells hold anything the grid is asked for; the rest of what there is lit at once.
    let mut asked = vec![0u8; across * down];
    {
        let asked = Out(asked.as_mut_ptr());
        share(rows, down as i32, &{
            #[inline(always)]
            |from, to| {
                let (mut near, mut runs, mut shaded) = (Vec::with_capacity(scene.casts.len()), Vec::new(), vec![0u8; across]);
                for cy in from as usize..to as usize {
                    // SAFETY: this row of cells is this worker's.
                    let asked = unsafe { std::slice::from_raw_parts_mut(asked.at().add(cy * across), across) };
                    if scene.even.is_some() {
                        // A cell hangs on points as far as two cells from its first.
                        let (y, far) = (y_of(cy as i32), 2.0 * CELL as f64);
                        scene.near([y - far, y + far], [left - room, left + wide as f64 + room], &mut near);
                        shaded.fill(0);
                        for near in &near {
                            let cell_at = |x: f64| ((x - left + into_x as f64) / CELL as f64).clamp(0.0, across as f64);
                            let (a, b) = (cell_at(near.from - far).floor() as usize, cell_at(near.to + far).ceil() as usize);
                            shaded[a..b.max(a)].fill(1);
                        }
                    }
                    for y in rows_of(cy) {
                        let row = row_at(y);
                        runs.clear();
                        stretches::each::<4>(row.as_flattened(), |from, to| runs.push((from, to)));
                        for &(from, to) in &runs {
                            let cells = (from + into_x) / CELL..(to + into_x).div_ceil(CELL);
                            let Some(all) = scene.even else {
                                asked[cells].fill(1);
                                continue;
                            };
                            let mut cx = cells.start;
                            while cx < cells.end {
                                let kind = shaded[cx];
                                let end = shaded[cx..cells.end].iter().position(|k| *k != kind).map_or(cells.end, |more| cx + more);
                                if kind != 0 {
                                    asked[cx..end].fill(1);
                                } else {
                                    let (a, b) = ((cx * CELL).max(from + into_x) - into_x, (end * CELL - into_x).min(to));
                                    for lot in row[a..b].chunks_mut(LOT) {
                                        on_lot(lot, #[inline(always)] |lot| paint::<R, B>(scene.shows, lot, &[0; LOT], |_| all.multiply, |_| all.add));
                                    }
                                }
                                cx = end;
                            }
                        }
                    }
                }
            }
        });
    }
    let asked = &asked;
    if stretches::nought(asked) {
        return;
    }

    // The points those cells hang on: their corners, and what is next to those.
    let (columns, lines) = (across + 3, down + 3);
    let mut grid = Grid { columns, points: vec![0.0; columns * lines * 6], bend: vec![0.0; columns * lines] };
    // Whether a point is the corner of a cell asked for.
    let corner = |line: usize, at: usize| -> bool {
        let held = |cy: usize, cx: usize| cy < down && cx < across && asked[cy * across + cx] != 0;
        (line >= 1 && (at >= 1 && held(line - 1, at - 1) || at >= 2 && held(line - 1, at - 2)))
            || (line >= 2 && (at >= 1 && held(line - 2, at - 1) || at >= 2 && held(line - 2, at - 2)))
    };
    let mut corners = vec![0u8; columns * lines];
    for cy in 0..down {
        for cx in 0..across {
            if asked[cy * across + cx] != 0 {
                for line in [cy + 1, cy + 2] {
                    corners[line * columns + cx + 1..line * columns + cx + 3].fill(1);
                }
            }
        }
    }
    debug_assert!((0..lines).all(|line| (0..columns).all(|at| corner(line, at) == (corners[line * columns + at] != 0))));
    let corners = &corners;
    {
        let points = Out(grid.points.as_mut_ptr());
        share(rows, lines as i32, &{
            #[inline(always)]
            |from, to| {
                let (mut near, mut wanted) = (Vec::with_capacity(scene.casts.len()), Vec::with_capacity(columns));
                for line in from as usize..to as usize {
                    let is = |line: usize, at: usize| line < lines && at < columns && corners[line * columns + at] != 0;
                    wanted.clear();
                    wanted.extend((0..columns).filter(|&at| {
                        is(line, at) || is(line, at + 1) || (at > 0 && is(line, at - 1)) || is(line + 1, at) || (line > 0 && is(line - 1, at))
                    }));
                    let (Some(&first), Some(&last)) = (wanted.first(), wanted.last()) else { continue };
                    let y = y_of(line as i32 - 1);
                    scene.near([y, y], [x_of(first as i32 - 1), x_of(last as i32 - 1)], &mut near);
                    for lot in wanted.chunks(LOT) {
                        let mut x = [0.0; LOT];
                        for (k, x) in x.iter_mut().enumerate() {
                            *x = x_of(lot[k.min(lot.len() - 1)] as i32 - 1);
                        }
                        let given = scene.given(&x, y, &near);
                        for (part, of) in [&given.multiply.x, &given.multiply.y, &given.multiply.z, &given.add.x, &given.add.y, &given.add.z].into_iter().enumerate() {
                            for (at, v) in lot.iter().zip(of) {
                                // SAFETY: a point of this line, this worker's.
                                unsafe { *points.at().add((line * 6 + part) * columns + at) = *v };
                            }
                        }
                    }
                }
            }
        });
    }
    {
        let into = Out(grid.bend.as_mut_ptr());
        let grid = &grid;
        share(rows, lines as i32, &{
            #[inline(always)]
            |from, to| {
                // (No pixel hangs on how much it bends at the outermost points.)
                for line in (from as usize).max(1)..(to as usize).min(lines - 1) {
                    if stretches::nought(&corners[line * columns..(line + 1) * columns]) {
                        continue;
                    }
                    // SAFETY: this line of points is this worker's.
                    let bend = unsafe { std::slice::from_raw_parts_mut(into.at().add(line * columns), columns) };
                    for part in 0..6 {
                        let (above, here, below) = (grid.line(line - 1, part), grid.line(line, part), grid.line(line + 1, part));
                        for at in 1..columns - 1 {
                            let twice = here[at] * 2.0;
                            let (one, two) = ((here[at - 1] + here[at + 1] - twice).abs(), (above[at] + below[at] - twice).abs());
                            let most = if one < two { two } else { one };
                            bend[at] = if bend[at] < most { most } else { bend[at] };
                        }
                    }
                }
            }
        });
    }
    let grid = &grid;
    // Without a highlight or a tint nothing is added.
    let parts = if shows != Shows::Lit || shine > 0.0 { 6 } else { 3 };
    share(rows, down as i32, &{
        #[inline(always)]
        |from, to| {
            let (mut near, mut sharp) = (Vec::with_capacity(scene.casts.len()), vec![0u8; across + CELLS]);
            // The points of one row of pixels, blended down between two lines of the grid,
            // and how much more it is every pixel from each to the next.
            let (mut line, mut step) = (vec![0.0f32; (columns + CELLS) * 6], vec![0.0f32; (columns + CELLS) * 6]);
            for cy in from as usize..to as usize {
                let asked = &asked[cy * across..(cy + 1) * across];
                let Some(first) = asked.iter().position(|a| *a != 0) else { continue };
                let last = asked.iter().rposition(|a| *a != 0).unwrap_or(first);
                let (above, below) = (&grid.bend[(cy + 1) * columns..(cy + 2) * columns], &grid.bend[(cy + 2) * columns..(cy + 3) * columns]);
                let mut any_sharp = false;
                for cx in first..=last {
                    let most = max_list(&[above[cx + 1], above[cx + 2], below[cx + 1], below[cx + 2]]);
                    sharp[cx] = asked[cx] & u8::from(!(most < SHARPEST));
                    any_sharp |= sharp[cx] != 0;
                }
                sharp[last + 1..=last + CELLS - 1].fill(0);
                for y in rows_of(cy) {
                    let (row, middle) = (row_at(y), top + y as f64);
                    let part_down = (y + into_y - cy * CELL) as f32 / CELL as f32;
                    for part in 0..parts {
                        let (above, below) = (&grid.line(cy + 1, part)[first + 1..last + 3], &grid.line(cy + 2, part)[first + 1..last + 3]);
                        let at = part * (columns + CELLS);
                        let (line, step) = (&mut line[at + first..at + last + 2], &mut step[at + first..at + last + 1]);
                        for ((line, above), below) in line.iter_mut().zip(above).zip(below) {
                            *line = above + (below - above) * part_down;
                        }
                        for (step, both) in step.iter_mut().zip(line.windows(2)) {
                            *step = (both[1] - both[0]) * (1.0 / CELL as f32);
                        }
                    }
                    if any_sharp {
                        scene.near([middle, middle], [x_of(first as i32), x_of(last as i32 + 1)], &mut near);
                    }
                    let mut cx = first;
                    while cx <= last {
                        if asked[cx] == 0 {
                            cx += 1;
                            continue;
                        }
                        let blended = Given::between(&line, &step, columns + CELLS, cx, parts);
                        let start = cx * CELL;
                        let whole = start >= into_x && start + LOT <= wide + into_x && asked.get(cx..cx + CELLS) == Some(&[1; CELLS]) && sharp[cx..cx + CELLS] == [0; CELLS];
                        cx += CELLS;
                        // Four cells side by side, all of them blended: most often so.
                        if whole {
                            let lot: &mut [[u8; 4]; LOT] = (&mut row[start - into_x..start - into_x + LOT]).try_into().expect("a lot");
                            let mut words = lot.map(u32::from_le_bytes);
                            blended.show::<R, B>(shows, &mut words, &[0; LOT], parts);
                            *lot = words.map(u32::to_le_bytes);
                            continue;
                        }
                        let cx = start / CELL;
                        let kind = |k: usize| asked.get(cx + k).is_some_and(|a| *a != 0);
                        let bends = |k: usize| sharp[cx + k] != 0;
                        let ours = where_so(|k| kind(k / CELL) && start + k >= into_x && start + k < wide + into_x);
                        let (mut given, mut leave) = (blended, [0; LOT]);
                        if (0..CELLS).any(bends) {
                            leave = where_so(|k| bends(k / CELL));
                            given.take(&leave, &scene.given(&columns_at(x_of(cx as i32)), middle, &near));
                        }
                        // (The picture's own edges cut a lot short.)
                        let (a, b) = (start.max(into_x), (start + LOT).min(wide + into_x));
                        let mut lot = [0u32; LOT];
                        for (k, pixel) in row[a - into_x..b - into_x].iter().enumerate() {
                            lot[a - start + k] = u32::from_le_bytes(*pixel);
                        }
                        let was = lot;
                        given.show::<R, B>(shows, &mut lot, &leave, parts);
                        for (k, pixel) in row[a - into_x..b - into_x].iter_mut().enumerate() {
                            let k = a - start + k;
                            *pixel = (lot[k] & ours[k] | was[k] & !ours[k]).to_le_bytes();
                        }
                    }
                }
            }
        }
    });
}

/// So many cells of the grid make a lot of pixels.
const CELLS: usize = LOT / CELL;

impl Given {
    /// What the pixels of a lot of cells side by side are given, from the `cx`-th on: from
    /// the left of each (`line`, `wide` a part) a `step` more to every pixel.
    #[inline(always)]
    fn between(line: &[f32], step: &[f32], wide: usize, cx: usize, parts: usize) -> Given {
        #[inline(always)]
        fn spread(line: &[f32], step: &[f32], at: usize) -> Lanes {
            use wavy_lanes::*;
            let (line, step): (&[f32; CELLS], &[f32; CELLS]) = (line[at..at + CELLS].try_into().expect("a lot"), step[at..at + CELLS].try_into().expect("a lot"));
            let mut out = [0.0; LOT];
            // SAFETY: four numbers read from each, sixteen written.
            unsafe {
                // The first pixel of each of the four cells, their second, their third, their last;
                // turned, the four of the first cell, of the second, ...
                let (mut a, step) = (_mm_loadu_ps(line.as_ptr()), _mm_loadu_ps(step.as_ptr()));
                let mut b = _mm_add_ps(a, step);
                let mut c = _mm_add_ps(b, step);
                let mut d = _mm_add_ps(c, step);
                _MM_TRANSPOSE4_PS(&mut a, &mut b, &mut c, &mut d);
                for (k, cell) in [a, b, c, d].into_iter().enumerate() {
                    _mm_storeu_ps(out.as_mut_ptr().add(k * CELL), cell);
                }
            }
            out
        }
        let one = |part: usize| spread(line, step, part * wide + cx);
        let none = [0.0; LOT];
        Given {
            multiply: Many { x: one(0), y: one(1), z: one(2) },
            add: if parts > 3 { Many { x: one(3), y: one(4), z: one(5) } } else { Many { x: none, y: none, z: none } },
        }
    }

    /// `own` where it is so, and the rest as it was.
    #[inline(always)]
    fn take(&mut self, on: &On, own: &Given) {
        for (all, own) in [
            (&mut self.multiply.x, &own.multiply.x),
            (&mut self.multiply.y, &own.multiply.y),
            (&mut self.multiply.z, &own.multiply.z),
            (&mut self.add.x, &own.add.x),
            (&mut self.add.y, &own.add.y),
            (&mut self.add.z, &own.add.z),
        ] {
            for k in 0..LOT {
                all[k] = pick(on[k], own[k], all[k]);
            }
        }
    }

    /// `paint` with it; with three `parts` nothing is added.
    #[inline(always)]
    fn show<const R: u32, const B: u32>(&self, shows: Shows, pixels: &mut [u32; LOT], leave: &On, parts: usize) {
        if parts > 3 {
            paint::<R, B>(shows, pixels, leave, |k| self.multiply.at(k), |k| self.add.at(k));
        } else {
            paint::<R, B>(shows, pixels, leave, |k| self.multiply.at(k), |_| V3::new(0.0, 0.0, 0.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    /// Numbers that look like none in particular, the same every time.
    pub(super) struct Any(pub u64);
    impl Any {
        fn one(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 40) as f64 / f64::from(1 << 24)
        }
        fn between(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.one()
        }
        fn chance(&mut self, much: f64) -> bool {
            self.one() < much
        }
        fn way(&mut self) -> [f64; 3] {
            loop {
                let v = [self.between(-1.0, 1.0), self.between(-1.0, 1.0), self.between(-1.0, 1.0)];
                let long = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                if (0.1..1.0).contains(&long) {
                    return v.map(|v| v / long);
                }
            }
        }
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }
    fn v3(v: [f64; 3]) -> V3 {
        V3::new(v[0] as f32, v[1] as f32, v[2] as f32)
    }
    fn unit(v: [f64; 3]) -> [f64; 3] {
        let long = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|v| v / long)
    }

    /// A plane somewhere in front of a camera that looks at the middle of a frame: its
    /// corner and its two ways, one long each, and how the frame's pixels lie on it.
    pub(super) fn a_plane(any: &mut Any, wide: f64, high: f64, turned: f64) -> (Plane, [[f64; 3]; 3]) {
        let far = wide * 1.2;
        let across = unit([1.0, any.between(-turned, turned), any.between(-turned, turned)]);
        let normal = unit(cross(across, unit([any.between(-turned, turned), 1.0, any.between(-turned, turned)])));
        let down = cross(normal, across);
        let middle = [wide * any.between(0.2, 0.8), high * any.between(0.2, 0.8), any.between(-0.3, 0.8) * wide];
        let corner: [f64; 3] = std::array::from_fn(|k| middle[k] - across[k] * wide * 0.5 - down[k] * high * 0.5);
        // (u, v, 1) of the plane to a pixel times how far it is.
        let ahead = [across[2] / far, down[2] / far, (corner[2] + far) / far];
        let eye = [wide / 2.0, high / 2.0];
        let row = |k: usize| [eye[k] * ahead[0] + across[k], eye[k] * ahead[1] + down[k], eye[k] * ahead[2] + corner[k] - eye[k]];
        let (r, s) = (row(0), row(1));
        let m = [r, s, ahead];
        let minor = |a: usize, b: usize, c: usize, d: usize| m[a][c] * m[b][d] - m[a][d] * m[b][c];
        let det = m[0][0] * minor(1, 2, 1, 2) - m[0][1] * minor(1, 2, 0, 2) + m[0][2] * minor(1, 2, 0, 1);
        let back = [
            [minor(1, 2, 1, 2), -minor(0, 2, 1, 2), minor(0, 1, 1, 2)],
            [-minor(1, 2, 0, 2), minor(0, 2, 0, 2), -minor(0, 1, 0, 2)],
            [minor(1, 2, 0, 1), -minor(0, 2, 0, 1), minor(0, 1, 0, 1)],
        ]
        .map(|row| row.map(|v| v / det));
        let to_local = [back[0][0], back[1][0], back[2][0], back[0][1], back[1][1], back[2][1], back[0][2], back[1][2], back[2][2]];
        (Plane { to_local, origin_x: 0, origin_y: 0, corner: v3(corner), across: v3(across), down: v3(down), normal: v3(normal) }, [across, down, corner])
    }

    /// A map of a few soft-edged blobs.
    pub(super) fn a_map(any: &mut Any, w: usize, h: usize, soft: f64) -> Vec<u8> {
        let blobs: Vec<[f64; 4]> = (0..3).map(|_| [any.between(0.0, w as f64), any.between(0.0, h as f64), any.between(2.0, w as f64 * 0.5), any.between(0.3, 1.0)]).collect();
        let mut map = vec![0u8; w * h];
        for (at, out) in map.iter_mut().enumerate() {
            let (x, y) = ((at % w) as f64, (at / w) as f64);
            let much = blobs.iter().map(|b| ((b[2] - ((x - b[0]).powi(2) + (y - b[1]).powi(2)).sqrt()) / soft + 0.5).clamp(0.0, 1.0) * b[3]).fold(0.0, f64::max);
            *out = (much * 255.0) as u8;
        }
        map
    }

    pub(super) struct Made {
        pub maps: Vec<Vec<u8>>,
        pub depths: Vec<Vec<f32>>,
        pub softs: Vec<Vec<Soft>>,
        pub casters: Vec<Vec<Caster>>,
        pub lights: Vec<Light>,
        pub around: std::boxed::Box<EnvironmentMap>,
    }

    /// Lights of every kind over a scene as large as the frame, and layers of every
    /// kind in their way.
    pub(super) fn lamps(any: &mut Any, wide: f64, high: f64, soft: bool) -> Made {
        let rgba: Vec<u8> = (0..32 * 16 * 4).map(|k| if k % 4 == 3 { 255 } else { any.between(0.0, 256.0) as u8 }).collect();
        let mut made = Made { maps: Vec::new(), depths: Vec::new(), softs: Vec::new(), casters: Vec::new(), lights: Vec::new(), around: std::boxed::Box::new(environment_from_picture(&rgba, 32, 16).unwrap()) };
        let many = 1 + any.between(0.0, 3.0) as usize;
        for _ in 0..many {
            let kind = [SUN, SUN, SUN, POINT, POINT, SPOT, SPOT, AMBIENT, ENVIRONMENT][any.between(0.0, 9.0) as usize];
            let position = [wide * any.between(-0.5, 1.5), high * any.between(-0.5, 1.5), wide * any.between(-1.5, 0.2)];
            let aim = [wide * any.between(0.2, 0.8), high * any.between(0.2, 0.8), wide * 0.3];
            let direction = if any.chance(0.9) { unit(std::array::from_fn(|k| aim[k] - position[k])) } else { any.way() };
            let outer = any.between(0.3, 0.95) as f32;
            let mut casters = Vec::new();
            if kind != AMBIENT && kind != ENVIRONMENT && any.chance(0.85) {
                for layer in 0..1 + any.between(0.0, 6.0) as i32 {
                    if any.chance(0.15) {
                        // A model seen from its lamp: a map of depths.
                        let size = 48i32;
                        let map = a_map(any, 48, 48, 1.0);
                        let deep = wide * any.between(0.3, 1.0);
                        made.depths.push(map.iter().map(|m| if *m > 60 { (deep + f64::from(*m) * 0.05) as f32 } else { f32::INFINITY }).collect());
                        let right = unit(cross(direction, [0.3, 1.0, 0.1]));
                        let up = cross(right, direction);
                        let parallel = kind == SUN;
                        casters.push(Caster {
                            depth: made.depths.last().unwrap().as_ptr(),
                            size,
                            parallel: i32::from(parallel),
                            eye: v3(position),
                            ahead: v3(direction),
                            right: v3(right),
                            up: v3(up),
                            focal: if parallel { 48.0 / wide as f32 } else { 24.0 / any.between(0.4, 1.5) as f32 },
                            middle: 24.0,
                            spread: any.between(0.0, 3.0) as f32,
                            bias: if parallel { 1.0 } else { 0.002 },
                            opacity: any.between(0.2, 1.0) as f32,
                            layer,
                            ..Caster::default()
                        });
                        continue;
                    }
                    let (across, normal) = (any.way(), any.way());
                    let (across, normal) = if any.chance(0.5) { (unit([1.0, across[0] * 0.3, across[1] * 0.3]), unit([normal[0] * 0.3, normal[1] * 0.3, 1.0])) } else { (across, normal) };
                    let down = unit(cross(normal, across));
                    let across = cross(down, normal);
                    let point = [wide * any.between(-0.2, 1.0), high * any.between(-0.2, 1.0), wide * any.between(-0.8, 0.4)];
                    let mut to_local = [0f32; 16];
                    for (row, way) in [across, down, normal].into_iter().enumerate() {
                        for col in 0..3 {
                            to_local[col * 4 + row] = way[col] as f32;
                        }
                        to_local[12 + row] = -(way[0] * point[0] + way[1] * point[1] + way[2] * point[2]) as f32;
                    }
                    to_local[15] = 1.0;
                    let resolution = any.between(0.2, 1.2) as f32;
                    let (w, h) = (4 + any.between(0.0, 60.0) as usize, 4 + any.between(0.0, 60.0) as usize);
                    let mut c = Caster {
                        map_stride: w as i64,
                        map_width: w as i32,
                        map_height: h as i32,
                        bounds_left: any.between(-20.0, 20.0) as f32,
                        bounds_top: any.between(-20.0, 20.0) as f32,
                        resolution,
                        opacity: if any.chance(0.4) { 1.0 } else { any.between(0.1, 1.0) as f32 },
                        to_local,
                        to_local_flags: 0xf,
                        normal: v3(normal),
                        point: v3(point),
                        layer,
                        ..Caster::default()
                    };
                    made.maps.push(a_map(any, w, h, 1.0));
                    c.map = made.maps.last().unwrap().as_ptr();
                    if soft && any.chance(0.9) {
                        let mut all = Vec::new();
                        for level in 0..1 + any.between(0.0, 4.0) as i32 {
                            let resolution = resolution / f32::from(1u8 << level);
                            let (w, h) = (4 + (w >> level) + 6, 4 + (h >> level) + 6);
                            made.maps.push(a_map(any, w, h, 1.0 + f64::from(level) * 3.0));
                            all.push(Soft {
                                map: made.maps.last().unwrap().as_ptr(),
                                width: w as i32,
                                height: h as i32,
                                left: c.bounds_left - 3.0 / resolution,
                                top: c.bounds_top - 3.0 / resolution,
                                resolution,
                                radius: level as f32 * 6.0 / resolution.min(1.0) * 0.4,
                            });
                        }
                        made.softs.push(all);
                        let all = made.softs.last().unwrap();
                        (c.soft, c.soft_count) = (all.as_ptr(), all.len());
                        c.units = any.between(0.5, 2.0) as f32;
                    }
                    casters.push(c);
                }
            }
            made.casters.push(casters);
            let casters = made.casters.last().unwrap();
            let mut to_environment = [0f32; 16];
            for k in 0..4 {
                to_environment[k * 5] = 1.0;
            }
            made.lights.push(Light {
                kind,
                falloff: any.between(0.0, 3.0) as i32,
                colour: V3::new(any.between(0.0, 1.5) as f32, any.between(0.0, 1.5) as f32, any.between(0.0, 1.5) as f32),
                position: v3(position),
                direction: v3(direction),
                cone_outer: outer,
                cone_inner: (outer + any.between(0.0015, 0.4) as f32).min(1.0).max(outer + 0.0015),
                radius: any.between(0.0, wide) as f32,
                reach: any.between(1.0, wide) as f32,
                shadow_darkness: if any.chance(0.4) { 1.0 } else { any.between(0.1, 1.0) as f32 },
                casters: casters.as_ptr(),
                caster_count: casters.len(),
                environment: if kind == ENVIRONMENT && any.chance(0.8) { &*made.around } else { std::ptr::null() },
                to_environment,
                shadow_colour: if any.chance(0.3) { V3::new(0.4, 0.1, 0.7) } else { V3::default() },
                softness: if any.chance(0.5) { 0.0 } else { any.between(0.0, 12.0) as f32 },
                diffusion: any.between(0.0, 0.1) as f32,
            });
        }
        made
    }

    /// A picture of a few slanting strips, some see-through, some light without alpha,
    /// and the rest clear.
    pub(super) fn a_picture(any: &mut Any, w: usize, h: usize) -> Vec<u8> {
        let mut picture = vec![0u8; w * h * 4];
        for _ in 0..1 + any.between(0.0, 3.0) as usize {
            let (slope, at, thick) = (any.between(-3.0, 3.0), any.between(-0.5, 1.0) * w as f64, any.between(2.0, w as f64));
            let (alpha, solid, colour) = (any.between(1.0, 256.0) as u8, any.chance(0.6), [any.one(), any.one(), any.one()]);
            let shed = any.chance(0.1);
            for y in 0..h {
                for x in 0..w {
                    let along = x as f64 - at - slope * y as f64;
                    if (0.0..thick).contains(&along) {
                        let alpha = if solid { 255 } else { alpha };
                        let pixel = &mut picture[(y * w + x) * 4..][..4];
                        for k in 0..3 {
                            pixel[k] = (colour[k] * f64::from(alpha)) as u8;
                        }
                        pixel[3] = if shed { 0 } else { alpha };
                    }
                }
            }
        }
        picture
    }

    /// Sixteen at a time, without what cannot matter, a layer is lit to the byte as it
    /// is pixel by pixel: every kind of light, falloff, cone and highlight, shadows of
    /// every kind of layer, sharp and soft, tinted, caught alone and shown through,
    /// planes at every slant, the picture anywhere in the frame.
    #[test]
    fn lit_side_by_side_as_one_by_one() {
        let mut any = Any(7);
        let rows = || Parallel { run: inline, host: std::ptr::null_mut() };
        let (mut lit, mut shaded, mut left_out, mut alike, mut darker) = (0usize, 0usize, 0usize, 0usize, 0usize);
        let rounds = std::env::var("WAVY_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(if cfg!(debug_assertions) { 60 } else { 700 });
        for round in 0..rounds {
            let (wide, high) = (any.between(20.0, 260.0) as usize, any.between(10.0, 140.0) as usize);
            let frame = (any.between(1.0, 5.0) * wide as f64, any.between(1.0, 5.0) * high as f64);
            let turned = [0.0, 0.2, 1.0, 4.0][any.between(0.0, 4.0) as usize];
            let (mut plane, _) = a_plane(&mut any, frame.0, frame.1, turned);
            plane.origin_x = (any.one() * (frame.0 - wide as f64)) as i32;
            plane.origin_y = (any.one() * (frame.1 - high as f64)) as i32;
            let made = lamps(&mut any, frame.0, frame.1, round % 2 == 0);
            let eye = V3::new((frame.0 / 2.0) as f32, (frame.1 / 2.0) as f32, (-frame.0 * 1.2) as f32);
            let lighting = Lighting { eye, lights: made.lights.as_ptr(), light_count: made.lights.len() };
            let (shine, gloss) = if any.chance(0.6) { (0.0, 0.0) } else { (any.one() as f32, any.one() as f32) };
            let shows = [Shows::Lit, Shows::Lit, Shows::Shadows, Shows::InShadow][any.between(0.0, 4.0) as usize];
            let picture = a_picture(&mut any, wide, high);
            let own = any.between(-1.0, 4.0) as i32;
            let format = if round % 5 == 0 { Format::Argb32 } else { Format::Rgba8888 };
            let (mut many, mut one) = (picture.clone(), picture.clone());
            unsafe {
                light_layer(many.as_mut_ptr(), wide as isize * 4, wide as i32, high as i32, format, &lighting, &plane, shine, gloss, own, shows, plane.origin_x, plane.origin_y, rows());
                if shows != Shows::Lit && !made.lights.iter().any(|l| l.caster_count > 0) {
                    assert!(many.iter().all(|v| *v == 0));
                    continue;
                }
                plainly(one.as_mut_ptr(), wide as isize * 4, wide as i32, high as i32, format, &lighting, &plane, shine, gloss, own, shows, plane.origin_x, plane.origin_y, rows());
            }
            lit += usize::from(one != picture);
            // How many layers can throw a shadow here, how many are left out, and how much of
            // the pictures lies in one.
            let scene = Scene::new(&lighting, &plane, within(&plane, wide as i32, high as i32, 12.0), shine, gloss, own, shows, true);
            shaded += scene.casts.len();
            left_out += made.casters.iter().flatten().filter(|c| c.layer != own).count() - scene.casts.len();
            alike += usize::from(scene.even.is_some());
            if shows == Shows::Lit {
                let bare: Vec<Light> = made.lights.iter().map(|l| Light { caster_count: 0, ..*l }).collect();
                let bare = Lighting { lights: bare.as_ptr(), ..lighting };
                let mut clear = picture.clone();
                unsafe { plainly(clear.as_mut_ptr(), wide as isize * 4, wide as i32, high as i32, format, &bare, &plane, shine, gloss, own, shows, plane.origin_x, plane.origin_y, rows()) };
                darker += usize::from(clear.iter().zip(&one).filter(|(a, b)| a != b).count() > wide * high / 50);
            }
            if let Some(at) = many.iter().zip(&one).position(|(a, b)| a != b) {
                let (x, y) = (at / 4 % wide, at / 4 / wide);
                let much = many.iter().zip(&one).filter(|(a, b)| a != b).count();
                let kinds: Vec<_> = made.lights.iter().map(|l| (l.kind, l.falloff, l.caster_count)).collect();
                panic!("round {round}: {much} bytes, the first at {x}, {y} of {wide} x {high}: {:?} is not {:?}, was {:?}; {shows:?} {kinds:?} shine {shine} own {own}", &many[at / 4 * 4..][..4], &one[at / 4 * 4..][..4], &picture[at / 4 * 4..][..4]);
            }
        }
        println!("{lit} pictures lit, {darker} of them with a shadow, {shaded} layers near, {left_out} left out, {alike} the same all over");
        assert!(lit > 0 && darker > 0 && shaded > 0 && left_out > 0 && alike > 0);
    }

    /// No point of a picture is in a softer shadow than is told beforehand for all of it, and
    /// mostly not in one far sharper: what a caster's softest maps hold, which is all there
    /// is, is then not taken to lie in its shadow.
    #[test]
    fn no_shadow_is_softer_than_told() {
        let mut any = Any(23);
        let (mut points, mut told, mut close) = (0usize, 0usize, 0usize);
        for _ in 0..if cfg!(debug_assertions) { 60 } else { 900 } {
            let (wide, high) = (any.between(20.0, 160.0) as usize, any.between(10.0, 100.0) as usize);
            let frame = (any.between(1.0, 5.0) * wide as f64, any.between(1.0, 5.0) * high as f64);
            let turned = [0.0, 0.2, 1.0, 4.0][any.between(0.0, 4.0) as usize];
            let (mut plane, _) = a_plane(&mut any, frame.0, frame.1, turned);
            plane.origin_x = (any.one() * (frame.0 - wide as f64)) as i32;
            plane.origin_y = (any.one() * (frame.1 - high as f64)) as i32;
            let made = lamps(&mut any, frame.0, frame.1, true);
            let Some(seen) = View::of(&plane, within(&plane, wide as i32, high as i32, 1.0)) else { continue };
            for light in made.lights.iter().filter(|l| l.kind != AMBIENT && l.kind != ENVIRONMENT) {
                let least = if light.kind == SUN { 5e-9 } else { 1e-5 };
                for c in light.casters().iter().filter(|c| !c.soft().is_empty()) {
                    let most = softest(light, c, &plane, &seen);
                    let mut found = 0.0f32;
                    for at in 0..wide * high {
                        // As `gets_through` has it.
                        let (point, grain) = plane.seen_at((at % wide) as f64, (at / wide) as f64);
                        let reach = if light.kind == SUN { light.direction.negated().times(1e7) } else { light.position.minus(point) };
                        let along = V3::dot(reach, c.normal);
                        let at = V3::dot(c.point.minus(point), c.normal) / along;
                        if along.abs() < 1e-9 || at <= least || at >= 1.0f32 - 1e-5f32 {
                            continue;
                        }
                        let behind = light.softness + light.diffusion * c.units * at * reach.length();
                        let pixel = grain * c.units;
                        found = found.max((behind * behind + pixel * pixel / 3.0).sqrt());
                        points += 1;
                    }
                    assert!(!(f64::from(found) > most), "{found} soft, not {most}");
                    if found > 0.0 {
                        told += usize::from(most.is_finite());
                        close += usize::from(f64::from(found) * 1.5 > most);
                    }
                }
            }
        }
        println!("{points} points, {told} casters, {close} of them told within a half of what it is");
        assert!(points > 10_000 && told > 100 && close * 2 > told);
    }

    /// What it costs a pixel, beside one by one: `cargo test --release -p wavy_core
    /// what_light_costs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn what_light_costs() {
        let rows = || Parallel { run: inline, host: std::ptr::null_mut() };
        let (wide, high) = (1920usize, 1080usize);
        let frame = (wide as f64, high as f64);
        let mut any = Any(11);
        let (plane, _) = a_plane(&mut any, frame.0, frame.1, 0.2);
        let eye = V3::new((frame.0 / 2.0) as f32, (frame.1 / 2.0) as f32, (-frame.0 * 1.2) as f32);
        let picture: Vec<u8> = (0..wide * high * 4).map(|k| if k % 4 == 3 { 255 } else { (k / 5 % 200) as u8 }).collect();
        for (name, kind, soft, shine) in [
            ("a sun, soft shadows", SUN, true, 0.0f32),
            ("a sun, sharp shadows", SUN, false, 0.0),
            ("a lamp, soft shadows", POINT, true, 0.0),
            ("a lamp, sharp shadows", POINT, false, 0.0),
            ("a spot, a highlight, sharp shadows", SPOT, false, 0.5),
        ] {
            // The same layers in its way for each: the first scene that has some.
            let mut any = Any(3);
            let made = loop {
                let made = lamps(&mut any, frame.0, frame.1, soft);
                if made.lights.len() == 1 && made.lights[0].kind == kind && made.lights[0].caster_count > 2 && made.casters[0].iter().all(|c| c.depth.is_null()) {
                    break made;
                }
            };
            let lighting = Lighting { eye, lights: made.lights.as_ptr(), light_count: 1 };
            let scene = Scene::new(&lighting, &plane, within(&plane, wide as i32, high as i32, 12.0), shine, 0.4, -1, Shows::Lit, true);
            let mut best = [f64::MAX; 2];
            for _ in 0..3 {
                for (which, best) in best.iter_mut().enumerate() {
                    let mut lit = picture.clone();
                    let start = std::time::Instant::now();
                    unsafe {
                        let to = if which == 0 { plainly } else { light_layer };
                        to(lit.as_mut_ptr(), wide as isize * 4, wide as i32, high as i32, Format::Rgba8888, &lighting, &plane, shine, 0.4, -1, Shows::Lit, 0, 0, rows());
                    }
                    *best = best.min(start.elapsed().as_secs_f64());
                }
            }
            let each = best.map(|b| b * 1e9 / (wide * high) as f64);
            println!("{name}: {:.2} ns a pixel one by one, {:.2} sixteen at a time ({} of {} layers near)", each[0], each[1], scene.casts.len(), made.lights[0].caster_count);
        }
    }
}
