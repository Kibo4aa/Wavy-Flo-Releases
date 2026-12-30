//! Where a shape's ink lies in the frame. Laid flat, what takes the layer there
//! takes its gradient with it, and tiny-skia paints with that. Seen in perspective
//! nothing tiny-skia knows does: the gradient's colours crowd together the further
//! the layer turns away. There every pixel is taken back to the layer's own space
//! and asked what the gradient is at that place; the card's stage does the same
//! (stage.rs).

use std::sync::Arc;

use tiny_skia::{FilterQuality, FillRule, IntSize, Paint, Pattern, Pixmap, PixmapMut, Shader, SpreadMode, Transform as Sk};
use wavy_gpu::Ramp;
use wavy_lanes::at_best;

use crate::crossings::{Colours, Lines, Within, FEW};
use crate::pixels::round8;
use crate::ramps::Flat;
use crate::shapegradient::Ink;
use crate::Placed;

/// What takes a layer's own space, its inks' too, to the frame.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Lies {
    Flat(Sk),
    /// In perspective: what takes a pixel of the frame back, rows of a 3 x 3.
    Seen([f64; 9]),
}

impl Lies {
    pub(crate) fn of(place: &Placed) -> Lies {
        if place.is_affine() {
            return Lies::Flat(place.affine());
        }
        let m = place.rows();
        let [a, b, c, d, e, f, g, h, i] = m;
        // In 3D but facing the camera squarely, it is only larger or smaller there.
        if (g.abs() + h.abs()) * 1e11 <= i.abs() {
            return Lies::Flat(Sk::from_row((a / i) as f32, (d / i) as f32, (b / i) as f32, (e / i) as f32, (c / i) as f32, (f / i) as f32));
        }
        // (Seen edge on there is no way back, and nothing of it to be painted.)
        let back = crate::raster::invert3(&[[a, b, c], [d, e, f], [g, h, i]]);
        back.map_or(Lies::Flat(Sk::from_scale(0.0, 0.0)), |[p, q, r]| Lies::Seen([p[0], p[1], p[2], q[0], q[1], q[2], r[0], r[1], r[2]]))
    }

    /// What takes a pixel, counted from the corner of box `b` of the frame, back.
    pub(crate) fn back(&self, b: [u32; 4]) -> Option<[f32; 9]> {
        match self {
            Lies::Flat(t) => {
                let (x, y) = (b[0] as f32, b[1] as f32);
                t.invert().map(|t| [t.sx, t.kx, t.sx * x + t.kx * y + t.tx, t.ky, t.sy, t.ky * x + t.sy * y + t.ty, 0.0, 0.0, 1.0])
            }
            Lies::Seen(m) => {
                let (x, y) = (f64::from(b[0]), f64::from(b[1]));
                let (w, h) = (f64::from(b[2].saturating_sub(b[0])), f64::from(b[3].saturating_sub(b[1])));
                let mut m = *m;
                m.chunks_exact_mut(3).for_each(|r| r[2] += r[0] * x + r[1] * y);
                // Of about one's depth, for the card's numbers to hold it.
                let most = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().map(|(x, y)| (m[6] * x + m[7] * y + m[8]).abs()).fold(0.0, f64::max);
                (most > 0.0 && most.is_finite()).then(|| m.map(|v| (v / most) as f32))
            }
        }
    }
}

/// An ink where it lies, as it is painted with here.
pub(crate) enum Brush {
    /// One colour, or a gradient that lies flat: with the numbers its colours are worked
    /// out from here, where they are.
    Even(Paint<'static>, Option<Flat>),
    /// A gradient in perspective, and what takes a pixel back to it.
    Seen(Arc<Ramp>, [f64; 9]),
}

impl Brush {
    pub(crate) fn new(ink: &Ink, lies: &Lies) -> Brush {
        if let (Ink::Ramp(ramp), Lies::Seen(back)) = (ink, lies) {
            return Brush::Seen(ramp.clone(), *back);
        }
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        if let Some(shader) = ink.shader() {
            paint.shader = shader;
        }
        let mut flat = None;
        if let Lies::Flat(t) = lies {
            paint.shader.transform(*t);
            if let (Ink::Ramp(ramp), Shader::LinearGradient(_) | Shader::RadialGradient(_)) = (ink, &paint.shader) {
                flat = Flat::of(ramp, t);
            }
        }
        Brush::Even(paint, flat)
    }

    /// Whether its colours are the same wherever the picture it is drawn on begins.
    pub(crate) fn goes_by_the_frame(&self) -> bool {
        match self {
            Brush::Even(paint, flat) => matches!(paint.shader, Shader::SolidColor(_)) || flat.as_ref().is_some_and(|f| f.at(0.0, 0.0).is_some()),
            Brush::Seen(..) => true,
        }
    }

    /// An outline that lies in the frame filled with it on a picture whose top left
    /// is at frame pixel (left, top); only within another, or beyond it.
    pub(crate) fn fill(&self, onto: &mut PixmapMut, lines: &Lines, left: f32, top: f32, within: Within) {
        let rule = FillRule::Winding;
        match self {
            Brush::Even(paint, flat) => {
                let done = flat.as_ref().and_then(|f| f.at(left, top)).is_some_and(|colours| lines.fill_in(onto, &colours, rule, (left, top), within));
                if !done {
                    lines.fill(onto, paint, rule, (left, top), within);
                }
            }
            Brush::Seen(ramp, back) => {
                let Some(colours) = SeenAt::of(ramp, back, [f64::from(left), f64::from(top)]) else { return };
                if lines.fill_in(onto, &colours, rule, (left, top), within) {
                    return;
                }
                let Some(b) = lines.reach() else { return };
                let (w, h) = (onto.width() as f32, onto.height() as f32);
                let over = [b.left().max(left), b.top().max(top), b.right().min(left + w), b.bottom().min(top + h)];
                self.over_what(over, Sk::identity(), Some(lines), |paint| lines.fill(onto, paint, rule, (left, top), within));
            }
        }
    }

    /// Its paint for what covers no more than the box `over` of the frame, drawn
    /// there through `by`. Nothing is drawn where there is none.
    pub(crate) fn over(&self, over: [f32; 4], by: Sk, draw: impl FnOnce(&Paint)) {
        self.over_what(over, by, None, draw);
    }

    /// The same for what is no more than an outline, which lies in the frame, filled:
    /// of a slanting shape's box most may lie beside it, and has no colour made.
    fn over_what(&self, over: [f32; 4], by: Sk, lines: Option<&Lines>, draw: impl FnOnce(&Paint)) {
        let (ramp, back) = match self {
            Brush::Even(paint, _) => return draw(paint),
            Brush::Seen(ramp, back) => (ramp, back),
        };
        // (A pixel round it, for its edges.)
        let [x0, y0, x1, y1] = [over[0].floor() - 1.0, over[1].floor() - 1.0, over[2].ceil() + 1.0, over[3].ceil() + 1.0];
        if !(x1 > x0 && y1 > y0) {
            return;
        }
        let (wide, high) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let Some(before) = by.invert() else { return };
        let mut colours = BESIDE.take();
        colours.resize(wide * high * 4, 0);
        let spans = lines.map(|lines| spans(lines, [x0, y0], wide, high));
        coloured(ramp, back, &mut colours, wide, [f64::from(x0), f64::from(y0)], spans.as_deref());
        let Some(colours) = IntSize::from_wh(wide as u32, high as u32).and_then(|size| Pixmap::from_vec(colours, size)) else { return };
        let lies = Sk::from_translate(x0, y0).post_concat(before);
        draw(&Paint { anti_alias: true, shader: Pattern::new(colours.as_ref(), SpreadMode::Pad, FilterQuality::Nearest, 1.0, lies), ..Paint::default() });
        BESIDE.set(colours.take());
    }
}

thread_local! {
    /// The memory the colours are made in, for the next shape's: what no shape
    /// covers is left there as it was, and never read.
    static BESIDE: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Which columns of each row of a box, its corner at frame pixel `at`, an outline may
/// touch filled: from the furthest left to the furthest right it comes in that row, a
/// pixel round it for its edges.
fn spans(lines: &Lines, at: [f32; 2], wide: usize, high: usize) -> Vec<[usize; 2]> {
    let mut far = vec![[f32::INFINITY, f32::NEG_INFINITY]; high];
    for [x0, y0, x1, y1] in lines.each() {
        let (p, q) = if y0 <= y1 { ([x0, y0], [x1, y1]) } else { ([x1, y1], [x0, y0]) };
        let (x, y) = ([p[0] - at[0], q[0] - at[0]], [p[1] - at[1], q[1] - at[1]]);
        let slope = if y[1] > y[0] { (x[1] - x[0]) / (y[1] - y[0]) } else { 0.0 };
        let rows = (y[0] - 1.0).max(0.0) as usize..((y[1] + 2.0).max(0.0) as usize).min(high);
        for (row, far) in far.iter_mut().enumerate().take(rows.end).skip(rows.start) {
            // (Between the two ends whatever a steep slope is rounded to.)
            let x_at = |down: f32| if down <= y[0] { x[0] } else if down >= y[1] { x[1] } else { (x[0] + (down - y[0]) * slope).clamp(x[0].min(x[1]), x[0].max(x[1])) };
            // A flat one, and either end of any, is all in its row.
            let (a, b) = (x_at(row as f32 - 1.0), x_at(row as f32 + 2.0));
            let (a, b) = if slope == 0.0 { (x[0], x[1]) } else { (a, b) };
            *far = [far[0].min(a).min(b), far[1].max(a).max(b)];
        }
    }
    let held = |x: f32| x.clamp(0.0, wide as f32) as usize;
    far.into_iter().map(|[a, b]| if a <= b { [held((a - 1.0).floor()), held((b + 2.0).ceil())] } else { [0, 0] }).collect()
}

/// The gradient at the pixels of a picture `wide` across whose top left is at frame
/// pixel `at`: at every one, or in each row only from column to column (`spans`).
fn coloured(ramp: &Ramp, back: &[f64; 9], onto: &mut [u8], wide: usize, at: [f64; 2], spans: Option<&[[usize; 2]]>) {
    let Some(seen) = SeenAt::of(ramp, back, at) else { return onto.fill(0) };
    for (row, out) in onto.chunks_exact_mut(wide * 4).enumerate() {
        let [from, to] = spans.map_or([0, wide], |s| s[row]);
        let out = &mut out[from * 4..to.max(from) * 4];
        at_best(
            #[inline(always)]
            || {
                for (lot, out) in out.chunks_mut(FEW * 4).enumerate() {
                    let mut few = [0; FEW];
                    seen.few(row, from + lot * FEW, &mut few);
                    for (out, few) in out.chunks_exact_mut(4).zip(&few) {
                        out.copy_from_slice(&few.to_le_bytes());
                    }
                }
            },
        );
    }
}

/// A gradient in perspective on a picture whose top left is at frame pixel `at`.
struct SeenAt<'a> {
    ramp: &'a Ramp,
    /// What takes a pixel of the frame back to it.
    back: &'a [f64; 9],
    at: [f64; 2],
    from: [f64; 2],
    way: [f64; 2],
    per_long: f64,
    per_reach: f64,
    opaque: bool,
}

impl<'a> SeenAt<'a> {
    /// None for one of no colour.
    fn of(ramp: &'a Ramp, back: &'a [f64; 9], at: [f64; 2]) -> Option<SeenAt<'a>> {
        ramp.stops.first()?;
        let (from, way) = (ramp.from.map(f64::from), [f64::from(ramp.to[0]) - f64::from(ramp.from[0]), f64::from(ramp.to[1]) - f64::from(ramp.from[1])]);
        let long = way[0] * way[0] + way[1] * way[1];
        let opaque = ramp.stops.iter().all(|s| s.1[3] == 1.0);
        Some(SeenAt { ramp, back, at, from, way, per_long: 1.0 / long, per_reach: 1.0 / f64::from(ramp.reach), opaque })
    }
}

impl Colours for SeenAt<'_> {
    const FRACTIONS: bool = true;

    #[inline(always)]
    fn hide(&self) -> bool {
        false
    }

    #[inline(always)]
    fn opaque(&self) -> bool {
        self.opaque
    }

    #[inline(always)]
    fn few(&self, y: usize, x: usize, out: &mut [u32; FEW]) {
        let [a, b, c, d, e, f, g, h, i] = *self.back;
        let (from, way) = (self.from, self.way);
        let (left, y) = (self.at[0] + x as f64, self.at[1] + y as f64 + 0.5);
        let (along, down, deep) = (b * y + c, e * y + f, h * y + i);
        let mut t = [0f32; FEW];
        for (column, t) in t.iter_mut().enumerate() {
            let x = left + column as f64 + 0.5;
            // (Divided once, not three times: a last bit of 53, of which 24 are kept.)
            let per_ahead = 1.0 / (g * x + deep);
            let (u, v) = ((a * x + along) * per_ahead - from[0], (d * x + down) * per_ahead - from[1]);
            *t = if self.ramp.round { (u * u + v * v).sqrt() * self.per_reach } else { (u * way[0] + v * way[1]) * self.per_long } as f32;
        }
        let [r, g, b, a] = colours_at(&self.ramp.stops, self.ramp.stops[0].1, &t);
        for (k, out) in out.iter_mut().enumerate() {
            let byte = [r[k] * a[k], g[k] * a[k], b[k] * a[k], a[k]].map(|v| u32::from(round8(v)));
            *out = byte[0] | byte[1] << 8 | byte[2] << 16 | byte[3] << 24;
        }
    }
}

/// Every bit set where it is so, or none.
#[inline(always)]
pub(crate) fn mask(so: bool) -> u32 {
    u32::from(so).wrapping_neg()
}

/// `a` where every bit of `on` is set, `b` where none is.
#[inline(always)]
pub(crate) fn pick(on: u32, a: f32, b: f32) -> f32 {
    f32::from_bits(a.to_bits() & on | b.to_bits() & !on)
}

/// A gradient's colours so much of the way each, channel by channel and not
/// premultiplied, as the card has them; `first` its first stop's.
#[inline(always)]
fn colours_at(stops: &[(f32, [f32; 4])], first: [f32; 4], t: &[f32; FEW]) -> [[f32; FEW]; 4] {
    let mut colours = first.map(|v| [v; FEW]);
    let mut on = [u32::MAX; FEW];
    for both in stops.windows(2) {
        let ((a, one), (b, two)) = (both[0], both[1]);
        // Past `a`: between the two, or `two` itself. Not there yet, it stays as it is.
        let (mut k, mut within) = ([0f32; FEW], [0u32; FEW]);
        for at in 0..FEW {
            on[at] &= mask(!(t[at] < a));
            within[at] = mask(t[at] < b);
            k[at] = (t[at] - a) / (b - a);
        }
        for ((colours, one), two) in colours.iter_mut().zip(one).zip(two) {
            for at in 0..FEW {
                colours[at] = pick(on[at], pick(within[at], one + (two - one) * k[at], two), colours[at]);
            }
        }
    }
    colours
}

#[cfg(test)]
mod tests {
    use wavy_core::project::frame::Frames;
    use wavy_core::project::{slot, Json, Layer, Object, Scene};

    use super::*;
    use crate::follow_tests::shape;
    use crate::shapegradient::{self, ShapeGradient, LINEAR, RADIAL};
    use crate::{staged, Renderer};

    /// Pixel by pixel, as it was first written: what the lots must come to.
    fn plainly(ramp: &Ramp, back: &[f64; 9], onto: &mut [u8], wide: usize, left: f64, top: f64) {
        let [a, b, c, d, e, f, g, h, i] = *back;
        let (from, way) = (ramp.from.map(f64::from), [f64::from(ramp.to[0]) - f64::from(ramp.from[0]), f64::from(ramp.to[1]) - f64::from(ramp.from[1])]);
        let long = way[0] * way[0] + way[1] * way[1];
        for (row, out) in onto.chunks_exact_mut(wide * 4).enumerate() {
            let y = top + row as f64 + 0.5;
            let (along, down, deep) = (b * y + c, e * y + f, h * y + i);
            for (column, out) in out.chunks_exact_mut(4).enumerate() {
                let x = left + column as f64 + 0.5;
                let ahead = g * x + deep;
                let (u, v) = ((a * x + along) / ahead - from[0], (d * x + down) / ahead - from[1]);
                let t = if ramp.round { u.hypot(v) / f64::from(ramp.reach) } else { (u * way[0] + v * way[1]) / long };
                let [r, g, b, a] = colour_at(&ramp.stops, t as f32);
                for (out, v) in out.iter_mut().zip([r * a, g * a, b * a, a]) {
                    *out = (v * 255.0 + 0.5) as u8;
                }
            }
        }
    }

    fn colour_at(stops: &[(f32, [f32; 4])], t: f32) -> [f32; 4] {
        let Some(mut c) = stops.first().map(|s| s.1) else { return [0.0; 4] };
        for both in stops.windows(2) {
            let ((a, one), (b, two)) = (both[0], both[1]);
            if t < a {
                break;
            }
            c = two;
            if t < b {
                let k = (t - a) / (b - a);
                c = std::array::from_fn(|at| one[at] + (two[at] - one[at]) * k);
            }
        }
        c
    }

    /// Numbers that look like none in particular, the same every time.
    struct Any(u64);
    impl Any {
        fn one(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 40) as f64 / f64::from(1 << 24)
        }
        fn between(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.one()
        }
    }

    fn any_ramp(any: &mut Any, round: bool) -> Ramp {
        let mut at: Vec<f32> = (0..1 + (any.one() * 5.0) as usize).map(|_| any.one() as f32).collect();
        at.sort_by(f32::total_cmp);
        // Two at the same place, now and then: a hard edge.
        if at.len() > 2 && any.one() < 0.3 {
            at[1] = at[2];
        }
        let stops = at.into_iter().map(|t| (t, std::array::from_fn(|_| any.one() as f32))).collect();
        let mut p = |far: f64| any.between(-far, far) as f32;
        Ramp { round, from: [p(200.0), p(200.0)], to: [p(300.0), p(300.0)], reach: p(200.0).abs() + 1.0, stops }
    }

    fn any_way_back(any: &mut Any) -> [f64; 9] {
        std::array::from_fn(|k| match k {
            0 | 4 => any.between(0.3, 3.0),
            1 | 3 => any.between(-1.5, 1.5),
            2 | 5 => any.between(-300.0, 100.0),
            8 => any.between(0.4, 1.5),
            _ => any.between(-0.004, 0.004),
        })
    }

    /// Sixteen at once they are what they are one at a time.
    #[test]
    fn the_same_colours_side_by_side() {
        let mut any = Any(11);
        for case in 0..400 {
            let (ramp, back) = (any_ramp(&mut any, case % 2 == 1), any_way_back(&mut any));
            let (wide, high) = (1 + (any.one() * 90.0) as usize, 20);
            let at = [any.between(-50.0, 900.0).floor(), any.between(-50.0, 500.0).floor()];
            let (mut one, mut lots) = (vec![1u8; wide * high * 4], vec![2u8; wide * high * 4]);
            plainly(&ramp, &back, &mut one, wide, at[0], at[1]);
            coloured(&ramp, &back, &mut lots, wide, at, None);
            assert!(one == lots, "case {case}: {ramp:?} seen through {back:?} from {at:?}");
        }
    }

    /// A shape filled with only the colours made it may touch is what it is with
    /// every one: any outline, straight or curved, beyond the picture too.
    #[test]
    fn no_colour_is_missing() {
        let mut any = Any(5);
        for case in 0..300 {
            let (ramp, back) = (any_ramp(&mut any, case % 2 == 1), any_way_back(&mut any));
            let mut path = tiny_skia::PathBuilder::new();
            let far = [3.0, 40.0, 260.0][case % 3];
            let mid = (any.between(0.0, 160.0), any.between(0.0, 120.0));
            let mut p = || ((mid.0 + any.between(-far, far)) as f32, (mid.1 + any.between(-far, far)) as f32);
            for turn in 0..2 {
                let a = p();
                path.move_to(a.0, a.1);
                for step in 0..4 {
                    let (a, b, c) = (p(), p(), p());
                    match (case + turn + step) % 4 {
                        0 => path.line_to(a.0, a.1),
                        1 => path.quad_to(a.0, a.1, b.0, b.1),
                        2 => path.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1),
                        _ => path.line_to(a.0, mid.1 as f32),
                    }
                }
                path.close();
            }
            let Some(path) = path.finish() else { continue };
            let brush = Brush::Seen(Arc::new(ramp), back);
            let (mut near, mut all) = (Pixmap::new(160, 120).expect("a picture"), Pixmap::new(160, 120).expect("a picture"));
            // (Whatever lay in the memory they are made in.)
            BESIDE.set(vec![0x5a; 400 * 400 * 4]);
            let lines = crate::crossings::lines_of(&path, Sk::identity()).expect("lines");
            brush.over_what([0.0, 0.0, 160.0, 120.0], Sk::identity(), Some(&lines), |paint| lines.fill(&mut near.as_mut(), paint, FillRule::Winding, (0.0, 0.0), None));
            let path = crate::bands::device_lines(&path, Sk::identity()).expect("lines");
            brush.over([0.0, 0.0, 160.0, 120.0], Sk::identity(), |paint| {
                all.fill_path(&path, paint, FillRule::Winding, Sk::identity(), None);
            });
            assert!(near.data() == all.data(), "case {case}: {path:?}");
        }
    }

    /// What a frame of them costs (run by hand: `-- --ignored what_colours_cost --nocapture`).
    #[test]
    #[ignore]
    fn what_colours_cost() {
        let mut any = Any(3);
        let (wide, high) = (1920, 1080);
        let mut out = vec![0u8; wide * high * 4];
        for (round, stops) in [(false, 1), (false, 2), (false, 3), (false, 5), (true, 2), (true, 3)] {
            let (ramp, back) = (any_ramp(&mut any, round), any_way_back(&mut any));
            let stops = (0..stops).map(|k| (k as f32 / stops as f32, std::array::from_fn(|_| any.one() as f32))).collect();
            let ramp = Ramp { stops, ..ramp };
            let time = |f: &mut dyn FnMut()| {
                let began = std::time::Instant::now();
                (0..3).for_each(|_| f());
                began.elapsed().as_secs_f64() * 1000.0 / 3.0
            };
            let one = time(&mut || plainly(&ramp, &back, &mut out, wide, 0.0, 0.0));
            let lots = time(&mut || coloured(&ramp, &back, &mut out, wide, [0.0; 2], None));
            println!("{} stops, round {round}: {one:.1} ms one at a time, {lots:.1} ms side by side", ramp.stops.len());
        }
    }

    const WIDE: u32 = 400;
    const HIGH: u32 = 300;
    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    fn scene(l: Layer) -> Scene {
        Scene { width: WIDE as i32, height: HIGH as i32, frames: 90, layers: vec![Arc::new(l)], ..Scene::default() }
    }

    /// A square of 200 in the middle of the frame, red at its left to blue at its
    /// right (or, a round one, from its middle on), turned in 3D.
    fn square(kind: i32, stroke: bool, turn: (f64, f64)) -> Layer {
        let mut l = shape("square", "rect", (200.0, 150.0), 200.0, [0, 255, 0, 255]);
        l.three_d = true;
        (l.p[slot::ROTATION_X].base, l.p[slot::ROTATION_Y].base) = turn;
        let stops = vec![wavy_sdk::GradientStop::new(0.0, RED), wavy_sdk::GradientStop::new(1.0, BLUE)];
        shapegradient::set_gradient(&mut l, stroke, Some(&ShapeGradient { kind, stops }));
        for (end, x) in [(false, if kind == RADIAL { 0.0 } else { -100.0 }), (true, 100.0)] {
            l.add_extra(&shapegradient::point_curve(stroke, end, 0), x);
            l.add_extra(&shapegradient::point_curve(stroke, end, 1), 0.0);
        }
        if stroke {
            (l.shape_fill, l.stroke_width) = (false, 24.0);
        }
        l
    }

    /// What is drawn at places of the layer's own space, held against the colour the
    /// gradient has there: how far off it is at most.
    fn off(l: &Layer, places: &[(f64, f64)], far: impl Fn(f64, f64) -> f64) -> u8 {
        let s = scene(l.clone());
        let drawn = Renderer::new().render(&s, 0.0, WIDE, HIGH);
        let world = Frames::new(&s).world_transform(0, 0.0);
        let mut most = 0;
        for &(x, y) in places {
            let (px, py) = world.map(x, y);
            let k = far(x, y).clamp(0.0, 1.0);
            // (Between the four pixels round it.)
            let at = |px: f64, py: f64| drawn.pixel(px as u32, py as u32).expect("in the frame");
            let (fx, fy) = ((px - 0.5).floor(), (py - 0.5).floor());
            let (kx, ky) = (px - 0.5 - fx, py - 0.5 - fy);
            for (channel, wanted) in [(0, 1.0 - k), (2, k), (3, 1.0)] {
                let v = |dx: f64, dy: f64| {
                    let p = at(fx + dx, fy + dy);
                    f64::from([p.red(), p.green(), p.blue(), p.alpha()][channel])
                };
                let mean = (v(0.0, 0.0) * (1.0 - kx) + v(1.0, 0.0) * kx) * (1.0 - ky) + (v(0.0, 1.0) * (1.0 - kx) + v(1.0, 1.0) * kx) * ky;
                most = most.max((mean - wanted * 255.0).abs().round() as u8);
            }
        }
        most
    }

    /// Here, and on the card where there is one.
    fn off_both(l: &Layer, places: &[(f64, f64)], far: impl Fn(f64, f64) -> f64) -> [u8; 2] {
        let here = off(l, places, &far);
        if wavy_gpu::card().is_none() {
            return [here; 2];
        }
        staged::THERE.with(|t| t.set(true));
        let before = staged::frames();
        let there = off(l, places, &far);
        let laid = staged::frames() > before;
        staged::THERE.with(|t| t.set(false));
        assert!(laid, "on the card: {:?}", staged::failure());
        [here, there]
    }

    const PLACES: [(f64, f64); 9] = [(-80.0, -70.0), (0.0, -70.0), (80.0, -70.0), (-80.0, 0.0), (10.0, 5.0), (80.0, 0.0), (-80.0, 70.0), (0.0, 70.0), (80.0, 70.0)];

    #[test]
    fn a_gradient_lies_where_its_layer_does() {
        for turn in [(0.0, 0.0), (0.0, 55.0), (-50.0, 0.0), (35.0, -60.0)] {
            let straight = off_both(&square(LINEAR, false, turn), &PLACES, |x, _| (x + 100.0) / 200.0);
            let round = off_both(&square(RADIAL, false, turn), &PLACES, |x, y| x.hypot(y) / 100.0);
            println!("turned {turn:?}: straight {straight:?}, round {round:?} off");
            assert!(straight.iter().chain(&round).all(|far| *far <= 2), "turned {turn:?}: straight {straight:?}, round {round:?}");
        }
    }

    /// Drawn apart, in a picture of its own box and side by side with others, it is what it
    /// is in the frame: flat and turned, its colours in any way.
    #[test]
    fn drawn_apart_it_is_the_same() {
        for (kind, turn) in [LINEAR, RADIAL].into_iter().flat_map(|kind| [(0.0, 0.0), (35.0, -60.0)].map(|turn| (kind, turn))) {
            for (stroke, mode) in [(false, 0), (true, 0), (true, 1), (true, 2)] {
                let mut l = square(kind, stroke, turn);
                (l.p[slot::ROTATION].base, l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (17.0, 0.7, 0.7);
                (l.shape_fill, l.stroke_mode, l.stroke_width) = (!stroke || kind == RADIAL, mode, 6.0);
                let s = scene(l);
                let frames = Frames::new(&s);
                let world = frames.world_transform(0, 0.0);
                let place = Placed { world: &world, view: Sk::from_translate(0.3, -7.6) };
                let shape = crate::shapes::prepare(&s.layers[0], &frames, 0, 0.0, &place).expect("a shape");
                let picture = || Pixmap::new(WIDE, HIGH).expect("a picture");
                let (mut whole, mut put) = (picture(), picture());
                crate::shapes::draw_prepared(&mut whole, &s.layers[0], &frames, 0, 0.0, &shape);
                let b = shape.apart(WIDE, HIGH).expect("small enough");
                crate::lay::put_back(&mut put, &shape.draw_apart(b).expect("its own picture"), b);
                assert!(whole.data() == put.data() && whole.data().iter().any(|v| *v > 0), "gradient {kind} turned {turn:?}, stroke {stroke} {mode}");
            }
        }
    }

    /// On the line, inside it and outside it; and one of less than a pixel.
    #[test]
    fn a_gradient_stroke_lies_where_its_layer_does() {
        for mode in 0..3 {
            let mut l = square(LINEAR, true, (20.0, 50.0));
            l.stroke_mode = mode;
            let on = [94.0, 106.0, 100.0][mode as usize];
            let places = [(-60.0, -on), (0.0, -on), (60.0, -on), (-60.0, on), (0.0, on), (60.0, on), (-on, 0.0), (on, 30.0)];
            let far = off_both(&l, &places, |x, _| (x + 100.0) / 200.0);
            println!("stroke {mode}: {far:?} off");
            assert!(far.iter().all(|far| *far <= 2), "stroke {mode}: {far:?}");
        }
        let mut hair = square(LINEAR, true, (0.0, 50.0));
        (hair.stroke_width, hair.p[slot::SCALE_X].base, hair.p[slot::SCALE_Y].base) = (0.8, 0.9, 0.9);
        let s = scene(hair);
        let drawn = Renderer::new().render(&s, 0.0, WIDE, HIGH);
        let world = Frames::new(&s).world_transform(0, 0.0);
        for x in [-70.0, 0.0, 70.0] {
            let (px, py) = world.map(x, -100.0);
            let rows = (py as u32 - 2..=py as u32 + 2).filter_map(|y| drawn.pixel(px as u32, y)).fold([0u32; 2], |sum, p| [sum[0] + u32::from(p.red()), sum[1] + u32::from(p.blue())]);
            let blue = f64::from(rows[1]) / f64::from(rows[0] + rows[1]);
            assert!((blue - (x + 100.0) / 200.0).abs() < 0.04, "at {x}: {blue} of it blue");
        }
    }

    /// The Gradient effect on a fill and on words: painted flat, seen with their picture.
    #[test]
    fn a_fill_and_words_wear_their_gradient_in_3d() {
        let worn = |mut l: Layer| {
            l.three_d = true;
            l.p[slot::ROTATION_Y].base = 55.0;
            l.applied_effects.insert("Gradient", Json::Bool(true));
            let mut set = Object::new();
            for (key, colour) in [("start", "#ff0000"), ("end", "#0000ff")] {
                set.insert(key, Json::String(colour.into()));
            }
            l.surface_effects.insert("Gradient", Json::Object(set));
            l
        };
        let mut fill = Layer::new();
        (fill.id, fill.kind, fill.duration) = ("fill".into(), "fill".into(), 90.0);
        (fill.p[slot::POSITION_X].base, fill.p[slot::POSITION_Y].base) = (200.0, 150.0);
        let fill = worn(fill);
        let far = off(&fill, &[(-60.0, 0.0), (0.0, 40.0), (50.0, -30.0)], |x, _| (x + 200.0) / 400.0);
        assert!(far <= 2, "a fill: {far} off");
        let mut words = Layer::new();
        (words.id, words.kind, words.text, words.duration) = ("words".into(), "text".into(), "WAVY".into(), 90.0);
        (words.p[slot::POSITION_X].base, words.p[slot::POSITION_Y].base) = (200.0, 150.0);
        let drawn = Renderer::new().render(&scene(worn(words)), 0.0, WIDE, HIGH);
        // Both ends' colours are there, each on its side.
        let side = |from: u32, to: u32| {
            let own = (0..HIGH).flat_map(|y| (from..to).map(move |x| (x, y))).filter_map(|(x, y)| drawn.pixel(x, y)).filter(|p| p.alpha() == 255);
            own.fold([0u64; 2], |sum, p| [sum[0] + u64::from(p.red()), sum[1] + u64::from(p.blue())])
        };
        let (left, right) = (side(0, 200), side(200, WIDE));
        if left == [0; 2] {
            return; // no face to draw letters with here
        }
        assert!(left[0] > left[1] && right[1] > right[0], "red to blue: {left:?}, {right:?}");
    }
}
