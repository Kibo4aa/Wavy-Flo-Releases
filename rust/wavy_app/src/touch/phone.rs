//! The panels' page on a phone: what a computer has in bars of small buttons along the edges
//! of its window. Over the picture lie the way back, undo and the menus; under it its tools
//! and the playing; at the foot, for the thumb, what is worked in beside the picture. What is
//! chosen from a list (a menu, something to add, a panel) comes up from the foot as a sheet.
//!
//! All of it is in a finger's points, however large the panels are drawn ([`unit`]), and in
//! the panels' colours ([`Paints::of_the_panels`]).

use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Vec2};
use egui_dock::DockState;

use super::look::{self, Mark, Paints};
use super::{small, Room};
use crate::app::{State, Tab, WindowAsk};
use crate::menus::{self, Entry};
use crate::theme;

/// How high the bar over the picture is and the one at the foot, and how wide that is down
/// the side of a phone that lies on its side.
pub const HEADER: f32 = 22.0;
pub const FOOT: f32 = 27.0;
pub const SIDE: f32 = 58.0;
/// They are half as high as a finger is broad: what is touched so far beside them is theirs.
const BESIDE: f32 = 10.0;
/// Under the picture: the playing, and in the panels' own points its tools.
const PLAYING: f32 = 46.0;
const TOOLS: f32 = 38.0;
/// What is touched in a list.
const ROW: f32 = 46.0;

/// A finger's point, in those the panels are drawn in.
pub fn unit(ctx: &egui::Context) -> f32 {
    1.0 / ctx.zoom_factor()
}

/// What a phone's page remembers.
#[derive(Default)]
pub struct Phone {
    sheet: Option<Sheet>,
    /// The panel that is open beside the picture.
    pub open: Option<Tab>,
    /// How much of the room the picture was given by hand, upright and on its side.
    given: [Option<f32>; 2],
    /// How it was laid last, and whether on its side: where it is another now, the line
    /// between the two was pulled.
    laid: Option<(bool, f32)>,
    /// So much of a frame the time was pulled by.
    pulled: f32,
}

impl Phone {
    /// The panels are laid anew.
    pub fn anew(&mut self) {
        self.laid = None;
    }

    /// Android's Back: out of what is chosen from. Whether there was any of it.
    pub fn back(&mut self) -> bool {
        let Some(sheet) = &mut self.sheet else { return false };
        sheet.pages.pop();
        if sheet.pages.is_empty() {
            self.sheet = None;
        }
        true
    }

    pub fn away(&mut self) {
        self.sheet = None;
    }

    fn bring(&mut self, page: Page) {
        self.sheet = Some(Sheet { pages: vec![page], typed: String::new(), typing: false, all: Vec::new(), since: Instant::now(), pulled: 0.0 });
    }
}

// ---- The picture's part of the room --------------------------------------------------

/// How the room is shared between the picture and the panel under or beside it: as large as
/// the picture is with the screen's whole width, where that leaves the panel enough, or as it
/// was pulled.
pub fn share(s: &mut State, dock: &mut DockState<Tab>, lying: bool, room: Vec2, unit: f32) {
    let shape = f64::from(s.scene.height.max(1)) / f64::from(s.scene.width.max(1));
    let Some(share) = small::share(dock) else { return };
    let k = usize::from(lying);
    if s.phone.laid.is_some_and(|(side, part)| side == lying && (part - *share).abs() > 1e-4) {
        // (Two touches on the line put it in the middle: that is as it was by itself.)
        s.phone.given[k] = Some(*share).filter(|part| (part - 0.5).abs() > 1e-6);
    }
    let own = if lying { 0.52 } else { ((room.x * shape as f32 + under(unit) + 4.0) / room.y.max(1.0)).clamp(0.34, 0.56) };
    *share = s.phone.given[k].unwrap_or(own).clamp(0.16, 0.84);
    s.phone.laid = Some((lying, *share));
}

/// How high what lies under the picture is.
pub fn under(unit: f32) -> f32 {
    TOOLS + PLAYING * unit
}

// ---- The bars ------------------------------------------------------------------------

/// Both of them, drawn once the panels are: a touch a little beside them is still theirs, and
/// what is pulled there is the panel's. Whether the way back was touched.
pub(super) fn bars(ctx: &egui::Context, s: &mut State, room: Room, name: &str, mouse: &mut super::mouse::Mouse) -> bool {
    let unit = unit(ctx);
    let (whole, safe) = (room.whole, room.safe);
    let mut ui = egui::Ui::new(ctx.clone(), egui::Id::unique("phone bars"), egui::UiBuilder::new().layer_id(egui::LayerId::background()).max_rect(whole));
    let left = header(&mut ui, s, room, name, mouse);
    // (A finger that slides over the screen's edge is the system's, one that touches it is not:
    // where there is only that line, not three buttons.)
    let to = |edge: f32, end: f32| if end - edge < 36.0 * unit { end } else { edge };
    if safe.width() > safe.height() {
        let bar = Rect::from_min_max(pos2(safe.right() - SIDE * unit, safe.top() + HEADER * unit), safe.max);
        panels(&mut ui, s, bar, Rect::from_min_max(bar.min, pos2(to(bar.right(), whole.right()), bar.bottom())), true);
    } else {
        let bar = Rect::from_min_max(pos2(safe.left(), safe.bottom() - FOOT * unit), safe.max);
        panels(&mut ui, s, bar, Rect::from_min_max(bar.min - vec2(0.0, BESIDE * unit), pos2(bar.right(), to(bar.bottom(), whole.bottom()))), false);
    }
    left
}

/// A mark on a bar whose middle is at `line`, touched in all of `room`.
fn marked(ui: &egui::Ui, room: Rect, line: f32, (which, size): (Mark, f32), ink: Color32, name: &str) -> Response {
    let r = look::touched(ui, room, (name, "mark"), name);
    let middle = pos2(room.center().x, line);
    if r.is_pointer_button_down_on() {
        ui.painter().circle_filled(middle, size * 0.85, Color32::from_white_alpha(26));
    }
    look::mark(ui.painter(), which, middle, size, ink);
    r
}

/// Over the picture: whether the way back was touched.
fn header(ui: &mut egui::Ui, s: &mut State, room: Room, name: &str, mouse: &mut super::mouse::Mouse) -> bool {
    let unit = unit(ui.ctx());
    let p = Paints::of_the_panels();
    let ink = |enabled: bool| if enabled { p.text } else { p.quiet.gamma_multiply(0.45) };
    let safe = room.safe;
    let row = Rect::from_min_size(safe.min, vec2(safe.width(), HEADER * unit));
    let line = row.center().y;
    let mut right = row.right() - 4.0 * unit;
    let mut place = |wide: f32| {
        right -= wide * unit;
        Rect::from_min_size(pos2(right, row.top()), vec2(wide, HEADER + BESIDE) * unit)
    };
    if p.of_panels {
        ui.painter().hline(room.whole.x_range(), row.bottom() - 0.5, p.hairline());
    }
    const MARK: f32 = 18.0;
    if marked(ui, place(44.0), line, (Mark::Menu, MARK * unit), p.text, "Menus").clicked() {
        s.phone.bring(Page::Menus);
    }
    let save = place(50.0);
    let unsaved = s.dirty || s.path.is_none();
    ui.add_enabled_ui(unsaved, |ui| {
        let r = look::touched(ui, save, "save", "Save");
        let ink = if r.is_pointer_button_down_on() { p.text } else if unsaved { p.on } else { ink(false) };
        look::write(ui.painter(), pos2(save.center().x, line), Align2::CENTER_CENTER, look::line(ui.painter(), "Save", look::strong(13.0 * unit), ink, save.width()));
        if r.clicked() {
            s.save();
        }
    });
    if marked(ui, place(42.0), line, (Mark::Mouse, MARK * unit), if mouse.on { p.on } else { p.text }, "Mouse and keys").clicked() {
        mouse.turn(!mouse.on);
    }
    let (undo, redo) = s.history.steps();
    let after = place(42.0);
    for (room, which, there, name) in [(after, Mark::Redo, redo > 0, "Redo"), (place(42.0), Mark::Undo, undo > 0, "Undo")] {
        ui.add_enabled_ui(there, |ui| {
            if marked(ui, room, line, (which, MARK * unit), ink(there), name).clicked() {
                if which == Mark::Undo { s.undo() } else { s.redo() }
            }
        });
    }
    // What is left is the way back, with the name on it.
    let back = Rect::from_min_max(row.min, pos2(right, row.bottom() + BESIDE * unit));
    let r = look::touched(ui, back, "done", "Done editing");
    let ink = if r.is_pointer_button_down_on() { p.quiet } else { p.text };
    look::mark(ui.painter(), Mark::Back, pos2(back.left() + 15.0 * unit, line), 17.0 * unit, ink);
    look::write(ui.painter(), pos2(back.left() + 27.0 * unit, line), Align2::LEFT_CENTER, look::line(ui.painter(), name, look::strong(13.0 * unit), ink, back.width() - 32.0 * unit));
    r.clicked()
}

/// What is worked in beside the picture, on the `bar` at the foot or down the side: one touch
/// each, somewhere in `reach`.
fn panels(ui: &mut egui::Ui, s: &mut State, bar: Rect, reach: Rect, lying: bool) {
    let unit = unit(ui.ctx());
    let p = Paints::of_the_panels();
    // (Of a text it is the letters that are set, their font, size and colours: in a panel of
    // their own.)
    let text = s.chosen.and_then(|i| s.scene.layers.get(i)).is_some_and(|l| l.kind == "text");
    let (word, panel) = if text { ("Character", "character") } else { ("Properties", "properties") };
    let properties = crate::drawers::index(panel).map(|k| Tab::Drawer(k as u8));
    let own = [Some(Tab::Timeline), Some(Tab::Controls), None, properties, None];
    let other = s.phone.open.filter(|t| !own.contains(&Some(*t))).map(|t| crate::app::plain_name(s, t));
    let items: [(&str, Mark); 5] = [("Timeline", Mark::Bars), ("Effects", Mark::Spark), ("Add", Mark::New), (word, Mark::Edit), (other.as_deref().unwrap_or("Panels"), Mark::Panels)];
    if p.of_panels {
        let painter = ui.painter();
        if lying { painter.vline(bar.left() + 0.5, bar.y_range(), p.hairline()) } else { painter.hline(reach.x_range(), bar.top() + 0.5, p.hairline()) };
    }
    // (Upright the one in the middle is a mark alone: the others have what it leaves.)
    let narrow = if lying { bar.height() / 5.0 } else { 58.0 * unit };
    let broad = (if lying { bar.height() } else { bar.width() } - narrow) / 4.0;
    let mut at = if lying { bar.top() } else { bar.left() };
    for (k, (name, which)) in items.into_iter().enumerate() {
        let long = egui::Rangef::new(at, at + if k == 2 { narrow } else { broad });
        at = long.max;
        let (part, touched) = if lying { (Rect::from_x_y_ranges(bar.x_range(), long), Rect::from_x_y_ranges(reach.x_range(), long)) } else { (Rect::from_x_y_ranges(long, bar.y_range()), Rect::from_x_y_ranges(long, reach.y_range())) };
        let r = look::touched(ui, touched, ("panel", k), name);
        let on = own[k].map_or(k == 4 && other.is_some(), |tab| s.phone.open == Some(tab));
        let painter = ui.painter();
        let held = r.is_pointer_button_down_on();
        let middle = part.center() + if lying { vec2(0.5, 0.0) } else { vec2(0.0, 0.5) };
        if k == 2 {
            // What is added to the most: the one that stands out.
            let plus = Rect::from_center_size(middle, if lying { vec2(42.0, 32.0) } else { vec2(50.0, FOOT - 5.0) } * unit);
            if p.of_panels {
                painter.rect(plus, p.round(11.0), if held { p.lifted } else { p.raised }, egui::Stroke::new(1.2 * unit, p.on), egui::StrokeKind::Inside);
            } else {
                painter.rect_filled(plus, p.round(9.0), p.on);
            }
            look::mark(painter, which, middle, 18.0 * unit, if p.of_panels { p.on } else { p.over_on });
        } else {
            if held || on && p.of_panels {
                p.button(painter, Rect::from_center_size(middle, part.size() - Vec2::splat(4.0 * unit)), 8.0, if on { p.lifted } else { p.raised });
            }
            let ink = if on { p.on } else if p.of_panels { p.text.lerp_to_gamma(p.quiet, 0.35) } else { p.quiet };
            if lying {
                look::mark(painter, which, middle - vec2(0.0, 7.0 * unit), 20.0 * unit, ink);
                look::write(painter, middle + vec2(0.0, 12.0 * unit), Align2::CENTER_CENTER, look::fitted(painter, name, (look::strong, 10.5 * unit, 8.0 * unit), ink, part.width() - 6.0 * unit));
            } else {
                // (Beside each other, the two of them in the middle.)
                const MARK: f32 = 16.0;
                const APART: f32 = 4.0;
                let word = look::fitted(painter, name, (look::strong, 12.0 * unit, 8.5 * unit), ink, part.width() - (MARK + APART + 9.0) * unit);
                let left = middle.x - ((MARK + APART) * unit + word.size().x) / 2.0;
                look::mark(painter, which, pos2(left + MARK * unit / 2.0, middle.y), MARK * unit, ink);
                look::write(painter, pos2(left + (MARK + APART) * unit, middle.y), Align2::LEFT_CENTER, word);
            }
        }
        if r.clicked() {
            match (k, own[k]) {
                (2, _) => s.phone.bring(Page::Add),
                (_, Some(tab)) => s.window_asks.push(WindowAsk::Show(tab)),
                _ => s.phone.bring(Page::Panels),
            }
        }
    }
}

/// Under the picture: its tools, pushed along where there are more of them than there is
/// room for, and the playing.
pub fn under_the_picture(ui: &mut egui::Ui, s: &mut State) {
    let ground = theme::two(0x18181B, 0x333333);
    ui.spacing_mut().item_spacing.y = 0.0;
    let (tools, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOOLS), Sense::hover());
    ui.painter().rect_filled(tools, 0.0, ground);
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt("phone tools").max_rect(tools.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.set_clip_rect(tools.intersect(ui.clip_rect()));
    small::along(&mut row, "tools along", TOOLS, |ui| crate::toolbar::show(ui, s));
    playing(ui, s, ground);
}

fn playing(ui: &mut egui::Ui, s: &mut State, ground: Color32) {
    let unit = unit(ui.ctx());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), PLAYING * unit), Sense::hover());
    ui.painter().rect_filled(row, 0.0, ground);
    // The time: pulled it runs, touched it is typed.
    let clock = Rect::from_min_size(row.min, vec2(92.0 * unit, row.height()));
    let r = ui.interact(clock, ui.scope_id().with("phone clock"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Time"));
    if r.drag_started() {
        s.phone.pulled = 0.0;
    }
    if r.dragged() {
        s.phone.pulled += r.drag_delta().x / (4.0 * unit);
        let frames = s.phone.pulled.trunc();
        if frames != 0.0 {
            s.phone.pulled -= frames;
            s.step(f64::from(frames));
        }
    }
    if r.clicked() {
        s.go_to_time_dialog();
    }
    // (It stands on the panels themselves, in Light as well.)
    let (ink, time_ink) = (theme::TEXT(), theme::HIGHLIGHT());
    look::figures(ui.painter(), pos2(clock.left() + 12.0 * unit, clock.center().y), Align2::LEFT_CENTER, &time(s.scene.frame, s.scene.fps), look::strong(15.0 * unit), if r.dragged() || r.is_pointer_button_down_on() { ink } else { time_ink });
    // What the viewer shows, and how.
    let view = Rect::from_min_max(pos2(row.right() - 46.0 * unit, row.top()), row.max);
    if look::mark_within(ui, view, Mark::Eye, 23.0 * unit, ink, "View").clicked() {
        s.phone.bring(menus::whole("View").map_or(Page::Menus, |entries| Page::List("View", entries)));
    }
    // (In the middle of the screen where there is room for that, for the thumb of either hand.)
    let between = Rect::from_min_max(pos2(clock.right(), row.top()), pos2(view.left(), row.bottom()));
    let all = between.width() >= 5.0 * 42.0 * unit;
    let each = (between.width() / if all { 5.0 } else { 3.0 }).min(52.0 * unit);
    let half = each * if all { 2.5 } else { 1.5 };
    let middle = row.center().x.clamp(between.left() + half, (between.right() - half).max(between.left() + half));
    let place = |k: f32| Rect::from_center_size(pos2(middle + each * k, row.center().y), vec2(each, row.height()));
    let playing = s.playing.is_some();
    if look::mark_within(ui, place(0.0), if playing { Mark::Pause } else { Mark::Play }, 31.0 * unit, ink, if playing { "Pause" } else { "Play" }).clicked() {
        s.toggle_play();
    }
    for (side, which, name) in [(-1.0, Mark::StepBack, "Back a frame"), (1.0, Mark::StepOn, "On a frame")] {
        if look::mark_within(ui, place(side), which, 22.0 * unit, ink, name).clicked() {
            s.step(f64::from(side));
        }
    }
    if all {
        for (side, which, name) in [(-1.0, Mark::KeyBack, "Keyframe before"), (1.0, Mark::KeyOn, "Keyframe after")] {
            if look::mark_within(ui, place(2.0 * side), which, 21.0 * unit, ink, name).clicked() {
                s.jump(side as i32);
            }
        }
    }
}

/// Minutes, seconds and frames.
fn time(frame: f64, fps: i32) -> String {
    let (frame, fps) = (frame.max(0.0) as i64, i64::from(fps.max(1)));
    let seconds = frame / fps;
    format!("{:02}:{:02}:{:02}", seconds / 60, seconds % 60, frame % fps)
}

// ---- What is chosen from -------------------------------------------------------------

#[derive(Clone, Copy)]
enum Page {
    /// All the menus of a computer, and anything in them looked for by its name.
    Menus,
    Add,
    Panels,
    List(&'static str, &'static [Entry]),
    /// A menu that is filled as it opens.
    Filled(&'static str, fn(&mut egui::Ui, &mut State)),
    /// The effects of one category: its place among them.
    Effects(usize),
}

struct Sheet {
    /// The one that is seen is the last, and those it was reached by.
    pages: Vec<Page>,
    typed: String,
    typing: bool,
    /// All that can be looked for, as it was when the first letter was typed.
    all: Vec<menus::Found>,
    since: Instant,
    /// How far it is pulled down by its head.
    pulled: f32,
}

/// What a touch in it led to.
enum Then {
    Stay,
    Away,
    Deeper(Page),
}

/// What is chosen from, over all else.
pub(super) fn over(ctx: &egui::Context, s: &mut State, room: Room) {
    let Some(mut sheet) = s.phone.sheet.take() else { return };
    let stays = sheet.show(ctx, s, room);
    // (Something chosen in it may have asked for another.)
    if stays && s.phone.sheet.is_none() {
        s.phone.sheet = Some(sheet);
    }
}

impl Sheet {
    /// This pass of it; false once it is done with.
    fn show(&mut self, ctx: &egui::Context, s: &mut State, room: Room) -> bool {
        const COMES: f32 = 0.2;
        let Some(&page) = self.pages.last() else { return false };
        let unit = unit(ctx);
        let p = Paints::of_the_panels();
        let (whole, safe) = (room.whole, room.safe);
        let lying = safe.width() > safe.height();
        let there = (self.since.elapsed().as_secs_f32() / COMES).min(1.0);
        if there < 1.0 {
            ctx.request_repaint();
        }
        let there = 1.0 - (1.0 - there).powi(3);
        // (With a keyboard on the screen all that is over it is needed.)
        let looking = self.typing || !self.typed.is_empty();
        let plate = if lying {
            let wide = (400.0 * unit).min(safe.width() * 0.62) + whole.right() - safe.right();
            Rect::from_min_size(pos2(whole.right() - wide * there + self.pulled, whole.top()), vec2(wide, whole.height()))
        } else {
            let high = if looking { safe.height() - 10.0 * unit } else { safe.height() * 0.68 } + whole.bottom() - safe.bottom();
            Rect::from_min_size(pos2(whole.left(), whole.bottom() - high * there + self.pulled), vec2(whole.width(), high))
        };
        let mut then = Then::Stay;
        egui::Area::new(egui::Id::unique("phone sheet")).order(egui::Order::Foreground).fixed_pos(whole.min).constrain(false).show(ctx, |ui| {
            let (_, behind) = ui.allocate_exact_size(whole.size(), Sense::click_and_drag());
            ui.painter().rect_filled(whole, 0.0, Color32::from_black_alpha((110.0 * there) as u8));
            if behind.clicked() && behind.interact_pointer_pos().is_some_and(|p| !plate.contains(p)) {
                then = Then::Away;
            }
            let round = p.round(18.0 * unit);
            let corners = if lying { CornerRadius { nw: round, sw: round, ne: 0, se: 0 } } else { CornerRadius { nw: round, ne: round, sw: 0, se: 0 } };
            ui.painter().rect(plate, corners, p.card, p.hairline(), egui::StrokeKind::Inside);
            let within = Rect::from_min_max(pos2(plate.left(), plate.top().max(if lying { safe.top() } else { plate.top() })), pos2(plate.right() - if lying { whole.right() - safe.right() } else { 0.0 }, plate.bottom()));
            let mut top = self.head(ui, within, page, lying, &mut then);
            if matches!(page, Page::Menus) {
                top = self.field(ui, within, top, s);
            }
            // (It ends over what the system has at the foot: its buttons are not to lie on a name.)
            let list = Rect::from_min_max(pos2(within.left(), top), pos2(within.right(), within.bottom().min(safe.bottom() + plate.bottom() - whole.bottom())));
            let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(("phone list", self.pages.len())).max_rect(list).layout(egui::Layout::top_down_justified(egui::Align::Min)).closable());
            inner.set_clip_rect(list);
            let foot = 14.0 * unit;
            let shown = egui::ScrollArea::vertical().id_salt(title(page)).auto_shrink(false).show(&mut inner, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let next = if looking && !self.typed.trim().is_empty() { self.found(ui, s) } else { page.show(ui, s) };
                if !matches!(next, Then::Stay) {
                    then = next;
                }
                // (What is found last is not to stay under the keyboard.)
                ui.add_space(foot + if looking { safe.height() * 0.4 } else { 0.0 });
            });
            // What goes on below fades out there, as far as there is more.
            let more = shown.content_size.y - shown.state.clamped_offset().y - shown.inner_rect.height();
            let fade = Rect::from_min_max(pos2(list.left(), list.bottom() - 26.0 * unit), list.max);
            let mut mesh = egui::Mesh::default();
            for (at, ink) in [(fade.left_top(), Color32::TRANSPARENT), (fade.right_top(), Color32::TRANSPARENT), (fade.right_bottom(), p.card), (fade.left_bottom(), p.card)] {
                mesh.colored_vertex(at, ink.gamma_multiply((more / (20.0 * unit)).clamp(0.0, 1.0)));
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().with_clip_rect(plate.shrink(1.0)).add(mesh);
            if inner.should_close() {
                then = Then::Away;
            }
        });
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.pages.pop();
            return !self.pages.is_empty();
        }
        match then {
            Then::Stay => true,
            Then::Away => false,
            Then::Deeper(page) => {
                self.typing = false;
                self.typed.clear();
                self.pages.push(page);
                true
            }
        }
    }

    /// Its name, the way back out of a menu in a menu, and away. By it the sheet is pulled
    /// away too. Where it ends.
    fn head(&mut self, ui: &mut egui::Ui, within: Rect, page: Page, lying: bool, then: &mut Then) -> f32 {
        let unit = unit(ui.ctx());
        let head = Rect::from_min_size(within.min, vec2(within.width(), 50.0 * unit));
        let grip = ui.interact(head, ui.scope_id().with("phone sheet head"), Sense::drag());
        if grip.dragged() {
            let by = grip.drag_delta();
            self.pulled = (self.pulled + if lying { by.x } else { by.y }).max(0.0);
        } else if self.pulled > 0.0 {
            if grip.drag_stopped() && self.pulled > 70.0 * unit {
                *then = Then::Away;
            }
            self.pulled = 0.0;
        }
        let p = Paints::of_the_panels();
        let painter = ui.painter();
        if !lying {
            painter.rect_filled(Rect::from_center_size(pos2(head.center().x, head.top() + 6.0 * unit), vec2(36.0, 4.0) * unit), 2.0 * unit, p.lifted);
        }
        let line = head.top() + 28.0 * unit;
        let deeper = self.pages.len() > 1;
        if deeper && look::mark_within(ui, Rect::from_center_size(pos2(head.left() + 24.0 * unit, line), Vec2::splat(44.0 * unit)), Mark::Back, 22.0 * unit, p.text, "Back").clicked() {
            self.pages.pop();
        }
        if look::mark_within(ui, Rect::from_center_size(pos2(head.right() - 26.0 * unit, line), Vec2::splat(44.0 * unit)), Mark::Close, 19.0 * unit, p.quiet, "Close").clicked() {
            *then = Then::Away;
        }
        let left = head.left() + if deeper { 46.0 } else { 18.0 } * unit;
        look::write(ui.painter(), pos2(left, line), Align2::LEFT_CENTER, look::line(ui.painter(), &title(page), look::heavy(19.0 * unit), p.text, head.right() - 56.0 * unit - left));
        head.bottom()
    }

    /// Where a name is typed that is looked for. Where it ends.
    fn field(&mut self, ui: &mut egui::Ui, within: Rect, top: f32, s: &mut State) -> f32 {
        let unit = unit(ui.ctx());
        let room = Rect::from_min_size(pos2(within.left() + 14.0 * unit, top), vec2(within.width() - 28.0 * unit, 42.0 * unit));
        let p = Paints::of_the_panels();
        p.button(ui.painter(), room, 11.0 * unit, p.raised);
        look::mark(ui.painter(), Mark::Look, pos2(room.left() + 21.0 * unit, room.center().y), 19.0 * unit, p.quiet);
        let words = Rect::from_min_max(room.min + vec2(38.0 * unit, 0.0), room.max);
        let hint = egui::RichText::new("Any command or effect").color(p.quiet).font(look::plain(16.0 * unit));
        let r = ui.put(words, egui::TextEdit::singleline(&mut self.typed).id_salt("phone looked for").hint_text(hint).font(look::plain(16.0 * unit)).text_color(p.text).frame(egui::Frame::NONE).align(Align2::LEFT_CENTER).desired_width(words.width()).min_size(words.size()));
        self.typing = r.has_focus();
        if self.typed.is_empty() {
            self.all.clear();
        } else if self.all.is_empty() {
            self.all = menus::command_list(s);
        }
        room.bottom() + 8.0 * unit
    }

    /// What was typed looked for.
    fn found(&self, ui: &mut egui::Ui, s: &mut State) -> Then {
        let mut then = Then::Stay;
        let places = menus::find_commands(&self.all, &self.typed, &menus::recent_commands());
        for &k in places.iter().take(50) {
            let one = &self.all[k];
            if row(ui, &one.name, &one.at, Kind { enabled: one.enabled, ticked: one.checked, ..Kind::PLAIN }).clicked() {
                menus::run_command(s, one);
                then = Then::Away;
            }
        }
        if places.is_empty() {
            quiet(ui, "Nothing is called that.");
        }
        then
    }
}

fn title(page: Page) -> String {
    match page {
        Page::Menus => "Menu".into(),
        Page::Add => "Add".into(),
        Page::Panels => "Panels".into(),
        Page::List(name, _) | Page::Filled(name, _) => name.trim_end_matches('\u{2026}').into(),
        Page::Effects(k) => crate::effects::browser_categories().get(k).map_or_else(String::new, |c| c.0.clone()),
    }
}

impl Page {
    fn show(self, ui: &mut egui::Ui, s: &mut State) -> Then {
        match self {
            Page::Menus => {
                let mut then = Then::Stay;
                for (name, entries) in menus::MENUS {
                    if row(ui, name, "", Kind::DEEPER).clicked() {
                        then = Then::Deeper(Page::List(name, entries));
                    }
                }
                then
            }
            Page::Add => add(ui, s),
            Page::Panels => every_panel(ui, s),
            Page::List(name, entries) => list(ui, s, name, entries),
            Page::Filled(_, fill) => filled(ui, s, fill),
            Page::Effects(k) => {
                let mut then = Then::Stay;
                let chosen = s.chosen.is_some_and(|i| i < s.scene.layers.len());
                if !chosen {
                    quiet(ui, "Choose a layer first: the effect is put on it.");
                }
                let categories = crate::effects::browser_categories();
                for (label, id) in categories.get(k).map_or(&[][..], |c| &c.1) {
                    if row(ui, label, "", Kind { enabled: chosen, ..Kind::PLAIN }).clicked() {
                        crate::effects::put_from_list(s, id);
                        s.window_asks.push(WindowAsk::Show(Tab::Controls));
                        then = Then::Away;
                    }
                }
                then
            }
        }
    }
}

/// A menu's own entries. (Of `Effect` the categories, whose popups would open beside it on a
/// computer.)
fn list(ui: &mut egui::Ui, s: &mut State, of: &str, entries: &'static [Entry]) -> Then {
    let mut then = Then::Stay;
    let gutter = entries.iter().any(|e| matches!(e, Entry::Tick(..)));
    // (On the page that is called "Add" already.)
    let said = |name: &'static str| if of == "New" { name.strip_prefix("Add ").unwrap_or(name) } else { name };
    for entry in entries {
        let plain = Kind { gutter, ..Kind::PLAIN };
        match *entry {
            // (A phone's programs are not left by a command.)
            Entry::Run("Exit", ..) => {}
            Entry::Run(name, _, run) => {
                if row(ui, said(name), "", plain).clicked() {
                    run(s);
                    then = Then::Away;
                }
            }
            Entry::When(name, _, on, run) => {
                if row(ui, name, "", Kind { enabled: on(s), ..plain }).clicked() {
                    run(s);
                    then = Then::Away;
                }
            }
            Entry::Tick(name, _, on, run) => {
                if row(ui, name, "", Kind { ticked: on(s), ..plain }).clicked() {
                    run(s);
                    then = Then::Away;
                }
            }
            Entry::Line => rule(ui),
            Entry::Menu(name, inner) => {
                if row(ui, said(name), "", Kind { gutter, ..Kind::DEEPER }).clicked() {
                    then = Then::Deeper(Page::List(name, inner));
                }
            }
            Entry::Filled("", _) if of == "Effect" => {
                for (k, (name, effects)) in crate::effects::browser_categories().iter().enumerate() {
                    if !effects.is_empty() && row(ui, name, "", Kind { gutter, ..Kind::DEEPER }).clicked() {
                        then = Then::Deeper(Page::Effects(k));
                    }
                }
            }
            Entry::Filled("", fill) => {
                if let Then::Away = filled(ui, s, fill) {
                    then = Then::Away;
                }
            }
            Entry::Filled(name, fill) => {
                if row(ui, said(name), "", Kind { gutter, ..Kind::DEEPER }).clicked() {
                    then = Then::Deeper(if name == "Panels" { Page::Panels } else { Page::Filled(name, fill) });
                }
            }
        }
    }
    then
}

/// A menu that draws itself, as large as the rows are. Like a menu it is gone after a touch.
fn filled(ui: &mut egui::Ui, s: &mut State, fill: fn(&mut egui::Ui, &mut State)) -> Then {
    let unit = unit(ui.ctx());
    let p = Paints::of_the_panels();
    let drawn = ui.scope(|ui| {
        let style = ui.style_mut();
        for font in style.text_styles.values_mut() {
            *font = look::plain(16.0 * unit);
        }
        style.spacing.button_padding = vec2(18.0, 12.0) * unit;
        style.spacing.interact_size.y = ROW * unit;
        style.wrap_mode = Some(egui::TextWrapMode::Truncate);
        let widgets = &mut style.visuals.widgets;
        for (state, ground) in [(&mut widgets.inactive, Color32::TRANSPARENT), (&mut widgets.hovered, Color32::TRANSPARENT), (&mut widgets.active, p.raised), (&mut widgets.open, p.raised)] {
            (state.bg_fill, state.weak_bg_fill) = (ground, ground);
            state.bg_stroke = egui::Stroke::NONE;
            state.fg_stroke.color = p.text;
            state.corner_radius = CornerRadius::ZERO;
            state.expansion = 0.0;
        }
        widgets.noninteractive.fg_stroke.color = p.quiet;
        widgets.noninteractive.bg_stroke = p.hairline();
        fill(ui, s);
    });
    let room = drawn.response.rect.intersect(ui.clip_rect());
    let touched = ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| room.contains(p)));
    if touched && !egui::Popup::is_any_open(ui.ctx()) { Then::Away } else { Then::Stay }
}

/// What a project grows by.
fn add(ui: &mut egui::Ui, s: &mut State) -> Then {
    if row(ui, "Picture, video or sound\u{2026}", "", Kind::PLAIN).clicked() {
        s.import_dialog();
        return Then::Away;
    }
    if row(ui, "Effect or preset", "", Kind::PLAIN).clicked() {
        crate::drawers::bring(s, "effects");
        return Then::Away;
    }
    rule(ui);
    menus::inside("Layer", "New").map_or(Then::Stay, |entries| list(ui, s, "New", entries))
}

/// Every panel there is, two beside each other.
fn every_panel(ui: &mut egui::Ui, s: &mut State) -> Then {
    let unit = unit(ui.ctx());
    let p = Paints::of_the_panels();
    let mut then = Then::Stay;
    let drawer = |id: &str| crate::drawers::index(id).map(|k| Tab::Drawer(k as u8));
    let first = [Some(Tab::Timeline), Some(Tab::Controls), drawer("properties"), drawer("effects"), drawer("character"), drawer("align"), Some(Tab::Project), drawer("preview_ctrl"), drawer("audio"), drawer("info"), drawer("tracker"), drawer("sway")];
    // (A script's too, once it was opened.)
    let all: Vec<Tab> = first.into_iter().flatten().chain(s.open_tabs.iter().copied().filter(|t| matches!(t, Tab::Script(_)))).chain([Tab::Console]).collect();
    const GAP: f32 = 8.0;
    let (wide, high) = (ui.available_width(), 50.0 * unit);
    let each = (wide - (2.0 * 14.0 + GAP) * unit) / 2.0;
    let (room, _) = ui.allocate_exact_size(vec2(wide, all.len().div_ceil(2) as f32 * (high + GAP * unit)), Sense::hover());
    for (k, &tab) in all.iter().enumerate() {
        let at = room.min + vec2(14.0 * unit + (each + GAP * unit) * (k % 2) as f32, (high + GAP * unit) * (k / 2) as f32);
        let part = Rect::from_min_size(at, vec2(each, high));
        let name = if tab == Tab::Drawer(crate::drawers::index("preview_ctrl").unwrap_or(usize::MAX) as u8) { "Preview Controls".into() } else { crate::app::plain_name(s, tab) };
        let r = look::touched(ui, part, ("every panel", k), &name);
        let on = s.phone.open == Some(tab);
        p.button(ui.painter(), part, 11.0 * unit, if r.is_pointer_button_down_on() { p.lifted } else { p.raised });
        if on {
            ui.painter().rect_stroke(part, p.round(11.0 * unit), egui::Stroke::new(1.6 * unit, p.on), egui::StrokeKind::Inside);
        }
        look::write(ui.painter(), part.center(), Align2::CENTER_CENTER, look::fitted(ui.painter(), &name, (look::strong, 15.0 * unit, 11.0 * unit), if on { p.on } else { p.text }, part.width() - 14.0 * unit));
        if r.clicked() {
            if tab == Tab::Console { s.scripts.open_console() } else { s.window_asks.push(WindowAsk::Show(tab)) }
            then = Then::Away;
        }
    }
    then
}

/// How a row is.
#[derive(Clone, Copy)]
struct Kind {
    /// There is room for a tick before every name of its list.
    gutter: bool,
    ticked: bool,
    enabled: bool,
    /// It opens another list.
    deeper: bool,
}

impl Kind {
    const PLAIN: Kind = Kind { gutter: false, ticked: false, enabled: true, deeper: false };
    const DEEPER: Kind = Kind { deeper: true, ..Kind::PLAIN };
}

/// One of a list: its name, and quieter at the right where it is from.
fn row(ui: &mut egui::Ui, name: &str, from: &str, kind: Kind) -> Response {
    let unit = unit(ui.ctx());
    let (room, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * unit), if kind.enabled { Sense::click() } else { Sense::hover() });
    if !ui.is_rect_visible(room) {
        return r;
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, kind.enabled, kind.ticked, name));
    let p = Paints::of_the_panels();
    let painter = ui.painter();
    if r.is_pointer_button_down_on() {
        painter.rect_filled(room, 0.0, p.raised);
    }
    let ink = if kind.enabled { p.text } else { p.quiet.gamma_multiply(0.6) };
    let left = room.left() + if kind.gutter { 44.0 } else { 18.0 } * unit;
    let mut right = room.right() - 18.0 * unit;
    if kind.ticked {
        let at = if kind.gutter { pos2(room.left() + 25.0 * unit, room.center().y) } else { right -= 24.0 * unit; pos2(room.right() - 26.0 * unit, room.center().y) };
        look::mark(painter, Mark::Done, at, 19.0 * unit, p.on);
    }
    if kind.deeper {
        look::mark(painter, Mark::Deeper, pos2(room.right() - 24.0 * unit, room.center().y), 17.0 * unit, p.quiet);
        right -= 20.0 * unit;
    }
    // (Its last menu is where it is found: the ones that is in are long.)
    let from = from.rsplit(" \u{203A} ").next().unwrap_or(from);
    let text = look::line(painter, name, look::plain(16.0 * unit), ink, right - left);
    if !from.is_empty() {
        let most = (right - left - text.size().x - 14.0 * unit).max(0.0);
        if most > 30.0 * unit {
            look::write(painter, pos2(right, room.center().y), Align2::RIGHT_CENTER, look::line(painter, from, look::plain(12.0 * unit), p.quiet, most));
        }
    }
    look::write(painter, pos2(left, room.center().y), Align2::LEFT_CENTER, text);
    r
}

fn rule(ui: &mut egui::Ui) {
    let unit = unit(ui.ctx());
    let (room, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0 * unit), Sense::hover());
    ui.painter().hline(room.left() + 18.0 * unit..=room.right() - 18.0 * unit, room.center().y, Paints::of_the_panels().hairline());
}

fn quiet(ui: &mut egui::Ui, what: &str) {
    let unit = unit(ui.ctx());
    let text = look::lines(ui.painter(), what, look::plain(14.5 * unit), Paints::of_the_panels().quiet, ui.available_width() - 36.0 * unit);
    let (room, _) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y + 22.0 * unit), Sense::hover());
    look::write(ui.painter(), pos2(room.left() + 18.0 * unit, room.center().y), Align2::LEFT_CENTER, text);
}

// ---- What the program says -----------------------------------------------------------

/// How long what the program says of itself stays: it is in a line of its own on a computer.
pub const SAID: Duration = Duration::from_millis(2600);

/// Where that is written: over the bar at the foot, or in the picture's part of a phone on its
/// side.
pub(super) fn said_at(room: Room, unit: f32) -> Pos2 {
    let safe = room.safe;
    if safe.width() > safe.height() { pos2(safe.center().x, safe.bottom() - 34.0 * unit) } else { pos2(safe.center().x, safe.bottom() - (FOOT + 34.0) * unit) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_read_in_frames() {
        assert_eq!([time(0.0, 30), time(29.0, 30), time(30.0, 30), time(3725.0, 60), time(5.0, 0)], ["00:00:00", "00:00:29", "00:01:00", "01:02:05", "00:05:00"]);
    }

    /// The bars are low, and a finger that comes down a little beside one is still its own;
    /// what is pulled along there is the panel's under it. They wear what the panels do.
    #[test]
    fn a_finger_beside_a_bar_is_the_bars() {
        use crate::params::testing::{button, moved};
        let _look = crate::theme::wear(crate::theme::Look::Classic);
        assert!(HEADER <= 22.0 && FOOT <= 27.0, "half of the 44 and 54 they were");
        let whole = Rect::from_min_size(egui::Pos2::ZERO, vec2(412.0, 915.0));
        let mut s = State::for_tests();
        s.small = true;
        s.phone.open = Some(Tab::Timeline);
        let mut mouse = super::super::mouse::Mouse::new();
        let ctx = egui::Context::default();
        let (mut left, mut pulled) = (false, 0.0);
        let mut pass = |s: &mut State, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(whole), events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                // The panels, as something that is pulled along.
                pulled += ui.interact(whole, egui::Id::unique("panels"), egui::Sense::click_and_drag()).drag_delta().length();
                left |= bars(ui.ctx(), s, Room { whole, safe: whole }, "Nama", &mut mouse);
            });
            out.textures_delta.clear();
        };
        pass(&mut s, Vec::new());
        let mut press = |s: &mut State, x: f32, y: f32, on: f32| {
            pass(s, vec![moved(x, y), button(x, y, true)]);
            for k in 1..=4 {
                pass(s, vec![moved(x + on * k as f32 / 4.0, y)]);
            }
            pass(s, vec![button(x + on, y, false)]);
            pass(s, Vec::new());
        };
        let (under, over) = (HEADER + BESIDE - 2.0, whole.bottom() - FOOT - BESIDE + 2.0);
        // Effects, the second of the five; the menus, the last at the head; and the way back.
        press(&mut s, 130.0, over, 0.0);
        assert!(s.window_asks.iter().any(|a| matches!(a, WindowAsk::Show(Tab::Controls))));
        press(&mut s, 390.0, under, 0.0);
        assert!(s.phone.sheet.as_ref().is_some_and(|sheet| matches!(sheet.pages[..], [Page::Menus])));
        press(&mut s, 60.0, over, 80.0);
        press(&mut s, 30.0, under, 0.0);
        assert!(left && pulled > 60.0, "{left} {pulled}");
    }

    /// At the foot the settings of what is chosen: a text's letters, else its properties.
    #[test]
    fn a_texts_letters_are_at_the_foot() {
        use crate::params::testing::{button, moved};
        for (kind, panel) in [("text", "character"), ("rect", "properties")] {
            let mut s = State::for_tests();
            s.small = true;
            s.chosen = wavy_core::edit::add_layer(&mut s.scene, kind, &wavy_core::project::Wtf8::new());
            assert!(s.chosen.is_some());
            let ctx = egui::Context::default();
            let mut pass = |s: &mut State, events: Vec<egui::Event>| {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 60.0))), events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| panels(ui, s, ui.max_rect(), ui.max_rect(), false));
                out.textures_delta.clear();
            };
            pass(&mut s, Vec::new());
            // The fourth of five.
            pass(&mut s, vec![moved(280.0, 30.0)]);
            pass(&mut s, vec![button(280.0, 30.0, true)]);
            pass(&mut s, vec![button(280.0, 30.0, false)]);
            let asked: Vec<Tab> = s.window_asks.iter().filter_map(|a| if let WindowAsk::Show(tab) = a { Some(*tab) } else { None }).collect();
            assert_eq!(asked, [Tab::Drawer(crate::drawers::index(panel).expect("a panel") as u8)], "{kind}");
        }
    }
}
