//! A panel carried to another place by its title, as in After Effects: any tab
//! of the docks, the Timeline's and the Panels' own strips, and each drawer of
//! the Panels by its header. Let go
//!
//! * on a panel's title or its middle, it is one more tab there,
//! * at a panel's edge, it takes half of it on that side,
//! * at the window's own edge, a column or a row all along it,
//! * on the Panels (a drawer), it is in the stack, where the line shows,
//! * with Ctrl held, or outside the panels, it floats in a window of its own.
//!
//! Where it would go is marked while it is carried; Escape leaves it where it
//! was. The docks' own dragging is off: this is the one way for every panel,
//! so a new panel only needs `start` where it is taken hold of.

use eframe::egui::{self, Align2, Color32, Context, CornerRadius, FontId, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Response, Stroke, StrokeKind, Vec2};
use egui_dock::{DockState, Node, NodeIndex, Split, SurfaceIndex, Tree};

use crate::app::{plain_name, title_height, State, Tab};
use crate::drawers::Drawers;
use crate::theme;

/// How far the pointer goes before a press on a title carries the panel.
const DECIDED: f32 = 6.0;
/// What of the window a panel let go at its edge takes.
const COLUMN: f32 = 0.24;
const ROW: f32 = 0.32;

/// A panel on its way.
#[derive(Clone, Debug)]
pub struct Carry {
    pub what: Tab,
    from: Pos2,
    at: Pos2,
}

/// What carrying needs to know of the panels, noted as they are drawn.
#[derive(Default)]
pub struct Carrying {
    pub now: Option<Carry>,
    /// Where each dock tab was drawn this frame.
    pub tabs: Vec<(Tab, Rect)>,
    /// The panels in windows of their own.
    pub floating: Vec<Tab>,
    /// Where the window of each panel that floats, or did, was last, its frame
    /// with it. (egui_dock does not say.)
    pub windows: Vec<(Tab, Rect)>,
}

/// Where a panel can go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Among the tabs `with` is one of, the `at`th (itself not counted).
    Tab { with: Tab, at: usize },
    /// On that side of the panel `with` is in.
    Side { with: Tab, side: Split },
    /// All along that side of the window.
    Edge(Split),
    /// In the Panels' stack, over that drawer; under them all.
    Stack(Option<usize>),
    Float(Rect),
}

/// `what` taken hold of by its title, if that was just done.
pub fn start(s: &mut State, what: Tab, title: &Response) {
    if title.drag_started_by(egui::PointerButton::Primary) {
        let from = title.ctx.input(|i| i.pointer.press_origin().or(i.pointer.latest_pos())).unwrap_or(title.rect.center());
        s.carry.now = Some(Carry { what, from, at: from });
    }
}

/// Escape while a panel is carried: it stays where it was, and the key goes
/// no further. To be asked before the shortcuts.
pub fn keys(ctx: &Context, s: &mut State) {
    if s.carry.now.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        s.carry.now = None;
    }
}

/// The panel carried, followed: where it would go marked, and put there as it
/// is let go. `area` is where the docks are.
pub fn frame(ctx: &Context, s: &mut State, dock: &mut DockState<Tab>, area: Rect) {
    s.carry.floating = dock.iter_all_tabs().filter(|(path, _)| !path.surface.is_main()).map(|(_, t)| *t).collect();
    note_windows(ctx, dock, &mut s.carry.windows);
    let Some(mut carry) = s.carry.now.take() else { return };
    let (at, released, down, float) = ctx.input(|i| (i.pointer.interact_pos().or(i.pointer.latest_pos()), i.pointer.primary_released(), i.pointer.primary_down(), i.modifiers.ctrl));
    carry.at = at.unwrap_or(carry.at);
    if !down && !released {
        return;
    }
    if carry.at.distance(carry.from) < DECIDED {
        if !released {
            s.carry.now = Some(carry);
        }
        return;
    }
    let size = size_of(s, dock, carry.what, area);
    let ground = Ground { dock, tabs: &s.carry.tabs, heads: s.drawers.heads(), area };
    let aim = ground.aim(carry.what, surface_at(ctx, dock, carry.at), carry.at, size, float);
    if released {
        if let Some(aim) = aim {
            put(dock, &mut s.drawers, carry.what, aim.place);
            s.front_tab = if matches!(aim.place, Place::Stack(_)) { Tab::Panels } else { carry.what };
        }
        ctx.request_repaint();
        return;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    draw(ctx, s, &carry, aim.as_ref(), dock);
    s.carry.now = Some(carry);
}

/// The id egui_dock gives a floating window.
fn window_id(i: SurfaceIndex) -> Id {
    Id::unique(format!("window {i:?}"))
}

fn note_windows(ctx: &Context, dock: &DockState<Tab>, windows: &mut Vec<(Tab, Rect)>) {
    for (i, surface) in dock.iter_surfaces_indexed().filter(|(i, _)| !i.is_main()) {
        let Some(at) = egui::AreaState::load(ctx, window_id(i)).map(|area| area.rect()).filter(|r| r.is_finite() && r.is_positive()) else { continue };
        for tab in surface.iter_all_tabs().map(|(_, t)| *t) {
            windows.retain(|w| w.0 != tab);
            windows.push((tab, at));
        }
    }
}

/// The dock's window the pointer is over; the main one where it is over none.
fn surface_at(ctx: &Context, dock: &DockState<Tab>, p: Pos2) -> SurfaceIndex {
    let over = ctx.layer_id_at(p);
    let layer = |i: SurfaceIndex| LayerId::new(Order::Middle, window_id(i));
    dock.iter_surfaces_indexed().map(|(i, _)| i).find(|&i| !i.is_main() && over == Some(layer(i))).unwrap_or(SurfaceIndex::main())
}

/// How large a panel floats: as it is now, a docked one no more than a part of
/// the window.
pub fn size_of(s: &State, dock: &DockState<Tab>, what: Tab, area: Rect) -> Vec2 {
    let least = if what == Tab::Timeline { Vec2::new(640.0, 260.0) } else { Vec2::new(260.0, 200.0) };
    let docked = dock.find_tab(&what).and_then(|at| dock.leaf(at.node_path()).ok().map(|leaf| (at.surface.is_main(), leaf.rect.size())));
    let now = match (docked, what) {
        (Some((main, size)), _) if size.is_finite() => size.min(if main { area.size() * 0.6 } else { area.size() }),
        (_, Tab::Drawer(k)) => s.drawers.size(k as usize),
        _ => Vec2::new(360.0, 420.0),
    };
    now.max(least).min(area.size())
}

/// Where a panel would go, and what shows it: the part it would take, and the
/// line it would be put at.
#[derive(Debug, PartialEq)]
struct Aim {
    place: Place,
    mark: Rect,
    line: Option<Rect>,
}

/// The panels as they lie, to aim at.
struct Ground<'a> {
    dock: &'a DockState<Tab>,
    tabs: &'a [(Tab, Rect)],
    heads: &'a [(usize, Rect)],
    area: Rect,
}

impl Ground<'_> {
    /// Where `what` goes when it is let go at `p`, over the dock's window `on`;
    /// none where it stays as it is.
    fn aim(&self, what: Tab, on: SurfaceIndex, p: Pos2, size: Vec2, float: bool) -> Option<Aim> {
        let floated = || {
            let from = p - Vec2::new(40.0, title_height() / 2.0);
            let least = self.area.min;
            let most = (self.area.max - size).max(least);
            let rect = Rect::from_min_size(from.clamp(least, most), size);
            Some(Aim { place: Place::Float(rect), mark: rect, line: None })
        };
        if float || (on.is_main() && !self.area.contains(p)) {
            return floated();
        }
        if on.is_main() {
            // Nothing docked but itself: no edge to put it at.
            let others = self.dock.main_surface().tabs().any(|t| *t != what);
            if !others {
                let here = self.dock.main_surface().tabs().next().is_some();
                return (!here).then_some(Aim { place: Place::Edge(Split::Left), mark: self.area, line: None });
            }
            let edges = [(Split::Left, p.x - self.area.left(), 12.0), (Split::Right, self.area.right() - p.x, 12.0), (Split::Below, self.area.bottom() - p.y, 12.0), (Split::Above, p.y - self.area.top(), 4.0)];
            if let Some((side, ..)) = edges.into_iter().find(|(_, away, within)| away < within) {
                return Some(Aim { place: Place::Edge(side), mark: share(self.area, side, if side.is_left_right() { COLUMN } else { ROW }), line: None });
            }
        }
        // (Between two panels there is none.)
        let (_, leaf) = self.dock.iter_leaves().find(|(path, leaf)| path.surface == on && leaf.rect.contains(p))?;
        let front = leaf.tabs.get(leaf.active.0).copied();
        let others: Vec<Tab> = leaf.tabs.iter().copied().filter(|t| *t != what).collect();
        let Some(with) = front.filter(|t| *t != what).or(others.first().copied()) else {
            // Over itself: a floating one is moved, a docked one stays.
            return if on.is_main() { None } else { floated() };
        };
        // (Only Classic heads the Panels when they are alone.)
        let headed = !leaf.tab_bar_hidden || front != Some(Tab::Panels) || theme::classic();
        let head = if headed { title_height() } else { 0.0 };
        let title = Rect::from_min_max(leaf.rect.min, Pos2::new(leaf.rect.right(), (leaf.rect.top() + head).min(leaf.rect.bottom())));
        let body = Rect::from_min_max(Pos2::new(leaf.rect.left(), title.bottom()), leaf.rect.max);
        if headed && title.contains(p) {
            // After each tab whose middle is passed (a strip drawn by the
            // panel itself has one).
            let (mut at, mut x) = (0, title.left() + 3.0);
            for t in &others {
                match self.tabs.iter().find(|(tab, _)| tab == t) {
                    Some((_, r)) if r.center().x >= p.x => break,
                    Some((_, r)) => x = r.right(),
                    None => x = p.x,
                }
                at += 1;
            }
            let line = Rect::from_x_y_ranges(x - 1.0..=x + 1.0, title.y_range());
            return Some(Aim { place: Place::Tab { with, at }, mark: title, line: Some(line) });
        }
        if front == Some(Tab::Panels) && matches!(what, Tab::Drawer(_)) {
            // The stack, but for its sides and foot, which split it.
            let side = (body.width() * 0.2).min(56.0);
            let inner = Rect::from_min_max(body.min + Vec2::new(side, 0.0), body.max - Vec2::new(side, (body.height() * 0.15).min(48.0)));
            if inner.contains(p) {
                let next = self.heads.iter().find(|(_, r)| p.y < r.center().y);
                let y = next.map(|h| h.1.top()).or(self.heads.last().map(|h| h.1.bottom())).unwrap_or(body.top());
                let y = y.clamp(body.top() + 1.0, body.bottom() - 1.0);
                let line = Rect::from_x_y_ranges(body.x_range(), y - 1.0..=y + 1.0);
                return Some(Aim { place: Place::Stack(next.map(|h| h.0)), mark: body, line: Some(line) });
            }
        }
        let band = Vec2::new((body.width() * 0.3).min(180.0), (body.height() * 0.3).min(150.0)).max(Vec2::splat(1.0));
        let sides = [
            (Split::Left, (p.x - body.left()) / band.x),
            (Split::Right, (body.right() - p.x) / band.x),
            (Split::Above, (p.y - body.top()) / band.y),
            (Split::Below, (body.bottom() - p.y) / band.y),
        ];
        let (side, away) = sides.into_iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
        if away < 1.0 {
            Some(Aim { place: Place::Side { with, side }, mark: share(leaf.rect, side, 0.5), line: None })
        } else {
            Some(Aim { place: Place::Tab { with, at: others.len() }, mark: leaf.rect, line: None })
        }
    }
}

/// The `part` of `r` along that side.
fn share(r: Rect, side: Split, part: f32) -> Rect {
    match side {
        Split::Left => Rect::from_min_max(r.min, Pos2::new(r.left() + r.width() * part, r.bottom())),
        Split::Right => Rect::from_min_max(Pos2::new(r.right() - r.width() * part, r.top()), r.max),
        Split::Above => Rect::from_min_max(r.min, Pos2::new(r.right(), r.top() + r.height() * part)),
        Split::Below => Rect::from_min_max(Pos2::new(r.left(), r.bottom() - r.height() * part), r.max),
    }
}

/// `tab` along a side of the main window, taking `part` of it; the whole of it
/// when nothing is there.
fn along(dock: &mut DockState<Tab>, tab: Tab, side: Split, part: f32) {
    if dock.main_surface().is_empty() {
        *dock.main_surface_mut() = Tree::new(vec![tab]);
        return;
    }
    // (A split's fraction is its left or upper half's.)
    let fraction = if matches!(side, Split::Left | Split::Above) { part } else { 1.0 - part };
    dock.main_surface_mut().split(NodeIndex::root(), side, fraction, Node::leaf_with(vec![tab]));
}

/// `what` put at `place`, from wherever it was.
pub fn put(dock: &mut DockState<Tab>, drawers: &mut Drawers, what: Tab, place: Place) {
    if let Some(at) = dock.find_tab(&what) {
        dock.remove_tab(at);
    }
    if let (Tab::Drawer(k), Place::Stack(before)) = (what, place) {
        drawers.stack(k as usize, before);
        return;
    }
    if let Tab::Drawer(k) = what {
        drawers.take_out(k as usize);
    }
    match place {
        Place::Float(rect) => {
            let surface = dock.add_window(vec![what]);
            if let Some(window) = dock.get_window_state_mut(surface) {
                window.set_position(rect.min).set_size(rect.size());
            }
        }
        Place::Edge(side) => along(dock, what, side, if side.is_left_right() { COLUMN } else { ROW }),
        Place::Tab { with, .. } | Place::Side { with, .. } => {
            let Some(path) = dock.find_tab(&with).map(|at| at.node_path()) else {
                along(dock, what, Split::Left, COLUMN);
                return;
            };
            if let Place::Side { side, .. } = place {
                dock.split(path, side, 0.5, Node::leaf_with(vec![what]));
            } else if let (Place::Tab { at, .. }, Ok(leaf)) = (place, dock.leaf_mut(path)) {
                let at = at.min(leaf.tabs.len());
                leaf.insert_tab(at, what);
                dock.set_focused_node_and_surface(path);
            }
        }
        Place::Stack(_) => home(dock, what),
    }
}

/// `tab` where the panels have it when Wavy-Flo starts, or near it: for one
/// closed before, or floating and to be docked again.
pub fn home(dock: &mut DockState<Tab>, tab: Tab) {
    if let Some(at) = dock.find_tab(&tab) {
        dock.remove_tab(at);
    }
    let docked = |dock: &DockState<Tab>, t: Tab| dock.find_main_surface_tab(&t).map(|at| at.0);
    match tab {
        // The right side.
        Tab::Panels => along(dock, tab, Split::Right, 0.255),
        Tab::Timeline => {
            // Under all that is left of the Panels' column.
            let column = matches!(dock.main_surface().root_node(), Some(Node::Horizontal(_))) && docked(dock, Tab::Panels) == Some(NodeIndex::root().right());
            if column {
                dock.main_surface_mut().split(NodeIndex::root().left(), Split::Below, 0.62, Node::leaf_with(vec![tab]));
            } else {
                along(dock, tab, Split::Below, 0.38);
            }
        }
        Tab::Preview => match docked(dock, Tab::Project) {
            Some(at) => drop(dock.main_surface_mut().split(at, Split::Right, 0.235, Node::leaf_with(vec![tab]))),
            None => match docked(dock, Tab::Timeline) {
                Some(at) => drop(dock.main_surface_mut().split(at, Split::Above, 0.62, Node::leaf_with(vec![tab]))),
                None => along(dock, tab, Split::Left, 0.7),
            },
        },
        Tab::Project => match (docked(dock, Tab::Controls).filter(|_| theme::classic()), docked(dock, Tab::Preview)) {
            (Some(at), _) => {
                if let Ok(leaf) = dock.main_surface_mut().leaf_mut(at) {
                    leaf.insert_tab(0, tab);
                }
            }
            (None, Some(at)) => drop(dock.main_surface_mut().split(at, Split::Left, 0.235, Node::leaf_with(vec![tab]))),
            _ => along(dock, tab, Split::Left, 0.2),
        },
        // Effect Setting is a tab beside the Project on Classic, elsewhere the
        // top third of the Panels' column, where the C++ has it.
        Tab::Controls => match (docked(dock, Tab::Project).filter(|_| theme::classic()), docked(dock, Tab::Panels)) {
            (Some(at), _) => {
                if let Ok(leaf) = dock.main_surface_mut().leaf_mut(at) {
                    leaf.append_tab(tab);
                }
            }
            (None, Some(at)) => drop(dock.main_surface_mut().split(at, Split::Above, 0.33, Node::leaf_with(vec![tab]))),
            _ => along(dock, tab, Split::Right, 0.255),
        },
        _ if dock.main_surface().is_empty() => along(dock, tab, Split::Left, 1.0),
        _ => dock.push_to_first_leaf(tab),
    }
}

/// Each leaf's title there or not: the Timeline and (on Classic) the Panels
/// draw their own while they are alone.
pub fn titles(dock: &mut DockState<Tab>) {
    for (_, leaf) in dock.iter_leaves_mut() {
        match leaf.tabs.as_slice() {
            [Tab::Timeline] => leaf.tab_bar_hidden = true,
            [Tab::Panels] if theme::classic() => leaf.tab_bar_hidden = true,
            [Tab::Panels] => {}
            _ => leaf.tab_bar_hidden = false,
        }
    }
}

// ---- What is seen while it is carried ----------------------------------------------------

fn words(s: &State, place: Option<Place>) -> String {
    match place {
        None => "Stays here".into(),
        Some(Place::Tab { with, .. }) => format!("Tab beside {}", plain_name(s, with)),
        Some(Place::Side { with, side }) => {
            let side = match side {
                Split::Left => "Left of",
                Split::Right => "Right of",
                Split::Above => "Above",
                Split::Below => "Below",
            };
            format!("{side} {}", plain_name(s, with))
        }
        Some(Place::Edge(side)) => match side {
            Split::Left => "Left side of the window",
            Split::Right => "Right side of the window",
            Split::Above => "Top of the window",
            Split::Below => "Bottom of the window",
        }
        .into(),
        Some(Place::Stack(_)) => "In the Panels".into(),
        Some(Place::Float(_)) => "Floating".into(),
    }
}

fn draw(ctx: &Context, s: &State, carry: &Carry, aim: Option<&Aim>, dock: &DockState<Tab>) {
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("panel carried")));
    let accent = theme::accent();
    if let Some(aim) = aim {
        let mark = aim.mark.shrink(1.0);
        // A window to come is only outlined; a line says where in a stack or a
        // row of tabs.
        let filled = if matches!(aim.place, Place::Float(_)) { 0.10 } else if aim.line.is_some() { 0.12 } else { 0.26 };
        painter.rect(mark, 0.0, accent.gamma_multiply(filled), Stroke::new(if aim.line.is_some() { 1.0 } else { 2.0 }, accent), StrokeKind::Inside);
        if let Some(line) = aim.line {
            painter.rect_filled(line, 0.0, accent);
        }
    }
    // The panel's name by the pointer, and where it goes.
    let ink = theme::two(0xE6E8F0, 0xE2E2E2);
    let quiet = theme::two(0x8E8E8E, 0x9A9A9A);
    let name = painter.layout_no_wrap(plain_name(s, carry.what), theme::semibold(11.0), ink);
    let goes = painter.layout_no_wrap(words(s, aim.map(|a| a.place)), FontId::proportional(11.0), accent);
    let hint = if dock.find_tab(&carry.what).is_some_and(|at| !at.surface.is_main()) { "Esc: cancel" } else { "Ctrl: float \u{B7} Esc: cancel" };
    let hint = painter.layout_no_wrap(hint.into(), FontId::proportional(10.0), quiet);
    let wide = name.size().x.max(goes.size().x).max(hint.size().x);
    let tall = name.size().y + goes.size().y + hint.size().y + 4.0;
    let size = Vec2::new(wide + 16.0, tall + 12.0);
    let screen = ctx.content_rect();
    let mut at = carry.at + Vec2::new(14.0, 16.0);
    at.x = at.x.min(screen.right() - size.x - 4.0).max(screen.left() + 4.0);
    at.y = at.y.min(screen.bottom() - size.y - 4.0).max(screen.top() + 4.0);
    let card = Rect::from_min_size(at, size);
    let ground: Color32 = theme::two(0x232323, 0x2B2B2B);
    painter.rect(card, CornerRadius::same(3), ground, Stroke::new(1.0, theme::two(0x3E3E3E, 0x191919)), StrokeKind::Inside);
    let mut y = card.top() + 6.0;
    for (galley, ink) in [(name, ink), (goes, accent), (hint, quiet)] {
        let height = galley.size().y;
        painter.galley(Align2::LEFT_TOP.anchor_size(Pos2::new(card.left() + 8.0, y), galley.size()).min, galley, ink);
        y += height + 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use egui::Event;

    /// The window's panels, driven as the pointer would.
    struct Desk {
        bench: Bench,
        s: State,
        dock: DockState<Tab>,
    }

    impl Desk {
        fn new() -> Desk {
            let mut bench = Bench::new();
            bench.size = Vec2::new(1400.0, 900.0);
            let mut desk = Desk { bench, s: State::for_tests(), dock: crate::app::standard_panels() };
            desk.frame(vec![]);
            desk.frame(vec![]);
            desk
        }

        fn frame(&mut self, events: Vec<Event>) {
            let (s, dock) = (&mut self.s, &mut self.dock);
            self.bench.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                keys(&ctx, s);
                let tabs: Vec<Tab> = dock.iter_all_tabs().map(|(_, t)| *t).collect();
                s.drawers.note_docked(&tabs);
                crate::drawers::tend(s);
                crate::app::docks(ui, s, dock, false);
            });
        }

        /// Pressed at `a`, taken to `b` and let go there.
        fn drag(&mut self, a: Pos2, b: Pos2) {
            self.carry(a, b);
            self.frame(vec![button(b.x, b.y, false)]);
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn carry(&mut self, a: Pos2, b: Pos2) {
            self.frame(vec![moved(a.x, a.y)]);
            self.frame(vec![button(a.x, a.y, true)]);
            for n in 1..=4 {
                let p = a + (b - a) * (n as f32 / 4.0);
                self.frame(vec![moved(p.x, p.y)]);
            }
        }

        /// Where the drawer's header is in the stack.
        fn header(&self, id: &str) -> Pos2 {
            let k = crate::drawers::index(id).expect("a drawer");
            let r = self.s.drawers.heads().iter().find(|h| h.0 == k).expect("in the stack").1;
            Pos2::new(r.left() + 60.0, r.top() + 10.0)
        }

        fn title(&self, tab: Tab) -> Pos2 {
            self.s.carry.tabs.iter().find(|t| t.0 == tab).expect("a tab drawn").1.center()
        }

        fn rect(&self, tab: Tab) -> Rect {
            let at = self.dock.find_tab(&tab).expect("docked");
            self.dock.leaf(at.node_path()).expect("a leaf").rect
        }

        fn together(&self, a: Tab, b: Tab) -> bool {
            self.dock.find_tab(&a).map(|t| t.node_path()) == self.dock.find_tab(&b).map(|t| t.node_path())
        }
    }

    fn drawer(id: &str) -> Tab {
        Tab::Drawer(crate::drawers::index(id).expect("a drawer") as u8)
    }

    /// What was asked for on 22 December: a drawer of the Panels taken by its
    /// header to anywhere, and back.
    #[test]
    fn a_drawer_goes_anywhere_and_back() {
        let mut d = Desk::new();
        let effects = drawer("effects");
        // To the left of the Preview.
        let preview = d.rect(Tab::Preview);
        d.drag(d.header("effects"), Pos2::new(preview.left() + 30.0, preview.center().y));
        assert!(d.dock.find_tab(&effects).is_some_and(|at| at.surface.is_main()));
        assert!(!d.s.drawers.shown("effects") && d.s.drawers.is_out("effects"));
        assert!((d.rect(effects).left() - preview.left()).abs() < 4.0 && d.rect(effects).right() < d.rect(Tab::Preview).left() + 8.0);
        // Among the Project's tabs.
        let project = d.rect(Tab::Project);
        d.drag(d.title(effects), project.center());
        assert!(d.together(effects, Tab::Project));
        // Floating, let go with Ctrl... here outside the panels.
        d.drag(d.title(effects), Pos2::new(700.0, -20.0));
        assert!(d.dock.find_tab(&effects).is_some_and(|at| !at.surface.is_main()));
        assert_eq!(d.s.carry.floating, [effects]);
        // Moved about while it floats.
        let was = d.rect(effects);
        let title = d.title(effects);
        d.drag(title, title + Vec2::new(0.0, 60.0));
        assert!(!d.dock.find_tab(&effects).expect("there").surface.is_main());
        assert!(d.rect(effects).top() > was.top() + 20.0, "{was:?} {:?}", d.rect(effects));
        // Kept with the arrangement, it floats where it did, as large.
        let was = d.rect(effects);
        let text = crate::workspaces::write(&d.dock, &d.s.drawers, &d.s.carry.windows);
        let stack = std::mem::take(&mut d.s.drawers);
        let mut again = Desk::new();
        again.dock = crate::workspaces::read(&text).expect("reads").dock;
        again.s.drawers = stack;
        for _ in 0..4 {
            again.frame(Vec::new());
        }
        let now = again.rect(effects);
        assert!((now.min - was.min).length() < 1.5 && (now.size() - was.size()).length() < 1.5, "{was:?} {now:?}");
        let mut d = again;
        // Back in the Panels, over Align.
        let over = d.header("align") + Vec2::new(60.0, -6.0);
        d.drag(d.title(effects), over);
        assert!(d.dock.find_tab(&effects).is_none() && d.s.drawers.shown("effects"));
        let order = d.s.drawers.arrangement().0;
        let at = |id: &str| order.iter().position(|o| *o == id).expect("there");
        assert_eq!(at("effects") + 1, at("align"));
        // Put back by its menu, a panel is where it stood in the stack.
        let character = crate::drawers::index("character").expect("there");
        put(&mut d.dock, &mut d.s.drawers, drawer("character"), Place::Edge(Split::Left));
        d.s.drawers.put_back(character);
        assert_eq!(d.s.drawers.arrangement().0, order);
        assert!(d.s.drawers.shown("character"));
    }

    #[test]
    fn the_stack_is_put_in_another_order() {
        let mut d = Desk::new();
        let (sway, info) = (d.header("sway"), d.header("info"));
        d.drag(sway, info + Vec2::new(40.0, -4.0));
        assert_eq!(d.s.drawers.arrangement().0[..2], ["sway", "info"]);
        assert!(d.dock.find_tab(&drawer("sway")).is_none());
        // A click still opens and shuts it.
        let open = d.s.drawers.heads()[0].1.height();
        let at = d.header("sway");
        d.frame(vec![moved(at.x, at.y)]);
        d.frame(vec![button(at.x, at.y, true)]);
        d.frame(vec![button(at.x, at.y, false)]);
        d.frame(vec![]);
        assert!((d.s.drawers.heads()[0].1.height() - open).abs() > 20.0);
    }

    /// The Timeline and the Panels have strips of their own, and are carried
    /// by them; Escape leaves a panel where it was.
    #[test]
    fn the_timeline_and_the_panels_are_carried_too() {
        let _look = theme::wear(theme::Look::Classic);
        let mut d = Desk::new();
        let name = |r: Rect| Pos2::new(r.left() + 30.0, r.top() + 13.0);
        let preview = d.rect(Tab::Preview);
        d.carry(name(d.rect(Tab::Timeline)), Pos2::new(preview.center().x, preview.top() + 60.0));
        assert!(d.s.carry.now.is_some());
        d.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(d.s.carry.now.is_none());
        d.frame(vec![button(preview.center().x, preview.top() + 60.0, false)]);
        assert!(d.rect(Tab::Timeline).top() > d.rect(Tab::Preview).top());
        // Over the Preview now.
        d.drag(name(d.rect(Tab::Timeline)), Pos2::new(preview.center().x, preview.top() + 60.0));
        assert!(d.rect(Tab::Timeline).bottom() < d.rect(Tab::Preview).top() + 8.0);
        // The Panels to the window's left side.
        d.drag(name(d.rect(Tab::Panels)), Pos2::new(4.0, 500.0));
        let panels = d.rect(Tab::Panels);
        assert!(panels.left() < 4.0 && panels.height() > 860.0, "{panels:?}");
        // And among the Preview's tabs, where the dock gives them their title.
        d.drag(name(panels), d.rect(Tab::Preview).center());
        assert!(d.together(Tab::Panels, Tab::Preview) && d.s.drawers.titled);
    }

    /// Any panel let go anywhere, over and over: none lost, none twice, and
    /// the arrangement is kept as it is.
    #[test]
    fn panels_thrown_about_are_all_there() {
        let mut dock = crate::app::standard_panels();
        let mut drawers = Drawers::default();
        let mut seed = 7u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let drawers_there = crate::drawers::count();
        let always = [Tab::Project, Tab::Preview, Tab::Controls, Tab::Timeline, Tab::Panels];
        always.iter().filter(|t| dock.find_tab(t).is_none()).copied().collect::<Vec<_>>().into_iter().for_each(|t| home(&mut dock, t));
        let sides = [Split::Left, Split::Right, Split::Above, Split::Below];
        for step in 0..4000 {
            let what = if next(2) == 0 { always[next(5)] } else { Tab::Drawer(next(drawers_there) as u8) };
            let there: Vec<Tab> = dock.iter_all_tabs().map(|(_, t)| *t).filter(|t| *t != what).collect();
            let with = there[next(there.len())];
            let place = match next(6) {
                0 => Place::Tab { with, at: next(4) },
                1 | 2 => Place::Side { with, side: sides[next(4)] },
                3 => Place::Edge(sides[next(4)]),
                4 if matches!(what, Tab::Drawer(_)) => Place::Stack(Some(next(drawers_there + 2)).filter(|&k| k < drawers_there)),
                4 => {
                    home(&mut dock, what);
                    continue;
                }
                _ => Place::Float(Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::splat(300.0))),
            };
            put(&mut dock, &mut drawers, what, place);
            let all: Vec<Tab> = dock.iter_all_tabs().map(|(_, t)| *t).collect();
            drawers.note_docked(&all);
            for t in always {
                assert_eq!(all.iter().filter(|a| **a == t).count(), 1, "step {step}: {t:?} after {what:?} at {place:?}");
            }
            for k in 0..drawers_there as u8 {
                let docked = all.iter().filter(|a| **a == Tab::Drawer(k)).count();
                assert_eq!(docked + usize::from(drawers.shown(crate::drawers::id(k as usize))), 1, "step {step}: drawer {k}");
            }
            if step % 50 == 0 && !dock.main_surface().is_empty() {
                let kept = crate::workspaces::read(&crate::workspaces::write(&dock, &drawers, &[])).expect("reads");
                assert_eq!(kept.dock.iter_all_tabs().count(), all.len());
            }
        }
    }
}
