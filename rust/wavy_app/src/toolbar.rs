//! The toolbar under the menu bar (the Qt program's "prototypeToolbar"):
//! Undo and Redo, then the viewer's tools, in its order, sizes and colours.

use eframe::egui::{self, CornerRadius, Sense, Stroke, StrokeKind, Vec2};

use crate::app::State;
use crate::preview::{set_tool, Tool};
use crate::{icons, theme};
use crate::touch::small::Held as _;

/// A button 22 pixels across inside its line, as the Qt toolbar's; on a phone one for a
/// finger.
fn across() -> f32 {
    crate::touch::small::pick(35.0, 24.0)
}

/// What is drawn on it.
fn drawing() -> f32 {
    crate::touch::small::pick(20.0, 16.0)
}

fn button(ui: &mut egui::Ui, icon: &str, checked: bool, dropdown: bool, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(across()), Sense::click());
    let hovered = response.hovered();
    if theme::classic() {
        let down = response.is_pointer_button_down_on();
        if checked || hovered || down {
            ui.painter().rect_filled(rect, 2.0, theme::two(0, if checked { 0x585858 } else if down { 0x3B3B3B } else { 0x484848 }));
        }
        icons::paint(ui.painter(), rect.center(), icon, theme::button_ink(checked, hovered, true), drawing(), dropdown);
        return response.on_hover_text(tip);
    }
    let (fill, line) = if checked {
        if hovered {
            (0x1C3A60, 0x4DA3FF)
        } else {
            (0x162E4C, 0x2D8CFF)
        }
    } else if response.is_pointer_button_down_on() {
        (0x18181D, 0x282830)
    } else if hovered {
        (0x32323C, 0x444450)
    } else {
        (0x232328, 0x303036)
    };
    ui.painter().rect(rect, CornerRadius::same(3), theme::hex(fill), Stroke::new(1.0, theme::hex(line)), StrokeKind::Inside);
    let ink = theme::hex(if checked || hovered { 0xFFFFFF } else { 0xB6BAC8 });
    icons::paint(ui.painter(), rect.center(), icon, ink, drawing(), dropdown);
    response.on_hover_text(tip)
}

fn separator(ui: &mut egui::Ui) {
    // 1 wide with 3 on either side.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(theme::pick(13.0, 7.0), across()), Sense::hover());
    let x = rect.center().x;
    if theme::classic() {
        let line = |x: f32, v: u32| ui.painter().line_segment([egui::pos2(x, rect.top() + 2.0), egui::pos2(x, rect.bottom() - 2.0)], Stroke::new(1.0, theme::two(v, v)));
        line(x, 0x232323);
        line(x + 1.0, 0x424242);
        return;
    }
    ui.painter().line_segment([egui::pos2(x, rect.top() + 3.0), egui::pos2(x, rect.bottom() - 3.0)], Stroke::new(1.0, theme::hex(0x333338)));
}

fn tool_button(ui: &mut egui::Ui, s: &mut State, tool: Tool, icon: &str, tip: &str) {
    if button(ui, icon, s.viewer.tool == tool, false, tip).clicked() {
        set_tool(s, tool);
    }
}

const SHAPES: [(Tool, &str, &str); 4] = [
    (Tool::Rect, "rect", "Rectangle Tool (Q)"),
    (Tool::Circle, "circle", "Ellipse Tool (Q)"),
    (Tool::Polygon, "polygon", "Polygon Tool (Q)"),
    (Tool::Star, "star", "Star Tool (Q)"),
];

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    // (The row a phone has it in is as high as it is to be.)
    if crate::touch::small::now() {
        ui.horizontal_centered(|ui| tools(ui, s));
    } else {
        ui.horizontal(|ui| tools(ui, s));
    }
}

fn tools(ui: &mut egui::Ui, s: &mut State) {
    ui.spacing_mut().item_spacing.x = 2.0;
    // (On a phone they are over the picture.)
    if !crate::touch::small::now() {
        if button(ui, "undo", false, false, "Undo \u{B7} Ctrl+Z").clicked() {
            s.undo();
        }
        if button(ui, "redo", false, false, "Redo \u{B7} Ctrl+Y or Ctrl+Shift+Z").clicked() {
            s.redo();
        }
        separator(ui);
    }
    tool_button(ui, s, Tool::Select, "select", "Selection Tool \u{B7} V");
    tool_button(ui, s, Tool::Hand, "hand", "Hand Tool \u{B7} H \u{B7} Pan the viewer (or hold Spacebar)");
    tool_button(ui, s, Tool::Zoom, "zoom", "Zoom Tool \u{B7} Z \u{B7} Click to zoom in, Alt-click to zoom out");
    separator(ui);
    tool_button(ui, s, Tool::Rotate, "rotate", "Rotation Tool \u{B7} W");
    tool_button(ui, s, Tool::Anchor, "anchor", "Pan Behind / Anchor Point Tool \u{B7} Y \u{B7} Move layer anchor without moving layer");
    tool_button(ui, s, Tool::Camera, "orbit", crate::preview::CAMERA_TIP);
    separator(ui);
    // The shape tools share one button: the last one used; the others by
    // a right-click.
    let kept = egui::Id::unique("wavy shape tool");
    let in_hand = SHAPES.iter().find(|(tool, _, _)| *tool == s.viewer.tool);
    let last: Tool = in_hand.map(|(tool, _, _)| *tool).or_else(|| ui.data(|d| d.get_temp(kept))).unwrap_or(Tool::Rect);
    ui.data_mut(|d| d.insert_temp(kept, last));
    let (_, icon, _) = SHAPES.iter().find(|(tool, _, _)| *tool == last).copied().unwrap_or(SHAPES[0]);
    let shape = button(ui, icon, in_hand.is_some(), true, "Shape Tool \u{B7} Q \u{B7} Click to select, right-click to choose shape");
    // Held, the chooser opens (the Qt button's delayed popup). A finger held anywhere is
    // the mouse's other button already.
    let mouse = crate::touch::folder().is_none();
    let holding = egui::Id::unique("wavy shape held");
    let held: bool = ui.data(|d| d.get_temp(holding)).unwrap_or(false);
    let long = mouse && shape.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down() && i.pointer.press_start_time().is_some_and(|t| i.time - t >= 0.4));
    if mouse && shape.is_pointer_button_down_on() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    let clicked = shape.clicked() && !held;
    if clicked {
        set_tool(s, last);
    }
    let open = if shape.secondary_clicked() || (long && !held) {
        Some(egui::SetOpenCommand::Bool(true))
    } else {
        clicked.then_some(egui::SetOpenCommand::Bool(false))
    };
    if long {
        ui.data_mut(|d| d.insert_temp(holding, true));
    } else if !ui.input(|i| i.pointer.primary_down()) {
        ui.data_mut(|d| d.remove::<bool>(holding));
    }
    egui::Popup::from_response(&shape).kind(egui::PopupKind::Menu).style(egui::containers::menu::menu_style).layout(egui::Layout::top_down_justified(egui::Align::Min)).gap(0.0).open_memory(open).show(|ui| {
        for (tool, _, name) in SHAPES {
            if ui.selectable_label(last == tool, name).clicked() {
                ui.data_mut(|d| d.insert_temp(kept, tool));
                set_tool(s, tool);
                ui.close();
            }
        }
    });
    tool_button(ui, s, Tool::Pen, "pen", "Pen Tool \u{B7} G \u{B7} Click for corners, drag for curves");
    tool_button(ui, s, Tool::Mask, "mask", "Mask Tool \u{B7} Draw mask on selected layer");
    tool_button(ui, s, Tool::FeatherPoint, "featherPoint", crate::preview::FEATHER_TIP);
    tool_button(ui, s, Tool::Text, "text", "Horizontal Type Tool \u{B7} Ctrl+T \u{B7} Add or edit text layers");
    tool_button(ui, s, Tool::VText, "vtext", crate::preview::VTEXT_TIP);
    for (tool, icon, tip) in [(Tool::Brush, "brush", crate::preview::BRUSH_TIP), (Tool::Clone, "clone", crate::preview::CLONE_TIP), (Tool::Eraser, "eraser", crate::preview::ERASER_TIP)] {
        let paint = button(ui, icon, s.viewer.tool == tool, false, tip);
        if paint.clicked() {
            set_tool(s, tool);
        }
        paint.held_menu(|ui| crate::brush::menu(ui, s, tool));
    }
    let warp = button(ui, "warp", s.viewer.tool == Tool::Warp, false, crate::preview::WARP_TIP);
    if warp.clicked() {
        set_tool(s, Tool::Warp);
    }
    warp.held_menu(|ui| crate::warp::menu(ui, s));
    let subject = button(ui, "subject", s.viewer.tool == Tool::Subject, false, crate::subjectcmds::TIP);
    if subject.clicked() {
        set_tool(s, Tool::Subject);
    }
    subject.held_menu(|ui| crate::subjectcmds::menu(ui, s, true));
    tool_button(ui, s, Tool::Pin, "pin", "Pin Tool \u{B7} D \u{B7} Click a layer's picture for pins; drag a pin to pose it, Alt+drag to move where it rests; the Sway panel makes pins sway");
    if theme::classic() {
        right_end(ui, s);
    }
}

/// Classic's right end of the toolbar: the workspace, and a command looked up
/// by its name.
fn right_end(ui: &mut egui::Ui, s: &mut State) {
    if ui.available_width() < 390.0 {
        return;
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, find) = ui.allocate_exact_size(Vec2::new(170.0, 20.0), Sense::click());
        theme::field_box(ui.painter(), rect, find.hovered());
        let ink = theme::two(0, 0x9A9A9A);
        crate::strip::glass(ui.painter(), egui::pos2(rect.left() + 12.0, rect.center().y), ink);
        crate::strip::words(ui.painter(), egui::pos2(rect.left() + 23.0, rect.center().y), "Find a Command", ink);
        if find.on_hover_cursor(egui::CursorIcon::Text).on_hover_text("Any command, effect or setting by its name \u{b7} Ctrl+Shift+P").clicked() {
            s.palette = Some(Default::default());
        }
        ui.add_space(4.0);
        let now = if s.tabbed_panels { "Standard" } else { "Essentials" };
        egui::ComboBox::from_id_salt("toolbar workspace").width(116.0).selected_text(now).show_ui(ui, |ui| {
            for (name, tabs) in [("Essentials", false), ("Standard", true)] {
                if ui.selectable_label(s.tabbed_panels == tabs, name).clicked() {
                    s.window_asks.push(crate::app::WindowAsk::Workspace(tabs));
                }
            }
            ui.separator();
            crate::workspaces::menu(ui, s);
        });
        ui.label(egui::RichText::new("Workspace:").color(theme::two(0, 0xA2A2A2)));
    });
}
