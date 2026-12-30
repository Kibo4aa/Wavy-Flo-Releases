//! The Panels on the right (stacked_panel_group.h): drawers one under the
//! other, each opened and shut by its title, and the Align panel (main.cpp's
//! alignPanel), in the Qt program's sizes and colours.

use eframe::egui::{self, Align2, CornerRadius, RichText, Sense, Stroke, StrokeKind, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::slot;
use wavy_core::edit;

use crate::app::{State, Tab, WindowAsk};
use crate::{icons, theme};
use crate::touch::small::Held as _;

/// id, title, open by default (Editor::prototypeUI's addDrawer calls).
const DRAWERS: [(&str, &str, bool); 9] = [
    ("info", "Info", false),
    ("audio", "Audio", false),
    ("preview_ctrl", "Preview", false),
    ("effects", "Effects & Presets", false),
    ("align", "Align", true),
    ("character", "Character", false),
    ("tracker", "Tracker", false),
    ("sway", "Sway", false),
    ("properties", "Properties", false),
];

/// Which drawers are open and shut away, as the Qt program keeps them.
pub struct Drawers {
    open: [bool; DRAWERS.len()],
    closed: [bool; DRAWERS.len()],
    /// Align to: Selection, Main, Group.
    align_to: usize,
    read: bool,
    /// Each drawer's height, when it was dragged to one.
    height: [Option<f32>; DRAWERS.len()],
    /// The drawer being dragged, and the height it started at.
    drag: Option<(usize, f32)>,
    /// The Properties panel: the tab open and what goes with it.
    pub properties: crate::properties::Properties,
    /// The drawer the stack is to be scrolled to.
    reveal: Option<usize>,
    /// The stack's order, its top first.
    order: [usize; DRAWERS.len()],
    /// Those that are panels of the docks now, not in the stack.
    out: [bool; DRAWERS.len()],
    /// A drawer out of the stack asked for: its tab is to come to the front.
    front: Option<usize>,
    /// Where each drawer of the stack was drawn, its header with it.
    heads: Vec<(usize, egui::Rect)>,
    /// Whether the dock gives the Panels their title (they are not alone in it).
    pub titled: bool,
    /// All the drawers' height and the sound effect list's, as last drawn.
    total: f32,
    flex: f32,
    room: f32,
}

impl Default for Drawers {
    fn default() -> Drawers {
        Drawers { open: DRAWERS.map(|d| d.2), closed: [false; DRAWERS.len()], align_to: 1, read: false, height: [None; DRAWERS.len()], drag: None, properties: Default::default(), reveal: None, order: std::array::from_fn(|k| k), out: [false; DRAWERS.len()], front: None, heads: Vec::new(), titled: false, total: 0.0, flex: 0.0, room: LIST_MOST }
    }
}

impl Drawers {
    fn read_settings(&mut self) {
        if self.read {
            return;
        }
        self.read = true;
        for (k, (id, _, _)) in DRAWERS.iter().enumerate() {
            if let Some(open) = wavy_script::settings::app_bool(&format!("stackedPanels\\{id}"), "open") {
                self.open[k] = open;
            }
            self.height[k] = wavy_script::settings::app_int(&format!("stackedPanels\\{id}"), "height").filter(|&h| h > 0).map(|h| h.max(24) as f32);
        }
    }

    /// Whether the drawer `id` has its height given: it was dragged to one, or
    /// is a panel of its own and fills it.
    pub fn sized(&self, id: &str) -> bool {
        index(id).is_some_and(|k| self.out[k] || self.height[k].is_some())
    }

    // ---- In the stack or a panel of its own (carry.rs) ----

    /// The drawers the docks hold, as they are now.
    pub fn note_docked(&mut self, tabs: &[Tab]) {
        self.out = std::array::from_fn(|k| tabs.contains(&Tab::Drawer(k as u8)));
    }

    /// Whether the drawer `id` is a panel of its own.
    pub fn is_out(&self, id: &str) -> bool {
        index(id).is_some_and(|k| self.out[k])
    }

    /// The drawer that was asked for while out of the stack.
    pub fn take_front(&mut self) -> Option<Tab> {
        self.front.take().map(|k| Tab::Drawer(k as u8))
    }

    pub fn heads(&self) -> &[(usize, egui::Rect)] {
        &self.heads
    }

    /// How large the drawer floats: as wide as the stack, as tall as it is
    /// open there.
    pub fn size(&self, k: usize) -> Vec2 {
        let now = self.heads.iter().find(|h| h.0 == k).map_or(Vec2::ZERO, |h| h.1.size());
        Vec2::new(if now.x > 0.0 { now.x } else { 360.0 }, now.y.max(LEAST[k] + 40.0).max(260.0))
    }

    /// The drawer taken out of the stack, to be a panel of its own.
    pub fn take_out(&mut self, k: usize) {
        self.out[k] = true;
        self.closed[k] = false;
    }

    /// The drawer put away, wherever it was.
    pub fn put_away(&mut self, k: usize) {
        self.out[k] = false;
        self.closed[k] = true;
    }

    /// The drawer in the stack, over the drawer `before`, or under them all.
    pub fn stack(&mut self, k: usize, before: Option<usize>) {
        // From elsewhere it comes open: it was seen there.
        if self.out[k] || self.closed[k] {
            self.open[k] = true;
        }
        (self.out[k], self.closed[k]) = (false, false);
        if before == Some(k) {
            return;
        }
        let mut order: Vec<usize> = self.order.iter().copied().filter(|&n| n != k).collect();
        let at = before.and_then(|b| order.iter().position(|&n| n == b)).unwrap_or(order.len());
        order.insert(at, k);
        self.order.copy_from_slice(&order);
    }

    /// The drawer in the stack again, where it stood there.
    pub fn put_back(&mut self, k: usize) {
        self.stack(k, Some(k));
    }

    /// The stack's order and the drawers put away, by their ids, to be kept.
    pub fn arrangement(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        let away = (0..DRAWERS.len()).filter(|&k| self.closed[k]).map(|k| DRAWERS[k].0).collect();
        (self.order.iter().map(|&k| DRAWERS[k].0).collect(), away)
    }

    /// An arrangement kept, put back; with nothing in it, as Wavy-Flo starts.
    pub fn arrange(&mut self, order: &[String], away: &[String]) {
        let mut all: Vec<usize> = Vec::new();
        for k in order.iter().filter_map(|id| index(id)).chain(0..DRAWERS.len()) {
            if !all.contains(&k) {
                all.push(k);
            }
        }
        self.order.copy_from_slice(&all);
        self.closed = DRAWERS.map(|d| away.iter().any(|id| id == d.0));
    }

    /// The height a list that gives way has, the drawers squeezed to fit as
    /// Qt squeezes them; and what it then takes.
    pub fn room(&self) -> f32 {
        self.room
    }

    pub fn took(&mut self, height: f32) {
        self.flex = height;
    }

    /// Opened or folded by the person, and so at the next start.
    fn set_open(&mut self, k: usize, open: bool) {
        self.open[k] = open;
        wavy_script::settings::app_set(&format!("stackedPanels\\{}", DRAWERS[k].0), "open", &wavy_script::V::from(open));
    }

    /// Whether the drawer `id` is in the stack (open or folded).
    pub fn shown(&self, id: &str) -> bool {
        index(id).is_some_and(|k| !self.closed[k] && !self.out[k])
    }

    pub fn hide(&mut self, id: &str) {
        if let Some(k) = DRAWERS.iter().position(|d| d.0 == id) {
            self.closed[k] = true;
        }
    }

    /// The drawer `id` alone, open; the others away (for a screenshot: what
    /// is away is not kept).
    pub fn only(&mut self, id: &str) {
        self.show(id);
        for (k, (other, _, _)) in DRAWERS.iter().enumerate() {
            self.closed[k] = *other != id;
        }
    }

    /// The drawer `id` at a height of its own, for a screenshot (not kept: only a
    /// drag on its bar is).
    pub fn set_height(&mut self, id: &str, height: f32) {
        self.read_settings();
        if let Some(k) = DRAWERS.iter().position(|d| d.0 == id) {
            self.height[k] = Some(height);
        }
    }

    /// The drawer `id` brought out, opened and scrolled to (setDrawerOpen's
    /// ensureWidgetVisible).
    pub fn reveal(&mut self, id: &str) {
        self.show(id);
        self.reveal = DRAWERS.iter().position(|d| d.0 == id);
    }

    /// The drawer `id` brought out and opened.
    pub fn show(&mut self, id: &str) {
        self.read_settings();
        if let Some(k) = index(id) {
            if self.out[k] {
                self.front = Some(k);
                return;
            }
            self.closed[k] = false;
            self.open[k] = true;
        }
    }
}

/// How many drawers there are.
pub fn count() -> usize {
    DRAWERS.len()
}

/// A drawer's place in DRAWERS: what `Tab::Drawer` names it by.
pub fn index(id: &str) -> Option<usize> {
    DRAWERS.iter().position(|d| d.0 == id)
}

pub fn id(k: usize) -> &'static str {
    DRAWERS.get(k).map_or("", |d| d.0)
}

pub fn name(k: usize) -> &'static str {
    DRAWERS.get(k).map_or("Panel", |d| d.1)
}

/// The drawer `id` brought out where it is: its own panel in front, or opened
/// in the stack, the Panels shown.
pub fn bring(s: &mut State, id: &str) {
    s.drawers.show(id);
    if !s.drawers.is_out(id) {
        s.window_asks.push(WindowAsk::Show(Tab::Panels));
    }
}

const HEADER: f32 = 26.0;
/// The least height each drawer is dragged to (addDrawer's).
const LEAST: [f32; DRAWERS.len()] = [95.0, 100.0, 95.0, 240.0, 240.0, 320.0, 130.0, 220.0, 240.0];
/// The tallest and shortest a list that gives way gets on its own.
const LIST_MOST: f32 = 360.0;
const LIST_LEAST: f32 = 40.0;

/// The Panels' own strip (Classic), their dock having no title.
fn title(ui: &mut egui::Ui, s: &mut State) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), crate::strip::HEIGHT), Sense::hover());
    crate::strip::ground(ui.painter(), rect);
    let (tab, closed) = crate::strip::tab(ui, rect, rect.left() + 4.0, "Panels", true, true);
    crate::carry::start(s, Tab::Panels, &tab);
    tab.held_menu(|ui| crate::app::tab_menu(ui, s, Tab::Panels));
    if closed {
        s.window_asks.push(WindowAsk::Close(Tab::Panels));
    }
    let menu = crate::strip::menu_mark(ui, egui::pos2(rect.right() - 11.0, rect.center().y + 1.0), "panels", "Panels Options".into());
    egui::Popup::menu(&menu).show(|ui| crate::app::tab_menu(ui, s, Tab::Panels));
}

/// The drawers to tick in and out of the stack, for the Panels' menu.
pub fn list_menu(ui: &mut egui::Ui, s: &mut State) {
    for (k, (_, name, _)) in DRAWERS.iter().enumerate() {
        let there = s.drawers.out[k] || !s.drawers.closed[k];
        if crate::menus::tick_button(ui, name, "", there, true).clicked() {
            match (s.drawers.out[k], there) {
                (true, _) => s.window_asks.push(WindowAsk::Close(Tab::Drawer(k as u8))),
                (false, shown) => s.drawers.closed[k] = shown,
            }
        }
    }
    ui.separator();
    if ui.button("Show All Panels").clicked() {
        s.drawers.closed = [false; DRAWERS.len()];
    }
}

/// What the drawers follow, wherever they are: once a frame, before any is
/// drawn.
pub fn tend(s: &mut State) {
    s.drawers.read_settings();
    // The Properties tab that goes with what was just chosen.
    crate::properties::follow(s);
    // Something asked for the Sway panel (the Pin tool, the Window menu).
    if std::mem::take(&mut s.sway.shown) {
        s.drawers.show("sway");
    }
}

/// The drawers that fill the height they are given and scroll inside it.
const FILLS: [&str; 3] = ["effects", "properties", "audio"];

/// A drawer that is a panel of its own: the whole of it, scrolled where it is
/// taller than its place.
pub fn alone(ui: &mut egui::Ui, s: &mut State, k: usize) {
    let id = id(k);
    let room = ui.available_height();
    let own = ui.style().clone();
    scroll_bar(ui.style_mut());
    egui::ScrollArea::vertical().id_salt(("drawer alone", k)).auto_shrink(false).show(ui, |ui| {
        ui.set_style(own.clone());
        if FILLS.contains(&id) {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), room.max(LEAST[k])), Sense::hover());
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("filled"));
            inside.set_clip_rect(rect.intersect(ui.clip_rect()));
            inside.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            body(&mut inside, s, id);
        } else {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            body(ui, s, id);
        }
    });
    ui.set_style(own);
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    if theme::classic() && !s.drawers.titled {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            title(ui, s);
        });
        ui.add_space(-ui.spacing().item_spacing.y);
    }
    let room = (ui.available_height() - (s.drawers.total - s.drawers.flex)).clamp(LIST_LEAST, LIST_MOST);
    if (room - s.drawers.room).abs() > 0.5 && s.drawers.flex > 0.0 {
        ui.ctx().request_repaint();
    }
    s.drawers.room = room;
    s.drawers.flex = 0.0;
    // Qt's own bar for the stack: 6px beside the Panels, there only when they
    // do not fit; what is in them keeps the window's style.
    let own = ui.style().clone();
    scroll_bar(ui.style_mut());
    s.drawers.heads.clear();
    let drawn = egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.set_style(own.clone());
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        carried_near(ui, s);
        let order = s.drawers.order;
        if order.iter().all(|&k| s.drawers.closed[k] || s.drawers.out[k]) {
            ui.add_space(14.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("No panels here. Drag one in by its title.").size(11.0).color(theme::QUIET())));
        }
        for k in order {
            let (id, title, _) = &DRAWERS[k];
            if s.drawers.closed[k] || s.drawers.out[k] {
                continue;
            }
            let from = ui.cursor().top();
            header(ui, s, k, title);
            if s.drawers.open[k] {
                let top = ui.cursor().top();
                if let Some(height) = s.drawers.height[k] {
                    // Its content held at that height, what is over cut off.
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
                    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("drawer", k)));
                    inside.set_clip_rect(rect.intersect(ui.clip_rect()));
                    inside.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    body(&mut inside, s, id);
                } else {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        body(ui, s, id);
                    });
                }
                grip(ui, s, k, top);
            }
            s.drawers.heads.push((k, egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), from..=ui.cursor().top())));
            if s.drawers.reveal == Some(k) {
                s.drawers.reveal = None;
                let drawer = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), from..=ui.cursor().top());
                if !ui.clip_rect().contains_rect(drawer) {
                    // Qt's margin about what it brings into view.
                    ui.scroll_to_rect(drawer.expand2(Vec2::new(0.0, 50.0)), None);
                }
            }
        }
    });
    ui.set_style(own);
    s.drawers.total = drawn.content_size.y;
}

/// The stack scrolled while a drawer is carried near its top or its foot.
fn carried_near(ui: &mut egui::Ui, s: &State) {
    if !s.carry.now.as_ref().is_some_and(|c| matches!(c.what, Tab::Drawer(_))) {
        return;
    }
    let seen = ui.clip_rect();
    let Some(p) = ui.input(|i| i.pointer.latest_pos()).filter(|p| seen.contains(*p)) else { return };
    let by = if p.y < seen.top() + 24.0 { 8.0 } else if p.y > seen.bottom() - 24.0 { -8.0 } else { return };
    ui.scroll_with_delta_animation(Vec2::new(0.0, by), egui::style::ScrollAnimation::none());
    ui.ctx().request_repaint();
}

/// The stack's scroll bar (StackedPanelGroup's style sheet).
pub(crate) fn scroll_bar(style: &mut egui::Style) {
    let mut bar = egui::style::ScrollStyle::solid();
    bar.bar_width = 6.0;
    bar.bar_inner_margin = 0.0;
    bar.handle_min_length = 20.0;
    style.spacing.scroll = bar;
    let visuals = &mut style.visuals;
    visuals.extreme_bg_color = theme::hex(0x1A1A1A);
    for (state, colour) in [(&mut visuals.widgets.inactive, 0x383838), (&mut visuals.widgets.hovered, 0x555555), (&mut visuals.widgets.active, 0x555555)] {
        state.bg_fill = theme::hex(colour);
        state.corner_radius = CornerRadius::same(3);
    }
}

/// What a drawer's menu offers.
fn header_menu(ui: &mut egui::Ui, s: &mut State, k: usize) {
    if ui.button("Close Panel").clicked() {
        s.drawers.closed[k] = true;
    }
    if ui.button("Undock / Float Panel \u{2197}").clicked() {
        s.window_asks.push(WindowAsk::Float(Tab::Drawer(k as u8)));
        ui.close();
    }
    if ui.button("Close Other Panels").clicked() {
        for other in 0..DRAWERS.len() {
            if other != k && !s.drawers.out[other] {
                s.drawers.closed[other] = true;
            }
        }
    }
    if ui.button("Show All Panels").clicked() {
        s.drawers.closed = [false; DRAWERS.len()];
    }
}

/// Classic's header: a flat bar, a triangle and the name, the menu at the
/// right (which closes the drawer too).
fn classic_header(ui: &mut egui::Ui, s: &mut State, k: usize, title: &str) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click_and_drag());
    crate::carry::start(s, Tab::Drawer(k as u8), &response);
    let open = s.drawers.open[k];
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, if response.hovered() { theme::two(0, 0x424242) } else { theme::bar() });
    let foot = rect.bottom() - 0.5;
    painter.line_segment([egui::pos2(rect.left(), foot), egui::pos2(rect.right(), foot)], Stroke::new(1.0, theme::RULE()));
    let middle = rect.center().y - 0.5;
    crate::params::buttons::triangle(painter, egui::pos2(rect.left() + 11.0, middle), open, theme::two(0, 0xC4C4C4));
    crate::strip::words(painter, egui::pos2(rect.left() + 22.0, middle), title, theme::two(0, if open || response.hovered() { 0xD8D8D8 } else { 0xA2A2A2 }));
    let options = crate::strip::menu_mark(ui, egui::pos2(rect.right() - 12.0, middle), k, format!("{title} Options"));
    egui::Popup::menu(&options).show(|ui| header_menu(ui, s, k));
    if response.clicked() {
        s.drawers.set_open(k, !open);
    }
    response.held_menu(|ui| header_menu(ui, s, k));
}

fn header(ui: &mut egui::Ui, s: &mut State, k: usize, title: &str) {
    if theme::classic() {
        classic_header(ui, s, k, title);
        return;
    }
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEADER), Sense::click_and_drag());
    crate::carry::start(s, Tab::Drawer(k as u8), &response);
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::hex(if response.hovered() { 0x2B2B2B } else { 0x232323 }));
    painter.line_segment([rect.left_top() + Vec2::new(0.0, 0.5), rect.right_top() + Vec2::new(0.0, 0.5)], Stroke::new(1.0, theme::hex(0x1C1C1C)));
    painter.line_segment([rect.left_bottom() - Vec2::new(0.0, 0.5), rect.right_bottom() - Vec2::new(0.0, 0.5)], Stroke::new(1.0, theme::hex(0x181818)));
    // White and heavier when the Panel is open, grey when it is shut.
    let (face, ink) = if s.drawers.open[k] { (theme::semibold(11.0), 0xFFFFFF) } else { (egui::FontId::proportional(11.0), 0x9E9E9E) };
    let format = egui::TextFormat { font_id: face, color: theme::hex(ink), extra_letter_spacing: 0.2, ..Default::default() };
    let name = painter.layout_job(egui::text::LayoutJob::single_section(title.to_string(), format));
    painter.galley(egui::pos2(rect.left() + 10.0, rect.center().y - name.size().y / 2.0), name, theme::hex(ink));
    // The panel's menu and its close mark, at the right.
    let close = egui::Rect::from_center_size(egui::pos2(rect.right() - 6.0 - 9.0, rect.center().y), Vec2::splat(18.0));
    let menu = close.translate(Vec2::new(-24.0, 0.0));
    let mark = |ui: &mut egui::Ui, at: egui::Rect, text: &str, size: f32, lit: u32, tip: String| {
        let r = ui.interact(at, ui.scope_id().with(("drawer mark", k, text)), Sense::click()).on_hover_text(tip);
        if r.hovered() {
            ui.painter().rect_filled(at, CornerRadius::same(2), theme::hex(0x333333));
        }
        // The buttons keep the padding every button of the Qt program has
        // (3px 8px), so only a 2px slice of the mark is seen, as there.
        let inside = at.shrink2(Vec2::new(8.0, 3.0));
        ui.painter().with_clip_rect(inside).text(at.center(), Align2::CENTER_CENTER, text, theme::bold(size), theme::hex(if r.hovered() { lit } else { 0x8E8E8E }));
        r
    };
    let options = mark(ui, menu, "\u{2261}", 13.0, 0xFFFFFF, format!("{title} Options"));
    egui::Popup::menu(&options).show(|ui| header_menu(ui, s, k));
    if mark(ui, close, "\u{D7}", 14.0, 0xFF5252, format!("Close {title} Panel")).clicked() {
        s.drawers.closed[k] = true;
    } else if response.clicked() {
        let open = !s.drawers.open[k];
        s.drawers.set_open(k, open);
    }
}

/// The bar under an open drawer, that its height is taken by: dragged taller
/// or shorter, and back to its own height on a double click.
fn grip(ui: &mut egui::Ui, s: &mut State, k: usize, top: f32) {
    let now = ui.cursor().top() - top;
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), theme::pick(5.0, 7.0)), Sense::click_and_drag());
    let lit = r.hovered() || r.dragged();
    if theme::classic() {
        // Only the line the next drawer starts with, gold under the pointer.
        let y = rect.bottom() - 0.5;
        ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], Stroke::new(1.0, theme::two(0, if lit { 0xE2AD49 } else { 0x232323 })));
    } else {
            ui.painter().line_segment([egui::pos2(rect.center().x - 16.0, rect.center().y), egui::pos2(rect.center().x + 16.0, rect.center().y)], Stroke::new(2.0, theme::hex(if lit { 0x2D8CFF } else { 0x3A3A3A })));
    }
    let group = format!("stackedPanels\\{}", DRAWERS[k].0);
    if r.drag_started() {
        s.drawers.drag = Some((k, now));
    }
    if let Some((_, start)) = s.drawers.drag.filter(|d| d.0 == k && r.dragged()) {
        if let Some(moved) = ui.input(|i| i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(from, to)| to.y - from.y)) {
            s.drawers.height[k] = Some((start + moved).max(LEAST[k].max(40.0)).round());
        }
    }
    if r.drag_stopped() {
        s.drawers.drag = None;
        if let Some(height) = s.drawers.height[k] {
            wavy_script::settings::set_app_int(&group, "height", height as i64);
        }
    }
    if r.double_clicked() {
        s.drawers.height[k] = None;
        wavy_script::settings::set_app_int(&group, "height", 0);
    }
    r.on_hover_cursor(egui::CursorIcon::ResizeVertical).on_hover_text("Drag vertically to resize panel height \u{b7} Double-click to reset");
}

fn body(ui: &mut egui::Ui, s: &mut State, id: &str) {
    match id {
        "info" => info(ui, s),
        "preview_ctrl" => preview_controls(ui, s),
        "character" => crate::character::panel(ui, s),
        "properties" => crate::properties::show(ui, s),
        "align" => align(ui, s),
        "sway" => crate::sway::body(ui, s),
        "tracker" => crate::trackpanel::panel(ui),
        "audio" => crate::soundcmds::panel(ui, s),
        "effects" => {
            let height = if s.drawers.sized("effects") { ui.available_height() } else { 320.0 };
            ui.allocate_ui(Vec2::new(ui.available_width(), height), |ui| {
                egui::Frame::new().inner_margin(8).show(ui, |ui| crate::effects::browser(ui, s));
            });
        }
        _ => {
            egui::Frame::new().inner_margin(8).show(ui, |ui| {
                ui.label(RichText::new("Not in the Rust version yet.").size(11.0).color(theme::QUIET()));
            });
        }
    }
}

/// Info: where the pointer is over the viewer and the colour under it, then
/// the Main and the layer chosen.
fn info(ui: &mut egui::Ui, s: &mut State) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        let at = s.pointer_info;
        let dash = || "\u{2014}".to_string();
        let (x, y) = at.map_or_else(|| (dash(), dash()), |a| (format!("{}", a.0), format!("{}", a.1)));
        let colour = at.and_then(|a| a.2);
        let channel = |k: usize| colour.map_or_else(dash, |c| format!("{}", c[k]));
        let key = |t: &str| RichText::new(t).font(theme::bold(10.0)).color(theme::hex(0x888888));
        let value = |t: String| RichText::new(t).monospace().size(11.0).color(theme::hex(0xE2E2E2));
        egui::Grid::new("info values").num_columns(4).min_col_width(16.0).spacing([10.0, 4.0]).show(ui, |ui| {
            for (a, va, b, vb) in [("X:", x, "Y:", y), ("R:", channel(0), "G:", channel(1)), ("B:", channel(2), "A:", channel(3))] {
                ui.label(key(a));
                ui.add_sized([90.0, 14.0], egui::Label::new(value(va)).halign(egui::Align::Min));
                ui.label(key(b));
                ui.label(value(vb));
                ui.end_row();
            }
        });
        let (swatch, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover());
        if let Some([r, g, b, a]) = colour {
            ui.painter().rect_filled(swatch, 0.0, egui::Color32::from_rgba_unmultiplied(r, g, b, a));
        }
        ui.add_space(4.0);
        ui.separator();
        let line = |ui: &mut egui::Ui, t: String| ui.label(RichText::new(t).size(10.0).color(theme::hex(0xAAAAAA)));
        let sc = &s.scene;
        line(ui, format!("Main: {} \u{D7} {} \u{B7} {} fps \u{B7} {} frames", sc.width, sc.height, sc.fps, sc.frames));
        if let Some(l) = s.chosen.and_then(|i| sc.layers.get(i)) {
            line(ui, format!("Layer: {} ({}) \u{B7} {}\u{2013}{}", l.name, l.kind, l.start, l.start + l.duration));
        }
    });
}

/// Preview: first, back, play, on, last; the resolution.
fn preview_controls(ui: &mut egui::Ui, s: &mut State) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 6.0);
        let last = f64::from((s.scene.frames - 1).max(0));
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 16.0) / 5.0;
            let button = |ui: &mut egui::Ui, mark: &str, tip: &str| ui.add_sized([width, 24.0], egui::Button::new(RichText::new(mark).font(theme::bold(11.0)))).on_hover_text(tip).clicked();
            if button(ui, "|\u{25C0}", "First Frame") {
                s.playing = None;
                s.scene.frame = 0.0;
            }
            if button(ui, "\u{25C0}", "Previous Frame") {
                s.playing = None;
                s.scene.frame = (s.scene.frame - 1.0).max(0.0);
            }
            if button(ui, if s.playing.is_some() { "\u{23F8}" } else { "\u{25B6}" }, "Play / Pause (Space)") {
                s.toggle_play();
            }
            if button(ui, "\u{25B6}", "Next Frame") {
                s.playing = None;
                s.scene.frame = (s.scene.frame + 1.0).min(last);
            }
            if button(ui, "\u{25B6}|", "Last Frame") {
                s.playing = None;
                s.scene.frame = last;
            }
        });
        const NAMES: [&str; 5] = ["Auto", "Full", "Half", "Third", "Quarter"];
        ui.horizontal(|ui| {
            ui.label(RichText::new("Resolution:").size(11.0).color(theme::hex(0xAAAAAA)));
            let mut resolution = s.viewer.shows.resolution;
            egui::ComboBox::from_id_salt("drawer resolution").width(ui.available_width() - 4.0).selected_text(NAMES[usize::from(resolution.min(4))]).show_ui(ui, |ui| {
                for (k, name) in NAMES.iter().enumerate() {
                    ui.selectable_value(&mut resolution, k as u8, *name);
                }
            });
            if resolution != s.viewer.shows.resolution {
                s.viewer.shows.resolution = resolution;
                wavy_script::settings::app_set("preview", "resolutionAuto", &wavy_script::V::from(resolution == 0));
                wavy_script::settings::app_set("preview", "resolutionDivisor", &wavy_script::V::Int(i32::from(resolution.max(1))));
            }
        });
    });
}

fn mark_button(ui: &mut egui::Ui, icon: &str, ink: u32, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(theme::pick(Vec2::new(29.0, 21.0), Vec2::new(26.0, 22.0)), Sense::click());
    if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on: false, hovered: response.hovered(), down: response.is_pointer_button_down_on() });
        icons::paint(ui.painter(), rect.center(), icon, theme::button_ink(false, response.hovered(), true), 16.0, false);
        return response.on_hover_text(tip);
    }
    if response.is_pointer_button_down_on() {
        ui.painter().rect(rect, CornerRadius::same(3), theme::hex(0x202020), Stroke::new(1.0, theme::hex(0x666666)), StrokeKind::Inside);
    } else if response.hovered() {
        ui.painter().rect(rect, CornerRadius::same(3), theme::hex(0x2A2A2A), Stroke::new(1.0, theme::hex(0x444444)), StrokeKind::Inside);
    }
    let ink = theme::hex(if response.hovered() { 0xFFFFFF } else { ink });
    icons::paint(ui.painter(), rect.center(), icon, ink, 18.0, false);
    response.on_hover_text(tip)
}

fn heading(ui: &mut egui::Ui, text: &str, above: f32) {
    ui.add_space(above);
    if theme::classic() {
        ui.label(RichText::new(text).size(11.0).color(theme::two(0, 0xA2A2A2)));
        return;
    }
    let text = text.to_uppercase();
    ui.label(RichText::new(text).font(theme::bold(10.0)).extra_letter_spacing(0.5).color(theme::hex(0x8E8E8E)));
}

fn align(ui: &mut egui::Ui, s: &mut State) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(2.0, 5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("Align to:").size(11.0).color(theme::hex(0xE2E2E2)));
            let names = ["Selection", "Main", "Group"];
            egui::ComboBox::from_id_salt("align to")
                .width(ui.available_width() - 4.0)
                .selected_text(RichText::new(names[s.drawers.align_to]).size(11.0))
                .show_ui(ui, |ui| {
                    for (k, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut s.drawers.align_to, k, *name);
                    }
                })
                .response
                .on_hover_text("Selection: active layer \u{B7} Main: canvas \u{B7} Group: combined bounds of selected layers");
        });
        heading(ui, "Align Layers", 4.0);
        let divider = |ui: &mut egui::Ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 22.0), Sense::hover());
            ui.painter().line_segment([egui::pos2(rect.left() + 4.5, rect.top() + 4.0), egui::pos2(rect.left() + 4.5, rect.top() + 18.0)], Stroke::new(1.0, theme::hex(0x383838)));
        };
        ui.horizontal(|ui| {
            let names = ["Align Left", "Center Horizontally", "Align Right", "Align Top", "Center Vertically", "Align Bottom", "Center in Main"];
            for i in [0usize, 1, 2, 6, 3, 4, 5] {
                if i == 6 || i == 3 {
                    divider(ui);
                }
                if mark_button(ui, &format!("align/{i}"), 0xE2E2E2, names[i]).clicked() {
                    align_layers(s, i);
                }
            }
        });
        heading(ui, "Distribute Layers", 6.0);
        ui.horizontal(|ui| {
            let names = ["Distribute Left Edges", "Distribute Horizontal Centers", "Distribute Right Edges", "Distribute Top Edges", "Distribute Vertical Centers", "Distribute Bottom Edges"];
            for (mode, name) in names.iter().enumerate() {
                if mode == 3 {
                    ui.add_space(48.0 + 2.0);
                }
                if mark_button(ui, &format!("distribute/{mode}"), 0xE2E2E2, &format!("{name} \u{B7} Ctrl+click at least 3 layer names in the timeline")).clicked() {
                    distribute_layers(s, mode);
                }
            }
        });
        heading(ui, "Anchor Point", 6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                let names = ["Top Left", "Top Center", "Top Right", "Middle Left", "Center", "Middle Right", "Bottom Left", "Bottom Center", "Bottom Right"];
                for row in 0..3 {
                    ui.horizontal(|ui| {
                        for column in 0..3 {
                            let spot = row * 3 + column;
                            if mark_button(ui, &format!("anchor/{spot}"), 0xE2E2E2, &format!("Anchor Point to {} \u{B7} the layer stays where it is", names[spot])).clicked() {
                                anchor_layers(s, column, row);
                            }
                        }
                    });
                }
            });
            ui.label(RichText::new("Move pivot point\nwithout moving layer").size(10.0).color(theme::hex(0x8E8E8E)));
        });
    });
}

/// A layer's content box in the Main at the frame (the world transform's
/// mapRect of layerContentBounds): left, top, right, bottom.
fn main_box(s: &mut State, li: usize) -> Option<[f64; 4]> {
    let scene = s.scene.clone();
    let b = s.renderer_ready().content_bounds(&scene, li, scene.frame);
    if b.is_null() {
        return None;
    }
    let world = Frames::new(&scene).world_transform(li, scene.frame);
    let mut found = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (x, y) in [world.map(b.x, b.y), world.map(b.right(), b.y), world.map(b.x, b.bottom()), world.map(b.right(), b.bottom())] {
        found = [found[0].min(x), found[1].min(y), found[2].max(x), found[3].max(y)];
    }
    found.iter().all(|v| v.is_finite()).then_some(found)
}

/// The picked layers that are on at the frame.
fn on_now(s: &State) -> Vec<usize> {
    let frame = s.scene.frame;
    s.targets().into_iter().filter(|&i| i < s.scene.layers.len()).filter(|&i| frame >= s.scene.layers[i].start && frame < s.scene.layers[i].start + s.scene.layers[i].duration).collect()
}

/// Layer `li` moved by (dx, dy) in the Main: its Position, keyed where it is
/// animated.
fn move_by(scene: &mut wavy_core::project::Scene, li: usize, dx: f64, dy: f64) {
    let frame = scene.frame;
    let delta = crate::preview::in_parent(&Frames::new(scene), scene, li, dx, dy);
    let t = frame - scene.layers[li].start;
    for (index, by) in [(slot::POSITION_X, delta.0), (slot::POSITION_Y, delta.1)] {
        let value = scene.layers[li].at(index).map_or(0.0, |p| p.keyed_at(t)) + by;
        edit::set_property(scene, li, index, t, value);
    }
}

/// Align Left .. Align Bottom (0..5), Center in Main (6).
fn align_layers(s: &mut State, i: usize) {
    let Some(chosen) = s.chosen.filter(|&c| c < s.scene.layers.len()) else { return };
    let mode = s.drawers.align_to;
    let mut reference = [0.0, 0.0, f64::from(s.scene.width), f64::from(s.scene.height)];
    let mut targets = Vec::new();
    for li in on_now(s) {
        let Some(b) = main_box(s, li) else { continue };
        if mode == 2 {
            reference = if targets.is_empty() { b } else { [reference[0].min(b[0]), reference[1].min(b[1]), reference[2].max(b[2]), reference[3].max(b[3])] };
        }
        targets.push((li, b));
    }
    if targets.is_empty() {
        return;
    }
    if mode == 0 {
        let Some(b) = main_box(s, chosen) else { return };
        reference = b;
    }
    s.change(|scene| {
        for &(li, b) in &targets {
            if mode == 0 && li == chosen {
                continue;
            }
            let dx = match i {
                0 => reference[0] - b[0],
                2 => reference[2] - b[2],
                _ => (reference[0] + reference[2]) / 2.0 - (b[0] + b[2]) / 2.0,
            };
            let dy = match i {
                3 => reference[1] - b[1],
                5 => reference[3] - b[3],
                _ => (reference[1] + reference[3]) / 2.0 - (b[1] + b[3]) / 2.0,
            };
            move_by(scene, li, if i < 3 || i == 6 { dx } else { 0.0 }, if i >= 3 { dy } else { 0.0 });
        }
    });
}

/// Distribute Left .. Distribute Bottom (0..5): at least three layers.
fn distribute_layers(s: &mut State, mode: usize) {
    let across = mode < 3;
    let mut items = Vec::new();
    for li in on_now(s) {
        let Some(b) = main_box(s, li) else { continue };
        let at = match mode {
            0 => b[0],
            1 => (b[0] + b[2]) / 2.0,
            2 => b[2],
            3 => b[1],
            4 => (b[1] + b[3]) / 2.0,
            _ => b[3],
        };
        items.push((li, at));
    }
    if items.len() < 3 {
        return;
    }
    items.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (first, last) = (items[0].1, items[items.len() - 1].1);
    let step = (last - first) / (items.len() - 1) as f64;
    s.change(|scene| {
        for (n, &(li, at)) in items.iter().enumerate().take(items.len() - 1).skip(1) {
            let distance = first + n as f64 * step - at;
            move_by(scene, li, if across { distance } else { 0.0 }, if across { 0.0 } else { distance });
        }
    });
}

/// The anchor to a corner, an edge's middle or the middle of the content,
/// the layer kept where it is.
pub(crate) fn anchor_layers(s: &mut State, column: usize, row: usize) {
    let targets: Vec<usize> = on_now(s).into_iter().filter(|&i| !["camera", "light", "empty"].contains(&&*s.scene.layers[i].kind.to_str())).collect();
    if targets.is_empty() {
        return;
    }
    let scene_now = s.scene.clone();
    let mut boxes = Vec::new();
    for li in targets {
        let b = s.renderer_ready().content_bounds(&scene_now, li, scene_now.frame);
        if b.w > 0.0 && b.h > 0.0 {
            boxes.push((li, b));
        }
    }
    s.change(|scene| {
        let frame = scene.frame;
        for &(li, b) in &boxes {
            let t = frame - scene.layers[li].start;
            let wanted = (
                match column {
                    0 => b.x,
                    1 => b.x + b.w / 2.0,
                    _ => b.right(),
                },
                match row {
                    0 => b.y,
                    1 => b.y + b.h / 2.0,
                    _ => b.bottom(),
                },
            );
            let (shift, position) = {
                let frames = Frames::new(scene);
                let world = frames.world_transform(li, frame);
                let anchor = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t));
                let (ax, ay) = world.map(anchor.0, anchor.1);
                let (wx, wy) = world.map(wanted.0, wanted.1);
                (crate::preview::in_parent(&frames, scene, li, wx - ax, wy - ay), (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t)))
            };
            edit::set_property(scene, li, slot::ANCHOR_X, t, wanted.0);
            edit::set_property(scene, li, slot::ANCHOR_Y, t, wanted.1);
            edit::set_property(scene, li, slot::POSITION_X, t, position.0 + shift.0);
            edit::set_property(scene, li, slot::POSITION_Y, t, position.1 + shift.1);
        }
    });
}
