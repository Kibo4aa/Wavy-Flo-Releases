//! A text's stack of strokes laid round and into its letters
//! (surface_effects.cpp's textStrokeStackPass), the pixels term for term:
//! for each pixel the distance out of the letters and into them -- the
//! field's, or, where an edge passes through the pixel, the distance to the
//! letters' own outlines -- the mitred corners a Miter stroke keeps sharp,
//! the letter the pixel belongs to and that letter's size and opacity, then
//! every band laid over the last (outside bands widest first, the letters,
//! inside bands on top), straight colour in and out; eight-bit premultiplied
//! pixels where they lie, or straight floats.
//!
//! The C++ makes everything this reads: the bands from the strokes, which
//! pixels are the letters', the fields (fields.rs), the letters' labels
//! (painted by Qt), the outlines cut into pieces and filed by cell, and the
//! corners filed by cell. `--precision-self-test` holds this to the C++ it
//! replaced (src/rust_reference_text_stroke.inl).

use crate::pool::{share, Out};
use crate::tracker::Parallel;

/// One stroke of the stack, in the raster's pixels (the C++'s Band).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub outside: f32,
    pub inside: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    pub mitred: i32,
}

/// A distance field over part of the raster (the C++'s SiteField): the
/// distance at each pixel of the part and, when asked for, the pixel of the
/// raster it measured to.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FieldView {
    pub distance: *const f32,
    pub site: *const i32,
    pub left: i32,
    pub top: i32,
    pub width: i32,
}

impl FieldView {
    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> usize {
        (y - self.top) as usize * self.width as usize + (x - self.left) as usize
    }
    #[inline(always)]
    fn distance(&self, x: i32, y: i32) -> f32 {
        // SAFETY: (x, y) lies in the part the field was measured over.
        unsafe { *self.distance.add(self.at(x, y)) }
    }
    #[inline(always)]
    fn site(&self, x: i32, y: i32) -> i32 {
        // SAFETY: as distance; the sites were asked for (a labelled text).
        unsafe { *self.site.add(self.at(x, y)) }
    }
}

/// The letters' outlines as straight pieces filed by the cells of 8 pixels
/// they cross (the C++'s OutlinePieces).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Pieces {
    pub left: f32,
    pub top: f32,
    pub columns: i32,
    pub rows: i32,
    pub ax: *const f32,
    pub ay: *const f32,
    pub bx: *const f32,
    pub by: *const f32,
    pub count: usize,
    pub first: *const i32,
    pub members: *const i32,
}

const PIECE_CELL: f32 = 8.0;

impl Pieces {
    /// From (px, py) to the nearest piece within `outer`, knowing that none
    /// lies nearer than `inner`: only the cells the ring between the two
    /// crosses are looked through. 1e15 when nothing lies within `outer`.
    fn nearest_in_ring(&self, px: f32, py: f32, inner: f32, outer: f32) -> f32 {
        if self.count == 0 {
            return 1e15;
        }
        let inner = max2(0.0, inner);
        let mut best = outer * outer;
        let mut found = false;
        let mut visit = |r: i32, c: i32| {
            let cell = r as usize * self.columns as usize + c as usize;
            // SAFETY: a cell of the index; its members are pieces.
            unsafe {
                let (from, to) = (*self.first.add(cell), *self.first.add(cell + 1));
                for k in from..to {
                    let m = *self.members.add(k as usize) as usize;
                    let (ax, ay, bx, by) = (*self.ax.add(m), *self.ay.add(m), *self.bx.add(m), *self.by.add(m));
                    let (ex, ey) = (bx - ax, by - ay);
                    let (wx, wy) = (px - ax, py - ay);
                    let length = ex * ex + ey * ey;
                    let t = if length > 0.0 { clamp((wx * ex + wy * ey) / length, 0.0, 1.0) } else { 0.0 };
                    let (dx, dy) = (wx - t * ex, wy - t * ey);
                    let d = dx * dx + dy * dy;
                    if d <= best {
                        best = d;
                        found = true;
                    }
                }
            }
        };
        let r0 = 0.max(cut(((py - outer - self.top) / PIECE_CELL).floor()));
        let r1 = (self.rows - 1).min(cut(((py + outer - self.top) / PIECE_CELL).floor()));
        let mut r = r0;
        while r <= r1 {
            let y0 = self.top + r as f32 * PIECE_CELL;
            let y1 = y0 + PIECE_CELL;
            let near_y = if py < y0 {
                y0 - py
            } else if py > y1 {
                py - y1
            } else {
                0.0
            };
            let far_y = max2((py - y0).abs(), (py - y1).abs());
            if near_y > outer {
                r += 1;
                continue;
            }
            let half = (outer * outer - near_y * near_y).sqrt();
            let c0 = 0.max(cut(((px - half - self.left) / PIECE_CELL).floor()));
            let c1 = (self.columns - 1).min(cut(((px + half - self.left) / PIECE_CELL).floor()));
            // The cells of this row wholly inside the inner circle hold nothing.
            let (mut h0, mut h1) = (c1 + 1, c1);
            if far_y < inner {
                let hollow = (inner * inner - far_y * far_y).sqrt();
                h0 = cut(((px - hollow - self.left) / PIECE_CELL).ceil());
                h1 = cut(((px + hollow - self.left) / PIECE_CELL).floor()) - 1;
            }
            if h0 > h1 {
                for c in c0..=c1 {
                    visit(r, c);
                }
            } else {
                for c in c0..=c1.min(h0 - 1) {
                    visit(r, c);
                }
                for c in c0.max(h1 + 1)..=c1 {
                    visit(r, c);
                }
            }
            r += 1;
        }
        if found {
            best.sqrt()
        } else {
            1e15
        }
    }
}

/// A corner of the letters' outlines (the C++'s LetterCorner, as doubles):
/// where it is, the normals of the two edges meeting there and their bisector.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub at_x: f64,
    pub at_y: f64,
    pub n1_x: f64,
    pub n1_y: f64,
    pub n2_x: f64,
    pub n2_y: f64,
    pub b_x: f64,
    pub b_y: f64,
}

/// The corners of one side whose mitred join can reach each cell of 32
/// pixels (the C++'s CornerCells).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Corners {
    pub columns: i32,
    pub rows: i32,
    pub corners: *const Corner,
    pub count: usize,
    pub first: *const i32,
    pub members: *const i32,
}

impl Corners {
    fn empty(&self) -> bool {
        self.count == 0
    }
    /// The mitred distance at a pixel: the least over the corners of its cell
    /// whose wedge it lies in.
    fn at(&self, x: i32, y: i32, limit: f64) -> f32 {
        if self.empty() {
            return 1e30;
        }
        let cell = (y / 32) as usize * self.columns as usize + (x / 32) as usize;
        let mut best = 1e30f32;
        let cut = (1.0 / limit) as f32;
        // SAFETY: a cell of the index; its members are corners.
        unsafe {
            let (from, to) = (*self.first.add(cell), *self.first.add(cell + 1));
            for k in from..to {
                let corner = &*self.corners.add(*self.members.add(k as usize) as usize);
                let (nx1, ny1) = (corner.n1_x as f32, corner.n1_y as f32);
                let (nx2, ny2) = (corner.n2_x as f32, corner.n2_y as f32);
                let (bx, by) = (corner.b_x as f32, corner.b_y as f32);
                let sign = if corner.n1_x * corner.n2_y - corner.n1_y * corner.n2_x > 0.0 { 1.0f32 } else { -1.0f32 };
                let dx = (x as f32 + 0.5) - corner.at_x as f32;
                let dy = (y as f32 + 0.5) - corner.at_y as f32;
                // Inside the wedge: on n2's side of n1 and n1's side of n2.
                if (nx1 * dy - ny1 * dx) * sign < 0.0 || (dx * ny2 - dy * nx2) * sign < 0.0 {
                    continue;
                }
                best = min2(best, max_list3(dx * nx1 + dy * ny1, dx * nx2 + dy * ny2, (dx * bx + dy * by) * cut) + 0.5);
            }
        }
        best
    }
}

/// Everything one stack's pixels read (built by textStrokeStackPass).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Stack {
    /// The raster: eight-bit premultiplied where `eight_bit` (red and blue at
    /// `red_at` and `blue_at`), else straight RGBA32F.
    pub pixels: *mut u8,
    pub stride: i64,
    pub width: i32,
    pub height: i32,
    pub eight_bit: i32,
    pub red_at: i32,
    pub blue_at: i32,
    /// Which pixels are the letters' (half covered or more), a byte each.
    pub inside: *const u8,
    /// The fields out of the letters and into them; null when no band goes
    /// that way.
    pub out: *const FieldView,
    pub inward: *const FieldView,
    /// The letters' labels (RGB32, each pixel's letter + 1), their sizes and
    /// opacities, for a text animated letter by letter.
    pub labelled: i32,
    pub ids: *const u8,
    pub ids_stride: i64,
    pub letter_scale: *const f64,
    pub letter_opacity: *const f64,
    pub letters: usize,
    /// Which letter each pixel went with (+1), when asked; else null.
    pub owners: *mut u16,
    pub bands: *const Band,
    pub band_count: usize,
    pub outside_edges: *const f32,
    pub outside_edge_count: usize,
    pub inside_edges: *const f32,
    pub inside_edge_count: usize,
    pub pieces: *const Pieces,
    pub out_corners: *const Corners,
    pub in_corners: *const Corners,
    pub miter_limit: f64,
    pub fade: f32,
    pub outside_most: f32,
    pub narrowest_mitred_outside: f32,
    pub narrowest_mitred_inside: f32,
    pub stroke_only: i32,
    pub letters_on_top: i32,
    /// The part that can show: columns left..right, rows top..bottom.
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

// SAFETY: the host's views, read while the call lasts on every worker of it;
// what is written -- the raster and the owners -- each worker its own rows.
unsafe impl Sync for Stack {}
unsafe impl Sync for FieldView {}
unsafe impl Sync for Pieces {}
unsafe impl Sync for Corners {}

/// `std::max(a, b)` as MSVC has it.
#[inline(always)]
fn max2(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

/// `std::min(a, b)` as MSVC has it.
#[inline(always)]
fn min2(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}

/// `std::clamp(v, lo, hi)` as MSVC has it: the upper bound looked at first.
#[inline(always)]
fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// std::max({a, b, c}) of floats as MSVC's library works it out: one by one
/// from minus infinity, a later one kept only when strictly higher (a value
/// that is no number never stays unless all are, and then the first does).
#[inline(always)]
fn max_list3(a: f32, b: f32, c: f32) -> f32 {
    let (mut result, mut best) = (a, f32::NEG_INFINITY);
    for v in [a, b, c] {
        if best < v {
            result = v;
            best = v;
        }
    }
    result
}

/// `int(x)` as MSVC makes it: cut towards zero, the lowest int for anything
/// out of range or no number.
#[inline(always)]
fn cut(x: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{_mm_cvttss_si32, _mm_set_ss};
        // SAFETY: SSE is every x86-64 processor's.
        unsafe { _mm_cvttss_si32(_mm_set_ss(x)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
            i32::MIN
        } else {
            x as i32
        }
    }
}

/// A list the host hands over, or none.
///
/// # Safety
/// `at` holds `count` of them while the call lasts.
unsafe fn list<'a, T>(at: *const T, count: usize) -> &'a [T] {
    if at.is_null() || count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(at, count)
    }
}

/// The stack's pixels (the C++'s `shade` over the part that can show).
///
/// # Safety
/// Everything `stack` points to holds what it says while the call lasts.
pub unsafe fn stack_pass(stack: &Stack, rows: Parallel) {
    let s = stack;
    let (w, h) = (s.width, s.height);
    if w <= 0 || h <= 0 || s.right <= s.left || s.bottom <= s.top {
        return;
    }
    let inside = list(s.inside, w as usize * h as usize);
    let out = s.out.as_ref();
    let inward = s.inward.as_ref();
    let labelled = s.labelled != 0;
    let letter_scale = list(s.letter_scale, s.letters);
    let letter_opacity = list(s.letter_opacity, s.letters);
    let bands = list(s.bands, s.band_count);
    let outside_edges = list(s.outside_edges, s.outside_edge_count);
    let inside_edges = list(s.inside_edges, s.inside_edge_count);
    let empty_pieces = Pieces {
        left: 0.0,
        top: 0.0,
        columns: 0,
        rows: 0,
        ax: std::ptr::null(),
        ay: std::ptr::null(),
        bx: std::ptr::null(),
        by: std::ptr::null(),
        count: 0,
        first: std::ptr::null(),
        members: std::ptr::null(),
    };
    let pieces = s.pieces.as_ref().unwrap_or(&empty_pieces);
    let no_corners = Corners { columns: 0, rows: 0, corners: std::ptr::null(), count: 0, first: std::ptr::null(), members: std::ptr::null() };
    let out_corners = s.out_corners.as_ref().unwrap_or(&no_corners);
    let in_corners = s.in_corners.as_ref().unwrap_or(&no_corners);
    let (stroke_only, fade, limit) = (s.stroke_only != 0, s.fade, s.miter_limit);
    let owners = Out(s.owners);
    let tell_owners = !s.owners.is_null();

    // The field's distance at a pixel, or -- where an edge of one of `edges`
    // passes through it -- the distance to the outlines themselves.
    let measured = |field: &FieldView, edges: &[f32], x: i32, y: i32, grow: f32| -> f32 {
        let coarse = field.distance(x, y);
        if pieces.count == 0 {
            return coarse;
        }
        let mut edge = false;
        for &width in edges {
            let off = coarse - width * grow;
            if off >= -1.5 && off <= 1.1 {
                edge = true;
                break;
            }
        }
        if !edge {
            return coarse;
        }
        let exact = pieces.nearest_in_ring(x as f32 + 0.5, y as f32 + 0.5, coarse - 1.1, coarse + 0.45) + 0.5;
        if (exact - coarse).abs() <= 2.0 {
            exact
        } else {
            coarse
        }
    };

    // One pixel, straight colour in and out; false where nothing reaches it.
    let shade = {
        #[inline(always)]
        |i: usize, x: i32, y: i32, r: &mut f32, g: &mut f32, b: &mut f32, a: &mut f32| -> bool {
            let letter = clamp(*a, 0.0, 1.0);
            let mut own = -1i32;
            if labelled {
                let from = if inside[i] != 0 {
                    i as i32
                } else {
                    match out {
                        Some(field) => field.site(x, y),
                        None => -1,
                    }
                };
                if from >= 0 {
                    // SAFETY: a pixel of the labels.
                    let id = unsafe { (s.ids.offset((from / w) as isize * s.ids_stride as isize) as *const u32).add((from % w) as usize).read_unaligned() };
                    own = (id & 0xff_ffff) as i32 - 1;
                }
                if own >= s.letters as i32 {
                    own = -1;
                }
                if tell_owners {
                    // SAFETY: pixel i, this worker's row.
                    unsafe { *owners.at().add(i) = (own + 1) as u16 };
                }
            }
            let grow = if own >= 0 { letter_scale[own as usize] as f32 } else { 1.0 };
            let show = if own >= 0 {
                let o = letter_opacity[own as usize];
                (if 1.0 < o {
                    1.0
                } else if o < 0.0 {
                    0.0
                } else {
                    o
                }) as f32
            } else {
                1.0
            };
            // An opaque letter pixel with nothing drawn over it.
            if letter >= 1.0 && !stroke_only && inward.is_none() {
                *a = fade * show;
                return true;
            }
            let (mut out_round, mut out_mitred, mut in_round, mut in_mitred) = (1e6f32, 1e6f32, 1e6f32, 1e6f32);
            if let Some(field) = out {
                let coarse = field.distance(x, y);
                let mitre = if out_corners.empty() || coarse < s.narrowest_mitred_outside * grow - 1.5 {
                    1e30
                } else {
                    out_corners.at(x, y, limit)
                };
                if letter <= 0.0 && min2(coarse, mitre) > s.outside_most * grow + 2.5 {
                    return false;
                }
                out_round = if inside[i] != 0 { coarse } else { measured(field, outside_edges, x, y, grow) };
                out_mitred = min2(out_round, mitre);
            } else if letter <= 0.0 {
                return false;
            }
            if let Some(field) = inward {
                let into = field.distance(x, y);
                in_round = if inside[i] != 0 { measured(field, inside_edges, x, y, grow) } else { into };
                in_mitred = if in_corners.empty() || into < s.narrowest_mitred_inside * grow - 1.5 {
                    in_round
                } else {
                    min2(in_round, in_corners.at(x, y, limit))
                };
            }
            let (mut cr, mut cg, mut cb, mut ca) = (0f32, 0f32, 0f32, 0f32);
            let mut over = |sr: f32, sg: f32, sb: f32, sa: f32| {
                if sa <= 0.0 {
                    return;
                }
                if sa >= 1.0 || ca <= 0.0 {
                    cr = sr;
                    cg = sg;
                    cb = sb;
                    ca = min2(sa, 1.0);
                    return;
                }
                let next = sa + ca * (1.0 - sa);
                if next <= 0.0 {
                    return;
                }
                let k = 1.0f32 / next;
                cr = (sr * sa + cr * ca * (1.0 - sa)) * k;
                cg = (sg * sa + cg * ca * (1.0 - sa)) * k;
                cb = (sb * sa + cb * ca * (1.0 - sa)) * k;
                ca = next;
            };
            // Outside bands, widest first; they reach under the letters.
            if out.is_some() {
                for band in bands.iter().rev() {
                    if band.outside <= 0.0 {
                        continue;
                    }
                    let distance = if band.mitred != 0 { out_mitred } else { out_round };
                    over(
                        band.r,
                        band.g,
                        band.b,
                        clamp(band.outside * grow + 0.5 - distance, 0.0, 1.0) * band.a * (if stroke_only { 1.0 - letter } else { 1.0 }),
                    );
                }
            }
            // The letters themselves, keeping whatever colour each one was given.
            if !stroke_only {
                over(*r, *g, *b, letter);
            }
            // Inside bands on top, held to the letters' own coverage.
            if inward.is_some() {
                for band in bands.iter().rev() {
                    if band.inside <= 0.0 {
                        continue;
                    }
                    let distance = if band.mitred != 0 { in_mitred } else { in_round };
                    let mut cover = clamp(band.inside * grow + 0.5 - distance, 0.0, 1.0) * letter;
                    if band.outside > 0.0 && letter > 0.0 && letter < 1.0 && out.is_some() {
                        cover += clamp(band.outside * grow + 0.5 - (if band.mitred != 0 { out_mitred } else { out_round }), 0.0, 1.0) * (1.0 - letter);
                    }
                    over(band.r, band.g, band.b, min2(cover, 1.0) * band.a);
                }
            }
            *r = cr;
            *g = cg;
            *b = cb;
            *a = ca * fade * show;
            true
        }
    };

    let letters_on_top = s.letters_on_top != 0;
    let (eight_bit, red_at, blue_at) = (s.eight_bit != 0, s.red_at as usize, s.blue_at as usize);
    let base = Out(s.pixels);
    let (left, right, top) = (s.left, s.right, s.top);
    share(rows, s.bottom - s.top, &{
        #[inline(always)]
        |begin, end| {
            for y in top + begin..top + end {
                // SAFETY: row y, this worker's.
                let line = unsafe { base.at().offset(y as isize * s.stride as isize) };
                if eight_bit {
                    for x in left..right {
                        // SAFETY: pixel x of the row.
                        let pixel = unsafe { std::slice::from_raw_parts_mut(line.add(x as usize * 4), 4) };
                        let alpha = i32::from(pixel[3]);
                        if alpha == 255 && letters_on_top {
                            continue;
                        }
                        let (mut a, mut r, mut g, mut b) = (alpha as f32 / 255.0, 0f32, 0f32, 0f32);
                        if alpha != 0 {
                            let k = 1.0f32 / alpha as f32;
                            r = f32::from(pixel[red_at]) * k;
                            g = f32::from(pixel[1]) * k;
                            b = f32::from(pixel[blue_at]) * k;
                        }
                        if !shade(y as usize * w as usize + x as usize, x, y, &mut r, &mut g, &mut b, &mut a) {
                            continue;
                        }
                        a = clamp(a, 0.0, 1.0);
                        let scale_by = a * 255.0;
                        pixel[red_at] = cut(clamp(r, 0.0, 1.0) * scale_by + 0.5) as u8;
                        pixel[1] = cut(clamp(g, 0.0, 1.0) * scale_by + 0.5) as u8;
                        pixel[blue_at] = cut(clamp(b, 0.0, 1.0) * scale_by + 0.5) as u8;
                        pixel[3] = cut(scale_by + 0.5) as u8;
                    }
                } else {
                    for x in left..right {
                        // SAFETY: pixel x of the row, four floats.
                        let p = unsafe { &mut *(line.add(x as usize * 16) as *mut [f32; 4]) };
                        let (mut r, mut g, mut b, mut a) = (p[0], p[1], p[2], p[3]);
                        if a >= 1.0 && letters_on_top {
                            continue;
                        }
                        if !shade(y as usize * w as usize + x as usize, x, y, &mut r, &mut g, &mut b, &mut a) {
                            *p = [0.0; 4];
                            continue;
                        }
                        *p = [r, g, b, a];
                    }
                }
            }
        }
    });
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;
    use std::ffi::c_void;

    /// textStrokeStackPass's pixels.
    ///
    /// # Safety
    /// Everything `stack` points to holds what it says while the call lasts.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_text_stroke_stack(stack: *const Stack, rows: Option<ParallelFor>, host: *mut c_void) {
        let (Some(stack), Some(rows)) = (stack.as_ref(), rows) else { return };
        if stack.pixels.is_null() || stack.inside.is_null() {
            return;
        }
        stack_pass(stack, Parallel { run: rows, host });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_piece_in_a_ring() {
        // One piece along y = 10 from x = 0 to 40, filed in every cell.
        let (ax, ay, bx, by) = ([0f32], [10f32], [40f32], [10f32]);
        let columns = 6;
        let rows = 4;
        let cells = (columns * rows) as usize;
        let first: Vec<i32> = (0..=cells as i32).collect();
        let members = vec![0i32; cells];
        let pieces = Pieces {
            left: 0.0,
            top: 0.0,
            columns,
            rows,
            ax: ax.as_ptr(),
            ay: ay.as_ptr(),
            bx: bx.as_ptr(),
            by: by.as_ptr(),
            count: 1,
            first: first.as_ptr(),
            members: members.as_ptr(),
        };
        assert_eq!(pieces.nearest_in_ring(20.0, 13.0, 0.0, 5.0), 3.0);
        assert_eq!(pieces.nearest_in_ring(20.0, 30.0, 0.0, 5.0), 1e15);
    }

    #[test]
    fn max_of_three_skips_what_is_no_number() {
        assert_eq!(max_list3(f32::NAN, 1.0, 0.5), 1.0);
        assert!(max_list3(f32::NAN, f32::NAN, f32::NAN).is_nan());
        assert_eq!(max_list3(2.0, 2.0, 1.0), 2.0);
    }
}
