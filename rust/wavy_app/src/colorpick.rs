//! The program's colour dialog (color_picker.cpp): saturation and value in a
//! square, hue and alpha strips, Hex, R G B A and H S V, an eyedropper for
//! anywhere on screen, a row of set colours, OK and Cancel. As pickColorLive
//! does, what is picked is seen at once; Cancel puts it all back, and OK makes
//! one undo step of it.
//!
//! A widget showing a colour calls [`edit`]; the answer comes back to it as its
//! own [`Edit`]. A command has no widget: it leaves an [`Ask`] in
//! `State::colour_ask`. [`show`] draws the dialog once a frame.

use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Id, Key, Mesh, Modifiers, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use wavy_core::project::Scene;

use crate::app::State;
use crate::modal::ShowModal as _;
use crate::params::Edit;
use crate::theme::{self, hex};

/// A command's colour (a menu item has no swatch to answer to). `set` puts one
/// where it belongs, taking no undo step of its own. With `project` it is the
/// project's, seen as it is picked and one step to undo; without, a setting of
/// the program's, set only on OK.
pub struct Ask {
    pub title: &'static str,
    pub alpha: bool,
    pub now: [f32; 4],
    pub project: bool,
    pub set: Set,
}

pub type Set = Box<dyn Fn(&mut State, [f32; 4])>;

/// The Main as it was when the dialog came up, to go back to.
pub struct Before {
    scene: Scene,
    dirty: bool,
    changes: u64,
}

/// Hue, saturation and value are the dialog's own, not read back from the
/// colour each time: passing through black, grey or white would lose the hue.
#[derive(Clone, Copy, Debug)]
pub struct Hsva {
    pub h: f64,
    pub s: f64,
    pub v: f64,
    pub a: f64,
}

impl Hsva {
    fn of(rgba: [u8; 4]) -> Hsva {
        let mut c = Hsva { h: 0.0, s: 0.0, v: 0.0, a: 1.0 };
        c.set(rgba);
        c
    }

    /// setColor: a grey has no hue of its own, so the last one stays.
    pub fn set(&mut self, [r, g, b, a]: [u8; 4]) {
        let [r, g, b] = [r, g, b].map(|c| f64::from(c) / 255.0);
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let range = high - low;
        if range > 0.0 {
            let hue = if high == r {
                ((g - b) / range + 6.0) % 6.0
            } else if high == g {
                (b - r) / range + 2.0
            } else {
                (r - g) / range + 4.0
            };
            self.h = hue / 6.0;
        }
        self.s = if high > 0.0 { range / high } else { 0.0 };
        self.v = high;
        self.a = f64::from(a) / 255.0;
    }

    /// The colour to the eight bits the boxes and the hex field show.
    pub fn rgba(&self) -> [u8; 4] {
        let [r, g, b] = rgb(self.h, self.s, self.v);
        [r, g, b, byte(self.a)]
    }
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgb(h: f64, s: f64, v: f64) -> [u8; 3] {
    let (h, s, v) = (h.clamp(0.0, 1.0) * 6.0, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let f = h.fract();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match h as u32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [byte(r), byte(g), byte(b)]
}

/// #RGB, #RRGGBB or #RRGGBBAA, the '#' optional (colorFromHexText).
pub fn colour_from_hex(text: &str) -> Option<[u8; 4]> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if !matches!(t.len(), 3 | 6 | 8) || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let at = |from: usize, n: usize| u8::from_str_radix(&t[from..from + n], 16).ok();
    if t.len() == 3 {
        return Some([at(0, 1)? * 17, at(1, 1)? * 17, at(2, 1)? * 17, 255]);
    }
    Some([at(0, 2)?, at(2, 2)?, at(4, 2)?, if t.len() == 8 { at(6, 2)? } else { 255 }])
}

/// The hex field's text: alpha written only where there is some to say.
pub fn hex_of([r, g, b, a]: [u8; 4], alpha: bool) -> String {
    let mut text = format!("#{r:02x}{g:02x}{b:02x}");
    if alpha && a != 255 {
        text += &format!("{a:02x}");
    }
    text
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Open,
    Accepted,
    Rejected,
}

#[derive(Clone)]
struct Session {
    /// The widget that asked; None for a command's.
    owner: Option<Id>,
    title: String,
    alpha: bool,
    hsva: Hsva,
    original: [u8; 4],
    /// The colour a command's `set` was last given.
    shown: [u8; 4],
    phase: Phase,
    /// The colour is the project's (a command's may be a setting's).
    project: bool,
    /// The last frame its widget asked after it.
    seen: u64,
    /// The hex field's text while it is typed in.
    hex: Option<String>,
    sampling: bool,
}

impl Session {
    fn new(owner: Option<Id>, title: &str, alpha: bool, mut now: [u8; 4], frame: u64) -> Session {
        if !alpha {
            now[3] = 255;
        }
        Session { owner, title: title.into(), alpha, hsva: Hsva::of(now), original: now, shown: now, phase: Phase::Open, project: true, seen: frame, hex: None, sampling: false }
    }
}

fn key() -> Id {
    Id::unique("colour dialog")
}

fn bytes(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn unit(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// For a widget that shows `rgba` (sRGB, straight alpha, as the project keeps
/// colours): a click of `response` opens the dialog on it, and what the dialog
/// does comes back as the widget's own edit. `id` is the widget's; without
/// `alpha` the colour is opaque.
pub fn edit(ui: &Ui, response: &egui::Response, id: Id, title: &str, alpha: bool, rgba: &mut [f32; 4]) -> Edit {
    let mut edit = Edit::default();
    let ctx = ui.ctx();
    let frame = ctx.cumulative_frame_nr();
    let mut session = match ctx.data(|d| d.get_temp::<Session>(key())) {
        Some(s) if s.owner == Some(id) => s,
        Some(_) => return edit,
        None => {
            if response.clicked() {
                let session = Session::new(Some(id), title, alpha, bytes(*rgba), frame);
                ctx.data_mut(|d| d.insert_temp(key(), session));
                ctx.request_repaint();
            }
            return edit;
        }
    };
    let chosen = session.hsva.rgba();
    // An opaque dialog leaves an alpha of the colour's own where it is.
    let keep = |to: [u8; 4], now: [f32; 4]| if session.alpha { unit(to) } else { [unit(to)[0], unit(to)[1], unit(to)[2], now[3]] };
    match session.phase {
        Phase::Open => {
            let to = keep(chosen, *rgba);
            if bytes(*rgba) != bytes(to) {
                *rgba = to;
                edit.changed = true;
            }
            session.seen = frame;
            ctx.data_mut(|d| d.insert_temp(key(), session));
        }
        // The project is as it was again: the colour chosen, as one step.
        Phase::Accepted => {
            *rgba = keep(chosen, *rgba);
            if chosen != session.original {
                edit = Edit::AT_ONCE;
            }
            ctx.data_mut(|d| d.remove::<Session>(key()));
        }
        Phase::Rejected => {
            let to = keep(session.original, *rgba);
            if bytes(*rgba) != bytes(to) {
                *rgba = to;
                edit.changed = true;
            }
            ctx.data_mut(|d| d.remove::<Session>(key()));
        }
    }
    edit
}

/// The dialog, drawn once a frame after all else.
pub fn show(ctx: &egui::Context, s: &mut State) {
    if let Some(ask) = s.colour_ask.take() {
        let Ask { title, alpha, now, project, set } = *ask;
        let mut session = Session::new(None, title, alpha, bytes(now), ctx.cumulative_frame_nr());
        session.project = project;
        ctx.data_mut(|d| d.insert_temp(key(), session));
        s.colour_set = Some(set);
        ctx.request_repaint();
    }
    let Some(mut d) = ctx.data(|m| m.get_temp::<Session>(key())) else { return };
    let frame = ctx.cumulative_frame_nr();
    if d.phase != Phase::Open {
        // The answer waits a frame for its widget; gone with the widget.
        if frame > d.seen + 2 {
            ctx.data_mut(|m| m.remove::<Session>(key()));
        }
        return;
    }
    if d.project && s.colour_before.is_none() {
        s.colour_before = Some(Box::new(Before { scene: s.scene.clone(), dirty: s.dirty, changes: s.changes }));
    }
    let was = d.hsva.rgba();
    // The widget it answers to is gone (its panel closed): as Cancel.
    let mut answer = (d.owner.is_some() && frame > d.seen + 2).then_some(false);
    if answer.is_none() {
        let mut open = true;
        let title = d.title.clone();
        // In front of all: of another dialog, a script's, the bar of the letters
        // typed.
        let window = egui::Window::new(title).id(Id::unique("colour dialog window")).order(egui::Order::Foreground);
        let shown = window.collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| answer = contents(ui, &mut d));
        if let Some(shown) = shown {
            crate::modal::keep_on_top(ctx, shown.response.layer_id);
        }
        if !open {
            answer = Some(false);
        }
    }
    if d.sampling {
        match sample::picked() {
            Some(colour) => {
                if let Some([r, g, b]) = colour {
                    let a = byte(d.hsva.a);
                    d.hsva.set([r, g, b, a]);
                    d.hex = None;
                }
                d.sampling = false;
            }
            // (A Mac's glass is the pointer, and moves by itself.)
            None if cfg!(target_os = "macos") => ctx.request_repaint_after(std::time::Duration::from_millis(33)),
            None => {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
                ctx.request_repaint();
            }
        }
    }
    let chosen = d.hsva.rgba();
    if chosen != was {
        ctx.request_repaint();
    }
    // A command's colour is set as it is picked (a widget sets its own).
    if d.owner.is_none() && d.project && chosen != d.shown && answer.is_none() {
        if let Some(set) = s.colour_set.take() {
            set(s, unit(chosen));
            s.mark();
            s.colour_set = Some(set);
        }
        d.shown = chosen;
    }
    if let Some(ok) = answer {
        sample::stop();
        d.sampling = false;
        // Previews are not edits: back to how it was, the playhead kept.
        if let Some(before) = s.colour_before.take().filter(|b| b.changes != s.changes) {
            let at = s.scene.frame;
            s.scene = before.scene;
            s.scene.frame = at;
            s.dirty = before.dirty;
            s.changes += 1;
        }
        if ok && chosen != d.original {
            note_recent(ctx, chosen);
        }
        d.phase = if ok { Phase::Accepted } else { Phase::Rejected };
        ctx.request_repaint();
        if let Some(set) = s.colour_set.take() {
            if ok && chosen != d.original {
                if d.project {
                    s.history.checkpoint(&s.scene);
                    set(s, unit(chosen));
                    s.mark();
                    s.drop_unchanged_step();
                } else {
                    set(s, unit(chosen));
                }
            }
            ctx.data_mut(|m| m.remove::<Session>(key()));
            return;
        }
    }
    ctx.data_mut(|m| m.insert_temp(key(), d));
}

/// The dialog's insides; Some once OK or Cancel is pressed.
fn contents(ui: &mut Ui, d: &mut Session) -> Option<bool> {
    let inner = egui::Margin { left: 8, right: 8, top: 8, bottom: 4 };
    egui::Frame::new()
        .inner_margin(inner)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 5.0);
            ui.horizontal_top(|ui| {
                field(ui, &mut d.hsva);
                strip(ui, &mut d.hsva, false);
                if d.alpha {
                    strip(ui, &mut d.hsva, true);
                }
                ui.vertical(|ui| boxes(ui, d));
            });
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                presets(ui, d);
            });
            recent_row(ui, d);
            ui.add_space(7.0);
            crate::modal::ok_cancel_plain(ui, "OK")
        })
        .inner
}

/// The marker's place in `rect` for a fraction across it.
fn along(min: f32, size: f32, at: f64) -> f32 {
    min + at as f32 * (size - 1.0)
}

/// The fraction across `size` from `min` of `p`.
fn fraction(p: f32, min: f32, size: f32) -> f64 {
    f64::from(((p - min) / (size - 1.0).max(1.0)).clamp(0.0, 1.0))
}

/// Saturation across, value down, for one hue (SaturationField).
fn field(ui: &mut Ui, c: &mut Hsva) {
    let (rect, response) = ui.allocate_exact_size(vec2(248.0, 196.0), Sense::click_and_drag());
    if let Some(p) = response.interact_pointer_pos() {
        c.s = fraction(p.x, rect.left(), rect.width());
        c.v = 1.0 - fraction(p.y, rect.top(), rect.height());
    }
    // A grid: at one hue the colour is nearly linear between its points.
    const N: u32 = 16;
    let mut mesh = Mesh::default();
    for j in 0..=N {
        for i in 0..=N {
            let (s, v) = (f64::from(i) / f64::from(N), 1.0 - f64::from(j) / f64::from(N));
            let [r, g, b] = rgb(c.h, s, v);
            let at = pos2(rect.left() + rect.width() * i as f32 / N as f32, rect.top() + rect.height() * j as f32 / N as f32);
            mesh.colored_vertex(at, Color32::from_rgb(r, g, b));
        }
    }
    for j in 0..N {
        for i in 0..N {
            let a = j * (N + 1) + i;
            mesh.add_triangle(a, a + 1, a + N + 2);
            mesh.add_triangle(a, a + N + 2, a + N + 1);
        }
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(mesh));
    // Two rings, so the marker shows on light and on dark.
    let at = pos2(along(rect.left(), rect.width(), c.s), along(rect.top(), rect.height(), 1.0 - c.v));
    painter.circle_stroke(at, 6.5, Stroke::new(1.0, Color32::from_black_alpha(190)));
    painter.circle_stroke(at, 5.2, Stroke::new(1.6, Color32::from_white_alpha(230)));
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, hex(0x6F7783)), StrokeKind::Inside);
    response.on_hover_cursor(CursorIcon::Crosshair);
}

/// A vertical strip: hue, or the colour's own alpha (Strip).
fn strip(ui: &mut Ui, c: &mut Hsva, alpha: bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 196.0), Sense::click_and_drag());
    if let Some(p) = response.interact_pointer_pos() {
        let at = fraction(p.y, rect.top(), rect.height());
        if alpha {
            c.a = 1.0 - at;
        } else {
            c.h = at;
        }
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let gradient = |stops: &[Color32]| {
        let mut mesh = Mesh::default();
        let step = rect.height() / (stops.len() - 1) as f32;
        for (i, colour) in stops.iter().enumerate() {
            let y = rect.top() + step * i as f32;
            mesh.colored_vertex(pos2(rect.left(), y), *colour);
            mesh.colored_vertex(pos2(rect.right(), y), *colour);
        }
        for i in 0..stops.len() as u32 - 1 {
            let a = i * 2;
            mesh.add_triangle(a, a + 1, a + 3);
            mesh.add_triangle(a, a + 3, a + 2);
        }
        Shape::mesh(mesh)
    };
    if alpha {
        // The checks showing through (checkerTile).
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x3A, 0x3D, 0x43));
        for (row, y) in std::iter::successors(Some(rect.top()), |y| Some(y + 8.0)).take_while(|&y| y < rect.bottom()).enumerate() {
            for (column, x) in std::iter::successors(Some(rect.left()), |x| Some(x + 8.0)).take_while(|&x| x < rect.right()).enumerate() {
                if (row + column) % 2 == 0 {
                    painter.rect_filled(Rect::from_min_size(pos2(x, y), vec2(8.0, 8.0)), 0.0, Color32::from_rgb(0x4A, 0x4E, 0x55));
                }
            }
        }
        let [r, g, b, _] = c.rgba();
        painter.add(gradient(&[Color32::from_rgb(r, g, b), Color32::from_rgba_unmultiplied(r, g, b, 0)]));
    } else {
        let stops: Vec<Color32> = (0..=6).map(|i| rgb(f64::from(i) / 6.0, 1.0, 1.0)).map(|[r, g, b]| Color32::from_rgb(r, g, b)).collect();
        painter.add(gradient(&stops));
    }
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, hex(0x6F7783)), StrokeKind::Inside);
    let y = along(rect.top(), rect.height(), if alpha { 1.0 - c.a } else { c.h });
    let line = [pos2(rect.left() + 1.0, y), pos2(rect.right() - 1.0, y)];
    painter.line_segment(line, Stroke::new(3.0, Color32::from_black_alpha(190)));
    painter.line_segment(line, Stroke::new(1.4, Color32::WHITE));
    response.on_hover_cursor(CursorIcon::PointingHand);
}

/// Hex and the eyedropper, R G B A, H S V.
fn boxes(ui: &mut Ui, d: &mut Session) {
    egui::Grid::new("colour dialog boxes").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
        ui.label("Hex");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mut text = d.hex.clone().unwrap_or_else(|| hex_of(d.hsva.rgba(), d.alpha));
            let line = ui.add_sized([96.0, 22.0], egui::TextEdit::singleline(&mut text).id(Id::unique("colour hex")));
            if line.changed() {
                if let Some(mut c) = colour_from_hex(&text) {
                    if !d.alpha {
                        c[3] = 255;
                    }
                    d.hsva.set(c);
                }
                d.hex = Some(text);
            } else if !line.has_focus() {
                d.hex = None;
            }
            dropper(ui, &mut d.sampling);
        });
        ui.end_row();
        let mut channels = d.hsva.rgba();
        let mut typed = false;
        for (i, name) in ["R", "G", "B", "A"].into_iter().take(if d.alpha { 4 } else { 3 }).enumerate() {
            ui.label(name);
            let mut v = i32::from(channels[i]);
            if spin(ui, Id::unique(("colour channel", i)), &mut v, 255, "", false) {
                channels[i] = v as u8;
                typed = true;
            }
            ui.end_row();
        }
        if typed {
            d.hsva.set(channels);
            d.hex = None;
        }
        let mut hsv = [(d.hsva.h * 360.0).round() as i32 % 360, (d.hsva.s * 100.0).round() as i32, (d.hsva.v * 100.0).round() as i32];
        let mut turned = false;
        for (i, (name, max, suffix)) in [("H", 359, "\u{b0}"), ("S", 100, " %"), ("V", 100, " %")].into_iter().enumerate() {
            ui.label(name);
            turned |= spin(ui, Id::unique(("colour hsv", i)), &mut hsv[i], max, suffix, i == 0);
            ui.end_row();
        }
        if turned {
            d.hsva.h = f64::from(hsv[0]) / 360.0;
            d.hsva.s = f64::from(hsv[1]) / 100.0;
            d.hsva.v = f64::from(hsv[2]) / 100.0;
            d.hex = None;
        }
    });
}

/// A QSpinBox as Dark's stylesheet draws it: the number in blue, arrows at its
/// right; typed, stepped by the arrows, Up and Down, or the wheel.
fn spin(ui: &mut Ui, id: Id, value: &mut i32, max: i32, suffix: &str, wrap: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(128.0, 22.0), Sense::hover());
    let arrows = Rect::from_min_max(pos2(rect.right() - 17.0, rect.top() + 1.0), pos2(rect.right() - 1.0, rect.bottom() - 1.0));
    let place = Rect::from_min_max(rect.min + vec2(3.0, 1.0), pos2(arrows.left() - 2.0, rect.bottom() - 1.0));
    let field = id.with("field");
    let focused = ui.memory(|m| m.has_focus(field));
    let hovered = ui.rect_contains_pointer(rect);
    let (back, edge) = if focused {
        (0x181818, 0x2D8CFF)
    } else if hovered {
        (0x222222, 0x404040)
    } else {
        (0x181818, 0x303030)
    };
    if theme::classic() {
        theme::field_box(ui.painter(), rect, focused);
    } else {
        ui.painter().rect(rect, 3.0, hex(back), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    }
    let mut text = ui.data(|d| d.get_temp::<String>(field)).filter(|_| focused).unwrap_or_else(|| format!("{value}{suffix}"));
    let line = ui.put(place, egui::TextEdit::singleline(&mut text).id(field).frame(egui::Frame::NONE).font(theme::semibold(12.0)).text_color(hex(0x2D8CFF)).align(egui::Align2::LEFT_CENTER).desired_width(place.width()));
    let mut new = *value;
    if line.changed() {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        if let Some(n) = digits.parse::<i32>().ok().filter(|&n| n <= max) {
            new = n;
        }
        ui.data_mut(|d| d.insert_temp(field, text));
    } else if !line.has_focus() {
        ui.data_mut(|d| d.remove::<String>(field));
    }
    let mut step = 0;
    let middle = arrows.center().y;
    let halves = [(Rect::from_min_max(arrows.min, pos2(arrows.right(), middle)), 1), (Rect::from_min_max(pos2(arrows.left(), middle), arrows.max), -1)];
    for (i, (half, by)) in halves.into_iter().enumerate() {
        let arrow = ui.interact(half, id.with(("arrow", i)), Sense::click_and_drag());
        if arrow.hovered() {
            ui.painter().rect_filled(half, 2.0, hex(0x2C2C2C));
        }
        if held(ui, &arrow) {
            step += by;
        }
        let c = half.center();
        let d = by as f32;
        ui.painter().add(Shape::convex_polygon(vec![c + vec2(-3.0, 1.5 * d), c + vec2(3.0, 1.5 * d), c + vec2(0.0, -2.0 * d)], hex(0xB0B4BE), Stroke::NONE));
    }
    if line.has_focus() {
        ui.input_mut(|i| {
            step += i32::from(i.consume_key(Modifiers::NONE, Key::ArrowUp));
            step -= i32::from(i.consume_key(Modifiers::NONE, Key::ArrowDown));
        });
    }
    if hovered {
        let turned: f32 = ui.input(|i| {
            i.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum()
        });
        step += if turned > 0.0 { 1 } else if turned < 0.0 { -1 } else { 0 };
    }
    if step != 0 {
        new = if wrap { (new + step).rem_euclid(max + 1) } else { (new + step).clamp(0, max) };
        ui.data_mut(|d| d.remove::<String>(field));
    }
    let changed = new != *value;
    *value = new;
    changed
}

/// An arrow pressed steps once, and again and again while it is held down.
fn held(ui: &Ui, arrow: &egui::Response) -> bool {
    let id = arrow.id.with("repeat");
    if !arrow.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<f64>(id));
        return false;
    }
    let now = ui.input(|i| i.time);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    let next = ui.data(|d| d.get_temp::<f64>(id));
    let (step, again) = match next {
        None => (true, now + 0.4),
        Some(t) if now >= t => (true, now + 0.05),
        Some(t) => (false, t),
    };
    ui.data_mut(|d| d.insert_temp(id, again));
    step
}

/// The eyedropper's button, sunk while it is picking.
fn dropper(ui: &mut Ui, sampling: &mut bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let (back, edge) = if *sampling {
        (0x1C3A60, 0x2D8CFF)
    } else if response.hovered() {
        (0x32323C, 0x444450)
    } else {
        (0x232328, 0x363636)
    };
    ui.painter().rect(rect, 3.0, hex(back), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    eyedropper_icon(ui.painter(), rect.center(), hex(0xD9DDE5));
    if response.on_hover_text("Pick a colour from anywhere on screen").clicked() && sample::start() {
        *sampling = true;
    }
}

/// eyedropperIcon(): bulb, collar, barrel and nib, tilted so the nib points
/// down and to the left.
fn eyedropper_icon(painter: &egui::Painter, centre: Pos2, ink: Color32) {
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let turn = |x: f32, y: f32| centre + vec2((x - y) * k, (x + y) * k);
    let part = |points: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(points.iter().map(|&(x, y)| turn(x, y)).collect(), ink, Stroke::NONE));
    };
    // The bulb: 7.2 x 5.6 with corners 2.6 round.
    let mut bulb = Vec::new();
    for (cx, cy, from) in [(-1.0f32, -5.8f32, 180.0f32), (1.0, -5.8, 270.0), (1.0, -5.4, 0.0), (-1.0, -5.4, 90.0)] {
        for step in 0..=4 {
            let a = (from + 22.5 * step as f32).to_radians();
            bulb.push((cx + 2.6 * a.cos(), cy + 2.6 * a.sin()));
        }
    }
    part(&bulb);
    part(&[(-2.5, -3.0), (2.5, -3.0), (2.5, -1.6), (-2.5, -1.6)]);
    part(&[(-1.3, -1.6), (1.3, -1.6), (1.3, 4.4), (-1.3, 4.4)]);
    part(&[(-1.3, 4.4), (1.3, 4.4), (0.0, 8.4)]);
}

/// The greys and primaries a project keeps coming back to.
const PRESETS: [u32; 12] = [0x000000, 0x404040, 0x808080, 0xc0c0c0, 0xffffff, 0xff3b30, 0xff9500, 0xffcc00, 0x34c759, 0x32ade6, 0x8175ee, 0xff2d95];

fn presets(ui: &mut Ui, d: &mut Session) {
    for value in PRESETS {
        let [_, r, g, b] = value.to_be_bytes();
        let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        ui.painter().rect(rect, 3.0, Color32::from_rgb(r, g, b), Stroke::new(1.0, hex(0x55595F)), StrokeKind::Inside);
        if response.on_hover_text(format!("#{value:06x}")).clicked() {
            let a = byte(d.hsva.a);
            d.hsva.set([r, g, b, a]);
            d.hex = None;
        }
    }
}

/// How many of the colours last picked are kept: a row, as long as the set ones.
const RECENT: usize = PRESETS.len();

fn recent_key() -> Id {
    Id::unique("recent colours")
}

/// The colours last picked, newest first.
fn recent(ctx: &egui::Context) -> Vec<[u8; 4]> {
    if let Some(known) = ctx.data(|d| d.get_temp::<Vec<[u8; 4]>>(recent_key())) {
        return known;
    }
    let kept = match wavy_script::settings::app_get("colour", "recent") {
        wavy_script::V::Str(t) if !cfg!(test) => t.to_string().split(' ').filter_map(colour_from_hex).take(RECENT).collect(),
        _ => Vec::new(),
    };
    ctx.data_mut(|d| d.insert_temp(recent_key(), kept.clone()));
    kept
}

/// `c` put first of `list`, once.
fn noted(mut list: Vec<[u8; 4]>, c: [u8; 4]) -> Vec<[u8; 4]> {
    list.retain(|had| *had != c);
    list.insert(0, c);
    list.truncate(RECENT);
    list
}

fn note_recent(ctx: &egui::Context, c: [u8; 4]) {
    let list = noted(recent(ctx), c);
    if !cfg!(test) {
        let text: Vec<String> = list.iter().map(|&c| hex_of(c, true)).collect();
        wavy_script::settings::app_set("colour", "recent", &wavy_script::V::from(text.join(" ")));
    }
    ctx.data_mut(|d| d.insert_temp(recent_key(), list));
}

/// The colours last picked, in any dialog, under the set ones; nothing until
/// there is one.
fn recent_row(ui: &mut Ui, d: &mut Session) {
    let list = recent(ui.ctx());
    if list.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for c in list {
            let [r, g, b, a] = c;
            let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            ui.painter().rect(rect, 3.0, Color32::from_rgb(r, g, b), Stroke::new(1.0, hex(0x55595F)), StrokeKind::Inside);
            if response.on_hover_text(format!("Picked lately: {}", hex_of(c, d.alpha))).clicked() {
                d.hsva.set([r, g, b, if d.alpha { a } else { 255 }]);
                d.hex = None;
            }
        }
    });
}

/// The eyedropper over the whole screen (grabMouse and grabWindow): the next
/// click anywhere is taken, not passed on, and the colour under it read.
#[cfg(windows)]
mod sample {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP};

    static HOOK: AtomicIsize = AtomicIsize::new(0);
    static DOWN: AtomicBool = AtomicBool::new(false);
    static PICKED: AtomicBool = AtomicBool::new(false);
    static X: AtomicI32 = AtomicI32::new(0);
    static Y: AtomicI32 = AtomicI32::new(0);

    // Called on this thread, between its messages.
    unsafe extern "system" fn caught(code: i32, what: WPARAM, detail: LPARAM) -> LRESULT {
        // SAFETY: a low-level mouse hook's detail is an MSLLHOOKSTRUCT.
        unsafe {
            if code >= 0 {
                let what = what.0 as u32;
                if matches!(what, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                    DOWN.store(true, Ordering::SeqCst);
                    return LRESULT(1);
                }
                if matches!(what, WM_LBUTTONUP | WM_RBUTTONUP) && DOWN.swap(false, Ordering::SeqCst) {
                    let at = (*(detail.0 as *const MSLLHOOKSTRUCT)).pt;
                    X.store(at.x, Ordering::SeqCst);
                    Y.store(at.y, Ordering::SeqCst);
                    PICKED.store(true, Ordering::SeqCst);
                    return LRESULT(1);
                }
            }
            CallNextHookEx(None, code, WPARAM(what.0), detail)
        }
    }

    pub fn start() -> bool {
        stop();
        // SAFETY: taken off again by stop().
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(caught), None, 0) };
        let Ok(hook) = hook else { return false };
        HOOK.store(hook.0 as isize, Ordering::SeqCst);
        true
    }

    pub fn stop() {
        let hook = HOOK.swap(0, Ordering::SeqCst);
        if hook != 0 {
            // SAFETY: the hook start() set.
            let _ = unsafe { UnhookWindowsHookEx(HHOOK(hook as *mut _)) };
        }
        DOWN.store(false, Ordering::SeqCst);
        PICKED.store(false, Ordering::SeqCst);
    }

    /// Once a click has come: the colour clicked, or none where there is no
    /// screen.
    pub fn picked() -> Option<Option<[u8; 3]>> {
        if !PICKED.load(Ordering::SeqCst) {
            return None;
        }
        let (x, y) = (X.load(Ordering::SeqCst), Y.load(Ordering::SeqCst));
        stop();
        // SAFETY: the screen's DC, let go of at once.
        let colour = unsafe {
            let screen = GetDC(None);
            let colour = GetPixel(screen, x, y);
            ReleaseDC(None, screen);
            colour.0
        };
        // CLR_INVALID where there is no screen.
        Some((colour != u32::MAX).then(|| [colour as u8, (colour >> 8) as u8, (colour >> 16) as u8]))
    }
}

/// The eyedropper over the whole screen, a Mac's own: a glass that follows
/// the pointer until it is clicked, or given up with Escape.
#[cfg(target_os = "macos")]
mod sample {
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSColor, NSColorSampler, NSColorSpace, NSEvent, NSScreen};

    /// Which time it is asked for, and what came of that one.
    static ASKED: Mutex<(u64, Option<Option<[u8; 3]>>)> = Mutex::new((0, None));

    pub fn start() -> bool {
        let Some(here) = MainThreadMarker::new() else { return false };
        let Ok(mut asked) = ASKED.lock() else { return false };
        *asked = (asked.0 + 1, None);
        let mine = asked.0;
        let told = RcBlock::new(move |colour: *mut NSColor| {
            // SAFETY: none when it was given up, else a colour for as long as
            // this is called.
            let colour = unsafe { colour.as_ref() }.and_then(|c| as_shown(c, under_pointer(here).as_deref()));
            if let Ok(mut asked) = ASKED.lock() {
                if asked.0 == mine {
                    asked.1 = Some(colour);
                }
            }
        });
        // SAFETY: called on the window's own thread, as the answer is.
        unsafe { NSColorSampler::new().showSamplerWithSelectionHandler(&told) };
        true
    }

    /// The glass cannot be taken back; what is still to come of it is let go.
    pub fn stop() {
        if let Ok(mut asked) = ASKED.lock() {
            *asked = (asked.0 + 1, None);
        }
    }

    /// Once it is over: the colour clicked, or none when it was given up.
    pub fn picked() -> Option<Option<[u8; 3]>> {
        ASKED.lock().ok()?.1.take()
    }

    fn under_pointer(here: MainThreadMarker) -> Option<objc2::rc::Retained<NSColorSpace>> {
        let at = NSEvent::mouseLocation();
        let screens = NSScreen::screens(here);
        let over = screens.iter().find(|s| {
            let (corner, size) = (s.frame().origin, s.frame().size);
            (corner.x..=corner.x + size.width).contains(&at.x) && (corner.y..=corner.y + size.height).contains(&at.y)
        });
        over.and_then(|s| s.colorSpace())
    }

    /// A colour in the numbers of the screen it is seen on. The window tells a
    /// Mac nothing of its colours, so its pixels are the screen's own numbers:
    /// a pixel of the viewer gives back the very colour drawn there, and one
    /// from another program looks here as it looks there.
    pub(super) fn as_shown(colour: &NSColor, screen: Option<&NSColorSpace>) -> Option<[u8; 3]> {
        let c = screen.and_then(|s| colour.colorUsingColorSpace(s)).filter(|c| c.numberOfComponents() == 4).or_else(|| colour.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()))?;
        Some([c.redComponent(), c.greenComponent(), c.blueComponent()].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod sample {
    pub fn start() -> bool {
        false
    }
    pub fn stop() {}
    pub fn picked() -> Option<Option<[u8; 3]>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the eyedropper is told, in the numbers of the screen.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_colour_as_the_screen_shows_it() {
        use objc2_app_kit::{NSColor, NSColorSpace};
        let (srgb, p3) = (NSColorSpace::sRGBColorSpace(), NSColorSpace::displayP3ColorSpace());
        let c = |v: [u8; 3]| v.map(|v| f64::from(v) / 255.0);
        let [r, g, b] = c([200, 50, 90]);
        let of_p3 = NSColor::colorWithDisplayP3Red_green_blue_alpha(r, g, b, 1.0);
        let of_srgb = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
        // The pixel of a P3 screen is that pixel's own number.
        assert_eq!(sample::as_shown(&of_p3, Some(&p3)), Some([200, 50, 90]));
        assert_eq!(sample::as_shown(&of_srgb, Some(&srgb)), Some([200, 50, 90]));
        assert_eq!(sample::as_shown(&of_srgb, None), Some([200, 50, 90]));
        // The same red is a smaller number on the wider screen.
        let red = sample::as_shown(&of_srgb, Some(&p3)).unwrap();
        assert!(red[0] < 195 && red[1] > 55, "{red:?}");
        // A grey screen is not asked.
        assert_eq!(sample::as_shown(&of_srgb, Some(&NSColorSpace::genericGamma22GrayColorSpace())), Some([200, 50, 90]));
    }

    /// checkColorPicker: the hex field and the hue through black.
    #[test]
    fn hex_reads_and_writes_as_qt_does() {
        assert_eq!(colour_from_hex("#ff8800"), Some([255, 136, 0, 255]));
        assert_eq!(colour_from_hex("ff8800"), Some([255, 136, 0, 255]));
        assert_eq!(colour_from_hex("  #F80  "), Some([255, 136, 0, 255]));
        assert_eq!(colour_from_hex("#ff880080"), Some([255, 136, 0, 128]));
        assert_eq!(colour_from_hex("#gg0000"), None);
        assert_eq!(colour_from_hex("#ff00"), None);
        assert_eq!(hex_of([255, 136, 0, 255], true), "#ff8800");
        assert_eq!(hex_of([255, 136, 0, 128], true), "#ff880080");
        assert_eq!(colour_from_hex(&hex_of([18, 52, 86, 120], true)), Some([18, 52, 86, 120]));
    }

    #[test]
    fn a_colour_keeps_its_hue_through_black() {
        let mut c = Hsva::of([120, 40, 200, 90]);
        assert_eq!(c.rgba(), [120, 40, 200, 90], "opens on the colour given");
        let hue = c.h;
        c.set([0, 0, 0, 255]);
        assert_eq!(c.h, hue);
        (c.s, c.v) = (1.0, 1.0);
        assert!((Hsva::of(c.rgba()).h - hue).abs() < 0.01);
        // Every eight-bit colour comes back as it went in.
        for colour in [[10, 20, 30, 255], [12, 200, 34, 255], [255, 255, 0, 255], [1, 2, 3, 4], [254, 255, 253, 255]] {
            assert_eq!(Hsva::of(colour).rgba(), colour);
        }
    }

    #[test]
    fn colours_picked_lately_come_first_and_once() {
        let mut list = Vec::new();
        for n in 0..20u8 {
            list = noted(list, [n, 0, 0, 255]);
        }
        assert_eq!((list.len(), list[0][0]), (RECENT, 19));
        list = noted(list, [15, 0, 0, 255]);
        assert_eq!(list.iter().map(|c| c[0]).take(3).collect::<Vec<_>>(), [15, 19, 18]);
        assert_eq!(list.len(), RECENT);
    }

    /// A swatch clicked: what is picked comes through it, OK is one step.
    #[test]
    fn a_swatch_colour_comes_back_as_one_step() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        s.add("fill");
        let li = s.scene.layers.len() - 1;
        let was = s.scene.layers[li].color.rgba_f();
        let at = std::cell::Cell::new(Pos2::ZERO);
        let mut time = 0.0;
        let mut frame = |s: &mut State, events: Vec<egui::Event>| {
            time += 0.1;
            let input = egui::RawInput { events, time: Some(time), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                crate::modal::behind(&ctx, || {
                    let mut rgba = s.scene.layers[li].color.rgba_f();
                    let edit = crate::params::swatch(ui, "test", &mut rgba, "", ("Fill Color", false));
                    at.set(ui.min_rect().min + vec2(15.0, 6.0));
                    crate::params::apply(s, edit, |s| std::sync::Arc::make_mut(&mut s.scene.layers[li]).color = crate::properties::to_colour(rgba));
                });
                show(&ctx, s);
            })
            .textures_delta
            .clear();
        };
        let colour = |s: &State| s.scene.layers[li].color.rgba_f();
        let button = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let steps = s.history.steps().0;
        for (escape, hue) in [(true, [0u8, 255, 0, 255]), (false, [255, 0, 0, 255])] {
            frame(&mut s, Vec::new());
            let p = at.get();
            frame(&mut s, vec![egui::Event::PointerMoved(p), button(p, true)]);
            frame(&mut s, vec![button(p, false)]);
            frame(&mut s, Vec::new());
            ctx.data_mut(|d| {
                let mut session: Session = d.get_temp(key()).expect("the dialog is up");
                session.hsva.set(hue);
                d.insert_temp(key(), session);
            });
            frame(&mut s, Vec::new());
            frame(&mut s, Vec::new());
            assert_eq!(colour(&s), unit(hue), "seen as it is picked");
            let answer = egui::Event::Key { key: if escape { Key::Escape } else { Key::Enter }, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            frame(&mut s, vec![answer]);
            frame(&mut s, Vec::new());
            frame(&mut s, Vec::new());
            if escape {
                assert_eq!((colour(&s), s.history.steps().0), (was, steps), "Cancel puts it back");
            }
        }
        assert_eq!((colour(&s), s.history.steps().0), ([1.0, 0.0, 0.0, 1.0], steps + 1));
        s.undo();
        assert_eq!(colour(&s), was);
    }

    /// Its Escape and Enter are not the dialog's under it.
    #[test]
    fn escape_over_main_settings_closes_only_the_colour() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        s.dialogs.main = Some(crate::mainsettings::MainDraft::new(&s.scene));
        let frame = |s: &mut State, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                crate::mainsettings::show(ui.ctx(), s);
                show(ui.ctx(), s);
            })
            .textures_delta
            .clear();
        };
        let press = |key: Key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        frame(&mut s, Vec::new());
        frame(&mut s, Vec::new());
        for key_pressed in [Key::Escape, Key::Enter] {
            s.colour_ask = Some(Box::new(Ask { title: "Main Background", alpha: true, now: [0.0; 4], project: true, set: Box::new(|_, _| {}) }));
            for _ in 0..3 {
                frame(&mut s, Vec::new());
            }
            frame(&mut s, press(key_pressed));
            frame(&mut s, Vec::new());
            assert!(ctx.data(|d| d.get_temp::<Session>(key())).is_none(), "the colour dialog closed");
            assert!(s.dialogs.main.is_some(), "{key_pressed:?} left Main Settings up");
        }
        frame(&mut s, press(Key::Escape));
        assert!(s.dialogs.main.is_none(), "then its own");
    }

    /// A setting's colour: nothing until OK, and the project left alone.
    #[test]
    fn a_setting_colour_is_set_only_on_ok() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        s.dirty = false;
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let frame = |s: &mut State, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| show(ui.ctx(), s)).textures_delta.clear();
        };
        let press = |key: Key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        let steps = s.history.steps().0;
        for key_pressed in [Key::Escape, Key::Enter] {
            let into = got.clone();
            s.colour_ask = Some(Box::new(Ask { title: "Brush Color", alpha: true, now: [1.0; 4], project: false, set: Box::new(move |_, c| into.borrow_mut().push(c)) }));
            frame(&mut s, Vec::new());
            frame(&mut s, Vec::new());
            ctx.data_mut(|d| {
                let mut session: Session = d.get_temp(key()).expect("open");
                session.hsva.set([0, 0, 255, 255]);
                d.insert_temp(key(), session);
            });
            frame(&mut s, Vec::new());
            assert_eq!(got.borrow().len(), 0, "no preview");
            frame(&mut s, press(key_pressed));
        }
        assert_eq!(*got.borrow(), [[0.0, 0.0, 1.0, 1.0]], "set once, on OK");
        assert_eq!((s.history.steps().0, s.dirty), (steps, false), "not a change of the project");
    }

    /// The colour of letters chosen while typing on the canvas: the typing goes
    /// on, and the dialog lies over the bar that asked for it.
    #[test]
    fn a_letters_colour_while_typing() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        let mut time = 0.0;
        let mut frame = |s: &mut State, events: Vec<egui::Event>| {
            time += 1.0 / 30.0;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), time: Some(time), events, ..Default::default() };
            let inside = ctx.clone();
            ctx.run_ui(input, |ui| {
                crate::modal::behind(&inside, || crate::preview::show(ui, s));
                show(&inside, s);
            })
            .textures_delta
            .clear();
        };
        let press = |key: Key, modifiers: Modifiers| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        let click = |s: &mut State, frame: &mut dyn FnMut(&mut State, Vec<egui::Event>), p: Pos2| {
            let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(p)], vec![button(true)], vec![button(false)], vec![]] {
                frame(s, events);
            }
        };
        let open = || ctx.data(|d| d.get_temp::<Session>(key())).is_some();
        let area = |id: Id| egui::AreaState::load(&ctx, id).map(|a| a.rect());

        crate::preview::set_tool(&mut s, crate::preview::Tool::Text);
        frame(&mut s, vec![]);
        click(&mut s, &mut frame, pos2(500.0, 300.0));
        assert!(s.viewer.typing.is_some(), "typing");
        frame(&mut s, press(Key::A, Modifiers::COMMAND));
        frame(&mut s, vec![]);
        let layer = s.viewer.typing.as_ref().map(|t| t.layer.to_string()).expect("typing");
        let bar_id = Id::unique(("typing", layer)).with("bar");
        // The colour button, between Italic and the size.
        for x in [40.0, 55.0, 70.0, 85.0] {
            let bar = area(bar_id).expect("the letters' bar");
            click(&mut s, &mut frame, pos2(bar.left() + x, bar.center().y));
            if open() {
                break;
            }
        }
        assert!(open(), "the bar's colour opens the dialog");
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        assert!(open() && s.viewer.typing.is_some(), "the typing goes on");
        let window = egui::LayerId::new(egui::Order::Foreground, Id::unique("colour dialog window"));
        let over = area(bar_id).expect("bar").intersect(area(window.id).expect("dialog"));
        assert!(over.is_positive(), "the bar is where the dialog is");
        assert_eq!(ctx.layer_id_at(over.center()), Some(window), "the dialog over the bar");

        let colour = |s: &State| crate::richtext::style_at(&s.scene.layers[0], 0).color;
        let was = colour(&s);
        let steps = s.history.steps().0;
        let pick = |rgb: [u8; 3]| {
            ctx.data_mut(|d| {
                let mut session: Session = d.get_temp(key()).expect("open");
                session.hsva.set([rgb[0], rgb[1], rgb[2], 255]);
                d.insert_temp(key(), session);
            });
        };
        pick([0, 0, 255]);
        frame(&mut s, vec![]);
        assert_eq!(colour(&s), Some([0.0, 0.0, 1.0, 1.0]), "seen as it is picked");
        frame(&mut s, press(Key::Escape, Modifiers::NONE));
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        assert!(!open() && s.viewer.typing.is_some(), "Escape closes only the colour");
        assert_eq!((colour(&s), s.history.steps().0), (was, steps), "and puts it back");

        let bar = area(bar_id).expect("bar");
        for x in [40.0, 55.0, 70.0, 85.0] {
            click(&mut s, &mut frame, pos2(bar.left() + x, bar.center().y));
            if open() {
                break;
            }
        }
        frame(&mut s, vec![]);
        pick([0, 255, 0]);
        frame(&mut s, vec![]);
        frame(&mut s, press(Key::Enter, Modifiers::NONE));
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        assert!(!open() && s.viewer.typing.is_some());
        assert_eq!((colour(&s), s.history.steps().0), (Some([0.0, 1.0, 0.0, 1.0]), steps), "a part of the typing's step");
    }

    /// A script's dialog is in front already: its colour's dialog lies over it,
    /// takes the pointer and the keys, and leaves it open.
    #[test]
    fn a_colour_in_a_dialog_in_front() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        let mut rgba = [1.0, 0.0, 0.0, 1.0];
        let mut up = true;
        let at = std::cell::Cell::new(Pos2::ZERO);
        let frame = |s: &mut State, events: Vec<egui::Event>, up: &mut bool, rgba: &mut [f32; 4]| {
            let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            let shown = *up;
            ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                if shown {
                    egui::Window::new("script").order(egui::Order::Foreground).open(up).show_modal(&ctx, |ui| {
                        crate::params::swatch(ui, "scripted", rgba, "", ("Colour", true));
                        at.set(ui.min_rect().min + vec2(15.0, 6.0));
                    });
                }
                show(&ctx, s);
            })
            .textures_delta
            .clear();
        };
        let button = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for _ in 0..3 {
            frame(&mut s, vec![], &mut up, &mut rgba);
        }
        let p = at.get();
        for events in [vec![egui::Event::PointerMoved(p)], vec![button(p, true)], vec![button(p, false)], vec![], vec![]] {
            frame(&mut s, events, &mut up, &mut rgba);
        }
        let dialog = egui::AreaState::load(&ctx, Id::unique("colour dialog window")).expect("opened").rect();
        // A press in the saturation square: the dialog takes it.
        let inside = dialog.min + vec2(40.0, 80.0);
        for events in [vec![egui::Event::PointerMoved(inside)], vec![button(inside, true)], vec![button(inside, false)], vec![], vec![]] {
            frame(&mut s, events, &mut up, &mut rgba);
        }
        assert_ne!(rgba, [1.0, 0.0, 0.0, 1.0], "picked in the square, seen at once");
        frame(&mut s, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], &mut up, &mut rgba);
        frame(&mut s, vec![], &mut up, &mut rgba);
        frame(&mut s, vec![], &mut up, &mut rgba);
        assert!(up, "the script's dialog stays");
        assert!(ctx.data(|d| d.get_temp::<Session>(key())).is_none());
        assert_eq!(rgba, [1.0, 0.0, 0.0, 1.0], "cancelled");
    }

    /// A command's colour is previewed, put back by Cancel, and one step on OK.
    #[test]
    fn a_command_colour_is_one_step_and_cancel_undoes_the_preview() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        s.add("fill");
        let id = s.scene.layers.last().expect("a layer").id.clone();
        let colour = |s: &State| s.scene.layers.last().expect("a layer").color.rgba_f();
        let was = colour(&s);
        let ask = |s: &mut State| {
            let id = id.clone();
            s.colour_ask = Some(Box::new(Ask {
                title: "Fill Layer Color",
                alpha: true,
                now: colour(s),
                project: true,
                set: Box::new(move |s: &mut State, c: [f32; 4]| {
                    let Some(i) = s.scene.layers.iter().position(|l| l.id == id) else { return };
                    std::sync::Arc::make_mut(&mut s.scene.layers[i]).color = crate::properties::to_colour(c);
                }),
            }));
        };
        let frame = |s: &mut State, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| show(ui.ctx(), s)).textures_delta.clear();
        };
        let press = |key: Key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let steps = |s: &State| s.history.steps().0;
        s.dirty = false;
        let before = steps(&s);
        for escape in [true, false] {
            ask(&mut s);
            frame(&mut s, Vec::new());
            frame(&mut s, Vec::new());
            // Typed into the session, as a preset would set it.
            ctx.data_mut(|d| {
                let mut session: Session = d.get_temp(key()).expect("open");
                session.hsva.set([0, 0, 255, 255]);
                d.insert_temp(key(), session);
            });
            frame(&mut s, Vec::new());
            assert_eq!(colour(&s), [0.0, 0.0, 1.0, 1.0], "seen as it is picked");
            frame(&mut s, vec![press(if escape { Key::Escape } else { Key::Enter })]);
            frame(&mut s, Vec::new());
            if escape {
                assert_eq!(colour(&s), was, "Cancel puts it back");
                assert_eq!((steps(&s), s.dirty), (before, false), "no step and nothing changed");
            }
        }
        assert_eq!(colour(&s), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(steps(&s), before + 1, "one step");
        s.undo();
        assert_eq!(colour(&s), was);
    }
}
