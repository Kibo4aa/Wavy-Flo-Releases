//! Effect Setting (main.cpp's "Effect Controls" dock): the chosen layer's bar
//! -- its colour, its Main and its name -- then every effect on it in the
//! order it runs, a heading that folds it (chevron, fx eye, name, Reset) over
//! its settings, and the layer's Expression Controls last.
//!
//! A heading's name or ground picks the effect: Delete removes it, Ctrl+C and
//! Ctrl+X copy and cut it, Ctrl+D puts another like it after it, while the panel
//! has the keys. Dragged, it moves in the order; right-clicked, it offers the rest.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Vec2};
use wavy_core::project::{settings, Json, Layer, Wtf8};
use wavy_render::packs;

use crate::app::State;
use crate::params::{buttons, rows};
use crate::theme::{self, hex};
use crate::touch::small;

/// The Expression Controls' heading, by the name its effects are listed by.
pub(crate) const CONTROLS: &str = "Expression Controls";

/// What the panel keeps between frames.
#[derive(Default)]
pub struct Panel {
    /// The effect picked, by the name the project keeps.
    picked: Option<String>,
    /// Effects folded, kept from layer to layer.
    folded: HashSet<String>,
    /// Whether the last press was in the panel: it then has Delete, Ctrl+C, Ctrl+X and Ctrl+D.
    focused: bool,
    /// Where the panel was last drawn, and in which frame.
    at: Option<(egui::LayerId, Rect)>,
    seen: u64,
    /// Each heading shows how long its effect took when it last ran (After
    /// Effects' Show Rendering Plug-in Time); off to begin with.
    show_time: bool,
}

impl Panel {
    /// The effect picked on the chosen layer.
    pub(crate) fn picked(&self) -> Option<&str> {
        self.picked.as_deref()
    }
}

/// A heading being dragged.
struct Dragged {
    layer: Wtf8,
    name: String,
}

/// What a heading asked for, done once everything is drawn.
enum Ask {
    Pick(String),
    Fold(String),
    Eye(String),
    Reset(String),
    /// A new one of it starts as this one is (owndefaults.rs), or as the program has it.
    SaveDefault(String),
    ForgetDefault(String),
    Delete(String),
    Duplicate(String),
    /// The effects named; every one of the layer's with none named.
    Copy(Vec<String>),
    Paste,
    Variations(String),
    Edit(PathBuf),
    Move { name: String, onto: String, after: bool },
    ShowTime,
}

/// The name a heading shows.
pub(crate) fn title(name: &str) -> String {
    match name {
        "Text-Animation" => "Text Animation".into(),
        _ => match (packs::program_packs(None).effect(name), settings::another(name)) {
            (Some(e), _) => e.name.clone(),
            // Another of an OpenFX one, or of one whose pack is not here.
            (None, Some((first, nth))) => settings::shown_as(first, nth),
            (None, None) => name.to_string(),
        },
    }
}

/// The headings a layer has, in order (refreshEffectControls): its effects as
/// they run -- Text Animation on every text layer, the built-in halos applied
/// or above nought, the others applied -- and the Expression Controls last.
fn listed(l: &Layer) -> Vec<String> {
    let mut names: Vec<String> = wavy_render::effects::effect_order(l).into_iter().filter(|n| n != CONTROLS && wavy_core::edit::effect_present(l, n)).collect();
    if !wavy_core::edit::expression_controls(l).is_empty() {
        names.push(CONTROLS.into());
    }
    names
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    s.effect_setting.at = Some((ui.layer_id(), ui.max_rect()));
    s.effect_setting.seen = ui.ctx().cumulative_frame_nr();
    let li = s.chosen.filter(|&i| i < s.scene.layers.len());
    let names = li.map(|i| listed(&s.scene.layers[i])).unwrap_or_default();
    if s.effect_setting.picked.as_ref().is_some_and(|p| !names.contains(p)) {
        s.effect_setting.picked = None;
    }
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    bar(ui, s, li);
    ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, theme::two(0x222222, 0x333333));
    let mut asks = Vec::new();
    // The scrolled part starts below the bar, as the Qt one does.
    ui.add_space(theme::pick(0.0, 6.0));
    // The Qt program's scroll bar, there only when the effects do not fit:
    // 6 px taken from the lines, its handle 2.
    let own = ui.style().clone();
    scroll_bar(ui.style_mut());
    egui::ScrollArea::vertical().id_salt("effect setting").auto_shrink(false).show(ui, |ui| {
        ui.set_style(own.clone());
        // A press on empty ground unpicks; asked first, so that what lies on it takes its own.
        if ui.interact(ui.clip_rect(), ui.scope_id().with("effect setting ground"), Sense::click()).clicked() {
            s.effect_setting.picked = None;
        }
        let Some(li) = li else {
            if small::now() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| ui.label(egui::RichText::new("Touch a layer in the Timeline: its effects are here.").size(11.0).color(hex(0x8E8E8E))));
            }
            return;
        };
        // A dimmed line as the Qt style sheet leaves it: its name as bright as
        // ever, each control with its own disabled look and no fade over it.
        ui.visuals_mut().disabled_alpha = 1.0;
        ui.add_space(theme::pick(0.0, 2.0));
        rows::column(ui, |ui| {
            for name in &names {
                group(ui, s, li, name, &mut asks);
            }
        });
        if small::now() {
            more(ui, s);
        }
    });
    ui.set_style(own);
    if let Some(li) = li {
        for ask in asks {
            act(s, li, ask);
        }
    }
    badge(ui.ctx());
}

/// `text` on one line at most `width` wide, ending in "..." when it is cut.
fn elided(ui: &egui::Ui, text: &str, format: TextFormat, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, format);
    job.wrap = TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    ui.painter().layout_job(job)
}

/// The bar at the top: the layer's colour, its Main and its name.
fn bar(ui: &mut egui::Ui, s: &State, li: Option<usize>) {
    let tall = theme::pick(23.0, 32.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), tall), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::two(0x282828, 0x2E2E2E));
    painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 1.0), rect.max), 0.0, theme::two(0x1C1C1C, 0x232323));
    let middle = rect.top() + tall / 2.0 - 0.5;
    let colour = li.map_or(hex(0x484E5E), |i| crate::timeline::identity(&s.scene.layers[i]));
    painter.rect_filled(Rect::from_min_size(Pos2::new(rect.left() + 10.0, middle - 5.5), Vec2::splat(11.0)), theme::pick(0.0, 2.0), colour);
    let (words, format) = match li {
        Some(i) => {
            let main = s.scene.layers.iter().find(|l| !s.group.is_empty() && l.id == s.group).map_or_else(|| crate::mainsettings::main_name(&s.scene), |l| l.name.to_string());
            let words = format!("{main} {} {}", theme::pick('\u{2022}', '\u{00B7}'), s.scene.layers[i].name);
            (words, TextFormat { font_id: theme::title(11.0), color: hex(0xD8DCE6), ..Default::default() })
        }
        None => ("No layer selected".to_string(), TextFormat { font_id: FontId::proportional(11.0), color: hex(0x7E8496), italics: true, ..Default::default() }),
    };
    let text = elided(ui, &words, format, rect.right() - 10.0 - (rect.left() + 29.0));
    ui.painter().galley(Pos2::new(rect.left() + 29.0, middle - text.size().y / 2.0), text, Color32::WHITE);
}

/// One effect: its heading, its settings, and what is dropped on it.
fn group(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, asks: &mut Vec<Ask>) {
    let open = !s.effect_setting.folded.contains(name);
    let head = ui
        .push_id(("effect group", name), |ui| {
            let head = heading(ui, s, li, name, open, asks);
            if open {
                ui.add_space(theme::pick(0.0, 6.0));
                body(ui, s, li, name);
            }
            head
        })
        .inner;
    let whole = Rect::from_min_max(head.min, Pos2::new(head.right(), ui.cursor().top()));
    drop_on(ui, s, li, name, head, whole, asks);
    ui.add_space(theme::pick(0.0, 1.0));
}

/// On a phone, where the list of all effects is not open beside it: what brings that, under
/// those the layer has.
fn more(ui: &mut egui::Ui, s: &mut State) {
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
    let button = Rect::from_min_size(Pos2::new(rect.left() + 10.0, rect.top()), Vec2::new(104.0, rect.height()));
    let hit = ui.interact(button, ui.scope_id().with("add effect"), Sense::click());
    if theme::classic() {
        theme::button_face(ui.painter(), button, theme::Press { on: false, hovered: hit.hovered(), down: hit.is_pointer_button_down_on() });
        ui.painter().text(button.center(), Align2::CENTER_CENTER, "+ Add Effect", FontId::proportional(11.0), theme::TEXT());
    } else {
        ui.painter().text(button.left_center(), Align2::LEFT_CENTER, "+ Add Effect", FontId::proportional(11.0), hex(0x2D8CFF));
    }
    if hit.clicked() {
        crate::drawers::bring(s, "effects");
    }
    ui.add_space(8.0);
}

/// The panel's scroll bar (the window's style sheet).
fn scroll_bar(style: &mut egui::Style) {
    crate::drawers::scroll_bar(style);
    let bar = &mut style.spacing.scroll;
    (bar.bar_width, bar.bar_inner_margin, bar.bar_outer_margin) = (2.0, 2.0, 2.0);
    style.visuals.extreme_bg_color = theme::two(0x222222, 0x333333);
    let widgets = &mut style.visuals.widgets;
    (widgets.hovered.bg_fill, widgets.active.bg_fill) = (hex(0x4C4C4C), hex(0x4C4C4C));
}

/// What a heading folds: the effect's settings.
fn body(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str) {
    egui::Frame::new().fill(hex(0x1E1E1E)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if name == CONTROLS {
            crate::exprcontrols::body(ui, s, li);
        } else if name == "Text-Animation" {
            crate::textanim::show(ui, s, li);
        } else {
            crate::effects::body(ui, s, li, name);
        }
    });
}

/// A heading (addDisclosure), 26 high: the chevron, the fx eye, the name,
/// Reset -- blue down its left while picked.
fn heading(ui: &mut egui::Ui, s: &State, li: usize, name: &str, open: bool, asks: &mut Vec<Ask>) -> Rect {
    let classic = theme::classic();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), small::pick(34.0, theme::pick(22.0, 26.0))), Sense::hover());
    let id = ui.scope_id().with("effect heading");
    // (On a phone a finger drawn over it pushes the panel: its menu moves it.)
    let taken = small::pick(Sense::click(), Sense::click_and_drag());
    let ground = ui.interact(rect, id, taken).on_hover_cursor(CursorIcon::PointingHand);
    let picked = s.effect_setting.picked.as_deref() == Some(name);
    let over = ui.rect_contains_pointer(rect);
    let (fill, side, upper, lower) = match (picked, over) {
        (true, true) => (0x2B3547, Some(0x4DA6FF), 0x2E3A4E, 0x141720),
        (true, false) => (0x252D3C, Some(0x2D8CFF), 0x2E3A4E, 0x141720),
        (false, true) => (0x28282D, Some(0x3E4654), 0x34343A, 0x161618),
        (false, false) => (0x212124, None, 0x2C2C30, 0x161618),
    };
    let painter = ui.painter();
    if classic {
        // One flat bar between two lines, lighter while the effect is picked.
        painter.rect_filled(rect, 0.0, theme::two(0, if picked { 0x535353 } else if over { 0x424242 } else { 0x3B3B3B }));
    } else {
        painter.rect_filled(rect, 2.0, hex(fill));
    }
    painter.rect_filled(Rect::from_min_size(rect.min, Vec2::new(rect.width(), 1.0)), 0.0, theme::two(upper, 0x232323));
    painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 1.0), rect.max), 0.0, theme::two(lower, 0x232323));
    if let Some(side) = side.filter(|_| !classic) {
        painter.rect_filled(Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())), CornerRadius { nw: 2, sw: 2, ne: 0, se: 0 }, hex(side));
    }
    let centre = rect.center().y;

    let chevron = Rect::from_min_size(Pos2::new(rect.left() + 6.0, centre - 9.0), Vec2::splat(18.0));
    if rows::value(ui, chevron, "chevron", |ui| buttons::chevron(ui, open, "Expand / Collapse Effect Parameters")) {
        asks.push(Ask::Fold(name.into()));
    }
    // Nothing to switch off for Expression Controls: a control is read, not drawn.
    let mut from = rect.left() + 30.0;
    if name != CONTROLS {
        let hidden = s.scene.layers[li].hidden_effects.bool_or(name, false);
        let eye = Rect::from_min_size(Pos2::new(from, centre - 8.0), Vec2::new(22.0, 16.0));
        if rows::value(ui, eye, "eye", |ui| buttons::eye(ui, !hidden, "effect", "Toggle effect on / off (bypass)")).is_some() {
            asks.push(Ask::Eye(name.into()));
        }
        from += 28.0;
    }
    // On Classic Reset heads the column of the values, as After Effects' does.
    let reset = match rows::column_of(ui, rect).filter(|_| classic) {
        Some(x) => Rect::from_min_size(Pos2::new(x, centre - 9.0), Vec2::new(34.0, 18.0)),
        None => Rect::from_min_size(Pos2::new(rect.right() - 60.0, centre - 9.0), Vec2::new(52.0, 18.0)),
    };
    if reset_button(ui, reset) {
        asks.push(Ask::Reset(name.into()));
    }
    // How long it took when it last ran, timed where it runs (timing.rs).
    let cost = wavy_render::timing::cost(&s.scene.layers[li].id.to_str(), name);
    let mut name_end = reset.left() - 6.0;
    if let Some(c) = cost.filter(|_| s.effect_setting.show_time) {
        let words = ui.painter().layout_no_wrap(wavy_render::timing::written(c.usual), theme::semibold(10.5), hex(0x8A94A6));
        let right = if classic { rect.right() - 8.0 } else { reset.left() - 6.0 };
        let at = Pos2::new(right - words.size().x, centre - words.size().y / 2.0);
        if !classic {
            name_end = at.x - 8.0;
        }
        ui.painter().galley(at, words, hex(0x8A94A6));
    }
    let name_at = Rect::from_min_max(Pos2::new(from, rect.top()), Pos2::new(name_end.max(from + 10.0), rect.bottom()));
    let label = ui.interact(name_at, id.with("name"), taken).on_hover_cursor(CursorIcon::PointingHand);
    let ink = hex(if picked || label.hovered() { 0xFFFFFF } else { 0xD2D6E0 });
    let font = if classic { theme::bold(11.0) } else if picked { theme::bold(12.0) } else { theme::semibold(12.0) };
    let text = elided(ui, &title(name), TextFormat { font_id: font, color: ink, ..Default::default() }, name_at.width() - 4.0);
    ui.painter().galley(Pos2::new(from + 4.0, centre - text.size().y / 2.0), text, ink);
    let help = "Click to select. Drag up or down to reorder. Press Delete to remove.";
    let label = match cost {
        Some(c) => label.on_hover_text(format!("{help}\nLast drawn in {} (usually {}).", wavy_render::timing::written(c.last), wavy_render::timing::written(c.usual))),
        None => label.on_hover_text(help),
    };
    if label.clicked() {
        // The name folds as well as picks.
        asks.push(Ask::Pick(name.into()));
        asks.push(Ask::Fold(name.into()));
    }
    if ground.clicked() {
        asks.push(Ask::Pick(name.into()));
    }
    if name != CONTROLS && (ground.drag_started() || label.drag_started()) {
        egui::DragAndDrop::set_payload(ui.ctx(), Dragged { layer: s.scene.layers[li].id.clone(), name: name.into() });
    }
    menu(ui, s, li, name, &ground, over, asks);
    rect
}

/// The heading's Reset: quiet words, blue under the pointer.
fn reset_button(ui: &mut egui::Ui, at: Rect) -> bool {
    let r = ui.interact(at, ui.scope_id().with("reset"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if theme::classic() {
        ui.painter().text(at.left_center(), Align2::LEFT_CENTER, "Reset", FontId::proportional(11.0), hex(if r.hovered() { 0x59A5FF } else { 0x2D8CFF }));
        return r.on_hover_text("Reset effect parameters to default values").clicked();
    }
    let blue = |alpha: u8| Color32::from_rgba_unmultiplied(45, 140, 255, alpha);
    let (fill, edge, ink) = if r.is_pointer_button_down_on() {
        (blue(77), hex(0x2D8CFF), 0x6EB9FF)
    } else if r.hovered() {
        (blue(38), blue(89), 0x38A4FF)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, 0x6C7A8F)
    };
    ui.painter().rect(at, 3.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().text(at.center(), Align2::CENTER_CENTER, "Reset", theme::semibold(11.0), hex(ink));
    r.on_hover_text("Reset effect parameters to default values").clicked()
}

/// A heading's menu, on a right click anywhere on it.
fn menu(ui: &mut egui::Ui, s: &State, li: usize, name: &str, ground: &Response, over: bool, asks: &mut Vec<Ask>) {
    let right = over && ui.input(|i| i.pointer.secondary_clicked());
    let entries = |ui: &mut egui::Ui| {
        if ui.button("Reset Effect").clicked() {
            asks.push(Ask::Reset(name.into()));
        }
        if small::now() && name != CONTROLS {
            let mut all = listed(&s.scene.layers[li]);
            all.retain(|n| n != CONTROLS);
            let at = all.iter().position(|n| n == name);
            for (words, onto, after) in [("Move Up", at.and_then(|k| all.get(k.checked_sub(1)?)), false), ("Move Down", at.and_then(|k| all.get(k + 1)), true)] {
                if ui.add_enabled(onto.is_some(), egui::Button::new(words)).clicked() {
                    if let Some(onto) = onto {
                        asks.push(Ask::Move { name: name.into(), onto: onto.clone(), after });
                    }
                }
            }
        }
        if crate::owndefaults::may_have(name) {
            let tip = "A new one of this effect starts as this one is now, in every project, and Reset goes back to it. Where it has keyframes, their values at the playhead are kept";
            if ui.button("Save as Default").on_hover_text(tip).clicked() {
                asks.push(Ask::SaveDefault(name.into()));
            }
            if crate::owndefaults::has(name) && ui.button("Remove Own Default").on_hover_text("A new one starts as Wavy-Flo has it again").clicked() {
                asks.push(Ask::ForgetDefault(name.into()));
            }
        }
        let hidden = s.scene.layers[li].hidden_effects.bool_or(name, false);
        if ui.button(if hidden { "Enable Effect" } else { "Disable Effect" }).clicked() {
            asks.push(Ask::Eye(name.into()));
        }
        let mut shown = s.effect_setting.show_time;
        if ui.checkbox(&mut shown, "Show Render Time").on_hover_text("How long each effect took when it last ran, beside its name").clicked() {
            asks.push(Ask::ShowTime);
        }
        // Nine pictures of this effect with its controls moved about, to pick from.
        let all = packs::program_packs(None);
        let pack = all.effect(name);
        if pack.is_some_and(|e| !crate::variations::controls(&s.scene.layers[li], e).is_empty()) && ui.button("Try Variations\u{2026}").clicked() {
            asks.push(Ask::Variations(name.into()));
        }
        ui.separator();
        if may_double(name) && ui.add(egui::Button::new("Duplicate Effect").shortcut_text("Ctrl+D")).clicked() {
            asks.push(Ask::Duplicate(name.into()));
        }
        if ui.add(egui::Button::new("Copy Effect").shortcut_text("Ctrl+C")).clicked() {
            asks.push(Ask::Copy(vec![name.into()]));
        }
        if ui.button("Copy All Effects").clicked() {
            asks.push(Ask::Copy(Vec::new()));
        }
        let paste = if s.effect_clipboard.len() == 1 { "Paste Effect" } else { "Paste Effects" };
        if ui.add_enabled(!s.effect_clipboard.is_empty(), egui::Button::new(paste).shortcut_text("Ctrl+V")).clicked() {
            asks.push(Ask::Paste);
        }
        ui.separator();
        if ui.button("Delete Effect").clicked() {
            asks.push(Ask::Delete(name.into()));
        }
        // An effect written as text opens from where it is being set.
        if let Some(e) = pack.filter(|e| e.text.is_some()) {
            ui.separator();
            let words = if crate::effecteditor::is_users_own(&e.file) { "Edit Effect..." } else { "View Effect..." };
            if ui.button(words).clicked() {
                asks.push(Ask::Edit(e.file.clone()));
            }
        }
    };
    egui::Popup::menu(ground).id(ground.id.with("menu")).open_memory(right.then_some(egui::SetOpenCommand::Bool(true))).at_pointer_fixed().show(|ui| small::pushed(ui, entries));
}

/// A heading let go over this effect: put before it, or after it in its lower
/// half, with a line where it would go.
fn drop_on(ui: &mut egui::Ui, s: &State, li: usize, name: &str, head: Rect, whole: Rect, asks: &mut Vec<Ask>) {
    let Some(dragged) = egui::DragAndDrop::payload::<Dragged>(ui.ctx()) else { return };
    if name == CONTROLS || dragged.name == name || dragged.layer != s.scene.layers[li].id || !ui.rect_contains_pointer(whole) {
        return;
    }
    let Some(at) = ui.input(|i| i.pointer.interact_pos()) else { return };
    let on_head = head.contains(at);
    let over = if on_head { head } else { whole };
    let after = at.y >= over.center().y;
    let y = if after { over.bottom() - 3.0 } else { over.top() };
    ui.painter().rect_filled(Rect::from_min_size(Pos2::new(over.left(), y), Vec2::new(over.width(), 3.0)), 0.0, hex(0x2D8CFF));
    if on_head {
        ui.painter().circle_filled(Pos2::new(over.left() + 4.0, y + 1.5), 3.0, hex(0x2D8CFF));
    }
    if ui.input(|i| i.pointer.any_released()) {
        asks.push(Ask::Move { name: dragged.name.clone(), onto: name.into(), after });
    }
}

/// The dragged heading's name, carried by the pointer.
fn badge(ctx: &egui::Context) {
    let Some(dragged) = egui::DragAndDrop::payload::<Dragged>(ctx) else { return };
    let Some(at) = ctx.input(|i| i.pointer.interact_pos()) else { return };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("effect drag")));
    let galley = painter.layout_no_wrap(title(&dragged.name), theme::semibold(12.0), Color32::WHITE);
    let rect = Rect::from_min_size(at - Vec2::new(16.0, 12.0), Vec2::new((galley.size().x + 28.0).clamp(100.0, 260.0), 24.0));
    painter.rect(rect.shrink(1.0), 3.0, theme::pick(theme::two(0, 0x3B3B3B), Color32::from_rgba_unmultiplied(24, 32, 45, 235)), Stroke::new(1.5, hex(0x2D8CFF)), StrokeKind::Middle);
    painter.galley(Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    ctx.request_repaint();
}

fn act(s: &mut State, li: usize, ask: Ask) {
    match ask {
        Ask::Pick(name) => s.effect_setting.picked = Some(name),
        Ask::ShowTime => s.effect_setting.show_time = !s.effect_setting.show_time,
        Ask::Fold(name) => {
            if !s.effect_setting.folded.remove(&name) {
                s.effect_setting.folded.insert(name);
            }
        }
        Ask::Eye(name) => {
            let hidden = s.scene.layers[li].hidden_effects.bool_or(&name, false);
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                if hidden {
                    l.hidden_effects.remove(&name);
                } else {
                    l.hidden_effects.insert(&name, Json::Bool(true));
                }
            });
        }
        Ask::Reset(name) => {
            crate::effects::reset(s, li, &name);
            s.status = format!("Reset {}", title(&name));
        }
        Ask::SaveDefault(name) => crate::owndefaults::save(s, li, &name),
        Ask::ForgetDefault(name) => crate::owndefaults::forget(s, &name),
        Ask::Delete(name) => delete(s, li, &name),
        Ask::Duplicate(name) => duplicate(s, li, &name),
        Ask::Copy(names) => {
            s.copy_named_effects(&names);
        }
        Ask::Paste => s.paste_effects(),
        Ask::Variations(name) => crate::variations::open_for(s, Some(&name)),
        Ask::Edit(file) => crate::effecteditor::open(s, &file),
        Ask::Move { name, onto, after } => reorder(s, li, &name, &onto, after),
    }
}

/// The effect picked, as its heading's click picks it.
pub(crate) fn pick(s: &mut State, name: &str) {
    s.effect_setting.picked = Some(name.into());
}

/// The panel brought out with the chosen layer's effect `name` picked and open.
pub(crate) fn open_on(s: &mut State, name: &str) {
    s.effect_setting.folded.remove(name);
    pick(s, name);
    s.window_asks.push(crate::app::WindowAsk::Show(crate::app::Tab::Controls));
}

/// No effect picked: its points leave the viewer.
pub(crate) fn unpick(s: &mut State) {
    s.effect_setting.picked = None;
}

/// The last effect of the chosen layer picked, as if just put on.
pub(crate) fn pick_last(s: &mut State) {
    let last = s.chosen.and_then(|i| s.scene.layers.get(i)).and_then(|l| listed(l).into_iter().rfind(|n| n != CONTROLS));
    s.effect_setting.picked = last;
}

/// An effect's heading in the Timeline: its eye where the layers' are, and Reset
/// where a row's value is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn timeline_cells(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, places: crate::timeline::Places, li: usize, name: &str, top: f32, h: f32) {
    let mid = top + h / 2.0;
    let id = ui.scope_id().with(("effect heading", li, name));
    let hidden = s.scene.layers[li].hidden_effects.bool_or(name, false);
    if theme::classic() {
        theme::cell(painter, Pos2::new(places.eye, mid));
    }
    crate::tlpaint::eye(painter, places.eye, mid, !hidden);
    let eye = ui.interact(Rect::from_center_size(Pos2::new(places.eye, mid), small::pick(Vec2::new(24.0, h), Vec2::splat(15.0))), id.with("eye"), Sense::click());
    if eye.on_hover_text(if hidden { "Switch the effect on" } else { "Switch the effect off (its settings kept)" }).clicked() {
        act(s, li, Ask::Eye(name.into()));
    }
    let at = Rect::from_min_size(Pos2::new(places.values, top + 2.0), Vec2::new(34.0, h - 4.0));
    let reset = ui.interact(at, id.with("reset"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    painter.text(Pos2::new(at.left() + small::pick(2.0, 0.0), mid), Align2::LEFT_CENTER, "Reset", FontId::proportional(11.0), theme::two(if reset.hovered() { 0x38A4FF } else { 0x6C7A8F }, if reset.hovered() { 0xF0C267 } else { 0xE2AD49 }));
    if reset.on_hover_text("Reset effect parameters to default values").clicked() {
        act(s, li, Ask::Reset(name.into()));
    }
}

/// The menu of an effect's heading in the Timeline: its own part of the
/// panel's.
pub(crate) fn timeline_menu(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str) {
    let hidden = s.scene.layers[li].hidden_effects.bool_or(name, false);
    let mut ask = None;
    if ui.button("Show in Effect Setting").clicked() {
        s.chosen = Some(li);
        open_on(s, name);
    }
    ui.separator();
    if ui.button("Reset Effect").clicked() {
        ask = Some(Ask::Reset(name.into()));
    }
    if ui.button(if hidden { "Enable Effect" } else { "Disable Effect" }).clicked() {
        ask = Some(Ask::Eye(name.into()));
    }
    ui.separator();
    if may_double(name) && ui.button("Duplicate Effect").clicked() {
        ask = Some(Ask::Duplicate(name.into()));
    }
    if ui.button("Copy Effect").clicked() {
        s.chosen = Some(li);
        ask = Some(Ask::Copy(vec![name.into()]));
    }
    if ui.button("Delete Effect").clicked() {
        ask = Some(Ask::Delete(name.into()));
    }
    if let Some(ask) = ask {
        act(s, li, ask);
        ui.close();
    }
}

/// removeLayerEffect, asked of the panel: the pick goes with it.
fn delete(s: &mut State, li: usize, name: &str) {
    crate::effects::delete(s, li, name);
    if s.effect_setting.picked.as_deref() == Some(name) {
        s.effect_setting.picked = None;
    }
}

/// Whether a layer may have another of effect `name`.
fn may_double(name: &str) -> bool {
    name != CONTROLS && !wavy_core::edit::one_of_a_kind(name)
}

/// Another of effect `name`, the same as it is now, after it: that one is picked.
fn duplicate(s: &mut State, li: usize, name: &str) {
    if let Some((_, made)) = crate::effects::duplicate(s, &[(li, name.to_string())]).pop() {
        if s.chosen == Some(li) {
            pick(s, &made);
        }
    }
}

/// `name` moved next to `onto` in the layer's effect order: one step, and only
/// when that changes it.
fn reorder(s: &mut State, li: usize, name: &str, onto: &str, after: bool) {
    let order = wavy_render::effects::effect_order(&s.scene.layers[li]);
    let mut next: Vec<String> = order.iter().filter(|n| *n != name).cloned().collect();
    let Some(target) = next.iter().position(|n| n == onto) else { return };
    next.insert(target + usize::from(after), name.to_string());
    if next == order {
        return;
    }
    s.change(|scene| Arc::make_mut(&mut scene.layers[li]).effect_order = next.iter().map(|n| Json::String(Wtf8::from(n.as_str()))).collect());
}

/// Delete (or Backspace) removes the picked effect, Ctrl+C copies it, Ctrl+X cuts
/// it and Ctrl+D doubles it, while the panel has the keys: asked before the menus
/// take them for the layer.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    // The panel has the keys from a press in it until a press elsewhere; its
    // own menus and lists, drawn above it, leave that as it is.
    if ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(at) = ctx.input(|i| i.pointer.interact_pos()) {
            let layer = ctx.layer_id_at(at);
            if !layer.is_some_and(|l| matches!(l.order, egui::Order::Foreground | egui::Order::Tooltip)) {
                let panel = &mut s.effect_setting;
                panel.focused = panel.at.is_some_and(|(id, rect)| layer == Some(id) && rect.contains(at));
            }
        }
    }
    let panel = &s.effect_setting;
    if !panel.focused || ctx.cumulative_frame_nr().saturating_sub(panel.seen) > 1 || ctx.egui_wants_keyboard_input() {
        return;
    }
    let Some(name) = panel.picked.clone() else { return };
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else { return };
    if !listed(&s.scene.layers[li]).contains(&name) {
        return;
    }
    let (mut copy, mut cut) = (false, false);
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Copy => {
                copy = true;
                false
            }
            egui::Event::Cut => {
                cut = true;
                false
            }
            _ => true,
        });
    });
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
        delete(s, li, &name);
    } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
        duplicate(s, li, &name);
    } else if cut {
        if s.copy_named_effects(std::slice::from_ref(&name)) {
            delete(s, li, &name);
            s.status = format!("Cut {}.", title(&name));
        }
    } else if copy {
        s.copy_named_effects(std::slice::from_ref(&name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::{Event, Key, Modifiers};
    use wavy_core::edit;

    /// Every effect there is, and a control of every kind, on one layer: each
    /// is listed, and the panel draws its heading and lines
    /// (`cargo test -p wavy_app every_effect_draws -- --ignored`; after
    /// build.sh, which puts the packs beside the build).
    #[test]
    #[ignore]
    fn every_effect_draws_its_settings() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        packs::program_packs(Some(&folder));
        let mut s = State::for_tests();
        let li = edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a layer");
        let names = crate::effects::own_effect_names();
        assert!(names.len() > 200, "only {} effects: were the packs built?", names.len());
        for name in &names {
            crate::effects::apply_to(Arc::make_mut(&mut s.scene.layers[li]), name);
        }
        for kind in edit::EXPRESSION_CONTROL_KINDS {
            crate::exprcontrols::add(&mut s, li, kind);
        }
        s.chosen = Some(li);
        let on = listed(&s.scene.layers[li]);
        let missing: Vec<&String> = names.iter().filter(|n| !on.contains(n)).collect();
        assert!(missing.is_empty(), "not listed: {missing:?}");
        assert_eq!(on.last().map(String::as_str), Some(CONTROLS));
        let mut bench = Bench::new();
        for _ in 0..3 {
            bench.frame(Vec::new(), |ui| show(ui, &mut s));
        }
    }

    fn draw(bench: &mut Bench, s: &mut State, events: Vec<Event>) {
        bench.frame(events, |ui| {
            let ctx = ui.ctx().clone();
            keys(&ctx, s);
            show(ui, s);
        });
    }

    fn click(bench: &mut Bench, s: &mut State, at: Pos2) {
        for events in [vec![moved(at.x, at.y)], vec![button(at.x, at.y, true)], vec![button(at.x, at.y, false)], Vec::new()] {
            draw(bench, s, events);
        }
    }

    /// A heading answers as the Qt one: the fx eye, the chevron, Reset, the
    /// name picking and folding, then Delete taking the effect off.
    #[test]
    fn a_heading_answers_clicks_and_delete() {
        let mut s = State::for_tests();
        let li = edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a layer");
        crate::effects::apply_to(Arc::make_mut(&mut s.scene.layers[li]), "Glow");
        s.chosen = Some(li);
        let mut bench = Bench::new();
        draw(&mut bench, &mut s, Vec::new());
        draw(&mut bench, &mut s, Vec::new());
        let panel = s.effect_setting.at.expect("drawn").1;
        // Under the layer's bar (32) and its gap (8), the 26 high heading.
        let row = panel.top() + 32.0 + 8.0 + 13.0;
        let at = |x: f32| Pos2::new(panel.left() + x, row);
        let off = |s: &State| s.scene.layers[li].hidden_effects.bool_or("Glow", false);
        click(&mut bench, &mut s, at(41.0));
        assert!(off(&s), "the eye switches the effect off");
        click(&mut bench, &mut s, at(41.0));
        assert!(!off(&s), "and on again");
        click(&mut bench, &mut s, at(15.0));
        assert!(s.effect_setting.folded.contains("Glow"), "the chevron folds");
        click(&mut bench, &mut s, at(15.0));
        assert!(!s.effect_setting.folded.contains("Glow"));
        Arc::make_mut(&mut s.scene.layers[li]).glow = 30.0;
        click(&mut bench, &mut s, Pos2::new(panel.right() - 34.0, row));
        assert_eq!(s.scene.layers[li].glow, 0.0, "Reset");
        assert_eq!(s.effect_setting.picked, None);
        click(&mut bench, &mut s, at(120.0));
        assert_eq!(s.effect_setting.picked.as_deref(), Some("Glow"), "the name picks");
        assert!(s.effect_setting.folded.contains("Glow"), "and folds");
        let press = |key: Key, modifiers: Modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let layers = s.scene.layers.len();
        draw(&mut bench, &mut s, vec![press(Key::D, Modifiers::COMMAND)]);
        assert_eq!((s.effect_setting.picked.as_deref(), s.scene.layers.len()), (Some("Glow#2"), layers), "Ctrl+D doubles the effect, not the layer");
        draw(&mut bench, &mut s, vec![press(Key::Delete, Modifiers::NONE)]);
        assert!(listed(&s.scene.layers[li]).contains(&"Glow".to_string()), "Delete removes the picked one");
        s.effect_setting.picked = Some("Glow".into());
        draw(&mut bench, &mut s, vec![press(Key::Delete, Modifiers::NONE)]);
        assert!(!listed(&s.scene.layers[li]).contains(&"Glow".to_string()), "and the first");
    }

    /// A text layer's animations are set here: switched on by the line under
    /// their heading, opened from the Timeline by the one clicked there, and
    /// Delete on one takes that one alone.
    #[test]
    fn text_animations_are_set_here() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "text", &Wtf8::new());
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        let mut bench = Bench::new();
        let mut draw = |s: &mut State, events: Vec<Event>| {
            bench.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                crate::textanim::keys(&ctx, s);
                keys(&ctx, s);
                show(ui, s);
            });
        };
        let mut click = |s: &mut State, at: Pos2| {
            for events in [vec![moved(at.x, at.y)], vec![button(at.x, at.y, true)], vec![button(at.x, at.y, false)], Vec::new()] {
                draw(s, events);
            }
        };
        click(&mut s, Pos2::new(2.0, 2.0));
        let panel = s.effect_setting.at.expect("drawn").1;
        // Under the heading (26) and its gap (6), the line that switches it on.
        let first = panel.top() + 32.0 + 8.0 + 26.0 + 6.0;
        let column = panel.left() + (panel.width() * 0.53).round();
        let on = |s: &State| s.scene.layers[0].character_animation.bool_or("enabled", false);
        assert!(!on(&s));
        for x in 0..12 {
            if !on(&s) {
                click(&mut s, Pos2::new(column + x as f32 * 4.0, first + 10.0));
            }
        }
        assert!(on(&s), "Enable Animation");
        let fade = edit::built_in_text_animation_presets().into_iter().find(|p| p.text("name").to_str() == "Fade Up").expect("Fade Up");
        s.change(|scene| edit::add_text_animation_from_preset(Arc::make_mut(&mut scene.layers[0]), &fade, 0.0));
        let uids = |s: &State| edit::text_animator_list(&s.scene.layers[0], true).into_iter().map(|(uid, _)| uid).collect::<Vec<_>>();
        let had = uids(&s);
        assert_eq!(had.len(), 2);
        // The first one clicked in the Timeline, the panel folded and elsewhere.
        s.effect_setting.folded.insert("Text-Animation".into());
        s.window_asks.clear();
        crate::textanim::edit_in_effect_setting(&mut s, 0, &had[0]);
        assert!(!s.effect_setting.folded.contains("Text-Animation"));
        assert!(s.window_asks.iter().any(|a| matches!(a, crate::app::WindowAsk::Show(crate::app::Tab::Controls))));
        assert_eq!(edit::text_animator_uid(&s.scene.layers[0].character_animation), had[0]);
        // Its line is the first under Enable Animation: Delete takes it alone.
        click(&mut s, Pos2::new(column + 60.0, first + 20.0 + 11.0));
        draw(&mut s, vec![Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert_eq!(uids(&s), had[1..]);
        assert!(on(&s) && s.scene.layers.len() == 1);
    }
}
