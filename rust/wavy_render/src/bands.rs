//! Drawing shared out in strips of rows, one to a worker, as the Qt program
//! has its painter draw a frame band by band over the cores. tiny-skia cuts
//! a curve where the picture it draws into ends, and draws the pieces as
//! curves of their own -- a curve crossing a strip's edge would come out a
//! little different in each strip, and shimmer as it moved -- so a path is
//! first put where it lands and its curves cut into lines a tenth of a
//! pixel from them (as Qt's painter flattens them); a path of lines draws
//! the same pixels in whatever strip it is clipped to (crossings.rs).

use std::cell::Cell;

use tiny_skia::{Path, Pixmap, PixmapMut, Point, Rect, Transform as Sk};
#[cfg(test)]
use tiny_skia::{PathBuilder, PathSegment};

/// How far the lines a curve is cut into may stray from it, in pixels.
pub(crate) const TOLERANCE: f32 = 0.1;

/// `path` put through `t`, its curves cut into lines. Every point is held to
/// a 256th of a pixel -- far finer than tiny-skia draws -- so that moving it
/// up by a strip's top (a whole number) is exact, wherever it lies. (As a path for
/// tiny-skia to draw: `crossings::lines_of` has the same lines, and is held against it.)
#[cfg(test)]
pub fn device_lines(path: &Path, t: Sk) -> Option<Path> {
    let map = |p: Point| {
        let mut q = [p];
        t.map_points(&mut q);
        q[0]
    };
    let mut pb = PathBuilder::new();
    let snap = |v: f32| (v * 256.0).round() / 256.0;
    let pb_line = |pb: &mut PathBuilder, x: f32, y: f32| pb.line_to(snap(x), snap(y));
    let mut last = Point::zero();
    let mut start = Point::zero();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                let p = map(p);
                pb.move_to(snap(p.x), snap(p.y));
                (last, start) = (p, p);
            }
            PathSegment::LineTo(p) => {
                let p = map(p);
                pb_line(&mut pb, p.x, p.y);
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                let (c, p) = (map(c), map(p));
                quad(last, c, p, |x, y| pb_line(&mut pb, x, y));
                last = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let (c1, c2, p) = (map(c1), map(c2), map(p));
                cubic([last, c1, c2, p], |x, y| pb_line(&mut pb, x, y));
                last = p;
            }
            PathSegment::Close => {
                pb.close();
                last = start;
            }
        }
    }
    pb.finish()
}

/// A quadratic from `last` to `p` cut into lines: where each ends.
#[inline(always)]
pub(crate) fn quad(last: Point, c: Point, p: Point, mut line: impl FnMut(f32, f32)) {
    // Wang's bound: a quadratic's chords stray a quarter of its second difference
    // times the step squared.
    let dd = (last.x - 2.0 * c.x + p.x).hypot(last.y - 2.0 * c.y + p.y);
    let n = (dd / (4.0 * TOLERANCE)).sqrt().ceil().clamp(1.0, 1024.0) as u32;
    for i in 1..=n {
        let s = i as f32 / n as f32;
        let r = 1.0 - s;
        line(r * r * last.x + 2.0 * r * s * c.x + s * s * p.x, r * r * last.y + 2.0 * r * s * c.y + s * s * p.y);
    }
}

/// A cubic, the same.
#[inline(always)]
pub(crate) fn cubic([last, c1, c2, p]: [Point; 4], mut line: impl FnMut(f32, f32)) {
    // A cubic's: three quarters of its largest second difference.
    let d1 = (last.x - 2.0 * c1.x + c2.x).hypot(last.y - 2.0 * c1.y + c2.y);
    let d2 = (c1.x - 2.0 * c2.x + p.x).hypot(c1.y - 2.0 * c2.y + p.y);
    let n = (0.75 * d1.max(d2) / TOLERANCE).sqrt().ceil().clamp(1.0, 1024.0) as u32;
    for i in 1..=n {
        let s = i as f32 / n as f32;
        let r = 1.0 - s;
        let (a, b, cc, d) = (r * r * r, 3.0 * r * r * s, 3.0 * r * s * s, s * s * s);
        line(a * last.x + b * c1.x + cc * c2.x + d * p.x, a * last.y + b * c1.y + cc * c2.y + d * p.y);
    }
}

thread_local! {
    /// Whether drawing on this thread is shared out (set off, it is drawn in
    /// one piece: what a check compares with).
    static ON: Cell<bool> = const { Cell::new(true) };
    /// The memory a path's places are put through a transform in, for the next one's.
    static PLACES: Cell<Vec<Point>> = const { Cell::new(Vec::new()) };
}

/// Shares drawing out (or not) on this thread from now on.
pub fn set_on(on: bool) {
    ON.with(|o| o.set(on));
}

fn on() -> bool {
    ON.with(Cell::get)
}

/// The rows of a picture `height` rows tall that `path` through `transform`
/// can reach, grown by `grow` pixels for its strokes and edges -- the first
/// and the one past the last -- and how many columns wide it is (u32::MAX
/// where that is not known).
pub fn rows_of(path: &Path, transform: Sk, grow: f32, height: u32) -> (u32, u32, u32) {
    rows_in(box_through(path, transform), grow, height)
}

/// The box `path` lies in put through `t`: what `path.transform(t)` says are its bounds.
pub(crate) fn box_through(path: &Path, t: Sk) -> Option<Rect> {
    if t.is_identity() {
        return Some(path.bounds());
    }
    let mut points = PLACES.take();
    points.clear();
    points.extend_from_slice(path.points());
    t.map_points(&mut points);
    let bounds = Rect::from_points(&points);
    PLACES.set(points);
    bounds
}

/// `rows_of` what lies in that box.
pub(crate) fn rows_in(bounds: Option<Rect>, grow: f32, height: u32) -> (u32, u32, u32) {
    let Some(b) = bounds else { return (0, height, u32::MAX) };
    let top = (b.top() - grow - 1.0).floor();
    let bottom = (b.bottom() + grow + 1.0).ceil();
    if !(top.is_finite() && bottom.is_finite()) {
        return (0, height, u32::MAX);
    }
    let wide = (b.width() + 2.0 * grow + 2.0).ceil();
    let wide = if wide.is_finite() { wide.clamp(0.0, u32::MAX as f32) as u32 } else { u32::MAX };
    (top.clamp(0.0, height as f32) as u32, bottom.clamp(0.0, height as f32) as u32, wide)
}

/// How far a length in a layer's space can reach on screen through `t`.
pub fn reach_through(t: Sk, length: f32) -> f32 {
    length * (t.sx.abs() + t.kx.abs()).max(t.ky.abs() + t.sy.abs())
}

/// Whether `strips` draws these rows of a `w` x `h` picture in one strip of
/// their own (too little to share out) -- drawn so, a shape is the same
/// pixels drawn apart in a picture of its own box.
pub(crate) fn in_one_strip(rows: (u32, u32, u32), w: u32, h: u32) -> bool {
    let (y0, y1) = (rows.0.min(h) as usize, rows.1.min(h) as usize);
    let tall = y1.saturating_sub(y0);
    let wide = rows.2.min(w) as usize;
    !on() || crate::share::processors() == 1 || tall < 64 || wide * tall < 64 * 1024
}

/// `draw` run on rows `rows.0..rows.1` of `onto` (what is drawn there
/// `rows.2` columns wide): in strips on the workers, each strip handed with
/// its top row, or the whole picture at once (top 0) where sharing it out is
/// off or would not pay -- a small shape or title is drawn by itself, not
/// handed round twenty workers for a few thousand pixels. The pixels are the
/// same either way.
pub fn strips(onto: &mut Pixmap, rows: (u32, u32, u32), draw: &(dyn Fn(&mut PixmapMut, f32) + Sync)) {
    let (w, h) = (onto.width(), onto.height());
    let (y0, y1) = (rows.0.min(h) as usize, rows.1.min(h) as usize);
    if y1 <= y0 {
        return;
    }
    let tall = y1 - y0;
    if !on() {
        draw(&mut onto.as_mut(), 0.0);
        return;
    }
    let row = w as usize * 4;
    // Too little to share out: its rows in one strip, here -- the masks a
    // stroke inside or outside its shape makes no bigger than they are.
    if in_one_strip(rows, w, h) {
        if let Some(mut strip) = PixmapMut::from_bytes(&mut onto.data_mut()[y0 * row..y1 * row], w, tall as u32) {
            draw(&mut strip, y0 as f32);
        }
        return;
    }
    // Cut by the machine's processors, whatever pool is at hand.
    let per = tall.div_ceil(crate::share::processors()).max(32);
    crate::share::chunks(&mut onto.data_mut()[y0 * row..y1 * row], per * row, |k, chunk| {
        let here = (chunk.len() / row) as u32;
        if let Some(mut strip) = PixmapMut::from_bytes(chunk, w, here) {
            draw(&mut strip, (y0 + k * per) as f32);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, FillRule, Paint, PathBuilder, Stroke};

    /// To the bit: however many processors there are to cut it up for.
    #[test]
    fn strips_draw_what_the_whole_draws() {
        let mut pb = PathBuilder::new();
        pb.push_circle(300.0, 250.0, 180.3);
        pb.move_to(20.0, 30.0);
        pb.cubic_to(400.0, -50.0, 500.0, 600.0, 90.0, 470.0);
        pb.close();
        let path = pb.finish().unwrap();
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(200, 120, 40, 230));
        paint.anti_alias = true;
        let stroke = Stroke { width: 7.5, ..Stroke::default() };
        let t = Sk::from_rotate(11.0).post_translate(30.5, 10.25);
        let fill = crate::crossings::lines_of(&path, t).unwrap();
        let outline = crate::crossings::lines_of(&path.stroke(&stroke, tiny_skia::PathStroker::compute_resolution_scale(&t)).unwrap(), t).unwrap();
        let draw = |p: &mut PixmapMut, top: f32| {
            fill.fill(p, &paint, FillRule::EvenOdd, (0.0, top), None);
            outline.fill(p, &paint, FillRule::Winding, (0.0, top), None);
        };
        let mut whole = Pixmap::new(640, 520).unwrap();
        draw(&mut whole.as_mut(), 0.0);
        let mut banded = Pixmap::new(640, 520).unwrap();
        strips(&mut banded, (0, 520, u32::MAX), &draw);
        assert!(whole.data() == banded.data());
        for tall in [1, 7, 32, 100] {
            let mut cut = Pixmap::new(640, 520).unwrap();
            for (k, strip) in cut.data_mut().chunks_mut(tall * 640 * 4).enumerate() {
                let rows = (strip.len() / 2560) as u32;
                draw(&mut PixmapMut::from_bytes(strip, 640, rows).unwrap(), (k * tall) as f32);
            }
            assert!(whole.data() == cut.data(), "{tall} rows each");
        }
    }
}

/// A shape in solid colours drawn into a picture of its own box, moved there
/// by whole pixels, is the same pixels as drawn into the whole frame, fills,
/// strokes and masks alike (what lets shapes be drawn apart, at once). A
/// gradient is not: it is worked out from where each pixel is, and moved it
/// comes out a step apart here and there -- such shapes stay in the frame.
#[cfg(test)]
mod in_its_own_box {
    use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, Point, SpreadMode, Stroke, Transform};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
        }
    }

    #[test]
    fn moved_by_whole_pixels_it_draws_the_same() {
        let (w, h) = (640u32, 400u32);
        let mut rng = Rng(0x5DEE_CE66_D1B5_4A32);
        let mut differing = 0;
        for round in 0..200 {
            let mut pb = PathBuilder::new();
            let (cx, cy) = (60.0 + rng.next() * 500.0, 50.0 + rng.next() * 300.0);
            match round % 4 {
                0 => pb.push_circle(cx, cy, 5.0 + rng.next() * 40.0),
                1 => pb.push_rect(tiny_skia::Rect::from_xywh(cx - 30.0, cy - 20.0, 10.0 + rng.next() * 50.0, 8.0 + rng.next() * 40.0).unwrap()),
                2 => {
                    pb.move_to(cx, cy);
                    pb.cubic_to(cx + rng.next() * 60.0, cy - 40.0, cx - 50.0, cy + rng.next() * 60.0, cx + 20.0, cy + 30.0);
                    pb.close();
                }
                _ => {
                    for k in 0..10 {
                        let a = k as f32 * std::f32::consts::PI / 5.0;
                        let r = if k % 2 == 0 { 40.0 } else { 17.0 };
                        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
                        if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                    }
                    pb.close();
                }
            }
            let path = pb.finish().unwrap();
            let turn = Transform::from_rotate_at(rng.next() * 90.0, cx, cy).post_translate(rng.next() * 3.0, rng.next() * 3.0);
            let lines = super::device_lines(&path, turn).unwrap();
            let stroke = Stroke { width: 1.0 + rng.next() * 8.0, ..Stroke::default() };
            let outline = super::device_lines(&path.stroke(&stroke, 1.0).unwrap(), turn).unwrap();
            let mut fill = Paint::default();
            fill.anti_alias = true;
            if round % 3 == 0 {
                fill.shader = LinearGradient::new(Point::from_xy(cx - 40.0, cy), Point::from_xy(cx + 40.0, cy), vec![GradientStop::new(0.0, Color::from_rgba8(255, 40, 90, 220)), GradientStop::new(1.0, Color::from_rgba8(30, 90, 255, 160))], SpreadMode::Pad, turn).unwrap();
            } else {
                fill.set_color(Color::from_rgba8((rng.next() * 255.0) as u8, 120, 60, (40.0 + rng.next() * 215.0) as u8));
            }
            let mut pen = Paint::default();
            pen.anti_alias = true;
            pen.set_color(Color::from_rgba8(250, 250, 250, 200));
            let inside = round % 5 == 1;
            let draw = |onto: &mut tiny_skia::PixmapMut, left: f32, top: f32| {
                let up = Transform::from_translate(-left, -top);
                onto.fill_path(&lines, &fill, FillRule::Winding, up, None);
                if inside {
                    let mut mask = Mask::new(onto.width(), onto.height()).unwrap();
                    mask.fill_path(&lines, FillRule::Winding, true, up);
                    onto.fill_path(&outline, &pen, FillRule::Winding, up, Some(&mask));
                } else {
                    onto.fill_path(&outline, &pen, FillRule::Winding, up, None);
                }
            };
            let mut whole = Pixmap::new(w, h).unwrap();
            draw(&mut whole.as_mut(), 0.0, 0.0);
            // Its box: where its outline reaches, a few pixels round.
            let b = outline.bounds();
            let (x0, y0) = ((b.left() - 3.0).floor().max(0.0) as u32, (b.top() - 3.0).floor().max(0.0) as u32);
            let (x1, y1) = ((b.right() + 3.0).ceil().min(w as f32) as u32, (b.bottom() + 3.0).ceil().min(h as f32) as u32);
            let mut own = Pixmap::new(x1 - x0, y1 - y0).unwrap();
            draw(&mut own.as_mut(), x0 as f32, y0 as f32);
            for y in y0..y1 {
                let a = &whole.data()[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize];
                let o = &own.data()[(((y - y0) * (x1 - x0)) * 4) as usize..(((y - y0 + 1) * (x1 - x0)) * 4) as usize];
                if a != o && round % 3 != 0 {
                    differing += 1;
                    eprintln!("round {round}: row {y} differs");
                    break;
                }
            }
        }
        assert_eq!(differing, 0, "{differing} shapes in solid colours drew differently in their own box");
    }
}
