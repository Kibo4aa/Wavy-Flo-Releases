//! The viewer's layouts -- View > Switch View Layout, as After Effects has
//! "1 View", "2 Views" and "4 Views": the Main looked at from several sides at
//! once, each in a pane with its own 3D View, zoom and pan.
//!
//! One pane is the one worked in, the active pane. It is the viewer as it ever
//! was -- its tools, its marks, the frames the preview's worker draws for it --
//! only in its share of the room, so everything the viewer does goes on in it
//! unchanged. The others are looked at: their pictures are drawn on a worker of
//! their own (on the window's thread where there is none, as in a screenshot's
//! run), and a press on one makes it the active pane: what the viewer holds
//! (its side, zoom, pan and picture) and what that pane holds change places.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2};
use tiny_skia::Pixmap;
use wavy_core::project::Scene;
use wavy_core::view3d;
use wavy_script::V;

use crate::app::State;
use crate::preview::{self, SideView};
use crate::previewwork::{scaled, Ask, Key, Want, Worker, JOBS};
use crate::theme;
use crate::touch::small::Held as _;

/// The strip of dark between two panes.
const GAP: f32 = 2.0;

/// How the viewer is divided (View > Switch View Layout). The first pane is
/// the large one where there is one, and the pane a layout starts in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// 1 View: the viewer as ever.
    #[default]
    One,
    /// 2 Views -- Horizontal: side by side.
    TwoSide,
    /// 2 Views -- Vertical: one over the other.
    TwoStacked,
    /// 4 Views: two by two.
    Four,
    /// 4 Views -- Left: a large pane with three small ones down its left.
    FourLeft,
    /// 4 Views -- Right: a large pane with three small ones down its right.
    FourRight,
}

impl Layout {
    pub const ALL: [Layout; 6] = [Layout::One, Layout::TwoSide, Layout::TwoStacked, Layout::Four, Layout::FourLeft, Layout::FourRight];

    /// As After Effects names it.
    pub fn name(self) -> &'static str {
        match self {
            Layout::One => "1 View",
            Layout::TwoSide => "2 Views \u{2013} Horizontal",
            Layout::TwoStacked => "2 Views \u{2013} Vertical",
            Layout::Four => "4 Views",
            Layout::FourLeft => "4 Views \u{2013} Left",
            Layout::FourRight => "4 Views \u{2013} Right",
        }
    }

    /// How many panes it has.
    pub fn count(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::TwoSide | Layout::TwoStacked => 2,
            Layout::Four | Layout::FourLeft | Layout::FourRight => 4,
        }
    }

    /// The number the choice is kept as.
    pub fn index(self) -> i32 {
        Layout::ALL.iter().position(|&l| l == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Layout {
        usize::try_from(i).ok().and_then(|i| Layout::ALL.get(i).copied()).unwrap_or_default()
    }

    /// The layout a flag or a script names: the start of its name ("4",
    /// "4 views - left"), or words that are all in it ("2 vertical").
    pub fn named(text: &str) -> Option<Layout> {
        let flat = |t: &str| t.trim().to_lowercase().replace('\u{2013}', "-");
        let wanted = flat(text);
        if wanted.is_empty() {
            return None;
        }
        if let Some(layout) = Layout::ALL.iter().copied().find(|l| flat(l.name()).starts_with(&wanted)) {
            return Some(layout);
        }
        let words: Vec<&str> = wanted.split_whitespace().filter(|w| *w != "-").collect();
        Layout::ALL.iter().copied().find(|l| {
            let name = flat(l.name());
            words.iter().all(|w| name.contains(w))
        })
    }

    /// The 3D View each pane starts as, After Effects' own: 4 Views are the
    /// Active Camera, Top, Right and Front.
    fn starts(self) -> &'static [usize] {
        match self {
            Layout::One => &[0],
            Layout::TwoSide | Layout::TwoStacked => &[0, view3d::CUSTOM],
            Layout::Four => &[0, 2, 5, 1],
            Layout::FourLeft | Layout::FourRight => &[0, 2, 1, 5],
        }
    }

    /// The views the panes after the first take when the first is looking
    /// from `current`: the layout's own, leaving that one out.
    fn companions(self, current: usize) -> Vec<usize> {
        let mut rest = self.starts().to_vec();
        if let Some(at) = rest.iter().position(|&v| v == current) {
            rest.remove(at);
        }
        rest.truncate(self.count() - 1);
        rest
    }

    /// The panes in `area`, a strip of dark between them, on whole points.
    pub fn rects(self, area: Rect) -> Vec<Rect> {
        self.rects_gapped(area, GAP, true)
    }

    fn rects_gapped(self, area: Rect, gap: f32, whole: bool) -> Vec<Rect> {
        let (across, down) = ((area.min.x, area.max.x), (area.min.y, area.max.y));
        let cell = |x: (f32, f32), y: (f32, f32)| Rect::from_min_max(Pos2::new(x.0, y.0), Pos2::new(x.1, y.1));
        // The small panes' column: a little over a quarter of the width.
        let column = ((area.width() - gap) * 0.28).round().max(1.0);
        match self {
            Layout::One => vec![area],
            Layout::TwoSide => parts(across, 2, gap, whole).into_iter().map(|x| cell(x, down)).collect(),
            Layout::TwoStacked => parts(down, 2, gap, whole).into_iter().map(|y| cell(across, y)).collect(),
            Layout::Four => {
                let (xs, ys) = (parts(across, 2, gap, whole), parts(down, 2, gap, whole));
                vec![cell(xs[0], ys[0]), cell(xs[1], ys[0]), cell(xs[0], ys[1]), cell(xs[1], ys[1])]
            }
            Layout::FourLeft | Layout::FourRight => {
                let left = self == Layout::FourLeft;
                let (small, big) = if left { ((across.0, across.0 + column), (across.0 + column + gap, across.1)) } else { ((across.1 - column, across.1), (across.0, across.1 - column - gap)) };
                let mut out = vec![cell(big, down)];
                out.extend(parts(down, 3, gap, whole).into_iter().map(|y| cell(small, y)));
                out
            }
        }
    }
}

/// `from..to` in `n` parts with `gap` between them, the boundaries on whole
/// points where `whole`.
fn parts((from, to): (f32, f32), n: usize, gap: f32, whole: bool) -> Vec<(f32, f32)> {
    let each = ((to - from) - gap * (n as f32 - 1.0)) / n as f32;
    let snap = |v: f32| if whole { v.round() } else { v };
    let mut out = Vec::with_capacity(n);
    let mut at = from;
    for k in 0..n {
        let end = if k + 1 == n { to } else { snap(from + (each + gap) * (k as f32 + 1.0) - gap) };
        out.push((at, end));
        at = end + gap;
    }
    out
}

/// A pane that is not the one worked in: where it looks from, its zoom and
/// pan, and the picture last drawn for it. (The pane worked in keeps all of
/// that in the viewer itself.)
#[derive(Default)]
pub struct Pane {
    pub side: SideView,
    pub zoom: f32,
    pub pan: Vec2,
    /// The picture drawn, what it is of, and how it was put on the card.
    pixmap: Option<Arc<Pixmap>>,
    drawn: Option<Key>,
    picture: Option<egui::TextureHandle>,
    /// The viewer's exposure and channel the card's picture shows it with.
    looked: Option<(u64, u8)>,
    /// A picture asked of the worker and not back yet, and when it was asked.
    asked: bool,
    asked_at: Option<Instant>,
    /// What was asked when the picture shown was.
    shown_seq: u64,
    /// The Main as it was aimed for this side, for the marks over it.
    shown: Option<Box<Scene>>,
}

impl Pane {
    fn of(view: usize) -> Pane {
        let mut pane = Pane { zoom: 1.0, ..Pane::default() };
        pane.side.view = view.min(view3d::COUNT - 1);
        pane
    }

    fn take(&mut self, picture: Arc<Pixmap>, key: Key, seq: u64) {
        self.pixmap = Some(picture);
        self.drawn = Some(key);
        self.looked = None;
        self.shown_seq = seq;
    }
}

/// The viewer's layout and the panes of it.
#[derive(Default)]
pub struct Panes {
    pub layout: Layout,
    /// Which pane the viewer itself is: the one worked in.
    pub active: usize,
    slots: [Pane; 4],
    /// Draws the other panes' pictures; none with 1 View, or where the preview
    /// has none.
    worker: Option<Worker>,
    seq: u64,
    /// What the Main frames from a side, found once for all the panes: what
    /// it was found for, and it.
    pub fresh: Option<(u64, view3d::ViewBox)>,
}

impl Panes {
    /// The layout last chosen, its panes as it starts them.
    pub fn kept() -> Panes {
        let layout = match wavy_script::settings::app_get("preview", "viewLayout") {
            V::Int(i) => Layout::from_index(i),
            V::Num(n) => Layout::from_index(n as i32),
            V::Str(t) => Layout::from_index(t.to_string().trim().parse().unwrap_or(0)),
            _ => Layout::One,
        };
        let mut panes = Panes::default();
        panes.start(layout, 0);
        panes
    }

    /// `layout` with the first pane looking from `current` and the others from
    /// the views the layout starts them in.
    fn start(&mut self, layout: Layout, current: usize) {
        self.layout = layout;
        self.active = 0;
        for slot in &mut self.slots {
            *slot = Pane::default();
        }
        for (i, view) in layout.companions(current).into_iter().enumerate() {
            self.slots[i + 1] = Pane::of(view);
        }
        // What the worker was asked for the panes of the layout left is older
        // than any of these.
        self.seq += 1;
        for slot in &mut self.slots {
            slot.shown_seq = self.seq << 3;
        }
        if layout == Layout::One {
            self.worker = None;
        }
    }

    /// The 3D View of pane `index` (the one worked in is the viewer's).
    pub fn view_of(&self, index: usize, viewer: &SideView) -> usize {
        if index == self.active {
            viewer.view
        } else {
            self.slots.get(index).map_or(0, |p| p.side.view)
        }
    }
}

/// Whether `layout` is the one in force.
pub fn is_layout(s: &State, layout: Layout) -> bool {
    s.panes.layout == layout
}

/// View > Switch View Layout: the layout taken and kept for the next run.
pub fn set_layout(s: &mut State, layout: Layout) {
    choose(s, layout);
    // (A test leaves the person's settings alone.)
    #[cfg(not(test))]
    wavy_script::settings::app_set("preview", "viewLayout", &V::Int(layout.index()));
}

/// The layout taken, not kept: the view being looked at stays the first
/// pane's, and the others start as the layout starts them.
pub fn choose(s: &mut State, layout: Layout) {
    if s.panes.layout == layout {
        return;
    }
    leave_the_pane(s);
    let current = s.viewer.side.view;
    s.panes.start(layout, current);
    s.status = if layout == Layout::One {
        "1 View: the viewer shows one view again.".into()
    } else {
        format!("{}: click a view to work in it (the blue one is the one worked in); the 3D View menu under the viewer, or View > 3D View, sets where it looks from.", layout.name())
    };
}

/// What was held in the pane left: a drag across a side, a press, a mark.
fn leave_the_pane(s: &mut State) {
    crate::sideview::release(s);
    s.viewer.drag = None;
    s.viewer.held = false;
    s.viewer.hover = None;
    s.viewer.snap = (None, None);
    s.viewer.side.turning = None;
    s.live.gesture = None;
    s.pointer_info = None;
}

/// The viewer's picture and where it looks from belong to the pane that was
/// worked in; pane `to` is put in their place.
fn activate(ctx: &egui::Context, s: &mut State, to: usize) {
    let from = s.panes.active;
    if to == from || to >= s.panes.layout.count() {
        return;
    }
    leave_the_pane(s);
    s.panes.seq += 1;
    // Whatever was asked for it before is older than the picture it keeps.
    let mark = (s.panes.seq << 3) | from as u64;
    let leaving = Pane {
        side: s.viewer.side,
        zoom: s.viewer.zoom,
        pan: s.viewer.pan,
        pixmap: s.shown_frame.take(),
        drawn: s.drawn.take(),
        shown_seq: mark,
        shown: s.viewer.side_shown.take(),
        ..Pane::default()
    };
    let coming = std::mem::take(&mut s.panes.slots[to]);
    s.panes.slots[from] = leaving;
    s.panes.active = to;
    s.viewer.side = coming.side;
    s.viewer.zoom = if coming.zoom > 0.0 { coming.zoom } else { 1.0 };
    s.viewer.pan = coming.pan;
    s.viewer.side_shown = coming.shown;
    s.viewer.focused = true;
    // The frames the old worker was drawing, and those held ahead for playback,
    // were for the pane left.
    s.live.held.clear();
    s.live.shown_seq = s.live.seq;
    match (coming.pixmap, coming.drawn) {
        (Some(pixmap), Some(key)) => preview::upload(ctx, s, pixmap, key),
        _ => {
            s.picture = None;
            s.shown_frame = None;
            s.drawn = None;
        }
    }
    ctx.request_repaint();
}

/// The panes in `area`: the one worked in as the viewer, the others looked
/// at. Gives the size of the pane worked in.
pub fn show(ui: &mut egui::Ui, s: &mut State, area: Rect) -> Vec2 {
    let rects = s.panes.layout.rects(area);
    let active = s.panes.active.min(rects.len() - 1);
    s.panes.active = active;
    ui.painter().rect_filled(area, 0.0, theme::hex(0x0A0A0A));
    // The pane worked in: the viewer, in its share of the room.
    let mut worked = ui.new_child(egui::UiBuilder::new().max_rect(rects[active]).layout(egui::Layout::top_down(egui::Align::Min)));
    worked.set_clip_rect(rects[active].intersect(ui.clip_rect()));
    preview::plate(&mut worked, s);
    // The others, with the pictures that came for them put up.
    collect(s);
    let mut pressed = None;
    for (i, rect) in rects.iter().enumerate() {
        if i != active && look_at(ui, s, i, *rect) {
            pressed = Some(i);
        }
    }
    // Which view each is, and which is worked in.
    for (i, rect) in rects.iter().enumerate() {
        let painter = ui.painter_at(*rect);
        let view = s.panes.view_of(i, &s.viewer.side);
        label(&painter, *rect, view3d::NAMES[view.min(view3d::COUNT - 1)], i == active);
        let (width, ink) = if i == active { (2.0, theme::HIGHLIGHT()) } else { (1.0, theme::hex(0x2E2E2E)) };
        painter.rect_stroke(*rect, 0.0, Stroke::new(width, ink), StrokeKind::Inside);
    }
    // A press on a pane makes it the one worked in, from the next frame.
    if let Some(i) = pressed {
        activate(ui.ctx(), s, i);
    }
    rects[active].size()
}

/// A pane's name in its corner.
fn label(painter: &egui::Painter, rect: Rect, name: &str, active: bool) {
    let text = painter.layout_no_wrap(name.to_string(), FontId::proportional(10.5), Color32::from_rgb(236, 236, 236));
    let at = Rect::from_min_size(rect.min + Vec2::new(4.0, 2.0), Vec2::new(text.size().x + 22.0, text.size().y + 2.0));
    painter.rect_filled(at, 4.0, Color32::from_black_alpha(150));
    painter.circle_filled(Pos2::new(at.left() + 8.0, at.center().y), 3.0, if active { theme::HIGHLIGHT() } else { theme::hex(0x6A6D78) });
    painter.galley(Pos2::new(at.left() + 15.0, at.center().y - text.size().y / 2.0), text, Color32::WHITE);
}

/// The pictures the worker has drawn, to the panes they were drawn for.
fn collect(s: &mut State) {
    let Some(worker) = s.panes.worker.as_mut() else { return };
    for drawn in worker.collect() {
        let index = (drawn.seq & 7) as usize;
        let Some(slot) = s.panes.slots.get_mut(index) else { continue };
        slot.asked = false;
        // Not for the pane worked in, nor one a layout no longer has, nor older
        // than the picture it shows.
        if index == s.panes.active || index >= s.panes.layout.count() || drawn.seq <= slot.shown_seq {
            continue;
        }
        slot.take(drawn.picture, drawn.key, drawn.seq);
    }
}

/// A pane looked at: its picture kept up to date and drawn, with its marks.
/// True when it was pressed.
fn look_at(ui: &mut egui::Ui, s: &mut State, index: usize, rect: Rect) -> bool {
    let mut pane = std::mem::take(&mut s.panes.slots[index]);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::hex(0x121212));
    if pane.zoom <= 0.0 {
        pane.zoom = 1.0;
    }
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let id = ui.make_persistent_id(("view pane", index));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    // The wheel zooms it about the pointer, the middle button drags it.
    if let Some(two) = crate::touch::two_fingers(ui, rect) {
        preview::held_by_two(&mut pane.zoom, &mut pane.pan, rect, &two);
    } else if response.hovered() {
        let (wheel, pointer) = preview::wheel_notches(ui);
        if wheel != 0.0 {
            preview::zoom_about(&mut pane.zoom, &mut pane.pan, rect, pointer, wheel);
        }
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        pane.pan += response.drag_delta();
    }
    let plate = preview::plate_in(rect, (f64::from(s.scene.width), h), pane.zoom, pane.pan);
    keep_up(ui.ctx(), s, index, &mut pane, plate);
    texture(ui.ctx(), s, index, &mut pane);
    // Behind the picture: the checkerboard where it is clear, or the Main's background.
    if s.viewer.shows.transparency {
        let tile = preview::checker(ui.ctx(), s);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(plate.width() / 20.0, plate.height() / 20.0));
        painter.image(tile, plate, uv, Color32::WHITE);
    } else {
        let [r, g, b, _] = s.scene.background.rgba_f();
        painter.rect_filled(plate, 0.0, Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8));
    }
    if let Some(texture) = &pane.picture {
        painter.image(texture.id(), plate, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    }
    painter.rect_stroke(plate, 0.0, Stroke::new(1.0, theme::RULE()), StrokeKind::Outside);
    let to_screen = |x: f64, y: f64| Pos2::new(plate.left() + (x / w) as f32 * plate.width(), plate.top() + (y / h) as f32 * plate.height());
    let clip = painter.with_clip_rect(rect);
    if pane.side.view != 0 {
        if let Some(shown) = pane.shown.as_deref() {
            crate::viewmarks::marks(&clip, s, shown, &to_screen);
        }
    } else {
        outline_picked(s, &clip, &to_screen);
        crate::viewmarks::lamps(&clip, s, &to_screen);
    }
    response.held_menu(|ui| menu(ui, &mut pane));
    let pressed = response.hovered() && ui.input(|i| i.pointer.primary_pressed());
    s.panes.slots[index] = pane;
    pressed
}

/// The picked layers' outlines in a view through the camera.
fn outline_picked(s: &mut State, clip: &egui::Painter, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    if !s.viewer.shows.layer_box {
        return;
    }
    let picked: Vec<usize> = s.picked.iter().copied().chain(s.chosen).filter(|&i| i < s.scene.layers.len()).collect();
    let frame = s.scene.frame;
    let Some(renderer) = s.renderer.as_mut() else { return };
    for i in picked {
        let outline = renderer.outline_in_main(&s.scene, i, frame);
        if outline.len() < 3 {
            continue;
        }
        let points: Vec<Pos2> = outline.iter().map(|&(x, y)| to_screen(x, y)).collect();
        clip.add(Shape::closed_line(points.clone(), Stroke::new(3.0, Color32::from_black_alpha(120))));
        clip.add(Shape::closed_line(points, Stroke::new(1.2, theme::HIGHLIGHT())));
    }
}

/// A pane's right-click menu: where it looks from.
fn menu(ui: &mut egui::Ui, pane: &mut Pane) {
    for (view, name) in view3d::NAMES.iter().enumerate() {
        if crate::menus::tick_button(ui, name, "", pane.side.view == view, true).clicked() {
            if pane.side.view != view {
                pane.side.look_from(view);
            }
            ui.close();
        }
    }
}

/// The pane's picture put on the card, as the viewer's exposure and channel
/// show it.
fn texture(ctx: &egui::Context, s: &State, index: usize, pane: &mut Pane) {
    let looks = (s.viewer.shows.exposure.to_bits(), s.viewer.shows.channel);
    if pane.looked == Some(looks) {
        return;
    }
    let Some(pixmap) = pane.pixmap.as_ref() else { return };
    let mut image = egui::ColorImage::from_rgba_premultiplied([pixmap.width() as usize, pixmap.height() as usize], pixmap.data());
    crate::viewbar::looked(&mut image, s.viewer.shows.exposure, s.viewer.shows.channel);
    match &mut pane.picture {
        Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
        None => pane.picture = Some(ctx.load_texture(format!("pane {index}"), image, egui::TextureOptions::LINEAR)),
    }
    pane.looked = Some(looks);
}

/// The pane's picture brought up to date: asked of the worker for the frame,
/// the size and the edits now, one at a time, coarser while playing or while
/// something is dragged so that it keeps up.
fn keep_up(ctx: &egui::Context, s: &mut State, index: usize, pane: &mut Pane, plate: Rect) {
    s.renderer_ready();
    let ppp = ctx.pixels_per_point();
    let wanted = [((plate.width() * ppp) as usize).clamp(1, s.scene.width.max(1) as usize), ((plate.height() * ppp) as usize).clamp(1, s.scene.height.max(1) as usize)];
    let full = preview::render_size(s, wanted);
    let busy = s.playing.is_some() || ctx.dragged_id().is_some();
    let size = if busy { scaled(full, 0.5) } else { full };
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    let arrived = s.media.arrived.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    let arrived = 0;
    let stamp = s.live.stamp(s.changes, pane.side.stamp(), &s.group, s.draft);
    let key: Key = (s.scene.frame, size, stamp, arrived);
    // Up to date: the frame and the edits, drawn at least this big.
    if pane.drawn.is_some_and(|k| k.0 == key.0 && k.2 == key.2 && k.3 == key.3 && k.1[0] >= key.1[0]) {
        return;
    }
    // One at a time: what is under way is waited for, then the latest asked.
    if pane.asked {
        return;
    }
    // Busy, the pane takes no more than a picture in a sixtieth of a second, so
    // that the pane worked in has the cores.
    const PAUSE: Duration = Duration::from_millis(60);
    if busy && pane.asked_at.is_some_and(|t| t.elapsed() < PAUSE) {
        ctx.request_repaint_after(PAUSE);
        return;
    }
    if s.panes.worker.is_none() && s.live.worker.is_some() {
        s.panes.worker = Worker::start(ctx.clone(), &s.live.pictures, JOBS);
    }
    let job = match s.panes.worker.as_ref() {
        Some(w) => match w.free(JOBS, false) {
            Some(job) => Some(job),
            None => return,
        },
        None => None,
    };
    let mut side = pane.side;
    let viewed = preview::viewed_from(s, &mut side, false);
    pane.side = side;
    pane.shown = viewed.clone().filter(|_| side.view != 0).map(Box::new);
    let mut scene = viewed.unwrap_or_else(|| s.scene.clone());
    scene.frame = key.0;
    let cap = usize::from(busy);
    s.panes.seq += 1;
    let seq = (s.panes.seq << 3) | index as u64;
    pane.asked_at = Some(Instant::now());
    let renderer = s.renderer.as_mut().expect("made above");
    match (job, s.panes.worker.as_mut()) {
        (Some(job), Some(worker)) => {
            let ask = Ask { want: Want::Play, behind: false, stop: Arc::default(), ready: Vec::new(), key, scene: Arc::new(scene), packs: renderer.packs().clone(), footage: renderer.footage.clone(), blur_cap: cap, files: s.live.files, seq, over: None, region: None };
            worker.ask(job, ask);
            pane.asked = true;
        }
        _ => {
            // On the window's thread, where there is no worker.
            renderer.set_blur_cap(cap);
            let picture = renderer.render(&scene, key.0, size[0] as u32, size[1] as u32);
            renderer.set_blur_cap(0);
            pane.take(Arc::new(picture), key, seq);
        }
    }
}

// ---- The controls under the viewer --------------------------------------------------------

/// What the bar under the viewer has room for after its other controls and
/// the timecode, with `free` points left between them and `gap` between
/// controls: (the 3D View popup, the layout button). The layout button comes
/// first, and the 3D View, which View > 3D View and F10 to F12 reach as well,
/// goes when there is not room for both.
pub(crate) fn footer_room(free: f32, gap: f32) -> (bool, bool) {
    let layout = free >= LAYOUT_BUTTON + gap;
    (layout && free >= VIEW_POPUP + gap + LAYOUT_BUTTON + gap, layout)
}

/// Wide enough for the longest view's name, so it is never wider than this.
pub(crate) const VIEW_POPUP: f32 = 108.0;
pub(crate) const LAYOUT_BUTTON: f32 = 44.0;

/// The 3D View and the Select view layout popups of the bar under the viewer,
/// those `footer_room` found room for.
pub fn footer_controls(ui: &mut egui::Ui, s: &mut State, (three_d, layout): (bool, bool)) {
    if three_d {
        view_popup(ui, s);
    }
    if layout {
        layout_button(ui, s);
    }
}

/// The 3D View popup: where the pane worked in looks from.
fn view_popup(ui: &mut egui::Ui, s: &mut State) {
    let view = s.viewer.side.view.min(view3d::COUNT - 1);
    let mut picked = None;
    egui::ComboBox::from_id_salt("preview 3d view")
        .width(VIEW_POPUP)
        .selected_text(RichText::new(view3d::NAMES[view]).size(11.0))
        .show_ui(ui, |ui| {
            for (v, name) in view3d::NAMES.iter().enumerate() {
                if ui.selectable_label(v == view, *name).clicked() {
                    picked = Some(v);
                }
            }
        })
        .response
        .on_hover_text("3D View: where the viewer looks at the Main from. Active Camera (F12) is the Main as it renders; Front (F10), Top (F11), Bottom, Left, Right and Back are the sides, and the Custom View is turned with the Camera tool. It is the view of the pane worked in. View > 3D View has them too.");
    if let Some(v) = picked.filter(|&v| v != view) {
        crate::cameracmds::show_three_d_view(s, v);
    }
}

/// The layout's button, and the list of layouts it opens.
fn layout_button(ui: &mut egui::Ui, s: &mut State) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(LAYOUT_BUTTON, 20.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), response.id.with("layouts"));
    let (fill, line) = if open { (0x1D2C44, 0x2D8CFF) } else if response.hovered() { (0x2E3038, 0x434652) } else { (0x26272D, 0x33353D) };
    if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on: false, hovered: response.hovered() || open, down: false });
    } else {
        ui.painter().rect(rect, 3.0, theme::hex(fill), Stroke::new(1.0, theme::hex(line)), StrokeKind::Inside);
    }
    let ink = if response.hovered() || open { Color32::WHITE } else { theme::hex(0xB6BAC8) };
    pictogram(ui.painter(), Rect::from_center_size(rect.center() - Vec2::new(5.0, 0.0), Vec2::new(20.0, 12.0)), s.panes.layout, ink);
    let c = Pos2::new(rect.right() - 8.0, rect.center().y);
    if theme::classic() {
        theme::list_arrow(ui.painter(), c, ink);
    } else {
        ui.painter().add(Shape::line(vec![c + Vec2::new(-3.0, -1.5), c + Vec2::new(0.0, 1.5), c + Vec2::new(3.0, -1.5)], Stroke::new(1.0, ink)));
    }
    let mut picked = None;
    egui::Popup::from_toggle_button_response(&response)
        .id(response.id.with("layouts"))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .frame(egui::Frame::new().fill(theme::hex(0x222326)).stroke(Stroke::new(1.0, theme::hex(0x34363D))).corner_radius(theme::pick(0.0, 6.0)).inner_margin(4.0))
        .show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(196.0);
            for layout in Layout::ALL {
                let (r, row) = ui.allocate_exact_size(Vec2::new(196.0, 26.0), Sense::click());
                let on = s.panes.layout == layout;
                if row.hovered() {
                    ui.painter().rect_filled(r.shrink2(Vec2::new(0.0, 1.0)), 4.0, theme::hex(0x30323A));
                }
                let ink = if on || row.hovered() { Color32::WHITE } else { theme::hex(0xB6BAC8) };
                pictogram(ui.painter(), Rect::from_min_size(Pos2::new(r.left() + 8.0, r.center().y - 7.0), Vec2::new(26.0, 14.0)), layout, ink);
                ui.painter().text(Pos2::new(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, layout.name(), FontId::proportional(12.0), if on || row.hovered() { Color32::WHITE } else { theme::hex(0xD2D6E0) });
                if on {
                    let at = Pos2::new(r.right() - 12.0, r.center().y);
                    ui.painter().add(Shape::line(vec![at + Vec2::new(-3.5, 0.0), at + Vec2::new(-1.0, 2.6), at + Vec2::new(3.8, -2.8)], Stroke::new(1.5, theme::hex(0xC3C8D2))));
                }
                if row.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    picked = Some(layout);
                }
            }
        });
    response.on_hover_text(format!("Select view layout: {}. 1 View, 2 Views or 4 Views, to look at the Main from several sides at once. Click a view to work in it. View > Switch View Layout has them too.", s.panes.layout.name()));
    if let Some(layout) = picked {
        set_layout(s, layout);
    }
}

/// A layout drawn small: its panes, the first the brightest.
fn pictogram(painter: &egui::Painter, rect: Rect, layout: Layout, ink: Color32) {
    for (i, r) in layout.rects_gapped(rect, 1.5, false).into_iter().enumerate() {
        let alpha = if i == 0 { 0.95 } else { 0.4 };
        painter.rect_filled(r, 1.0, ink.gamma_multiply(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Window;

    fn area() -> Rect {
        Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(900.0, 500.0))
    }

    /// A bar too narrow for its two popups keeps the layout's first, then
    /// loses that too, and never claims room it has not got.
    #[test]
    fn a_narrow_bar_drops_the_3d_view_then_the_layout() {
        assert_eq!(footer_room(200.0, 7.0), (true, true));
        assert_eq!(footer_room(166.0, 7.0), (true, true));
        assert_eq!(footer_room(165.0, 7.0), (false, true));
        assert_eq!(footer_room(51.0, 7.0), (false, true));
        assert_eq!(footer_room(50.0, 7.0), (false, false));
        assert_eq!(footer_room(-30.0, 7.0), (false, false));
    }

    /// Every layout fills its room: the panes are inside it, never over one
    /// another, and what is not theirs is the strips between them.
    #[test]
    fn the_panes_tile_the_room() {
        for layout in Layout::ALL {
            let rects = layout.rects(area());
            assert_eq!(rects.len(), layout.count(), "{layout:?}");
            for (i, r) in rects.iter().enumerate() {
                assert!(r.width() > 50.0 && r.height() > 50.0, "{layout:?} {i}: {r:?}");
                assert!(area().contains_rect(*r), "{layout:?} {i}: {r:?}");
                for other in &rects[..i] {
                    assert!(!r.intersects(*other), "{layout:?}: {r:?} over {other:?}");
                }
            }
            // Together with the strips between them, the whole room.
            let panes: f32 = rects.iter().map(|r| r.width() * r.height()).sum();
            let room = area().width() * area().height();
            let strips = match layout {
                Layout::One => 0.0,
                Layout::TwoSide => GAP * 500.0,
                Layout::TwoStacked => GAP * 900.0,
                Layout::Four => GAP * 500.0 + GAP * 900.0 - GAP * GAP,
                Layout::FourLeft | Layout::FourRight => {
                    let small = rects[1].width();
                    GAP * 500.0 + 2.0 * GAP * small
                }
            };
            assert!((room - panes - strips).abs() < 1.0, "{layout:?}: {room} - {panes} - {strips}");
        }
    }

    /// The large pane is the first, with the small ones in a column on the side
    /// the name says.
    #[test]
    fn four_views_left_and_right_keep_the_large_pane_first() {
        let left = Layout::FourLeft.rects(area());
        let right = Layout::FourRight.rects(area());
        assert!(left[0].width() > 2.0 * left[1].width() && left[0].left() > left[1].left());
        assert!(right[0].width() > 2.0 * right[1].width() && right[0].right() < right[1].right());
        // The small ones one above the next.
        assert!(left[1].bottom() < left[2].top() && left[2].bottom() < left[3].top());
        // 4 Views: two by two, the first at the top left.
        let four = Layout::Four.rects(area());
        assert!(four[0].right() < four[1].left() && four[0].bottom() < four[2].top() && four[3].min == Pos2::new(four[1].left(), four[2].top()));
    }

    #[test]
    fn layouts_are_named_numbered_and_found_by_name() {
        for layout in Layout::ALL {
            assert_eq!(Layout::from_index(layout.index()), layout);
        }
        assert_eq!(Layout::from_index(99), Layout::One);
        assert_eq!(Layout::named("4 Views"), Some(Layout::Four));
        assert_eq!(Layout::named("4"), Some(Layout::Four));
        assert_eq!(Layout::named("1"), Some(Layout::One));
        assert_eq!(Layout::named("2"), Some(Layout::TwoSide));
        assert_eq!(Layout::named("4 views - left"), Some(Layout::FourLeft));
        assert_eq!(Layout::named("4 left"), Some(Layout::FourLeft));
        assert_eq!(Layout::named("2 vertical"), Some(Layout::TwoStacked));
        assert_eq!(Layout::named("2 views \u{2013} h"), Some(Layout::TwoSide));
        assert_eq!(Layout::named("nine"), None);
        assert_eq!(Layout::named(" "), None);
        assert_eq!(Layout::Four.name(), "4 Views");
    }

    /// The panes start as After Effects starts them, and the view being looked
    /// at stays the first pane's.
    #[test]
    fn a_layout_starts_its_panes_with_the_view_looked_at_first() {
        let mut s = State::for_tests();
        choose(&mut s, Layout::Four);
        let views = |s: &State| (0..4).map(|i| s.panes.view_of(i, &s.viewer.side)).collect::<Vec<_>>();
        // Active Camera, Top, Right, Front.
        assert_eq!(views(&s), [0, 2, 5, 1]);
        choose(&mut s, Layout::TwoSide);
        assert_eq!((s.panes.layout, s.panes.active, views(&s)[..2].to_vec()), (Layout::TwoSide, 0, vec![0, view3d::CUSTOM]));
        // Looking from the Top, and another layout: the Top stays first, and the
        // others are what the layout starts, without a second Top.
        crate::cameracmds::show_three_d_view(&mut s, 2);
        choose(&mut s, Layout::Four);
        assert_eq!(views(&s), [2, 0, 5, 1]);
        // A view none of the starts has still takes the first pane.
        crate::cameracmds::show_three_d_view(&mut s, 4);
        choose(&mut s, Layout::FourLeft);
        assert_eq!(views(&s), [4, 0, 2, 1]);
        choose(&mut s, Layout::One);
        assert_eq!((s.panes.layout, s.viewer.side.view), (Layout::One, 4));
    }

    /// Making a pane the one worked in: the viewer's side, zoom, pan and
    /// picture change places with the pane's, and back again.
    #[test]
    fn working_in_another_pane_swaps_it_with_the_viewer() {
        let mut s = State::for_tests();
        let ctx = egui::Context::default();
        choose(&mut s, Layout::Four);
        s.viewer.zoom = 2.0;
        s.viewer.pan = Vec2::new(5.0, 6.0);
        s.panes.slots[2].zoom = 0.5;
        s.panes.slots[2].pan = Vec2::new(-3.0, 4.0);
        activate(&ctx, &mut s, 2);
        assert_eq!((s.panes.active, s.viewer.side.view, s.viewer.zoom, s.viewer.pan), (2, 5, 0.5, Vec2::new(-3.0, 4.0)));
        assert_eq!((s.panes.slots[0].side.view, s.panes.slots[0].zoom, s.panes.slots[0].pan), (0, 2.0, Vec2::new(5.0, 6.0)));
        // The view the viewer looks from is the pane's: View > 3D View sets it.
        crate::cameracmds::show_three_d_view(&mut s, 3);
        activate(&ctx, &mut s, 0);
        assert_eq!((s.panes.active, s.viewer.side.view, s.viewer.zoom), (0, 0, 2.0));
        assert_eq!(s.panes.slots[2].side.view, 3);
        // Where there is no pane, nothing changes.
        activate(&ctx, &mut s, 7);
        assert_eq!(s.panes.active, 0);
    }

    /// The window of the viewer on its own, with 4 Views: each pane has its
    /// picture, the pane worked in is the viewer's, and a press on another makes
    /// it the one worked in.
    #[test]
    fn four_views_each_drawn_and_a_press_chooses() {
        let mut s = State::for_tests();
        crate::edit::add_layer(&mut s.scene, "rect", &wavy_core::project::Wtf8::new()).expect("a rectangle");
        choose(&mut s, Layout::Four);
        let mut window = Window(egui::Context::default(), 0.0);
        for _ in 0..4 {
            window.frame(&mut s, Vec::new());
        }
        assert!(s.picture.is_some() && s.drawn.is_some(), "the pane worked in has its picture");
        for i in 1..4 {
            let pane = &s.panes.slots[i];
            assert!(pane.pixmap.is_some() && pane.picture.is_some(), "pane {i} has no picture");
            // Drawn for its own side: the frame, a size, and not the one worked in's stamp.
            let (key, mine) = (pane.drawn.expect("a key"), s.drawn.expect("a key"));
            assert!(key.0 == s.scene.frame && key.2 != mine.2, "pane {i}");
        }
        // Pressed in the lower right (the Front): it is the one worked in.
        let at = Pos2::new(900.0, 560.0);
        window.click(&mut s, at);
        assert_eq!((s.panes.active, s.viewer.side.view), (3, 1));
        for _ in 0..3 {
            window.frame(&mut s, Vec::new());
        }
        assert!(s.picture.is_some(), "the new pane worked in still has a picture");
        assert_eq!(s.panes.slots[0].side.view, 0);
        assert!(s.panes.slots[0].pixmap.is_some() && s.panes.slots[0].picture.is_some());
    }

    /// Where the preview has its worker, the other panes are drawn on a worker
    /// of their own and put up as they arrive, again after an edit; a press on
    /// one makes it the pane worked in with the picture it had, and the pane
    /// left goes on being drawn for.
    #[test]
    fn the_other_panes_are_drawn_on_a_worker_of_their_own() {
        let mut s = State::for_tests();
        crate::edit::add_layer(&mut s.scene, "rect", &wavy_core::project::Wtf8::new()).expect("a rectangle");
        let mut window = Window(egui::Context::default(), 0.0);
        s.live.worker = crate::previewwork::Worker::start(window.0.clone(), &s.live.pictures, crate::previewwork::WORKERS);
        assert!(s.live.worker.is_some());
        choose(&mut s, Layout::Four);
        let wait = |window: &mut Window, s: &mut State, until: &dyn Fn(&State) -> bool, what: &str| {
            let began = Instant::now();
            while !until(s) {
                assert!(began.elapsed().as_secs() < 30, "not drawn: {what}");
                std::thread::sleep(Duration::from_millis(5));
                window.frame(s, Vec::new());
            }
        };
        window.frame(&mut s, Vec::new());
        wait(&mut window, &mut s, &|s| (1..4).all(|i| s.panes.slots[i].pixmap.is_some()) && s.picture.is_some(), "each pane");
        assert!(s.panes.worker.is_some(), "the panes have a worker of their own");
        // An edit: each pane is drawn again for it.
        let seqs = |s: &State| (1..4).map(|i| s.panes.slots[i].shown_seq).collect::<Vec<_>>();
        let before = seqs(&s);
        s.changes += 1;
        wait(&mut window, &mut s, &|s| seqs(s).iter().zip(&before).all(|(now, was)| now > was), "each pane after an edit");
        // A press on the lower right (the Front) makes it the one worked in, its picture up at once.
        window.click(&mut s, Pos2::new(900.0, 560.0));
        assert_eq!((s.panes.active, s.viewer.side.view), (3, 1));
        assert!(s.picture.is_some() && s.drawn.is_some(), "the pane just worked in keeps its picture");
        assert!(s.panes.slots[0].pixmap.is_some(), "and the pane left its own");
        // An edit now: the viewer's worker draws the Front, the panes' worker the others, the first among them.
        let (shown, left) = (s.drawn, s.panes.slots[0].shown_seq);
        s.changes += 1;
        wait(&mut window, &mut s, &|s| s.drawn != shown && s.panes.slots[0].shown_seq > left, "the panes after the press");
        assert_eq!(s.panes.active, 3);
    }

    /// The wheel over a pane that is looked at zooms that pane alone, about the
    /// pointer, and a drag with the middle button pans it; the pane worked in
    /// keeps its own.
    #[test]
    fn a_pane_looked_at_zooms_and_pans_on_its_own() {
        let mut s = State::for_tests();
        choose(&mut s, Layout::TwoSide);
        let mut window = Window(egui::Context::default(), 0.0);
        for _ in 0..3 {
            window.frame(&mut s, Vec::new());
        }
        // The right half is the pane looked at (the Custom View).
        let over = Pos2::new(750.0, 300.0);
        window.frame(&mut s, vec![egui::Event::PointerMoved(over)]);
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, 2.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Unknown };
        window.frame(&mut s, vec![wheel]);
        window.frame(&mut s, Vec::new());
        assert!(s.panes.slots[1].zoom > 1.3, "{}", s.panes.slots[1].zoom);
        assert!(s.viewer.zoom == 1.0 || s.viewer.zoom == 0.0, "the pane worked in is unchanged: {}", s.viewer.zoom);
        // Dragged by the middle button: only its pan moves.
        let (from, to) = (Pos2::new(700.0, 300.0), Pos2::new(740.0, 330.0));
        window.frame(&mut s, vec![egui::Event::PointerMoved(from)]);
        let middle = |pressed| egui::Event::PointerButton { pos: if pressed { from } else { to }, button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE };
        window.frame(&mut s, vec![middle(true)]);
        for k in 1..=4 {
            window.frame(&mut s, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
        }
        window.frame(&mut s, vec![middle(false)]);
        assert!(s.panes.slots[1].pan.length() > 20.0, "{:?}", s.panes.slots[1].pan);
        assert_eq!(s.viewer.pan, Vec2::ZERO);
        // The pane worked in is still the first: neither moved it.
        assert_eq!(s.panes.active, 0);
    }

    /// A drag begun in the pane left, or a side held, ends when another is
    /// worked in.
    #[test]
    fn leaving_a_pane_lets_go_of_what_was_held_in_it() {
        let mut s = State::for_tests();
        let ctx = egui::Context::default();
        choose(&mut s, Layout::Four);
        s.viewer.drag = Some(crate::preview::Drag::Pan);
        s.viewer.hover = Some(0);
        s.viewer.side.turning = Some((Pos2::ZERO, 0.0, 0.0));
        activate(&ctx, &mut s, 1);
        assert!(s.viewer.drag.is_none() && s.viewer.hover.is_none() && s.viewer.side.turning.is_none());
        assert!(s.viewer.focused, "the arrows nudge layers in the pane just chosen");
    }

    /// View > Switch View Layout, by its name as a script gives it.
    #[test]
    fn the_menu_switches_the_layout() {
        let mut s = State::for_tests();
        assert_eq!(crate::menus::menu_command(&mut s, "View/Switch View Layout/4 Views \u{2013} Left", true), Some(true));
        assert_eq!(s.panes.layout, Layout::FourLeft);
        assert_eq!(crate::menus::menu_command(&mut s, "View/Switch View Layout/1 View", true), Some(true));
        assert_eq!(s.panes.layout, Layout::One);
    }
}
