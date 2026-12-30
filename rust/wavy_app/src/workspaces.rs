//! Where the panels are, kept: the arrangement the window was closed with
//! comes back as it opens, with its size, and an arrangement can be saved by a
//! name (Window > Workspaces > Save Workspace As...) and picked again, as in
//! After Effects. A panel a script makes is not kept: the script puts it back.

use eframe::egui::{self, Pos2, Rect, Vec2};
use egui_dock::{DockState, Node, NodeIndex, Surface, SurfaceIndex, Tree};
use wavy_core::project::{Json, Object};
use wavy_script::{settings, V};

use crate::app::{State, Tab, WindowAsk};
use crate::drawers::{self, Drawers};

type Dock = DockState<Tab>;

/// The panels that are kept, and by what name; a drawer that is a panel of its
/// own by the drawer's.
const KEPT: [(Tab, &str); 6] = [
    (Tab::Project, "project"),
    (Tab::Preview, "preview"),
    (Tab::Controls, "effectSetting"),
    (Tab::Timeline, "timeline"),
    (Tab::Panels, "panels"),
    (Tab::Console, "console"),
];

fn kept_name(tab: Tab) -> Option<&'static str> {
    match tab {
        Tab::Drawer(k) => Some(drawers::id(k as usize)).filter(|id| !id.is_empty()),
        _ => KEPT.iter().find(|k| k.0 == tab).map(|k| k.1),
    }
}

fn kept_tab(name: &str) -> Option<Tab> {
    KEPT.iter().find(|k| k.1 == name).map(|k| k.0).or_else(|| drawers::index(name).map(|k| Tab::Drawer(k as u8)))
}

/// An arrangement read: the panels, and the Panels' stack: its order and the
/// drawers put away.
pub struct Kept {
    pub dock: Dock,
    pub order: Vec<String>,
    pub away: Vec<String>,
}

fn number(v: f32) -> Json {
    // (Tenths are finer than any pixel or fraction needs.)
    Json::Double((f64::from(v) * 1e4).round() / 1e4)
}

/// The part of a tree under `at`; none where nothing kept is in it.
fn written(tree: &Tree<Tab>, at: NodeIndex) -> Option<Json> {
    let mut o = Object::new();
    let split = match &tree[at] {
        Node::Empty => return None,
        Node::Leaf(leaf) => {
            let tabs: Vec<(usize, &str)> = leaf.tabs().iter().enumerate().filter_map(|(i, t)| kept_name(*t).map(|name| (i, name))).collect();
            if tabs.is_empty() {
                return None;
            }
            let active = tabs.iter().position(|t| t.0 == leaf.active.0).unwrap_or(0);
            o.insert("tabs", Json::Array(tabs.iter().map(|t| Json::String(t.1.into())).collect()));
            o.insert("active", Json::Integer(active as i64));
            o.insert("untitled", Json::Bool(tree[at].is_tab_bar_hidden()));
            return Some(Json::Object(o));
        }
        Node::Vertical(split) => ("down", split.fraction),
        Node::Horizontal(split) => ("across", split.fraction),
    };
    match (written(tree, at.left()), written(tree, at.right())) {
        (Some(a), Some(b)) => {
            o.insert("split", Json::String(split.0.into()));
            o.insert("at", number(split.1));
            o.insert("first", a);
            o.insert("second", b);
            Some(Json::Object(o))
        }
        (a, b) => a.or(b),
    }
}

/// An arrangement as it is kept; `places` is where the windows of floating
/// panels are (Carrying::windows).
pub fn write(dock: &Dock, stack: &Drawers, places: &[(Tab, Rect)]) -> String {
    let mut o = Object::new();
    let (order, away) = stack.arrangement();
    for (key, ids) in [("stack", order), ("away", away)] {
        o.insert(key, Json::Array(ids.into_iter().map(|id| Json::String(id.into())).collect()));
    }
    if let Some(main) = Some(dock.main_surface()).filter(|t| !t.is_empty()).and_then(|t| written(t, NodeIndex::root())) {
        o.insert("main", main);
    }
    let floating: Vec<usize> = dock.iter_surfaces().enumerate().filter(|(_, s)| matches!(s, Surface::Window(..))).map(|(i, _)| i).collect();
    let mut windows = Vec::new();
    for i in floating {
        let Some(surface) = dock.get_surface(SurfaceIndex(i)) else { continue };
        let Some(tree) = surface.node_tree().filter(|t| !t.is_empty()).and_then(|t| written(t, NodeIndex::root())) else { continue };
        let mut w = Object::new();
        // (One never drawn yet has no place.)
        if let Some(rect) = surface.iter_all_tabs().find_map(|(_, tab)| places.iter().find(|p| p.0 == *tab)).map(|p| p.1).filter(|r| r.is_finite()) {
            w.insert("place", Json::Array([rect.left(), rect.top(), rect.width(), rect.height()].map(number).to_vec()));
        }
        w.insert("panels", tree);
        windows.push(Json::Object(w));
    }
    if !windows.is_empty() {
        o.insert("windows", Json::Array(windows));
    }
    let mut text = Vec::new();
    wavy_core::project::value::write_object_text(&o, true, &mut text);
    String::from_utf8_lossy(&text).into_owned()
}

/// A kept tree, read: only panels there are, none twice.
enum Part {
    Panels { tabs: Vec<Tab>, active: usize, untitled: bool },
    Split { down: bool, at: f32, first: Box<Part>, second: Box<Part> },
}

impl Part {
    fn read(v: &Json, seen: &mut Vec<Tab>, depth: usize) -> Option<Part> {
        let o = v.as_object().filter(|_| depth < 16)?;
        if let Some(list) = o.get("tabs").and_then(Json::as_array) {
            let mut tabs = Vec::new();
            for name in list.iter().map(|v| v.to_text().to_string()) {
                if let Some(tab) = kept_tab(&name).filter(|t| !seen.contains(t)) {
                    tabs.push(tab);
                    seen.push(tab);
                }
            }
            let active = o.get("active").map_or(0.0, |v| v.to_double(0.0)).max(0.0) as usize;
            let active = active.min(tabs.len().saturating_sub(1));
            return (!tabs.is_empty()).then_some(Part::Panels { tabs, active, untitled: o.bool_or("untitled", false) });
        }
        let half = |side: &str, seen: &mut Vec<Tab>| o.get(side).and_then(|v| Part::read(v, seen, depth + 1));
        match (half("first", seen), half("second", seen)) {
            (Some(first), Some(second)) => {
                let at = o.get("at").map(|v| v.to_double(0.5)).filter(|v| v.is_finite()).unwrap_or(0.5).clamp(0.05, 0.95) as f32;
                Some(Part::Split { down: o.text("split") == "down", at, first: Box::new(first), second: Box::new(second) })
            }
            (a, b) => a.or(b),
        }
    }

    /// The panels at its upper left corner: a tree grows from there.
    fn corner(&self) -> Vec<Tab> {
        match self {
            Part::Panels { tabs, .. } => tabs.clone(),
            Part::Split { first, .. } => first.corner(),
        }
    }

    /// Made of the leaf `at`, that holds its corner.
    fn build(&self, tree: &mut Tree<Tab>, at: NodeIndex) {
        match self {
            Part::Panels { active, untitled, .. } => {
                if let Some(leaf) = tree[at].get_leaf_mut() {
                    let _ = leaf.set_active_tab(*active);
                }
                tree[at].set_tab_bar_hidden(*untitled);
            }
            Part::Split { down, at: fraction, first, second } => {
                let [a, b] = if *down { tree.split_below(at, *fraction, second.corner()) } else { tree.split_right(at, *fraction, second.corner()) };
                first.build(tree, a);
                second.build(tree, b);
            }
        }
    }
}

/// A kept arrangement built again; none where it is not one.
pub fn read(text: &str) -> Option<Kept> {
    let doc = wavy_core::json::parse(text.as_bytes());
    let Json::Object(o) = Json::read(&doc, doc.root()) else { return None };
    let mut seen = Vec::new();
    let main = Part::read(o.get("main")?, &mut seen, 0)?;
    let mut dock = DockState::new(main.corner());
    main.build(dock.main_surface_mut(), NodeIndex::root());
    for w in o.get("windows").and_then(Json::as_array).unwrap_or(&[]) {
        let Some(w) = w.as_object() else { continue };
        let place: Vec<f32> = w.get("place").and_then(Json::as_array).unwrap_or(&[]).iter().map(|v| v.to_double(0.0) as f32).collect();
        let Some(part) = w.get("panels").and_then(|v| Part::read(v, &mut seen, 0)) else { continue };
        let surface = dock.add_window(part.corner());
        if let Some(tree) = dock.get_surface_mut(surface).and_then(Surface::node_tree_mut) {
            part.build(tree, NodeIndex::root());
        }
        if let (&[x, y, width, height], Some(state)) = (&place[..], dock.get_window_state_mut(surface)) {
            state.set_position(Pos2::new(x.max(0.0), y.max(0.0))).set_size(Vec2::new(width.max(120.0), height.max(80.0)));
        }
    }
    let ids = |key: &str| o.get(key).and_then(Json::as_array).unwrap_or(&[]).iter().map(|v| v.to_text().to_string()).collect();
    Some(Kept { dock, order: ids("stack"), away: ids("away") })
}

// ---- The last arrangement ------------------------------------------------------------

fn kept_text(key: &str) -> Option<String> {
    match settings::app_get("workspace", key) {
        V::Str(t) => Some(t.to_string()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// The arrangement the window was last closed with, and whether it was one of
/// the tabbed kind.
pub fn last() -> Option<(Kept, bool)> {
    read(&kept_text("last")?).map(|kept| (kept, settings::app_bool("workspace", "tabbed").unwrap_or(false)))
}

/// The arrangement and the window's size kept for the next start.
pub fn keep_last(dock: &Dock, stack: &Drawers, places: &[(Tab, Rect)], tabbed: bool, window: Option<Window>) {
    settings::app_set("workspace", "last", &V::from(write(dock, stack, places)));
    settings::app_set("workspace", "tabbed", &V::from(tabbed));
    if let Some(w) = window {
        settings::app_set("workspace", "window", &V::from(format!("{:.0}x{:.0}{}", w.size.x, w.size.y, if w.maximized { " maximized" } else { "" })));
    }
}

/// The window's size (when it is not maximized) and whether it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub size: Vec2,
    pub maximized: bool,
}

/// What the window is now, `was` before: a maximized or minimized one keeps
/// the size it had.
pub fn window_now(ctx: &egui::Context, was: Option<Window>) -> Option<Window> {
    // (The screen's points, which a window is opened by: what is in it may be drawn at
    // a scale of its own, and would have it smaller at every start.)
    let scale = ctx.zoom_factor();
    ctx.input(|i| {
        let v = i.viewport();
        let maximized = v.maximized.unwrap_or(false);
        if v.minimized.unwrap_or(false) {
            return was;
        }
        let size = v.inner_rect.map(|r: Rect| r.size() * scale).filter(|s| s.x >= 100.0 && s.y >= 100.0);
        match (maximized, was, size) {
            (true, Some(was), _) => Some(Window { maximized, ..was }),
            (_, _, Some(size)) => Some(Window { size, maximized }),
            _ => was,
        }
    })
}

fn window_of(text: &str) -> Option<Window> {
    let (size, state) = text.split_once(' ').unwrap_or((text, ""));
    let (w, h) = size.split_once('x')?;
    let size = Vec2::new(w.parse().ok()?, h.parse().ok()?);
    (size.is_finite() && size.x > 0.0 && size.y > 0.0).then(|| Window { size: size.clamp(Vec2::new(960.0, 600.0), Vec2::splat(16384.0)), maximized: state == "maximized" })
}

/// The window's size and state as it was last closed.
pub fn last_window() -> Option<Window> {
    window_of(&kept_text("window")?)
}

/// `viewport` as it is best opened on the screen there is. (Asked for once the program has
/// said that it minds the screen's scale: before, Windows tells it other sizes.)
#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
pub fn on_the_screen(viewport: egui::ViewportBuilder) -> egui::ViewportBuilder {
    #[cfg(windows)]
    if viewport.position.is_none() {
        if let Some(free) = free_of_the_screen() {
            return seen_whole(viewport, free);
        }
    }
    viewport
}

/// `viewport` in the middle of `free`, what the system leaves of the screen, or all over it
/// where it does not fit: Windows itself puts one as high as ours half under the taskbar.
#[cfg(any(windows, test))]
fn seen_whole(viewport: egui::ViewportBuilder, free: Rect) -> egui::ViewportBuilder {
    // What a window is there besides what is in it: its title, and the edges it is pulled by.
    let room = free.size() - Vec2::new(16.0, 39.0);
    let size = viewport.inner_size.unwrap_or(room);
    let smallest = viewport.min_inner_size.unwrap_or(Vec2::ZERO).min(room);
    let all = viewport.maximized == Some(true) || size.x > room.x || size.y > room.y;
    let viewport = viewport.with_min_inner_size(smallest).with_inner_size(size.min(room));
    if all { viewport.with_maximized(true) } else { viewport.with_position(free.min + (room - size) / 2.0) }
}

/// What the taskbar leaves of the first screen, in the screen's points.
#[cfg(windows)]
fn free_of_the_screen() -> Option<Rect> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dots, mut down) = (96, 96);
    // SAFETY: questions about a screen, answered into what is given here.
    unsafe {
        let screen = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(screen, &mut about).ok().ok()?;
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dots, &mut down).ok()?;
    }
    let scale = dots.max(96) as f32 / 96.0;
    let free = Rect::from_min_max(Pos2::new(about.rcWork.left as f32, about.rcWork.top as f32), Pos2::new(about.rcWork.right as f32, about.rcWork.bottom as f32));
    (free.width() >= 320.0 && free.height() >= 240.0).then_some(free / scale)
}

// ---- Workspaces of the person's own ----------------------------------------------------

/// The workspaces saved, by name.
pub fn saved() -> Vec<(String, String)> {
    kept_text("saved").map_or_else(Vec::new, |text| listed(&text))
}

fn listed(text: &str) -> Vec<(String, String)> {
    let doc = wavy_core::json::parse(text.as_bytes());
    let Json::Array(list) = Json::read(&doc, doc.root()) else { return Vec::new() };
    list.iter().filter_map(Json::as_object).map(|o| (o.text("name").to_string(), o.text("layout").to_string())).filter(|(name, _)| !name.is_empty()).collect()
}

fn list_text(list: &[(String, String)]) -> String {
    let list: Vec<Json> = list
        .iter()
        .map(|(name, layout)| {
            let mut o = Object::new();
            o.insert("name", Json::String(name.as_str().into()));
            o.insert("layout", Json::String(layout.as_str().into()));
            Json::Object(o)
        })
        .collect();
    let mut text = Vec::new();
    wavy_core::project::value::write_array_text(&list, true, &mut text);
    String::from_utf8_lossy(&text).into_owned()
}

/// Those of `list` with `layout` under `name`, in place of one of that name.
fn with(mut list: Vec<(String, String)>, name: &str, layout: String) -> Vec<(String, String)> {
    match list.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        Some(had) => *had = (name.to_string(), layout),
        None => list.push((name.to_string(), layout)),
    }
    list
}

/// The panels as they are saved as the workspace `name`.
pub fn save(dock: &Dock, stack: &Drawers, places: &[(Tab, Rect)], name: &str) {
    settings::app_set("workspace", "saved", &V::from(list_text(&with(saved(), name, write(dock, stack, places)))));
}

fn delete(s: &mut State, name: &str) {
    let mut list = saved();
    list.retain(|(n, _)| n != name);
    settings::app_set("workspace", "saved", &V::from(list_text(&list)));
    s.status = format!("Workspace \"{name}\" deleted. The panels stay as they are.");
}

/// Window > Workspaces > My Workspaces: those saved, to pick, save again or
/// delete.
pub fn menu(ui: &mut egui::Ui, s: &mut State) {
    let list = saved();
    for (name, layout) in &list {
        if ui.button(name).clicked() {
            s.window_asks.push(WindowAsk::Saved(layout.clone(), name.clone()));
            ui.close();
        }
    }
    if list.is_empty() {
        ui.add_enabled(false, egui::Button::new("No workspaces saved yet"));
        return;
    }
    ui.separator();
    ui.menu_button("Save the Panels Over", |ui| {
        for (name, _) in &list {
            if ui.button(name).clicked() {
                s.window_asks.push(WindowAsk::SaveAs(name.clone()));
                ui.close();
            }
        }
    });
    ui.menu_button("Delete Workspace", |ui| {
        for (name, _) in &list {
            if ui.button(name).clicked() {
                delete(s, name);
                ui.close();
            }
        }
    });
}

/// Window > Workspaces > Save Workspace As...
pub fn ask_name(s: &mut State) {
    let list = saved();
    let name = (1..).map(|n| format!("My Workspace {n}")).find(|n| !list.iter().any(|(had, _)| had == n)).unwrap_or_default();
    s.dialogs.ask = Some(crate::dialogs::Ask::new("Save Workspace As", "Name the panels as they are arranged now:", &name, crate::dialogs::Then::SaveWorkspace));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panels kept, in the order they are named in KEPT.
    fn tabs(dock: &Dock) -> Vec<Tab> {
        KEPT.iter().flat_map(|k| dock.iter_all_tabs().filter(|(_, t)| **t == k.0).map(|(_, t)| *t)).collect()
    }

    /// An arrangement read back is the one written, floating panels and all;
    /// a script's panel is left to its script.
    #[test]
    fn an_arrangement_comes_back_as_it_was() {
        let align = Tab::Drawer(drawers::index("align").expect("there") as u8);
        let audio = Tab::Drawer(drawers::index("audio").expect("there") as u8);
        let mut dock = DockState::new(vec![Tab::Preview, Tab::Script(3)]);
        let tree = dock.main_surface_mut();
        let [left, panels] = tree.split_right(NodeIndex::root(), 0.7, vec![Tab::Panels, Tab::Controls]);
        tree[panels].set_tab_bar_hidden(true);
        let _ = tree[panels].get_leaf_mut().expect("a leaf").set_active_tab(1);
        let [top, _] = tree.split_below(left, 0.6, vec![Tab::Timeline]);
        tree.split_left(top, 0.25, vec![Tab::Script(4), audio]);
        // Drawers taken out of the Panels: one floating with the Project.
        dock.add_window(vec![Tab::Project, align]);
        let mut stack = Drawers::default();
        let k = |id: &str| drawers::index(id).expect("there");
        stack.stack(k("sway"), Some(k("info")));
        stack.put_away(k("tracker"));
        let places = [(Tab::Project, Rect::from_min_size(Pos2::new(50.0, 60.0), Vec2::new(300.0, 200.0)))];
        let text = write(&dock, &stack, &places);
        let Kept { dock: back, order, away } = read(&text).expect("reads");
        assert_eq!((order[0].as_str(), order[1].as_str(), order.len()), ("sway", "info", drawers::count()));
        assert_eq!(away, ["tracker"]);
        assert!(back.find_tab(&align).is_some_and(|at| !at.surface.is_main()));
        assert!(back.find_tab(&audio).is_some_and(|at| at.surface.is_main()));
        assert_eq!(tabs(&back), [Tab::Project, Tab::Preview, Tab::Controls, Tab::Timeline, Tab::Panels]);
        assert_eq!(back.iter_all_tabs().count(), 7, "none twice, no script's");
        let panels = back.find_tab(&Tab::Panels).expect("there");
        let leaf = back.leaf(panels.node_path()).expect("a leaf");
        assert_eq!(leaf.active.0, 1);
        assert!(back.main_surface()[panels.node].is_tab_bar_hidden());
        let Node::Horizontal(split) = &back.main_surface()[NodeIndex::root()] else { panic!("across first") };
        assert!((split.fraction - 0.7).abs() < 1e-3);
        stack.arrange(&order, &away);
        assert_eq!(write(&back, &stack, &places), text);
        assert!(text.contains(r#""place":[50"#), "{text}");
    }

    /// One kept while there were panels that are gone since (Scopes, Controls
    /// Board, History, Essential Graphics) opens without them, the rest as
    /// they were.
    #[test]
    fn an_arrangement_with_panels_gone_since_opens_without_them() {
        let text = r#"{"stack":["scopes","sway","board","info","history","essential"],"away":["history","align"],
            "main":{"split":"across","at":0.7,
                "first":{"split":"down","at":0.6,"first":{"tabs":["preview"]},"second":{"tabs":["essential"]}},
                "second":{"tabs":["scopes","panels","effectSetting"],"active":2}},
            "windows":[{"place":[1,2,300,200],"panels":{"tabs":["history"]}},{"place":[5,6,300,200],"panels":{"tabs":["board","project"]}}]}"#;
        let Kept { dock, order, away } = read(text).expect("reads");
        assert_eq!(tabs(&dock), [Tab::Project, Tab::Preview, Tab::Controls, Tab::Panels]);
        assert_eq!((dock.iter_all_tabs().count(), dock.iter_surfaces().count()), (4, 2), "no empty window left");
        let mut stack = Drawers::default();
        stack.arrange(&order, &away);
        let (order, away) = stack.arrangement();
        assert_eq!((order[0], order[1], order.len()), ("sway", "info", drawers::count()));
        assert_eq!(away, ["align"]);
    }

    #[test]
    fn what_is_not_an_arrangement_is_none() {
        assert!(read("").is_none() && read("[1]").is_none() && read(r#"{"main":{"tabs":["nothing"]}}"#).is_none());
        // One panel named twice is there once.
        let dock = read(r#"{"main":{"split":"down","at":9,"first":{"tabs":["preview"]},"second":{"tabs":["preview","timeline"],"active":7}}}"#).expect("reads").dock;
        assert_eq!(tabs(&dock), [Tab::Preview, Tab::Timeline]);
    }

    #[test]
    fn workspaces_are_kept_by_name() {
        let list = with(with(Vec::new(), "Edit", "a".into()), "Colour \"x\"", "b".into());
        let list = with(list, "edit", "c".into());
        assert_eq!(listed(&list_text(&list)), [("edit".to_string(), "c".to_string()), ("Colour \"x\"".to_string(), "b".to_string())]);
        assert_eq!(window_of("1200x700 maximized"), Some(Window { size: Vec2::new(1200.0, 700.0), maximized: true }));
        assert_eq!(window_of("10x10").map(|w| w.size), Some(Vec2::new(960.0, 600.0)));
        assert_eq!(window_of("wide"), None);
    }

    /// Whatever scale the interface is drawn at, the window opens as big as it was closed.
    #[test]
    fn the_window_is_kept_as_big_as_it_is() {
        for scale in [0.75, 1.0, 1.25, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_zoom_factor(scale);
            let info = egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 880.0) / scale)), native_pixels_per_point: Some(1.0), ..Default::default() };
            let raw = egui::RawInput { viewports: std::iter::once((egui::ViewportId::ROOT, info)).collect(), ..Default::default() };
            let mut now = None;
            // (The scale is taken up in the pass after it was asked for.)
            for _ in 0..2 {
                ctx.run_ui(raw.clone(), |ui| now = window_now(ui.ctx(), None)).textures_delta.clear();
            }
            let size = now.expect("a window").size;
            assert!((size - Vec2::new(1400.0, 880.0)).length() < 0.01, "{size} at {scale}");
        }
    }

    #[test]
    fn a_window_opens_where_all_of_it_is_seen() {
        let first = || egui::ViewportBuilder::default().with_inner_size([1440.0, 920.0]).with_min_inner_size([960.0, 600.0]);
        let on = |v, left: f32, w: f32, h: f32| {
            let v = seen_whole(v, Rect::from_min_size(Pos2::new(left, 0.0), Vec2::new(w, h)));
            (v.position.map(|p| [p.x, p.y]), v.inner_size.map(|s| [s.x, s.y]), v.min_inner_size.map(|s| [s.x, s.y]), v.maximized == Some(true))
        };
        let (whole, least) = (Some([1440.0, 920.0]), Some([960.0, 600.0]));
        // 1920 x 1080 with a taskbar below, or on the left.
        assert_eq!(on(first(), 0.0, 1920.0, 1032.0), (Some([232.0, 36.5]), whole, least, false));
        assert_eq!(on(first(), 60.0, 1860.0, 1080.0), (Some([262.0, 60.5]), whole, least, false));
        // A small laptop's 1366 x 768, and all of it drawn a quarter bigger.
        assert_eq!(on(first(), 0.0, 1366.0, 728.0), (None, Some([1350.0, 689.0]), least, true));
        assert_eq!(on(first(), 0.0, 1093.0, 582.0), (None, Some([1077.0, 543.0]), Some([960.0, 543.0]), true));
        // Closed maximized: so again.
        assert_eq!(on(first().with_maximized(true), 0.0, 1920.0, 1032.0), (None, whole, least, true));
    }
}
