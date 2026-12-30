//! A gradient's colours, where an outline covers something and nowhere else.
//!
//! crossings.rs fills an outline of one colour by itself. One with a gradient went to
//! tiny-skia still, which looks for each pixel's stop and fetches that stop's eight
//! numbers one pixel at a time, and goes through a row of functions for every few
//! pixels. In the dearest scenes a fifth of all there was to do was that: the light in
//! a sky, the shadow of a bird, a background from one colour to another.
//!
//! Here sixteen pixels of a row are worked out side by side, and those between the same
//! two stops -- nearly always all sixteen -- share their numbers. A gradient that goes
//! straight down has one colour a row, one that goes straight across the same row all
//! the way down: neither is worked out again.
//!
//! The colours are tiny-skia's to the last bit, drawing on the whole frame: the same
//! numbers from the same stops (shaders/gradient.rs, linear_gradient.rs and
//! radial_gradient.rs of its source), the same steps in the same order for each pixel
//! (pipeline/lowp.rs). What its numbers could not hold is left to it. (Of a strip it
//! counts from the strip's corner, and has a step more or less here and there; here a
//! pixel is where it is in the frame, and has the same colour in any strip.)

use tiny_skia::{Color, Point, Transform as Sk};
use wavy_gpu::Ramp;

use crate::crossings::{Colours, FEW};
use crate::seen::{mask, pick};

/// Shorter than this, a gradient is no gradient to tiny-skia.
const SHORTEST: f32 = 1.0 / 32768.0;
/// Stops no further from evenly spaced than this are, to tiny-skia.
const NEARLY: f32 = 1.0 / 4096.0;
/// Past this its numbers may come to more than there are, or to none.
const MOST: f32 = 1e15;
/// An alpha that goes up or down faster than this may come out past 255.
const STEEPEST: f32 = 8000.0;

/// What lies between two stops: each channel is `by` times how far along, and `and`.
#[derive(Clone, Copy, Debug)]
struct Part {
    from: f32,
    by: [f32; 4],
    and: [f32; 4],
}

/// A gradient that lies flat, before it is known on which strip of the frame.
#[derive(Clone, Debug)]
pub(crate) struct Flat {
    round: bool,
    /// What takes its own space to the frame.
    lies: Sk,
    /// What takes its own space to how far along it is, or how far from its middle.
    unit: Sk,
    /// Whether nothing lies before its start or past its end.
    held: bool,
    opaque: bool,
    parts: Vec<Part>,
}

impl Flat {
    /// None where tiny-skia makes something else of it, or it had better be left to it.
    pub(crate) fn of(ramp: &Ramp, lies: &Sk) -> Option<Flat> {
        let mut stops = Vec::with_capacity(ramp.stops.len() + 2);
        for &(at, c) in &ramp.stops {
            let c = Color::from_rgba(c[0], c[1], c[2], c[3]).unwrap_or(Color::BLACK);
            stops.push((at, [c.red(), c.green(), c.blue(), c.alpha()]));
        }
        if stops.len() < 2 || !stops.iter().all(|s| (0.0..=1.0).contains(&s.0)) {
            return None;
        }
        let from = Point::from_xy(ramp.from[0], ramp.from[1]);
        let unit = if ramp.round {
            if !(ramp.reach > SHORTEST && ramp.reach.is_finite()) {
                return None;
            }
            let by = 1.0 / ramp.reach;
            Sk::from_translate(-from.x, -from.y).post_scale(by, by)
        } else {
            let mut way = Point::from_xy(ramp.to[0], ramp.to[1]) - from;
            let long = way.length();
            if !(long > SHORTEST && long.is_finite()) {
                return None;
            }
            let by = 1.0 / long;
            way.scale(by);
            // Turned about its start until it goes straight across, and put to nought.
            let (sin, cos) = (-way.y, way.x);
            let rest = 1.0 - cos;
            let turned = Sk::from_row(cos, sin, -sin, cos, sin * from.y + rest * from.x, -sin * from.x + rest * from.y);
            turned.post_translate(-from.x, -from.y).post_scale(by, by)
        };
        let opaque = stops.iter().all(|s| s.1[3] == 1.0);
        let (parts, held) = parts(stops);
        let steep = parts.iter().any(|p| !(p.by[3].abs() + p.and[3].abs() < STEEPEST));
        (!steep).then_some(Flat { round: ramp.round, lies: *lies, unit, held, opaque, parts })
    }

    /// Its colours for a picture whose top left is at frame pixel (left, top).
    pub(crate) fn at(&self, left: f32, top: f32) -> Option<FlatAt<'_>> {
        let there = self.lies.invert()?.post_concat(self.unit);
        let back = [there.sx, there.kx, there.tx, there.ky, there.sy, there.ty];
        back.iter().all(|v| v.abs() <= MOST).then_some(FlatAt { flat: self, back, at: [left, top] })
    }
}

/// What lies between each two stops, and whether nothing is asked for past the ends, as
/// tiny-skia has it: from two stops or more, in order.
fn parts(mut stops: Vec<(f32, [f32; 4])>) -> (Vec<Part>, bool) {
    let (before, after) = (stops[0].0 != 0.0, stops[stops.len() - 1].0 != 1.0);
    if before {
        stops.insert(0, (0.0, stops[0].1));
    }
    if after {
        stops.push((1.0, stops[stops.len() - 1].1));
    }
    let all = stops.len();
    let first = usize::from(!before);
    let (mut last, mut even) = (0.0, true);
    let step = stops[first].0 - last;
    for (k, stop) in stops.iter_mut().enumerate().skip(first) {
        let at = if k + 1 == all { 1.0 } else { 1f32.min(stop.0).max(last) };
        even &= (step - (at - last)).abs() <= NEARLY;
        stop.0 = at;
        last = at;
    }
    if let [(_, one), (_, two)] = stops[..] {
        return (vec![Part { from: 0.0, by: std::array::from_fn(|c| two[c] - one[c]), and: one }], even);
    }
    // The stops put before and after are left out again where they change nothing.
    let from = usize::from(stops[0].1 == stops[1].1);
    let to = if stops[all - 2].1 == stops[all - 1].1 { all - 2 } else { all - 1 };
    let whole = |from: f32, c: [f32; 4]| Part { from, by: [0.0; 4], and: c };
    let mut parts = vec![whole(0.0, stops[from].1)];
    for k in from..to {
        let ((a, one), (b, two)) = (stops[k], stops[k + 1]);
        if a < b {
            let by = std::array::from_fn(|c| (two[c] - one[c]) / (b - a));
            parts.push(Part { from: a, by, and: std::array::from_fn(|c| one[c] - by[c] * a) });
        }
    }
    parts.push(whole(stops[to].0, stops[to].1));
    (parts, even)
}

/// The same for one strip of the frame.
pub(crate) struct FlatAt<'a> {
    flat: &'a Flat,
    /// What takes a pixel of the frame back to how far along it is: two rows.
    back: [f32; 6],
    at: [f32; 2],
}

/// The last part that begins no further on than `t`; the first begins before anything.
#[inline(always)]
fn part_at(parts: &[Part], t: f32) -> usize {
    let mut at = 0;
    for (k, part) in parts.iter().enumerate().skip(1) {
        at = if t >= part.from { k } else { at };
    }
    at
}

impl Colours for FlatAt<'_> {
    const FRACTIONS: bool = false;

    #[inline(always)]
    fn hide(&self) -> bool {
        // (Of a round one tiny-skia does not say so.)
        self.flat.opaque && !self.flat.round
    }

    #[inline(always)]
    fn opaque(&self) -> bool {
        self.flat.opaque
    }

    #[inline(always)]
    fn even(&self) -> bool {
        !self.flat.round && self.back[0] == 0.0
    }

    #[inline(always)]
    fn alike(&self) -> bool {
        !self.flat.round && self.back[1] == 0.0
    }

    #[inline(always)]
    fn few(&self, y: usize, x: usize, out: &mut [u32; FEW]) {
        let Flat { round, held, opaque, ref parts, .. } = *self.flat;
        let [sx, kx, tx, ky, sy, ty] = self.back;
        let (x, y) = (self.at[0] + x as f32, self.at[1] + y as f32 + 0.5);
        let (across, down) = (y * kx + tx, y * sy + ty);
        let mut t = [0f32; FEW];
        if round {
            for (k, t) in t.iter_mut().enumerate() {
                let x = x + (k as f32 + 0.5);
                let (u, v) = (x * sx + across, x * ky + down);
                *t = (u * u + v * v).sqrt();
            }
        } else {
            for (k, t) in t.iter_mut().enumerate() {
                let x = x + (k as f32 + 0.5);
                *t = x * sx + across;
            }
        }
        if held {
            for t in &mut t {
                *t = if *t > 0.0 { *t } else { 0.0 };
                *t = if *t < 1.0 { *t } else { 1.0 };
            }
        }
        // Between which stops they lie: from the least far along to the furthest.
        let (first, last) = if parts.len() == 1 {
            (0, 0)
        } else {
            let (least, most) = if round {
                // (Of what is not below nought the bits are in the same order.)
                let ends = t.iter().map(|t| t.to_bits()).fold((u32::MAX, 0), |(a, b), t| (a.min(t), b.max(t)));
                (f32::from_bits(ends.0), f32::from_bits(ends.1))
            } else if t[0] <= t[FEW - 1] {
                (t[0], t[FEW - 1])
            } else {
                (t[FEW - 1], t[0])
            };
            (part_at(parts, least), part_at(parts, most))
        };
        // Channel by channel, each held to 0 to 255 as it is made.
        let channel = |c: usize| {
            let mut v = [0f32; FEW];
            let (by, and) = (parts[first].by[c], parts[first].and[c]);
            for k in 0..FEW {
                v[k] = t[k] * by + and;
            }
            for part in &parts[first + 1..last + 1] {
                let (by, and) = (part.by[c], part.and[c]);
                for k in 0..FEW {
                    v[k] = pick(mask(t[k] >= part.from), t[k] * by + and, v[k]);
                }
            }
            let mut whole = [0u32; FEW];
            for k in 0..FEW {
                let v = if v[k] > 0.0 { v[k] } else { 0.0 };
                let v = if v < 1.0 { v } else { 1.0 };
                // SAFETY: from 0.5 to 255.5.
                whole[k] = unsafe { (v * 255.0 + 0.5).to_int_unchecked::<i32>() as u32 };
            }
            whole
        };
        let (r, g, b) = (channel(0), channel(1), channel(2));
        if opaque {
            for k in 0..FEW {
                out[k] = 255 << 24 | r[k] | g[k] << 8 | b[k] << 16;
            }
        } else {
            let a = channel(3);
            for k in 0..FEW {
                let by = |v: u32| (v * a[k] + 255) >> 8;
                out[k] = by(r[k]) | by(g[k]) << 8 | by(b[k]) << 16 | a[k] << 24;
            }
        }
    }
}
