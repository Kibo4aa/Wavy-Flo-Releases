//! A layer's blend mode (engine.cpp's layerCompositionMode and
//! layerOwnBlend), and the laying of the modes Qt's composition here does
//! not: the thirteen engine.cpp works out pixel by pixel (blendPixel, ported
//! term for term), and Clip to Below, Reveal Below and Cut Out Below, which
//! are QPainter's SourceAtop, DestinationIn and DestinationOut.

use tiny_skia::{BlendMode, Mask, Pixmap};
use wavy_core::composite::{self, Kind};

use crate::{lay, share};

/// The modes QPainter has none of (engine.h's OwnBlend).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    LinearBurn,
    DarkerColor,
    LighterColor,
    LinearLight,
    VividLight,
    PinLight,
    HardMix,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Qt(BlendMode),
    Own(Own),
}

pub const NORMAL: Mode = Mode::Qt(BlendMode::SourceOver);

/// The mode by the name a project keeps; a name not known is Normal.
pub fn of(name: &[u8]) -> Mode {
    use BlendMode as Q;
    Mode::Qt(match name {
        b"darken" => Q::Darken,
        b"multiply" => Q::Multiply,
        b"colorBurn" => Q::ColorBurn,
        b"lighten" => Q::Lighten,
        b"screen" => Q::Screen,
        b"colorDodge" => Q::ColorDodge,
        b"add" => Q::Plus,
        b"overlay" => Q::Overlay,
        b"softLight" => Q::SoftLight,
        b"hardLight" => Q::HardLight,
        b"difference" => Q::Difference,
        b"exclusion" => Q::Exclusion,
        b"clipToBelow" => Q::SourceAtop,
        b"revealBelow" => Q::DestinationIn,
        b"cutOutBelow" => Q::DestinationOut,
        b"linearBurn" => return Mode::Own(Own::LinearBurn),
        b"darkerColor" => return Mode::Own(Own::DarkerColor),
        b"lighterColor" => return Mode::Own(Own::LighterColor),
        b"linearLight" => return Mode::Own(Own::LinearLight),
        b"vividLight" => return Mode::Own(Own::VividLight),
        b"pinLight" => return Mode::Own(Own::PinLight),
        b"hardMix" => return Mode::Own(Own::HardMix),
        b"subtract" => return Mode::Own(Own::Subtract),
        b"divide" => return Mode::Own(Own::Divide),
        b"hue" => return Mode::Own(Own::Hue),
        b"saturation" => return Mode::Own(Own::Saturation),
        b"color" => return Mode::Own(Own::Color),
        b"luminosity" => return Mode::Own(Own::Luminosity),
        _ => Q::SourceOver,
    })
}

// ---- One pixel, as blendPixel ---------------------------------------------------------

/// std::clamp.
#[inline(always)]
fn hold(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

/// std::min and std::max, whose answer for equals is the first.
#[inline(always)]
fn low(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}

#[inline(always)]
fn high(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

#[inline(always)]
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// Brought back inside 0..1 keeping its lightness and its hue.
fn clip(c: &mut [f32; 3]) {
    let l = lum(*c);
    let lo = low(low(c[0], c[1]), c[2]);
    let hi = high(high(c[0], c[1]), c[2]);
    if lo < 0.0 && l - lo > 1e-7 {
        let k = l / (l - lo);
        for v in c.iter_mut() {
            *v = l + (*v - l) * k;
        }
    }
    if hi > 1.0 && hi - l > 1e-7 {
        let k = (1.0 - l) / (hi - l);
        for v in c.iter_mut() {
            *v = l + (*v - l) * k;
        }
    }
}

fn set_lum(c: &mut [f32; 3], l: f32) {
    let d = l - lum(*c);
    for v in c.iter_mut() {
        *v += d;
    }
    clip(c);
}

fn sat(c: [f32; 3]) -> f32 {
    high(high(c[0], c[1]), c[2]) - low(low(c[0], c[1]), c[2])
}

fn set_sat(c: &mut [f32; 3], saturation: f32) {
    let mut at = [0usize, 1, 2];
    if c[at[0]] > c[at[1]] {
        at.swap(0, 1);
    }
    if c[at[1]] > c[at[2]] {
        at.swap(1, 2);
    }
    if c[at[0]] > c[at[1]] {
        at.swap(0, 1);
    }
    // at[0] the least, at[2] the most.
    let (least, middle, most) = (at[0], at[1], at[2]);
    if c[most] > c[least] {
        c[middle] = (c[middle] - c[least]) * saturation / (c[most] - c[least]);
        c[most] = saturation;
    } else {
        c[middle] = 0.0;
        c[most] = 0.0;
    }
    c[least] = 0.0;
}

fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - low(1.0, (1.0 - b) / s)
    }
}

fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        low(1.0, b / (1.0 - s))
    }
}

fn channel(mode: Own, b: f32, s: f32) -> f32 {
    match mode {
        Own::LinearBurn => high(0.0, b + s - 1.0),
        Own::LinearLight => hold(b + 2.0 * s - 1.0, 0.0, 1.0),
        Own::VividLight => {
            if s <= 0.5 {
                burn(b, 2.0 * s)
            } else {
                dodge(b, 2.0 * s - 1.0)
            }
        }
        Own::PinLight => {
            if s <= 0.5 {
                low(b, 2.0 * s)
            } else {
                high(b, 2.0 * s - 1.0)
            }
        }
        Own::HardMix => {
            if b + s >= 1.0 - 1e-4 {
                1.0
            } else {
                0.0
            }
        }
        Own::Subtract => high(0.0, b - s),
        Own::Divide => {
            if s <= 0.0 {
                if b > 0.0 {
                    1.0
                } else {
                    0.0
                }
            } else {
                low(1.0, b / s)
            }
        }
        _ => s,
    }
}

/// One pixel, premultiplied red, green, blue and alpha: `over` (`opacity` of
/// it) laid on `under`.
pub fn pixel(mode: Own, opacity: f32, over: [f32; 4], under: &mut [f32; 4]) {
    let sa = over[3] * opacity;
    if sa <= 0.0 {
        return;
    }
    let (sr, sg, sb) = (over[0] * opacity, over[1] * opacity, over[2] * opacity);
    let da = under[3];
    if da <= 0.0 {
        *under = [sr, sg, sb, sa];
        return;
    }
    let is = 1.0 / sa;
    let ib = 1.0 / da;
    let s = [hold(sr * is, 0.0, 1.0), hold(sg * is, 0.0, 1.0), hold(sb * is, 0.0, 1.0)];
    let b = [hold(under[0] * ib, 0.0, 1.0), hold(under[1] * ib, 0.0, 1.0), hold(under[2] * ib, 0.0, 1.0)];
    let c = match mode {
        Own::Hue => {
            let mut c = s;
            set_sat(&mut c, sat(b));
            set_lum(&mut c, lum(b));
            c
        }
        Own::Saturation => {
            let mut c = b;
            set_sat(&mut c, sat(s));
            set_lum(&mut c, lum(b));
            c
        }
        Own::Color => {
            let mut c = s;
            set_lum(&mut c, lum(b));
            c
        }
        Own::Luminosity => {
            let mut c = b;
            set_lum(&mut c, lum(s));
            c
        }
        Own::DarkerColor | Own::LighterColor => {
            let (ls, lb) = (lum(s), lum(b));
            let layer = if mode == Own::DarkerColor { ls < lb } else { ls > lb };
            if layer {
                s
            } else {
                b
            }
        }
        _ => [channel(mode, b[0], s[0]), channel(mode, b[1], s[1]), channel(mode, b[2], s[2])],
    };
    let both = sa * da;
    let a = sa + da - both;
    under[0] = hold(sr * (1.0 - da) + under[0] * (1.0 - sa) + both * c[0], 0.0, a);
    under[1] = hold(sg * (1.0 - da) + under[1] * (1.0 - sa) + both * c[1], 0.0, a);
    under[2] = hold(sb * (1.0 - da) + under[2] * (1.0 - sa) + both * c[2], 0.0, a);
    under[3] = a;
}

/// The same on eight-bit pixels, as blendOnto's eight-bit rows.
#[inline]
fn pixel8(mode: Own, opacity: f32, over: &[u8], under: &mut [u8]) {
    if over[3] == 0 {
        return;
    }
    const K: f32 = 1.0 / 255.0;
    let s = [f32::from(over[0]) * K, f32::from(over[1]) * K, f32::from(over[2]) * K, f32::from(over[3]) * K];
    let mut d = [f32::from(under[0]) * K, f32::from(under[1]) * K, f32::from(under[2]) * K, f32::from(under[3]) * K];
    pixel(mode, opacity, s, &mut d);
    for (out, v) in under.iter_mut().zip(d) {
        *out = (v * 255.0 + 0.5) as i32 as u8;
    }
}

/// The pixels of a row of a picture blended onto those beneath them.
#[inline(always)]
fn own_row(under: &mut [u8], over: &[u8], mode: Own, amount: f32) {
    for (u, o) in under.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
        pixel8(mode, amount, o, u);
    }
}

/// Box `b` of `picture` blended onto the same of `canvas` (both one size), a
/// row to a worker.
fn own_box(canvas: &mut Pixmap, picture: &Pixmap, b: [u32; 4], mode: Own, opacity: f64) {
    if opacity <= 0.0 {
        return;
    }
    let amount = if opacity > 1.0 { 1.0 } else { opacity } as f32;
    let row = canvas.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    // Blending is dear per pixel: shared out from a quarter the pixels.
    share::rows_read(&mut canvas.data_mut()[y0 * row..y1 * row], row, &picture.data()[y0 * row..y1 * row], row, (x1 - x0) * 4, |_, under, over| {
        for (under, over) in under.chunks_exact_mut(row).zip(over.chunks_exact(row)) {
            own_row(&mut under[x0 * 4..x1 * 4], &over[x0 * 4..x1 * 4], mode, amount);
        }
    });
}

// ---- QPainter's SourceAtop, DestinationIn and DestinationOut ----------------------------

/// Qt's BYTE_MUL for one byte.
#[inline(always)]
fn byte_mul(x: u32, a: u32) -> u32 {
    let t = x * a;
    (t + (t >> 8) + 0x80) >> 8
}

/// A row of SourceAtop, or of DestinationOut.
#[inline(always)]
fn porter_duff_row(under: &mut [u8], over: &[u8], atop: bool) {
    for (d, s) in under.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
        let (da, keep) = (u32::from(d[3]), 255 - u32::from(s[3]));
        for c in 0..4 {
            d[c] = if atop {
                let t = u32::from(s[c]) * da + u32::from(d[c]) * keep;
                ((t + (t >> 8) + 0x80) >> 8).min(255) as u8
            } else {
                byte_mul(u32::from(d[c]), keep) as u8
            };
        }
    }
}

/// SourceAtop or DestinationOut within box `b` (the picture already faded to
/// the painter's opacity): past the box, and where the picture is clear,
/// both leave the canvas as it was.
pub(crate) fn porter_duff(canvas: &mut Pixmap, picture: &Pixmap, b: [u32; 4], mode: BlendMode) {
    let row = canvas.width() as usize * 4;
    let (x0, y0, x1, y1) = (b[0] as usize, b[1] as usize, b[2] as usize, b[3] as usize);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let atop = mode == BlendMode::SourceAtop;
    share::rows_read(&mut canvas.data_mut()[y0 * row..y1 * row], row, &picture.data()[y0 * row..y1 * row], row, x1 - x0, |_, under, over| {
        for (under, over) in under.chunks_exact_mut(row).zip(over.chunks_exact(row)) {
            porter_duff_row(&mut under[x0 * 4..x1 * 4], &over[x0 * 4..x1 * 4], atop);
        }
    });
}

/// Rows of a picture, `width` pixels each, blended onto as many of another between the columns
/// `x0` and `x1`, by this thread: what `lay_within` does to a canvas, but for Reveal Below.
pub(crate) fn lay_rows(under: &mut [u8], over: &[u8], width: usize, (x0, x1): (usize, usize), mode: Mode) {
    let row = width * 4;
    let tall = under.len().min(over.len()) / row;
    let mut each = |one: &dyn Fn(&mut [u8], &[u8])| {
        for (under, over) in under.chunks_exact_mut(row).zip(over.chunks_exact(row)) {
            one(&mut under[x0 * 4..x1 * 4], &over[x0 * 4..x1 * 4]);
        }
    };
    match mode {
        Mode::Own(own) => each(&|under, over| wavy_lanes::at_best(#[inline(always)] || own_row(under, over, own, 1.0))),
        Mode::Qt(BlendMode::SourceAtop | BlendMode::DestinationOut) => {
            let atop = mode == Mode::Qt(BlendMode::SourceAtop);
            each(&|under, over| wavy_lanes::at_best(#[inline(always)] || porter_duff_row(under, over, atop)));
        }
        Mode::Qt(mode) => {
            let Some(mode) = lay::qt_mode(mode).filter(|_| x1 <= width) else { return };
            // SAFETY: `tall` rows of `width` pixels in each, four bytes a pixel, the ones
            // beneath borrowed whole.
            unsafe {
                composite::composite(
                    under.as_mut_ptr(),
                    row as isize,
                    Kind::Rgba8888,
                    width as i32,
                    tall as i32,
                    over.as_ptr(),
                    row as isize,
                    Kind::Rgba8888,
                    width as i32,
                    tall as i32,
                    0,
                    0,
                    [x0 as i32, 0, x1 as i32, tall as i32],
                    mode,
                    crate::effects::rows_for(0),
                );
            }
        }
    }
}

/// DestinationIn over the whole canvas, at the painter's `opacity`: what lies
/// beneath kept only where `picture` is, as much as it is there.
fn keep_in(canvas: &mut Pixmap, picture: &Pixmap, opacity: f32) {
    let alpha = u32::from(lay::opacity_byte(opacity));
    let past = 255 - alpha;
    let wide = canvas.width() as usize;
    share::rows_read(canvas.data_mut(), wide * 4, picture.data(), wide * 4, wide, #[inline(always)] |_, under, over| {
        for (d, s) in under.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
            let a = byte_mul(u32::from(s[3]), alpha) + past;
            for v in d.iter_mut() {
                *v = byte_mul(u32::from(*v), a) as u8;
            }
        }
    });
}

// ---- A layer's picture onto the frame -----------------------------------------------------

/// `picture` (the canvas's size) laid onto `canvas` in `mode`, `opacity` of
/// it, and left clear. `within`: the box it drew in, when that is known.
/// Returns the box of the canvas that may have changed (None: none did).
pub fn lay_within(canvas: &mut Pixmap, picture: &mut Pixmap, within: Option<[u32; 4]>, opacity: f32, mode: Mode, clip: Option<&Mask>) -> Option<[u32; 4]> {
    let (w, h) = (picture.width(), picture.height());
    let held = |b: [u32; 4]| [b[0].min(w), b[1].min(h), b[2].min(w), b[3].min(h)];
    let bounds = || match within {
        Some(b) => Some(held(b)).filter(|b| b[2] > b[0] && b[3] > b[1]),
        None => lay::drawn_box(picture),
    };
    match mode {
        // Nothing drawn keeps nothing: the whole frame is its to clear.
        Mode::Qt(BlendMode::DestinationIn) if canvas.width() == w && canvas.height() == h => {
            if clip.is_some() {
                let all = [0, 0, w, h];
                lay::fade_box(picture, all, 1.0, clip);
            }
            keep_in(canvas, picture, opacity);
            picture.data_mut().fill(0);
            Some([0, 0, w, h])
        }
        Mode::Qt(m) => lay::lay_within(canvas, picture, within, opacity, m, clip),
        Mode::Own(own) => {
            let b = bounds()?;
            if canvas.width() != w || canvas.height() != h {
                return None;
            }
            // The painter's opacity and clip first, as the picture of its own
            // the Qt program lays a placed layer on takes them.
            if opacity < 1.0 || clip.is_some() {
                lay::fade_box(picture, b, opacity, clip);
            }
            own_box(canvas, picture, b, own, 1.0);
            lay::clear_box(picture, b);
            Some(b)
        }
    }
}

/// The same for a copy laid at a strength of its own (Time Trails): the
/// thirteen take it into their arithmetic, as blendOnto does.
pub fn lay_at(canvas: &mut Pixmap, picture: &mut Pixmap, strength: f32, mode: Mode) -> Option<[u32; 4]> {
    match mode {
        Mode::Own(own) => {
            let b = lay::drawn_box(picture)?;
            if canvas.width() != picture.width() || canvas.height() != picture.height() {
                return None;
            }
            own_box(canvas, picture, b, own, f64::from(strength));
            lay::clear_box(picture, b);
            Some(b)
        }
        Mode::Qt(_) => lay_within(canvas, picture, None, strength, mode, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_a_project_names_is_known() {
        for (key, _) in wavy_core::project::BLEND_MODES {
            assert_eq!(of(key.as_bytes()) == NORMAL, key == "normal", "{key}");
        }
    }

    /// Worked out by the formulas engine.cpp gives, on opaque greys.
    #[test]
    fn the_modes_of_its_own() {
        let laid = |mode: Own, s: u8, b: u8| {
            let mut under = [b, b, b, 255];
            pixel8(mode, 1.0, &[s, s, s, 255], &mut under);
            under[0]
        };
        assert_eq!(laid(Own::LinearBurn, 200, 100), 45);
        assert_eq!(laid(Own::LinearLight, 200, 100), 245);
        assert_eq!(laid(Own::Subtract, 60, 200), 140);
        assert_eq!(laid(Own::Divide, 128, 64), 128);
        assert_eq!((laid(Own::HardMix, 200, 100), laid(Own::HardMix, 20, 100)), (255, 0));
        assert_eq!((laid(Own::PinLight, 40, 100), laid(Own::PinLight, 220, 100)), (80, 185));
        // Where only the layer is, the layer; a clear layer leaves what is there.
        let mut clear = [0, 0, 0, 0];
        pixel8(Own::Hue, 1.0, &[10, 20, 30, 255], &mut clear);
        assert_eq!(clear, [10, 20, 30, 255]);
        let mut kept = [1, 2, 3, 255];
        pixel8(Own::Color, 1.0, &[0, 0, 0, 0], &mut kept);
        assert_eq!(kept, [1, 2, 3, 255]);
    }

    /// Reveal Below keeps what lies beneath only where the layer is; Cut Out
    /// Below takes it away there; Clip to Below draws only on it.
    #[test]
    fn what_shapes_what_lies_beneath() {
        let picture = |pixels: [[u8; 4]; 2]| {
            let mut p = Pixmap::new(2, 1).expect("two pixels");
            p.data_mut().copy_from_slice(pixels.as_flattened());
            p
        };
        let beneath = [[100, 50, 0, 255], [100, 50, 0, 255]];
        let layer = [[0, 0, 200, 255], [0, 0, 0, 0]];
        let after = |name: &str, under: [[u8; 4]; 2]| {
            let (mut canvas, mut over) = (picture(under), picture(layer));
            lay_within(&mut canvas, &mut over, None, 1.0, of(name.as_bytes()), None);
            canvas.data().to_vec()
        };
        assert_eq!(after("revealBelow", beneath), [100, 50, 0, 255, 0, 0, 0, 0]);
        assert_eq!(after("cutOutBelow", beneath), [0, 0, 0, 0, 100, 50, 0, 255]);
        assert_eq!(after("clipToBelow", beneath), [0, 0, 200, 255, 100, 50, 0, 255]);
        assert_eq!(after("clipToBelow", [[0; 4]; 2]), [0; 8]);
    }
}
