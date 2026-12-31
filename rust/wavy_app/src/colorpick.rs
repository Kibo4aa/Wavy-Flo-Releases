//! The program's colour dialog, laid out as After Effects CS6 lays out its own: a
//! square of colours with a strip beside it (another for alpha, where a colour
//! has one), the new colour over the one there was, the numbers of H S B and
//! R G B, each with a mark that puts it on the strip, and the hex; under them a
//! row of set colours and one of those picked lately. An eyedropper takes a
//! colour from anywhere on screen. What is picked is seen at once; Cancel puts
//! it all back, and OK makes one undo step of it (pickColorLive).
//!
//! A widget showing a colour calls [`edit`]; the answer comes back to it as its
//! own [`Edit`]. A command has no widget: it leaves an [`Ask`] in
//! `State::colour_ask`. [`show`] draws the dialog once a frame.

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};
use wavy_core::project::Scene;

use crate::app::State;
use crate::modal::ShowModal as _;
use crate::params::{number_at, Edit, Num};
use crate::theme::{self, hex};
use crate::touch::small;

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
    hex: Option<Typed>,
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
        let shown = crate::modal::to_the_edges(ctx, window).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| answer = contents(ui, &mut d));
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

/// One of the numbers a colour is told in. The one whose mark is on is what the strip goes
/// through; the square shows the two it leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Hue,
    Saturation,
    Brightness,
    Red,
    Green,
    Blue,
}

const PARTS: [Part; 6] = [Part::Hue, Part::Saturation, Part::Brightness, Part::Red, Part::Green, Part::Blue];

impl Part {
    /// Its letter and its name, the most it goes to and its unit.
    fn told(self) -> (&'static str, &'static str, f64, &'static str) {
        match self {
            Part::Hue => ("H", "Hue", 360.0, "\u{b0}"),
            Part::Saturation => ("S", "Saturation", 100.0, "%"),
            Part::Brightness => ("B", "Brightness", 100.0, "%"),
            Part::Red => ("R", "Red", 255.0, ""),
            Part::Green => ("G", "Green", 255.0, ""),
            Part::Blue => ("B", "Blue", 255.0, ""),
        }
    }

    /// What goes across the square, and up it, while the strip goes through this one.
    fn others(self) -> [Part; 2] {
        match self {
            Part::Hue => [Part::Saturation, Part::Brightness],
            Part::Saturation => [Part::Hue, Part::Brightness],
            Part::Brightness => [Part::Hue, Part::Saturation],
            Part::Red => [Part::Blue, Part::Green],
            Part::Green => [Part::Blue, Part::Red],
            Part::Blue => [Part::Red, Part::Green],
        }
    }

    /// Which of a colour's bytes it is, where it is one.
    fn channel(self) -> Option<usize> {
        [Part::Red, Part::Green, Part::Blue].iter().position(|p| *p == self)
    }

    /// How much of it `c` has, 0 to 1.
    fn of(self, c: &Hsva) -> f64 {
        match self {
            Part::Hue => c.h,
            Part::Saturation => c.s,
            Part::Brightness => c.v,
            _ => self.channel().map_or(0.0, |i| f64::from(c.rgba()[i]) / 255.0),
        }
    }

    fn put(self, c: &mut Hsva, to: f64) {
        match self {
            Part::Hue => c.h = to,
            Part::Saturation => c.s = to,
            Part::Brightness => c.v = to,
            _ => {
                let mut all = c.rgba();
                if let Some(i) = self.channel() {
                    all[i] = byte(to);
                }
                c.set(all);
            }
        }
    }

    /// The number it is written as: whole, and a whole turn of hue is none.
    fn number(self, c: &Hsva) -> f64 {
        let most = self.told().2;
        let v = (self.of(c) * most).round();
        if self == Part::Hue { v % most } else { v }
    }

    fn put_number(self, c: &mut Hsva, v: f64) {
        let most = self.told().2;
        self.put(c, if self == Part::Hue { v.rem_euclid(most) / most } else { v / most });
    }
}

/// The part the strip goes through, the same one the next time a colour is picked.
fn on_strip(ctx: &egui::Context) -> Part {
    let id = Id::unique("the colour dialog's strip");
    if let Some(part) = ctx.data(|d| d.get_temp::<Part>(id)) {
        return part;
    }
    let part = match wavy_script::settings::app_get("colour", "strip") {
        wavy_script::V::Str(t) if !cfg!(test) => PARTS.into_iter().find(|p| p.told().1 == t.to_string()),
        _ => None,
    };
    let part = part.unwrap_or(Part::Hue);
    ctx.data_mut(|d| d.insert_temp(id, part));
    part
}

fn put_on_strip(ctx: &egui::Context, part: Part) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("the colour dialog's strip"), part));
    if !cfg!(test) {
        wavy_script::settings::app_set("colour", "strip", &wavy_script::V::from(part.told().1));
    }
}

/// How far the dialog's insides stay from its edges, and how high its foot is: as Main
/// Settings has them.
const EDGE: f32 = 16.0;
const TOP: f32 = 14.0;
const FOOT: f32 = 46.0;

/// Where all of it stands, from the corner of what the window holds.
struct Lay {
    size: Vec2,
    square: Rect,
    strip: Rect,
    alpha: Option<Rect>,
    /// The colour as it will be over the colour as it was.
    new: Rect,
    current: Rect,
    dropper: Option<Rect>,
    /// The column of the marks, the letters and the numbers, and the middle of each of its
    /// lines: H S B, R G B, A and #.
    column: f32,
    lines: [f32; 8],
    pitch: f32,
    /// How much of its line a number takes, and a finger with it.
    room: f32,
    /// The rows of the set colours, and of those picked lately: how many are side by side, and
    /// how high a row is.
    set: Rect,
    lately: Option<Rect>,
    across: usize,
    tile: f32,
    foot: f32,
}

/// `upright`: on a phone held upright, where all is as wide as it can be and there is height
/// to spare.
fn lay(alpha: bool, dropper: bool, lately: usize, upright: bool) -> Lay {
    let at = |x: f32, y: f32, wide: f32, high: f32| Rect::from_min_size(pos2(x, y), vec2(wide, high));
    // The lines first, for the square is as high as they need: farther apart on a phone,
    // where a finger is to find them, and closer where there is one more.
    let (first, pitch, gap) = match (upright, alpha) {
        (true, _) => (118.0, 25.0, 31.0),
        (_, true) => (112.0, 19.0, 24.0),
        _ => (116.0, 21.0, 28.0),
    };
    // (Two rows of larger ones there.)
    let (across, tile, room) = if upright { (PRESETS.len() / 2, 28.0, pitch) } else { (PRESETS.len(), 19.0, 18.0) };
    let mut lines = [first; 8];
    for k in 1..lines.len() {
        // Before R, before A and before #; without an A the # stands in its place.
        let by = if !alpha && k == 7 { 0.0 } else if matches!(k, 3 | 6 | 7) { gap } else { pitch };
        lines[k] = lines[k - 1] + by;
    }
    let high: f32 = if upright { lines[7] } else { 256.0 };
    let square = at(EDGE, TOP, 256.0, high);
    let strip = at(square.right() + 17.0, TOP, 20.0, high);
    let last = strip.translate(vec2(if alpha { 42.0 } else { 0.0 }, 0.0));
    let column = last.right() + 21.0;
    let right = column + 104.0;
    let new = at(column, 28.0, if dropper { 68.0 } else { right - column }, 26.0);
    let wide = right - EDGE;
    let rows = |count: usize| count.div_ceil(across) as f32 * tile;
    let set = at(EDGE, square.bottom() + TOP, wide, rows(PRESETS.len()));
    let lately = (lately > 0).then(|| at(EDGE, set.bottom() + 5.0, wide, rows(lately)));
    let foot = lately.unwrap_or(set).bottom() + TOP;
    Lay {
        size: vec2(right + EDGE, foot + FOOT),
        square,
        strip,
        alpha: alpha.then_some(last),
        new,
        current: new.translate(vec2(0.0, new.height())),
        dropper: dropper.then(|| at(right - 24.0, new.bottom() - 12.0, 24.0, 24.0)),
        column,
        lines,
        pitch,
        room,
        set,
        lately,
        across,
        tile,
        foot,
    }
}

/// The numbers' own column, after the marks and their letters.
const LETTERS: f32 = 17.0;
const NUMBERS: f32 = 36.0;

/// The dialog's insides; Some once OK or Cancel is pressed.
fn contents(ui: &mut Ui, d: &mut Session) -> Option<bool> {
    let lately = offered(recent(ui.ctx()), d.alpha);
    let screen = ui.ctx().content_rect();
    let upright = small::now() && screen.height() > screen.width();
    let lay = lay(d.alpha, sample::HERE && crate::touch::folder().is_none(), lately.len(), upright);
    let (content, _) = ui.allocate_exact_size(lay.size, Sense::hover());
    // (On whole pixels, for the marks and the arrows to be as sharp as the lines.)
    let by = content.min.round_to_pixels(ui.pixels_per_point()).to_vec2();
    #[cfg(test)]
    ui.data_mut(|m| m.insert_temp(Id::unique("the colour dialog's corner"), by));
    let id = Id::unique("colour dialog parts");
    let part = on_strip(ui.ctx());
    let was = d.hsva;

    square(ui, lay.square.translate(by), id.with("square"), &mut d.hsva, part);
    let mut at = part.of(&d.hsva);
    if strip(ui, lay.strip.translate(by), id.with("strip"), &mut at, &through(d.hsva, part)) {
        part.put(&mut d.hsva, at);
    }
    if let Some(rect) = lay.alpha {
        let [r, g, b, _] = d.hsva.rgba();
        let stops = [Color32::from_rgba_unmultiplied(r, g, b, 0), Color32::from_rgb(r, g, b)];
        strip(ui, rect.translate(by), id.with("alpha"), &mut d.hsva.a, &stops);
    }
    patches(ui, &lay, by, d);
    if let Some(rect) = lay.dropper {
        dropper(ui, rect.translate(by), id.with("dropper"), &mut d.sampling);
    }
    numbers(ui, &lay, by, id, d, part);
    for (rect, colours, words) in [(Some(lay.set), PRESETS.map(opaque).to_vec(), ""), (lay.lately, lately, "Picked lately: ")] {
        let Some(rect) = rect else { continue };
        if let Some(c) = tiles(ui, rect.translate(by), &lay, id.with(("tiles", words)), &colours, words, d.alpha) {
            // (A set colour has no alpha of its own to give.)
            let a = if words.is_empty() { byte(d.hsva.a) } else { c[3] };
            d.hsva.set([c[0], c[1], c[2], if d.alpha { a } else { 255 }]);
        }
    }
    // Changed by anything but its own typing, the hex is no longer typed in.
    if d.hsva.rgba() != was.rgba() {
        d.hex = None;
    }
    hex_line(ui, &lay, by, d);

    let foot = crate::modal::foot(ui, content, content.top() + lay.foot);
    let wide = 2.0 * crate::modal::BUTTON.x + 8.0;
    let top = (foot.center().y - crate::modal::BUTTON.y / 2.0).round() - 4.0;
    let row = Rect::from_min_size(pos2(content.right() - EDGE - wide, top), vec2(wide, crate::modal::BUTTON.y + 4.0));
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(row));
    inside.spacing_mut().item_spacing.x = 8.0;
    crate::modal::ok_cancel_without_lists(&mut inside, "OK")
}

/// The marker's place in `rect` for a fraction across it.
fn along(min: f32, size: f32, at: f64) -> f32 {
    min + at as f32 * (size - 1.0)
}

/// The fraction across `size` from `min` of `p`.
fn fraction(p: f32, min: f32, size: f32) -> f64 {
    f64::from(((p - min) / (size - 1.0).max(1.0)).clamp(0.0, 1.0))
}

fn opaque(value: u32) -> [u8; 4] {
    let [_, r, g, b] = value.to_be_bytes();
    [r, g, b, 255]
}

fn solid([r, g, b, _]: [u8; 4]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// The line round a field of colours, outside it: dark on Classic, as a swatch's.
fn line() -> Color32 {
    theme::two(0x55595F, 0x1E1E1E)
}

fn framed(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, line()), StrokeKind::Outside);
}

/// The checks that show through what is clear (checkerTile).
fn checks(painter: &egui::Painter, rect: Rect) {
    const SIDE: f32 = 5.0;
    painter.rect_filled(rect, 0.0, theme::two(0x3A3D43, 0x484848));
    let lighter = theme::two(0x4A4E55, 0x646464);
    for row in 0..(rect.height() / SIDE).ceil() as u32 {
        for column in (row % 2..(rect.width() / SIDE).ceil() as u32).step_by(2) {
            let square = Rect::from_min_size(rect.min + vec2(column as f32, row as f32) * SIDE, vec2(SIDE, SIDE));
            painter.rect_filled(square.intersect(rect), 0.0, lighter);
        }
    }
}

/// A colour as it is seen: over checks where it is clear.
fn patch(painter: &egui::Painter, rect: Rect, c: [u8; 4]) {
    if c[3] < 255 {
        checks(painter, rect);
    }
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
}

/// The square of `part`: all the colours that have as much of it as `c` has.
fn shades(rect: Rect, c: Hsva, part: Part) -> Mesh {
    let [across, up] = part.others();
    // Between two corners a colour goes straight: that is right for red, green and blue, near
    // enough for a sixteenth of the rest, and hue turns a corner at every sixth.
    let (columns, rows) = match part {
        Part::Hue => (16, 16),
        Part::Saturation | Part::Brightness => (36, 16),
        _ => (1, 1),
    };
    let mut mesh = Mesh::default();
    for j in 0..=rows {
        for i in 0..=columns {
            let (x, y) = (f64::from(i) / f64::from(columns), f64::from(j) / f64::from(rows));
            let mut at = c;
            across.put(&mut at, x);
            up.put(&mut at, 1.0 - y);
            mesh.colored_vertex(rect.min + vec2(rect.width() * x as f32, rect.height() * y as f32), solid(at.rgba()));
        }
    }
    for j in 0..rows {
        for i in 0..columns {
            let a = j * (columns + 1) + i;
            mesh.add_triangle(a, a + 1, a + columns + 2);
            mesh.add_triangle(a, a + columns + 2, a + columns + 1);
        }
    }
    mesh
}

fn square(ui: &mut Ui, rect: Rect, id: Id, c: &mut Hsva, part: Part) {
    let [across, up] = part.others();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    if let Some(p) = response.interact_pointer_pos() {
        across.put(c, fraction(p.x, rect.left(), rect.width()));
        up.put(c, 1.0 - fraction(p.y, rect.top(), rect.height()));
    }
    let painter = ui.painter();
    framed(painter, rect);
    painter.add(Shape::mesh(shades(rect, *c, part)));
    // Two rings, so the marker shows on light and on dark.
    let at = pos2(along(rect.left(), rect.width(), across.of(c)), along(rect.top(), rect.height(), 1.0 - up.of(c)));
    painter.circle_stroke(at, 6.3, Stroke::new(1.0, Color32::from_black_alpha(170)));
    painter.circle_stroke(at, 5.2, Stroke::new(1.4, Color32::WHITE));
    response.on_hover_cursor(CursorIcon::Crosshair);
}

/// The colours the strip goes through, from its foot up: `c` with none of `part` to all of it.
/// (Every hue is shown at its fullest.)
fn through(c: Hsva, part: Part) -> Vec<Color32> {
    let steps = if part == Part::Hue { 6 } else { 1 };
    let shade = |k: i32| {
        let mut at = if part == Part::Hue { Hsva { h: 0.0, s: 1.0, v: 1.0, a: 1.0 } } else { c };
        part.put(&mut at, f64::from(k) / f64::from(steps));
        solid(at.rgba())
    };
    (0..=steps).map(shade).collect()
}

/// A strip of colours, the first of `stops` at its foot, with an arrow at each side where `at`
/// is, 0 at its foot and 1 at its head. True while it is moved.
fn strip(ui: &mut Ui, rect: Rect, id: Id, at: &mut f64, stops: &[Color32]) -> bool {
    let response = ui.interact(rect.expand2(vec2(9.0, 4.0)), id, Sense::click_and_drag());
    let pressed = response.interact_pointer_pos();
    if let Some(p) = pressed {
        *at = 1.0 - fraction(p.y, rect.top(), rect.height());
    }
    let painter = ui.painter();
    framed(painter, rect);
    if stops.iter().any(|c| !c.is_opaque()) {
        checks(painter, rect);
    }
    let mut mesh = Mesh::default();
    let step = rect.height() / (stops.len() - 1) as f32;
    for (i, colour) in stops.iter().rev().enumerate() {
        let y = rect.top() + step * i as f32;
        mesh.colored_vertex(pos2(rect.left(), y), *colour);
        mesh.colored_vertex(pos2(rect.right(), y), *colour);
    }
    for i in 0..stops.len() as u32 - 1 {
        let a = i * 2;
        mesh.add_triangle(a, a + 1, a + 3);
        mesh.add_triangle(a, a + 3, a + 2);
    }
    painter.add(Shape::mesh(mesh));
    let y = along(rect.top(), rect.height(), 1.0 - *at) + 0.5;
    let ink = hex(if response.hovered() || pressed.is_some() { 0xFFFFFF } else { 0xC8CCD8 });
    for (x, way) in [(rect.left() - 2.0, -1.0), (rect.right() + 2.0, 1.0)] {
        painter.add(Shape::convex_polygon(vec![pos2(x, y), pos2(x + 6.0 * way, y - 4.5 * way), pos2(x + 6.0 * way, y + 4.5 * way)], ink, Stroke::NONE));
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
    pressed.is_some()
}

/// The words of the dialog, as large as the others'.
fn words() -> FontId {
    FontId::proportional(theme::pick(11.5, 12.0))
}

/// The colour as it will be over the colour as it was, which a click goes back to.
fn patches(ui: &mut Ui, lay: &Lay, by: Vec2, d: &mut Session) {
    let (new, current) = (lay.new.translate(by), lay.current.translate(by));
    let back = ui.interact(current, Id::unique("colour as it was"), Sense::click());
    let back = back.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("The colour it had: click to go back to it");
    if back.clicked() {
        d.hsva.set(d.original);
    }
    let painter = ui.painter();
    framed(painter, new.union(current));
    patch(painter, new, d.hsva.rgba());
    patch(painter, current, d.original);
    let quiet = theme::two(0x8E8E8E, 0xA2A2A2);
    painter.text(pos2(new.center().x, new.top() - 8.5), Align2::CENTER_CENTER, "new", words(), quiet);
    let ink = if back.hovered() { theme::TEXT() } else { quiet };
    painter.text(pos2(current.center().x, current.bottom() + 8.5), Align2::CENTER_CENTER, "current", words(), ink);
}

/// H S B, R G B and A: a mark that puts it on the strip, its letter, and its number, dragged
/// or typed.
fn numbers(ui: &mut Ui, lay: &Lay, by: Vec2, id: Id, d: &mut Session, part: Part) {
    let left = lay.column + by.x;
    let right = lay.size.x - EDGE + by.x;
    let ink = theme::two(0xC0C4D4, 0xBEBEBE);
    let line_at = |k: usize| Rect::from_x_y_ranges(left..=right, lay.lines[k] + by.y - lay.pitch / 2.0..=lay.lines[k] + by.y + lay.pitch / 2.0);
    // (The number's own room, whatever it is.)
    let number = |ui: &mut Ui, line: Rect, k: usize, v: &mut f64, spec: &Num, wraps: bool| {
        let room = Rect::from_center_size(line.center(), vec2(line.width(), lay.room));
        let room = room.with_min_x(line.left() + NUMBERS).with_max_x(line.left() + NUMBERS + 44.0);
        let mut changed = number_at(ui, room, id.with(("number", k)), v, spec).changed;
        // The wheel steps it, as it does a spin box.
        if ui.rect_contains_pointer(line) {
            let turned: f32 = ui.input(|i| i.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum());
            if turned != 0.0 {
                let to = *v + f64::from(turned.signum());
                *v = if wraps { to } else { spec.fit(to) };
                changed = true;
            }
        }
        changed
    };
    for (k, own) in PARTS.into_iter().enumerate() {
        let line = line_at(k);
        let (letter, name, most, unit) = own.told();
        let mark = ui.interact(line.with_max_x(left + NUMBERS - 2.0), id.with(("mark", k)), Sense::click());
        let mark = mark.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("{name} on the strip, and the other two in the square"));
        if mark.clicked() {
            put_on_strip(ui.ctx(), own);
        }
        // (Level with the letters, which have more room under them than over them.)
        let c = pos2(left + 5.0, line.center().y + 1.0);
        let ring = hex(if mark.hovered() { 0xD8DCE6 } else { 0x7A8296 });
        ui.painter().circle_stroke(c, 4.5, Stroke::new(1.0, ring));
        if own == part {
            ui.painter().circle_filled(c, 2.4, theme::accent());
        }
        ui.painter().text(pos2(left + LETTERS, line.center().y), Align2::LEFT_CENTER, letter, words(), if mark.hovered() { theme::TEXT() } else { ink });
        // (Hue goes round and round.)
        let turns = own == Part::Hue;
        let spec = if turns { Num::new(-36000.0, 36000.0) } else { Num::new(0.0, most) };
        let mut v = own.number(&d.hsva);
        if number(ui, line, k, &mut v, &spec.decimals(0).suffix(unit).dialog(), turns) {
            own.put_number(&mut d.hsva, v);
        }
    }
    if lay.alpha.is_some() {
        let line = line_at(6);
        ui.painter().text(pos2(left + LETTERS, line.center().y), Align2::LEFT_CENTER, "A", words(), ink);
        let mut v = (d.hsva.a * 100.0).round();
        if number(ui, line, 6, &mut v, &Num::new(0.0, 100.0).decimals(0).suffix("%").dialog(), false) {
            d.hsva.a = v / 100.0;
        }
    }
}

/// The hex while it is typed in.
#[derive(Clone)]
struct Typed {
    text: String,
    /// The colour before it.
    before: Hsva,
    fresh: bool,
}

/// # and the hex: written as a number is, and typed into as one.
fn hex_line(ui: &mut Ui, lay: &Lay, by: Vec2, d: &mut Session) {
    let y = lay.lines[7] + by.y;
    let left = lay.column + by.x;
    ui.painter().text(pos2(left + LETTERS, y), Align2::LEFT_CENTER, "#", words(), theme::two(0xC0C4D4, 0xBEBEBE));
    let at = Rect::from_min_max(pos2(left + NUMBERS, y - 9.0), pos2(lay.size.x - EDGE + by.x, y + 9.0));
    let id = Id::unique("colour hex");
    let come = crate::params::tab_stop(ui, id, at);
    let font = theme::pick(FontId::proportional(11.5), theme::semibold(13.0));
    let written = hex_of(d.hsva.rgba(), d.alpha).split_off(1);
    let Some(mut typed) = d.hex.take() else {
        let room = at.expand2(vec2(0.0, (lay.room - at.height()) / 2.0));
        let r = ui.interact(room, id.with("press"), Sense::click()).on_hover_cursor(CursorIcon::Text);
        let r = r.on_hover_text(if d.alpha { "Click to type or paste a colour: RGB, RRGGBB or RRGGBBAA" } else { "Click to type or paste a colour: RGB or RRGGBB" });
        ui.painter().text(at.left_center(), Align2::LEFT_CENTER, &written, font, hex(if r.hovered() { 0x59A5FF } else { 0x2D8CFF }));
        if come || r.clicked() {
            d.hex = Some(Typed { text: written, before: d.hsva, fresh: true });
            ui.ctx().request_repaint();
        }
        return;
    };
    let field = at.expand2(vec2(2.0, 0.0)).with_max_x(at.right());
    if theme::classic() {
        theme::field_box(ui.painter(), field, true);
    } else {
        ui.painter().rect(field, 3.0, hex(0x141517), Stroke::new(1.0, hex(0x2D8CFF)), StrokeKind::Inside);
    }
    ui.spacing_mut().interact_size.y = at.height();
    let edit = egui::TextEdit::singleline(&mut typed.text).id(id).font(font).frame(egui::Frame::NONE).margin(egui::Margin::ZERO);
    let line = ui.put(at, edit.text_color(hex(0xFFFFFF)).desired_width(at.width()).lock_focus(true).align(Align2::LEFT_CENTER));
    if std::mem::take(&mut typed.fresh) {
        line.request_focus();
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&typed.text)));
        egui::TextEdit::store_state(ui.ctx(), id, state);
        d.hex = Some(typed);
        return;
    }
    if line.changed() {
        if let Some(mut c) = colour_from_hex(&typed.text) {
            if !d.alpha {
                c[3] = 255;
            }
            d.hsva.set(c);
        }
    }
    let out = crate::params::typed_out(ui, id);
    if out == Some(true) {
        d.hsva = typed.before;
    }
    if out.is_some() || line.lost_focus() || line.clicked_elsewhere() || !line.has_focus() {
        line.surrender_focus();
        ui.ctx().request_repaint();
    } else {
        d.hex = Some(typed);
    }
}

/// The eyedropper's button, on while it is picking.
fn dropper(ui: &mut Ui, rect: Rect, id: Id, sampling: &mut bool) {
    let response = ui.interact(rect, id, Sense::click());
    let ink = if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on: *sampling, hovered: response.hovered(), down: response.is_pointer_button_down_on() });
        theme::button_ink(*sampling, response.hovered(), true)
    } else {
        let (back, edge) = if *sampling {
            (0x1C3A60, 0x2D8CFF)
        } else if response.hovered() {
            (0x32323C, 0x444450)
        } else {
            (0x232328, 0x363636)
        };
        ui.painter().rect(rect, 3.0, hex(back), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
        hex(0xD9DDE5)
    };
    eyedropper_icon(ui.painter(), rect.center(), ink);
    let response = response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Pick a colour from anywhere on screen");
    if response.clicked() && sample::start() {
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

/// The greys, and round the hues, that a project keeps coming back to.
const PRESETS: [u32; 18] = [
    0x000000, 0x202020, 0x404040, 0x606060, 0x808080, 0xa0a0a0, 0xc0c0c0, 0xe0e0e0, 0xffffff, //
    0xff3b30, 0xff9500, 0xffcc00, 0x34c759, 0x00c7be, 0x32ade6, 0x2f6bff, 0x8175ee, 0xff2d95,
];

/// Colours side by side in `rect`, a thin line between them; the one that was clicked.
fn tiles(ui: &mut Ui, rect: Rect, lay: &Lay, id: Id, colours: &[[u8; 4]], words: &str, alpha: bool) -> Option<[u8; 4]> {
    let mut picked = None;
    let mut pointed = None;
    let edge = |k: usize| (rect.left() + rect.width() * k as f32 / lay.across as f32).round();
    for (k, &c) in colours.iter().enumerate() {
        let (row, column) = (k / lay.across, k % lay.across);
        let top = rect.top() + lay.tile * row as f32;
        // (The line between two is what is left of the one before it.)
        let gap = vec2(if column + 1 < lay.across { 1.0 } else { 0.0 }, if top + lay.tile < rect.bottom() - 1.0 { 1.0 } else { 0.0 });
        let whole = Rect::from_min_max(pos2(edge(column), top), pos2(edge(column + 1), top + lay.tile));
        let at = Rect::from_min_max(whole.min, whole.max - gap);
        let r = ui.interact(whole, id.with(k), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        framed(ui.painter(), at);
        patch(ui.painter(), at, c);
        if r.hovered() {
            pointed = Some(at);
        }
        if r.on_hover_text(format!("{words}{}", hex_of(c, alpha))).clicked() {
            picked = Some(c);
        }
    }
    if let Some(at) = pointed {
        ui.painter().rect_stroke(at, 0.0, Stroke::new(1.0, theme::two(0xD8DCE6, 0xD8D8D8)), StrokeKind::Outside);
    }
    picked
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

/// Those of `list` a dialog offers: one without an alpha offers a colour as it would give it,
/// and once, however it was picked before.
fn offered(list: Vec<[u8; 4]>, alpha: bool) -> Vec<[u8; 4]> {
    let mut out: Vec<[u8; 4]> = Vec::with_capacity(list.len());
    for [r, g, b, a] in list {
        let c = [r, g, b, if alpha { a } else { 255 }];
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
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

/// The eyedropper over the whole screen (grabMouse and grabWindow): the next
/// click anywhere is taken, not passed on, and the colour under it read.
#[cfg(windows)]
mod sample {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP};

    pub const HERE: bool = true;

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

    pub const HERE: bool = true;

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
    /// No system of a finger's shows a program what is on its screen.
    pub const HERE: bool = false;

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
    use eframe::egui::{Key, Modifiers};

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
        // One colour at two alphas is one where there is no alpha.
        let list = vec![[9, 8, 7, 100], [1, 1, 1, 255], [9, 8, 7, 255]];
        assert_eq!(offered(list.clone(), true), list);
        assert_eq!(offered(list, false), [[9, 8, 7, 255], [1, 1, 1, 255]]);
    }

    /// Whatever is on the strip, a colour stands on it and in the square where they show that
    /// very colour; and all of what they show is what a press there gives.
    #[test]
    fn a_marker_stands_on_its_own_colour() {
        for colour in [[50u8, 173, 230, 255], [255, 149, 0, 90], [1, 2, 3, 255], [255, 255, 255, 255], [0, 0, 0, 255], [128, 128, 128, 7], [10, 200, 10, 255]] {
            let c = Hsva::of(colour);
            for part in PARTS {
                let [across, up] = part.others();
                let mut again = c;
                for p in [part, across, up] {
                    p.put(&mut again, p.of(&c));
                }
                assert_eq!(again.rgba(), colour, "{part:?}");
                // The corners of the square, and the ends of the strip.
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0));
                let mesh = shades(rect, c, part);
                for (corner, x, y) in [(rect.left_top(), 0.0, 1.0), (rect.right_top(), 1.0, 1.0), (rect.left_bottom(), 0.0, 0.0), (rect.right_bottom(), 1.0, 0.0)] {
                    let mut at = c;
                    across.put(&mut at, x);
                    up.put(&mut at, y);
                    let shown = mesh.vertices.iter().find(|v| v.pos == corner).expect("a corner").color;
                    assert_eq!(shown, solid(at.rgba()), "{part:?} {corner:?}");
                }
                if part != Part::Hue {
                    let stops = through(c, part);
                    for (stop, v) in [(stops[0], 0.0), (stops[stops.len() - 1], 1.0)] {
                        let mut at = c;
                        part.put(&mut at, v);
                        assert_eq!(stop, solid(at.rgba()), "{part:?}");
                    }
                }
                // Its number typed again as it is written leaves it where it was, but for what
                // is lost in a whole number.
                let mut typed = c;
                part.put_number(&mut typed, part.number(&c));
                assert!(typed.rgba().iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 2), "{part:?}: {:?} of {colour:?}", typed.rgba());
            }
        }
        // Hue goes round, whatever is typed for it.
        let mut c = Hsva::of([255, 0, 0, 255]);
        for (typed, told) in [(400.0, 40.0), (-30.0, 330.0), (360.0, 0.0), (720.0, 0.0)] {
            Part::Hue.put_number(&mut c, typed);
            assert_eq!(Part::Hue.number(&c), told);
        }
    }

    /// Nothing of it lies over anything else or past its edges, on a computer as on a phone,
    /// where there is room for a finger.
    #[test]
    fn all_of_it_stands_inside_and_apart() {
        for phone in [false, true] {
            for (alpha, dropper, lately) in [(false, true, 0), (false, false, 1), (true, true, RECENT), (true, false, 5)] {
                let lay = lay(alpha, dropper, lately, phone);
                let right = lay.size.x - EDGE;
                let mut parts = vec![lay.square, lay.strip, lay.new.union(lay.current), lay.set];
                parts.extend(lay.alpha.into_iter().chain(lay.dropper).chain(lay.lately));
                let lines: Vec<f32> = lay.lines.iter().enumerate().filter(|(k, _)| alpha || *k != 6).map(|(_, y)| *y).collect();
                parts.extend(lines.iter().map(|y| Rect::from_min_max(pos2(lay.column, y - 9.0), pos2(right, y + 9.0))));
                let room = Rect::from_min_max(pos2(EDGE, TOP), pos2(right, lay.foot - TOP));
                for (i, a) in parts.iter().enumerate() {
                    assert!(room.contains_rect(*a), "{phone} {alpha}: {a:?} in {room:?}");
                    for b in &parts[i + 1..] {
                        assert!(!a.intersect(*b).is_positive(), "{phone} {alpha}: {a:?} over {b:?}");
                    }
                }
                assert_eq!((lay.alpha.is_some(), lay.lately.is_some(), lay.dropper.is_some()), (alpha, lately > 0, dropper));
                if phone {
                    assert!(lines.windows(2).all(|two| two[1] - two[0] >= 25.0) && lay.set.width() / lay.across as f32 > 40.0 && lay.tile >= 28.0);
                }
                // (No wider than a phone held upright can show whole, still large enough to read.)
                assert!(lay.size.x <= 500.0, "{}", lay.size.x);
            }
        }
    }

    /// The dialog alone, opened for a command, and a hand in it.
    struct Hand {
        ctx: egui::Context,
        s: State,
        time: f64,
        alpha: bool,
        screen: Vec2,
        given: std::rc::Rc<std::cell::RefCell<Vec<[u8; 4]>>>,
    }

    impl Hand {
        fn on(colour: [u8; 4], alpha: bool) -> Hand {
            Hand::on_screen(colour, alpha, vec2(1200.0, 800.0))
        }

        fn on_screen(colour: [u8; 4], alpha: bool, screen: Vec2) -> Hand {
            let given = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let mut hand = Hand { ctx: egui::Context::default(), s: State::for_tests(), time: 0.0, alpha, screen, given: given.clone() };
            hand.s.colour_ask = Some(Box::new(Ask { title: "Brush Color", alpha, now: unit(colour), project: false, set: Box::new(move |_, c| given.borrow_mut().push(bytes(c))) }));
            hand.frames(4);
            hand
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 30.0;
            let mut input = egui::RawInput { events, time: Some(self.time), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)), ..Default::default() };
            crate::params::keep_escape(&self.ctx, &mut input);
            let s = &mut self.s;
            self.ctx.run_ui(input, |ui| show(ui.ctx(), s)).textures_delta.clear();
        }

        fn frames(&mut self, count: usize) {
            for _ in 0..count {
                self.frame(vec![]);
            }
        }

        fn lay(&self) -> Lay {
            lay(self.alpha, sample::HERE, offered(recent(&self.ctx), self.alpha).len(), small::now() && self.screen.y > self.screen.x)
        }

        /// A place of its lay-out as one of the window's.
        fn at(&self, p: Pos2) -> Pos2 {
            p + self.ctx.data(|d| d.get_temp::<Vec2>(Id::unique("the colour dialog's corner"))).expect("drawn")
        }

        /// Pressed at `from`, moved to `to` and let go.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            let (from, to) = (self.at(from), self.at(to));
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(from)], vec![button(from, true)], vec![egui::Event::PointerMoved(to)], vec![button(to, false)], vec![], vec![]] {
                self.frame(events);
            }
        }

        fn click(&mut self, at: Pos2) {
            self.drag(at, at);
        }

        fn mark(&mut self, k: usize) {
            let lay = self.lay();
            self.click(pos2(lay.column + 5.0, lay.lines[k]));
        }

        fn number(&self, k: usize) -> Pos2 {
            let lay = self.lay();
            pos2(lay.column + NUMBERS + 6.0, lay.lines[k])
        }

        fn typed(&mut self, text: &str) {
            self.frame(vec![egui::Event::Text(text.into())]);
        }

        fn key(&mut self, key: Key) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
            self.frames(2);
        }

        fn colour(&self) -> Hsva {
            self.ctx.data(|d| d.get_temp::<Session>(key())).expect("open").hsva
        }

        fn open(&self) -> bool {
            self.ctx.data(|d| d.get_temp::<Session>(key())).is_some()
        }
    }

    /// The mark that is on is what the strip goes through, and the square the other two; a
    /// click on the colour as it was goes back to it.
    #[test]
    fn the_mark_that_is_on_is_on_the_strip() {
        let first = [50, 173, 230, 255];
        for look in theme::LOOKS {
            let _worn = theme::wear(look);
            let mut hand = Hand::on(first, false);
            let lay = hand.lay();
            // Saturation on the strip: all of it at the head, none at the foot, the rest as it was.
            hand.mark(1);
            assert_eq!(on_strip(&hand.ctx), Part::Saturation);
            let was = hand.colour();
            hand.click(lay.strip.center_top());
            assert_eq!((hand.colour().s, hand.colour().h, hand.colour().v), (1.0, was.h, was.v));
            hand.drag(lay.strip.center(), lay.strip.center_bottom() + vec2(0.0, 60.0));
            assert_eq!((hand.colour().s, hand.colour().h), (0.0, was.h), "past its foot is none of it");
            // Its arrows are a part of it.
            hand.click(pos2(lay.strip.left() - 5.0, lay.strip.top()));
            assert_eq!(hand.colour().s, 1.0);
            // The square: hue across, brightness up.
            hand.click(lay.square.right_top() - vec2(1.0, 0.0));
            assert_eq!((hand.colour().h, hand.colour().v), (1.0, 1.0));
            // What it was, in one click.
            hand.click(lay.current.center());
            assert_eq!(hand.colour().rgba(), first);
            // Red on the strip: blue across the square and green up it.
            hand.mark(3);
            hand.click(lay.square.right_bottom() - vec2(1.0, 1.0));
            assert_eq!(hand.colour().rgba(), [50, 0, 255, 255]);
            hand.click(lay.strip.center_top());
            assert_eq!(hand.colour().rgba(), [255, 0, 255, 255]);
            // A set colour.
            hand.click(lay.set.left_center() + vec2(3.0, 0.0));
            assert_eq!(hand.colour().rgba(), [0, 0, 0, 255]);
            hand.key(Key::Enter);
            assert_eq!((hand.open(), hand.given.borrow().clone()), (false, vec![[0, 0, 0, 255]]), "{look:?}");
            // It is among those picked lately the next time, and the strip as it was left.
            assert_eq!((recent(&hand.ctx), on_strip(&hand.ctx)), (vec![[0, 0, 0, 255]], Part::Red));
        }
    }

    /// The numbers are typed one after the other with Tab, the hex the last of them; Escape
    /// takes back only what is being typed, and the next one closes the dialog.
    #[test]
    fn the_numbers_and_the_hex_are_typed_with_tab_between() {
        let mut hand = Hand::on([255, 255, 255, 255], false);
        hand.click(hand.number(3));
        for text in ["10", "20", "30"] {
            hand.typed(text);
            hand.key(Key::Tab);
        }
        assert_eq!(hand.colour().rgba(), [10, 20, 30, 255]);
        // On the hex now: seen as it is typed, with its # or without.
        hand.typed("#abc");
        assert_eq!(hand.colour().rgba(), [0xaa, 0xbb, 0xcc, 255]);
        hand.key(Key::Escape);
        assert_eq!((hand.open(), hand.colour().rgba()), (true, [10, 20, 30, 255]), "only the typing");
        // No colour, no change.
        let lay = hand.lay();
        hand.click(pos2(lay.column + NUMBERS + 6.0, lay.lines[7]));
        hand.typed("zzz");
        assert_eq!(hand.colour().rgba(), [10, 20, 30, 255]);
        // A click elsewhere ends it.
        hand.click(lay.square.left_top());
        assert!(hand.ctx.data(|d| d.get_temp::<Session>(key())).is_some_and(|d| d.hex.is_none()));
        hand.click(pos2(lay.column + NUMBERS + 6.0, lay.lines[7]));
        hand.typed("4a8ae6");
        hand.key(Key::Enter);
        assert_eq!((hand.open(), hand.given.borrow().clone()), (false, vec![[0x4a, 0x8a, 0xe6, 255]]), "Enter in it is OK");

        let mut hand = Hand::on([255, 255, 255, 255], false);
        hand.click(hand.number(0));
        hand.typed("90");
        hand.key(Key::Escape);
        assert!(hand.open());
        hand.key(Key::Escape);
        assert_eq!((hand.open(), hand.given.borrow().len()), (false, 0), "then it is Cancel");
    }

    /// A number is dragged, hue round and round, and stepped by the wheel; the alpha has a
    /// strip and a number of its own.
    #[test]
    fn numbers_are_dragged_and_turned() {
        let mut hand = Hand::on([255, 0, 0, 255], true);
        let hue = hand.number(0);
        hand.drag(hue, hue - vec2(30.0, 0.0));
        assert_eq!(Part::Hue.number(&hand.colour()), 330.0);
        let green = hand.at(hand.number(4));
        let before = hand.colour().rgba();
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 1.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE };
        hand.frame(vec![egui::Event::PointerMoved(green)]);
        hand.frame(vec![wheel]);
        assert_eq!(hand.colour().rgba()[1], before[1] + 1);
        let strip = hand.lay().alpha.expect("a strip of alpha");
        hand.click(strip.center_bottom());
        assert_eq!(hand.colour().a, 0.0);
        hand.click(hand.number(6));
        hand.typed("50");
        hand.key(Key::Enter);
        assert_eq!(hand.given.borrow().last().map(|c| c[3]), Some(128));
    }

    /// On a phone held upright the set colours lie in two rows; on its side, and on a
    /// computer, in one.
    #[test]
    fn every_set_colour_is_found_where_it_is_shown() {
        for (phone, screen) in [(false, vec2(1200.0, 800.0)), (true, vec2(500.0, 1000.0)), (true, vec2(1000.0, 500.0))] {
            let _phone = phone.then(small::Phone::new);
            let mut hand = Hand::on_screen([1, 2, 3, 77], true, screen);
            let lay = hand.lay();
            assert_eq!(lay.across, if phone && screen.y > screen.x { 9 } else { 18 });
            for (k, value) in PRESETS.into_iter().enumerate() {
                let (row, column) = (k / lay.across, k % lay.across);
                let step = lay.set.width() / lay.across as f32;
                hand.click(lay.set.min + vec2(step * (column as f32 + 0.5), lay.tile * (row as f32 + 0.5)));
                let [r, g, b, _] = opaque(value);
                assert_eq!(hand.colour().rgba(), [r, g, b, 77], "{phone} {screen:?} {k}: the alpha is kept");
            }
        }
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

    /// Asked for from a popup (a gradient's stop, from the Timeline): it stays open under the
    /// dialog, and Enter is OK though it is.
    #[test]
    fn a_colour_asked_for_in_a_popup() {
        let ctx = egui::Context::default();
        let mut s = State::for_tests();
        let mut rgba = [1.0, 0.0, 0.0, 1.0];
        let (button_at, swatch_at) = (std::cell::Cell::new(Pos2::ZERO), std::cell::Cell::new(None));
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, rgba: &mut [f32; 4]| {
            time += 0.1;
            swatch_at.set(None);
            let input = egui::RawInput { events, time: Some(time), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                crate::modal::behind(&ctx, || {
                    let r = ui.button("the gradient");
                    button_at.set(r.rect.center());
                    egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                        crate::params::swatch(ui, "stop", rgba, "", ("Gradient Stop", true));
                        swatch_at.set(Some(ui.min_rect().min + vec2(15.0, 6.0)));
                    });
                });
                show(&ctx, &mut s);
            })
            .textures_delta
            .clear();
        };
        let button = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let mut click = |p: Pos2, rgba: &mut [f32; 4]| {
            for events in [vec![egui::Event::PointerMoved(p)], vec![button(p, true)], vec![button(p, false)], vec![], vec![]] {
                frame(events, rgba);
            }
        };
        click(pos2(-10.0, -10.0), &mut rgba);
        click(button_at.get(), &mut rgba);
        click(swatch_at.get().expect("the popup is open"), &mut rgba);
        let dialog = egui::AreaState::load(&ctx, Id::unique("colour dialog window")).expect("opened").rect();
        click(dialog.min + vec2(40.0, 80.0), &mut rgba);
        assert!(swatch_at.get().is_some(), "the popup stays");
        let picked = rgba;
        assert!(egui::Popup::is_any_open(&ctx) && picked != [1.0, 0.0, 0.0, 1.0]);
        frame(vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], &mut rgba);
        for _ in 0..3 {
            frame(vec![], &mut rgba);
        }
        assert!(ctx.data(|d| d.get_temp::<Session>(key())).is_none(), "Enter is OK");
        assert_eq!((rgba, swatch_at.get().is_some()), (picked, true));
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
