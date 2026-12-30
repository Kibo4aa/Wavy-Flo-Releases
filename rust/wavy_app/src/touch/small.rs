//! The panels on a screen as small as a phone's. As they lie on a computer, four beside and
//! over each other, each would have a strip of it that holds nothing: here the picture lies
//! over all else, or beside it where the phone lies on its side, and of all else one panel
//! is there at a time (phone.rs changes them). It is an arrangement of its own: the one the
//! person made stays as it was for where there is room again (an iPad's window made
//! larger), and is the one that is kept.
//!
//! What is in the panels is larger there, all of it alike ([`LARGER`]), and what is touched
//! in rows is higher ([`pick`]).

use std::cell::Cell;

use eframe::egui::{self, Pos2, Rect, Response, Sense, Vec2};
use egui_dock::{DockState, Node, NodeIndex};

use crate::app::Tab;

/// The least a screen has across, and down, for the panels as on a computer. (The largest
/// phone has 440 by 956, the smallest iPad 744 by 1133, and half of that one 372.)
const ACROSS: f32 = 600.0;
const DOWN: f32 = 500.0;

/// Whether that is a small one: then whether it lies on its side.
pub fn lying(room: Vec2) -> Option<bool> {
    (room.x < ACROSS || room.y < DOWN).then_some(room.x > room.y)
}

/// How much larger than a computer's all in the panels is on it: letters of 11 points are
/// as large as a phone writes its smallest, and a row of 20 is one a finger finds.
pub const LARGER: f32 = 1.2;

thread_local! {
    static SMALL: Cell<bool> = const { Cell::new(false) };
    static ENLARGED: Cell<f32> = const { Cell::new(1.0) };
    static DIALOG: Cell<Vec2> = const { Cell::new(Vec2::ZERO) };
    static PUSHED: Cell<Option<f32>> = const { Cell::new(None) };
}

/// How high the entries of a menu are there, and what is touched in a dialog.
pub const ENTRY: f32 = 30.0;
pub const FIELD: f32 = 24.0;

/// A dialog so large is up in this pass.
pub fn dialog(size: Vec2) {
    DIALOG.set(DIALOG.get().max(size));
}

/// The largest of them, asked once a pass.
pub(super) fn dialogs() -> Vec2 {
    DIALOG.replace(Vec2::ZERO)
}

/// How much smaller all is to be drawn for a dialog of `size` to be seen whole on a screen
/// that has `room` for it, both as they are at `by`: no smaller than can be read, and no
/// larger again while there is one.
pub(super) fn fitting(size: Vec2, room: Vec2, by: f32) -> f32 {
    const LEAST: f32 = 0.55;
    if size.x <= 0.0 {
        return 1.0;
    }
    let share = (room.x / size.x).min(room.y / size.y);
    if share >= 1.0 { by } else { (by * share).max(LEAST.min(by)) }
}

/// The menu of what a finger is held on (or the second button is pressed on): on a phone one
/// that is longer than its screen is high is pushed along.
pub trait Held {
    fn held_menu(&self, add: impl FnOnce(&mut egui::Ui)) -> Option<egui::InnerResponse<()>>;
}

impl Held for egui::Response {
    fn held_menu(&self, add: impl FnOnce(&mut egui::Ui)) -> Option<egui::InnerResponse<()>> {
        self.context_menu(|ui| pushed(ui, add))
    }
}

/// What is in a menu that may be longer than a phone's screen is high: pushed along there.
pub fn pushed(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    if now() {
        crate::menus::menu_scroll(ui).show(ui, add);
    } else {
        add(ui);
    }
}

/// `rect` as a finger finds it: on a phone at least so large each way, about its middle.
pub fn reach(rect: Rect) -> Rect {
    const LEAST: f32 = 28.0;
    if now() { rect.expand2(Vec2::new((LEAST - rect.width()).max(0.0), (LEAST - rect.height()).max(0.0)) / 2.0) } else { rect }
}

/// What is told of a small mark in the layout, `r`: on a phone touched [`reach`]ing about it.
pub fn reached(ui: &egui::Ui, r: Response, sense: Sense) -> Response {
    if now() { ui.interact(reach(r.rect), r.id.with("reach"), sense) } else { r }
}

/// A line of text in a box that is higher on a phone: its letters stay in the middle.
pub fn level(line: egui::TextEdit<'_>) -> egui::TextEdit<'_> {
    if now() { line.align(egui::Align2::LEFT_CENTER) } else { line }
}

/// What is in a field that is written in from now on is chosen whole on a phone: a name is
/// typed anew there, not deleted letter by letter first.
pub fn whole(ui: &egui::Ui, field: &Response, text: &str) {
    if now() && field.gained_focus() {
        if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), field.id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(text)));
            state.store(ui.ctx(), field.id);
        }
    }
}

/// Where a finger goes that came down on what is moved from side to side (a number, a
/// slider) in a panel that is pushed up and down: how it begins tells which it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// It has not gone anywhere yet.
    Still,
    Across,
    /// Up or down: it pushes the panel.
    Along,
}

#[derive(Clone, Copy)]
struct Went {
    way: Way,
    from: Pos2,
    fast: f32,
}

/// The way of the finger on `id` (`held`: it is down there), and from where what it goes
/// counts: none of a mouse's, nor where there is more room than a phone has. A panel that
/// is pushed is so from here, and goes on for a while after the finger.
pub fn way(ui: &egui::Ui, id: egui::Id, held: bool) -> Option<(Way, Pos2)> {
    const SLOP: f32 = 6.0;
    if !now() {
        return None;
    }
    let id = id.with("a finger's way");
    let was: Option<Went> = ui.data(|d| d.get_temp(id));
    if held && ui.input(egui::InputState::any_touches) {
        let (origin, at, by, fast) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.pointer.delta().y, i.pointer.velocity().y));
        let at = at?;
        let mut w = was.unwrap_or(Went { way: Way::Still, from: origin.unwrap_or(at), fast: 0.0 });
        let gone = at - w.from;
        if w.way == Way::Still && gone.length() > SLOP {
            w = Went { way: if gone.y.abs() > gone.x.abs() { Way::Along } else { Way::Across }, from: at, fast: 0.0 };
        } else if w.way == Way::Along {
            push(ui, by);
            w.fast = fast;
        }
        ui.data_mut(|d| d.insert_temp(id, w));
        return Some((w.way, w.from));
    }
    let mut w = was?;
    let (down, dt) = ui.input(|i| (i.pointer.any_down(), i.stable_dt.min(0.05)));
    if w.way != Way::Along || down || w.fast.abs() < 12.0 {
        ui.data_mut(|d| d.remove::<Went>(id));
        return None;
    }
    push(ui, w.fast * dt);
    w.fast *= (-4.0 * dt).exp();
    ui.data_mut(|d| d.insert_temp(id, w));
    ui.ctx().request_repaint();
    None
}

/// The panel `ui` is in pushed along, down by `by`.
fn push(ui: &egui::Ui, by: f32) {
    match PUSHED.get() {
        Some(so_far) => PUSHED.set(Some(so_far + by)),
        None => ui.scroll_with_delta_animation(Vec2::new(0.0, by), egui::style::ScrollAnimation::none()),
    }
}

/// From here on what is pushed is told to [`pushed_so_far`]: the panel moves its rows itself.
pub fn pushes_are_mine() {
    PUSHED.set(Some(0.0));
}

pub fn pushed_so_far() -> f32 {
    PUSHED.take().unwrap_or(0.0)
}

/// How much larger than the person chose (Window > UI Scaling) all is drawn in this pass.
pub fn enlarged() -> f32 {
    ENLARGED.get()
}

pub(super) fn set_enlarged(by: f32) {
    ENLARGED.set(by);
}

/// Whether the panels are on such a screen in this pass.
pub fn now() -> bool {
    SMALL.get()
}

pub fn set(small: bool) {
    SMALL.set(small);
}

/// While it is there the panels are on a phone, for a test of what is drawn there.
#[cfg(test)]
pub struct Phone(());

#[cfg(test)]
impl Phone {
    pub fn new() -> Phone {
        set(true);
        Phone(())
    }
}

#[cfg(test)]
impl Drop for Phone {
    fn drop(&mut self) {
        set(false);
    }
}

/// `small` on such a screen, and on all others what they always had.
pub fn pick<T>(small: T, others: T) -> T {
    if now() { small } else { others }
}

/// What there is beside the picture, what is worked in most first: every drawer a panel of
/// its own, for the stack they are in on a computer is as long as three phones.
fn rest() -> Vec<Tab> {
    let drawers = (0..crate::drawers::count()).map(|k| Tab::Drawer(k as u8));
    [Tab::Timeline, Tab::Controls].into_iter().chain(drawers).chain([Tab::Project]).collect()
}

/// The panels on it; `from`: as they lay there before it was turned, for the tab that was
/// open to stay so.
pub fn panels(lying: bool, from: Option<&DockState<Tab>>) -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::Preview]);
    let tree = dock.main_surface_mut();
    let [preview, others] = if lying { tree.split_right(NodeIndex::root(), 0.5, rest()) } else { tree.split_below(NodeIndex::root(), 0.4, rest()) };
    tree[preview].set_tab_bar_hidden(true);
    // (What changes them is the bar at the foot.)
    tree[others].set_tab_bar_hidden(true);
    let open = from.and_then(|from| from.iter_leaves().find_map(|(_, leaf)| leaf.tabs().get(leaf.active.0).copied().filter(|t| *t != Tab::Preview)));
    if let Some(at) = open.and_then(|tab| dock.find_tab(&tab)) {
        let _ = dock.set_active_tab(at);
    }
    dock
}

/// The panel that is open beside the picture.
pub fn open(dock: &DockState<Tab>) -> Option<Tab> {
    dock.iter_leaves().find_map(|(_, leaf)| leaf.tabs().get(leaf.active.0).copied().filter(|t| *t != Tab::Preview))
}

/// `tab` brought up beside the picture: put among the others where it is not yet.
pub fn bring(dock: &mut DockState<Tab>, tab: Tab) {
    if dock.find_tab(&tab).is_none() {
        let tree = dock.main_surface_mut();
        let others = tree.iter().position(|node| matches!(node, Node::Leaf(leaf) if !leaf.tabs().contains(&Tab::Preview)));
        if let Some(leaf) = others.and_then(|at| tree.leaf_mut(NodeIndex(at)).ok()) {
            leaf.append_tab(tab);
        } else {
            // (Every one of them was closed.)
            let parts = if tree.is_empty() { [NodeIndex::root(); 2] } else { tree.split_below(NodeIndex::root(), 0.4, vec![tab]) };
            parts.into_iter().for_each(|n| tree[n].set_tab_bar_hidden(true));
        }
    }
    if let Some(at) = dock.find_tab(&tab) {
        let _ = dock.set_active_tab(at);
    }
}

/// How much of the room the picture has, across or down.
pub fn share(dock: &mut DockState<Tab>) -> Option<&mut f32> {
    match dock.main_surface_mut().iter_mut().next() {
        Some(Node::Vertical(split) | Node::Horizontal(split)) => Some(&mut split.fraction),
        _ => None,
    }
}

/// The line between the picture and the panel: broad enough for a finger to pull it.
pub fn line_between(style: &mut egui_dock::Style) {
    let line = &mut style.separator;
    (line.width, line.extra_interact_width) = (9.0, 14.0);
    let p = super::look::Paints::of_the_panels();
    line.color_idle = p.gap;
    (line.color_hovered, line.color_dragged) = (p.gap, p.card);
}

/// What says so, in the middle of it.
pub fn grip(ui: &egui::Ui, dock: &DockState<Tab>) {
    let tree = dock.main_surface();
    let rect = |at: NodeIndex| (at.0 < tree.len()).then(|| tree[at].rect()).flatten();
    let (Some(one), Some(other)) = (rect(NodeIndex::root().left()), rect(NodeIndex::root().right())) else { return };
    let across = other.top() >= one.bottom();
    let middle = if across { egui::pos2(one.center().x, (one.bottom() + other.top()) / 2.0) } else { egui::pos2((one.right() + other.left()) / 2.0, one.center().y) };
    let size = if across { Vec2::new(34.0, 3.5) } else { Vec2::new(3.5, 34.0) };
    ui.painter().rect_filled(egui::Rect::from_center_size(middle, size), 1.75, super::look::Paints::of_the_panels().lifted);
}

/// A bar `high` that may be longer than the screen is wide: then pushed along by the finger.
pub fn along(ui: &mut egui::Ui, id: &str, high: f32, what: impl FnOnce(&mut egui::Ui)) {
    use egui::scroll_area::{ScrollBarVisibility, ScrollSource};
    egui::ScrollArea::horizontal().id_salt(id).scroll_source(ScrollSource::ALL).scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        // (A bar takes all the width there is, and in here there is no end of it.)
        ui.allocate_ui_with_layout(Vec2::new(ui.clip_rect().width(), high), egui::Layout::left_to_right(egui::Align::Center), what);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dialog larger than the screen is drawn as small as it takes, no smaller than can be
    /// read, and stays so while it is there; one that takes the room there is does not go on
    /// becoming smaller.
    #[test]
    fn a_dialog_is_seen_whole() {
        let screen = Vec2::new(343.0, 700.0);
        assert_eq!(fitting(Vec2::ZERO, screen, 0.7), 1.0, "none is up");
        assert_eq!(fitting(Vec2::new(300.0, 400.0), screen, 1.0), 1.0);
        let by = fitting(Vec2::new(420.0, 500.0), screen, 1.0);
        assert!((by - 343.0 / 420.0).abs() < 1e-5);
        assert_eq!(fitting(Vec2::new(420.0, 500.0), screen / by, by), by, "as it is now it fits");
        assert_eq!(fitting(screen / by, screen / by, by), by);
        assert_eq!(fitting(Vec2::new(1400.0, 500.0), screen, 1.0), 0.55);
        assert_eq!(fitting(Vec2::new(1400.0, 500.0), screen / 0.55, 0.55), 0.55);
    }

    /// Phones and halves of tablets are small, tablets and computers are not.
    #[test]
    fn a_phone_is_small_and_a_tablet_is_not() {
        let of = |x: f32, y: f32| lying(Vec2::new(x, y));
        assert_eq!([of(390.0, 844.0), of(440.0, 956.0), of(360.0, 640.0), of(372.0, 1133.0)], [Some(false); 4]);
        assert_eq!([of(844.0, 390.0), of(956.0, 440.0), of(640.0, 360.0)], [Some(true); 3]);
        assert_eq!([of(744.0, 1133.0), of(1133.0, 744.0), of(800.0, 1280.0), of(1420.0, 860.0), of(960.0, 600.0)], [None; 5]);
    }

    /// All that is there on a computer is there too, each once, and turned the tab stays
    /// open that was.
    #[test]
    fn turned_it_shows_what_it_showed() {
        let mut dock = panels(false, None);
        let all = |dock: &DockState<Tab>| dock.iter_all_tabs().map(|(_, t)| *t).collect::<Vec<_>>();
        // (The stack of drawers is there as its drawers.)
        for (_, tab) in crate::app::standard_panels().iter_all_tabs().filter(|(_, t)| **t != Tab::Panels) {
            assert_eq!(all(&dock).iter().filter(|t| *t == tab).count(), 1);
        }
        assert_eq!(all(&dock).iter().filter(|t| matches!(t, Tab::Drawer(_))).count(), crate::drawers::count());
        assert_eq!(open(&dock), Some(Tab::Timeline));
        bring(&mut dock, Tab::Project);
        let turned = panels(true, Some(&dock));
        assert_eq!(all(&turned), all(&dock));
        assert_eq!(open(&turned), Some(Tab::Project));
    }

    /// One that is not there yet comes among the others, also where all of them were closed,
    /// and the picture stays where it is.
    #[test]
    fn a_panel_brought_up_lies_beside_the_picture() {
        let mut dock = panels(false, None);
        bring(&mut dock, Tab::Console);
        assert_eq!((open(&dock), dock.iter_leaves().count()), (Some(Tab::Console), 2));
        bring(&mut dock, Tab::Timeline);
        assert_eq!(open(&dock), Some(Tab::Timeline));
        *share(&mut dock).expect("two of them") = 0.25;
        let others: Vec<Tab> = dock.iter_all_tabs().map(|(_, t)| *t).filter(|t| *t != Tab::Preview).collect();
        for tab in others {
            let at = dock.find_tab(&tab).expect("there");
            dock.remove_tab(at);
        }
        assert_eq!(open(&dock), None);
        bring(&mut dock, Tab::Project);
        assert_eq!((open(&dock), dock.iter_leaves().count()), (Some(Tab::Project), 2));
        assert!(dock.iter_leaves().all(|(_, leaf)| leaf.tab_bar_hidden), "no strip of tabs on a phone");
    }
}
