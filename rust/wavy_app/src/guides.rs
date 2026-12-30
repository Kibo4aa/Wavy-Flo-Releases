//! View > the grid, the Proportional Grid, rulers and guides: drawn over the
//! picture, never rendered. Guides are dragged out of the rulers, kept with
//! the project ("guides") and caught by snapping.

use crate::modal::ShowModal as _;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use wavy_core::project::{Json, Object, Scene};

use crate::app::State;
use crate::theme;

/// The rulers' width.
pub const RULER: f32 = 18.0;

/// A guide being dragged: 0 upright (x), 1 level (y).
pub struct Pull {
    axis: usize,
    index: Option<usize>,
    at: f64,
    gone: bool,
}

pub struct Rulers {
    pub rulers: bool,
    pub shown: bool,
    pub locked: bool,
    pub snap_grid: bool,
    pub proportional: bool,
    /// Grid Settings: the Main parted evenly into `cells` columns and rows, or
    /// else a line every `step` pixels of it; `parts` between.
    pub even: bool,
    pub cells: [i32; 2],
    pub step: i32,
    pub parts: i32,
    /// The grid's colour (its alpha is its strength).
    pub colour: [u8; 4],
    pub columns: i32,
    pub rows: i32,
    pub drag: Option<Pull>,
}

/// The grid as it comes: white, strong enough to be seen over any layer.
const GRID: [u8; 4] = [255, 255, 255, 90];
/// And its columns and rows.
const CELLS: [i32; 2] = [3, 3];

fn kept_text(key: &str) -> Option<String> {
    match wavy_script::settings::app_get("preview", key) {
        wavy_script::V::Str(t) => Some(t.to_string()),
        wavy_script::V::Int(i) => Some(i.to_string()),
        wavy_script::V::Num(n) => Some(n.to_string()),
        wavy_script::V::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn flag(key: &str, none: bool) -> bool {
    kept_text(key).map_or(none, |t| t == "true" || t == "1")
}

fn number(key: &str, none: i32) -> i32 {
    kept_text(key).and_then(|t| t.trim().parse::<f64>().ok()).map_or(none, |n| n as i32)
}

fn keep(key: &str, value: wavy_script::V) {
    wavy_script::settings::app_set("preview", key, &value);
}

/// "#aarrggbb", as Qt keeps the grid's colour.
fn colour_of(text: &str) -> Option<[u8; 4]> {
    let hex = text.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        8 => Some([byte(2)?, byte(4)?, byte(6)?, byte(0)?]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        _ => None,
    }
}

impl Rulers {
    /// How far apart the grid's lines lie across and down a Main `w` by `h`,
    /// in its pixels.
    fn grid_steps(&self, w: f64, h: f64) -> [f64; 2] {
        if self.even {
            [w / f64::from(self.cells[0].max(1)), h / f64::from(self.cells[1].max(1))]
        } else {
            [f64::from(self.step.max(1)); 2]
        }
    }
}

impl Default for Rulers {
    fn default() -> Rulers {
        Rulers {
            rulers: flag("rulers", false),
            shown: flag("guides", true),
            locked: false,
            snap_grid: flag("snapToGrid", false),
            proportional: flag("proportionalGrid", false),
            // One set to pixels before there was the choice stays so.
            even: flag("gridEven", kept_text("gridStep").is_none()),
            cells: [number("gridColumns", CELLS[0]).clamp(1, 64), number("gridRows", CELLS[1]).clamp(1, 64)],
            step: number("gridStep", 80).clamp(2, 4000),
            parts: number("gridSubdivisions", 1).clamp(1, 20),
            colour: kept_text("gridColor").and_then(|t| colour_of(&t)).unwrap_or(GRID),
            columns: number("proportionalColumns", 3).clamp(1, 64),
            rows: number("proportionalRows", 3).clamp(1, 64),
            drag: None,
        }
    }
}

pub fn toggle_rulers(s: &mut State) {
    s.viewer.shows.rulers.rulers = !s.viewer.shows.rulers.rulers;
    keep("rulers", wavy_script::V::Bool(s.viewer.shows.rulers.rulers));
}

pub fn toggle_shown(s: &mut State) {
    s.viewer.shows.rulers.shown = !s.viewer.shows.rulers.shown;
    keep("guides", wavy_script::V::Bool(s.viewer.shows.rulers.shown));
}

pub fn toggle_locked(s: &mut State) {
    s.viewer.shows.rulers.locked = !s.viewer.shows.rulers.locked;
}

/// Whether the grid was left on: off, until it is asked for.
pub fn grid_kept() -> bool {
    flag("grid", false)
}

pub fn toggle_grid(s: &mut State) {
    s.viewer.shows.grid = !s.viewer.shows.grid;
    keep("grid", wavy_script::V::Bool(s.viewer.shows.grid));
}

pub fn toggle_snap_grid(s: &mut State) {
    s.viewer.shows.rulers.snap_grid = !s.viewer.shows.rulers.snap_grid;
    keep("snapToGrid", wavy_script::V::Bool(s.viewer.shows.rulers.snap_grid));
}

pub fn toggle_proportional(s: &mut State) {
    s.viewer.shows.rulers.proportional = !s.viewer.shows.rulers.proportional;
    keep("proportionalGrid", wavy_script::V::Bool(s.viewer.shows.rulers.proportional));
}

// ---- The guides kept with the project -------------------------------------------

/// The Main's guides: upright places across (x), level places down (y).
pub fn read(scene: &Scene) -> [Vec<f64>; 2] {
    let list = |key: &str| {
        scene
            .extra
            .get("guides")
            .and_then(Json::as_object)
            .and_then(|o| o.get(key))
            .and_then(Json::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| match v {
                        Json::Double(d) => Some(*d),
                        Json::Integer(i) => Some(*i as f64),
                        _ => None,
                    })
                    .filter(|d| d.is_finite() && d.abs() < 1e6)
                    .take(500)
                    .collect()
            })
            .unwrap_or_default()
    };
    [list("x"), list("y")]
}

pub fn write(scene: &mut Scene, guides: &[Vec<f64>; 2]) {
    if guides[0].is_empty() && guides[1].is_empty() {
        scene.extra.remove("guides");
        return;
    }
    let mut o = Object::new();
    for (key, list) in ["x", "y"].into_iter().zip(guides) {
        o.insert(key, Json::Array(list.iter().map(|&d| Json::Double(d)).collect()));
    }
    scene.extra.insert("guides", Json::Object(o));
}

fn add(list: &mut Vec<f64>, at: f64) -> usize {
    if !at.is_finite() || list.iter().any(|g| (g - at).abs() < 1e-6) {
        return 0;
    }
    list.push(at);
    1
}

/// A change of the guides as one undo step.
fn change(s: &mut State, guides: &[Vec<f64>; 2]) {
    s.history.checkpoint(&s.scene);
    write(&mut s.scene, guides);
    s.mark();
}

fn show(s: &mut State) {
    if !s.viewer.shows.rulers.shown {
        toggle_shown(s);
    }
}

pub fn clear(s: &mut State) {
    let g = read(&s.scene);
    if g[0].is_empty() && g[1].is_empty() {
        s.status = "This Main has no guides.".into();
        return;
    }
    change(s, &[Vec::new(), Vec::new()]);
    s.status = "Guides cleared.".into();
}

/// View > Guides from Selected Layers: along the edges and through the middle
/// of each one's box.
pub fn from_layers(s: &mut State) {
    let mut guides = read(&s.scene);
    let mut added = 0;
    let frame = s.scene.frame;
    let targets = s.targets();
    for li in targets.iter().copied() {
        let l = &s.scene.layers[li];
        if ["camera", "light", "audio"].contains(&&*l.kind.to_str()) {
            continue;
        }
        let scene = s.scene.clone();
        let outline = s.renderer_ready().outline_in_main(&scene, li, frame);
        let Some(&first) = outline.first() else { continue };
        let (mut a, mut b, mut c, mut d) = (first.0, first.1, first.0, first.1);
        for (x, y) in outline {
            a = a.min(x);
            b = b.min(y);
            c = c.max(x);
            d = d.max(y);
        }
        if !(c > a && d > b) {
            continue;
        }
        added += add(&mut guides[0], a) + add(&mut guides[0], (a + c) / 2.0) + add(&mut guides[0], c);
        added += add(&mut guides[1], b) + add(&mut guides[1], (b + d) / 2.0) + add(&mut guides[1], d);
    }
    if added == 0 {
        s.status = if targets.is_empty() { "Select the layers to put guides round.".into() } else { "The selected layers have guides round them already.".into() };
        return;
    }
    change(s, &guides);
    show(s);
    s.status = format!("{added} guide{} along the selected layers' edges and through their middles.", if added == 1 { "" } else { "s" });
}

pub fn export(s: &mut State) {
    let g = read(&s.scene);
    let count = g[0].len() + g[1].len();
    if count == 0 {
        s.status = "This Main has no guides to export: drag some out of the rulers first.".into();
        return;
    }
    let mut dialog = rfd::FileDialog::new().set_title("Export Guides").add_filter("Guides", &["json"]).set_file_name("Guides.json");
    if let Some(folder) = s.path.as_ref().and_then(|p| p.parent()) {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.save_file() else { return };
    let mut o = Object::new();
    o.insert("kind", Json::String("Wavy-Flo guides".into()));
    o.insert("version", Json::Integer(1));
    o.insert("width", Json::Integer(i64::from(s.scene.width)));
    o.insert("height", Json::Integer(i64::from(s.scene.height)));
    for (key, list) in ["x", "y"].into_iter().zip(&g) {
        o.insert(key, Json::Array(list.iter().map(|&d| Json::Double(d)).collect()));
    }
    let mut text = Vec::new();
    wavy_core::project::value::write_object_text(&o, false, &mut text);
    s.status = match std::fs::write(&path, text) {
        Ok(()) => format!("{count} guide{} exported.", if count == 1 { "" } else { "s" }),
        Err(why) => format!("The guides could not be written: {why}."),
    };
}

/// View > Import Guides: added to the Main's own, in proportion when made on
/// a Main of another size.
pub fn import(s: &mut State) {
    let Some(path) = rfd::FileDialog::new().set_title("Import Guides").add_filter("Guides", &["json"]).pick_file() else { return };
    let added = std::fs::read(&path).ok().and_then(|bytes| import_bytes(s, &bytes));
    s.status = match added {
        None => "That file holds no guides: pick one Export Guides wrote.".into(),
        Some(0) => "Those guides are all here already.".into(),
        Some(n) => format!("{n} guide{} imported.", if n == 1 { "" } else { "s" }),
    };
}

fn import_bytes(s: &mut State, bytes: &[u8]) -> Option<usize> {
    let doc = wavy_core::json::parse(bytes);
    let Json::Object(file) = Json::read(&doc, doc.root()) else { return None };
    if file.text("kind").to_string() != "Wavy-Flo guides" {
        return None;
    }
    let number = |v: Option<&Json>, none: f64| match v {
        Some(Json::Double(d)) => *d,
        Some(Json::Integer(i)) => *i as f64,
        _ => none,
    };
    let (width, height) = (number(file.get("width"), f64::from(s.scene.width)), number(file.get("height"), f64::from(s.scene.height)));
    let scales = [if width > 0.0 { f64::from(s.scene.width) / width } else { 1.0 }, if height > 0.0 { f64::from(s.scene.height) / height } else { 1.0 }];
    let mut guides = read(&s.scene);
    let mut added = 0;
    for (axis, key) in ["x", "y"].into_iter().enumerate() {
        for v in file.get(key).and_then(Json::as_array).into_iter().flatten() {
            let at = number(Some(v), f64::NAN);
            added += add(&mut guides[axis], at * scales[axis]);
        }
    }
    if added > 0 {
        change(s, &guides);
        show(s);
    }
    Some(added)
}

// ---- Snapping ----------------------------------------------------------------------

/// The lines a drag can be caught on besides the layers: Snap to Grid's grid,
/// and with Snapping on the guides and the Proportional Grid.
pub fn snap_lines(s: &State, scene: &Scene, snapping: bool, xs: &mut Vec<f64>, ys: &mut Vec<f64>) {
    let r = &s.viewer.shows.rulers;
    let (w, h) = (f64::from(scene.width), f64::from(scene.height));
    if r.snap_grid {
        let [across, down] = r.grid_steps(w, h).map(|step| step / f64::from(r.parts.max(1)));
        let mut x = 0.0;
        while x <= w + 1e-6 {
            xs.push(x);
            x += across;
        }
        let mut y = 0.0;
        while y <= h + 1e-6 {
            ys.push(y);
            y += down;
        }
    }
    if !snapping {
        return;
    }
    if r.proportional {
        xs.extend((1..r.columns).map(|i| w * f64::from(i) / f64::from(r.columns)));
        ys.extend((1..r.rows).map(|i| h * f64::from(i) / f64::from(r.rows)));
    }
    if r.shown {
        let g = read(scene);
        xs.extend_from_slice(&g[0]);
        ys.extend_from_slice(&g[1]);
    }
}

// ---- Drawing ------------------------------------------------------------------------

/// Grid Settings' grid and the Proportional Grid over the picture. Each line
/// has a darker one (for a dark colour, a lighter) right beside it, so that it
/// shows over a layer of any colour.
pub fn draw_grids(painter: &egui::Painter, s: &State, plate: Rect, grid_on: bool) {
    use egui::emath::GuiRounding;
    let r = &s.viewer.shows.rulers;
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let clip = painter.with_clip_rect(plate.intersect(painter.clip_rect()));
    let (sx, sy) = (f64::from(plate.width()) / w, f64::from(plate.height()) / h);
    if grid_on {
        let [red, green, blue, alpha] = r.colour;
        let light = u32::from(red) * 3 + u32::from(green) * 6 + u32::from(blue) > 1275;
        let beside = if light { 0 } else { 255 };
        let per_point = painter.pixels_per_point();
        let pixel = 1.0 / per_point;
        // On whole pixels: one line of each, not two at half the strength.
        let lines = |first: [f64; 2], step: [f64; 2], alpha: u8| {
            let pens = [(pixel, Color32::from_rgba_unmultiplied(beside, beside, beside, alpha)), (0.0, Color32::from_rgba_unmultiplied(red, green, blue, alpha))];
            for (aside, colour) in pens {
                let pen = Stroke::new(pixel, colour);
                for x in (0..).map(|k| first[0] + step[0] * f64::from(k)).take_while(|&x| x < w - 1e-6) {
                    let x = (plate.left() + (x * sx) as f32).round_to_pixel_center(per_point) + aside;
                    clip.line_segment([Pos2::new(x, plate.top()), Pos2::new(x, plate.bottom())], pen);
                }
                for y in (0..).map(|k| first[1] + step[1] * f64::from(k)).take_while(|&y| y < h - 1e-6) {
                    let y = (plate.top() + (y * sy) as f32).round_to_pixel_center(per_point) + aside;
                    clip.line_segment([Pos2::new(plate.left(), y), Pos2::new(plate.right(), y)], pen);
                }
            }
        };
        let step = r.grid_steps(w, h);
        let parts = r.parts.max(1);
        if parts > 1 && (step[0] * sx).min(step[1] * sy) / f64::from(parts) >= 4.0 {
            for k in 1..parts {
                lines(step.map(|s| s * f64::from(k) / f64::from(parts)), step, (alpha / 2).max(1));
            }
        }
        if r.even {
            // None on the Main's own edge.
            lines(step, step, alpha);
        } else {
            // Far out, only as many as can be told apart.
            let mut every = step[0];
            while every * sx.min(sy) < 6.0 && every < f64::from(1 << 20) {
                every *= 2.0;
            }
            lines([0.0; 2], [every; 2], alpha);
        }
    }
    if r.proportional {
        for pen in [Stroke::new(3.0, Color32::from_black_alpha(90)), Stroke::new(1.0, Color32::from_white_alpha(170))] {
            for i in 1..r.columns.max(1) {
                let x = (plate.left() + plate.width() * i as f32 / r.columns as f32).round();
                clip.line_segment([Pos2::new(x, plate.top()), Pos2::new(x, plate.bottom())], pen);
            }
            for i in 1..r.rows.max(1) {
                let y = (plate.top() + plate.height() * i as f32 / r.rows as f32).round();
                clip.line_segment([Pos2::new(plate.left(), y), Pos2::new(plate.right(), y)], pen);
            }
        }
    }
}

fn over_ruler(r: &Rulers, area: Rect, at: Pos2) -> bool {
    r.rulers && (at.x < area.left() + RULER || at.y < area.top() + RULER)
}

/// The guides, the rulers, and the guide being dragged.
pub fn draw(painter: &egui::Painter, s: &State, area: Rect, plate: Rect) {
    let r = &s.viewer.shows.rulers;
    let guides = read(&s.scene);
    let pulling = r.drag.as_ref();
    if !r.rulers && pulling.is_none() && !(r.shown && (!guides[0].is_empty() || !guides[1].is_empty())) {
        return;
    }
    let (w, h) = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
    let (sx, sy) = (f64::from(plate.width()) / w, f64::from(plate.height()) / h);
    let x_on = |x: f64| plate.left() + (x * sx) as f32;
    let y_on = |y: f64| plate.top() + (y * sy) as f32;
    let inset = if r.rulers { RULER } else { 0.0 };
    let inner = Rect::from_min_max(area.min + Vec2::splat(inset), area.max);
    let ink = Color32::from_rgb(72, 196, 255);
    let pulled = Color32::from_rgb(170, 228, 255);
    if r.shown || pulling.is_some() {
        let clip = painter.with_clip_rect(inner);
        for (axis, list) in guides.iter().enumerate() {
            for (i, &g) in list.iter().enumerate() {
                if pulling.is_some_and(|p| p.axis == axis && p.index == Some(i)) {
                    continue;
                }
                if axis == 0 {
                    let x = x_on(g).floor() + 0.5;
                    clip.line_segment([Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())], Stroke::new(1.0, ink));
                } else {
                    let y = y_on(g).floor() + 0.5;
                    clip.line_segment([Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], Stroke::new(1.0, ink));
                }
            }
        }
        if let Some(p) = pulling.filter(|p| !p.gone) {
            if p.axis == 0 {
                let x = x_on(p.at).floor() + 0.5;
                clip.line_segment([Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())], Stroke::new(1.0, pulled));
            } else {
                let y = y_on(p.at).floor() + 0.5;
                clip.line_segment([Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], Stroke::new(1.0, pulled));
            }
            if let Some(pointer) = painter.ctx().pointer_latest_pos() {
                let label = format!("{} {:.0}", if p.axis == 0 { "x" } else { "y" }, p.at);
                let at = pointer + Vec2::new(12.0, -24.0);
                let galley = clip.layout_no_wrap(label, FontId::proportional(10.0), pulled);
                let plate = Rect::from_min_size(at, Vec2::new(galley.size().x + 10.0, 16.0));
                clip.rect_filled(plate, 3.0, Color32::from_black_alpha(180));
                clip.galley(plate.center() - galley.size() / 2.0, galley, pulled);
            }
        }
    }
    if !r.rulers {
        return;
    }
    let face = theme::hex(0x252525);
    let inside = theme::hex(0x2E2E2E);
    let edge = theme::hex(0x3A3A3A);
    let tick = theme::hex(0x6E6E6E);
    let text = theme::hex(0x9A9A9A);
    let top = Rect::from_min_max(Pos2::new(area.left() + RULER, area.top()), Pos2::new(area.right(), area.top() + RULER));
    let left = Rect::from_min_max(Pos2::new(area.left(), area.top() + RULER), Pos2::new(area.left() + RULER, area.bottom()));
    painter.rect_filled(Rect::from_min_size(area.min, Vec2::new(area.width(), RULER)), 0.0, face);
    painter.rect_filled(Rect::from_min_size(area.min, Vec2::new(RULER, area.height())), 0.0, face);
    painter.rect_filled(Rect::from_min_max(Pos2::new(plate.left(), top.top()), Pos2::new(plate.right(), top.bottom())).intersect(top), 0.0, inside);
    painter.rect_filled(Rect::from_min_max(Pos2::new(left.left(), plate.top()), Pos2::new(left.right(), plate.bottom())).intersect(left), 0.0, inside);
    painter.line_segment([Pos2::new(area.left(), area.top() + RULER - 0.5), Pos2::new(area.right(), area.top() + RULER - 0.5)], Stroke::new(1.0, edge));
    painter.line_segment([Pos2::new(area.left() + RULER - 0.5, area.top()), Pos2::new(area.left() + RULER - 0.5, area.bottom())], Stroke::new(1.0, edge));
    // Numbers at least fifty screen pixels apart, marks at least five.
    let per = sx.min(sy).max(1e-9);
    let mut step = 1.0;
    for candidate in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1e3, 2e3, 5e3, 1e4, 2e4, 5e4, 1e5, 2e5, 5e5, 1e6] {
        step = candidate;
        if step * per >= 50.0 {
            break;
        }
    }
    let mut minor = step / 10.0;
    for divisor in [5.0, 2.0, 1.0] {
        if minor * per < 5.0 || minor < 1.0 {
            minor = step / divisor;
        }
    }
    for across in [true, false] {
        let strip = if across { top } else { left };
        let origin = f64::from(if across { plate.left() } else { plate.top() });
        let scale = if across { sx } else { sy };
        let low = (f64::from(if across { strip.left() } else { strip.top() }) - origin) / scale;
        let high = (f64::from(if across { strip.right() } else { strip.bottom() }) - origin) / scale;
        let (first, last) = ((low / minor).floor() as i64, (high / minor).ceil() as i64);
        let clip = painter.with_clip_rect(strip);
        for k in first..=last.min(first + 5000) {
            let value = k as f64 * minor;
            let major = (value - (value / step).round() * step).abs() < minor * 0.01;
            let half = !major && (value - (value / (step / 2.0)).round() * (step / 2.0)).abs() < minor * 0.01;
            let at = (origin + value * scale).floor() as f32 + 0.5;
            let length = if major { 9.0 } else if half { 6.0 } else { 4.0 };
            let pen = Stroke::new(1.0, if major { text } else { tick });
            if across {
                clip.line_segment([Pos2::new(at, strip.bottom() - length), Pos2::new(at, strip.bottom() - 1.0)], pen);
            } else {
                clip.line_segment([Pos2::new(strip.right() - length, at), Pos2::new(strip.right() - 1.0, at)], pen);
            }
            if !major {
                continue;
            }
            let number = format!("{}", value.round() as i64);
            if across {
                clip.text(Pos2::new(at + 3.0, strip.top() + 6.0), Align2::LEFT_CENTER, number, FontId::proportional(9.0), text);
            } else {
                // Read upwards along the left ruler.
                let galley = clip.layout_no_wrap(number, FontId::proportional(9.0), text);
                let pos = Pos2::new(strip.left() + 1.0, at - 3.0);
                let shape = egui::epaint::TextShape::new(pos, galley, text).with_angle(-std::f32::consts::FRAC_PI_2);
                clip.add(shape);
            }
        }
    }
    if r.shown {
        let clip = painter.with_clip_rect(top);
        for &x in &guides[0] {
            let at = x_on(x).floor() + 0.5;
            clip.line_segment([Pos2::new(at, top.top()), Pos2::new(at, top.bottom() - 1.0)], Stroke::new(1.0, ink));
        }
        let clip = painter.with_clip_rect(left);
        for &y in &guides[1] {
            let at = y_on(y).floor() + 0.5;
            clip.line_segment([Pos2::new(left.left(), at), Pos2::new(left.right() - 1.0, at)], Stroke::new(1.0, ink));
        }
    }
    painter.rect_filled(Rect::from_min_size(area.min, Vec2::splat(RULER - 1.0)), 0.0, face);
}

/// The guide under a point of the viewer, within four pixels.
fn guide_at(s: &State, area: Rect, plate: Rect, at: Pos2) -> Option<(usize, usize)> {
    let r = &s.viewer.shows.rulers;
    if !r.shown || r.locked || over_ruler(r, area, at) {
        return None;
    }
    let guides = read(&s.scene);
    let sx = plate.width() / s.scene.width.max(1) as f32;
    let sy = plate.height() / s.scene.height.max(1) as f32;
    let mut best: Option<(f32, usize, usize)> = None;
    for (axis, list) in guides.iter().enumerate() {
        for (i, &g) in list.iter().enumerate() {
            let on = if axis == 0 { plate.left() + g as f32 * sx - at.x } else { plate.top() + g as f32 * sy - at.y };
            if on.abs() < 4.5 && best.is_none_or(|b| on.abs() < b.0) {
                best = Some((on.abs(), axis, i));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Guides pulled out of the rulers and moved: true while the press is theirs.
pub fn interact(ui: &egui::Ui, s: &mut State, response: &egui::Response, area: Rect, plate: Rect, select_tool: bool) -> bool {
    let (pointer, down, pressed) = ui.input(|i| (i.pointer.interact_pos().or(i.pointer.hover_pos()), i.pointer.primary_down(), i.pointer.primary_pressed()));
    let to_main = |p: Pos2, axis: usize| {
        let at = if axis == 0 { f64::from((p.x - plate.left()) / plate.width().max(1.0)) * f64::from(s.scene.width) } else { f64::from((p.y - plate.top()) / plate.height().max(1.0)) * f64::from(s.scene.height) };
        at.round()
    };
    if s.viewer.shows.rulers.drag.is_some() {
        let Some(p) = pointer else { return true };
        let gone = over_ruler(&s.viewer.shows.rulers, area, p) || !area.contains(p);
        let axis = s.viewer.shows.rulers.drag.as_ref().map_or(0, |d| d.axis);
        let at = to_main(p, axis);
        if let Some(d) = s.viewer.shows.rulers.drag.as_mut() {
            d.at = at;
            d.gone = gone;
        }
        ui.ctx().set_cursor_icon(if axis == 0 { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        if !down {
            release(s);
        }
        return true;
    }
    let Some(p) = pointer.filter(|p| area.contains(*p)) else { return false };
    if !response.hovered() {
        return false;
    }
    if over_ruler(&s.viewer.shows.rulers, area, p) {
        if pressed && !(p.x < area.left() + RULER && p.y < area.top() + RULER) {
            let axis = usize::from(p.y < area.top() + RULER);
            let at = to_main(p, axis);
            show(s);
            s.viewer.shows.rulers.drag = Some(Pull { axis, index: None, at, gone: true });
        }
        return true;
    }
    if select_tool {
        if let Some((axis, index)) = guide_at(s, area, plate, p) {
            ui.ctx().set_cursor_icon(if axis == 0 { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
            if pressed {
                let at = to_main(p, axis);
                s.viewer.shows.rulers.drag = Some(Pull { axis, index: Some(index), at, gone: false });
                return true;
            }
        }
    }
    false
}

fn release(s: &mut State) {
    let Some(d) = s.viewer.shows.rulers.drag.take() else { return };
    let mut guides = read(&s.scene);
    let place = format!("{} {:.0}", if d.axis == 0 { "x" } else { "y" }, d.at);
    let list = &mut guides[d.axis];
    let said = match d.index.filter(|&i| i < list.len()) {
        None if d.gone => return,
        None => {
            list.push(d.at);
            format!("A guide at {place}. Drag it onto a ruler to take it away; snapping catches on it.")
        }
        Some(i) if d.gone => {
            list.remove(i);
            "Guide taken away.".into()
        }
        Some(i) if list[i] != d.at => {
            list[i] = d.at;
            format!("Guide moved to {place}.")
        }
        Some(_) => return,
    };
    change(s, &guides);
    s.status = said;
}

// ---- Grid Settings ------------------------------------------------------------------

#[derive(Clone)]
pub struct Settings {
    even: bool,
    cells: [i32; 2],
    step: i32,
    parts: i32,
    colour: [u8; 3],
    strength: f64,
    columns: i32,
    rows: i32,
}

pub fn open_settings(s: &mut State) {
    let r = &s.viewer.shows.rulers;
    s.grid_settings = Some(Settings { even: r.even, cells: r.cells, step: r.step, parts: r.parts, colour: [r.colour[0], r.colour[1], r.colour[2]], strength: f64::from(r.colour[3]) / 2.55, columns: r.columns, rows: r.rows });
}

pub fn windows(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.grid_settings.take() else { return };
    let mut answer = None;
    egui::Window::new("Grid Settings").collapsible(false).resizable(false).show_modal(ctx, |ui| {
        egui::Grid::new("grid settings").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Grid");
            const KINDS: [&str; 2] = ["A line every so many pixels", "Columns and rows"];
            egui::ComboBox::from_id_salt("grid kind").width(190.0).selected_text(KINDS[usize::from(d.even)]).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.even, true, KINDS[1]);
                ui.selectable_value(&mut d.even, false, KINDS[0]);
            });
            ui.end_row();
            if d.even {
                for (name, cells) in ["Grid columns", "Grid rows"].into_iter().zip(&mut d.cells) {
                    ui.label(name);
                    ui.add(crate::params::DialogNumber::new(cells).range(1..=64));
                    ui.end_row();
                }
            } else {
                ui.label("Grid line every");
                ui.add(crate::params::DialogNumber::new(&mut d.step).range(2..=4000).suffix(" px"));
                ui.end_row();
            }
            ui.label("Subdivisions");
            ui.add(crate::params::DialogNumber::new(&mut d.parts).range(1..=20)).on_hover_text("Lines between the grid's lines, half as strong; Snap to Grid catches on them too");
            ui.end_row();
            ui.label("Colour");
            crate::theme::rgb_button(ui, &mut d.colour, "Grid Colour");
            ui.end_row();
            ui.label("Strength");
            ui.add(crate::params::DialogNumber::new(&mut d.strength).range(0.4..=100.0).max_decimals(1).suffix(" %"));
            ui.end_row();
            ui.label("Proportional Grid (View > Grids and Guides > Proportional Grid, Alt+')");
            ui.end_row();
            ui.label("Columns");
            ui.add(crate::params::DialogNumber::new(&mut d.columns).range(1..=64));
            ui.end_row();
            ui.label("Rows");
            ui.add(crate::params::DialogNumber::new(&mut d.rows).range(1..=64));
            ui.end_row();
        });
        ui.add_space(4.0);
        answer = crate::modal::ok_cancel_after(ui, "OK", false, |ui| {
            if ui.button("Restore Defaults").clicked() {
                d = Settings { even: true, cells: CELLS, step: 80, parts: 1, colour: [255, 255, 255], strength: f64::from(GRID[3]) / 2.55, columns: 3, rows: 3 };
            }
        });
    });
    match answer {
        None => s.grid_settings = Some(d),
        Some(false) => {}
        Some(true) => {
            let r = &mut s.viewer.shows.rulers;
            r.even = d.even;
            r.cells = d.cells.map(|n| n.clamp(1, 64));
            r.step = d.step.clamp(2, 4000);
            r.parts = d.parts.clamp(1, 20);
            let alpha = (d.strength * 2.55).round().clamp(1.0, 255.0) as u8;
            r.colour = [d.colour[0], d.colour[1], d.colour[2], alpha];
            r.columns = d.columns.clamp(1, 64);
            r.rows = d.rows.clamp(1, 64);
            keep("gridEven", wavy_script::V::Bool(r.even));
            keep("gridColumns", wavy_script::V::Int(r.cells[0]));
            keep("gridRows", wavy_script::V::Int(r.cells[1]));
            keep("gridStep", wavy_script::V::Int(r.step));
            keep("gridSubdivisions", wavy_script::V::Int(r.parts));
            keep("gridColor", wavy_script::V::from(format!("#{:02x}{:02x}{:02x}{:02x}", r.colour[3], r.colour[0], r.colour[1], r.colour[2])));
            keep("proportionalColumns", wavy_script::V::Int(r.columns));
            keep("proportionalRows", wavy_script::V::Int(r.rows));
            let parts = if r.parts > 1 { format!(", {} parts between", r.parts) } else { String::new() };
            let grid = if r.even { format!("{} by {}", r.cells[0], r.cells[1]) } else { format!("a line every {} px", r.step) };
            s.status = format!("Grid: {grid}{parts}. Proportional Grid: {} by {}.", r.columns, r.rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's report: the grid seemed covered by any layer, its lines too
    /// faint to be seen. It is off until asked for, and then drawn in lines
    /// that show over a white layer and over a black one.
    #[test]
    fn the_grid_shows_over_light_and_dark_layers() {
        let mut s = State::for_tests();
        s.viewer.shows.rulers.colour = GRID;
        let ctx = egui::Context::default();
        let plate = Rect::from_min_size(Pos2::ZERO, egui::vec2(640.0, 360.0));
        let drawn = |s: &State, on: bool| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw_grids(&ui.painter().with_clip_rect(plate), s, plate, on));
            out.textures_delta.clear();
            let ink = |c: &egui::epaint::ClippedShape| match &c.shape {
                egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
                _ => None,
            };
            out.shapes.iter().filter_map(ink).collect::<Vec<_>>()
        };
        assert!(drawn(&s, false).is_empty());
        let inks = drawn(&s, true);
        // What a line makes of the layer under it, one channel.
        let over = |ink: &Color32, under: f32| f32::from(ink.r()) + under * (1.0 - f32::from(ink.a()) / 255.0);
        for under in [0.0, 128.0, 255.0] {
            assert!(inks.iter().any(|i| (over(i, under) - under).abs() > 40.0), "seen over {under}");
        }
        // A colour of one's own keeps a line that shows where it does not.
        s.viewer.shows.rulers.colour = [0, 0, 0, 90];
        assert!(drawn(&s, true).iter().any(|i| over(i, 0.0) > 40.0));
    }

    /// The owner's grid: three by three even parts, and Snap to Grid catching
    /// on their edges.
    #[test]
    fn the_grid_is_three_by_three() {
        let mut s = State::for_tests();
        let r = &mut s.viewer.shows.rulers;
        (r.even, r.cells, r.parts, r.proportional, r.snap_grid) = (true, CELLS, 1, false, true);
        s.change(|scene| (scene.width, scene.height) = (1920, 1080));
        let ctx = egui::Context::default();
        let plate = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 540.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw_grids(&ui.painter().with_clip_rect(plate), &s, plate, true));
        out.textures_delta.clear();
        let (mut upright, mut level) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        for c in &out.shapes {
            if let egui::Shape::LineSegment { points: [a, b], .. } = &c.shape {
                // To the ten pixels: each line and the one beside it are one.
                if a.x == b.x { upright.insert((a.x / 10.0).floor() as i32) } else { level.insert((a.y / 10.0).floor() as i32) };
            }
        }
        assert_eq!((upright.into_iter().collect::<Vec<_>>(), level.into_iter().collect::<Vec<_>>()), (vec![32, 64], vec![18, 36]));
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        snap_lines(&s, &s.scene, false, &mut xs, &mut ys);
        assert_eq!((xs, ys), (vec![0.0, 640.0, 1280.0, 1920.0], vec![0.0, 360.0, 720.0, 1080.0]));
        // Every so many pixels, as before.
        s.viewer.shows.rulers.even = false;
        s.viewer.shows.rulers.step = 540;
        let mut ys = Vec::new();
        snap_lines(&s, &s.scene, false, &mut Vec::new(), &mut ys);
        assert_eq!(ys, [0.0, 540.0, 1080.0]);
    }

    #[test]
    fn guides_kept_with_the_project() {
        let mut s = State::for_tests();
        write(&mut s.scene, &[vec![100.0], vec![50.0, 60.0]]);
        let text = wavy_core::project::write_project(&s.scene, false);
        let back = wavy_core::project::read_project(&text).expect("a project");
        assert_eq!(read(&back), [vec![100.0], vec![50.0, 60.0]]);
        let file = br#"{"kind":"Wavy-Flo guides","version":1,"width":960,"height":540,"x":[50],"y":[25]}"#;
        assert_eq!(import_bytes(&mut s, file), Some(0));
        let file = br#"{"kind":"Wavy-Flo guides","version":1,"width":960,"height":540,"x":[10],"y":[]}"#;
        assert_eq!(import_bytes(&mut s, file), Some(1));
        assert_eq!(read(&s.scene)[0], vec![100.0, 20.0]);
        assert!(colour_of("#07ffffff") == Some([255, 255, 255, 7]));
    }
}
