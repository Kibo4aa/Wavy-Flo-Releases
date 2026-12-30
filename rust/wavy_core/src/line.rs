//! Qt's line rasterizer, QRasterizer::rasterizeLine (qrasterizer.cpp, Qt 6.8),
//! antialiased, without square caps -- moved from particles.cpp `line::levels`
//! term for term: the levels QPainter's raster engine gives the pixels of a
//! rectangle drawn under a transform with no shear, the line from the middle
//! of its left side to the middle of its right, `width` its height over its
//! width. The same arithmetic as Qt's: 16.16 fixed point in 64 bits, the
//! corners on the 26.6 grid, the same truncations -- and Qt's own comparisons
//! of points (fuzzy) and rectangles (a right edge that is x + width).

type Fixed = i64;
const ONE: Fixed = 65536;

fn from_int(i: i32) -> Fixed {
    i64::from(i) * (1 << 16)
}
fn to_int(f: Fixed) -> i32 {
    (f >> 16) as i32
}
fn multiply(x: Fixed, y: Fixed) -> Fixed {
    x.wrapping_mul(y) >> 16
}
/// (qint64)x as the processor converts it (cvttsd2si): the lowest for what is
/// past the range or no number.
fn cut64(x: f64) -> i64 {
    // SAFETY: SSE2 is part of x86-64.
    unsafe { wavy_lanes::_mm_cvttsd_si64(wavy_lanes::_mm_set_sd(x)) }
}
/// (int)x as the processor converts it.
fn cut(x: f64) -> i32 {
    // SAFETY: SSE2 is part of x86-64.
    unsafe { wavy_lanes::_mm_cvttsd_si32(wavy_lanes::_mm_set_sd(x)) }
}
fn from_real(x: f64) -> Fixed {
    let tmp = x * ONE as f64;
    if tmp > f64::from(i32::MAX) * ONE as f64 {
        return i64::from(i32::MAX) * ONE;
    }
    if tmp < f64::from(i32::MIN) * ONE as f64 {
        return i64::from(i32::MIN) * ONE;
    }
    cut64(tmp)
}
fn same(p1: f64, p2: f64) -> bool {
    cut((p2 - p1) * 64.0) == 0
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}
fn snap(p: Point) -> Point {
    Point { x: (p.x * 64.0).floor() * (1.0 / 64.0), y: (p.y * 64.0).floor() * (1.0 / 64.0) }
}
/// Qt leans on a division by nought coming out as a very large number.
fn divide(x: f64, y: f64) -> f64 {
    if y == 0.0 {
        if x > 0.0 {
            1e20
        } else {
            -1e20
        }
    } else {
        x / y
    }
}
fn q_min<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        a
    } else {
        b
    }
}
fn q_max<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        b
    } else {
        a
    }
}
fn q_bound<T: PartialOrd + Copy>(min: T, value: T, max: T) -> T {
    q_max(min, q_min(max, value))
}
/// qFuzzyCompare and qFuzzyIsNull of doubles, and QPointF's == built on them.
fn fuzzy_compare(p1: f64, p2: f64) -> bool {
    (p1 - p2).abs() * 1000000000000.0 <= q_min(p1.abs(), p2.abs())
}
fn fuzzy_null(d: f64) -> bool {
    d.abs() <= 0.000000000001
}
fn points_equal(p1: Point, p2: Point) -> bool {
    let x = if p1.x == 0.0 || p2.x == 0.0 { fuzzy_null(p1.x - p2.x) } else { fuzzy_compare(p1.x, p2.x) };
    x && if p1.y == 0.0 || p2.y == 0.0 { fuzzy_null(p1.y - p2.y) } else { fuzzy_compare(p1.y, p2.y) }
}
/// How much of pixel column x, between `top` and `bottom`, lies outside an
/// edge that crosses that band from left_intersect_x to right_intersect_x
/// (intersectPixelFP).
fn outside(x: i32, top: Fixed, bottom: Fixed, left_intersect_x: Fixed, right_intersect_x: Fixed, slope: Fixed, inv_slope: Fixed) -> Fixed {
    let (left_x, right_x) = (from_int(x), from_int(x).wrapping_add(ONE));
    let intersect_y = || {
        let left_y = top.wrapping_add(multiply(left_x.wrapping_sub(if slope > 0 { left_intersect_x } else { right_intersect_x }), inv_slope));
        (left_y, left_y.wrapping_add(inv_slope))
    };
    let height = bottom.wrapping_sub(top);
    if left_intersect_x >= left_x && right_intersect_x <= right_x {
        return multiply(height, left_intersect_x.wrapping_sub(left_x).wrapping_add(right_intersect_x.wrapping_sub(left_intersect_x) >> 1));
    }
    if left_intersect_x >= right_x {
        return height;
    }
    if left_intersect_x >= left_x {
        let (_, right_y) = intersect_y();
        let part = right_x.wrapping_sub(left_intersect_x) >> 1;
        return if slope > 0 {
            height.wrapping_sub(multiply(part, right_y.wrapping_sub(top)))
        } else {
            height.wrapping_sub(multiply(part, bottom.wrapping_sub(right_y)))
        };
    }
    if right_intersect_x <= left_x {
        return 0;
    }
    if right_intersect_x <= right_x {
        let (left_y, _) = intersect_y();
        let part = right_intersect_x.wrapping_sub(left_x) >> 1;
        return if slope > 0 { multiply(part, bottom.wrapping_sub(left_y)) } else { multiply(part, left_y.wrapping_sub(top)) };
    }
    let (left_y, right_y) = intersect_y();
    if slope > 0 {
        bottom.wrapping_sub(right_y).wrapping_add(right_y.wrapping_sub(left_y) >> 1)
    } else {
        right_y.wrapping_sub(top).wrapping_add(left_y.wrapping_sub(right_y) >> 1)
    }
}
/// A rectangle as QRectF keeps one: a corner and a size.
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
/// The line cut to `clip`; true when nothing of it is left (qClipLine).
fn clip_line(p1: &mut Point, p2: &mut Point, clip: &Rect) -> bool {
    let (mut x1, mut y1, mut x2, mut y2) = (p1.x, p1.y, p2.x, p2.y);
    if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
        return true;
    }
    let (xmin, xmax, ymin, ymax) = (clip.x, clip.x + clip.w, clip.y, clip.y + clip.h);
    if x1 < xmin {
        if x2 <= xmin {
            return true;
        }
        y1 += (y2 - y1) / (x2 - x1) * (xmin - x1);
        x1 = xmin;
    } else if x1 > xmax {
        if x2 >= xmax {
            return true;
        }
        y1 += (y2 - y1) / (x2 - x1) * (xmax - x1);
        x1 = xmax;
    }
    if x2 < xmin {
        y2 += (y2 - y1) / (x2 - x1) * (xmin - x2);
        x2 = xmin;
    } else if x2 > xmax {
        y2 += (y2 - y1) / (x2 - x1) * (xmax - x2);
        x2 = xmax;
    }
    if y1 < ymin {
        if y2 <= ymin {
            return true;
        }
        x1 += (x2 - x1) / (y2 - y1) * (ymin - y1);
        y1 = ymin;
    } else if y1 > ymax {
        if y2 >= ymax {
            return true;
        }
        x1 += (x2 - x1) / (y2 - y1) * (ymax - y1);
        y1 = ymax;
    }
    if y2 < ymin {
        x2 += (x2 - x1) / (y2 - y1) * (ymin - y2);
        y2 = ymin;
    } else if y2 > ymax {
        x2 += (x2 - x1) / (y2 - y1) * (ymax - y2);
        y2 = ymax;
    }
    *p1 = Point { x: x1, y: y1 };
    *p2 = Point { x: x2, y: y2 };
    false
}
/// The pixels a clip of `left`, `top`, `right`, `bottom` (QRect's: the last
/// pixels in) covers.
#[derive(Clone, Copy)]
pub struct Clip {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
/// The levels of the line from `a` to `b`, `width` its thickness over its
/// length, each run of pixels handed to `span(x, len, y, level)` as
/// QSpanBuffer::addSpan is.
pub fn levels(a: (f64, f64), b: (f64, f64), width: f64, clip: Clip, mut span: impl FnMut(i32, i32, i32, i32)) {
    let (a, b) = (Point { x: a.0, y: a.1 }, Point { x: b.0, y: b.1 });
    let mut width = width;
    if points_equal(a, b) || !(width > 0.0) || clip.left > clip.right || clip.top > clip.bottom {
        return;
    }
    let (mut pa, mut pb) = (a, b);
    let offs = Point { x: (b.y - a.y).abs() * width * 0.5, y: (b.x - a.x).abs() * width * 0.5 };
    let top_left = Point { x: f64::from(clip.left) - offs.x, y: f64::from(clip.top) - offs.y };
    let bottom_right = Point { x: f64::from(clip.right.wrapping_add(1)) + offs.x, y: f64::from(clip.bottom.wrapping_add(1)) + offs.y };
    let clipped = Rect { x: top_left.x, y: top_left.y, w: bottom_right.x - top_left.x, h: bottom_right.y - top_left.y };
    if clip_line(&mut pa, &mut pb, &clipped) {
        return;
    }
    {
        let (d0, d) = (Point { x: a.x - b.x, y: a.y - b.y }, Point { x: pa.x - pb.x, y: pa.y - pb.y });
        let (w0, w) = (d0.x * d0.x + d0.y * d0.y, d.x * d.x + d.y * d.y);
        if w == 0.0 {
            return;
        }
        // The width is given relative to |b - a|.
        width *= (w0 / w).sqrt();
    }
    let mut add = |x: i32, len: i32, y: i32, level: i32| {
        if level != 0 && len != 0 {
            span(x, len, y, level);
        }
    };
    if same(pa.y, pb.y) {
        // Level: turned into the upright case.
        let x = (pa.x + pb.x) * 0.5;
        let dx = (pb.x - pa.x).abs() * 0.5;
        let (y, dy) = (pa.y, width * dx);
        pa = Point { x, y: y - dy };
        pb = Point { x, y: y + dy };
        width = 1.0 / width;
    }
    if same(pa.x, pb.x) {
        if pa.y > pb.y {
            std::mem::swap(&mut pa, &mut pb);
        }
        let dy = pb.y - pa.y;
        let half_width = 0.5 * width * dy;
        let (mut left, mut right) = (pa.x - half_width, pa.x + half_width);
        left = q_bound(f64::from(clip.left), left, f64::from(clip.right.wrapping_add(1)));
        right = q_bound(f64::from(clip.left), right, f64::from(clip.right.wrapping_add(1)));
        pa.y = q_bound(f64::from(clip.top), pa.y, f64::from(clip.bottom.wrapping_add(1)));
        pb.y = q_bound(f64::from(clip.top), pb.y, f64::from(clip.bottom.wrapping_add(1)));
        if same(left, right) || same(pa.y, pb.y) {
            return;
        }
        let (i_left, i_right) = (cut(left), cut(right));
        let left_width = from_int(i_left.wrapping_add(1)).wrapping_sub(from_real(left));
        let right_width = from_real(right).wrapping_sub(from_int(i_right));
        let mut coverage = [0 as Fixed; 3];
        let (mut xs, mut lens) = ([0i32; 3], [0i32; 3]);
        let mut n = 1;
        if i_left == i_right {
            coverage[0] = if left_width == ONE {
                right_width.wrapping_mul(255)
            } else {
                right_width.wrapping_add(left_width).wrapping_sub(ONE).wrapping_mul(255)
            };
            xs[0] = i_left;
            lens[0] = 1;
        } else {
            coverage[0] = left_width.wrapping_mul(255);
            xs[0] = i_left;
            lens[0] = 1;
            if left_width == ONE {
                lens[0] = i_right.wrapping_sub(i_left);
            } else if i_right.wrapping_sub(i_left) > 1 {
                coverage[1] = from_int(255);
                xs[1] = i_left.wrapping_add(1);
                lens[1] = i_right.wrapping_sub(i_left).wrapping_sub(1);
                n += 1;
            }
            if right_width != 0 {
                coverage[n] = right_width.wrapping_mul(255);
                xs[n] = i_right;
                lens[n] = 1;
                n += 1;
            }
        }
        let (i_top, i_bottom) = (from_int(cut(pa.y)), from_int(cut(pb.y)));
        let (y_pa, y_pb) = (from_real(pa.y), from_real(pb.y));
        let mut y_fp = i_top;
        while y_fp <= i_bottom {
            let row_height = q_min(y_fp.wrapping_add(ONE), y_pb).wrapping_sub(q_max(y_fp, y_pa));
            let y = to_int(y_fp);
            if y > clip.bottom {
                break;
            }
            for i in 0..n {
                add(xs[i], lens[i], y, to_int(multiply(row_height, coverage[i])));
            }
            y_fp = y_fp.wrapping_add(ONE);
        }
        return;
    }
    if pa.y > pb.y {
        std::mem::swap(&mut pa, &mut pb);
    }
    let delta = Point { x: (pb.x - pa.x) * (0.5 * width), y: (pb.y - pa.y) * (0.5 * width) };
    let perp = Point { x: delta.y, y: -delta.x };
    let (plus, minus) = (|p: Point| Point { x: p.x + perp.x, y: p.y + perp.y }, |p: Point| Point { x: p.x - perp.x, y: p.y - perp.y });
    let (top, left, right, bottom) =
        if pa.x < pb.x { (plus(pa), minus(pa), plus(pb), minus(pb)) } else { (minus(pa), minus(pb), plus(pa), plus(pb)) };
    let (top, bottom, left, right) = (snap(top), snap(bottom), snap(left), snap(right));
    let top_bound = q_bound(f64::from(clip.top), top.y, f64::from(clip.bottom));
    let bottom_bound = q_bound(f64::from(clip.top), bottom.y, f64::from(clip.bottom));
    let edge = |p: Point, q: Point| Point { x: p.x - q.x, y: p.y - q.y };
    let (top_left_edge, top_right_edge) = (edge(left, top), edge(right, top));
    let (bottom_left_edge, bottom_right_edge) = (edge(bottom, left), edge(bottom, right));
    let top_left_slope = divide(top_left_edge.x, top_left_edge.y);
    let bottom_left_slope = divide(bottom_left_edge.x, bottom_left_edge.y);
    let top_right_slope = divide(top_right_edge.x, top_right_edge.y);
    let bottom_right_slope = divide(bottom_right_edge.x, bottom_right_edge.y);
    let (top_left_slope_fp, top_right_slope_fp) = (from_real(top_left_slope), from_real(top_right_slope));
    let (bottom_left_slope_fp, bottom_right_slope_fp) = (from_real(bottom_left_slope), from_real(bottom_right_slope));
    let (inv_top_left_slope_fp, inv_top_right_slope_fp) = (from_real(divide(1.0, top_left_slope)), from_real(divide(1.0, top_right_slope)));
    let inv_bottom_left_slope_fp = from_real(divide(1.0, bottom_left_slope));
    let inv_bottom_right_slope_fp = from_real(divide(1.0, bottom_right_slope));
    let (i_top_fp, i_left_fp) = (from_int(cut(top_bound)), from_int(cut(left.y)));
    let (i_right_fp, i_bottom_fp) = (from_int(cut(right.y)), from_int(cut(bottom_bound)));
    let top_whole = f64::from(cut(top_bound));
    let mut left_intersect_af = from_real(top.x + (top_whole - top.y) * top_left_slope);
    let mut right_intersect_af = from_real(top.x + (top_whole - top.y) * top_right_slope);
    let (mut left_intersect_bf, mut right_intersect_bf) = (0 as Fixed, 0 as Fixed);
    if i_left_fp < i_top_fp {
        left_intersect_bf = from_real(left.x + (top_whole - left.y) * bottom_left_slope);
    }
    if i_right_fp < i_top_fp {
        right_intersect_bf = from_real(right.x + (top_whole - right.y) * bottom_right_slope);
    }
    let (y_top_fp, y_left_fp) = (from_real(top.y), from_real(left.y));
    let (y_right_fp, y_bottom_fp) = (from_real(right.y), from_real(bottom.y));
    let mut row_top = q_max(i_top_fp, y_top_fp);
    let mut top_left_intersect_af = left_intersect_af.wrapping_add(multiply(top_left_slope_fp, row_top.wrapping_sub(i_top_fp)));
    let mut top_right_intersect_af = right_intersect_af.wrapping_add(multiply(top_right_slope_fp, row_top.wrapping_sub(i_top_fp)));
    let mut y_fp = i_top_fp;
    while y_fp <= i_bottom_fp {
        let row_bottom_left = q_min(y_fp.wrapping_add(ONE), y_left_fp);
        let row_bottom_right = q_min(y_fp.wrapping_add(ONE), y_right_fp);
        let row_top_left = q_max(y_fp, y_left_fp);
        let row_top_right = q_max(y_fp, y_right_fp);
        let row_bottom = q_min(y_fp.wrapping_add(ONE), y_bottom_fp);
        let (top_left_intersect_bf, bottom_left_intersect_af);
        if y_fp == i_left_fp {
            let y = to_int(y_fp);
            left_intersect_bf = from_real(left.x + (f64::from(y) - left.y) * bottom_left_slope);
            top_left_intersect_bf = left_intersect_bf.wrapping_add(multiply(bottom_left_slope_fp, row_top_left.wrapping_sub(y_fp)));
            bottom_left_intersect_af = left_intersect_af.wrapping_add(multiply(top_left_slope_fp, row_bottom_left.wrapping_sub(y_fp)));
        } else {
            top_left_intersect_bf = left_intersect_bf;
            bottom_left_intersect_af = left_intersect_af.wrapping_add(top_left_slope_fp);
        }
        let (top_right_intersect_bf, bottom_right_intersect_af);
        if y_fp == i_right_fp {
            let y = to_int(y_fp);
            right_intersect_bf = from_real(right.x + (f64::from(y) - right.y) * bottom_right_slope);
            top_right_intersect_bf = right_intersect_bf.wrapping_add(multiply(bottom_right_slope_fp, row_top_right.wrapping_sub(y_fp)));
            bottom_right_intersect_af = right_intersect_af.wrapping_add(multiply(top_right_slope_fp, row_bottom_right.wrapping_sub(y_fp)));
        } else {
            top_right_intersect_bf = right_intersect_bf;
            bottom_right_intersect_af = right_intersect_af.wrapping_add(top_right_slope_fp);
        }
        let (bottom_left_intersect_bf, bottom_right_intersect_bf) = if y_fp == i_bottom_fp {
            (
                left_intersect_bf.wrapping_add(multiply(bottom_left_slope_fp, row_bottom.wrapping_sub(y_fp))),
                right_intersect_bf.wrapping_add(multiply(bottom_right_slope_fp, row_bottom.wrapping_sub(y_fp))),
            )
        } else {
            (left_intersect_bf.wrapping_add(bottom_left_slope_fp), right_intersect_bf.wrapping_add(bottom_right_slope_fp))
        };
        let (mut left_min, mut left_max) = if y_fp < i_left_fp {
            (to_int(bottom_left_intersect_af), to_int(top_left_intersect_af))
        } else if y_fp == i_left_fp {
            (to_int(q_max(bottom_left_intersect_af, top_left_intersect_bf)), to_int(q_max(top_left_intersect_af, bottom_left_intersect_bf)))
        } else {
            (to_int(top_left_intersect_bf), to_int(bottom_left_intersect_bf))
        };
        left_min = q_bound(clip.left, left_min, clip.right);
        left_max = q_bound(clip.left, left_max, clip.right);
        let (mut right_min, mut right_max) = if y_fp < i_right_fp {
            (to_int(top_right_intersect_af), to_int(bottom_right_intersect_af))
        } else if y_fp == i_right_fp {
            (to_int(q_min(top_right_intersect_af, bottom_right_intersect_bf)), to_int(q_min(bottom_right_intersect_af, top_right_intersect_bf)))
        } else {
            (to_int(bottom_right_intersect_bf), to_int(top_right_intersect_bf))
        };
        right_min = q_bound(clip.left, right_min, clip.right);
        right_max = q_bound(clip.left, right_max, clip.right);
        if left_max > right_max {
            left_max = right_max;
        }
        if right_min < left_min {
            right_min = left_min;
        }
        let row_height = row_bottom.wrapping_sub(row_top);
        // Outside the right-hand side.
        let outside_right = |x: i32| {
            let mut excluded: Fixed = 0;
            if y_fp <= i_right_fp && row_bottom_right > row_top {
                excluded = excluded.wrapping_add(row_bottom_right.wrapping_sub(row_top).wrapping_sub(outside(
                    x,
                    row_top,
                    row_bottom_right,
                    top_right_intersect_af,
                    bottom_right_intersect_af,
                    top_right_slope_fp,
                    inv_top_right_slope_fp,
                )));
            }
            if y_fp >= i_right_fp && row_bottom > row_top_right {
                excluded = excluded.wrapping_add(row_bottom.wrapping_sub(row_top_right).wrapping_sub(outside(
                    x,
                    row_top_right,
                    row_bottom,
                    bottom_right_intersect_bf,
                    top_right_intersect_bf,
                    bottom_right_slope_fp,
                    inv_bottom_right_slope_fp,
                )));
            }
            excluded
        };
        let mut x = left_min;
        while x <= left_max {
            let mut excluded: Fixed = 0;
            if y_fp <= i_left_fp && row_bottom_left > row_top {
                excluded = excluded.wrapping_add(outside(
                    x,
                    row_top,
                    row_bottom_left,
                    bottom_left_intersect_af,
                    top_left_intersect_af,
                    top_left_slope_fp,
                    inv_top_left_slope_fp,
                ));
            }
            if y_fp >= i_left_fp && row_bottom > row_top_left {
                excluded = excluded.wrapping_add(outside(
                    x,
                    row_top_left,
                    row_bottom,
                    top_left_intersect_bf,
                    bottom_left_intersect_bf,
                    bottom_left_slope_fp,
                    inv_bottom_left_slope_fp,
                ));
            }
            if x >= right_min {
                excluded = excluded.wrapping_add(outside_right(x));
            }
            add(x, 1, to_int(y_fp), to_int(255i64.wrapping_mul(row_height.wrapping_sub(excluded))));
            x += 1;
        }
        if x < right_min {
            add(x, right_min - x, to_int(y_fp), to_int(255i64.wrapping_mul(row_height)));
            x = right_min;
        }
        while x <= right_max {
            add(x, 1, to_int(y_fp), to_int(255i64.wrapping_mul(row_height.wrapping_sub(outside_right(x)))));
            x += 1;
        }
        left_intersect_af = left_intersect_af.wrapping_add(top_left_slope_fp);
        left_intersect_bf = left_intersect_bf.wrapping_add(bottom_left_slope_fp);
        right_intersect_af = right_intersect_af.wrapping_add(top_right_slope_fp);
        right_intersect_bf = right_intersect_bf.wrapping_add(bottom_right_slope_fp);
        top_left_intersect_af = left_intersect_af;
        top_right_intersect_af = right_intersect_af;
        y_fp = y_fp.wrapping_add(ONE);
        row_top = y_fp;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_is_filled() {
        let mut total = 0i64;
        levels((2.0, 5.0), (8.0, 5.0), 1.0, Clip { left: 0, top: 0, right: 15, bottom: 15 }, |_, len, _, level| {
            total += i64::from(len) * i64::from(level);
        });
        // A 6 x 6 square: 36 pixels at full level.
        assert_eq!(total, 36 * 255);
    }
}
