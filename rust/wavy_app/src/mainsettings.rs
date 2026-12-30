//! Main Settings (main_settings.cpp): the Main's frame (its size), its time
//! (frame rate, duration, the shutter) and how it is seen while it is worked
//! on (the background behind it, the project's colour depth, light), under a
//! card that shows the frame's shape in its background colour and sums it up.
//! Laid out as the Qt dialog lays it, to the pixel; the Classic look has its
//! own arrangement ([`classic_body`]), with the Main's name and without the
//! card.

use crate::modal::ShowModal as _;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use eframe::egui::text::LayoutJob;
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextFormat, Vec2};
use wavy_core::keys::Key;
use wavy_core::project::{slot, Color, Json, Property, Scene, Wtf8};

use crate::app::State;
use crate::params::{self, Num};
use crate::theme::{self, hex};

/// The most pixels a Main may have.
const MAX_PIXELS: i64 = 33_000_000;
const WIDTH: f32 = 462.0;
/// Where the second column, of the values, begins.
const VALUES: f32 = 114.0;
/// The window's content without the warning.
const HEIGHT: f32 = 637.0;

/// What the Color section says of itself, and of its Light.
const COLOUR_NOTE: &str = "Pictures are sRGB. Photos with another color profile (Display P3 from a phone, Adobe RGB) are converted when opened. MP4 and ProRes renders are made and tagged Rec. 709, PNG renders sRGB, so every player shows the colors you see here.";
const LIGHT_TIP: &str = "Light spreads the way light does: a glow stays bright and clean where colours meet, instead of turning grey. Changes how glows, blurs, shadows and depth of field look.";

/// The frames a new size can be picked from.
const PRESETS: [&[(&str, i32, i32)]; 3] = [
    &[("HD", 1280, 720), ("Full HD", 1920, 1080), ("QHD", 2560, 1440), ("4K UHD", 3840, 2160), ("DCI 4K", 4096, 2160)],
    &[("UltraWide", 2560, 1080), ("UltraWide QHD", 3440, 1440)],
    &[("Portrait", 1080, 1920), ("Portrait 4:5", 1080, 1350), ("Square", 1080, 1080)],
];

/// What a Main is called until it is given a name.
const UNNAMED: &str = "Main 01";
/// Its name in the project's file, with its size and rate.
const NAME: &str = "name";

/// What the Main is called.
pub fn main_name(scene: &Scene) -> String {
    scene.composition_extra.get(NAME).map(|n| n.to_text().to_string()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| UNNAMED.into())
}

fn set_main_name(scene: &mut Scene, name: &str) {
    if name == UNNAMED || name.is_empty() {
        scene.composition_extra.remove(NAME);
    } else {
        scene.composition_extra.insert(NAME, Json::String(name.into()));
    }
}

/// Main Settings as it is being filled in.
#[derive(Clone, Debug)]
pub struct MainDraft {
    name: String,
    width: f64,
    height: f64,
    fps: f64,
    seconds: f64,
    frames: f64,
    background: [f32; 4],
    linear_light: bool,
    shutter_angle: f64,
    shutter_phase: f64,
    /// Where what is in the Main holds to as its size changes: 0..8, left to
    /// right and top to bottom, 4 its middle.
    anchor: usize,
    linked: bool,
    /// What the linked width and height keep.
    aspect: f64,
    /// The duration asked for, kept through frame-rate changes.
    exact_seconds: f64,
    longest: f64,
    most: [f64; 3],
}

impl MainDraft {
    pub fn new(s: &Scene) -> MainDraft {
        let fps = s.fps.max(1);
        let frames = s.frames.max(1);
        let exact = f64::from(frames) / f64::from(fps);
        let (angle, phase) = s.shutter();
        MainDraft {
            name: main_name(s),
            width: f64::from(s.width),
            height: f64::from(s.height),
            fps: f64::from(fps),
            seconds: exact,
            frames: f64::from(frames),
            background: s.background.rgba_f(),
            linear_light: s.linear_light,
            shutter_angle: angle,
            shutter_phase: phase,
            anchor: 4,
            linked: false,
            aspect: f64::from(s.width) / f64::from(s.height.max(1)),
            exact_seconds: exact,
            longest: f64::max(300.0, f64::from(s.frames) / f64::from(fps)),
            most: [f64::from(s.width.max(7680)), f64::from(s.height.max(7680)), f64::from(fps.max(120))],
        }
    }

    fn frames_allowed(&self) -> f64 {
        (self.longest * self.fps.max(1.0) - 1e-6).ceil().max(1.0)
    }

    fn too_big(&self) -> bool {
        (self.width.round() as i64) * (self.height.round() as i64) > MAX_PIXELS
    }

    /// A width or height changed: the other follows when they are linked.
    fn size_edited(&mut self, by_width: bool) {
        if self.linked {
            if by_width {
                self.height = (self.width / self.aspect).round().clamp(16.0, self.most[1]);
            } else {
                self.width = (self.height * self.aspect).round().clamp(16.0, self.most[0]);
            }
        } else {
            self.aspect = self.width / self.height;
        }
    }

    /// A new frame rate keeps the duration in seconds: the frames follow.
    fn rate_edited(&mut self) {
        self.frames = (self.exact_seconds * self.fps).round().clamp(1.0, self.frames_allowed());
        self.seconds = self.frames / self.fps;
    }

    fn seconds_edited(&mut self) {
        self.exact_seconds = self.seconds;
        self.frames = (self.exact_seconds * self.fps).round().clamp(1.0, self.frames_allowed());
    }

    fn frames_edited(&mut self) {
        self.exact_seconds = self.frames / self.fps;
        self.seconds = self.exact_seconds;
    }

    fn pick_size(&mut self, width: i32, height: i32) {
        self.width = f64::from(width);
        self.height = f64::from(height);
        self.aspect = self.width / self.height;
    }
}

enum Answer {
    Ok,
    Cancel,
}

/// The dialog, each frame it is open.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.main.take() else { return };
    let mut open = true;
    let mut answer = None;
    let style = ctx.global_style();
    let typing = ctx.egui_wants_keyboard_input();
    let depth = s.scene.processing_depth;
    let mut project_settings = false;
    let shown = egui::Window::new("Main Settings")
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .frame(egui::Frame::window(&style).fill(theme::two(0x212124, 0x333333)).inner_margin(0.0))
        // The body goes to the edges; Classic's title bar is as tall as any
        // other dialog's all the same.
        .title_frame(egui::Frame::window(&style).inner_margin(egui::Margin::symmetric(theme::pick(8, 0), theme::pick(6, 0))))
        .show_modal(ctx, |ui| {
            if theme::classic() {
                classic_body(ui, &mut draft, depth, &mut project_settings, &mut answer);
            } else {
                body(ui, &mut draft, depth, &mut project_settings, &mut answer);
            }
        });
    if project_settings {
        crate::filetools::open_project_settings(s);
    }
    // Enter is OK and Escape Cancel, when nothing else is being typed or picked,
    // and no dialog of its own (the background's colour) lies over it.
    let mine = shown.is_some_and(|w| crate::modal::has_keys(ctx, w.response.layer_id));
    if mine && !typing && s.project_settings.is_none() && !egui::Popup::is_any_open(ctx) {
        let (enter, escape) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if escape {
            answer = Some(Answer::Cancel);
        } else if enter && !draft.too_big() {
            answer = Some(Answer::Ok);
        }
    }
    match answer {
        Some(Answer::Ok) => apply(s, &draft),
        Some(Answer::Cancel) => {}
        None if open => s.dialogs.main = Some(draft),
        None => {}
    }
}

fn body(ui: &mut egui::Ui, d: &mut MainDraft, depth: i32, project_settings: &mut bool, answer: &mut Option<Answer>) {
    let warning = if d.too_big() { 23.0 } else { 0.0 };
    let (content, _) = ui.allocate_exact_size(Vec2::new(WIDTH, HEIGHT + warning), Sense::hover());
    let at = |x: f32, y: f32| content.min + Vec2::new(x, y);
    let id = ui.scope_id().with("main settings");

    card(ui, d, Rect::from_min_size(at(18.0, 16.0), Vec2::new(426.0, 102.0)));

    // Frame.
    section(ui, "Frame", at(18.0, 139.0));
    label(ui, "Preset", at(18.0, 169.0));
    preset(ui, d, Rect::from_min_size(at(VALUES, 156.0), Vec2::new(330.0, 26.0)), id.with("preset"));

    let size_y = 203.0;
    label(ui, "Size", at(18.0, size_y));
    let mut x = VALUES;
    let spec = Num::new(16.0, d.most[0]).decimals(0).dialog();
    if value(ui, id.with("width"), &mut x, size_y, at, &mut d.width, &spec, "Width, in pixels") {
        d.size_edited(true);
    }
    x = unit(ui, "\u{00d7}", x, size_y, at) + 6.0;
    let spec = Num::new(16.0, d.most[1]).decimals(0).dialog();
    if value(ui, id.with("height"), &mut x, size_y, at, &mut d.height, &spec, "Height, in pixels") {
        d.size_edited(false);
    }
    x = unit(ui, "px", x, size_y, at) + 6.0 + 6.0;
    let link = Rect::from_min_size(at(x, 190.0), Vec2::new(28.0, 26.0));
    let tip = if d.linked { "Width and height keep their proportion: click to set them apart" } else { "Keep the proportion of width and height" };
    if tool_button(ui, link, id.with("link"), d.linked, tip).clicked() {
        d.linked = !d.linked;
        d.aspect = d.width / d.height;
    }
    link_icon(ui, link.center(), icon_ink(d.linked));
    let swap = Rect::from_min_size(at(x + 34.0, 190.0), Vec2::new(28.0, 26.0));
    if tool_button(ui, swap, id.with("swap"), false, "Swap width and height: lying down or standing up").clicked() {
        let (wide, high) = (d.width, d.height);
        d.width = high.clamp(16.0, d.most[0]);
        d.height = wide.clamp(16.0, d.most[1]);
        d.aspect = d.width / d.height;
    }
    swap_icon(ui, swap.center(), icon_ink(false));

    label(ui, "Anchor", at(18.0, 253.0));
    for spot in 0..9 {
        let rect = Rect::from_min_size(at(VALUES + 24.0 * (spot % 3) as f32, 224.0 + 20.0 * (spot / 3) as f32), Vec2::new(22.0, 18.0));
        let on = d.anchor == spot;
        if tool_button(ui, rect, id.with(("anchor", spot)), on, "A new size keeps the Main's layers in their place about this spot").clicked() {
            d.anchor = spot;
        }
        ui.painter().circle_filled(rect.center(), 2.5, icon_ink(on));
    }
    text(ui, at(VALUES + 82.0, 253.0), "what a new size keeps in place", FontId::proportional(11.0), 0x7D8696);
    if d.too_big() {
        let words = format!("Wavy-Flo makes a Main of up to {} megapixels.", MAX_PIXELS / 1_000_000);
        text(ui, at(VALUES, 297.0), &words, FontId::proportional(11.0), 0xFFB454);
    }

    // Time.
    let down = warning;
    let at = |x: f32, y: f32| content.min + Vec2::new(x, y + down);
    section(ui, "Time", at(18.0, 307.0));
    let rate_y = 334.5;
    label(ui, "Frame rate", at(18.0, rate_y));
    let mut x = VALUES;
    let spec = Num::new(1.0, d.most[2]).decimals(0).dialog();
    if value(ui, id.with("fps"), &mut x, rate_y, at, &mut d.fps, &spec, "Frames per second") {
        d.rate_edited();
    }
    x = unit(ui, "fps", x, rate_y, at) + 6.0 + 8.0;
    for rate in [24, 25, 30, 50, 60] {
        let chip = Rect::from_min_size(at(x, 324.0), Vec2::new(32.0, 21.0));
        let on = d.fps.round() as i32 == rate;
        if chip_button(ui, chip, id.with(("rate", rate)), rate, on).clicked() {
            d.fps = f64::from(rate);
            d.rate_edited();
        }
        x += 38.0;
    }

    let duration_y = 363.0;
    label(ui, "Duration", at(18.0, duration_y));
    let mut x = VALUES;
    let spec = Num::new(0.01, d.longest).decimals(2).step(0.1).dialog();
    let mut seconds = d.seconds;
    if value(ui, id.with("seconds"), &mut x, duration_y, at, &mut seconds, &spec, "Duration, in seconds") {
        d.seconds = seconds;
        d.seconds_edited();
    }
    x = unit(ui, "s", x, duration_y, at) + 6.0 + 4.0;
    x = unit(ui, "=", x, duration_y, at) + 6.0 + 4.0;
    let spec = Num::new(1.0, d.frames_allowed()).decimals(0).dialog();
    if value(ui, id.with("frames"), &mut x, duration_y, at, &mut d.frames, &spec, "Duration, in frames") {
        d.frames_edited();
    }
    unit(ui, "frames", x, duration_y, at);

    // Motion blur's shutter: how long it stays open, and where it opens.
    let shutter_y = 389.0;
    label(ui, "Shutter", at(18.0, shutter_y));
    let angle_tip = "How long the shutter stays open, in degrees of a frame: 180 is half a frame, as film cameras have it, 360 a whole one. The longer it is open, the longer what moves smears under motion blur";
    let spec = Num::new(0.0, 720.0).decimals(0).step(15.0).dialog();
    fixed_value(ui, id.with("angle"), Rect::from_min_size(at(VALUES, shutter_y - 9.0), Vec2::new(40.0, 18.0)), &mut d.shutter_angle, &spec, angle_tip);
    let mut x = VALUES + 46.0;
    x = unit(ui, "\u{00b0} angle", x, shutter_y, at) + 6.0 + 8.0;
    let phase_tip = "Where the shutter opens against each frame, in degrees: -90 with a 180 angle centres the smear on the frame; 0 opens it on the frame, so the smear runs on ahead along the move";
    let spec = Num::new(-360.0, 360.0).decimals(0).step(15.0).dialog();
    fixed_value(ui, id.with("phase"), Rect::from_min_size(at(x, shutter_y - 9.0), Vec2::new(40.0, 18.0)), &mut d.shutter_phase, &spec, phase_tip);
    unit(ui, "\u{00b0} phase", x + 46.0, shutter_y, at);

    // Color.
    section(ui, "Color", at(18.0, 422.0));
    label(ui, "Background", at(18.0, 453.0));
    background_button(ui, d, Rect::from_min_size(at(VALUES, 439.0), Vec2::new(120.0, 28.0)), id.with("background"));
    text(ui, at(VALUES + 126.0, 453.0), "Preview only", FontId::proportional(11.0), 0x7D8696);

    label(ui, "Color depth", at(18.0, 489.0));
    let words = format!("{depth} bpc  \u{00b7}  Project Settings\u{2026}");
    let wide = text_width(ui, &words, FontId::proportional(12.0)) + 22.0;
    let button = Rect::from_min_size(at(VALUES, 475.0), Vec2::new(wide, 28.0));
    let response = push_button(ui, button, id.with("depth"), false, true).on_hover_text("The project's colour depth, for every Main and group: set in Project Settings");
    text(ui, Pos2::new(button.left() + 11.0, button.center().y), &words, FontId::proportional(12.0), if response.hovered() { 0xFFFFFF } else { 0xD2D6E0 });
    if response.clicked() {
        *project_settings = true;
    }

    label(ui, "Light", at(18.0, 520.0));
    light_box(ui, d, at(VALUES, 520.0), id.with("light"));

    let mut job = LayoutJob::single_section(COLOUR_NOTE.to_string(), TextFormat { font_id: FontId::proportional(10.0), color: hex(0x7D8696), line_height: Some(14.0), ..Default::default() });
    job.wrap.max_width = 426.0;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(at(18.0, 541.0), galley, hex(0x7D8696));

    // OK first, then Cancel, as After Effects and the other dialogs have them.
    let ok = Rect::from_min_size(at(208.0, 594.0), Vec2::new(114.0, 28.0));
    let fine = !d.too_big();
    let response = push_button(ui, ok, id.with("ok"), true, fine);
    text_centred(ui, ok, "OK", theme::semibold(12.0), if fine { 0xFFFFFF } else { 0x7D8696 });
    if fine && response.clicked() {
        *answer = Some(Answer::Ok);
    }
    let cancel = Rect::from_min_size(at(330.0, 594.0), Vec2::new(114.0, 28.0));
    let response = push_button(ui, cancel, id.with("cancel"), false, true);
    text_centred(ui, cancel, "Cancel", FontId::proportional(12.0), if response.hovered() { 0xFFFFFF } else { 0xD2D6E0 });
    if response.clicked() {
        *answer = Some(Answer::Cancel);
    }
}

// ---- Classic's arrangement ------------------------------------------------------------

/// Where Classic's columns begin: the names, the values, and what stands
/// beside them; and where they all end.
const NAMES: f32 = 16.0;
const FIRST: f32 = 112.0;
const SECOND: f32 = 210.0;
const RIGHT: f32 = 445.0;
/// The size its words are written in.
const WORDS: f32 = 11.5;

/// The dialog on Classic: a line a setting, free numbers in columns, under the
/// headings Frame, Time and Color.
fn classic_body(ui: &mut egui::Ui, d: &mut MainDraft, depth: i32, project_settings: &mut bool, answer: &mut Option<Answer>) {
    let warning = if d.too_big() { 20.0 } else { 0.0 };
    let (content, _) = ui.allocate_exact_size(Vec2::new(WIDTH, 493.0 + warning), Sense::hover());
    let id = ui.scope_id().with("main settings");
    let at = |x: f32, y: f32| content.min + Vec2::new(x, y);
    let (ink, dim, line) = (theme::two(0, 0xD8D8D8), theme::two(0, 0xA2A2A2), theme::two(0, 0x484848));
    let said = |ui: &egui::Ui, x: f32, y: f32, words: &str, ink: Color32| ui.painter().text(at(x, y), Align2::LEFT_CENTER, words, FontId::proportional(WORDS), ink).right() - content.left();
    let name = |ui: &egui::Ui, y: f32, words: &str| {
        said(ui, NAMES, y, words, theme::two(0, 0xBEBEBE));
    };
    // A heading, a thin line after it up to `end`.
    let heading = |ui: &egui::Ui, y: f32, words: &str, after: f32, end: f32| {
        let right = ui.painter().text(at(NAMES, y), Align2::LEFT_CENTER, words, theme::bold(WORDS), ink).right() - content.left();
        let y = at(0.0, y).y.floor() + 0.5;
        ui.painter().line_segment([Pos2::new(content.left() + right + 9.0 + after, y), Pos2::new(content.left() + end, y)], Stroke::new(1.0, line));
        right
    };
    // A number at `x`, at least as wide as `sample`, and its unit: where they end.
    let number = |ui: &mut egui::Ui, salt: &str, x: f32, y: f32, v: &mut f64, spec: &Num, (sample, what): (&str, &str), tip: &str| {
        let wide = text_width(ui, &spec.text(*v, params::decimal_mark()), FontId::proportional(WORDS)).max(text_width(ui, sample, FontId::proportional(WORDS))) + 2.0;
        let changed = fixed_value(ui, id.with(salt), Rect::from_min_size(at(x, y - 9.0), Vec2::new(wide, 18.0)), v, spec, tip);
        let end = if what.is_empty() { x + wide } else { said(ui, x + wide + 4.0, y, what, dim) };
        (changed, end)
    };

    name(ui, 27.0, "Main Name");
    let field = Rect::from_min_max(at(FIRST, 16.0), at(RIGHT, 38.0));
    if let Some(typed) = params::field(ui, field, "main name", &d.name, UNNAMED) {
        d.name = typed.trim().to_string();
    }

    // Frame, with its proportion and how much it holds.
    let (wide, high) = (d.width.round() as i32, d.height.round() as i32);
    let mark = params::decimal_mark();
    let sum = format!("{} \u{00b7} {} MP", aspect_text(wide, high, mark), decimals(i64::from(wide) as f64 * f64::from(high) / 1e6, mark));
    let sum_ink = if d.too_big() { theme::two(0, 0xE8A64A) } else { dim };
    let sum_left = ui.painter().text(at(RIGHT, 63.0), Align2::RIGHT_CENTER, sum, FontId::proportional(WORDS), sum_ink).left() - content.left();
    heading(ui, 63.0, "Frame", 0.0, sum_left - 9.0);
    name(ui, 91.0, "Preset");
    preset(ui, d, Rect::from_min_max(at(FIRST, 80.0), at(RIGHT, 101.0)), id.with("preset"));

    // The size: width and height close together, the link that keeps their
    // proportion between them.
    let y = 118.0;
    name(ui, y, "Size");
    let spec = Num::new(16.0, d.most[0]).decimals(0).dialog();
    let (changed, end) = number(ui, "width", FIRST, y, &mut d.width, &spec, ("0000", "px"), "Width, in pixels");
    if changed {
        d.size_edited(true);
    }
    let link = Rect::from_min_size(at(end + 7.0, y - 10.0), Vec2::new(24.0, 20.0));
    let tip = if d.linked { "Width and height keep their proportion: click to set them apart" } else { "Keep the proportion of width and height" };
    let r = classic_button(ui, link, id.with("link"), d.linked, tip);
    if r.clicked() {
        d.linked = !d.linked;
        d.aspect = d.width / d.height;
    }
    link_icon(ui, link.center(), theme::button_ink(d.linked, r.hovered(), true));
    let spec = Num::new(16.0, d.most[1]).decimals(0).dialog();
    let (changed, end) = number(ui, "height", link.right() - content.left() + 9.0, y, &mut d.height, &spec, ("0000", "px"), "Height, in pixels");
    if changed {
        d.size_edited(false);
    }
    let swap = Rect::from_min_size(at(end + 12.0, y - 10.0), Vec2::new(24.0, 20.0));
    let r = classic_button(ui, swap, id.with("swap"), false, "Swap width and height: lying down or standing up");
    if r.clicked() {
        let (wide, high) = (d.width, d.height);
        d.width = high.clamp(16.0, d.most[0]);
        d.height = wide.clamp(16.0, d.most[1]);
        d.aspect = d.width / d.height;
    }
    swap_icon(ui, swap.center(), theme::button_ink(false, r.hovered(), true));

    name(ui, 163.0, "Anchor");
    for spot in 0..9 {
        let rect = Rect::from_min_size(at(FIRST + 21.0 * (spot % 3) as f32, 137.0 + 17.0 * (spot / 3) as f32), Vec2::new(22.0, 18.0));
        let on = d.anchor == spot;
        if classic_button(ui, rect, id.with(("anchor", spot)), on, "A new size keeps the Main's layers in their place about this spot").clicked() {
            d.anchor = spot;
        }
        ui.painter().circle_filled(rect.center(), if on { 3.0 } else { 2.0 }, if on { theme::two(0, 0xE2AD49) } else { dim });
    }
    said(ui, FIRST + 74.0, 163.0, "what a new size keeps in place", dim);
    if d.too_big() {
        said(ui, FIRST, 203.0, &format!("Wavy-Flo makes a Main of up to {} megapixels.", MAX_PIXELS / 1_000_000), theme::two(0, 0xE8A64A));
    }

    // Time.
    let content = content.translate(Vec2::new(0.0, warning));
    let at = |x: f32, y: f32| content.min + Vec2::new(x, y);
    let y = |y: f32| y + warning;
    heading(ui, y(217.0), "Time", 0.0, RIGHT);
    name(ui, y(245.0), "Frame Rate");
    let spec = Num::new(1.0, d.most[2]).decimals(0).dialog();
    if number(ui, "fps", FIRST, y(245.0), &mut d.fps, &spec, ("", "fps"), "Frames per second").0 {
        d.rate_edited();
    }
    let each = (RIGHT - SECOND) / 5.0;
    for (k, rate) in [24, 25, 30, 50, 60].into_iter().enumerate() {
        let left = (SECOND + each * k as f32).round();
        let rect = Rect::from_min_max(at(left, 234.5), at((SECOND + each * (k + 1) as f32).round() + if k < 4 { 1.0 } else { 0.0 }, 255.5));
        let on = d.fps.round() as i32 == rate;
        let r = classic_button(ui, rect, id.with(("rate", rate)), on, &format!("{rate} frames per second"));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, rate.to_string(), FontId::proportional(WORDS), theme::button_ink(on, r.hovered(), true));
        if r.clicked() {
            d.fps = f64::from(rate);
            d.rate_edited();
        }
    }
    // The duration as a time, and in frames.
    name(ui, y(272.0), "Duration");
    let most = d.frames_allowed();
    let spec = Num::new(1.0, most).timecode(d.fps.round() as i32).dialog();
    let (by_time, end) = number(ui, "time", FIRST, y(272.0), &mut d.frames, &spec, ("", ""), "Duration: hours, minutes, seconds and frames");
    let end = said(ui, end + 5.0, y(272.0), "/", dim);
    let spec = Num::new(1.0, most).decimals(0).dialog();
    let (by_frames, _) = number(ui, "frames", end + 7.0, y(272.0), &mut d.frames, &spec, ("", "frames"), "Duration, in frames");
    if by_time || by_frames {
        d.frames_edited();
    }
    name(ui, y(299.0), "Shutter");
    let angle_tip = "How long the shutter stays open, in degrees of a frame: 180 is half a frame, as film cameras have it, 360 a whole one. The longer it is open, the longer what moves smears under motion blur";
    let spec = Num::new(0.0, 720.0).decimals(0).step(15.0).suffix("\u{00b0}").dialog();
    number(ui, "angle", FIRST, y(299.0), &mut d.shutter_angle, &spec, ("180\u{00b0}", "angle"), angle_tip);
    let phase_tip = "Where the shutter opens against each frame, in degrees: -90 with a 180 angle centres the smear on the frame; 0 opens it on the frame, so the smear runs on ahead along the move";
    let spec = Num::new(-360.0, 360.0).decimals(0).step(15.0).suffix("\u{00b0}").dialog();
    number(ui, "phase", SECOND, y(299.0), &mut d.shutter_phase, &spec, ("-90\u{00b0}", "phase"), phase_tip);

    // Color, what is said of it on an "i" beside its heading.
    let right = heading(ui, y(335.0), "Color", 24.0, RIGHT);
    let c = at(right + 15.0, 335.0);
    let note = ui.interact(Rect::from_center_size(c, Vec2::splat(16.0)), id.with("note"), Sense::hover());
    let ring = if note.hovered() { ink } else { dim };
    ui.painter().circle_stroke(c, 6.0, Stroke::new(1.0, ring));
    ui.painter().text(c, Align2::CENTER_CENTER, "i", theme::effect_sign(10.0), ring);
    note.on_hover_text(COLOUR_NOTE);
    name(ui, y(364.0), "Background");
    let chip = Rect::from_min_size(at(FIRST, 357.5), Vec2::new(24.0, 13.0));
    let [r, g, b, a] = d.background.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let written = format!("#{r:02x}{g:02x}{b:02x}");
    let end = FIRST + 33.0 + text_width(ui, &written, FontId::proportional(WORDS));
    let whole = Rect::from_min_max(at(FIRST, 354.0), at(end, 374.0));
    let response = ui.interact(whole, id.with("background"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("The colour behind the Main while you work on it");
    ui.painter().rect(chip, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a), Stroke::new(1.0, if response.hovered() { theme::two(0, 0xD8D8D8) } else { theme::two(0, 0x8A8A8A) }), StrokeKind::Outside);
    said(ui, FIRST + 33.0, y(364.0), &written, if response.hovered() { Color32::WHITE } else { ink });
    crate::colorpick::edit(ui, &response, id.with("picker"), "Main Background", true, &mut d.background);
    said(ui, SECOND, y(364.0), "Preview only", dim);
    name(ui, y(391.0), "Color Depth");
    said(ui, FIRST, y(391.0), &format!("{depth} bpc"), ink);
    let button = Rect::from_min_max(at(SECOND, 380.5), at(RIGHT, 401.5));
    let r = classic_button(ui, button, id.with("depth"), false, "The project's colour depth, for every Main and group: set in Project Settings");
    ui.painter().text(button.center(), Align2::CENTER_CENTER, "Project Settings\u{2026}", FontId::proportional(WORDS), if r.hovered() { Color32::WHITE } else { ink });
    if r.clicked() {
        *project_settings = true;
    }
    name(ui, y(418.0), "Light");
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(at(FIRST, 408.0), at(RIGHT, 428.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    params::check_words(&mut inside, &mut d.linear_light, "Glow, blur and shadow in linear light", LIGHT_TIP);

    // OK, ringed in gold, then Cancel, on a bar of their own.
    // (Down to the window's own edge, a little below what is laid out.)
    let end = ui.ctx().memory(|m| m.area_rect(ui.layer_id().id)).map_or(0.0, |w| w.bottom() - 1.0);
    let foot = Rect::from_min_max(at(0.0, 447.0), Pos2::new(content.right(), end.max(at(0.0, 493.0).y)));
    let round = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(foot, egui::CornerRadius { nw: 0, ne: 0, ..round }, theme::two(0, 0x2E2E2E));
    ui.painter().line_segment([Pos2::new(foot.left(), foot.top() + 0.5), Pos2::new(foot.right(), foot.top() + 0.5)], Stroke::new(1.0, theme::RULE()));
    let fine = !d.too_big();
    for (left, words, ok) in [(253.0, "OK", true), (353.0, "Cancel", false)] {
        let rect = Rect::from_min_size(Pos2::new(content.left() + left, (foot.center().y - 12.0).round()), Vec2::new(92.0, 24.0));
        let enabled = fine || !ok;
        let r = ui.add_enabled_ui(enabled, |ui| classic_button(ui, rect, id.with(words), false, "")).inner;
        if ok && enabled {
            ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, theme::two(0, 0xB07F29)), StrokeKind::Outside);
        }
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, words, FontId::proportional(WORDS), if !enabled { theme::two(0, 0x7A7A7A) } else if r.hovered() { Color32::WHITE } else { ink });
        if enabled && r.clicked() {
            *answer = Some(if ok { Answer::Ok } else { Answer::Cancel });
        }
    }
}

/// A button of Classic's in `rect`, what is on it the caller's.
fn classic_button(ui: &mut egui::Ui, rect: Rect, id: Id, on: bool, tip: &str) -> Response {
    let r = ui.interact(rect, id, Sense::click());
    theme::button_face(ui.painter(), rect, theme::Press { on, hovered: ui.is_enabled() && r.hovered(), down: r.is_pointer_button_down_on() });
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    if tip.is_empty() {
        r
    } else {
        r.on_hover_text(tip)
    }
}

// ---- The card -----------------------------------------------------------------------

/// A frame's proportion as people say it: "16:9", "9:16", "4:5", "1:1" -- or
/// "2.39:1" (tall: "1:2.39") where the whole numbers would run long.
pub fn aspect_text(width: i32, height: i32, mark: char) -> String {
    if width <= 0 || height <= 0 {
        return String::new();
    }
    let (mut a, mut b) = (width, height);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (across, down) = (width / a, height / a);
    if across <= 21 && down <= 21 {
        return format!("{across}:{down}");
    }
    if width >= height {
        format!("{}:1", decimals(f64::from(width) / f64::from(height), mark))
    } else {
        format!("1:{}", decimals(f64::from(height) / f64::from(width), mark))
    }
}

/// "35 s"; "33.37 s" where it is not whole seconds.
pub fn duration_text(frames: i32, fps: i32, mark: char) -> String {
    let fps = fps.max(1);
    if frames % fps == 0 {
        return format!("{} s", frames / fps);
    }
    format!("{} s", decimals(f64::from(frames) / f64::from(fps), mark))
}

/// Two decimals, the decimal sign the locale's.
fn decimals(v: f64, mark: char) -> String {
    format!("{v:.2}").replace('.', mark.encode_utf8(&mut [0; 4]))
}

fn card(ui: &mut egui::Ui, d: &MainDraft, rect: Rect) {
    ui.painter().rect(rect, 6.0, hex(0x18181B), Stroke::new(1.0, hex(0x2C2E35)), StrokeKind::Inside);
    let (wide, high, fps, frames) = (d.width.round() as i32, d.height.round() as i32, d.fps.round() as i32, d.frames.round() as i32);
    frame_shape(ui, Rect::from_min_size(rect.min + Vec2::new(11.0, 11.0), Vec2::new(132.0, 80.0)), wide, high, d.background);
    let x = rect.left() + 159.0;
    let mark = params::decimal_mark();
    text(ui, Pos2::new(x, rect.top() + 34.0), &format!("{wide} \u{00d7} {high}"), theme::semibold(18.0), 0xF2F4F8);
    let big = d.too_big();
    let pixels = i64::from(wide) * i64::from(high);
    let detail = format!("{}  \u{00b7}  {} MP{}", aspect_text(wide, high, mark), decimals(pixels as f64 / 1e6, mark), if big { "  \u{00b7}  too big" } else { "" });
    let ink = if big { 0xFFB454 } else { 0x8C96A5 };
    text(ui, Pos2::new(x, rect.top() + 57.0), &detail, FontId::proportional(11.0), ink);
    let time = format!("{fps} fps  \u{00b7}  {}  \u{00b7}  {frames} frames", duration_text(frames, fps, mark));
    text(ui, Pos2::new(x, rect.top() + 74.0), &time, FontId::proportional(11.0), ink);
}

/// The frame as it will be: its shape, in its background colour, with the
/// title-safe area drawn faintly in it.
fn frame_shape(ui: &mut egui::Ui, rect: Rect, width: i32, height: i32, fill: [f32; 4]) {
    let painter = ui.painter();
    let room = rect.shrink(4.0);
    let aspect = width.max(1) as f32 / height.max(1) as f32;
    let size = if aspect >= room.width() / room.height() { Vec2::new(room.width(), room.width() / aspect) } else { Vec2::new(room.height() * aspect, room.height()) };
    let shown = Rect::from_center_size(room.center(), size.max(Vec2::splat(4.0)));
    let [r, g, b, a] = fill.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    // The person's own colour: never turned with the look.
    painter.rect_filled(shown, 3.0, Color32::from_rgba_unmultiplied(r, g, b, a));
    let safe = Rect::from_center_size(shown.center(), shown.size() * 0.8);
    if safe.width() > 10.0 && safe.height() > 10.0 {
        let light = (fill[0].max(fill[1]).max(fill[2]) + fill[0].min(fill[1]).min(fill[2])) / 2.0 > 0.55;
        let ink = if light { Color32::from_rgba_unmultiplied(0, 0, 0, 70) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 52) };
        let inner = safe.shrink(0.5);
        let round = [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom(), inner.left_top()];
        painter.extend(Shape::dashed_line(&round, Stroke::new(1.0, ink), 4.0, 2.0));
    }
    painter.rect_stroke(shown, 3.0, Stroke::new(1.0, hex(0x454955)), StrokeKind::Inside);
}

// ---- The parts --------------------------------------------------------------------

fn text(ui: &egui::Ui, at: Pos2, words: &str, font: FontId, ink: u32) -> Rect {
    ui.painter().text(at, Align2::LEFT_CENTER, words, font, hex(ink))
}

fn text_centred(ui: &egui::Ui, rect: Rect, words: &str, font: FontId, ink: u32) {
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, words, font, hex(ink));
}

fn text_width(ui: &egui::Ui, words: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(words.to_string(), font, Color32::PLACEHOLDER).size().x
}

/// A line's name in the first column.
fn label(ui: &egui::Ui, words: &str, at: Pos2) {
    text(ui, at, words, FontId::proportional(12.0), 0xB4BAC6);
}

/// A section's heading: its name spaced out, then a rule to the edge.
fn section(ui: &egui::Ui, name: &str, at: Pos2) {
    let format = TextFormat { font_id: theme::bold(10.0), color: hex(0x7D8696), extra_letter_spacing: 1.2, ..Default::default() };
    let galley = ui.painter().layout_job(LayoutJob::single_section(name.to_uppercase(), format));
    let wide = galley.size().x;
    ui.painter().galley(Pos2::new(at.x, at.y - galley.size().y / 2.0), galley, hex(0x7D8696));
    let line = Rect::from_min_max(Pos2::new(at.x + wide + 10.0, at.y - 1.0), Pos2::new(at.x + 426.0, at.y));
    ui.painter().rect_filled(line, 0.0, hex(0x2C2E35));
}

/// A blue value as wide as its number, at `x`, which moves past it (and the
/// layout's spacing); whether it changed.
fn value(ui: &mut egui::Ui, id: Id, x: &mut f32, y: f32, at: impl Fn(f32, f32) -> Pos2, v: &mut f64, spec: &Num, tip: &str) -> bool {
    let wide = (text_width(ui, &spec.text(*v, params::decimal_mark()), theme::semibold(13.0)) + 8.0).max(18.0);
    let rect = Rect::from_min_size(at(*x, y - 9.0), Vec2::new(wide, 18.0));
    let changed = fixed_value(ui, id, rect, v, spec, tip);
    *x += wide + 6.0;
    changed
}

fn fixed_value(ui: &mut egui::Ui, id: Id, rect: Rect, v: &mut f64, spec: &Num, tip: &str) -> bool {
    let tip = format!("{tip}\n{}", params::SCRUB_TIP);
    let before = *v;
    let spec = spec.tip(&tip);
    params::number_at(ui, rect, id, v, &spec);
    *v != before
}

/// A unit after a value; where it ends.
fn unit(ui: &egui::Ui, words: &str, x: f32, y: f32, at: impl Fn(f32, f32) -> Pos2) -> f32 {
    let drawn = text(ui, at(x, y), words, FontId::proportional(11.0), 0x7D8696);
    x + drawn.width()
}

fn icon_ink(on: bool) -> Color32 {
    hex(if on { 0x4DA3FF } else { 0xC3C8D2 })
}

/// A small toggle of the dialog's (link, swap, the anchor's spots).
fn tool_button(ui: &mut egui::Ui, rect: Rect, id: Id, on: bool, tip: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let (fill, edge) = match (on, response.hovered()) {
        (true, _) => (0x17304F, 0x2D8CFF),
        (false, true) => (0x30323A, 0x4C505D),
        (false, false) => (0x26272D, 0x383B44),
    };
    ui.painter().rect(rect, 4.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

/// Two links of a chain: width and height kept together.
fn link_icon(ui: &egui::Ui, centre: Pos2, ink: Color32) {
    let origin = centre - Vec2::splat(8.0);
    let turn = |p: Pos2| {
        let (sin, cos) = (-std::f32::consts::FRAC_PI_4).sin_cos();
        origin + Vec2::new(8.0 + p.x * cos - p.y * sin, 8.0 + p.x * sin + p.y * cos)
    };
    for left in [-6.6_f32, -1.0] {
        let (r, x0, x1, y) = (2.7, left + 2.7, left + 7.6 - 2.7, 0.0);
        let mut points = Vec::new();
        for (cx, from) in [(x1, -90.0_f32), (x0, 90.0)] {
            for k in 0..=8 {
                let a = (from + 22.5 * k as f32).to_radians();
                points.push(turn(Pos2::new(cx + r * a.cos(), y + r * a.sin())));
            }
        }
        ui.painter().add(Shape::closed_line(points, Stroke::new(1.5, ink)));
    }
}

/// Over to the right, under to the left: width and height trade places.
fn swap_icon(ui: &egui::Ui, centre: Pos2, ink: Color32) {
    let origin = centre - Vec2::splat(8.0);
    let p = |x: f32, y: f32| origin + Vec2::new(x, y);
    let stroke = Stroke::new(1.5, ink);
    ui.painter().line_segment([p(2.8, 5.2), p(12.6, 5.2)], stroke);
    ui.painter().add(Shape::line(vec![p(10.2, 2.8), p(12.8, 5.2), p(10.2, 7.6)], stroke));
    ui.painter().line_segment([p(13.2, 10.8), p(3.4, 10.8)], stroke);
    ui.painter().add(Shape::line(vec![p(5.8, 8.4), p(3.2, 10.8), p(5.8, 13.2)], stroke));
}

/// A frame rate picked at once.
fn chip_button(ui: &mut egui::Ui, rect: Rect, id: Id, rate: i32, on: bool) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let (fill, edge, ink) = match (on, response.hovered()) {
        (true, _) => (0x17304F, 0x2D8CFF, 0xFFFFFF),
        (false, true) => (0x30323A, 0x4C505D, 0xFFFFFF),
        (false, false) => (0x26272D, 0x383B44, 0xC3C8D2),
    };
    ui.painter().rect(rect, 10.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    text_centred(ui, rect, &rate.to_string(), FontId::proportional(11.0), ink);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("{rate} frames per second"))
}

/// A push button's face; the words are the caller's.
fn push_button(ui: &mut egui::Ui, rect: Rect, id: Id, primary: bool, enabled: bool) -> Response {
    let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let down = enabled && response.is_pointer_button_down_on();
    let hovered = enabled && response.hovered();
    let (fill, edge) = match (primary, enabled) {
        (true, false) => (0x243247, 0x243247),
        (true, true) if down => (0x1E7CEB, 0x2D8CFF),
        (true, true) if hovered => (0x439BFF, 0x439BFF),
        (true, true) => (0x2D8CFF, 0x2D8CFF),
        (false, _) if down => (0x222327, 0x4C505D),
        (false, _) if hovered => (0x383A42, 0x4C505D),
        (false, _) => (0x2C2D33, 0x3D404A),
    };
    ui.painter().rect(rect, 4.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response }
}

/// The background's button: its colour in a chip, its number beside it.
fn background_button(ui: &mut egui::Ui, d: &mut MainDraft, rect: Rect, id: Id) {
    let response = push_button(ui, rect, id, false, true).on_hover_text("The colour behind the Main while you work on it");
    let chip = Rect::from_min_size(Pos2::new(rect.left() + 11.5, rect.center().y - 6.5), Vec2::new(17.0, 13.0));
    let [r, g, b, a] = d.background.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    ui.painter().rect(chip, 3.0, Color32::from_rgba_unmultiplied(r, g, b, a), Stroke::new(1.0, hex(0x5A5F6B)), StrokeKind::Middle);
    let ink = if response.hovered() { 0xFFFFFF } else { 0xD2D6E0 };
    text(ui, Pos2::new(rect.left() + 33.0, rect.center().y), &format!("#{r:02x}{g:02x}{b:02x}"), FontId::proportional(12.0), ink);
    crate::colorpick::edit(ui, &response, id.with("picker"), "Main Background", true, &mut d.background);
}

/// "Glow, blur and shadow in linear light".
fn light_box(ui: &mut egui::Ui, d: &mut MainDraft, at: Pos2, id: Id) {
    let words = "Glow, blur and shadow in linear light";
    let wide = 20.0 + text_width(ui, words, FontId::proportional(12.0));
    let rect = Rect::from_min_size(at - Vec2::new(0.0, 9.0), Vec2::new(wide, 18.0));
    let response = ui.interact(rect, id, Sense::click());
    if response.clicked() {
        d.linear_light = !d.linear_light;
    }
    let square = Rect::from_min_size(at - Vec2::new(0.0, 7.0), Vec2::splat(14.0));
    let edge = if response.hovered() { 0x2D8CFF } else { 0x181818 };
    ui.painter().rect(square, 2.0, hex(0x161616), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    if d.linear_light {
        let p = |x: f32, y: f32| square.min + Vec2::new(x, y);
        ui.painter().add(Shape::line(vec![p(3.0, 7.2), p(5.8, 10.2), p(11.0, 4.0)], Stroke::new(1.8, hex(0xE2E2E2))));
    }
    text(ui, at + Vec2::new(20.0, 0.0), words, FontId::proportional(12.0), 0xD2D6E0);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(LIGHT_TIP);
}

/// The preset list: a box showing the one in force, and its rows.
fn preset(ui: &mut egui::Ui, d: &mut MainDraft, rect: Rect, id: Id) {
    let size = (d.width.round() as i32, d.height.round() as i32);
    let chosen = PRESETS.iter().flat_map(|k| k.iter()).find(|p| (p.1, p.2) == size);
    let response = ui.interact(rect, id, Sense::click());
    let edge = if response.hovered() || egui::Popup::is_id_open(ui.ctx(), id.with("list")) { 0x4C505D } else { 0x333333 };
    let c = Pos2::new(rect.right() - 11.0, rect.center().y);
    let classic = theme::classic();
    let words = FontId::proportional(theme::pick(WORDS, 12.0));
    if classic {
        theme::button_face(ui.painter(), rect, theme::Press { hovered: response.hovered(), ..Default::default() });
        theme::list_arrow(ui.painter(), c, theme::two(0, 0xD2D2D2));
    } else {
        ui.painter().rect(rect, 3.0, hex(0x1E1E1E), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
        ui.painter().add(Shape::line(vec![c + Vec2::new(-3.0, -1.5), c + Vec2::new(0.0, 1.5), c + Vec2::new(3.0, -1.5)], Stroke::new(1.0, hex(0xB4BAC6))));
    }
    text(ui, Pos2::new(rect.left() + theme::pick(7.0, 9.0), rect.center().y), chosen.map_or("Custom", |p| p.0), words.clone(), 0xE2E2E2);
    let mut picked = None;
    egui::Popup::from_toggle_button_response(&response)
        .id(id.with("list"))
        .width(rect.width() - 10.0)
        .gap(0.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .frame(egui::Frame::new().fill(hex(0x222326)).stroke(Stroke::new(1.0, hex(0x34363D))).corner_radius(theme::pick(0.0, 6.0)).inner_margin(4.0))
        .show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let wide = rect.width() - 10.0;
            ui.set_width(wide);
            let row = |ui: &mut egui::Ui, name: &str, size: Option<(i32, i32)>, on: bool| {
                let (r, response) = ui.allocate_exact_size(Vec2::new(wide, theme::pick(21.0, 26.0)), Sense::click());
                let r = r.shrink2(Vec2::new(2.0, 0.0));
                let hot = response.hovered();
                if hot {
                    ui.painter().rect_filled(r.shrink2(Vec2::new(0.0, theme::pick(0.0, 1.0))), theme::pick(0.0, 4.0), theme::two(0x30323A, 0xDBA647));
                }
                if on {
                    let at = Pos2::new(r.left() + 11.0, r.center().y);
                    let points = vec![at + Vec2::new(-3.5, 0.0), at + Vec2::new(-1.0, 2.6), at + Vec2::new(3.8, -2.8)];
                    ui.painter().add(Shape::line(points, Stroke::new(1.5, if hot { theme::two(0xC3C8D2, 0x1C1C1C) } else { hex(0xC3C8D2) })));
                }
                let ink = if hot && classic { theme::two(0, 0x1C1C1C) } else { hex(if hot || on { 0xFFFFFF } else { 0xD2D6E0 }) };
                ui.painter().text(Pos2::new(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, name, words.clone(), ink);
                if let Some((w, h)) = size {
                    let size = format!("{w} \u{00d7} {h}");
                    let ink = if hot { theme::two(0x7D8696, 0x3A2C10) } else { hex(0x7D8696) };
                    ui.painter().text(Pos2::new(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, size, words.clone(), ink);
                }
                response.on_hover_cursor(CursorIcon::PointingHand).clicked()
            };
            row(ui, "Custom", None, chosen.is_none());
            for kind in PRESETS {
                let (r, _) = ui.allocate_exact_size(Vec2::new(wide, 9.0), Sense::hover());
                let y = r.center().y.floor() + 0.5;
                ui.painter().line_segment([Pos2::new(r.left() + 10.0, y), Pos2::new(r.right() - 10.0, y)], Stroke::new(1.0, hex(0x34363D)));
                for &(name, w, h) in kind {
                    if row(ui, name, Some((w, h)), chosen.is_some_and(|p| p.0 == name)) {
                        picked = Some((w, h));
                    }
                }
            }
        });
    // Custom leaves the size as it is.
    if let Some((w, h)) = picked {
        d.pick_size(w, h);
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
}

// ---- What OK does -------------------------------------------------------------------

/// Editor::composition once OK is pressed: one step to undo, none when nothing
/// was changed.
fn apply(s: &mut State, d: &MainDraft) {
    let (width, height) = (d.width.round() as i32, d.height.round() as i32);
    let (fps, frames) = (d.fps.round().max(1.0) as i32, d.frames.round().max(1.0) as i32);
    if d.too_big() {
        s.status = "Maximum 33 megapixels".into();
        return;
    }
    let [r, g, b, a] = d.background.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let background = Color::rgba8(r, g, b, a);
    let now = &s.scene;
    if (width, height, fps, frames) == (now.width, now.height, now.fps, now.frames)
        && background == now.background
        && d.name.trim() == main_name(now)
        && d.linear_light == now.linear_light
        && (d.shutter_angle, d.shutter_phase) == now.shutter()
    {
        return;
    }
    let anchor = d.anchor;
    let (linear, angle, phase) = (d.linear_light, d.shutter_angle, d.shutter_phase);
    s.change(|scene| {
        set_main_name(scene, d.name.trim());
        // A new size keeps what is in the Main in its place about the anchor.
        if (width, height) != (scene.width, scene.height) {
            hold_main_contents(scene, width, height, anchor);
        }
        let ratio = f64::from(fps) / f64::from(scene.fps.max(1));
        for arc in &mut scene.layers {
            let l = Arc::make_mut(arc);
            l.start = (l.start * ratio).round();
            l.duration = (l.duration * ratio).round().max(1.0);
            let duration = l.duration;
            l.p.iter_mut().for_each(|p| retime(p, ratio, duration));
        }
        scene.background = background;
        scene.linear_light = linear;
        scene.set_shutter(angle, phase);
        scene.width = width;
        scene.height = height;
        scene.frame = (scene.frame * ratio).round();
        scene.fps = fps;
        scene.frames = frames;
        scene.frame = scene.frame.min(f64::from(frames - 1));
    });
    s.keys.clear();
}

/// A property's keys moved to a new frame rate: two that land on one frame
/// leave the later.
fn retime(p: &mut Property, ratio: f64, duration: f64) {
    if p.keys.is_empty() {
        return;
    }
    let mut unique: BTreeMap<i64, Key> = BTreeMap::new();
    for &k in p.keys.keys() {
        let mut k = k;
        k.frame = (k.frame * ratio).round().min(duration - 1.0);
        unique.insert(k.frame as i64, k);
    }
    p.keys.edit(|list| {
        list.clear();
        unique.values().for_each(|&k| list.push(k));
    });
}

/// Editor::holdMainContents: what is in the Main held to the spot `anchor`
/// (0..8) as its size becomes `width` by `height`.
pub fn hold_main_contents(scene: &mut Scene, width: i32, height: i32, anchor: usize) {
    let spot = anchor.min(8);
    let dx = f64::from(width - scene.width) * (spot % 3) as f64 / 2.0;
    let dy = f64::from(height - scene.height) * (spot / 3) as f64 / 2.0;
    let was_middle = (f64::from(scene.width) / 2.0, f64::from(scene.height) / 2.0);
    let new_middle = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let still = |p: &Property| p.keys.is_empty() && p.expression.text().iter().all(|&c| char::from_u32(u32::from(c)).is_some_and(char::is_whitespace));
    let present: HashSet<Wtf8> = scene.layers.iter().map(|l| l.id.clone()).collect();
    for arc in &mut scene.layers {
        // Inside a group it is the group's; a Layer Struktur has nothing to move.
        if !arc.group_id.is_empty() || arc.is_structure() {
            continue;
        }
        let kind = arc.kind.to_str().into_owned();
        let l = Arc::make_mut(arc);
        // A light's aim is a place in the scene, which moves with everything else.
        if kind == "light" {
            crate::layertools::shift_all(&mut l.p[slot::LIGHT_AIM_X], dx);
            crate::layertools::shift_all(&mut l.p[slot::LIGHT_AIM_Y], dy);
        }
        // A child goes where its parent goes.
        if !l.parent_id.is_empty() && present.contains(&l.parent_id) {
            continue;
        }
        let mut by = (dx, dy);
        // A Fill or Effect Layer over the whole frame stays over the whole new one.
        let (x, y) = (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base);
        if (kind == "fill" || kind == "effect")
            && [slot::POSITION_X, slot::POSITION_Y, slot::ANCHOR_X, slot::ANCHOR_Y].iter().all(|&i| still(&l.p[i]))
            && (x - was_middle.0).abs() < 0.5
            && (y - was_middle.1).abs() < 0.5
            && l.p[slot::ANCHOR_X].base.abs() < 0.5
            && l.p[slot::ANCHOR_Y].base.abs() < 0.5
        {
            by = (new_middle.0 - x, new_middle.1 - y);
        }
        if by == (0.0, 0.0) {
            continue;
        }
        crate::layertools::shift_all(&mut l.p[slot::POSITION_X], by.0);
        crate::layertools::shift_all(&mut l.p[slot::POSITION_Y], by.1);
    }
    let mut guides = crate::guides::read(scene);
    guides[0].iter_mut().for_each(|x| *x += dx);
    guides[1].iter_mut().for_each(|y| *y += dy);
    crate::guides::write(scene, &guides);
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Layer;

    /// A Main is "Main 01" until it is named; the name is kept in its project's
    /// file, and a duration reads as a time, typed as one or in frames.
    #[test]
    fn a_main_keeps_its_name_and_its_duration_reads_as_a_time() {
        let mut s = State::for_tests();
        assert_eq!(main_name(&s.scene), "Main 01");
        let mut d = MainDraft::new(&s.scene);
        d.name = "Opening ".into();
        apply(&mut s, &d);
        let kept = wavy_core::project::write_project(&s.scene, true);
        let read = wavy_core::project::read_project(&kept).expect("reads");
        assert_eq!(main_name(&read), "Opening");
        d.name = String::new();
        apply(&mut s, &d);
        assert_eq!(main_name(&s.scene), "Main 01");

        let spec = Num::new(1.0, 100000.0).timecode(30);
        assert_eq!((spec.text(360.0, ','), spec.text(3.0 * 3600.0 * 30.0 + 61.0 * 30.0 + 7.0, '.')), ("00:00:12:00".to_string(), "03:01:01:07".to_string()));
    }

    /// Classic's arrangement: the name and the duration typed, a rate and an
    /// anchor pressed, the link between the sizes, then OK.
    #[test]
    fn classics_lines_answer() {
        use crate::params::testing::{button, moved, Bench};
        use eframe::egui::{Event, Key, Modifiers};
        let mut d = MainDraft::new(&Scene { frames: 360, ..Scene::default() });
        let mut bench = Bench::new();
        bench.size = Vec2::new(600.0, 700.0);
        let (mut settings, mut answer) = (false, None);
        let mut from = Pos2::ZERO;
        let mut frame = |d: &mut MainDraft, answer: &mut Option<Answer>, events: Vec<Event>| {
            // In a window of its own, whose bottom edge the last bar goes to.
            bench.frame(events, |ui| {
                egui::Area::new(Id::unique("dialog")).fixed_pos(Pos2::new(10.0, 10.0)).show(ui.ctx(), |ui| {
                    from = ui.cursor().min;
                    classic_body(ui, d, 8, &mut settings, answer);
                });
            });
            from
        };
        let from = frame(&mut d, &mut answer, vec![]);
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut click = |d: &mut MainDraft, answer: &mut Option<Answer>, x: f32, y: f32, typed: &str| {
            let (x, y) = (from.x + x, from.y + y);
            for events in [vec![moved(x, y)], vec![button(x, y, true)], vec![button(x, y, false)], vec![]] {
                frame(d, answer, events);
            }
            if !typed.is_empty() {
                for events in [vec![key(Key::A, Modifiers::COMMAND)], vec![Event::Text(typed.into())], vec![key(Key::Enter, Modifiers::NONE)], vec![], vec![]] {
                    frame(d, answer, events);
                }
            }
        };
        click(&mut d, &mut answer, FIRST + 40.0, 27.0, "Opening");
        assert_eq!(d.name, "Opening");
        click(&mut d, &mut answer, FIRST + 20.0, 272.0, "00:00:02:15");
        assert_eq!((d.frames, d.seconds), (75.0, 2.5));
        // The second of the rates, 25: the seconds kept.
        click(&mut d, &mut answer, SECOND + 70.0, 245.0, "");
        assert_eq!((d.fps, d.frames), (25.0, 63.0));
        click(&mut d, &mut answer, FIRST + 10.0, 146.0, "");
        assert_eq!(d.anchor, 0);
        // Between the two sizes, wherever the letters end.
        for x in 0..12 {
            if !d.linked {
                click(&mut d, &mut answer, FIRST + 44.0 + 4.0 * x as f32, 118.0, "");
            }
        }
        assert!(d.linked && (d.width, d.height) == (1920.0, 1080.0));
        click(&mut d, &mut answer, FIRST + 12.0, 118.0, "960");
        assert_eq!((d.width, d.height), (960.0, 540.0));
        assert!(answer.is_none());
        click(&mut d, &mut answer, 299.0, 470.0, "");
        assert!(matches!(answer, Some(Answer::Ok)));
    }

    /// main_settings.cpp's checks of the words, and a new size holding the
    /// Main's middle in the middle.
    #[test]
    fn words_and_a_held_size() {
        assert_eq!(
            [(1920, 1080), (1080, 1920), (1080, 1350), (1080, 1080), (3440, 1440), (1440, 3440)].map(|(w, h)| aspect_text(w, h, '.')),
            ["16:9", "9:16", "4:5", "1:1", "2.39:1", "1:2.39"]
        );
        assert_eq!((duration_text(1050, 30, '.'), duration_text(1001, 30, ',')), ("35 s".to_string(), "33,37 s".to_string()));

        let mut scene = Scene::default();
        (scene.width, scene.height) = (1920, 1080);
        let mut middle = Layer::new();
        middle.p[slot::POSITION_X].base = 960.0;
        middle.p[slot::POSITION_Y].base = 540.0;
        let mut over = middle.clone();
        over.kind = Wtf8::from("fill");
        scene.layers = vec![Arc::new(middle), Arc::new(over)];
        hold_main_contents(&mut scene, 1080, 1920, 4);
        for l in &scene.layers {
            assert_eq!((l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base), (540.0, 960.0));
        }
        let mut d = MainDraft::new(&scene);
        d.linked = true;
        d.width = 960.0;
        d.size_edited(true);
        assert_eq!(d.height, 540.0);
    }
}
