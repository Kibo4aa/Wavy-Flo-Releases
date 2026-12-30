//! Wavy-Flo's looks (src/ui_theme.h and the palette main.cpp sets): Dark,
//! the one every panel is drawn in -- the panels, fields, lines and writing
//! in the colours the Qt program draws them in, and its interface face,
//! Segoe UI -- Grey, neutral greys as After Effects has them, Light, and
//! Classic, the flat dark greys and gold values the owner approved on
//! 22 December 2026 (usulan-tampilan/cs6-2026-12-22/gelap-rata), in Tahoma.
//!
//! Every other look is Dark turned, one colour at a time (`turned`), so
//! nothing drawn for Dark needs a second set of colours: the greys of the
//! panels, fields, lines and writing move along a lightness curve -- Grey
//! lifts them and takes the blue out of them, Light turns them over so the
//! panels go pale and the writing on them dark -- and keep their order; a
//! colour of its own (a value's blue, a key, a warning) keeps its hue, on
//! Light taken deeper to read on white. The hairlines are given by hand on
//! Light, where turning them over would leave them as pale as the panel.
//! The colours here are Dark's, asked for as the look that is on has them;
//! a person's own colour (a swatch, a label) is not turned.
//!
//! Classic's rules, for whatever is drawn next: one flat colour to a surface,
//! no gradient, bevel or inner shadow; no dark box behind a value; a value is
//! gold and its unit quiet; what is on is a lighter button with a gold mark;
//! only a field typed in has a box. Where that takes more than turning a
//! colour, `classic()` asks for the look and `two` gives a colour for each.

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::epaint::text::{FontPriority, GlyphBitmap, GlyphRasterizer, GlyphRasterizerRequest, RasterizedGlyph};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};

/// Wavy-Flo's looks (ui_theme::Look).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Dark = 0,
    Grey = 1,
    Light = 2,
    Classic = 3,
}

pub const LOOKS: [Look; 4] = [Look::Classic, Look::Dark, Look::Grey, Look::Light];

impl Look {
    /// lookName.
    pub fn name(self) -> &'static str {
        match self {
            Look::Dark => "Dark",
            Look::Grey => "Grey",
            Look::Light => "Light",
            Look::Classic => "Classic",
        }
    }

    /// lookNamed, and Classic: Dark for anything else.
    pub fn named(name: &str) -> Look {
        match name.to_ascii_lowercase().as_str() {
            "grey" | "gray" => Look::Grey,
            "light" => Look::Light,
            "classic" => Look::Classic,
            _ => Look::Dark,
        }
    }
}

static LOOK: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    static WORN: std::cell::Cell<Option<Look>> = const { std::cell::Cell::new(None) };
}

/// A look for one test alone: the others run beside it in theirs.
#[cfg(test)]
pub struct Worn;

#[cfg(test)]
impl Drop for Worn {
    fn drop(&mut self) {
        WORN.set(None);
    }
}

#[cfg(test)]
pub fn wear(look: Look) -> Worn {
    WORN.set(Some(look));
    Worn
}

/// The look that is on.
pub fn look() -> Look {
    #[cfg(test)]
    if let Some(worn) = WORN.get() {
        return worn;
    }
    match LOOK.load(Ordering::Relaxed) {
        1 => Look::Grey,
        2 => Look::Light,
        3 => Look::Classic,
        _ => Look::Dark,
    }
}

/// Whether Classic is on: for what it draws another way, not only in another
/// colour.
pub fn classic() -> bool {
    look() == Look::Classic
}

/// `of_classic` while Classic is on, `other` in the other looks.
pub fn pick<T>(of_classic: T, other: T) -> T {
    if classic() {
        of_classic
    } else {
        other
    }
}

/// A colour of Dark's by its number, or on Classic the one given for it.
pub fn two(v: u32, of_classic: u32) -> Color32 {
    if classic() {
        dark(of_classic)
    } else {
        hex(v)
    }
}

/// A colour of Dark's, by its number.
const fn dark(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// A colour of Dark's by its number, in the look that is on.
pub fn hex(v: u32) -> Color32 {
    turned(dark(v), look())
}

/// A colour's button, for a colour as Wavy-Flo keeps one (sRGB floats,
/// straight alpha): a click opens the colour dialog, called `title`, with an
/// alpha strip if `alpha`.
pub fn colour_button(ui: &mut egui::Ui, rgba: &mut [f32; 4], title: &str, alpha: bool) -> egui::Response {
    let (edit, mut response) = colour_field(ui, rgba, title, alpha);
    if edit.changed {
        response.mark_changed();
    }
    response
}

/// [`colour_button`], saying what the dialog did as a control's edit does.
pub fn colour_field(ui: &mut egui::Ui, rgba: &mut [f32; 4], title: &str, alpha: bool) -> (crate::params::Edit, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(ui.spacing().interact_size, egui::Sense::click());
    let edit = crate::colorpick::edit(ui, &response, response.id, title, alpha, rgba);
    // As egui draws a colour: over checks, in a frame.
    let [r, g, b, a] = rgba.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if ui.is_rect_visible(rect) {
        let looks = ui.style().interact(&response);
        let at = rect.expand(looks.expansion);
        egui::color_picker::show_color_at(ui.painter(), Color32::from_rgba_unmultiplied(r, g, b, a), at);
        ui.painter().rect_stroke(at, 2.0, (1.0, looks.bg_fill), egui::StrokeKind::Inside);
    }
    (edit, response)
}

/// [`colour_button`] for an opaque colour kept in eight bits.
pub fn rgb_button(ui: &mut egui::Ui, rgb: &mut [u8; 3], title: &str) -> egui::Response {
    let mut rgba = [rgb[0], rgb[1], rgb[2], 255].map(|v| f32::from(v) / 255.0);
    let response = colour_button(ui, &mut rgba, title, false);
    if response.changed() {
        *rgb = [rgba[0], rgba[1], rgba[2]].map(|v| (v * 255.0).round() as u8);
    }
    response
}

/// QColor::getHslF: hue (0..1, -1 for a grey), saturation, lightness.
fn hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (delta, sum) = (max - min, max + min);
    let l = sum / 2.0;
    if delta.abs() < 1e-6 {
        return (-1.0, 0.0, l);
    }
    let s = if l < 0.5 { delta / sum } else { delta / (2.0 - sum) };
    let mut h = if r == max {
        (g - b) / delta
    } else if g == max {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    } * 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    (h / 360.0, s, l)
}

/// QColor::fromHslF, in 0..1 components.
fn from_hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 0.0 {
        return [l; 3];
    }
    let h = if h >= 1.0 { 0.0 } else { h.max(0.0) };
    let t2 = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let t1 = 2.0 * l - t2;
    [h + 1.0 / 3.0, h, h - 1.0 / 3.0].map(|mut t| {
        if t < 0.0 {
            t += 1.0;
        } else if t > 1.0 {
            t -= 1.0;
        }
        if t * 6.0 < 1.0 {
            t1 + (t2 - t1) * t * 6.0
        } else if t * 2.0 < 1.0 {
            t2
        } else if t * 3.0 < 2.0 {
            t1 + (t2 - t1) * (2.0 / 3.0 - t) * 6.0
        } else {
            t1
        }
    })
}

/// Colours given by hand on Light, keyed by Dark's: where the curve would
/// leave a line as pale as the panel under it.
fn by_hand(rgb: u32) -> Option<u32> {
    Some(match rgb {
        0x141416 => 0xC9CBD2, // the effect rows' and timeline's rules
        0x18181C => 0xCCCED4,
        0x1A1A1E => 0xCFD1D7,
        0x202227 => 0xC6C8CF,
        0x222429 => 0xC9CBD1,
        0x282828 => 0xC4C4C8, // bars' borders, the window's separators
        0x0F1015 => 0xA9ADB8, // a swatch's frame
        _ => return None,
    })
}

/// Classic's own colours, keyed by Dark's: the rows chosen, the buttons that
/// are on, and what the curve would not land on.
fn classic_by_hand(rgb: u32) -> Option<u32> {
    Some(match rgb {
        0x2D8CFF | 0x38A4FF | 0x3E9BFF | 0x3B82F6 => 0xE2AD49, // a value, what is on
        0x59A5FF | 0x4DA3FF | 0x4DA6FF | 0x52A5FF | 0x4CA3FF | 0x6EB9FF | 0x80BFFF | 0x439BFF => 0xF0C267, // the same pointed at
        0x569CD6 | 0x9CDCFE | 0x6CB6FF => rgb, // code's colours, and links
        0x253548 | 0x202D3E => 0x4E4E4E,       // a row chosen, over the names
        0x2A374A => 0x424242,                  // and over the time
        0x162E4C | 0x1D2C44 | 0x1B3F6E => 0x585858, // a button that is on
        0x1C3A60 => 0x626262,
        0xE8C547 => 0xCACACA, // a key
        0xFF5A4E => 0xE0392D, // the playhead
        0xE09830 => 0xE2AD49,
        _ => return None,
    })
}

/// Classic's grey for a grey of Dark's, both 0..255: straight lines between
/// the greys the drawings give.
fn classic_grey(l: f32) -> f32 {
    const CURVE: [(f32, f32); 17] = [
        (0.0, 18.0),
        (10.0, 34.0),   // the viewer's surround
        (20.0, 38.0),   // rules
        (24.0, 46.0),   // bars
        (30.0, 51.0),   // panels
        (34.0, 55.0),
        (38.0, 61.0),   // fields
        (42.0, 69.0),   // buttons
        (51.0, 80.0),   // a button pointed at, a field's edge
        (58.0, 88.0),
        (68.0, 96.0),
        (85.0, 116.0),  // what cannot be used
        (102.0, 128.0),
        (142.0, 162.0), // quiet writing
        (170.0, 180.0),
        (222.0, 216.0), // writing
        (255.0, 255.0),
    ];
    let k = CURVE.iter().position(|p| l <= p.0).unwrap_or(CURVE.len() - 1).max(1);
    let ((x0, y0), (x1, y1)) = (CURVE[k - 1], CURVE[k]);
    y0 + (y1 - y0) * ((l - x0) / (x1 - x0)).clamp(0.0, 1.0)
}

/// One colour of Dark's in Classic: the greys lose their blue, Dark's blue
/// turns to gold, other colours stay.
fn classic_turned(c: Color32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if let Some(v) = classic_by_hand((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)) {
        return Color32::from_rgba_unmultiplied((v >> 16) as u8, (v >> 8) as u8, v as u8, a);
    }
    let (h, s, l) = hsl(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0);
    let blue = (206.0..=226.0).contains(&(h * 360.0));
    if blue && s >= 0.5 && l >= 0.3 {
        let [r, g, b] = from_hsl(39.0 / 360.0, 0.72, l.clamp(0.36, 0.7)).map(|v| (v * 255.0).round() as u8);
        return Color32::from_rgba_unmultiplied(r, g, b, a);
    }
    if s >= 0.35 && l >= 0.3 || s >= 0.35 && !blue && l >= 0.1 {
        return c;
    }
    // A shadow stays a shadow.
    if l < 0.02 && a < 255 {
        return c;
    }
    // Dark's tinted blues stand for what is chosen: a step lighter.
    let up = if blue && s >= 0.2 && l < 0.3 { 14.0 } else { 0.0 };
    let v = (classic_grey(l * 255.0) + up).round() as u8;
    Color32::from_rgba_unmultiplied(v, v, v, a)
}

/// ui_theme::turned: one colour of Dark, in the look asked for.
pub fn turned(c: Color32, to: Look) -> Color32 {
    if to == Look::Dark {
        return c;
    }
    if to == Look::Classic {
        return classic_turned(c);
    }
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if to == Look::Light {
        if let Some(v) = by_hand((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)) {
            return Color32::from_rgba_unmultiplied((v >> 16) as u8, (v >> 8) as u8, v as u8, a);
        }
    }
    let (h, s, l) = hsl(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0);
    let h = h.max(0.0);
    let alpha = f32::from(a) / 255.0;
    // A colour of its own -- a value's blue, a key, a label, a warning --
    // rather than one of the greys (Dark's greys lean blue, but only a little).
    let mark = s >= 0.35 && l >= 0.3;
    let [r, g, b] = match to {
        Look::Grey => {
            if mark {
                return c;
            }
            // A tinted dark -- a chosen row's blue -- keeps its tint; a grey loses its blue.
            from_hsl(h, if s >= 0.35 { s } else { 0.0 }, (0.09 + 0.91 * l).clamp(0.0, 1.0))
        }
        _ => {
            if mark {
                from_hsl(h, s, l.min(0.3 + 0.4 * l))
            } else if l < 0.02 && alpha < 0.999 {
                // A shadow stays a shadow.
                return c;
            } else {
                // Turned over: Dark's panels (lightness .04-.25) go near
                // white, its writing (.6-1) dark grey to near black.
                let pale = if l <= 0.25 { 0.995 - 0.78 * l } else { 0.80 - 1.0267 * (l - 0.25) };
                from_hsl(h, s * 0.5, pale.clamp(0.0, 1.0))
            }
        }
    };
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(byte(r), byte(g), byte(b), a)
}

/// QPalette::Window: the panels.
#[allow(non_snake_case)]
pub fn WINDOW() -> Color32 {
    hex(0x1E1E1E)
}
/// QPalette::Base: fields and lists.
#[allow(non_snake_case)]
pub fn BASE() -> Color32 {
    two(0x161616, 0x3D3D3D)
}
/// QPalette::AlternateBase: every other row.
#[allow(non_snake_case)]
pub fn ALTERNATE() -> Color32 {
    two(0x222222, 0x2E2E2E)
}
/// QPalette::Button.
#[allow(non_snake_case)]
pub fn BUTTON() -> Color32 {
    two(0x282828, 0x454545)
}
/// The lines around panels and bars.
#[allow(non_snake_case)]
pub fn RULE() -> Color32 {
    two(0x282828, 0x232323)
}
/// The hairlines between the timeline's rows.
#[allow(non_snake_case)]
pub fn HAIRLINE() -> Color32 {
    two(0x141416, 0x262626)
}
/// The splitters between panels.
#[allow(non_snake_case)]
pub fn SPLITTER() -> Color32 {
    two(0x181818, 0x191919)
}
/// QPalette::Text.
#[allow(non_snake_case)]
pub fn TEXT() -> Color32 {
    hex(0xDEDEDE)
}
/// Writing that says less: the status bar, a panel's notes.
#[allow(non_snake_case)]
pub fn QUIET() -> Color32 {
    hex(0x8E8E8E)
}
/// QPalette::Highlight: what is chosen.
#[allow(non_snake_case)]
pub fn HIGHLIGHT() -> Color32 {
    hex(0x2D8CFF)
}
/// A value's blue (a duration, a number that can be dragged).
#[allow(non_snake_case)]
pub fn VALUE() -> Color32 {
    hex(0x4CA3FF)
}
/// A warning.
#[allow(non_snake_case)]
pub fn WARNING() -> Color32 {
    hex(0xE09830)
}
/// The playhead.
#[allow(non_snake_case)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn PLAYHEAD() -> Color32 {
    hex(0xFF5A4E)
}
/// A key on the timeline.
#[allow(non_snake_case)]
pub fn KEY() -> Color32 {
    hex(0xE8C547)
}

/// How a button of Classic's stands: on, pointed at, held down.
#[derive(Clone, Copy, Default)]
pub struct Press {
    pub on: bool,
    pub hovered: bool,
    pub down: bool,
}

/// Classic's button in `rect`: one flat grey with a dark line round it, a
/// lighter one while it is on.
pub fn button_face(painter: &egui::Painter, rect: egui::Rect, at: Press) {
    let fill = match at {
        Press { down: true, .. } => 0x3B3B3B,
        Press { on: true, hovered: true, .. } => 0x626262,
        Press { on: true, .. } => 0x585858,
        Press { hovered: true, .. } => 0x505050,
        _ => 0x454545,
    };
    painter.rect(rect, 2.0, dark(fill), Stroke::new(1.0, dark(0x282828)), egui::StrokeKind::Inside);
}

/// The ink of the mark on a button of Classic's: gold while it is on.
pub fn button_ink(on: bool, hovered: bool, enabled: bool) -> Color32 {
    dark(match (enabled, on, hovered) {
        (false, ..) => 0x6E6E6E,
        (_, true, _) => 0xE2AD49,
        (_, _, true) => 0xFFFFFF,
        _ => 0xD2D2D2,
    })
}

/// The button a panel or a dialog is there for (Render, Apply Sway): ringed in
/// gold on Classic, as a dialog's OK is; filled with `fill` in the others.
pub fn chief(button: egui::Button<'_>, fill: Color32) -> egui::Button<'_> {
    if classic() {
        button.stroke(Stroke::new(1.0, dark(0xB07F29)))
    } else {
        button.fill(fill)
    }
}

/// The colour of what is new or to be noticed: gold on Classic, blue in the
/// others.
pub fn accent() -> Color32 {
    if classic() {
        VALUE()
    } else {
        dark(0x2D8CFF)
    }
}

/// The arrow at the right of a list of Classic's, its middle at `c`.
pub fn list_arrow(painter: &egui::Painter, c: egui::Pos2, ink: Color32) {
    let points = vec![c + egui::vec2(-3.5, -1.8), c + egui::vec2(3.5, -1.8), c + egui::vec2(0.0, 2.2)];
    painter.add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
}

/// The dark square a switch of Classic's stands in, its middle at `c`: darker than
/// the row it is on, whether that row is chosen or not, its edge darker still.
pub fn cell(painter: &egui::Painter, c: egui::Pos2) {
    let rect = egui::Rect::from_center_size(c, egui::Vec2::splat(14.0));
    painter.rect(rect, 1.0, Color32::from_black_alpha(105), Stroke::new(1.0, Color32::from_black_alpha(70)), egui::StrokeKind::Inside);
}

/// The line between two of Classic's column headings, as After Effects draws it: short and
/// dark, one wide from `x`, an edge of light on each side. The bar it is on runs from `top`
/// to `bottom`.
pub fn divider(painter: &egui::Painter, x: f32, top: f32, bottom: f32) {
    let clear = ((bottom - top) * 0.2).round();
    for (from, to, ink) in [(-1.0, 2.0, 0x454545), (0.0, 1.0, 0x1E1E1E)] {
        painter.rect_filled(egui::Rect::from_x_y_ranges(x + from..=x + to, top + clear..=bottom - clear), 0.0, dark(ink));
    }
}

/// The box of a field typed in, on Classic: a little lighter than the panel.
pub fn field_box(painter: &egui::Painter, rect: egui::Rect, focused: bool) {
    painter.rect(rect, 2.0, dark(0x3D3D3D), Stroke::new(1.0, dark(if focused { 0xB07F29 } else { 0x525252 })), egui::StrokeKind::Inside);
}

/// A heading's words: as they are on Classic, in capitals elsewhere.
pub fn heading(words: &str) -> String {
    pick(words.to_string(), words.to_uppercase())
}

/// The bars a panel's sections are headed with (an effect's name, a drawer's).
pub fn bar() -> Color32 {
    two(0x232323, 0x3B3B3B)
}

/// The writing of a panel's title: plain on Classic, heavier elsewhere.
pub fn title(size: f32) -> egui::FontId {
    pick(egui::FontId::proportional(size), semibold(size))
}

/// Semibold writing (Qt's font-weight 600), as `apply` set it up.
pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Bold writing (font-weight 700).
pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("bold".into()))
}

/// The slanted "fx" of an effect on Classic, in Georgia.
pub fn effect_sign(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("fx".into()))
}

/// The timeline's time, in Consolas bold.
pub fn mono_bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("monobold".into()))
}

/// The look that is on put on egui's widgets.
fn visuals(ctx: &egui::Context) {
    let light = look() == Look::Light;
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = WINDOW();
    v.window_fill = WINDOW();
    v.window_stroke = Stroke::new(1.0, RULE());
    v.extreme_bg_color = BASE();
    v.faint_bg_color = ALTERNATE();
    v.code_bg_color = BASE();
    v.hyperlink_color = VALUE();
    v.warn_fg_color = WARNING();
    v.selection.bg_fill = HIGHLIGHT();
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = WINDOW();
    w.noninteractive.weak_bg_fill = WINDOW();
    w.noninteractive.bg_stroke = Stroke::new(1.0, RULE());
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT());
    w.inactive.bg_fill = BUTTON();
    w.inactive.weak_bg_fill = BUTTON();
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT());
    w.inactive.corner_radius = CornerRadius::same(3);
    w.hovered.bg_fill = hex(0x333333);
    w.hovered.weak_bg_fill = hex(0x333333);
    w.hovered.corner_radius = CornerRadius::same(3);
    w.active.bg_fill = hex(0x3A3A3A);
    w.active.weak_bg_fill = hex(0x3A3A3A);
    w.active.corner_radius = CornerRadius::same(3);
    w.open.bg_fill = hex(0x2A2A2A);
    w.open.weak_bg_fill = hex(0x2A2A2A);
    if classic() {
        // Buttons flat with a dark line round them, a typed field a lighter
        // box, what is chosen gold with dark writing.
        let line = Stroke::new(1.0, dark(0x282828));
        for (state, fill) in [(&mut w.inactive, 0x454545), (&mut w.hovered, 0x505050), (&mut w.active, 0x585858), (&mut w.open, 0x3B3B3B)] {
            state.bg_fill = dark(fill);
            state.weak_bg_fill = dark(fill);
            state.bg_stroke = line;
            state.fg_stroke = Stroke::new(1.0, TEXT());
            state.expansion = 0.0;
        }
        w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.extreme_bg_color = dark(0x2B2B2B);
        v.text_edit_bg_color = Some(BASE());
        v.selection.bg_fill = dark(0xDBA647);
        v.selection.stroke = Stroke::new(1.0, dark(0x1C1C1C));
        v.window_stroke = Stroke::new(1.0, dark(0x181818));
        v.window_corner_radius = CornerRadius::same(4);
        v.menu_corner_radius = CornerRadius::ZERO;
    }
    if light {
        // What is pointed at or pressed reads dark on the pale fields.
        for state in [&mut w.hovered, &mut w.active, &mut w.open] {
            state.fg_stroke = Stroke::new(1.0, TEXT());
        }
    }
    // A list's arrow and a tick's box, as small as Classic's writing is.
    let icon = pick(12.0, egui::Spacing::default().icon_width);
    // A dialog's title, in its bar: bold and no larger than the rest on
    // Classic, egui's own size elsewhere.
    let title = pick(bold(12.0), egui::FontId::proportional(18.0));
    ctx.all_styles_mut(|s| {
        s.spacing.icon_width = icon;
        s.text_styles.insert(egui::TextStyle::Heading, title.clone());
    });
    let theme = if light { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_visuals_of(theme, v);
    ctx.set_theme(if light { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
}

/// A look put on, from now on: egui's widgets in it, and every colour asked
/// for here turned to it.
pub fn set_look(ctx: &egui::Context, to: Look) {
    let face = classic();
    LOOK.store(to as u8, Ordering::Relaxed);
    visuals(ctx);
    if classic() != face {
        ctx.set_fonts(faces());
    }
    ctx.request_repaint();
}

/// The look chosen last time (the setting "theme"), Classic until one is; or
/// `--theme Grey` / `--theme Light` for one start.
pub fn starting_look() -> Look {
    let args: Vec<String> = wavy_core::place::texts();
    if let Some(at) = args.iter().position(|a| a == "--theme") {
        if let Some(name) = args.get(at + 1) {
            return Look::named(name);
        }
    }
    match wavy_script::settings::app_get("", "theme") {
        wavy_script::V::Str(name) if !name.to_string().is_empty() => Look::named(&name.to_string()),
        // The tests are laid out for Dark.
        _ if cfg!(test) => Look::Dark,
        _ => Look::Classic,
    }
}

/// The look put on egui, and its faces.
pub fn apply(ctx: &egui::Context) {
    LOOK.store(starting_look() as u8, Ordering::Relaxed);
    visuals(ctx);
    let mut fonts = faces();
    if crate::touch::folder().is_some() {
        crate::touch::faces(&mut fonts);
    }
    ctx.set_fonts(fonts);
    ctx.add_glyph_rasterizer(GlyphRasterizer::new("wavy::emoji", emoji).with_priority(FontPriority::Highest));
}

/// Emoji in the names of layers and files, and in words being typed, in their
/// own colours, as the viewer has them: egui's faces have none, and those
/// behind them only some, in one colour.
fn emoji(asked: &GlyphRasterizerRequest) -> Option<RasterizedGlyph> {
    // (The two the program writes itself: as Windows has always drawn them.)
    if cfg!(windows) && matches!(asked.cluster, "\u{1F3AC}" | "\u{1F50D}") {
        return None;
    }
    let made = wavy_render::emoji_picture(asked.cluster, asked.font_size_px)?;
    let size = [made.picture.width() as usize, made.picture.height() as usize];
    let bitmap = GlyphBitmap { image: egui::ColorImage::from_rgba_premultiplied(size, made.picture.data()), offset_px: made.at.into(), is_color: true };
    Some(RasterizedGlyph { bitmap, advance_px: made.advance })
}

/// A face as it lies on the disk, looked into there and not copied: those for all
/// the world's writing are some 70 MB together, and a layer named in Latin letters
/// needs none of them.
pub(crate) fn face(file: &std::path::Path) -> Option<FontData> {
    let opened = std::fs::File::open(file).ok()?;
    // Safety: these are the faces the system draws with itself; nobody writes to
    // them while it runs.
    match unsafe { memmap2::Mmap::map(&opened) } {
        Ok(bytes) => Some(FontData::from_blob(std::sync::Arc::new(bytes), 0)),
        Err(_) => std::fs::read(file).ok().map(FontData::from_owned),
    }
}

/// Where the system keeps its faces. (In the simulator an iPad's files lie under a root of
/// their own.)
pub(crate) fn faces_kept() -> std::path::PathBuf {
    if cfg!(target_os = "android") {
        return "/system/fonts".into();
    }
    if cfg!(target_vendor = "apple") {
        let root = std::env::var_os("IPHONE_SIMULATOR_ROOT").map(std::path::PathBuf::from).unwrap_or_else(|| "/".into());
        return root.join("System/Library/Fonts");
    }
    std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts")
}

/// The look's faces: Segoe UI made egui's proportional face when Windows has
/// it, on Classic Tahoma.
fn faces() -> FontDefinitions {
    // Segoe UI, as Windows draws its interface (main.cpp's uiFont), ahead
    // of egui's own faces; then, for what it lacks, the faces Windows falls
    // back on itself -- Japanese, Chinese, Korean, Indic, Thai, symbols -- so
    // a layer named in Japanese reads as it does in the Qt program. On the Mac, on an
    // iPad and on Android egui's own, and behind them the system's for what those lack.
    let folder = faces_kept();
    let mut fonts = FontDefinitions::default();
    let tahoma = cfg!(not(any(target_vendor = "apple", target_os = "android"))) && classic() && folder.join("tahoma.ttf").exists();
    let windows = [
        if tahoma { ("Tahoma", "tahoma.ttf", true) } else { ("Segoe UI", "segoeui.ttf", true) },
        ("Segoe UI Symbol", "seguisym.ttf", false),
        ("Yu Gothic UI", "YuGothR.ttc", false),
        ("Microsoft YaHei UI", "msyh.ttc", false),
        ("Microsoft JhengHei UI", "msjh.ttc", false),
        ("Malgun Gothic", "malgun.ttf", false),
        ("Nirmala UI", "Nirmala.ttc", false),
        ("Leelawadee UI", "LeelawUI.ttf", false),
        ("Ebrima", "ebrima.ttf", false),
    ];
    let mac = [
        // (Its arrows and ticks stand as high as the letters beside them.)
        ("Menlo", "Menlo.ttc", false),
        ("Apple Symbols", "Apple Symbols.ttf", false),
        ("Hiragino Sans", "ヒラギノ角ゴシック W3.ttc", false),
        ("Hiragino Sans GB", "Hiragino Sans GB.ttc", false),
        ("Apple SD Gothic Neo", "AppleSDGothicNeo.ttc", false),
        // (All the others: Arabic, Hebrew, Indic, Thai.)
        ("Arial Unicode MS", "Supplemental/Arial Unicode.ttf", false),
    ];
    // The same ones where an iPad has them, and for the others a face each.
    let ipad = [
        ("Menlo", "CoreUI/Menlo.ttc", false),
        ("Apple Symbols", "Core/AppleSymbols.ttf", false),
        ("Hiragino Sans", "Core/HiraginoKakuGothic.ttc", false),
        ("PingFang", "LanguageSupport/PingFang.ttc", false),
        ("Apple SD Gothic Neo", "Core/AppleSDGothicNeo.ttc", false),
        ("Geeza Pro", "Core/GeezaPro.ttc", false),
        ("Arial Hebrew", "Core/ArialHB.ttc", false),
        ("Kohinoor Devanagari", "LanguageSupport/Kohinoor.ttc", false),
        ("Thonburi", "Core/Thonburi.ttc", false),
    ];
    // (Every device brings those of its own writing at least; some come in one file for all
    // weights, on older ones in one for each.)
    let android = [
        ("Noto Sans Symbols", "NotoSansSymbols-Regular-Subsetted.ttf", false),
        ("Noto Sans Symbols 2", "NotoSansSymbols-Regular-Subsetted2.ttf", false),
        ("Noto Sans CJK", "NotoSansCJK-Regular.ttc", false),
        ("Noto Naskh Arabic UI", "NotoNaskhArabicUI-Regular.ttf", false),
        ("Noto Sans Hebrew", "NotoSansHebrew-Regular.ttf", false),
        ("Noto Sans Devanagari", "NotoSansDevanagariUI-VF.ttf", false),
        ("Noto Sans Devanagari UI", "NotoSansDevanagariUI-Regular.otf", false),
        ("Noto Sans Bengali", "NotoSansBengaliUI-VF.ttf", false),
        ("Noto Sans Tamil", "NotoSansTamilUI-VF.ttf", false),
        ("Noto Sans Thai UI", "NotoSansThaiUI-Regular.ttf", false),
        ("Noto Sans Javanese", "NotoSansJavanese-Regular.otf", false),
    ];
    let faces: &[(&str, &str, bool)] = match () {
        () if cfg!(target_os = "macos") => &mac,
        () if cfg!(target_os = "ios") => &ipad,
        () if cfg!(target_os = "android") => &android,
        () => &windows,
    };
    let mut first = 0;
    let mut behind = Vec::new();
    for &(name, file, ahead) in faces {
        let Some(face) = face(&folder.join(file)) else { continue };
        fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(face));
        if ahead {
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                list.insert(first.min(list.len()), name.to_owned());
                first += 1;
            }
        } else {
            behind.push(name.to_owned());
        }
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.extend(behind.iter().cloned());
        }
    }
    // The weights the panels' titles and headings are written in, behind each
    // of them everything the plain face has.
    let plain = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let heavy = if tahoma { [("semibold", "Tahoma Bold", "tahomabd.ttf"), ("bold", "Tahoma Bold", "tahomabd.ttf")] } else { [("semibold", "Segoe UI Semibold", "seguisb.ttf"), ("bold", "Segoe UI Bold", "segoeuib.ttf")] };
    for (family, name, file) in heavy {
        let mut list = plain.clone();
        if let Some(face) = face(&folder.join(file)) {
            fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(face));
            list.insert(0, name.to_owned());
        }
        fonts.families.insert(FontFamily::Name(family.into()), list);
    }
    let mut sign = plain.clone();
    if let Some(face) = face(&folder.join("georgiaz.ttf")) {
        fonts.font_data.insert("Georgia Bold Italic".to_owned(), std::sync::Arc::new(face));
        sign.insert(0, "Georgia Bold Italic".to_owned());
    }
    fonts.families.insert(FontFamily::Name("fx".into()), sign);
    // Consolas as code is written in it (the expression dialog).
    let mut code = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    if let Some(face) = face(&folder.join("consola.ttf")) {
        fonts.font_data.insert("Consolas".to_owned(), std::sync::Arc::new(face));
        code.insert(0, "Consolas".to_owned());
    }
    fonts.families.insert(FontFamily::Name("consolas".into()), code);
    let mut mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    // On Classic the time is in the bold face too: Tahoma's figures are all
    // as wide as one another.
    if tahoma && fonts.font_data.contains_key("Tahoma Bold") {
        mono.insert(0, "Tahoma Bold".to_owned());
    } else if let Some(face) = face(&folder.join("consolab.ttf")) {
        fonts.font_data.insert("Consolas Bold".to_owned(), std::sync::Arc::new(face));
        mono.insert(0, "Consolas Bold".to_owned());
    }
    fonts.families.insert(FontFamily::Name("monobold".into()), mono);
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What egui's own faces lack is there on the Mac too: an arrow, a layer's name
    /// in any writing, whichever face it is written in.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_name_in_any_writing_reads() {
        let ctx = egui::Context::default();
        ctx.set_fonts(faces());
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        let named = ["semibold", "bold", "fx", "consolas", "monobold"].map(|n| FontFamily::Name(n.into()));
        for family in [FontFamily::Proportional, FontFamily::Monospace].into_iter().chain(named) {
            let id = egui::FontId::new(12.0, family);
            for written in ["\u{2192}\u{2190}\u{2194}\u{2713}\u{2605}", "レイヤーの影", "图层陰影", "레이어", "طبقة", "שכבה", "परत", "เลเยอร์"] {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&id, written)), "{written} in {:?}", id.family);
            }
        }
    }

    /// An emoji in a layer's name is one picture in its own colours, standing
    /// on the line and no wider than its room; letters stay egui's.
    #[test]
    fn emoji_in_names_are_in_colour() {
        let ask = |cluster: &str| emoji(&GlyphRasterizerRequest { cluster, family: &FontFamily::Proportional, font_size_px: 24.0, subpixel_offset_px: 0.0 });
        assert!(ask("A").is_none() && ask("\u{2605}").is_none() && ask("1").is_none());
        // (Where the system has a face with them.)
        for cluster in ["\u{1F98B}", "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}"] {
            let Some(made) = ask(cluster) else { return };
            let [w, h] = made.bitmap.image.size;
            assert!(made.bitmap.is_color && (12..=36).contains(&w) && (12..=36).contains(&h), "{w} x {h}");
            assert!(made.advance_px >= w as f32 * 0.8 && made.advance_px < 40.0, "{}", made.advance_px);
            let (top, foot) = (made.bitmap.offset_px.y, made.bitmap.offset_px.y + h as f32);
            assert!(top < -12.0 && (-2.0..10.0).contains(&foot), "from {top} to {foot}");
            assert!(made.bitmap.image.pixels.iter().any(|c| c.a() > 200 && c.r().abs_diff(c.b()) > 60));
        }
    }

    /// Grey lifts the greys and takes their blue; Light turns them over and
    /// takes a colour of its own deeper; the hairlines by hand; Dark as it is.
    #[test]
    fn looks_turn_dark() {
        let panel = dark(0x1E1E1E);
        assert_eq!(turned(panel, Look::Dark), panel);
        let grey = turned(panel, Look::Grey);
        assert!(grey.r() > panel.r() && grey.r() == grey.g() && grey.g() == grey.b(), "{grey:?}");
        // Lightness .118 turned to .903, as Qt has it.
        let light = turned(panel, Look::Light);
        assert_eq!(light, dark(0xE6E6E6));
        let text = turned(dark(0xDEDEDE), Look::Light);
        assert!(text.r() < 80, "{text:?}");
        assert_eq!(turned(dark(0x141416), Look::Light), dark(0xC9CBD2));
        let blue = dark(0x2D8CFF);
        assert_eq!(turned(blue, Look::Grey), blue);
        let deeper = turned(blue, Look::Light);
        let (h0, _, l0) = hsl(f32::from(blue.r()) / 255.0, f32::from(blue.g()) / 255.0, f32::from(blue.b()) / 255.0);
        let (h1, _, l1) = hsl(f32::from(deeper.r()) / 255.0, f32::from(deeper.g()) / 255.0, f32::from(deeper.b()) / 255.0);
        assert!((h0 - h1).abs() < 0.01 && l1 < l0, "{deeper:?}");
        assert_eq!((Look::named("gray"), Look::named("Light"), Look::named("x")), (Look::Grey, Look::Light, Look::Dark));
    }

    /// Classic: the greys the drawings give, without blue and in Dark's
    /// order; Dark's blue gold; a colour of its own left alone.
    #[test]
    fn classic_is_flat_grey_and_gold() {
        let to = |v| turned(dark(v), Look::Classic);
        assert_eq!(to(0x1E1E1E), dark(0x333333));
        assert_eq!(to(0xDEDEDE), dark(0xD8D8D8));
        assert_eq!(to(0x2D8CFF), dark(0xE2AD49));
        assert_eq!(to(0x253548), dark(0x4E4E4E));
        for bluish in [0x26272Du32, 0x8C92A6, 0x3A3E4C, 0x1B2636] {
            let c = to(bluish);
            assert!(c.r() == c.g() && c.g() == c.b(), "{bluish:06X} -> {c:?}");
        }
        let greys: Vec<f32> = (0..=255).map(|l| classic_grey(l as f32)).collect();
        assert!(greys.windows(2).all(|p| p[0] <= p[1]));
        for own in [0x00D4A0u32, 0xE8704A, 0xB070F0, 0xFF6B81, 0x5AB4E8] {
            assert_eq!(to(own), dark(own), "{own:06X}");
        }
        assert_eq!(Look::named("Classic"), Look::Classic);
    }
}
