//! The viewer's cursors (toolCursor, makePenCursor): the tool's own icon in
//! blue, the Pen's nib, a hand for panning, with the Qt program's hot spots,
//! handed to the system as cursors of its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, CursorIcon, CustomCursorImage};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use crate::app::State;
use crate::preview::Tool;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cursor {
    Icon(&'static str),
    OpenHand,
    ClosedHand,
    Pen,
    /// The pen over its path's first point: a click closes it.
    PenClose,
    /// Alt: a corner made of a point.
    PenConvert,
}

#[derive(Clone, Default)]
struct Made(Arc<Mutex<HashMap<(Cursor, u32), CustomCursorImage>>>);

/// The tool's cursor over the viewer, unless something under the pointer has
/// its own. `closing`: a click would close the path being drawn.
pub fn show(ui: &egui::Ui, s: &State, response: &egui::Response, closing: bool) {
    let ctx = ui.ctx();
    if !(response.hovered() || response.dragged()) || ctx.output(|o| o.cursor_icon) != CursorIcon::Default {
        return;
    }
    let (space, down, alt) = ui.input(|i| (i.key_down(egui::Key::Space), i.pointer.primary_down() || i.pointer.middle_down(), i.modifiers.alt));
    let cursor = if space {
        if down {
            Cursor::ClosedHand
        } else {
            Cursor::OpenHand
        }
    } else {
        match s.viewer.tool {
            Tool::Hand => Cursor::OpenHand,
            Tool::Select => Cursor::Icon("select"),
            Tool::Zoom => Cursor::Icon("zoom"),
            Tool::Rotate => Cursor::Icon("rotate"),
            Tool::Anchor => Cursor::Icon("anchor"),
            Tool::Camera => Cursor::Icon("orbit"),
            Tool::Rect => Cursor::Icon("rect"),
            Tool::Circle => Cursor::Icon("circle"),
            Tool::Polygon => Cursor::Icon("polygon"),
            Tool::Star => Cursor::Icon("star"),
            Tool::Text => Cursor::Icon("text"),
            Tool::VText => Cursor::Icon("vtext"),
            Tool::Pen | Tool::Mask if alt => Cursor::PenConvert,
            Tool::Pen | Tool::Mask if closing => Cursor::PenClose,
            Tool::Pen | Tool::Mask => Cursor::Pen,
            // A point, a pin or a stroke goes exactly where it points.
            Tool::FeatherPoint | Tool::Pin | Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Warp | Tool::Subject => {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
                return;
            }
        }
    };
    let size = (32.0 * ctx.pixels_per_point()).round().clamp(32.0, 128.0) as u32;
    let made: Made = ctx.data_mut(|d| d.get_temp_mut_or_default::<Made>(egui::Id::NULL).clone());
    let Ok(mut kept) = made.0.lock() else { return };
    if !kept.contains_key(&(cursor, size)) {
        let Some(image) = draw(cursor, size) else { return };
        kept.insert((cursor, size), image);
    }
    ctx.set_cursor_image(kept.get(&(cursor, size)).cloned());
}

/// A cursor `size` pixels square: 32 units of the Qt program's.
fn draw(cursor: Cursor, size: u32) -> Option<CustomCursorImage> {
    let mut pix = Pixmap::new(size, size)?;
    let unit = size as f32 / 32.0;
    let hot = match cursor {
        Cursor::Icon(name) => {
            stamp(&mut pix, name, Color32::from_rgb(0x2D, 0x8C, 0xFF), unit, (0.0, 0.0))?;
            // The arrow's tip; the others are used from their middle.
            if name == "select" {
                (10.0, 8.0)
            } else {
                (16.0, 16.0)
            }
        }
        Cursor::OpenHand | Cursor::ClosedHand => {
            // White, ringed in black.
            let shift = if cursor == Cursor::ClosedHand { 1.5 } else { 0.0 };
            for off in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                stamp(&mut pix, "hand", Color32::BLACK, unit, (off.0, off.1 + shift))?;
            }
            stamp(&mut pix, "hand", Color32::WHITE, unit, (0.0, shift))?;
            (16.0, 16.0)
        }
        Cursor::Pen | Cursor::PenClose => {
            nib(&mut pix, unit, cursor == Cursor::PenClose);
            (1.0, 1.0)
        }
        Cursor::PenConvert => {
            let ts = Transform::from_scale(unit, unit);
            let path = outline(&[(3.0, 14.0), (9.0, 3.0), (15.0, 14.0)], false)?;
            pix.stroke_path(&path, &paint(20, 24, 33, 255), &line(3.2), ts, None);
            pix.stroke_path(&path, &paint(255, 255, 255, 255), &line(1.6), ts, None);
            (9.0, 3.0)
        }
    };
    let rgba: Vec<u8> = pix
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let side = u16::try_from(size).ok()?;
    Some(CustomCursorImage { rgba: rgba.into(), size: [side, side], hotspot: [(hot.0 * unit) as u16, (hot.1 * unit) as u16] })
}

/// A toolbar icon 22 units across, at (5, 5) and moved by `off` units.
fn stamp(pix: &mut Pixmap, name: &str, ink: Color32, unit: f32, off: (f32, f32)) -> Option<()> {
    let icon = crate::icons::render(name, ink, (22.0 * unit).round() as u32, false)?;
    let at = |v: f32| ((5.0 + v) * unit).round() as i32;
    pix.draw_pixmap(at(off.0), at(off.1), icon.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Some(())
}

fn paint(r: u8, g: u8, b: u8, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, a);
    p.anti_alias = true;
    p
}

fn line(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

fn outline(points: &[(f32, f32)], close: bool) -> Option<tiny_skia::Path> {
    let mut b = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    b.move_to(first.0, first.1);
    for &(x, y) in rest {
        b.line_to(x, y);
    }
    if close {
        b.close();
    }
    b.finish()
}

/// makePenCursor: the nib pointing up and left, its body, the blue collar, and
/// the ring that says a click closes the path.
fn nib(pix: &mut Pixmap, unit: f32, close: bool) {
    let ts = Transform::from_scale(unit, unit);
    let dark = paint(18, 22, 30, 230);
    let mut shape = |points: &[(f32, f32)], fill: Option<Paint>, ring: Option<(Paint, f32)>| {
        let Some(path) = outline(points, true) else { return };
        if let Some(f) = fill {
            pix.fill_path(&path, &f, FillRule::Winding, ts, None);
        }
        if let Some((p, width)) = ring {
            pix.stroke_path(&path, &p, &line(width), ts, None);
        }
    };
    let tip = [(1.5, 1.5), (3.5, 8.5), (6.5, 11.5), (11.5, 16.5), (16.5, 11.5), (11.5, 6.5), (8.5, 3.5)];
    shape(&tip, Some(paint(255, 255, 255, 255)), Some((dark.clone(), 2.2)));
    shape(&[(11.5, 16.5), (16.0, 21.0), (21.0, 16.0), (16.5, 11.5)], Some(paint(40, 44, 55, 255)), Some((dark.clone(), 2.0)));
    shape(&tip, Some(paint(245, 247, 250, 255)), Some((paint(30, 35, 45, 255), 1.0)));
    shape(&[(9.5, 14.5), (11.5, 16.5), (16.5, 11.5), (14.5, 9.5)], Some(paint(0x2D, 0x8C, 0xFF, 255)), None);
    let ink = paint(30, 35, 45, 255);
    if let Some(slit) = outline(&[(2.0, 2.0), (7.5, 7.5)], false) {
        pix.stroke_path(&slit, &ink, &line(1.2), ts, None);
    }
    if let Some(hole) = PathBuilder::from_circle(7.5, 7.5, 1.2) {
        pix.fill_path(&hole, &ink, FillRule::Winding, ts, None);
    }
    if close {
        if let Some(badge) = PathBuilder::from_circle(20.0, 20.0, 4.0) {
            pix.stroke_path(&badge, &dark, &line(3.2), ts, None);
            pix.fill_path(&badge, &paint(0x1E, 0x1E, 0x1E, 255), FillRule::Winding, ts, None);
            pix.stroke_path(&badge, &paint(0x2D, 0x8C, 0xFF, 255), &line(1.8), ts, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cursor_draws() {
        let names = ["select", "zoom", "rotate", "anchor", "orbit", "rect", "circle", "polygon", "star", "text", "vtext"];
        let all = names.map(Cursor::Icon).into_iter().chain([Cursor::OpenHand, Cursor::ClosedHand, Cursor::Pen, Cursor::PenClose, Cursor::PenConvert]);
        for cursor in all {
            let image = draw(cursor, 32).expect("drawn");
            assert_eq!(image.rgba.len(), 32 * 32 * 4, "{cursor:?}");
            assert!(image.rgba.chunks(4).any(|p| p[3] > 200), "{cursor:?} is blank");
            assert!(image.hotspot[0] < 32 && image.hotspot[1] < 32);
        }
    }
}
