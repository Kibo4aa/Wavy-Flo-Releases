// ---- Solid -----------------------------------------------------------------------------
// An egg, a ball, a cone, a cylinder, a cube or a ring standing in the light, drawn the way
// a still life is lit: the lit side, the soft edge where the light ends, the dark core just
// past it, and what the floor throws back into the shade. Every pixel sends one straight
// line into the solid and asks which way its skin faces there, so the light can go round
// it and the solid can be seen from any height without a key.
use super::*;

const SO_KIND: usize = 0;
const SO_PLACE: usize = 1;
const SO_SIZE: usize = 3;
const SO_WIDTH: usize = 4;
const SO_TURN: usize = 5;
const SO_ABOVE: usize = 6;
const SO_SPIN: usize = 7;
// Light
const SO_FROM: usize = 8;
const SO_FRONT: usize = 9;
const SO_SOFT: usize = 10;
const SO_REACH: usize = 11;
const SO_GLOSS: usize = 12;
const SO_RIM: usize = 13;
const SO_BOUNCE: usize = 14;
// Colours
const SO_LIGHT: usize = 15;
const SO_MIDDLE: usize = 19;
const SO_SHADE: usize = 23;
const SO_CORE: usize = 27;
const SO_THROWN: usize = 31;
const SO_OPACITY: usize = 35;
const SO_SHOW: usize = 36;
const EGG: i32 = 0;
const BALL: i32 = 1;
const CONE: i32 = 2;
const CYLINDER: i32 = 3;
const CUBE: i32 = 4;

type V3 = [f32; 3];
#[inline(always)]
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline(always)]
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-9);
    [a[0] / l, a[1] / l, a[2] / l]
}
#[inline(always)]
fn long2(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Where a line from `o` on along `d` (a unit long) first meets the skin of the solid, two
/// units tall and `wide` times as wide as it is by nature, and which way that faces (not
/// brought to a unit's length): worked out at once, not felt for step by step.
#[inline(always)]
pub(crate) fn meets(kind: i32, wide: f32, o: V3, d: V3) -> Option<(f32, V3)> {
    let at = |t: f32| [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
    // The line's way past the upright axis: its distance from that, squared, is
    // `far` + 2 `near` t + `turn` t t.
    let (far, near, turn) = (o[0] * o[0] + o[2] * o[2], o[0] * d[0] + o[2] * d[2], d[0] * d[0] + d[2] * d[2]);
    // The first of `a` t t + 2 `b` t + `c` = 0, and the other.
    let roots = |a: f32, b: f32, c: f32| {
        let under = b * b - a * c;
        if under < 0.0 {
            return None;
        }
        // (One of the two taken from their product, so that neither is a difference of
        // two numbers nearly the same.)
        let q = -(b + under.sqrt().copysign(b));
        let (one, two) = (if a.abs() > 1e-12 { q / a } else { f32::INFINITY }, if q.abs() > 1e-20 { c / q } else { 0.0 });
        Some((one.min(two), one.max(two)))
    };
    match kind {
        EGG => {
            // A ball whose crown is the narrower the higher: r r (1 + NARROW y) a + y y = 1.
            const NARROW: f32 = 0.24;
            let a = 1.0 / (0.757 * wide * 0.757 * wide);
            // It lies within the one that is as wide all the way up as at its foot. From
            // where the line comes into that on, the sum only bends upward, so each step
            // straight down its slope comes nearer to the egg and never into it.
            let round = a * (1.0 - NARROW);
            let (mut t, out) = roots(turn * round + d[1] * d[1], near * round + o[1] * d[1], far * round + o[1] * o[1] - 1.0)?;
            let mut met = false;
            // (Once out of that again it has come past the egg.)
            while t <= out {
                let y = o[1] + d[1] * t;
                let (r, slope) = (far + (2.0 * near + turn * t) * t, 2.0 * (near + turn * t));
                let narrow = 1.0 + NARROW * y;
                let f = r * narrow * a + y * y - 1.0;
                if f < 2e-6 {
                    met = true;
                    break;
                }
                let falls = (slope * narrow + r * NARROW * d[1]) * a + 2.0 * y * d[1];
                // Past the nearest it comes to the egg without having met it.
                if falls > -1e-5 {
                    break;
                }
                // (No step so short that it is lost in the rounding.)
                t += (-f / falls).max(1e-6 * (1.0 + t.abs()));
            }
            if !met {
                return None;
            }
            let p = at(t);
            let r = p[0] * p[0] + p[2] * p[2];
            let narrow = 2.0 * a * (1.0 + NARROW * p[1]);
            Some((t, [p[0] * narrow, NARROW * a * r + 2.0 * p[1], p[2] * narrow]))
        }
        BALL => {
            let a = 1.0 / (wide * wide);
            let (t, _) = roots(turn * a + d[1] * d[1], near * a + o[1] * d[1], far * a + o[1] * o[1] - 1.0)?;
            let p = at(t);
            Some((t, [p[0] * a, p[1], p[2] * a]))
        }
        CONE => {
            // Its foot a disc 0.75 across to each side, its point at the top.
            let k = 0.375 * wide;
            let (up, slope) = (1.0 - o[1], k * k);
            let mut best: Option<(f32, V3)> = None;
            if let Some((one, two)) = roots(turn - slope * d[1] * d[1], near + slope * up * d[1], far - slope * up * up) {
                for t in [one, two] {
                    let p = at(t);
                    if t.is_finite() && best.is_none() && p[1] >= -1.0 && p[1] <= 1.0 {
                        best = Some((t, [p[0], slope * (1.0 - p[1]), p[2]]));
                    }
                }
            }
            if d[1] > 1e-6 {
                let t = (-1.0 - o[1]) / d[1];
                let p = at(t);
                if p[0] * p[0] + p[2] * p[2] <= 4.0 * slope && best.is_none_or(|(b, _)| t < b) {
                    best = Some((t, [0.0, -1.0, 0.0]));
                }
            }
            best
        }
        CYLINDER => {
            let across = 0.72 * wide * 0.72 * wide;
            // Where it comes in between the two ends, and where in within the round of it.
            let mut best: Option<(f32, V3)> = None;
            if let Some((t, _)) = roots(turn, near, far - across).filter(|_| turn > 1e-9) {
                let p = at(t);
                if p[1].abs() <= 1.0 {
                    best = Some((t, [p[0], 0.0, p[2]]));
                }
            }
            if d[1].abs() > 1e-6 {
                let end = -d[1].signum();
                let t = (end - o[1]) / d[1];
                let p = at(t);
                if p[0] * p[0] + p[2] * p[2] <= across && best.is_none_or(|(b, _)| t < b) {
                    best = Some((t, [0.0, end, 0.0]));
                }
            }
            best
        }
        CUBE => {
            // In where the last of its three pairs of sides is passed, unless out before.
            let half = [wide, 1.0, wide];
            let (mut come, mut go, mut side) = (f32::NEG_INFINITY, f32::INFINITY, 0);
            for k in 0..3 {
                if d[k].abs() < 1e-7 {
                    if o[k].abs() > half[k] {
                        return None;
                    }
                    continue;
                }
                let (a, b) = ((-half[k] - o[k]) / d[k], (half[k] - o[k]) / d[k]);
                if a.min(b) > come {
                    (come, side) = (a.min(b), k);
                }
                go = go.min(a.max(b));
            }
            if come > go {
                return None;
            }
            let mut n = [0.0; 3];
            n[side] = -d[side].signum();
            Some((come, n))
        }
        _ => {
            // Lying flat, its middle line 0.70 from the upright: no sum gives this one, but
            // how far one is from it is exact, and that far one may go.
            let (large, small) = (0.70 * wide, 0.30 * wide);
            // (Only between the two levels it lies between, and no further from its middle
            // than it goes.)
            let middle = -(o[0] * d[0] + o[1] * d[1] + o[2] * d[2]);
            let (mut t, mut out) = ((middle - wide).max(0.0), middle + wide);
            if d[1].abs() > 1e-6 {
                let (a, b) = ((-small - o[1]) / d[1], (small - o[1]) / d[1]);
                (t, out) = (t.max(a.min(b)), out.min(a.max(b)));
            }
            for _ in 0..96 {
                let p = at(t);
                let round = long2(p[0], p[2]);
                let off = long2(round - large, p[1]);
                if off - small < 2e-5 {
                    let k = (round - large) / round.max(1e-6);
                    return Some((t, [p[0] * k, p[1], p[2] * k]));
                }
                t += off - small;
                if t > out {
                    break;
                }
            }
            None
        }
    }
}

/// Where the light comes from and what each side is painted with.
struct Lit {
    light: V3,
    half: V3,
    thrown: V3,
    soft: f32,
    reach: f32,
    gloss: f32,
    rim: f32,
    bounce: f32,
    colours: [[f32; 4]; 5],
}
impl Lit {
    fn of(v: &[f32], above: f64) -> Lit {
        let colour = |at: usize, or: [f32; 4]| [0, 1, 2, 3].map(|k| clamp(value(v, at + k, or[k]), 0.0, 1.0));
        let part = |at: usize, or: f32, most: f32| clamp(value(v, at, or), 0.0, most) / 100.0;
        let from = outline::radians(f64::from(value(v, SO_FROM, 315.0)));
        let front = outline::radians(clamp(f64::from(value(v, SO_FRONT, 35.0)), -90.0, 90.0));
        // 0 is from the top, and on round with the clock.
        let light = unit([(from.sin() * front.cos()) as f32, (from.cos() * front.cos()) as f32, front.sin() as f32]);
        // What it stands on throws light back: from the side the light does not come from,
        // and from below, which is behind it when it is seen from above.
        let floor = [0.0, -above.cos() as f32, -above.sin() as f32];
        let thrown = unit([-light[0] + 0.9 * floor[0], -light[1] + 0.9 * floor[1], 0.35 * -light[2].abs() + 0.9 * floor[2]]);
        Lit {
            light,
            half: unit([light[0], light[1], light[2] + 1.0]),
            thrown,
            soft: 0.02 + part(SO_SOFT, 40.0, 100.0) * 0.9,
            reach: clamp(value(v, SO_REACH, 0.0), -100.0, 100.0) / 100.0,
            gloss: part(SO_GLOSS, 60.0, 200.0),
            rim: part(SO_RIM, 0.0, 400.0),
            bounce: part(SO_BOUNCE, 60.0, 200.0),
            colours: [
                colour(SO_LIGHT, [1.0, 1.0, 1.0, 1.0]),
                colour(SO_MIDDLE, [0.985, 0.973, 0.824, 1.0]),
                colour(SO_SHADE, [0.047, 0.42, 0.298, 1.0]),
                colour(SO_CORE, [0.02, 0.216, 0.165, 1.0]),
                colour(SO_THROWN, [1.0, 0.902, 0.29, 1.0]),
            ],
        }
    }
    /// The colour of skin that faces `n`, straight.
    #[inline(always)]
    fn on(&self, n: V3) -> [f32; 4] {
        let [light, middle, shade, core, thrown] = self.colours;
        let mix = |a: [f32; 4], b: [f32; 4], t: f32| [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * t);
        let c = dot(n, self.light) + self.reach;
        let lit = smooth01(c / self.soft + 0.5);
        let bright = mix(middle, light, smooth01((c - 0.12) / 0.62));
        // Darkest just past where the light ends; the floor lights the rest a little.
        let far = smooth01((-c - 0.02) / 0.80);
        let dark = mix(core, shade, 0.25 + 0.75 * far);
        let back = dot(n, self.thrown).max(0.0);
        let edge = 1.0 - n[2].abs().min(1.0);
        let dark = mix(dark, thrown, (self.bounce * back * back * (0.22 + 0.78 * edge * edge)).min(0.95) * thrown[3]);
        let mut out = mix(dark, bright, lit);
        if self.gloss > 0.0 {
            let shine = dot(n, self.half).max(0.0);
            let s2 = shine * shine;
            let s8 = s2 * s2 * s2 * s2;
            let glint = (s8 * s8 * s8 * s8 * s8 * self.gloss * lit).min(1.0);
            out = mix(out, [1.0, 1.0, 1.0, out[3]], glint);
        }
        if self.rim > 0.0 {
            // The edge that burns with the light behind it.
            let toward = clamp(n[0] * self.light[0] + n[1] * self.light[1] + 0.35, 0.0, 1.0);
            let e2 = edge * edge;
            let burn = (e2 * e2 * toward * self.rim * 1.6).min(1.0);
            out = mix(out, [light[0], light[1], light[2], out[3]], burn);
        }
        out
    }
}

/// The solid as it stands: how its own axes lie to one who looks at it, and where.
struct Stood {
    kind: i32,
    wide: f32,
    x: f64,
    y: f64,
    /// Pixels to a unit, and how far from (x, y) it can be.
    size: f32,
    far: f32,
    /// From the picture's axes (right, up, towards us) to the solid's own, by rows.
    into: [V3; 3],
}
impl Stood {
    fn of(v: &[f32], area: &Rect, scale: f64) -> Stood {
        let kind = clamp(whole(v, SO_KIND, EGG), 0, 5);
        let wide = clamp(value(v, SO_WIDTH, 100.0), 1.0, 400.0) / 100.0;
        let angle = |at: usize| outline::radians(f64::from(value(v, at, 0.0)));
        let (st, ct) = angle(SO_TURN).sin_cos();
        let (sa, ca) = outline::radians(clamp(f64::from(value(v, SO_ABOVE, 0.0)), 0.0, 90.0)).sin_cos();
        let (ss, cs) = angle(SO_SPIN).sin_cos();
        // Turned back on the picture, then tipped back up, then spun back.
        let turn = [[ct, -st, 0.0], [st, ct, 0.0], [0.0, 0.0, 1.0]];
        let tip = [[1.0, 0.0, 0.0], [0.0, ca, sa], [0.0, -sa, ca]];
        let spin = [[cs, 0.0, ss], [0.0, 1.0, 0.0], [-ss, 0.0, cs]];
        let times = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| {
            let mut c = [[0.0; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    c[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
                }
            }
            c
        };
        let all = times(spin, times(tip, turn));
        let half = match kind {
            EGG => 1.0f32.max(0.77 * wide),
            BALL => 1.0f32.max(wide),
            CONE => long2(1.0, 0.75 * wide),
            CYLINDER => long2(1.0, 0.72 * wide),
            CUBE => long2(1.0, 1.4143 * wide),
            _ => wide,
        };
        Stood {
            kind,
            wide,
            x: area.x + f64::from(value(v, SO_PLACE, 50.0)) / 100.0 * area.w,
            y: area.y + f64::from(value(v, SO_PLACE + 1, 50.0)) / 100.0 * area.h,
            size: (clamp(f64::from(value(v, SO_SIZE, 300.0)), 0.0, 20000.0) * scale * 0.5) as f32,
            far: half,
            into: all.map(|r| r.map(|c| c as f32)),
        }
    }
    #[inline(always)]
    fn inward(&self, p: V3) -> V3 {
        [dot(self.into[0], p), dot(self.into[1], p), dot(self.into[2], p)]
    }
    /// The way the solid's skin faces as one sees it at (x, y), in units; none where one
    /// looks past it.
    #[inline(always)]
    fn met(&self, x: f32, y: f32) -> Option<V3> {
        let from = self.inward([x, y, self.far + 0.05]);
        let way = self.inward([0.0, 0.0, -1.0]);
        let (_, n) = meets(self.kind, self.wide, from, way)?;
        let m = &self.into;
        let n = unit(n);
        let seen = [0, 1, 2].map(|k| m[0][k] * n[0] + m[1][k] * n[1] + m[2][k] * n[2]);
        // (A side one looks straight along is not seen.)
        if seen[2] > 0.0 { Some(seen) } else { None }
    }
}

pub(crate) unsafe extern "C" fn solid_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(v, SO_SHOW, 0) == 1 && value(v, SO_OPACITY, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn solid_reach(v: *const f32, n: i32, _: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(c) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return 0.0 };
    let area = Rect { x: c.box_x, y: c.box_y, w: c.box_width, h: c.box_height };
    let s = Stood::of(v, &area, 1.0);
    let far = f64::from(s.size * s.far);
    let (x, y) = (s.x, s.y);
    let past = [area.x - (x - far), area.y - (y - far), x + far - area.x - area.w, y + far - area.y - area.h].into_iter().fold(0.0, f64::max);
    reach_with(past, 2.0)
}
pub(crate) unsafe extern "C" fn solid_lies(v: *const f32, n: i32, context: *const Context, out: *mut f64) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return LIES_ANYWHERE };
    if clamp(whole(v, SO_SHOW, 0), 0, 1) == 1 {
        return LIES_ANYWHERE;
    }
    let s = Stood::of(v, &box_of(&context, 0, 0), scale_of(&context));
    // (As far as process() looks at it.)
    let half = f64::from(s.far * s.size) + 1.5;
    lies_in(Some(([s.x - half, s.y - half, s.x + half, s.y + half], LIES_BY_ITSELF)), out)
}
pub(crate) unsafe extern "C" fn solid_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let round = clamp(whole(v, SO_KIND, EGG), 0, 5) != CUBE;
    match named(&SOLID_PARAMETERS.0, parameter).to_bytes() {
        b"spin" if round => WFX_CONTROL_DIMMED,
        _ => 0,
    }
}
pub(crate) unsafe extern "C" fn solid_process(pixels: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    let stood = Stood::of(v, &area, scale_of(&context));
    let lit = Lit::of(v, outline::radians(clamp(f64::from(value(v, SO_ABOVE, 0.0)), 0.0, 90.0)));
    let opacity = clamp(value(v, SO_OPACITY, 100.0), 0.0, 100.0) / 100.0;
    let over = clamp(whole(v, SO_SHOW, 0), 0, 1) == 1;
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    let size = stood.size;
    let half = stood.far * size + 1.5;
    let edge = |v: f32, most: i32| clamp(v, 0.0, most as f32) as usize;
    let (x0, x1) = (edge((stood.x as f32 - half).floor(), width), edge((stood.x as f32 + half).ceil(), width));
    let across = x1.saturating_sub(x0);
    let line = |out: &mut [Option<V3>], y: i32| {
        let up = (stood.y - (f64::from(y) + 0.5)) as f32 / size;
        for (x, out) in (x0..).zip(out) {
            let aside = (x as f64 - 0.5 - stood.x) as f32 / size;
            *out = if long2(aside, up) > stood.far + 0.01 { None } else { stood.met(aside, up) };
        }
    };
    for_rows(&context, height, #[inline(always)] |from, to| {
        // This row's skin and that of the rows by it, a pixel more of it at both ends.
        let mut lines = [vec![None; across + 2], vec![None; across + 2], vec![None; across + 2]];
        let mut there = i32::MIN;
        for y in from..to {
            // SAFETY: row y, this worker's.
            let row = unsafe { rows.floats(y, wide * 4) };
            let up = (stood.y - (f64::from(y) + 0.5)) as f32;
            if size < 0.25 || up.abs() > half || across == 0 {
                if !over {
                    row.fill(0.0);
                }
                continue;
            }
            if !over {
                row[..x0 * 4].fill(0.0);
                row[x1 * 4..].fill(0.0);
            }
            if there != y - 1 {
                line(&mut lines[0], y - 1);
                line(&mut lines[1], y);
            } else {
                lines.rotate_left(1);
            }
            line(&mut lines[2], y + 1);
            there = y;
            let [above, here, below] = &lines;
            for (i, p) in row[x0 * 4..x1 * 4].chunks_exact_mut(4).enumerate() {
                if !over {
                    p.fill(0.0);
                }
                let k = i + 1;
                let near = [above[k], here[k - 1], here[k + 1], below[k]];
                let c = match here[k] {
                    Some(n) if near.iter().all(|m| m.is_some_and(|m| dot(m, n) > 0.985)) => lit.on(n),
                    None if near.iter().all(Option::is_none) => continue,
                    _ => {
                        // An edge or a fold: sixteen looks at the pixel instead of one.
                        let mut sum = [0.0f32; 4];
                        for look in 0..16 {
                            let (a, b) = (look % 4, look / 4);
                            let dx = (a as f32 + 0.5) / 4.0 + (b as f32 - 1.5) / 16.0;
                            let dy = (b as f32 + 0.5) / 4.0 - (a as f32 - 1.5) / 16.0;
                            let sx = ((x0 + i) as f64 + f64::from(dx) - stood.x) as f32 / size;
                            let sy = (stood.y - f64::from(y) - f64::from(dy)) as f32 / size;
                            if let Some(n) = stood.met(sx, sy) {
                                let c = lit.on(n);
                                for k in 0..3 {
                                    sum[k] += c[k] * c[3];
                                }
                                sum[3] += c[3];
                            }
                        }
                        if sum[3] <= 0.0 {
                            continue;
                        }
                        [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3], sum[3] / 16.0]
                    }
                };
                let a = c[3] * opacity;
                let under = 1.0 - a;
                for k in 0..3 {
                    p[k] = c[k] * a + p[k] * under;
                }
                p[3] = a + p[3] * under;
            }
        }
    });
    0
}

pub(crate) static SOLID_PARAMETERS: Shared<[Parameter; 25]> = Shared([
    choice(c"kind", c"Solid", c"Egg\nBall\nCone\nCylinder\nCube\nRing", 6, 0),
    point(c"place", c"Place", 50.0, 50.0, None),
    number(c"size", c"Size", 0.0, 20000.0, 300.0, 1.0, Some(c" px"), None),
    number(c"width", c"Width", 1.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    angle(c"turn", c"Turn", 0.0, None),
    number(c"above", c"Seen from Above", 0.0, 90.0, 0.0, 1.0, Some(c"°"), None),
    angle(c"spin", c"Spin", 0.0, None),
    group(c"Light", false),
    angle(c"lightFrom", c"Light From", 315.0, None),
    number(c"front", c"From the Front", -90.0, 90.0, 35.0, 1.0, Some(c"°"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"wraps", c"Reaches Round", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"gloss", c"Gloss", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"rim", c"Burning Edge", 0.0, 400.0, 0.0, 1.0, Some(c" %"), None),
    number(c"bounce", c"Floor Light", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Colours", false),
    color(c"light", c"Lit", 1.0, 1.0, 1.0, 1.0),
    color(c"middle", c"Lit Aslant", 0.985, 0.973, 0.824, 1.0),
    color(c"shade", c"Shade", 0.047, 0.42, 0.298, 1.0),
    color(c"core", c"Darkest", 0.02, 0.216, 0.165, 1.0),
    color(c"thrown", c"Floor Light", 1.0, 0.902, 0.29, 1.0),
    group_end(),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"show", c"Show", c"Alone\nOver the Layer", 2, 0),
]);
pub(crate) static SOLID_HELP: Shared<[*const c_char; 25]> = Shared([
    c"Which solid stands there".as_ptr(),
    c"Where its middle is".as_ptr(),
    c"How tall it is, in layer pixels".as_ptr(),
    c"How wide it is, of what it is by nature".as_ptr(),
    c"Turns it on the picture".as_ptr(),
    c"How high one looks at it from: 0 is level with it, 90 straight down on it".as_ptr(),
    c"Turns it about its own axis, as on a potter's wheel".as_ptr(),
    std::ptr::null(),
    c"The side the light comes from: 0 above, 90 the right".as_ptr(),
    c"How far the light comes from our side: 90 is from right behind us, below 0 it stands behind the solid".as_ptr(),
    c"How soft the edge is where the light ends".as_ptr(),
    c"How far round the solid the light gets; below 0 it leaves more in the shade".as_ptr(),
    c"How strongly the light glints on it".as_ptr(),
    c"How brightly its edge burns on the side of the light, as against a lamp behind it".as_ptr(),
    c"How much light what it stands on throws back into its shade".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Its colour where the light falls straight on it".as_ptr(),
    c"Its colour where the light only grazes it".as_ptr(),
    c"Its colour in the shade".as_ptr(),
    c"Its colour where the shade is darkest, just past the light".as_ptr(),
    c"The colour of the light thrown back at it".as_ptr(),
    std::ptr::null(),
    c"How strongly it shows".as_ptr(),
    c"It alone, or it over the layer".as_ptr(),
]);
