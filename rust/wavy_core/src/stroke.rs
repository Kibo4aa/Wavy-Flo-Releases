//! The Stroke effect's blend on the processor: surface_effects.cpp's
//! strokePass after its card, term for term -- the stroke laid over the
//! picture (or, Stroke Only, in its place) from the two distance fields, the
//! letters' insides and their outsides, straight float pixels in place.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

/// `std::clamp(v, 0.f, 1.f)` as MSVC's library has it: the top first; a
/// value that is no number comes back as it is.
#[inline(always)]
fn unit(v: f32) -> f32 {
    if 1.0 < v {
        1.0
    } else if v < 0.0 {
        0.0
    } else {
        v
    }
}

/// The stroke over `pixels` (RGBA32F straight, rows of `stride` floats):
/// `inside` and `outside` the fields measured into the letters and out of
/// them (width * height each; null for a stroke on the other side only),
/// `reach` the stroke's radius and half a pixel, `color` straight RGBA.
///
/// # Safety
/// The picture and the fields hold what they say.
#[allow(clippy::too_many_arguments)]
pub unsafe fn blend(
    pixels: *mut f32, stride: isize, width: i32, height: i32, inside: *const f32, outside: *const f32, reach: f32, color: [f32; 4],
    only: bool, rows: Parallel,
) {
    let w = width.max(0) as usize;
    let (target, inner_field, outer_field) = (Out(pixels), In(inside), In(outside));
    let (rgb, stroke_alpha) = ([color[0], color[1], color[2]], color[3]);
    share(rows, height, &|begin, end| {
        for y in begin as usize..end as usize {
            // SAFETY: this worker's row of the picture and of the fields.
            unsafe {
                let p = target.at().offset(stride * y as isize);
                let row = y * w;
                for x in 0..w {
                    let i = row + x;
                    let px = p.add(x * 4);
                    let raw = *px.add(3);
                    let alpha = unit(raw);
                    let inner_reach = if inner_field.at().is_null() { 0.0 } else { reach - *inner_field.at().add(i) };
                    let outer_reach = if outer_field.at().is_null() { 0.0 } else { reach - *outer_field.at().add(i) };
                    if inner_reach <= 0.0 && outer_reach <= 0.0 {
                        if only {
                            for c in 0..4 {
                                *px.add(c) = 0.0;
                            }
                            continue;
                        }
                        // Nothing of the stroke here; an alpha outside nought to one
                        // is still held to it.
                        if raw != alpha {
                            *px.add(3) = alpha;
                        }
                        continue;
                    }
                    let inner = unit(inner_reach) * alpha * stroke_alpha;
                    let outer = unit(outer_reach) * (1.0 - alpha) * stroke_alpha;
                    if only {
                        for c in 0..3 {
                            *px.add(c) = rgb[c];
                        }
                        *px.add(3) = inner + outer;
                        continue;
                    }
                    let next_alpha = alpha + outer;
                    if next_alpha > 0.0 {
                        let (inverse, paint, keep) = (1.0 / next_alpha, inner + outer, alpha - inner);
                        for c in 0..3 {
                            *px.add(c) = (*px.add(c) * keep + rgb[c] * paint) * inverse;
                        }
                    } else {
                        for c in 0..3 {
                            *px.add(c) = 0.0;
                        }
                    }
                    *px.add(3) = next_alpha;
                }
            }
        }
    });
}
