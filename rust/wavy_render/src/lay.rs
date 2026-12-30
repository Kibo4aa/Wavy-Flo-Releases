//! Pictures laid onto pictures quickly, in place of tiny-skia's draw_pixmap
//! -- whose patterns always take its slow pipeline, over all of the picture
//! they are laid on: a layer's picture laid onto the frame only where it
//! drew, by Qt's own composition (wavy_core::composite) on the workers; a
//! picture placed by an affine transform read between its pixels a row to
//! a worker.

use std::sync::OnceLock;

use tiny_skia::{BlendMode, FilterQuality, Mask, Pixmap, Transform as Sk};
use wavy_core::composite::{self, Kind};

use crate::between::{self, Added, Along, Columns, End, Laid, Words};
use crate::filled::{nought, Filled, BAND};
use crate::fog::OnPlane;
use crate::share;

/// QPainter's composition mode for a blend mode, where Qt's composition
/// lays it.
pub fn qt_mode(mode: BlendMode) -> Option<i32> {
    Some(match mode {
        BlendMode::SourceOver => composite::SOURCE_OVER,
        BlendMode::Source => composite::SOURCE,
        BlendMode::Plus => composite::PLUS,
        BlendMode::Multiply => composite::MULTIPLY,
        BlendMode::Screen => composite::SCREEN,
        BlendMode::Overlay => composite::OVERLAY,
        BlendMode::Darken => composite::DARKEN,
        BlendMode::Lighten => composite::LIGHTEN,
        BlendMode::ColorDodge => composite::COLOR_DODGE,
        BlendMode::ColorBurn => composite::COLOR_BURN,
        BlendMode::HardLight => composite::HARD_LIGHT,
        BlendMode::SoftLight => composite::SOFT_LIGHT,
        BlendMode::Difference => composite::DIFFERENCE,
        BlendMode::Exclusion => composite::EXCLUSION,
        _ => return None,
    })
}

/// The box round a picture's pixels that are not clear, [x0, y0, x1, y1)
/// -- None when every one is -- its rows looked through on the workers.
///
/// Only what may still make the box larger is looked at: the rows down to the first that
/// holds anything and up to the last, and between them what lies to the left and to the
/// right of all that was found so far.
pub fn drawn_box(p: &Pixmap) -> Option<[u32; 4]> {
    let row = p.width() as usize * 4;
    share::fold_rows(
        p.data(),
        row,
        p.width() as usize,
        #[inline(always)]
        |y, rows| {
            let holds = |r: &[u8]| r.chunks(STRETCH).any(|s| !nought(s));
            let top = rows.chunks_exact(row).position(holds)?;
            let bottom = rows.chunks_exact(row).rposition(holds)? + 1;
            let (mut left, mut right) = (row, 0);
            for r in rows[top * row..bottom * row].chunks_exact(row) {
                if let Some(k) = r[..left].chunks(STRETCH).position(|s| !nought(s)) {
                    let at = k * STRETCH;
                    left = at + r[at..].chunks_exact(4).position(|c| c != [0, 0, 0, 0])? * 4;
                }
                if let Some(k) = r[right..].rchunks(STRETCH).position(|s| !nought(s)) {
                    let end = row - k * STRETCH;
                    right = r[..end].chunks_exact(4).rposition(|c| c != [0, 0, 0, 0])? * 4 + 4;
                }
            }
            Some([left as u32 / 4, (y + top) as u32, right as u32 / 4, (y + bottom) as u32])
        },
        |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
    )
}

/// Clears the box [x0, y0, x1, y1) of a picture.
pub fn clear_box(p: &mut Pixmap, b: [u32; 4]) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    share::rows(&mut p.data_mut()[y0 * row..y1 * row], row, x1 - x0, |_, part| {
        part.chunks_exact_mut(row).flat_map(|r| r[x0 * 4..x1 * 4].chunks_mut(STRETCH)).filter(|r| !nought(r)).for_each(|r| r.fill(0));
    });
}

/// Bytes looked at together for whether they are all clear (most of a thin
/// shape's box, or a text's, is), and then passed over.
const STRETCH: usize = 64;

/// The part of a picture within box `b` taken out as a picture of its own,
/// and the box left clear (a layer's drawing handed to the card).
pub fn cut_box(p: &mut Pixmap, b: [u32; 4]) -> Option<Pixmap> {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2].min(p.width()) as usize, b[3].min(p.height()) as usize);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut own = Pixmap::new((x1 - x0) as u32, (y1 - y0) as u32)?;
    let wide = (x1 - x0) * 4;
    for (k, out) in own.data_mut().chunks_exact_mut(wide).enumerate() {
        let from = &mut p.data_mut()[(y0 + k) * row + x0 * 4..(y0 + k) * row + x1 * 4];
        out.copy_from_slice(from);
        from.fill(0);
    }
    Some(own)
}

/// What was cut out of box `b` of a picture put back there: over nothing.
pub fn put_back(p: &mut Pixmap, own: &Pixmap, b: [u32; 4]) {
    let (row, wide) = (p.width() as usize * 4, own.width() as usize * 4);
    let (x, y) = (b[0] as usize * 4, b[1] as usize);
    for (k, from) in own.data().chunks_exact(wide).enumerate() {
        p.data_mut()[(y + k) * row + x..][..wide].copy_from_slice(from);
    }
}

/// Each byte of a picture within box `b` added to its sum (a shutter's
/// samples summed, eight bits each, at most 257 of them).
#[cfg(test)]
pub fn add_box(sums: &mut [u16], p: &Pixmap, b: [u32; 4]) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != p.data().len() {
        return;
    }
    share::rows_read(&mut sums[y0 * row..y1 * row], row, &p.data()[y0 * row..y1 * row], row, x1 - x0, |_, s, d| {
        for (s, d) in s.chunks_exact_mut(row).zip(d.chunks_exact(row)) {
            for (sum, &v) in s[x0 * 4..x1 * 4].iter_mut().zip(&d[x0 * 4..x1 * 4]) {
                *sum += u16::from(v);
            }
        }
    });
}

/// The same, the picture's box cleared as it is read.
pub fn add_and_clear_box(sums: &mut [u16], p: &mut Pixmap, b: [u32; 4]) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != p.data().len() {
        return;
    }
    share::rows2(&mut sums[y0 * row..y1 * row], row, &mut p.data_mut()[y0 * row..y1 * row], row, x1 - x0, |_, s, d| {
        for (s, d) in s.chunks_exact_mut(row).zip(d.chunks_exact_mut(row)) {
            for (s, d) in s[x0 * 4..x1 * 4].chunks_mut(STRETCH).zip(d[x0 * 4..x1 * 4].chunks_mut(STRETCH)) {
                if nought(d) {
                    continue;
                }
                for (sum, v) in s.iter_mut().zip(d) {
                    *sum += u16::from(*v);
                    *v = 0;
                }
            }
        }
    });
}

/// The same for one that is to be laid in a mode two sums are taken for (once.rs's `Sides`),
/// `fade` (0 to 255) of it: two rows of sums to a row of the picture.
pub(crate) fn add_sides_and_clear_box(sums: &mut [u16], p: &mut Pixmap, b: [u32; 4], fade: u32) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != p.data().len() * 2 {
        return;
    }
    let own = x0 * 4..x1 * 4;
    share::rows2(&mut sums[y0 * row * 2..y1 * row * 2], row * 2, &mut p.data_mut()[y0 * row..y1 * row], row, x1 - x0, #[inline(always)] |_, s, d| {
        for (s, d) in s.chunks_exact_mut(row * 2).zip(d.chunks_exact_mut(row)) {
            let (sums, past) = s.split_at_mut(row);
            crate::once::add_sides_and_clear(&mut sums[own.clone()], &mut past[own.clone()], &mut d[own.clone()], fade);
        }
    });
}

/// A shutter's sample blended onto what lies beneath, summed: `over` is
/// `under` with the sample laid on it within box `b`, and what that changed is
/// added -- a byte that fell as what it is short of 65536, so that the sums
/// are whole again once `under` itself is added as often as there were samples
/// (add_times_box). `over` is left as `under` is, for the next.
pub fn add_change_and_undo_box(sums: &mut [u16], over: &mut Pixmap, under: &Pixmap, b: [u32; 4]) {
    let row = under.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != under.data().len() || over.data().len() != sums.len() {
        return;
    }
    let under = &under.data()[y0 * row..y1 * row];
    share::rows2(&mut sums[y0 * row..y1 * row], row, &mut over.data_mut()[y0 * row..y1 * row], row, x1 - x0, |first, s, d| {
        let under = &under[first * row..];
        for ((s, d), u) in s.chunks_exact_mut(row).zip(d.chunks_exact_mut(row)).zip(under.chunks_exact(row)) {
            let changed = s[x0 * 4..x1 * 4].chunks_mut(STRETCH).zip(d[x0 * 4..x1 * 4].chunks_mut(STRETCH)).zip(u[x0 * 4..x1 * 4].chunks(STRETCH));
            for ((s, d), u) in changed.filter(|((_, d), u)| **d != **u) {
                for ((sum, &v), &was) in s.iter_mut().zip(&*d).zip(u) {
                    *sum = sum.wrapping_add(u16::from(v)).wrapping_sub(u16::from(was));
                }
                d.copy_from_slice(u);
            }
        }
    });
}

/// Each byte of a picture within box `b` added `times` over to its sum (257 at
/// the most).
pub fn add_times_box(sums: &mut [u16], p: &Pixmap, times: u16, b: [u32; 4]) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != p.data().len() {
        return;
    }
    share::rows_read(&mut sums[y0 * row..y1 * row], row, &p.data()[y0 * row..y1 * row], row, x1 - x0, |_, s, d| {
        for (s, d) in s.chunks_exact_mut(row).zip(d.chunks_exact(row)) {
            for (sum, &v) in s[x0 * 4..x1 * 4].iter_mut().zip(&d[x0 * 4..x1 * 4]) {
                *sum = sum.wrapping_add(u16::from(v) * times);
            }
        }
    });
}

/// Box `b` of a picture put onto another of the same size as it is.
pub fn copy_box(onto: &mut Pixmap, p: &Pixmap, b: [u32; 4]) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || onto.data().len() != p.data().len() {
        return;
    }
    share::rows_read(&mut onto.data_mut()[y0 * row..y1 * row], row, &p.data()[y0 * row..y1 * row], row, x1 - x0, |_, o, d| {
        for (o, d) in o.chunks_exact_mut(row).zip(d.chunks_exact(row)) {
            o[x0 * 4..x1 * 4].copy_from_slice(&d[x0 * 4..x1 * 4]);
        }
    });
}

/// The painter's opacity in 256ths, as QPainter::setOpacity keeps it.
pub fn opacity_256(opacity: f64) -> u32 {
    (opacity.clamp(0.0, 1.0) * 256.0) as u32
}

/// An opacity as fade_box takes it: the alpha (0 to 255) Qt lays a picture
/// at under the painter's opacity (qt_blend_argb32_on_argb32's).
pub fn opacity_byte(opacity: f32) -> u32 {
    (opacity_256(f64::from(opacity)) * 255) >> 8
}

/// What fade_box makes of each byte at opacity `o` (0 to 255), no clip:
/// Qt's BYTE_MUL.
fn fade_table(o: u32) -> [u8; 256] {
    let o = o.min(255);
    std::array::from_fn(|c| {
        let t = c as u32 * o;
        ((t + (t >> 8) + 0x80) >> 8) as u8
    })
}

/// The same, made once for each opacity: a thousand copies of a layer are faded
/// each by its own.
fn faded(o: u32) -> &'static [u8; 256] {
    static ALL: std::sync::LazyLock<Vec<[u8; 256]>> = std::sync::LazyLock::new(|| (0..256).map(fade_table).collect());
    &ALL[o.min(255) as usize]
}

/// add_and_clear_box with the picture faded to opacity `o` (0 to 255) as
/// it is read, as fade_box would have faded it first: one pass, not two.
pub fn add_faded_and_clear_box(sums: &mut [u16], p: &mut Pixmap, b: [u32; 4], o: u32) {
    let row = p.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || sums.len() != p.data().len() {
        return;
    }
    let table = fade_table(o);
    share::rows2(&mut sums[y0 * row..y1 * row], row, &mut p.data_mut()[y0 * row..y1 * row], row, x1 - x0, |_, s, d| {
        for (s, d) in s.chunks_exact_mut(row).zip(d.chunks_exact_mut(row)) {
            for (s, d) in s[x0 * 4..x1 * 4].chunks_mut(STRETCH).zip(d[x0 * 4..x1 * 4].chunks_mut(STRETCH)) {
                if nought(d) {
                    continue;
                }
                for (sum, v) in s.iter_mut().zip(d) {
                    *sum += u16::from(table[usize::from(*v)]);
                    *v = 0;
                }
            }
        }
    });
}

/// A picture's box times an opacity and a clip, in place, as laying it
/// would take them.
pub fn fade_box(picture: &mut Pixmap, b: [u32; 4], opacity: f32, clip: Option<&Mask>) {
    let (w, h) = (picture.width(), picture.height());
    let row = w as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    let o = opacity_byte(opacity);
    if x1 <= x0 || y1 <= y0 || (o >= 255 && clip.is_none()) {
        return;
    }
    // No clip: every byte the same way, from a table.
    if clip.is_none() {
        let table = fade_table(o);
        share::rows(&mut picture.data_mut()[y0 * row..y1 * row], row, x1 - x0, |_, part| {
            for r in part.chunks_exact_mut(row).flat_map(|r| r[x0 * 4..x1 * 4].chunks_mut(STRETCH)).filter(|r| !nought(r)) {
                for c in r {
                    *c = table[usize::from(*c)];
                }
            }
        });
        return;
    }
    let clip = clip.filter(|m| m.width() == w && m.height() == h).map(|m| m.data());
    share::rows(&mut picture.data_mut()[y0 * row..y1 * row], row, x1 - x0, |first, part| {
        for (k, r) in part.chunks_exact_mut(row).enumerate() {
            let y = y0 + first + k;
            for x in x0..x1 {
                let m = clip.map_or(255, |c| u32::from(c[y * w as usize + x]));
                let f = o * m;
                if f == 255 * 255 {
                    continue;
                }
                for c in &mut r[x * 4..x * 4 + 4] {
                    *c = ((u32::from(*c) * f + 32512) / 65025) as u8;
                }
            }
        }
    });
}

/// The same, the sums cleared as they are read (ready for the next layer).
pub fn average_and_clear_box(sums: &mut [u16], count: u64, out: &mut Pixmap, b: [u32; 4]) {
    let row = out.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || count == 0 || sums.len() != out.data().len() {
        return;
    }
    let mean = between::Mean::of(count);
    share::rows2(&mut out.data_mut()[y0 * row..y1 * row], row, &mut sums[y0 * row..y1 * row], row, x1 - x0, |_, o, s| {
        for (o, s) in o.chunks_exact_mut(row).zip(s.chunks_exact_mut(row)) {
            let sums = &mut s[x0 * 4..x1 * 4];
            mean.read(sums, &mut o[x0 * 4..x1 * 4]);
            sums.fill(0);
        }
    });
}

/// averageBytes within box `b`: each sum over `count`, rounded, into `out`.
pub fn average_box(sums: &[u16], count: u64, out: &mut Pixmap, b: [u32; 4]) {
    let row = out.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 || count == 0 || sums.len() != out.data().len() {
        return;
    }
    let mean = between::Mean::of(count);
    share::rows_read(&mut out.data_mut()[y0 * row..y1 * row], row, &sums[y0 * row..y1 * row], row, x1 - x0, |_, o, s| {
        for (o, s) in o.chunks_exact_mut(row).zip(s.chunks_exact(row)) {
            mean.read(&s[x0 * 4..x1 * 4], &mut o[x0 * 4..x1 * 4]);
        }
    });
}

/// A picture the size of `canvas` laid onto it as draw_pixmap(paint, clip)
/// lays it -- times its opacity and the clip, with its blend mode -- but
/// only within the box round what it drew; the picture left clear after,
/// ready for the next. False when it drew nothing.
pub fn lay(canvas: &mut Pixmap, picture: &mut Pixmap, opacity: f32, mode: BlendMode, clip: Option<&Mask>) -> bool {
    lay_within(canvas, picture, None, opacity, mode, clip).is_some()
}

/// The same, `within` the box the picture's drawing says it touched when it
/// knows (nothing drawn outside it), else the box looked for; the box laid,
/// None when nothing was drawn.
pub fn lay_within(canvas: &mut Pixmap, picture: &mut Pixmap, within: Option<[u32; 4]>, opacity: f32, mode: BlendMode, clip: Option<&Mask>) -> Option<[u32; 4]> {
    let (w, h) = (picture.width(), picture.height());
    let b = match within {
        Some(b) => {
            let b = [b[0].min(w), b[1].min(h), b[2].min(w), b[3].min(h)];
            if b[2] <= b[0] || b[3] <= b[1] {
                return None;
            }
            b
        }
        None => drawn_box(picture)?,
    };
    if canvas.width() != w || canvas.height() != h {
        // Not the frame's own size: as tiny-skia lays it.
        let paint = tiny_skia::PixmapPaint { opacity, blend_mode: mode, ..tiny_skia::PixmapPaint::default() };
        canvas.draw_pixmap(0, 0, picture.as_ref(), &paint, Sk::identity(), clip);
        clear_box(picture, b);
        return Some(b);
    }
    lay_box(canvas, picture, b, opacity, mode, clip);
    clear_box(picture, b);
    Some(b)
}

/// Two boxes' union.
pub fn union(a: Option<[u32; 4]>, b: [u32; 4]) -> [u32; 4] {
    match a {
        Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
        None => b,
    }
}

/// `picture` laid onto `canvas` (both the same size) within box `b`.
fn lay_box(canvas: &mut Pixmap, picture: &mut Pixmap, b: [u32; 4], opacity: f32, mode: BlendMode, clip: Option<&Mask>) {
    let (w, h) = (canvas.width(), canvas.height());
    let row = w as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    // Times the opacity and the clip, as the paint's opacity and the
    // painter's clip take it.
    fade_box(picture, b, opacity, clip);
    // Clip to Below and Cut Out Below, as Qt composes them.
    if matches!(mode, BlendMode::SourceAtop | BlendMode::DestinationOut) {
        crate::blend::porter_duff(canvas, picture, b, mode);
        return;
    }
    let Some(qt) = qt_mode(mode) else {
        // A mode Qt's composition does not lay: as tiny-skia lays it.
        let paint = tiny_skia::PixmapPaint { blend_mode: mode, ..tiny_skia::PixmapPaint::default() };
        canvas.draw_pixmap(0, 0, picture.as_ref(), &paint, Sk::identity(), None);
        return;
    };
    let stride = row as isize;
    // SAFETY: both pictures are w x h, four bytes a pixel at `stride`, and
    // the canvas is borrowed whole for the call.
    unsafe {
        composite::composite(
            canvas.data_mut().as_mut_ptr(),
            stride,
            Kind::Rgba8888,
            w as i32,
            h as i32,
            picture.data().as_ptr(),
            stride,
            Kind::Rgba8888,
            w as i32,
            h as i32,
            0,
            0,
            [x0 as i32, y0 as i32, x1 as i32, y1 as i32],
            qt,
            crate::effects::rows_for((x1 - x0) * (y1 - y0)),
        );
    }
}

/// A picture laid over `onto` with its top left at whole pixel (x, y),
/// SourceOver, as draw_pixmap(x, y) lays it unscaled. The box it covers.
pub fn put(onto: &mut Pixmap, picture: &Pixmap, x: i32, y: i32) -> [u32; 4] {
    let (w, h) = (onto.width() as i32, onto.height() as i32);
    let covered = [
        x.clamp(0, w) as u32,
        y.clamp(0, h) as u32,
        x.saturating_add(picture.width() as i32).clamp(0, w) as u32,
        y.saturating_add(picture.height() as i32).clamp(0, h) as u32,
    ];
    // SAFETY: each picture four bytes a pixel at its own stride; the
    // destination borrowed whole, the source another picture.
    unsafe {
        composite::composite(
            onto.data_mut().as_mut_ptr(),
            w as isize * 4,
            Kind::Rgba8888,
            w,
            h,
            picture.data().as_ptr(),
            picture.width() as isize * 4,
            Kind::Rgba8888,
            picture.width() as i32,
            picture.height() as i32,
            x,
            y,
            [0, 0, w, h],
            composite::SOURCE_OVER,
            crate::effects::rows_for((covered[2] - covered[0]) as usize * (covered[3] - covered[1]) as usize),
        );
    }
    covered
}

/// The same onto rows of a frame `w` pixels wide, on this thread: `y` from the
/// first of them; no farther than from and to those columns.
pub(crate) fn put_rows(onto: &mut [u32], w: usize, picture: &Pixmap, x: i32, y: i32, [x0, x1]: [usize; 2]) {
    let tall = onto.len() / w.max(1);
    // SAFETY: as put.
    unsafe {
        composite::composite(
            onto.as_mut_ptr() as *mut u8,
            w as isize * 4,
            Kind::Rgba8888,
            w as i32,
            tall as i32,
            picture.data().as_ptr(),
            picture.width() as isize * 4,
            Kind::Rgba8888,
            picture.width() as i32,
            picture.height() as i32,
            x,
            y,
            [x0 as i32, 0, x1 as i32, tall as i32],
            composite::SOURCE_OVER,
            crate::effects::rows_for(0),
        );
    }
}

/// What becomes of a picture's pixels between being read and being laid,
/// where its layer is lit, in the camera's fog or faded: done a stretch at a time
/// as it is laid, in the order and with the sums of the passes over a whole
/// picture one after another (fog_picture, fade_box, the lay) -- the same
/// pixels, and the box it lies in gone over once, not five times.
#[derive(Clone)]
pub(crate) struct Dress {
    pub(crate) light: Option<crate::lights::OnPlane>,
    pub(crate) fog: Option<OnPlane>,
    /// The opacity, 0 to 255, and what it makes of each byte.
    pub(crate) opacity: u32,
    fade: Option<&'static [u8; 256]>,
}

impl Dress {
    pub(crate) fn new(fog: Option<OnPlane>, opacity: f32) -> Dress {
        let o = opacity_byte(opacity);
        Dress { light: None, fog, opacity: o, fade: (o < 255).then(|| faded(o)) }
    }

    /// The same with light on it.
    pub(crate) fn lit(self, light: Option<crate::lights::OnPlane>) -> Dress {
        Dress { light, ..self }
    }

    /// `read`, read for row `y` of the frame from column `x` on, laid over what
    /// is there (`onto`) and left clear.
    pub(crate) fn lay(&self, onto: &mut [u32], read: &mut [u32], x: usize, y: usize) {
        let n = onto.len().min(read.len());
        // SAFETY: words seen as the bytes they are.
        let bytes = unsafe { std::slice::from_raw_parts_mut(read.as_mut_ptr() as *mut u8, n * 4) };
        if let Some(light) = &self.light {
            light.row(bytes, x, y);
        }
        if let Some(fog) = &self.fog {
            fog.row(bytes, x, y);
        }
        if let Some(fade) = &self.fade {
            for c in bytes.chunks_mut(STRETCH).filter(|c| !nought(c)).flatten() {
                *c = fade[usize::from(*c)];
            }
        }
        // SAFETY: a row of `n` pixels each, the destination borrowed whole.
        unsafe {
            composite::composite(
                onto.as_mut_ptr() as *mut u8,
                n as isize * 4,
                Kind::Rgba8888,
                n as i32,
                1,
                bytes.as_ptr(),
                n as isize * 4,
                Kind::Rgba8888,
                n as i32,
                1,
                0,
                0,
                [0, 0, n as i32, 1],
                composite::SOURCE_OVER,
                crate::effects::rows_for(0),
            );
        }
        bytes.fill(0);
    }
}

/// What a picture is laid with: where it is clear, and what its pixels go
/// through on the way.
#[derive(Clone, Copy, Default)]
pub(crate) struct With<'a> {
    pub(crate) filled: Option<&'a Filled>,
    pub(crate) dress: Option<&'a Dress>,
}

/// put, dressed.
pub(crate) fn put_dressed(onto: &mut Pixmap, picture: &Pixmap, x: i32, y: i32, dress: &Dress) -> [u32; 4] {
    let (w, h) = (onto.width() as i32, onto.height() as i32);
    let covered = [
        x.clamp(0, w) as u32,
        y.clamp(0, h) as u32,
        x.saturating_add(picture.width() as i32).clamp(0, w) as u32,
        y.saturating_add(picture.height() as i32).clamp(0, h) as u32,
    ];
    let [x0, y0, x1, y1] = covered.map(|v| v as usize);
    if x1 <= x0 || y1 <= y0 {
        return covered;
    }
    let (row, across) = (w as usize * 4, picture.width() as usize * 4);
    // Where in the picture the frame's first pixel covered is.
    let (from, down) = ((x0 as i32 - x) as usize * 4, (y0 as i32 - y) as usize);
    let data = picture.data();
    share::rows(&mut onto.data_mut()[y0 * row..y1 * row], row, (x1 - x0) * 2, |first, part| {
        let (mut read, mut laid) = (vec![0u32; x1 - x0], vec![0u32; x1 - x0]);
        for (k, r) in part.chunks_exact_mut(row).enumerate() {
            let line = &data[(down + first + k) * across + from..][..(x1 - x0) * 4];
            if nought(line) {
                continue;
            }
            for (word, pixel) in read.iter_mut().zip(line.chunks_exact(4)) {
                *word = u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            }
            let onto = &mut r[x0 * 4..x1 * 4];
            for (word, pixel) in laid.iter_mut().zip(onto.chunks_exact(4)) {
                *word = u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            }
            dress.lay(&mut laid, &mut read, x0, y0 + first + k);
            for (pixel, word) in onto.chunks_exact_mut(4).zip(&laid) {
                pixel.copy_from_slice(&word.to_ne_bytes());
            }
        }
    });
    covered
}

/// Of `t` = x + 0.5 along a row, where `a * t + b` lies in [0, limit):
/// the span narrowed to it.
fn narrow(a: f32, b: f32, limit: f32, span: &mut (f32, f32)) {
    if a.abs() < 1e-12 {
        if !(b >= 0.0 && b < limit) {
            *span = (1.0, 0.0);
        }
        return;
    }
    let (t0, t1) = (-b / a, (limit - b) / a);
    let (t0, t1) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
    span.0 = span.0.max(t0);
    span.1 = span.1.min(t1);
}

/// A premultiplied picture laid over `onto` (SourceOver) through an affine
/// `transform`, at `opacity`, within `mask` if there is one, as draw_pixmap
/// draws it: every pixel whose middle the placed picture covers takes the
/// picture there, read between its four nearest pixels (Bilinear) or at the
/// nearest (Nearest), held to its edges. The box it may have drawn in; None,
/// with nothing drawn, for a transform that cannot be undone or a quality
/// it does not read.
pub fn draw_image(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32, quality: FilterQuality, mask: Option<&Mask>) -> Option<[u32; 4]> {
    draw_image_with(onto, picture, transform, opacity, quality, mask, With::default(), true)
}

/// The same, passing over what the picture is known to be clear in, and
/// dressed.
pub(crate) fn draw_image_over(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32, quality: FilterQuality, with: With) -> Option<[u32; 4]> {
    draw_image_with(onto, picture, transform, opacity, quality, None, with, true)
}

/// Where a picture read through an affine transform lies on a frame.
pub(crate) struct Lies {
    /// The frame's pixels to the picture's.
    pub(crate) inv: Sk,
    pub(crate) bilinear: bool,
    /// The box of the frame it may be drawn in; empty where it is not.
    pub(crate) covers: [usize; 4],
}

impl Lies {
    /// A picture `sw` x `sh` on a frame `w` x `h`; None for a transform that
    /// cannot be undone or a quality it is not read in.
    pub(crate) fn of((w, h): (u32, u32), (sw, sh): (u32, u32), transform: Sk, opacity: f32, quality: FilterQuality) -> Option<Lies> {
        if !matches!(quality, FilterQuality::Bilinear | FilterQuality::Nearest) {
            return None;
        }
        // Moved alone, it is read at the nearest pixel, as tiny-skia (and Qt's
        // raster engine, by whole pixels) reads it.
        let quality = if transform.sx == 1.0 && transform.sy == 1.0 && transform.kx == 0.0 && transform.ky == 0.0 { FilterQuality::Nearest } else { quality };
        let inv = transform.invert()?;
        let (pw, ph) = (sw as f32, sh as f32);
        let mut corners = [
            tiny_skia::Point::from_xy(0.0, 0.0),
            tiny_skia::Point::from_xy(pw, 0.0),
            tiny_skia::Point::from_xy(pw, ph),
            tiny_skia::Point::from_xy(0.0, ph),
        ];
        transform.map_points(&mut corners);
        let (mut lx, mut ly, mut hx, mut hy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for c in &corners {
            lx = lx.min(c.x);
            ly = ly.min(c.y);
            hx = hx.max(c.x);
            hy = hy.max(c.y);
        }
        if !(lx.is_finite() && ly.is_finite() && hx.is_finite() && hy.is_finite()) {
            return None;
        }
        let x0 = (lx.floor().max(0.0) as i64).min(i64::from(w)) as usize;
        let y0 = (ly.floor().max(0.0) as i64).min(i64::from(h)) as usize;
        let x1 = (hx.ceil().max(0.0) as i64).min(i64::from(w)) as usize;
        let y1 = (hy.ceil().max(0.0) as i64).min(i64::from(h)) as usize;
        let covers = if x1 <= x0 || y1 <= y0 || (opacity.clamp(0.0, 1.0) * 256.0).round() < 1.0 { [0; 4] } else { [x0, y0, x1, y1] };
        Some(Lies { inv, bilinear: quality == FilterQuality::Bilinear, covers })
    }

    /// Whether every pixel of the frame reads the picture (`Image::read`, held
    /// to the same edges by the same sums). Along a row and down a column what
    /// is held to them only ever grows, or only ever shrinks: the frame's four
    /// corners speak for all of it.
    pub(crate) fn fills(&self, (w, h): (u32, u32), (sw, sh): (u32, u32)) -> bool {
        let inv = &self.inv;
        let read = |x: u32, y: u32| {
            let fy = y as f32 + 0.5;
            let along = Along { u: (inv.sx, inv.kx * fy + inv.tx), v: (inv.ky, inv.sy * fy + inv.ty) };
            let (u, v) = along.place(x as usize);
            u >= 0.0 && u < sw as f32 && v >= 0.0 && v < sh as f32
        };
        w > 0 && h > 0 && [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].into_iter().all(|(x, y)| read(x, y))
    }
}

/// A picture made ready to be read through an affine transform, any rows of
/// the frame at a time: what draw_image works out ahead of them.
pub(crate) struct Image<'a> {
    words: Words<'a>,
    pub(crate) inv: Sk,
    /// Its opacity, 0 to 255.
    op: u32,
    pub(crate) bilinear: bool,
    wide: bool,
    /// The box of the frame it may be drawn in; empty where it is not.
    pub(crate) covers: [usize; 4],
    /// The columns every row reads, where it is not turned.
    columns: OnceLock<Option<Columns>>,
    /// The same where it is only moved.
    moved: OnceLock<Option<Moved>>,
    /// More than one pixel at a time, where that can be done.
    quick: bool,
}

/// Which columns of the frame a picture that is only moved is read by, one
/// beside the other as they lie in it, and which of its own is the first.
struct Moved {
    from: usize,
    to: usize,
    first: usize,
}

/// Pixels laid over others: what `Image::rows` makes of them one by one, opaque
/// ones taken as they are and clear ones passed over a lot at a time.
fn lay_beside(onto: &mut [u32], read: &[u32]) {
    const LOT: usize = 16;
    wavy_lanes::at_best(#[inline(always)] || {
        for (onto, read) in onto.chunks_mut(LOT).zip(read.chunks(LOT)) {
            let (all, any) = read.iter().fold((!0, 0), |(all, any), &s| (all & s, any | s));
            if all >> 24 == 255 {
                onto.copy_from_slice(read);
            } else if any != 0 {
                for (d, &s) in onto.iter_mut().zip(read) {
                    *d = add_held(s, byte_mul(*d, 255 - (s >> 24)));
                }
            }
        }
    });
}

impl<'a> Image<'a> {
    /// For a frame `w` x `h`; None for a transform that cannot be undone or a
    /// quality it does not read.
    pub(crate) fn of(frame: (u32, u32), picture: &'a Pixmap, transform: Sk, opacity: f32, quality: FilterQuality, wide: bool) -> Option<Image<'a>> {
        let Lies { inv, bilinear, covers } = Lies::of(frame, (picture.width(), picture.height()), transform, opacity, quality)?;
        let (sw, sh) = (picture.width() as usize, picture.height() as usize);
        // Whole pixels, four bytes read as one word, as Qt's raster engine reads
        // them: its interpolations and byte multiplications, two channels at a
        // time in a word's two halves.
        // SAFETY: plain bytes seen as words; any part not on a word's boundary
        // is left to the slow way.
        let (head, src, tail) = unsafe { picture.data().align_to::<u32>() };
        if !head.is_empty() || !tail.is_empty() || src.len() < sw * sh {
            return None;
        }
        let words = Words { src, sw, last: (sw as i32 - 1, sh as i32 - 1) };
        // Several pixels at a time where the processor can (the same sums).
        let (quick, wide) = (wide, wide && bilinear && words.many());
        Some(Image { words, inv, op: (opacity.clamp(0.0, 1.0) * 255.0).round() as u32, bilinear, wide, covers, columns: OnceLock::new(), moved: OnceLock::new(), quick })
    }

    /// Its columns, where it is only moved and nothing is done to its pixels:
    /// each is asked for as `read` asks, once for every row.
    fn moved(&self) -> Option<&Moved> {
        let &Image { words, inv, covers: [x0, _, x1, _], .. } = self;
        let as_it_is = self.quick && !self.bilinear && self.op == 255 && (inv.sx, inv.kx, inv.ky) == (1.0, 0.0, 0.0);
        if !as_it_is {
            return None;
        }
        self.moved
            .get_or_init(|| {
                let along = Along { u: (inv.sx, inv.tx), v: (0.0, 0.0) };
                let column = |x: usize| {
                    let u = along.place(x).0;
                    (u >= 0.0 && u < (words.last.0 + 1) as f32).then(|| (u as usize).min(words.last.0 as usize))
                };
                let from = (x0..x1).find(|&x| column(x).is_some())?;
                let first = column(from)?;
                let to = (from..x1).find(|&x| column(x) != Some(first + (x - from))).unwrap_or(x1);
                (to..x1).all(|x| column(x).is_none()).then_some(Moved { from, to, first })
            })
            .as_ref()
    }

    /// What the columns `from..to` of a row show of a picture that is only moved,
    /// and from which on; none where the row is not in it.
    fn beside(&self, moved: &Moved, along: &Along, from: usize, to: usize) -> Option<(usize, &'a [u32])> {
        let (from, to, v) = (from.max(moved.from), to.min(moved.to), along.v.1);
        let last = self.words.last.1;
        if from >= to || !(v >= 0.0 && v < (last + 1) as f32) {
            return None;
        }
        let at = (v as usize).min(last as usize) * self.words.sw + moved.first + (from - moved.from);
        Some((from, &self.words.src[at..at + (to - from)]))
    }

    /// Its columns, where every row of the frame reads the same ones and there are
    /// rows enough.
    fn columns(&self) -> Option<&Columns> {
        let [x0, y0, x1, y1] = self.covers;
        self.columns.get_or_init(|| (self.inv.kx == 0.0 && self.inv.ky == 0.0 && y1 - y0 >= 8).then(|| Columns::of((self.inv.sx, self.inv.tx), self.words.sw, x0, x1))).as_ref()
    }

    /// The pixel read at `x` of a row; None outside the picture.
    #[inline(always)]
    fn read(&self, along: &Along, x: usize) -> Option<u32> {
        let Words { src, sw, last: (last_x, last_y) } = self.words;
        let (u, v) = along.place(x);
        if !(u >= 0.0 && u < (last_x + 1) as f32 && v >= 0.0 && v < (last_y + 1) as f32) {
            return None;
        }
        let (last_x, last_y) = (i64::from(last_x), i64::from(last_y));
        if !self.bilinear {
            return Some(src[(v as usize).min(last_y as usize) * sw + (u as usize).min(last_x as usize)]);
        }
        let (fu, fv) = (u - 0.5, v - 0.5);
        let (iu, iv) = (fu.floor(), fv.floor());
        let dx = ((fu - iu) * 256.0) as u32;
        let dy = ((fv - iv) * 256.0) as u32;
        let (xa, ya) = (iu as i64, iv as i64);
        let (xa, xb) = (xa.clamp(0, last_x) as usize, (xa + 1).clamp(0, last_x) as usize);
        let (ya, yb) = (ya.clamp(0, last_y) as usize * sw, (ya + 1).clamp(0, last_y) as usize * sw);
        let top = interpolate_256(src[ya + xa], 256 - dx, src[ya + xb], dx);
        let bottom = interpolate_256(src[yb + xa], 256 - dx, src[yb + xb], dx);
        Some(interpolate_256(top, 256 - dy, bottom, dy))
    }

    /// Every stretch of the frame's rows `top` to `bottom` it may show something
    /// in: the row, where that reads the picture, from which column to which.
    fn stretches(&self, (top, bottom): (usize, usize), filled: Option<&Filled>, mut each: impl FnMut(usize, &Along, usize, usize)) {
        let &Image { words, inv, covers: [x0, _, x1, _], .. } = self;
        let (pw, ph) = ((words.last.0 + 1) as f32, (words.last.1 + 1) as f32);
        // The stretches of the band the row is in that may hold anything.
        let (mut band, mut runs) = (usize::MAX, vec![(x0, x1)]);
        for y in top..bottom {
            if let Some(filled) = filled.filter(|_| (y - top) / BAND != band) {
                band = (y - top) / BAND;
                let high = top + band * BAND;
                runs = filled.tiles((x0, x1), (high, (high + BAND).min(bottom) - 1), |x, y| {
                    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                    (f64::from(inv.sx * x + (inv.kx * y + inv.tx)), f64::from(inv.ky * x + (inv.sy * y + inv.ty)), 1.0)
                });
            }
            if runs.is_empty() {
                continue;
            }
            let fy = y as f32 + 0.5;
            // u = sx t + (kx fy + tx), v = ky t + (sy fy + ty), t = x + 0.5.
            let along = Along { u: (inv.sx, inv.kx * fy + inv.tx), v: (inv.ky, inv.sy * fy + inv.ty) };
            let mut span = (f32::MIN, f32::MAX);
            narrow(along.u.0, along.u.1, pw, &mut span);
            narrow(along.v.0, along.v.1, ph, &mut span);
            if span.0 > span.1 {
                continue;
            }
            let from = ((span.0 - 1.5).floor().max(x0 as f32) as usize).max(x0);
            let to = ((span.1 + 1.5).ceil().min(x1 as f32).max(0.0) as usize).min(x1);
            match filled {
                Some(filled) => {
                    let at = |x: usize| {
                        let (u, v) = along.place(x);
                        (f64::from(u), f64::from(v))
                    };
                    for &(a, b) in &runs {
                        filled.stretches(a.max(from), b.min(to), |a, b| Some([at(a), at(b)]), |a, b| each(y, &along, a, b));
                    }
                }
                None if from < to => each(y, &along, from, to),
                None => {}
            }
        }
    }

    /// The pixels `from..to` of a row that can be read several at a time, given to
    /// `end`; those that were.
    fn many(&self, along: &Along, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        if !self.wide {
            return (to, to);
        }
        // SAFETY: the processor can (`Words::many`), and the row is as wide as the
        // frame, which `covers` was held to.
        unsafe {
            match self.columns() {
                Some(columns) => self.words.straight(columns, along.v.1, from, to, clear, end),
                None => self.words.along(along, from, to, clear, end),
            }
        }
    }

    /// The rows of the frame from `top` on that `part` holds, each `width`
    /// pixels, drawn on: rows it covers only (`covers`).
    pub(crate) fn rows(&self, part: &mut [u32], width: usize, top: usize, mask: Option<&[u8]>, with: With) {
        // Read apart, a stretch at a time, where it is dressed.
        let mut apart = vec![0u32; if with.dress.is_some() { width } else { 0 }];
        let moved = self.moved().filter(|_| mask.is_none());
        self.stretches((top, top + part.len() / width), with.filled, |y, along, from, to| {
            let laid = &mut part[(y - top) * width..][..width];
            if let Some(moved) = moved {
                let Some((from, read)) = self.beside(moved, along, from, to) else { return };
                let to = from + read.len();
                match with.dress {
                    Some(dress) => {
                        apart[from..to].copy_from_slice(read);
                        dress.lay(&mut laid[from..to], &mut apart[from..to], from, y);
                    }
                    None => lay_beside(&mut laid[from..to], read),
                }
                return;
            }
            let one_by_one = |r: &mut [u32], from: usize, to: usize| {
                for x in from..to {
                    let Some(mut s) = self.read(along, x) else { continue };
                    let cover = match mask {
                        Some(m) => (self.op * u32::from(m[y * width + x]) + 127) / 255,
                        None => self.op,
                    };
                    if cover < 255 {
                        s = byte_mul(s, cover);
                    }
                    if s == 0 {
                        continue;
                    }
                    let d = &mut r[x];
                    *d = add_held(s, byte_mul(*d, 255 - (s >> 24)));
                }
            };
            let read = |r: &mut [u32], from: usize, to: usize| {
                let (a, b) = if mask.is_none() { self.many(along, from, to, true, &mut Laid::<true> { row: r, opacity: self.op }) } else { (to, to) };
                one_by_one(r, from, a);
                one_by_one(r, b, to);
            };
            match with.dress {
                Some(dress) => {
                    read(&mut apart, from, to);
                    dress.lay(&mut laid[from..to], &mut apart[from..to], from, y);
                }
                None => read(laid, from, to),
            }
        });
    }

    /// What the rows of the frame from `top` on would show of it by itself, added
    /// to `sums` of theirs (four to a pixel) at `fade` of 255ths, as though drawn on
    /// a clear frame and gone over to be added after.
    pub(crate) fn add(&self, sums: &mut [u16], width: usize, top: usize, fade: u32, filled: Option<&Filled>) {
        let row = width * 4;
        let moved = self.moved();
        self.stretches((top, top + sums.len() / row), filled, |y, along, from, to| {
            let sums = &mut sums[(y - top) * row..][..row];
            if let Some(moved) = moved {
                if let Some((from, read)) = self.beside(moved, along, from, to) {
                    // SAFETY: words seen as the bytes they are.
                    let bytes = unsafe { std::slice::from_raw_parts(read.as_ptr().cast::<u8>(), read.len() * 4) };
                    between::add_row(&mut sums[from * 4..][..bytes.len()], bytes, fade);
                }
                return;
            }
            let one_by_one = |sums: &mut [u16], from: usize, to: usize| {
                for x in from..to {
                    if let Some(s) = self.read(along, x) {
                        between::add_row(&mut sums[x * 4..x * 4 + 4], &(if self.op < 255 { byte_mul(s, self.op) } else { s }).to_ne_bytes(), fade);
                    }
                }
            };
            let (a, b) = if self.op >= 255 { self.many(along, from, to, filled.is_some(), &mut Added { sums, fade }) } else { (to, to) };
            one_by_one(sums, from, a);
            one_by_one(sums, b, to);
        });
    }
}

/// draw_image, eight pixels at a time (four on ARM) where `wide` lets it and
/// the processor can.
#[allow(clippy::too_many_arguments)]
fn draw_image_with(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32, quality: FilterQuality, mask: Option<&Mask>, with: With, wide: bool) -> Option<[u32; 4]> {
    let (w, h) = (onto.width(), onto.height());
    let image = Image::of((w, h), picture, transform, opacity, quality, wide)?;
    if mask.is_some_and(|m| m.width() != w || m.height() != h) {
        return None;
    }
    let [x0, y0, x1, y1] = image.covers;
    if x1 <= x0 || y1 <= y0 {
        return Some([0, 0, 0, 0]);
    }
    let width = w as usize;
    // SAFETY: plain bytes seen as words, when they lie on words' boundaries.
    let (head, out, tail) = unsafe { onto.data_mut().align_to_mut::<u32>() };
    if !head.is_empty() || !tail.is_empty() {
        return None;
    }
    let mask = mask.map(|m| m.data());
    // Read between its pixels: dear per pixel, so shared from a quarter of them.
    share::rows(&mut out[y0 * width..y1 * width], width, (x1 - x0) * 4, |first, part| image.rows(part, width, y0 + first, mask, with));
    Some([x0 as u32, y0 as u32, x1 as u32, y1 as u32])
}

/// Four pixels at a time with NEON, each a word of four bytes: the sums below,
/// byte for byte.
#[cfg(target_arch = "aarch64")]
pub(crate) mod four {
    use std::arch::aarch64::*;

    /// Each word's highest byte in all of its bytes.
    const HIGHEST: [u8; 16] = [3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15];

    /// byte_mul: each byte times one of `a` over 255, rounded.
    #[inline(always)]
    pub(crate) unsafe fn times(x: uint8x16_t, a: uint8x16_t) -> uint8x16_t {
        let (low, high) = (vmull_u8(vget_low_u8(x), vget_low_u8(a)), vmull_high_u8(x, a));
        vrshrn_high_n_u16::<8>(vrshrn_n_u16::<8>(vsraq_n_u16::<8>(low, low)), vsraq_n_u16::<8>(high, high))
    }

    /// 255 less each pixel's alpha, for all four of its bytes.
    #[inline(always)]
    pub(crate) unsafe fn left(s: uint8x16_t) -> uint8x16_t {
        vmvnq_u8(vqtbl1q_u8(s, vld1q_u8(HIGHEST.as_ptr())))
    }
}

/// INTERPOLATE_PIXEL_256: x times a and y times b over 256, a + b = 256,
/// each channel -- to the nearest, where Qt lets the rest go: twice for each
/// pixel read between four, a picture read so came out up to two of 255 darker,
/// by one on the whole.
#[inline(always)]
pub(crate) fn interpolate_256(x: u32, a: u32, y: u32, b: u32) -> u32 {
    let low = ((((x & 0x00ff_00ff) * a) + ((y & 0x00ff_00ff) * b) + 0x0080_0080) >> 8) & 0x00ff_00ff;
    let high = (((x >> 8) & 0x00ff_00ff) * a + ((y >> 8) & 0x00ff_00ff) * b + 0x0080_0080) & 0xff00_ff00;
    low | high
}

/// BYTE_MUL: each channel times a over 255, rounded.
#[inline(always)]
pub(crate) fn byte_mul(x: u32, a: u32) -> u32 {
    let mut low = (x & 0x00ff_00ff) * a;
    low = ((low + ((low >> 8) & 0x00ff_00ff) + 0x0080_0080) >> 8) & 0x00ff_00ff;
    let mut high = ((x >> 8) & 0x00ff_00ff) * a;
    high = (high + ((high >> 8) & 0x00ff_00ff) + 0x0080_0080) & 0xff00_ff00;
    low | high
}

/// Two pixels' channels summed, each stopping at full: light laid with no
/// alpha of its own (what an effect sheds) must not run over into the next.
#[inline(always)]
fn add_held(x: u32, y: u32) -> u32 {
    let held = |v: u32| {
        let over = (v >> 8) & 0x0001_0001;
        (v | (over * 255)) & 0x00ff_00ff
    };
    let low = held((x & 0x00ff_00ff) + (y & 0x00ff_00ff));
    let high = held(((x >> 8) & 0x00ff_00ff) + ((y >> 8) & 0x00ff_00ff));
    low | (high << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The box round what is drawn, as a look at every pixel by itself finds it: of nothing,
    /// of a pixel or two, of shapes that lie askew, of a full picture, in one piece and in
    /// several.
    #[test]
    fn the_drawn_box_is_as_pixel_by_pixel() {
        let plainly = |p: &Pixmap| {
            let mut b: Option<[u32; 4]> = None;
            for (k, px) in p.data().chunks_exact(4).enumerate() {
                if px != [0, 0, 0, 0] {
                    let (x, y) = (k as u32 % p.width(), k as u32 / p.width());
                    let o = b.unwrap_or([x, y, x, y]);
                    b = Some([o[0].min(x), o[1].min(y), o[2].max(x + 1), o[3].max(y + 1)]);
                }
            }
            b
        };
        let mut state = 5u32;
        let mut any = |most: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % most.max(1)
        };
        let mut drawn = 0;
        for round in 0..400 {
            let (w, h) = if round % 40 == 0 { (700 + any(400), 300 + any(200)) } else { (1 + any(150), 1 + any(60)) };
            let mut p = Pixmap::new(w, h).expect("a picture");
            let mut put = |x: u32, y: u32, part: u32| p.data_mut()[(y * w + x) as usize * 4 + part as usize] = 1 + (x % 200) as u8;
            match round % 5 {
                0 => (0..any(4)).for_each(|_| put(any(w), any(h), any(4))),
                1 => (0..w.min(h)).for_each(|k| put(k, k, k % 4)),
                2 => (0..w.min(h)).for_each(|k| put(w - 1 - k, k, 3)),
                3 => {
                    let (x, y) = (any(w), any(h));
                    let (over, down) = (1 + any(w - x), 1 + any(h - y));
                    (y..y + down).for_each(|y| (x..x + over).for_each(|x| put(x, y, 3)));
                }
                _ => (0..w * h).for_each(|k| put(k % w, k / w, 1)),
            }
            let found = drawn_box(&p);
            assert_eq!(found, plainly(&p), "{w}x{h}, round {round}");
            drawn += usize::from(found.is_some());
        }
        assert!(drawn > 350 && drawn < 400, "{drawn} of them held anything");
    }

    /// A shutter's samples of a layer with a blend mode, summed only where
    /// each changed what lies beneath, come to what the whole pictures summed
    /// do: over what lies there as it is, faded away or gone.
    #[test]
    fn a_blended_shutter_is_as_summed_whole() {
        let (w, h) = (61u32, 37u32);
        let noise = |seed: u32| {
            let mut p = Pixmap::new(w, h).expect("a picture");
            let mut state = seed;
            for px in p.data_mut().chunks_exact_mut(4) {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let a = (state >> 24) as u8;
                let part = |shift: u32| ((u32::from(a) * (state >> shift & 255)) / 255) as u8;
                px.copy_from_slice(&[part(0), part(8), part(16), a]);
            }
            p
        };
        for mode in ["screen", "add", "multiply", "difference", "linearBurn", "hue", "revealBelow", "cutOutBelow"] {
            let mode = crate::blend::of(mode.as_bytes());
            let beneath = noise(7);
            let samples = 9u32;
            // (The last draws nothing at all.)
            let sample = |k: u32| {
                let mut p = noise(100 + k);
                let (x, y) = (k * 5, k * 3);
                for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
                    let (px_x, px_y) = (i as u32 % w, i as u32 / w);
                    if k + 1 == samples || px_x < x || px_x >= x + 14 || px_y < y || px_y >= y + 9 {
                        px.fill(0);
                    }
                }
                p
            };
            let all = [0, 0, w, h];
            let (mut plain, mut quick) = (beneath.clone(), beneath.clone());
            let mut sums = vec![0u16; plain.data().len()];
            for k in 0..samples {
                let mut over = beneath.clone();
                crate::blend::lay_within(&mut over, &mut sample(k), None, 1.0, mode, None);
                add_box(&mut sums, &over, all);
            }
            average_and_clear_box(&mut sums, u64::from(samples), &mut plain, all);
            let mut over = beneath.clone();
            let mut reach = None;
            for k in 0..samples {
                if let Some(b) = crate::blend::lay_within(&mut over, &mut sample(k), None, 1.0, mode, None) {
                    add_change_and_undo_box(&mut sums, &mut over, &beneath, b);
                    reach = Some(union(reach, b));
                }
                assert_eq!(over.data(), beneath.data());
            }
            let b = reach.expect("drawn");
            add_times_box(&mut sums, &beneath, samples as u16, b);
            let mut mean = Pixmap::new(w, h).expect("a picture");
            average_and_clear_box(&mut sums, u64::from(samples), &mut mean, b);
            copy_box(&mut quick, &mean, b);
            assert_eq!(quick.data(), plain.data(), "{mode:?}");
            assert!(sums.iter().all(|&s| s == 0));
        }
    }
    use tiny_skia::PixmapPaint;

    #[test]
    fn sums_stop_at_full() {
        for (x, y) in [(0u32, 0u32), (0xff00_ff01, 0x01ff_01ff), (0x1234_5678, 0x8765_4321), (u32::MAX, u32::MAX), (0x00ff_0003, 0xff80_fffe)] {
            let by_bytes: Vec<u8> = x.to_le_bytes().iter().zip(y.to_le_bytes()).map(|(a, b)| a.saturating_add(b)).collect();
            assert_eq!(add_held(x, y).to_le_bytes().to_vec(), by_bytes, "{x:x} + {y:x}");
        }
    }

    fn noise(w: u32, h: u32, seed: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let mut s = seed;
        for px in p.data_mut().chunks_exact_mut(4) {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let a = (s >> 24) as u8;
            px[3] = a;
            for c in 0..3 {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                px[c] = ((u32::from((s >> 24) as u8) * u32::from(a)) / 255) as u8;
            }
        }
        p
    }

    fn most_apart(a: &Pixmap, b: &Pixmap) -> u8 {
        a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    #[test]
    fn laid_as_tiny_skia_lays() {
        let (w, h) = (97, 61);
        let under = noise(w, h, 7);
        for (mode, opacity) in [(BlendMode::SourceOver, 1.0), (BlendMode::SourceOver, 0.4), (BlendMode::Plus, 0.7), (BlendMode::Multiply, 1.0), (BlendMode::Screen, 0.5)] {
            let mut layer = Pixmap::new(w, h).unwrap();
            let source = noise(30, 20, 11);
            layer.draw_pixmap(40, 30, source.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
            let mut theirs = under.clone();
            theirs.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint { opacity, blend_mode: mode, ..PixmapPaint::default() }, Sk::identity(), None);
            let mut ours = under.clone();
            assert!(lay(&mut ours, &mut layer, opacity, mode, None));
            assert!(most_apart(&ours, &theirs) <= 3, "{mode:?} {opacity}: {}", most_apart(&ours, &theirs));
            assert!(layer.data().iter().all(|&v| v == 0), "left clear");
        }
    }

    #[test]
    fn pictures_drawn_as_tiny_skia_draws() {
        let picture = noise(40, 30, 5);
        let transforms = [
            Sk::from_translate(10.3, 7.8),
            Sk::from_scale(1.7, 1.3).post_translate(4.0, 2.0),
            Sk::from_scale(0.45, 0.6).post_translate(20.5, 11.25),
            Sk::from_rotate_at(23.0, 20.0, 15.0).post_translate(15.0, 9.0),
        ];
        for t in transforms {
            for opacity in [1.0, 0.6] {
                let base = noise(90, 70, 9);
                let mut theirs = base.clone();
                let paint = PixmapPaint { opacity, quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
                theirs.draw_pixmap(0, 0, picture.as_ref(), &paint, t, None);
                let mut ours = base.clone();
                assert!(draw_image(&mut ours, &picture, t, opacity, FilterQuality::Bilinear, None).is_some());
                // Edges may fall either way on a pixel; the inside agrees.
                let mut off = 0;
                for (a, b) in ours.data().chunks_exact(4).zip(theirs.data().chunks_exact(4)) {
                    if a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 3) {
                        off += 1;
                    }
                }
                assert!(off <= 90, "{t:?} {opacity}: {off} pixels apart");
            }
        }
    }

    /// Eight pixels at a time, the very pixels of one at a time: turned,
    /// scaled up and down, moved by parts of pixels, half seen, over a
    /// picture with clear stretches and one without.
    #[test]
    fn eight_at_a_time_as_one_at_a_time() {
        let mut holed = noise(53, 37, 3);
        for (k, px) in holed.data_mut().chunks_exact_mut(4).enumerate() {
            if (k / 53) % 9 < 4 {
                px.fill(0);
            }
        }
        for picture in [noise(53, 37, 3), holed] {
            for t in [
                Sk::from_rotate_at(17.0, 26.0, 18.0).post_translate(31.3, 12.7),
                Sk::from_rotate(-133.0).post_scale(2.6, 2.1).post_translate(160.4, 140.2),
                Sk::from_scale(3.7, 3.7).post_translate(-20.25, -5.5),
                Sk::from_scale(0.41, 0.77).post_translate(3.6, 9.1),
                Sk::from_row(1.2, 0.3, -0.4, 0.9, 50.5, 20.25),
            ] {
                for opacity in [1.0, 0.55] {
                    let base = noise(211, 173, 13);
                    let (mut one, mut eight) = (base.clone(), base.clone());
                    let a = draw_image_with(&mut one, &picture, t, opacity, FilterQuality::Bilinear, None, With::default(), false);
                    let b = draw_image_with(&mut eight, &picture, t, opacity, FilterQuality::Bilinear, None, With::default(), true);
                    assert_eq!(a, b);
                    assert!(one.data() == eight.data(), "{t:?} {opacity}: {} apart at most", most_apart(&one, &eight));
                }
            }
        }
    }

    /// A picture that is only moved, whole stretches of its rows at a time: the
    /// very pixels of one at a time, wherever it is put -- by whole pixels, by
    /// halves, by parts, so far off that a float holds no parts --, faded or not,
    /// under a mask or not, and where it is known to be clear.
    #[test]
    fn moved_by_rows_as_pixel_by_pixel() {
        let mut state = 20_261_226u32;
        let mut dice = move |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below
        };
        let mut beside = 0;
        for n in 0..900 {
            // Stretches opaque, clear, half seen, and light with no alpha.
            let (pw, ph) = (1 + dice(230), 1 + dice(90));
            let mut picture = noise(pw, ph, 3 + n);
            let mut left = 0;
            let mut kind = 0;
            for px in picture.data_mut().chunks_exact_mut(4) {
                if left == 0 {
                    (left, kind) = (1 + dice(50), dice(5));
                }
                left -= 1;
                match kind {
                    0 | 1 => px[3] = 255,
                    2 => px.fill(0),
                    3 => px[3] = 0,
                    _ => {}
                }
            }
            let part = [0.0, 0.5, 0.25, dice(1000) as f32 / 1000.0][dice(4) as usize];
            let far = if n % 50 == 0 { 9_000_000.0 } else { 0.0 };
            let place = Sk::from_translate(dice(300) as f32 - 120.0 + part + far, dice(200) as f32 - 90.0 + part);
            let opacity = if n % 4 == 0 { 0.6 } else { 1.0 };
            let base = noise(201, 83, 9 + n);
            let mask = (n % 7 == 0).then(|| {
                let mut mask = Mask::new(201, 83).unwrap();
                mask.data_mut().iter_mut().enumerate().for_each(|(k, m)| *m = (k * 37 % 256) as u8);
                mask
            });
            let filled = Filled::of(&picture).filter(|_| n % 3 == 0);
            let dress = Dress::new(None, 0.7);
            let with = With { filled: filled.as_ref(), dress: (n % 5 == 0).then_some(&dress) };
            let (mut one, mut rows) = (base.clone(), base.clone());
            let a = draw_image_with(&mut one, &picture, place, opacity, FilterQuality::Bilinear, mask.as_ref(), With { filled: None, ..with }, false);
            let b = draw_image_with(&mut rows, &picture, place, opacity, FilterQuality::Bilinear, mask.as_ref(), with, true);
            assert_eq!(a, b);
            assert!(one.data() == rows.data(), "{n}: {pw} x {ph} at {place:?}");
            beside += usize::from(Image::of((201, 83), &picture, place, opacity, FilterQuality::Bilinear, true).is_some_and(|image| image.moved().is_some()));
        }
        assert!(beside > 300, "{beside} of 900");
    }
}


/// Drawing a layer straight onto the frame (lib.rs's `direct`) against
/// drawing it apart and laying it: each measured against the same sums done
/// exactly, in floats, over frames of every kind (opaque, see-through,
/// clear), shapes of every colour and alpha and pictures with soft edges.
#[cfg(test)]
mod straight_onto_the_frame {
    use super::*;
    use tiny_skia::{Color, FillRule, Paint, PathBuilder};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 32) as u32
        }
        fn byte(&mut self) -> u8 {
            (self.next() & 255) as u8
        }
    }

    /// A frame: opaque, see-through or partly clear, premultiplied.
    fn frame(rng: &mut Rng, w: u32, h: u32, kind: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for px in p.data_mut().chunks_exact_mut(4) {
            let a = match kind {
                0 => 255,
                1 => rng.byte(),
                _ => if rng.next() % 3 == 0 { 0 } else { rng.byte() },
            };
            for c in &mut px[..3] {
                *c = ((u32::from(rng.byte()) * u32::from(a) + 127) / 255) as u8;
            }
            px[3] = a;
        }
        p
    }

    /// Mean and largest difference (out of 255) from the exact sums.
    fn error(got: &Pixmap, exact: &[f64]) -> (f64, f64) {
        let (mut sum, mut most) = (0.0, 0.0f64);
        for (g, e) in got.data().iter().zip(exact) {
            let d = (f64::from(*g) - e * 255.0).abs();
            sum += d;
            most = most.max(d);
        }
        (sum / exact.len() as f64, most)
    }

    #[test]
    fn shapes_straight_onto_the_frame_are_no_less_exact() {
        let (w, h) = (96, 96);
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut straight, mut apart) = ((0.0, 0.0f64), (0.0, 0.0f64));
        for round in 0..48 {
            let base = frame(&mut rng, w, h, round % 3);
            let mut pb = PathBuilder::new();
            pb.push_circle(48.0 + (rng.next() % 9) as f32 * 0.37, 47.0 + (rng.next() % 7) as f32 * 0.41, 20.0 + (rng.next() % 20) as f32);
            pb.push_rect(tiny_skia::Rect::from_xywh(5.3, 60.7, 40.2, 9.6).unwrap());
            let path = pb.finish().unwrap();
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(rng.byte(), rng.byte(), rng.byte(), if round % 4 == 0 { 255 } else { rng.byte() }));
            paint.anti_alias = true;
            // Straight onto the frame.
            let mut one = base.clone();
            one.fill_path(&path, &paint, FillRule::Winding, Sk::identity(), None);
            // Apart, then laid.
            let mut own = Pixmap::new(w, h).unwrap();
            own.fill_path(&path, &paint, FillRule::Winding, Sk::identity(), None);
            let mut two = base.clone();
            lay_within(&mut two, &mut own, None, 1.0, BlendMode::SourceOver, None);
            // Exactly: the same coverage, the sums in floats.
            let mut cover = Mask::new(w, h).unwrap();
            cover.fill_path(&path, FillRule::Winding, true, Sk::identity());
            let c = paint.shader.clone();
            let tiny_skia::Shader::SolidColor(colour) = c else { panic!("a colour") };
            let src = [colour.red(), colour.green(), colour.blue(), colour.alpha()].map(f64::from);
            let mut exact = vec![0.0; (w * h * 4) as usize];
            for (i, k) in cover.data().iter().enumerate() {
                let k = f64::from(*k) / 255.0;
                let a = src[3] * k;
                for ch in 0..4 {
                    let s = if ch == 3 { a } else { src[ch] * a };
                    let d = f64::from(base.data()[i * 4 + ch]) / 255.0;
                    exact[i * 4 + ch] = s + d * (1.0 - a);
                }
            }
            let (e1, e2) = (error(&one, &exact), error(&two, &exact));
            straight = (straight.0 + e1.0 / 48.0, straight.1.max(e1.1));
            apart = (apart.0 + e2.0 / 48.0, apart.1.max(e2.1));
        }
        eprintln!("shapes: straight mean {:.4} most {:.2}; apart mean {:.4} most {:.2}", straight.0, straight.1, apart.0, apart.1);
        // tiny-skia's own blending onto what is there rounds less closely
        // than laying does: a shape is drawn apart and laid (lib.rs keeps
        // shapes and letters drawn by tiny-skia off the straight way).
        assert!(straight.0 > apart.0, "straight {straight:?}, apart {apart:?}: shapes could go straight");
    }

    #[test]
    fn pictures_read_between_pixels_straight_onto_the_frame_are_no_less_exact() {
        let (w, h) = (96, 96);
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let (mut straight, mut apart) = ((0.0, 0.0f64), (0.0, 0.0f64));
        for round in 0..48 {
            let base = frame(&mut rng, w, h, round % 3);
            let mut picture = Pixmap::new(40, 30).unwrap();
            for (i, px) in picture.data_mut().chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % 40) as f64 - 19.5, (i / 40) as f64 - 14.5);
                let a = ((1.0 - (x * x + y * y).sqrt() / 20.0).clamp(0.0, 1.0) * 255.0).round() as u32;
                for c in &mut px[..3] {
                    *c = ((u32::from(rng.byte()) * a + 127) / 255) as u8;
                }
                px[3] = a as u8;
            }
            let t = Sk::from_row(1.0 + (rng.next() % 50) as f32 / 100.0, 0.0, 0.0, 1.0 + (rng.next() % 50) as f32 / 100.0, (rng.next() % 40) as f32 + 0.37, (rng.next() % 50) as f32 + 0.61);
            let mut one = base.clone();
            draw_image(&mut one, &picture, t, 1.0, FilterQuality::Bilinear, None);
            let mut own = Pixmap::new(w, h).unwrap();
            draw_image(&mut own, &picture, t, 1.0, FilterQuality::Bilinear, None);
            // The picture as read between its pixels, laid exactly.
            let mut exact = vec![0.0; (w * h * 4) as usize];
            for i in 0..(w * h) as usize {
                let sa = f64::from(own.data()[i * 4 + 3]) / 255.0;
                for ch in 0..4 {
                    let s = f64::from(own.data()[i * 4 + ch]) / 255.0;
                    let d = f64::from(base.data()[i * 4 + ch]) / 255.0;
                    exact[i * 4 + ch] = s + d * (1.0 - sa);
                }
            }
            let mut two = base.clone();
            lay_within(&mut two, &mut own, None, 1.0, BlendMode::SourceOver, None);
            let (e1, e2) = (error(&one, &exact), error(&two, &exact));
            straight = (straight.0 + e1.0 / 48.0, straight.1.max(e1.1));
            apart = (apart.0 + e2.0 / 48.0, apart.1.max(e2.1));
        }
        eprintln!("pictures read between pixels: straight mean {:.4} most {:.2}; apart mean {:.4} most {:.2}", straight.0, straight.1, apart.0, apart.1);
        assert!(straight.0 <= apart.0 + 0.002 && straight.1 <= apart.1 + 0.5, "straight {straight:?}, apart {apart:?}");
    }

    #[test]
    fn pictures_straight_onto_the_frame_are_no_less_exact() {
        let (w, h) = (96, 96);
        let mut rng = Rng(0xD1B5_4A32_D192_ED03);
        let (mut straight, mut apart) = ((0.0, 0.0f64), (0.0, 0.0f64));
        for round in 0..48 {
            let base = frame(&mut rng, w, h, round % 3);
            // A picture with soft, see-through edges (a glow's or a letter's).
            let mut picture = Pixmap::new(40, 30).unwrap();
            for (i, px) in picture.data_mut().chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % 40) as f64 - 19.5, (i / 40) as f64 - 14.5);
                let a = ((1.0 - (x * x + y * y).sqrt() / 20.0).clamp(0.0, 1.0) * 255.0).round() as u32;
                for c in &mut px[..3] {
                    *c = ((u32::from(rng.byte()) * a + 127) / 255) as u8;
                }
                px[3] = a as u8;
            }
            let (x, y) = ((rng.next() % 50) as i32, (rng.next() % 60) as i32);
            let mut one = base.clone();
            put(&mut one, &picture, x, y);
            let mut own = Pixmap::new(w, h).unwrap();
            put(&mut own, &picture, x, y);
            let mut two = base.clone();
            lay_within(&mut two, &mut own, None, 1.0, BlendMode::SourceOver, None);
            let mut exact = vec![0.0; (w * h * 4) as usize];
            for i in 0..(w * h) as usize {
                let (px, py) = ((i % w as usize) as i32 - x, (i / w as usize) as i32 - y);
                let s: [f64; 4] = if (0..40).contains(&px) && (0..30).contains(&py) {
                    let at = (py * 40 + px) as usize * 4;
                    [0, 1, 2, 3].map(|c| f64::from(picture.data()[at + c]) / 255.0)
                } else {
                    [0.0; 4]
                };
                for ch in 0..4 {
                    let d = f64::from(base.data()[i * 4 + ch]) / 255.0;
                    exact[i * 4 + ch] = s[ch] + d * (1.0 - s[3]);
                }
            }
            let (e1, e2) = (error(&one, &exact), error(&two, &exact));
            straight = (straight.0 + e1.0 / 48.0, straight.1.max(e1.1));
            apart = (apart.0 + e2.0 / 48.0, apart.1.max(e2.1));
        }
        eprintln!("pictures: straight mean {:.4} most {:.2}; apart mean {:.4} most {:.2}", straight.0, straight.1, apart.0, apart.1);
        assert!(straight.0 <= apart.0 + 0.002 && straight.1 <= apart.1 + 0.5, "straight {straight:?}, apart {apart:?}");
    }
}
