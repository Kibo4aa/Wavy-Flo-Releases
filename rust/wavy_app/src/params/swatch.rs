//! A colour (effect_ui.h's fxSwatch): a 30 x 12 patch that opens the colour
//! dialog (colorpick.rs).

use std::hash::Hash;

use eframe::egui::{self, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::Edit;
use crate::theme::hex;
use crate::touch::small;

/// What a colour's dialog is called, and whether it has an alpha strip
/// (pickColor's title and alpha).
pub type Dialog<'a> = (&'a str, bool);

/// How a swatch is framed: the edge at rest and under the pointer, how round
/// its corners are and how wide the edge is.
#[derive(Clone, Copy)]
pub struct Frame {
    pub edge: u32,
    pub lit: u32,
    pub round: f32,
    pub width: f32,
}

/// A line's swatch.
pub const LINE: Frame = Frame { edge: 0x50566A, lit: 0xD8DCE6, round: 2.0, width: 1.0 };

/// The colour `rgba` (sRGB, straight alpha, as the project keeps colours).
pub fn swatch(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, rgba: &mut [f32; 4], help: &str, dialog: Dialog) -> Edit {
    let (rect, _) = ui.allocate_exact_size(small::pick(Vec2::new(44.0, 18.0), Vec2::new(30.0, 12.0)), Sense::hover());
    swatch_at(ui, rect, salt, rgba, help, LINE, dialog).0
}

/// A swatch filling `rect`, framed as `frame_of` says; what it did, and its
/// response (a click opens the dialog).
pub fn swatch_at(ui: &mut egui::Ui, rect: Rect, salt: impl Hash + std::fmt::Debug, rgba: &mut [f32; 4], help: &str, frame_of: Frame, dialog: Dialog) -> (Edit, egui::Response) {
    let id = ui.scope_id().with(("params swatch", salt));
    let response = ui.interact(small::reach(rect), id, Sense::click());
    let edit = crate::colorpick::edit(ui, &response, id, dialog.0, dialog.1, rgba);

    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b, _] = rgba.map(to8);
    let (fill, edge) = if !ui.is_enabled() {
        (hex(0x2A2E3B), hex(0x3A3F4E))
    } else if response.hovered() {
        (Color32::from_rgb(r, g, b), hex(frame_of.lit))
    } else {
        (Color32::from_rgb(r, g, b), hex(frame_of.edge))
    };
    ui.painter().rect(rect, crate::theme::pick(0.0, frame_of.round), fill, Stroke::new(frame_of.width, edge), StrokeKind::Inside);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let response = if help.is_empty() { response } else { response.on_hover_text(help) };
    (edit, response)
}
