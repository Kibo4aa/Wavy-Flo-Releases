//! The Tracker drawer of the Panels (main.cpp's "Tracker Panel"). Its buttons
//! are not connected to anything in the C++ program either: the Tracker itself
//! is Layer > Track Motion (tracker.rs).

use eframe::egui::{self, Align2, FontId, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::params;
use crate::theme::{self, hex};

const TYPES: [&str; 3] = ["Transform (Pos/Rot/Scale)", "Perspective Corner Pin", "Raw Point Tracking"];

/// A button of the panel's look, filling `rect`.
fn button(ui: &mut egui::Ui, rect: Rect, text: &str, tip: &str, font: FontId, fill: u32, edge: u32, over: u32, ink: u32) -> bool {
    let r = ui.interact(rect, ui.scope_id().with(("tracker button", text)), Sense::click());
    if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on: false, hovered: r.hovered(), down: r.is_pointer_button_down_on() });
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(11.0), theme::TEXT());
    } else {
        let fill = hex(if r.hovered() { over } else { fill });
        ui.painter().rect(rect, 3.0, fill, Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, hex(ink));
    }
    if tip.is_empty() {
        r.clicked()
    } else {
        r.on_hover_text(tip).clicked()
    }
}

/// `count` boxes in a row across the panel, `gap` between, at most `most` wide.
fn row(ui: &mut egui::Ui, count: usize, gap: f32, most: f32, height: f32) -> Vec<Rect> {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let each = ((rect.width() - gap * (count - 1) as f32) / count as f32).min(most);
    (0..count).map(|k| Rect::from_min_size(rect.min + Vec2::new(k as f32 * (each + gap), 0.0), Vec2::new(each, height))).collect()
}

pub fn panel(ui: &mut egui::Ui) {
    egui::Frame::new().fill(hex(0x1E1E1E)).inner_margin(egui::Margin { left: 10, right: 10, top: 8, bottom: 8 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let top = row(ui, 2, 6.0, f32::INFINITY, 24.0);
        button(ui, top[0], "Track Motion", "", theme::semibold(11.0), 0x2A2A2A, 0x3E3E3E, 0x353535, 0xE2E2E2);
        button(ui, top[1], "Stabilize", "", theme::semibold(11.0), 0x2A2A2A, 0x3E3E3E, 0x353535, 0xE2E2E2);
        ui.add_space(8.0);
        let kept = ui.scope_id().with("tracker type");
        let mut kind: usize = ui.data(|d| d.get_temp(kept)).unwrap_or(0);
        let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
        let name = ui.painter().layout_no_wrap("Track Type:".to_string(), FontId::proportional(11.0), hex(0xAAAAAA));
        let after = line.left() + name.size().x.ceil() + 8.0;
        ui.painter().galley(egui::pos2(line.left(), line.center().y - name.size().y / 2.0), name, hex(0xAAAAAA));
        params::combo(ui, Rect::from_min_max(egui::pos2(after, line.top()), line.max), "tracker type box", &mut kind, &TYPES);
        ui.data_mut(|d| d.insert_temp(kept, kind));
        ui.add_space(4.0);
        let steps = row(ui, 4, 4.0, 80.0, 22.0);
        for (at, (text, tip)) in steps.into_iter().zip([
            ("|\u{25C0}", "Track 1 frame backward"),
            ("\u{25C0}", "Track backward"),
            ("\u{25B6}", "Track forward"),
            ("\u{25B6}|", "Track 1 frame forward"),
        ]) {
            button(ui, at, text, tip, theme::semibold(11.0), 0x262626, 0x383838, 0x333333, 0xE2E2E2);
        }
        ui.add_space(6.0);
        let apply = row(ui, 1, 0.0, f32::INFINITY, 26.0);
        button(ui, apply[0], "Apply Tracking Data", "", theme::semibold(11.0), 0x2554C7, 0x3B6AE1, 0x3366E0, 0xFFFFFF);
    });
}
