//! The Properties panel (main.cpp's `propTabs` and refreshShapeProperties): a
//! rail of tabs down the left and the chosen tab's page beside it, each line
//! one call of [`params::page`].

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align2, CursorIcon, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, UiBuilder, Vec2};
use wavy_core::camera;
use wavy_core::keys;
use wavy_core::project::frame::Frames;
use wavy_core::project::{repeated_beside, slot, Color, Json, Layer, Object, Scene, Wtf8};

use crate::app::State;
use crate::keying;
use crate::params::page::{self, Line};
use crate::params::{self, buttons, rows, Edit, Num, SliderLook};
use crate::theme::{self, hex};
use crate::{edit, icons, lightpanel};
use crate::touch::small::{self, Held as _};

/// The rail's width; its buttons are 32 px, 1 px apart, from 12 px down.
const RAIL: f32 = 33.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Main,
    Shape,
    Mask,
    Repeater,
    Lens,
    Light,
    Particles,
    Tracker,
    Time,
}

/// A tab: its name and icon, who it is for, and how to get one.
struct Rule {
    tab: Tab,
    name: &'static str,
    icon: &'static str,
    for_whom: &'static str,
    how: &'static str,
}

const VIDEO_HOW: &str = "Import footage with File \u{2192} Import image / video, put it on the timeline and select it.";

/// In the rail's order, which is [`Tab`]'s own.
static RULES: [Rule; 9] = [
    Rule { tab: Tab::Main, name: "Main Transform", icon: "anchor", for_whom: "every layer but a Layer Struktur", how: "A Layer Struktur only holds layers together in the timeline: select a layer inside it." },
    Rule { tab: Tab::Shape, name: "Shape Settings", icon: "rect", for_whom: "Shape layers", how: "Select a shape layer, or draw one with the Shape tool (Q) or Layer \u{2192} Add Shape Layer." },
    Rule { tab: Tab::Mask, name: "Mask Settings", icon: "mask", for_whom: "layers that have a mask", how: "Draw a mask on this layer with the Mask tool: any layer can have one." },
    Rule { tab: Tab::Repeater, name: "Repeater", icon: "repeater", for_whom: "layers that draw something", how: "Select a text, shape, image, video, fill or particle layer." },
    Rule { tab: Tab::Lens, name: "Lens", icon: "camera", for_whom: "Cameras", how: "Select the camera in the timeline, or add one with Layer \u{2192} Add Camera." },
    Rule { tab: Tab::Light, name: "Light", icon: "light", for_whom: "lights and 3D layers", how: "Add a light with Layer \u{2192} Add Light, or make this layer 3D with its 3D switch in the timeline: lights reach 3D layers only." },
    Rule { tab: Tab::Particles, name: "Particles", icon: "particles", for_whom: "layers that draw something", how: "Select a text, shape, image, video or fill layer and switch on \u{201C}Emit particles from this layer\u{201D}, or make a particle layer of its own with Layer \u{2192} Add Particle Layer." },
    Rule { tab: Tab::Tracker, name: "Tracker", icon: "track", for_whom: "video layers", how: VIDEO_HOW },
    Rule { tab: Tab::Time, name: "Time", icon: "clock", for_whom: "video layers", how: VIDEO_HOW },
];

impl Tab {
    fn rule(self) -> &'static Rule {
        &RULES[self as usize]
    }

    /// The tab `--properties-tab` names, as the Qt program reads it.
    pub fn named(name: &str) -> Option<Tab> {
        RULES.iter().find(|r| r.name.eq_ignore_ascii_case(name)).map(|r| r.tab)
    }

    fn fits(self, l: &Layer) -> bool {
        match self {
            Tab::Main => !l.is_structure(),
            Tab::Shape => l.kind == "shape",
            Tab::Mask => !l.masks.is_empty(),
            Tab::Repeater | Tab::Particles => lightpanel::draws(l),
            Tab::Lens => l.kind == "camera",
            Tab::Light => l.kind == "light" || lightpanel::can_be_lit(l),
            Tab::Tracker | Tab::Time => l.kind == "video",
        }
    }
}

/// What the panel keeps between frames.
#[derive(Default)]
pub struct Properties {
    pub tab: Tab,
    /// What [`follow`] last looked at: the layer, the change, the frame.
    followed: Option<(Wtf8, u64, i64)>,
    shape_seen: Wtf8,
    particles_seen: Wtf8,
    mask: usize,
    mask_layer: Wtf8,
    /// The folds open or shut, as read or last clicked.
    folds: HashMap<&'static str, bool>,
    /// Time's Speed, as last set.
    speed: Option<f64>,
}

/// `tab` brought out, for a button that leads to it.
pub fn open_tab(s: &mut State, tab: Tab) {
    // What goes with the layer first, so the tab asked for stays.
    follow(s);
    s.drawers.properties.tab = tab;
    s.drawers.reveal("properties");
}

/// The tab that goes with what was just chosen (refreshProperties): a tab
/// that no longer fits gives way to Main Transform, a shape newly chosen
/// brings out Shape Settings, and one giving off particles, Particles.
pub fn follow(s: &mut State) {
    let l = s.chosen.and_then(|i| s.scene.layers.get(i));
    let now = l.map(|l| (l.id.clone(), s.changes, s.scene.frame.round() as i64));
    if s.drawers.properties.followed == now {
        return;
    }
    let l = l.cloned();
    let p = &mut s.drawers.properties;
    p.followed = now;
    let Some(l) = l else {
        p.shape_seen = Wtf8::new();
        p.particles_seen = Wtf8::new();
        return;
    };
    let mut bring_out = false;
    if matches!(p.tab, Tab::Shape | Tab::Mask | Tab::Lens) && !p.tab.fits(&l) {
        p.tab = Tab::Main;
    }
    if l.kind != "shape" {
        p.shape_seen = Wtf8::new();
    } else if p.shape_seen != l.id {
        if !matches!(p.tab, Tab::Shape | Tab::Mask | Tab::Repeater) {
            p.tab = Tab::Shape;
            bring_out = true;
        }
        p.shape_seen = l.id.clone();
    }
    if !wavy_render::particles::emits(&l) {
        p.particles_seen = Wtf8::new();
    } else if p.particles_seen != l.id {
        if p.tab == Tab::Main {
            p.tab = Tab::Particles;
        }
        p.particles_seen = l.id.clone();
    }
    // (On a phone it would stand where the layer was just touched.)
    if bring_out && !s.small {
        s.drawers.reveal("properties");
    }
}

/// The panel: the rail of tabs and the chosen tab's page.
pub fn show(ui: &mut egui::Ui, s: &mut State) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.add_space(10.0);
    let whole = ui.available_rect_before_wrap();
    let (top, left) = (whole.top(), whole.left());
    // The rail's ground goes under its buttons, its height known after the page.
    let ground = ui.painter().add(Shape::Noop);
    let edge = ui.painter().add(Shape::Noop);
    let sized = s.drawers.sized("properties");
    let bottom = if sized { whole.bottom().max(top) } else { top + 100_000.0 };
    let at = Rect::from_min_max(Pos2::new(left + RAIL, top), Pos2::new(whole.right(), bottom));
    let mut inside = ui.new_child(UiBuilder::new().max_rect(at).id_salt("properties page"));
    inside.spacing_mut().item_spacing = Vec2::ZERO;
    let height = if sized {
        inside.set_clip_rect(at.intersect(ui.clip_rect()));
        let own = inside.style().clone();
        crate::drawers::scroll_bar(inside.style_mut());
        egui::ScrollArea::vertical().id_salt("properties scroll").auto_shrink([false, false]).show(&mut inside, |ui| {
            ui.set_style(own.clone());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            body(ui, s);
        });
        at.height()
    } else {
        body(&mut inside, s);
        (inside.min_rect().bottom() - top).max(12.0 + RULES.len() as f32 * 32.0)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(whole.width(), height), Sense::hover());
    let side = Rect::from_min_size(rect.min, Vec2::new(RAIL, rect.height()));
    ui.painter().set(ground, Shape::rect_filled(side, 0.0, theme::two(0x1E1E1E, 0x2E2E2E)));
    let line = [side.right_top() - Vec2::new(0.5, 0.0), side.right_bottom() - Vec2::new(0.5, 0.0)];
    ui.painter().set(edge, Shape::line_segment(line, Stroke::new(1.0, theme::RULE())));
    rail(ui, s, side);
}

fn rail(ui: &mut egui::Ui, s: &mut State, at: Rect) {
    let chosen = s.chosen.and_then(|i| s.scene.layers.get(i)).cloned();
    for (k, rule) in RULES.iter().enumerate() {
        let button = Rect::from_min_size(Pos2::new(at.left(), at.top() + 12.0 + k as f32 * 32.0), Vec2::splat(32.0));
        let fits = chosen.as_deref().is_some_and(|l| rule.tab.fits(l));
        let checked = s.drawers.properties.tab == rule.tab;
        let response = ui.interact(button, ui.scope_id().with(("properties tab", k)), Sense::click());
        let painter = ui.painter();
        if theme::classic() {
            if checked || response.hovered() {
                painter.rect_filled(button.shrink(3.0), 2.0, theme::two(0, if checked { 0x585858 } else { 0x424242 }));
            }
        } else if checked {
            painter.rect_filled(button, 0.0, hex(0x282828));
            painter.rect_filled(Rect::from_min_size(button.min, Vec2::new(2.0, button.height())), 0.0, hex(0x2D8CFF));
        } else if response.hovered() {
            painter.rect_filled(button, 0.0, hex(0x262626));
        }
        // The rule is the button's own bottom border.
        let under = button.bottom() - 0.5;
        if !theme::classic() {
            painter.line_segment([Pos2::new(button.left(), under), Pos2::new(button.right(), under)], Stroke::new(1.0, hex(0x282828)));
        }
        let mut ink = if theme::classic() { theme::button_ink(checked, response.hovered(), true) } else { hex(if checked || response.hovered() { 0xFFFFFF } else { 0xB6BAC8 }) };
        // Faded, not switched off: it still says who it is for.
        if !fits {
            ink = ink.gamma_multiply(0.3);
        }
        icons::paint(painter, button.center(), rule.icon, ink, theme::pick(18.0, 22.0), false);
        let tip = if fits {
            rule.name.to_string()
        } else {
            let not = chosen.as_deref().map_or_else(String::new, |l| format!(", not {}", kind_name(l)));
            format!("{} \u{2014} for {}{not}", rule.name, rule.for_whom)
        };
        if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
            s.drawers.properties.tab = rule.tab;
        }
    }
}

fn body(ui: &mut egui::Ui, s: &mut State) {
    let tab = s.drawers.properties.tab;
    let li = s.chosen.filter(|&i| i < s.scene.layers.len());
    if !li.is_some_and(|i| tab.fits(&s.scene.layers[i])) {
        notice(ui, s, tab, li);
    }
    match tab {
        Tab::Main => main_page(ui, s, li),
        Tab::Shape => shape_page(ui, s, li),
        Tab::Mask => mask_page(ui, s, li),
        Tab::Repeater => repeater_page(ui, s, li),
        Tab::Lens => lens_page(ui, s, li),
        Tab::Light => light_page(ui, s, li),
        Tab::Particles => particles_page(ui, s, li),
        Tab::Tracker => tracker_page(ui, s, li),
        Tab::Time => time_page(ui, s, li),
    }
    ui.add_space(12.0);
}

fn kind_name(l: &Layer) -> &'static str {
    if l.is_structure() {
        return "a Layer Struktur";
    }
    match l.kind.as_bytes() {
        b"text" => "a Text layer",
        b"shape" | b"rect" | b"circle" | b"star" | b"polygon" => "a Shape layer",
        b"fill" => "a Fill layer",
        b"image" => "an Image layer",
        b"video" => "a Video layer",
        b"audio" => "an Audio layer",
        b"camera" => "a Camera",
        b"light" => "a Light",
        b"empty" => "an Empty",
        b"effect" => "an Effect Layer",
        b"particles" => "a Particle layer",
        b"model" => "a 3D Model layer",
        b"group" => "a Group",
        _ => "this kind of layer",
    }
}

/// The card over a tab that is not for the chosen layer, saying who it is for
/// and how to get one.
fn notice(ui: &mut egui::Ui, s: &State, tab: Tab, li: Option<usize>) {
    let rule = tab.rule();
    let (strong, rest) = match li.and_then(|i| s.scene.layers.get(i)) {
        None => ("Select a layer".to_string(), format!(" to use {} \u{2014} it is for {}.", rule.name, rule.for_whom)),
        Some(l) => (
            format!("{} is for {}.", rule.name, rule.for_whom),
            format!("\n\u{201C}{}\u{201D} is {}, so these settings do nothing for it.\n\n{}", l.name, kind_name(l), rule.how),
        ),
    };
    ui.add_space(12.0);
    let width = (ui.available_width() - 24.0).max(60.0);
    let ink = hex(0xDEDEDE);
    let mut job = LayoutJob::default();
    job.wrap.max_width = width - 27.0;
    job.append(&strong, 0.0, TextFormat { font_id: theme::bold(12.0), color: ink, ..Default::default() });
    job.append(&rest, 0.0, TextFormat { font_id: FontId::proportional(12.0), color: ink, ..Default::default() });
    let galley = ui.painter().layout_job(job);
    let rect = page::strip(ui, galley.size().y + 22.0);
    let card = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.top()), Vec2::new(width, rect.height()));
    let painter = ui.painter();
    painter.rect(card, theme::pick(0.0, 3.0), theme::two(0x242424, 0x2E2E2E), Stroke::new(1.0, theme::two(0x333333, 0x232323)), StrokeKind::Inside);
    if !theme::classic() {
        painter.rect_filled(Rect::from_min_size(card.min, Vec2::new(3.0, card.height())), 0.0, hex(0x2D8CFF));
    }
    painter.galley(card.min + Vec2::new(15.0, 11.0), galley, ink);
}

// ---- What the pages share ---------------------------------------------------------

/// The layer a page shows: the chosen one, or, with none, one as it starts.
fn shown(s: &State, li: Option<usize>) -> Arc<Layer> {
    li.and_then(|i| s.scene.layers.get(i).cloned()).unwrap_or_default()
}

/// A property of the layer as it stands at the playhead.
pub(crate) fn value_now(s: &State, li: usize, index: usize) -> f64 {
    let l = &s.scene.layers[li];
    l.at(index).map_or(0.0, |p| p.keyed_at(s.scene.frame - l.start))
}

/// setValue: a property of the layer set at the playhead -- a key there once
/// it is animated -- kept in its range.
pub(crate) fn set_value(s: &mut State, li: usize, index: usize, value: f64) {
    let Some(l) = s.scene.layers.get(li) else { return };
    if l.locked || !value.is_finite() {
        return;
    }
    let value = match index {
        slot::CAMERA_ZOOM => value.max(1.0),
        slot::SHAPE_POINTS => value.round().clamp(if wavy_render::generator_kind(l) == b"star" { 1.0 } else { 3.0 }, 1000.0),
        slot::SHAPE_WIDTH | slot::SHAPE_HEIGHT | slot::OUTER_RADIUS => value.clamp(0.01, 100000.0),
        slot::INNER_RADIUS | slot::SHAPE_ROUNDNESS => value.clamp(0.0, 100000.0),
        _ => value,
    };
    // Depth is only ever seen through the camera, so giving a layer some turns
    // 3D on.
    if index == slot::EXTRUDE_DEPTH && value > 0.0 && !l.three_d && l.kind != "camera" {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.three_d = true;
        let b = l.parent_bind;
        if !l.parent_bind_3d_general && b != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            let v = b.map(|v| v as f32);
            l.parent_bind_3d = [v[0], v[2], 0.0, v[4], v[1], v[3], 0.0, v[5], 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
            l.parent_bind_3d_general = true;
        }
    }
    let l = &s.scene.layers[li];
    let t = s.scene.frame.round() - l.start;
    if t < 0.0 || t >= l.duration {
        return;
    }
    edit::set_property(&mut s.scene, li, index, t, value);
}

/// A keyframed property's line: what it is at the playhead, set there.
pub(crate) fn property(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, line: Line, index: usize, spec: &Num) {
    // An angle that turns is written as After Effects writes it.
    let spec = &if crate::timelinerows::angle_slot(index) { spec.angle() } else { *spec };
    let mut v = li.map_or_else(|| Layer::default().p[index].base, |li| value_now(s, li, index));
    let e = page::number(ui, line, &mut v, spec);
    if let Some(li) = li {
        params::apply(s, e, |s| set_value(s, li, index, v));
    }
}

/// A number kept on the layer itself.
fn field(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, line: Line, value: f64, spec: &Num, set: impl FnOnce(&mut Layer, f64)) {
    let mut v = value;
    let e = page::number(ui, line, &mut v, spec);
    if let Some(li) = li {
        params::apply(s, e, |s| set(Arc::make_mut(&mut s.scene.layers[li]), v));
    }
}

/// A switch kept on the layer itself.
fn switch(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, line: Line, value: bool, set: impl FnOnce(&mut Layer, bool)) {
    let mut v = value;
    let e = page::check(ui, line, &mut v);
    if let Some(li) = li {
        params::apply(s, e, |s| set(Arc::make_mut(&mut s.scene.layers[li]), v));
    }
}

/// A colour kept on the layer itself.
fn colour(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, line: Line, title: &str, value: Color, set: impl FnOnce(&mut Layer, Color)) {
    let mut rgba = value.rgba_f();
    let e = page::swatch(ui, line, &mut rgba, (title, false));
    if let Some(li) = li {
        params::apply(s, e, |s| set(Arc::make_mut(&mut s.scene.layers[li]), to_colour(rgba)));
    }
}

pub(crate) fn to_colour(rgba: [f32; 4]) -> Color {
    let [r, g, b, a] = rgba.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color::rgba8(r, g, b, a)
}

/// A line choosing a layer, `none` first; the one picked, when that changed.
pub(crate) fn layer_choice(ui: &mut egui::Ui, line: Line, chosen: &Wtf8, none: &str, offered: &[(Wtf8, String)]) -> Option<Wtf8> {
    let items: Vec<&str> = std::iter::once(none).chain(offered.iter().map(|o| o.1.as_str())).collect();
    let now = offered.iter().position(|o| o.0 == *chosen).map_or(0, |k| k + 1);
    let mut picked = now;
    page::choice(ui, line, &mut picked, &items, &[]);
    (picked != now).then(|| if picked == 0 { Wtf8::new() } else { offered[picked - 1].0.clone() })
}

/// A fold of a page's settings, open or shut as the Qt program keeps it
/// ("shapeSettingsGroups/<key>"), with the 8 px between items after it.
pub(crate) fn fold(ui: &mut egui::Ui, s: &mut State, title: &str, key: &'static str, initially: bool, body: impl FnOnce(&mut egui::Ui, &mut State)) {
    let open = *s.drawers.properties.folds.entry(key).or_insert_with(|| wavy_script::settings::app_bool("shapeSettingsGroups", key).unwrap_or(initially));
    if page::fold(ui, title, open, |ui| body(ui, s)) {
        s.drawers.properties.folds.insert(key, !open);
        wavy_script::settings::app_set("shapeSettingsGroups", key, &wavy_script::V::from(!open));
    }
    ui.add_space(8.0);
}

/// A second heading further down a page, a rule over it.
fn section_heading(ui: &mut egui::Ui, title: &str) {
    ui.add_space(18.0);
    let line = page::strip(ui, 1.0);
    ui.painter().rect_filled(line.shrink2(Vec2::new(page::MARGIN, 0.0)), 0.0, theme::RULE());
    ui.add_space(6.0);
    let rect = page::strip(ui, 16.0);
    if theme::classic() {
        page::words(ui, Pos2::new(rect.left() + page::MARGIN, rect.top() + 9.0), title, theme::bold(11.0), 0.0, theme::TEXT());
        ui.add_space(6.0);
        return;
    }
    page::words(ui, Pos2::new(rect.left() + page::MARGIN, rect.top() + 10.0), &title.to_uppercase(), theme::bold(10.0), 1.4, hex(0x9090A8));
    ui.add_space(6.0);
}

// ---- Main Transform ---------------------------------------------------------------

/// The room Main Transform's names keep before its values give way.
const NAMES_LEAST: f32 = 84.0;

/// One row of Main Transform on the page's form, its values as the Timeline's
/// Transform rows arrange them; `lock` for Scale's, shut or not.
fn numbers(ui: &mut egui::Ui, name: &str, values: &mut [f64], specs: &[Num], lock: Option<bool>) -> params::transform::Done {
    let at = page::Line::new(name).room(ui, 18.0);
    let lock = lock.map(|shut| (shut, "Lock dimensions \u{00B7} Scale X and Y keep the ratio they are in"));
    page::values(ui, at, ("main transform", name), true, values, specs, lock)
}

fn main_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    page::title(ui, "Main Transform", 0xA0A4B8);
    let li = li.filter(|&i| Tab::Main.fits(&s.scene.layers[i]));
    let l = shown(s, li);
    let on = li.is_some();
    let kept = |v: f64| if on { v } else { 0.0 };
    // Written as the Timeline writes them, to one place (two are kept). Scale
    // in percent, the layer keeping a factor.
    let plain = Num::new(-100000.0, 100000.0).shown(1);
    let percent = plain.suffix(" %");
    let anchors = [plain.tip("Anchor X"), plain.tip("Anchor Y")];
    let positions = [plain.tip("Position X"), plain.tip("Position Y"), plain.tip("Position Z")];
    let scales = [percent.tip("Scale X"), percent.tip("Scale Y")];
    let turns = [plain.angle().tip("Rotation")];
    let mut anchor = [kept(l.main_anchor_x), kept(l.main_anchor_y)];
    let mut position = vec![kept(l.main_x), kept(l.main_y)];
    if l.three_d {
        position.push(l.main_z);
    }
    let was = [kept(l.main_scale_x) * 100.0, kept(l.main_scale_y) * 100.0];
    let mut scale = was;
    // The names give way to the widest row, but keep NAMES_LEAST.
    let widest = params::transform::width(ui, &anchor, &anchors, false)
        .max(params::transform::width(ui, &position, &positions, false))
        .max(params::transform::width(ui, &scale, &scales, true));
    let reserve = widest.min(ui.available_width() - 2.0 * page::MARGIN - NAMES_LEAST - 8.0);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if !on {
            ui.visuals_mut().disabled_alpha = 1.0;
            ui.disable();
        }
        rows::reserving(ui, reserve, |ui| {
            let done = numbers(ui, "Anchor Point", &mut anchor, &anchors, None);
            if let Some(li) = li {
                params::apply(s, done.edit, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    [l.main_anchor_x, l.main_anchor_y] = anchor;
                });
            }

            let done = numbers(ui, "Position", &mut position, &positions, None);
            if let Some(li) = li {
                params::apply(s, done.edit, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    (l.main_x, l.main_y) = (position[0], position[1]);
                    if let Some(&z) = position.get(2) {
                        l.main_z = z;
                    }
                });
            }

            let done = numbers(ui, "Scale", &mut scale, &scales, Some(l.main_scale_locked));
            if let Some(li) = li {
                let which = done.which;
                params::apply(s, done.edit, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    let other = 1 - which;
                    // Held together, the other keeps the ratio the two were in;
                    // at nought, which has none, the one last seen (kept with the
                    // layer) -- not merely the same number, as the Qt program
                    // had it -- so it follows back out of a mirror image.
                    if l.main_scale_locked {
                        if was[0] != 0.0 && was[1] != 0.0 {
                            edit::remember_ratio(l, MAIN_SCALE_RATIO, was[1] / was[0]);
                        }
                        scale[other] = if was[which] != 0.0 && was[other] != 0.0 {
                            (was[other] * (scale[which] / was[which])).clamp(-100000.0, 100000.0)
                        } else {
                            let y_to_x = edit::remembered_ratio(l, MAIN_SCALE_RATIO).unwrap_or(1.0);
                            (scale[which] * if which == 0 { y_to_x } else { 1.0 / y_to_x }).clamp(-100000.0, 100000.0)
                        };
                    }
                    [l.main_scale_x, l.main_scale_y] = scale.map(|v| v / 100.0);
                });
                let lock = if done.lock { Edit::AT_ONCE } else { Edit::default() };
                params::apply(s, lock, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    l.main_scale_locked = !l.main_scale_locked;
                });
            }

            let mut rotation = [kept(l.main_rotation)];
            let done = numbers(ui, "Rotation", &mut rotation, &turns, None);
            if let Some(li) = li {
                params::apply(s, done.edit, |s| Arc::make_mut(&mut s.scene.layers[li]).main_rotation = rotation[0]);
            }
        });
    });

    ui.add_space(12.0);
    let rect = page::strip(ui, 29.0);
    let at = rect.shrink2(Vec2::new(page::MARGIN, 0.0));
    if add_transform_button(ui, at, on) {
        if let Some(li) = li {
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                edit::add_additional_transform(l, "");
                l.expanded = true;
            });
        }
    }
}

/// "+ Add Additional Transform", in its own colours.
fn add_transform_button(ui: &mut egui::Ui, at: Rect, on: bool) -> bool {
    let response = ui.interact(at, ui.scope_id().with("add transform"), if on { Sense::click() } else { Sense::hover() });
    let (fill, border, ink) = if !on {
        (0x1E2028, 0x2B2D38, 0x555A6E)
    } else if response.is_pointer_button_down_on() {
        (0x1E2028, 0x2D8CFF, 0xFFFFFF)
    } else if response.hovered() {
        (0x323644, 0x555A70, 0xFFFFFF)
    } else {
        (0x262933, 0x3A3E4E, 0xD4D7E2)
    };
    if theme::classic() {
        let at = Rect::from_center_size(at.center(), Vec2::new(at.width(), at.height().min(22.0)));
        theme::button_face(ui.painter(), at, theme::Press { on: false, hovered: on && response.hovered(), down: response.is_pointer_button_down_on() });
        ui.painter().text(at.center(), Align2::CENTER_CENTER, "+ Add Additional Transform", FontId::proportional(11.0), if on { theme::TEXT() } else { theme::two(0, 0x7A7A7A) });
    } else {
        ui.painter().rect(at, 4.0, hex(fill), Stroke::new(1.0, hex(border)), StrokeKind::Inside);
        ui.painter().text(at.center(), Align2::CENTER_CENTER, "+ Add Additional Transform", theme::semibold(11.0), hex(ink));
    }
    response.on_hover_text("Add an additional stacked transform (Transform 2, 3...) to this layer").clicked()
}

// ---- Shape Settings ---------------------------------------------------------------

/// A keyframed number of Shape Settings: name, property, range, step, unit and
/// the shapes that have it (none named: every one).
type ShapeNumber = (&'static str, usize, f64, f64, f64, &'static str, &'static [&'static str]);

const ROUND: &[&str] = &["rect", "circle"];
const POINTED: &[&str] = &["polygon", "star"];
const ANY: &[&str] = &[];

const GEOMETRY: [ShapeNumber; 7] = [
    ("Width", slot::SHAPE_WIDTH, 0.01, 100000.0, 1.0, " px", ROUND),
    ("Height", slot::SHAPE_HEIGHT, 0.01, 100000.0, 1.0, " px", ROUND),
    ("Roundness", slot::SHAPE_ROUNDNESS, 0.0, 100000.0, 1.0, "", &["rect", "polygon", "star"]),
    ("Points", slot::SHAPE_POINTS, 1.0, 1000.0, 1.0, "", POINTED),
    ("Outer Radius", slot::OUTER_RADIUS, 0.01, 100000.0, 1.0, " px", POINTED),
    ("Inner Radius", slot::INNER_RADIUS, 0.0, 100000.0, 1.0, " px", &["star"]),
    ("Path Rotation", slot::PATH_ROTATION, -3600.0, 3600.0, 0.1, "", POINTED),
];

/// The modifiers' settings as their folds show them (shapemods.rs): the
/// setting, its short name under its modifier's heading, its range, step
/// and unit.
const MODIFIER_SETTINGS: [(usize, &str, f64, f64, f64, &str); 22] = [
    (slot::SHAPE_PUCKER_BLOAT, "Amount", -200.0, 200.0, 1.0, " %"),
    (slot::SHAPE_ZIG_ZAG_SIZE, "Size", -1000.0, 1000.0, 1.0, " px"),
    (slot::SHAPE_ZIG_ZAG_RIDGES, "Ridges", 0.0, 100.0, 0.5, ""),
    (slot::SHAPE_TWIST, "Angle", -3600.0, 3600.0, 1.0, "\u{00B0}"),
    (slot::SHAPE_ROUND_CORNERS, "Radius", 0.0, 100000.0, 1.0, " px"),
    (slot::SHAPE_WIGGLE_SIZE, "Size", 0.0, 1000.0, 1.0, " px"),
    (slot::SHAPE_WIGGLE_DETAIL, "Detail", 0.0, 100.0, 0.5, ""),
    (slot::SHAPE_WIGGLE_SPEED, "Speed", 0.0, 100.0, 0.1, " /s"),
    (slot::SHAPE_WIGGLE_SEED, "Seed", 0.0, 100000.0, 1.0, ""),
    (slot::SHAPE_OFFSET_PATH, "Amount", -1000.0, 1000.0, 1.0, " px"),
    (slot::SHAPE_TRIM_START, "Start", 0.0, 100.0, 0.1, " %"),
    (slot::SHAPE_TRIM_END, "End", 0.0, 100.0, 0.1, " %"),
    (slot::SHAPE_TRIM_OFFSET, "Offset", -360.0, 360.0, 0.1, "\u{00B0}"),
    (slot::SHAPE_DASH, "Dash", 0.0, 100000.0, 0.5, " px"),
    (slot::SHAPE_DASH_GAP, "Gap", 0.0, 100000.0, 0.5, " px"),
    (slot::SHAPE_DASH_OFFSET, "Offset", -100000.0, 100000.0, 0.5, " px"),
    (slot::SHAPE_TAPER_START_LENGTH, "Start Length", 0.0, 100.0, 0.5, " %"),
    (slot::SHAPE_TAPER_END_LENGTH, "End Length", 0.0, 100.0, 0.5, " %"),
    (slot::SHAPE_TAPER_START_WIDTH, "Start Width", 0.0, 100.0, 0.5, " %"),
    (slot::SHAPE_TAPER_END_WIDTH, "End Width", 0.0, 100.0, 0.5, " %"),
    (slot::SHAPE_TAPER_START_EASE, "Start Ease", 0.0, 100.0, 0.5, " %"),
    (slot::SHAPE_TAPER_END_EASE, "End Ease", 0.0, 100.0, 0.5, " %"),
];

const EXTRUDE: [ShapeNumber; 4] = [
    ("Extrude Depth", slot::EXTRUDE_DEPTH, 0.0, 100000.0, 1.0, " px", ANY),
    ("Extrude Shade", slot::EXTRUDE_SHADE, 0.0, 100.0, 1.0, " %", ANY),
    ("Extrude Bevel", slot::EXTRUDE_BEVEL, 0.0, 100000.0, 1.0, " px", ANY),
    ("Extrude Bevel Roundness", slot::EXTRUDE_BEVEL_ROUND, 0.0, 100.0, 1.0, " %", ANY),
];

/// The modifiers in use, as the Timeline lists them (shapemods.rs): each a
/// fold of its own, in the order the outline goes through them -- its
/// picture, its name, what it is set to while folded, an eye that switches
/// it off with its settings kept, its menu on a right-click -- and Add.
fn modifier_folds(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    use wavy_render::modifiers::{self as mods, MODIFIERS};
    let Some(li) = li else { return };
    let l = s.scene.layers[li].clone();
    let t = s.scene.frame - l.start;
    for m in MODIFIERS.iter().filter(|m| mods::in_use(&l, m)) {
        let (open, off) = (mods::is_open(&l, m.id), mods::is_off(&l, m.id));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), small::pick(30.0, 20.0)), Sense::hover());
        let at = Rect::from_min_max(Pos2::new(rect.left() + page::MARGIN, rect.top()), Pos2::new(rect.right() - page::MARGIN, rect.bottom()));
        let salt = ui.scope_id().with(("modifier fold", li, m.id));
        let eye_at = Pos2::new(at.right() - 8.0, at.center().y);
        let heading = ui.interact(Rect::from_min_max(at.min, Pos2::new(eye_at.x - 10.0, at.max.y)), salt.with("heading"), Sense::click());
        let ink = hex(if off {
            0x5A5E70
        } else if heading.hovered() {
            0xE6E9F0
        } else {
            0x8C93A7
        });
        params::buttons::triangle(ui.painter(), Pos2::new(at.left() + 5.0, at.center().y + 0.5), open, ink);
        let picture = hex(crate::shapemods::tint(m.id));
        crate::shapemods::icon(ui.painter(), m.id, Pos2::new(at.left() + 22.0, at.center().y), if off { picture.gamma_multiply(0.35) } else { picture });
        let (font_id, extra_letter_spacing) = theme::pick((FontId::proportional(11.0), 0.0), (theme::semibold(10.0), 0.8));
        let format = egui::TextFormat { font_id, color: ink, extra_letter_spacing, ..Default::default() };
        let name = ui.painter().layout_job(egui::text::LayoutJob::single_section(theme::heading(m.name), format));
        let name_right = at.left() + 34.0 + name.size().x;
        ui.painter().galley(Pos2::new(at.left() + 34.0, at.center().y - name.size().y / 2.0), name, ink);
        if !open {
            // What it is set to, where the page has room for it.
            let said = crate::shapemods::summary(&l, m, t);
            let said = if off { format!("off \u{b7} {said}") } else { said };
            let colour = hex(if off { 0x50546A } else { 0x7A7A94 });
            let said = ui.painter().layout_no_wrap(said, FontId::proportional(10.5), colour);
            let left = eye_at.x - 14.0 - said.size().x;
            if left >= name_right + 12.0 {
                ui.painter().galley(Pos2::new(left, at.center().y - said.size().y / 2.0), said, colour);
            }
        }
        crate::tlpaint::eye(ui.painter(), eye_at.x, eye_at.y, !off);
        let eye = ui.interact(small::reach(Rect::from_center_size(eye_at, Vec2::splat(15.0))), salt.with("eye"), Sense::click());
        if eye.on_hover_text(if off { "Switch the modifier on" } else { "Switch the modifier off (its settings kept)" }).clicked() {
            crate::shapemods::switch(s, li, m.id);
        }
        let heading = heading.on_hover_text(m.what).on_hover_cursor(egui::CursorIcon::PointingHand);
        if heading.clicked() {
            // Folded or opened here and in the Timeline alike.
            crate::shapemods::toggle_open(Arc::make_mut(&mut s.scene.layers[li]), m.id);
            s.dirty = true;
        }
        heading.held_menu(|ui| crate::shapemods::menu(ui, s, li, &Wtf8::from(m.id)));
        if open {
            ui.add_space(4.0);
            let top = ui.cursor().top();
            for &(p, _) in m.settings {
                let Some(&(_, name, least, most, step, unit)) = MODIFIER_SETTINGS.iter().find(|row| row.0 == p) else { continue };
                let spec = Num::new(least, most).step(step).decimals(if step < 1.0 { 2 } else { 0 }).suffix(unit);
                // Still set while it is off, as in the Timeline.
                property(ui, s, Some(li), Line::new(name).group(true).on(true), p, &spec);
            }
            ui.add_space(1.0);
            params::rows::form_guide(ui, top - 2.0, ui.cursor().top());
        }
        ui.add_space(8.0);
    }
    // Add: what is not on yet, each with what it does.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), small::pick(28.0, 20.0)), Sense::hover());
    let at = Pos2::new(rect.left() + page::MARGIN, rect.center().y);
    let hit = ui.interact(Rect::from_min_size(Pos2::new(at.x - 2.0, rect.top()), Vec2::new(110.0, rect.height())), ui.scope_id().with(("add modifier", li)), Sense::click());
    if theme::classic() {
        let button = Rect::from_min_size(Pos2::new(at.x, rect.top()), Vec2::new(98.0, rect.height()));
        theme::button_face(ui.painter(), button, theme::Press { on: false, hovered: hit.hovered(), down: hit.is_pointer_button_down_on() });
        ui.painter().text(button.center(), Align2::CENTER_CENTER, "+ Add Modifier", FontId::proportional(11.0), theme::TEXT());
    } else {
        ui.painter().text(at, Align2::LEFT_CENTER, "+ Add Modifier", FontId::proportional(11.0), hex(if hit.hovered() { 0x6CB6FF } else { 0x2D8CFF }));
    }
    let hit = hit.on_hover_text("Put a modifier on the shape: they work on the outline in the order listed");
    egui::Popup::menu(&hit).show(|ui| small::pushed(ui, |ui| crate::shapemods::add_menu(ui, s, li, &l)));
    ui.add_space(8.0);
}

fn shape_numbers(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, rows: &[ShapeNumber], kind: &str) {
    for &(name, index, least, most, step, unit, kinds) in rows {
        if !kinds.is_empty() && !kinds.contains(&kind) {
            continue;
        }
        let spec = Num::new(least, most).step(step).decimals(if step < 1.0 { 2 } else { 0 }).suffix(unit);
        property(ui, s, li, Line::new(name).group(true).on(li.is_some()), index, &spec);
    }
}

fn shape_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    let li = li.filter(|&i| Tab::Shape.fits(&s.scene.layers[i]));
    let l = shown(s, li);
    let on = li.is_some();
    let kind = if on { String::from_utf8_lossy(wavy_render::generator_kind(&l)).into_owned() } else { "rect".into() };
    let path = kind == "path";
    page::title(ui, "Shape Settings", 0x8E94A4);
    let at = Line::new("Type").room(ui, 18.0);
    if on {
        let name = match kind.as_str() {
            "rect" => "Rectangle",
            "circle" => "Ellipse",
            "polygon" => "Polygon",
            "star" => "Star",
            _ => "Pen Path",
        };
        page::words(ui, Pos2::new(at.left(), at.center().y), name, theme::semibold(11.0), 0.0, hex(0x2D8CFF));
    }
    let tip = if path { "Close or open the Pen path" } else { "Generated shapes are always closed" };
    switch(ui, s, li.filter(|_| path), Line::new("Closed path").tip(tip).on(path), l.shape_closed, |l, v| {
        l.shape_closed = v;
        if !v {
            l.shape_fill = false;
        }
    });
    switch(ui, s, li, Line::new("Enable fill").on(on && l.shape_closed), l.shape_fill, |l, v| l.shape_fill = v && l.shape_closed);
    ui.add_space(5.0);
    fold(ui, s, "Appearance & Geometry", "Appearance Geometry", true, |ui, s| {
        let line = |name: &'static str| Line::new(name).group(true);
        let closed = on && l.shape_closed;
        colour(ui, s, li, line("Fill Color").on(closed), "Shape Fill Color", l.color, |l, c| {
            l.color = c;
            l.shape_fill = true;
        });
        colour(ui, s, li, line("Stroke Color").on(on), "Shape Stroke Color", l.stroke_color, |l, c| l.stroke_color = c);
        let width = Num::new(0.0, 1000.0).step(0.1).decimals(2).suffix(" px");
        field(ui, s, li, line("Stroke Width").on(on), l.stroke_width, &width, |l, v| l.stroke_width = v);
        let tip = if l.shape_closed { "Stroke alignment" } else { "Open paths always use a centered stroke" };
        let mut align = l.stroke_mode.clamp(0, 2) as usize;
        let e = page::choice(ui, line("Stroke Align").tip(tip).on(closed), &mut align, &["Inside", "Outside", "Center"], &[]);
        if let Some(li) = li {
            params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).stroke_mode = align as i32);
        }
        let mut cap = l.shape_stroke_cap.clamp(0, 1) as usize;
        let tip = "Choose a rounded or flat end for an open or trimmed path";
        let e = page::choice(ui, line("Line Cap").tip(tip).on(on && l.stroke_width > 0.0), &mut cap, &["Round", "Flat"], &[]);
        if let Some(li) = li {
            params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).shape_stroke_cap = cap as i32);
        }
        shape_numbers(ui, s, li, &GEOMETRY, &kind);
        if path {
            page::hint(ui, "Use the Pen tool to edit this path's points.", true);
        }
    });
    modifier_folds(ui, s, li);
    fold(ui, s, "3D Extrude", "3D Extrude", false, |ui, s| shape_numbers(ui, s, li, &EXTRUDE, &kind));
}

// ---- Mask Settings ------------------------------------------------------------------

fn set_mask(s: &mut State, li: usize, k: usize, change: impl FnOnce(&mut Object)) {
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let Some(mut mask) = l.masks.get(k).and_then(Json::as_object).cloned() else { return };
    change(&mut mask);
    l.masks[k] = Json::Object(mask);
}

/// changeMask: the number on the mask, and on its curve once it has one --
/// keyed, a key at the playhead.
fn set_mask_number(s: &mut State, li: usize, k: usize, key: &str, value: f64) {
    let frame = s.scene.frame;
    set_mask(s, li, k, |m| m.insert(key, Json::Double(value)));
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let Some(curve) = l.find_extra(&format!("Mask/{k}/{key}").into()) else { return };
    let t = frame - l.start;
    let value = if key == "opacity" { value / 100.0 } else { value };
    if let Some(p) = l.at_mut(curve) {
        if p.keys.is_empty() {
            p.base = value;
        } else {
            p.keys.edit(|list| keys::set(list, t, value));
        }
    }
}

fn mask_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    let li = li.filter(|&i| Tab::Mask.fits(&s.scene.layers[i]));
    let l = shown(s, li);
    let on = li.is_some();
    page::title(ui, "Mask Settings", 0x9090A8);
    let p = &mut s.drawers.properties;
    if on && p.mask_layer != l.id {
        p.mask_layer = l.id.clone();
        p.mask = 0;
    }
    let count = if on { l.masks.len() } else { 0 };
    p.mask = p.mask.min(count.saturating_sub(1));
    let k = p.mask;
    let mask: Object = if on { l.masks.get(k).and_then(Json::as_object).cloned().unwrap_or_default() } else { Object::default() };
    let names: Vec<String> = l.masks.iter().take(count).enumerate().map(|(n, m)| {
        let name = m.as_object().map(|o| o.text("name").to_string()).unwrap_or_default();
        if name.is_empty() { format!("Mask {}", n + 1) } else { name }
    }).collect();
    let mut chosen = k;
    page::choice(ui, Line::new("Mask").on(on), &mut chosen, &names, &[]);
    s.drawers.properties.mask = chosen;

    for (name, tip, key, initially) in [
        ("Enabled", "", "enabled", true),
        ("Inverted", "", "inverted", false),
        ("RotoBezier", "The handles worked out from the points: a smooth curve through them, kept so as they move", "rotoBezier", false),
    ] {
        let mut v = on && mask.bool_or(key, initially);
        let e = page::check(ui, Line::new(name).tip(tip).on(on), &mut v);
        if let Some(li) = li {
            params::apply(s, e, |s| {
                set_mask(s, li, k, |m| {
                    m.insert(key, Json::Bool(v));
                    wavy_render::maskshapes::bake_roto_bezier(m);
                });
            });
        }
    }
    for (name, key, least, most, step, decimals, unit, initially) in [
        ("Expansion", "expansion", -10000.0, 10000.0, 0.25, 2, " px", 0.0),
        ("Feather", "feather", 0.0, 10000.0, 0.25, 2, " px", 0.0),
        ("Opacity", "opacity", 0.0, 100.0, 1.0, 1, " %", 100.0),
    ] {
        let mut v = mask.double_or(key, initially);
        let spec = Num::new(least, most).step(step).decimals(decimals).suffix(unit);
        let e = page::number(ui, Line::new(name).on(on), &mut v, &spec);
        if let Some(li) = li {
            params::apply(s, e, |s| set_mask_number(s, li, k, key, v));
        }
    }
    ui.add_space(5.0);
    if page::wide_button(ui, "Delete Mask", "", on, false, 26.0) {
        if let Some(li) = li {
            s.change(|scene| edit::remove_layer_mask(Arc::make_mut(&mut scene.layers[li]), k));
            s.drawers.properties.mask = k.min(count.saturating_sub(2));
        }
    }
    ui.add_space(8.0);
    page::hint(ui, "Expansion grows or contracts the mask boundary. Feather softens that boundary while keeping the layer's effects reusable.", false);
}

// ---- Repeater -----------------------------------------------------------------------

/// How far from one copy to the next, or one row, on one line as the Timeline writes a
/// Position: across, down, and into the depth where the layer has one.
fn steps(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, name: &'static str, (live, deep): (bool, bool), values: [f64; 3], of: impl FnOnce(&mut Layer) -> [&mut f64; 3]) {
    let px = Num::new(-100000.0, 100000.0).decimals(1);
    let axes = [px.tip("Position X"), px.tip("Position Y"), px.tip("Position Z")];
    let mut values = values[..if deep { 3 } else { 2 }].to_vec();
    let at = Line::new(name).on(live).room(ui, 18.0);
    let done = page::values(ui, at, ("repeater", name), live, &mut values, &axes, None);
    if let Some(li) = li {
        params::apply(s, done.edit, |s| *of(Arc::make_mut(&mut s.scene.layers[li]))[done.which] = values[done.which]);
    }
}

fn repeater_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    let li = li.filter(|&i| Tab::Repeater.fits(&s.scene.layers[i]));
    let l = shown(s, li);
    let on = li.is_some();
    page::title(ui, "Repeater", 0x9090A8);
    switch(ui, s, li, Line::new("Enable repeater").on(on), l.repeater_enabled, |l, v| l.repeater_enabled = v);
    let live = on && l.repeater_enabled;
    let line = |name: &'static str| Line::new(name).on(live);
    let whole = Num::new(1.0, 1000.0).decimals(0);
    field(ui, s, li, line("Copies"), f64::from(l.repeater_copies), &whole, |l, v| l.repeater_copies = v.round().clamp(1.0, 1000.0) as i32);
    let offset = Num::new(-1000.0, 1000.0).step(0.1);
    field(ui, s, li, line("Offset"), l.repeater_offset, &offset, |l, v| l.repeater_offset = v);
    let position = [l.repeater_position_x, l.repeater_position_y, l.repeater_position_z];
    steps(ui, s, li, "Position", (live, l.three_d), position, |l| [&mut l.repeater_position_x, &mut l.repeater_position_y, &mut l.repeater_position_z]);
    let size = Num::new(0.01, 10000.0).step(0.1).shown(1).suffix(" %");
    field(ui, s, li, line("Scale"), l.repeater_scale, &size, |l, v| l.repeater_scale = v);
    let turn = Num::new(-36000.0, 36000.0).step(0.1).angle();
    field(ui, s, li, line("Rotation"), l.repeater_rotation, &turn, |l, v| l.repeater_rotation = v);
    switch(ui, s, li, line("Spiral"), l.repeater_spiral, |l, v| l.repeater_spiral = v);
    let rows = Num::new(1.0, f64::from(repeated_beside(l.repeater_copies))).decimals(0);
    field(ui, s, li, line("Rows").tip("So many times all of the copies, one row beside another"), f64::from(l.repeater_rows), &rows, |l, v| l.repeater_rows = v.round() as i32);
    let several = live && l.repeater_rows > 1;
    let position = [l.repeater_row_x, l.repeater_row_y, l.repeater_row_z];
    steps(ui, s, li, "Row Position", (several, l.three_d), position, |l| [&mut l.repeater_row_x, &mut l.repeater_row_y, &mut l.repeater_row_z]);
    let frames = Num::new(-100000.0, 100000.0).shown(1).suffix(" frames");
    let tip = "How many frames later each copy runs than the one before it: its keys, its effects, all that moves in it";
    field(ui, s, li, line("Time Offset").tip(tip), l.repeater_time_offset, &frames, |l, v| l.repeater_time_offset = v);
    field(ui, s, li, line("Row Time Offset").on(several).tip("The same from one row to the next"), l.repeater_row_time_offset, &frames, |l, v| l.repeater_row_time_offset = v);
    let late = live && (l.repeater_time_offset != 0.0 || (several && l.repeater_row_time_offset != 0.0));
    let tip = "Of a layer that repeats what it does every so many frames: all the copies are there from its first frame on. At 0 each begins when its turn comes";
    field(ui, s, li, line("Time Loop").on(late).tip(tip), l.repeater_time_loop, &Num::new(0.0, 100000.0).shown(1).suffix(" frames"), |l, v| l.repeater_time_loop = v);
    ui.add_space(5.0);
    page::hint(
        ui,
        "Each copy adds the Position and Rotation values, each row the Row Position. Scale is compounded from one copy to the next. Time Offset has each copy do what the one before it does, so many frames later. Spiral carries each copy's rotation and scale into the next one's offset too, so a straight Position curls into a spiral -- a helix once Position Z and 3D are on -- instead of a row.",
        false,
    );
}

// ---- Lens ---------------------------------------------------------------------------

/// The lenses of the list: focal length on a 36 mm frame, and what it is.
const LENSES: [(f64, &str); 17] = [
    (8.0, "Fisheye"), (14.0, "Ultra Wide"), (16.0, "Ultra Wide"), (20.0, "Wide"), (24.0, "Wide"), (28.0, "Wide"),
    (35.0, "Wide Normal"), (40.0, "Normal"), (50.0, "Normal"), (65.0, "Short Tele"), (85.0, "Portrait"),
    (100.0, "Portrait"), (135.0, "Telephoto"), (200.0, "Telephoto"), (300.0, "Super Tele"), (400.0, "Super Tele"),
    (600.0, "Super Tele"),
];
const STOPS: [f64; 12] = [1.2, 1.4, 1.8, 2.0, 2.8, 4.0, 5.6, 8.0, 11.0, 16.0, 22.0, 32.0];

/// The degrees a lens of `focal` mm takes in across a `sensor` mm side.
fn angle_of_view(focal: f64, sensor: f64) -> f64 {
    2.0 * (sensor / (2.0 * focal.max(1e-6))).atan().to_degrees()
}

/// applyFocalLength: millimetres are the control, Zoom what the projection
/// reads, referenced to a 36 mm wide frame.
fn set_focal(scene: &mut Scene, li: usize, focal: f64) {
    let width = f64::from(scene.width);
    let l = Arc::make_mut(&mut scene.layers[li]);
    l.lens_focal_length = focal;
    l.p[slot::CAMERA_ZOOM].base = (focal * width / 36.0).max(1.0);
}

/// cameraPlaneDistance: how far ahead of the camera the plane of the flat
/// layers is.
fn plane_distance(scene: &Scene, camera: usize) -> f64 {
    Frames::new(scene).world_matrix(camera, scene.frame).inverted().map_or(0.0, |view| f64::from(view.map([0.0; 3])[2]))
}

fn lens_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    let li = li.filter(|&i| Tab::Lens.fits(&s.scene.layers[i]));
    let l = shown(s, li);
    let on = li.is_some();
    page::title(ui, "Lens", 0x9090A8);

    let focal = l.lens_focal_length;
    let lenses: Vec<String> = LENSES
        .iter()
        .map(|&(mm, what)| format!("{mm} mm - {what} ({:.1}\u{00B0})", angle_of_view(mm, 36.0)))
        .chain(std::iter::once("Custom".to_string()))
        .collect();
    let now = LENSES.iter().position(|(mm, _)| (mm - focal).abs() <= 0.5).unwrap_or(LENSES.len());
    let mut lens = now;
    page::choice(ui, Line::new("Lens").on(on), &mut lens, &lenses, &[]);
    if let (Some(li), Some(&(mm, _))) = (li, LENSES.get(lens).filter(|_| lens != now)) {
        s.change(|scene| set_focal(scene, li, mm));
    }
    let mut length = focal;
    let e = page::number(ui, Line::new("Focal Length").on(on), &mut length, &Num::new(1.0, 2000.0).decimals(0).suffix(" mm"));
    if let Some(li) = li {
        params::apply(s, e, |s| set_focal(&mut s.scene, li, length));
    }
    let tall = 36.0 * f64::from(s.scene.height) / f64::from(s.scene.width.max(1));
    let seen = if on { format!("{:.1}\u{00B0} wide, {:.1}\u{00B0} tall", angle_of_view(focal, 36.0), angle_of_view(focal, tall)) } else { String::new() };
    page::readout(ui, Line::new("Angle of View"), &seen);

    let aimable: Vec<(Wtf8, String)> = s.scene.layers.iter().filter(|o| on && camera::can_keep_aimed_at(&l, o)).map(|o| (o.id.clone(), o.name.to_string())).collect();
    let tip = "Keep the camera looking at this layer wherever it or the camera goes; Rotation turns it on top";
    if let (Some(id), Some(li)) = (layer_choice(ui, Line::new("Keep Aimed at").tip(tip).on(on), &l.aim_at_id(), "Nothing", &aimable), li) {
        crate::cameracmds::set_keep_aimed(s, &[li], &id);
    }

    switch(ui, s, li, Line::new("Enable Depth of Field").on(on), l.dof_enabled, |l, v| l.dof_enabled = v);
    let depth = on && l.dof_enabled;
    if let Some(li) = li.filter(|_| depth) {
        focus_rows(ui, s, li, &l);
    }
    ui.add_space(6.0);
    page::hint(
        ui,
        "Focal Length is millimetres over a 36mm full-frame sensor, so a lens picked here frames what the same lens frames on a camera. Depth of Field then works the optics through: a layer at Focus Distance is sharp, and everything else softens by the circle of confusion its own depth earns at that f-stop -- f/1.4 opens the background right up, f/16 brings nearly all of it back.",
        false,
    );
    if let Some(li) = li.filter(|_| depth) {
        blur_rows(ui, s, li, &l);
    }
    fog_rows(ui, s, li, &l);
}

/// Aperture, Focus Distance and Follow Focus, with Depth of Field on.
fn focus_rows(ui: &mut egui::Ui, s: &mut State, li: usize, l: &Layer) {
    let stops: Vec<String> = STOPS.iter().map(|&v| if v < 10.0 { format!("f/{v:.1}") } else { format!("f/{v:.0}") }).collect();
    let mut stop = (0..STOPS.len()).min_by(|&a, &b| (STOPS[a] - l.dof_f_stop).abs().total_cmp(&(STOPS[b] - l.dof_f_stop).abs())).unwrap_or(0);
    let e = page::choice(ui, Line::new("Aperture"), &mut stop, &stops, &[]);
    params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).dof_f_stop = STOPS[stop].max(0.5));

    // Its keyframe icon, the distance, and the button that fills it in.
    let at = Line::new("Focus Distance").room(ui, 22.0);
    let following = !l.dof_follow_id.is_empty();
    let mut distance = Frames::new(&s.scene).focus_distance(li, s.scene.frame);
    let key = keying::of_curves(l, &[camera::FOCUS_CURVE.into()], "Animate Focus Distance");
    let watch = Rect::from_min_size(Pos2::new(at.left(), at.center().y - 8.0), Vec2::splat(16.0));
    let mut inside = page::place(ui, watch, "focus key", !following);
    let press = rows::key_icon(&mut inside, watch, key, "Focus Distance");
    keying::press(s, li, press, "Focus Distance", &[(camera::FOCUS_CURVE.into(), distance)], |l, v| l.dof_focus_distance = v[0]);
    let number = Rect::from_min_size(Pos2::new(at.left() + 22.0, at.center().y - 9.0), Vec2::new(96.0, 18.0));
    let spec = Num::new(1.0, 1e6).decimals(0).suffix(" px");
    let spec = if key.expression == rows::Expression::On { spec.ink(rows::EXPRESSION) } else { spec };
    let e = page::number_in(ui, number, "focus distance", !following, &mut distance, &spec);
    params::apply(s, e, |s| camera::set_camera_focus(&mut s.scene, li, distance));
    let auto = Rect::from_min_size(Pos2::new(number.right() + 6.0, at.top()), Vec2::new(45.0, 22.0));
    let mut inside = page::place(ui, auto, "focus auto", !following);
    if buttons::push_at(&mut inside, auto, "Auto", "Focus on the plane this camera is pointed at").clicked() {
        // This camera's own distance, whichever camera the viewer looks through.
        let distance = plane_distance(&s.scene, li);
        if distance > 0.0 {
            s.change(|scene| camera::set_camera_focus(scene, li, distance));
        }
    }

    let followed: Vec<(Wtf8, String)> = s.scene.layers.iter().filter(|o| o.kind != "camera" && o.kind != "audio").map(|o| (o.id.clone(), o.name.to_string())).collect();
    if let Some(id) = layer_choice(ui, Line::new("Follow Focus").tip("Keep this layer in focus wherever it goes"), &l.dof_follow_id, "Nothing", &followed) {
        s.change(|scene| {
            // Stopping, the focus stays where the layer had it.
            if id.is_empty() {
                let now = Frames::new(scene).focus_distance(li, scene.frame);
                camera::set_camera_focus(scene, li, now);
            }
            Arc::make_mut(&mut scene.layers[li]).dof_follow_id = id;
        });
    }
}

/// Blur Power, apart from the optics: how much of the softness they give.
fn blur_rows(ui: &mut egui::Ui, s: &mut State, li: usize, l: &Layer) {
    section_heading(ui, "Blur Power");
    let row = page::strip(ui, 20.0);
    let groove = Rect::from_min_max(Pos2::new(row.left() + page::MARGIN, row.top() + 2.0), Pos2::new((row.right() - page::MARGIN - 104.0).max(row.left() + 40.0), row.bottom() - 2.0));
    let mut level = l.dof_blur_level;
    let mut inside = page::place(ui, groove, "blur slider", true);
    let mut e = params::slider(&mut inside, "blur", &mut level, (0.0, 200.0), 5.0, SliderLook::PLAIN);
    let number = Rect::from_min_size(Pos2::new(groove.right() + 8.0, row.top() + 1.0), Vec2::new(96.0, 18.0));
    e.merge(page::number_in(ui, number, "blur level", true, &mut level, &Num::new(0.0, 200.0).decimals(0).suffix(" %")));
    params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).dof_blur_level = level.max(0.0));
    ui.add_space(6.0);
    page::hint(ui, "100% is exactly what the lens gives. Below holds the softness back without changing the f-stop; above pushes it past what the optics ask for.", false);
}

/// Depth Fog: the camera's own, on the lens page whatever Depth of Field does.
fn fog_rows(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let on = li.is_some();
    section_heading(ui, "Depth Fog");
    let row = page::strip(ui, 18.0);
    let at = Rect::from_min_size(Pos2::new(row.left() + page::MARGIN, row.top() + 2.0), Vec2::new(row.width() - 2.0 * page::MARGIN, 14.0));
    let mut inside = page::place(ui, at, "fog on", on);
    let mut fog = l.fog_enabled;
    let e = params::check_words(&mut inside, &mut fog, "Enable Depth Fog", "");
    if let Some(li) = li {
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).fog_enabled = fog);
    }
    if let Some(li) = li.filter(|_| l.fog_enabled) {
        ui.add_space(6.0);
        let px = Num::new(0.0, 1e6).step(10.0).decimals(0).suffix(" px");
        let at = Line::new("Fog Start").room(ui, 22.0);
        let number = Rect::from_min_size(Pos2::new(at.left(), at.center().y - 9.0), Vec2::new(96.0, 18.0));
        let mut start = l.fog_start;
        let e = page::number_in(ui, number, "fog start", true, &mut start, &px);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).fog_start = start);
        let auto = Rect::from_min_size(Pos2::new(number.right() + 6.0, at.top()), Vec2::new(45.0, 22.0));
        let mut inside = page::place(ui, auto, "fog auto", true);
        let tip = "Start the fog at the plane this camera frames, and thicken it to full four times as far";
        if buttons::push_at(&mut inside, auto, "Auto", tip).clicked() {
            let plane = plane_distance(&s.scene, li);
            if plane >= 1.0 {
                s.change(|scene| {
                    let l = Arc::make_mut(&mut scene.layers[li]);
                    (l.fog_start, l.fog_end) = (plane, plane * 4.0);
                });
            }
        }
        field(ui, s, Some(li), Line::new("Fog End"), l.fog_end, &px, |l, v| l.fog_end = v);
        let percent = Num::new(0.0, 100.0).decimals(0).suffix(" %");
        field(ui, s, Some(li), Line::new("Fog Amount"), l.fog_amount, &percent, |l, v| l.fog_amount = v);
        colour(ui, s, Some(li), Line::new("Fog Color"), "Fog Color", l.fog_color, |l, c| l.fog_color = c);
    }
    ui.add_space(6.0);
    page::hint(
        ui,
        "Every 3D layer fades into Fog Color with how far ahead of this camera it is, pixel by pixel: clear nearer than Fog Start, Fog Amount of fog past Fog End, after any light on it.",
        false,
    );
}

// ---- Light --------------------------------------------------------------------------

fn light_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    page::title(ui, "Light", 0x9090A8);
    let Some(li) = li.filter(|&i| Tab::Light.fits(&s.scene.layers[i])) else { return };
    if s.scene.layers[li].kind == "light" {
        lightpanel::lamp(ui, s, li);
    }
    if lightpanel::can_be_lit(&s.scene.layers[li]) {
        lightpanel::surface(ui, s, li);
        crate::projectcmds::section(ui, s, li);
    }
}

// ---- Particles ----------------------------------------------------------------------

/// Where a particle's number lives: with the layer's particle settings, or as
/// one of its keyframed properties.
#[derive(Clone, Copy)]
enum From {
    Setting(&'static str),
    Slot(usize),
}

fn set_setting(s: &mut State, li: usize, key: &str, value: Json) {
    Arc::make_mut(&mut s.scene.layers[li]).particles.insert(key, value);
}

fn particle(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, from: From, (least, most, step): (f64, f64, f64), unit: &str) {
    let spec = Num::new(least, most).step(step).decimals(if step < 1.0 { 2 } else { 0 }).suffix(unit);
    let line = Line::new(name).group(true);
    match from {
        From::Slot(index) => property(ui, s, Some(li), line, index, &spec),
        From::Setting(key) => {
            let mut v = wavy_render::particles::setting(&s.scene.layers[li], key);
            let e = page::number(ui, line, &mut v, &spec);
            params::apply(s, e, |s| set_setting(s, li, key, Json::Double(v)));
        }
    }
}

fn particle_choice(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, key: &str, items: &[&str]) {
    let mut chosen = (wavy_render::particles::setting(&s.scene.layers[li], key).max(0.0) as usize).min(items.len() - 1);
    let e = page::choice(ui, Line::new(name).group(true), &mut chosen, items, &[]);
    params::apply(s, e, |s| set_setting(s, li, key, Json::Integer(chosen as i64)));
}

fn particle_colour(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, key: &str) {
    let stored = Color::from_name(&s.scene.layers[li].particles.text(key).utf16());
    let mut rgba = if stored.valid { stored } else { Color::WHITE }.rgba_f();
    let e = page::swatch(ui, Line::new(name).group(true), &mut rgba, (&format!("Particle {name}"), false));
    params::apply(s, e, |s| set_setting(s, li, key, Json::String(Wtf8::from(to_colour(rgba).name().as_str()))));
}

/// Particle Shape Layer: which layer each particle is, and its colours.
fn sprite_rows(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let others: Vec<(Wtf8, String)> = s
        .scene
        .layers
        .iter()
        .enumerate()
        .filter(|&(i, o)| i != li && !matches!(o.kind.as_bytes(), b"camera" | b"light" | b"effect"))
        .map(|(_, o)| (o.id.clone(), o.name.to_string()))
        .collect();
    let now = s.scene.layers[li].particles.text("spriteLayer");
    let mut chosen = others.iter().position(|(id, _)| *id == now).map_or(0, |i| i + 1);
    let names: Vec<&str> = std::iter::once("None").chain(others.iter().map(|(_, n)| n.as_str())).collect();
    let tip = "Each particle is this layer's picture, its effects on it; turn the layer itself off to see it only as particles";
    let e = page::choice(ui, Line::new("Sprite Layer").tip(tip).group(true), &mut chosen, &names, &[]);
    params::apply(s, e, |s| set_setting(s, li, "spriteLayer", Json::String(if chosen == 0 { Wtf8::new() } else { others[chosen - 1].0.clone() })));
    particle_choice(ui, s, li, "Sprite Colors", "spriteTint", &["Its Own", "Tinted by Particle Color"]);
}

/// Where the Main Transform's locked Scale keeps its Y to X.
const MAIN_SCALE_RATIO: &str = "mainScaleY";

fn particles_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    page::title(ui, "Particles", 0x9090A8);
    let Some(li) = li.filter(|&i| Tab::Particles.fits(&s.scene.layers[i])) else { return };
    let l = s.scene.layers[li].clone();
    let own = l.kind == "particles";
    let emits = wavy_render::particles::emits(&l);
    let mut on = emits;
    let tip = if own { "A particle layer always gives off particles." } else { "Particles over what this layer draws: sparkles on a title, dust off a logo" };
    if page::check(ui, Line::new("Emit Particles").tip(tip).on(!own).bare(), &mut on).changed {
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.particles_on = on;
            // The first time, sparkles over the layer: something to see at once.
            if on && l.particles.is_empty() {
                edit::apply_particle_preset(l, w, h, "Sparkle");
            }
        });
    }
    if !emits {
        return;
    }
    ui.add_space(5.0);
    let row = page::strip(ui, 24.0);
    let at = Rect::from_min_size(Pos2::new(row.left() + page::MARGIN, row.top() + 3.0), Vec2::new((row.width() - 2.0 * page::MARGIN).min(260.0), 18.0));
    let presets: Vec<&str> = std::iter::once("Start from a preset\u{2026}").chain(edit::PARTICLE_PRESETS).collect();
    let mut preset = 0;
    let mut inside = page::place(ui, at, "particle preset", true);
    params::choice_tip(&mut inside, "preset", &mut preset, &presets, "Replaces this layer's particle settings with a ready-made look", &[]);
    if preset > 0 {
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        s.change(|scene| edit::apply_particle_preset(Arc::make_mut(&mut scene.layers[li]), w, h, presets[preset]));
    }
    ui.add_space(8.0);
    fold(ui, s, "Emitter", "Particles Emitter", true, |ui, s| {
        particle_choice(ui, s, li, "Emitter", "emitter", &["Point", "Line", "Box", "Disc", "Ring", "Layer area"]);
        let emitter = wavy_render::particles::setting(&s.scene.layers[li], "emitter") as i64;
        // A point has no size, and a line no height.
        if emitter != 0 && emitter != 5 {
            particle(ui, s, li, "Emitter Width", From::Setting("emitterWidth"), (0.0, 100000.0, 1.0), " px");
        }
        if emitter >= 2 && emitter != 5 {
            particle(ui, s, li, "Emitter Height", From::Setting("emitterHeight"), (0.0, 100000.0, 1.0), " px");
        }
        particle(ui, s, li, "Emission Rate", From::Slot(slot::PARTICLE_RATE), (0.0, 20000.0, 1.0), " /s");
        particle(ui, s, li, "Burst", From::Setting("burst"), (0.0, 20000.0, 1.0), "");
        particle(ui, s, li, "Particle Life", From::Slot(slot::PARTICLE_LIFE), (0.05, 600.0, 0.1), " s");
        particle(ui, s, li, "Life Variance", From::Setting("lifeVariance"), (0.0, 90.0, 1.0), " %");
        particle(ui, s, li, "Pre-roll", From::Setting("preroll"), (0.0, 30.0, 0.5), " s");
        particle(ui, s, li, "Max Particles", From::Setting("maxParticles"), (1.0, 20000.0, 100.0), "");
        particle(ui, s, li, "Seed", From::Setting("seed"), (0.0, 99999.0, 1.0), "");
    });
    let volume = l.three_d && own;
    fold(ui, s, "Motion", "Particles Motion", true, |ui, s| {
        particle(ui, s, li, "Particle Speed", From::Slot(slot::PARTICLE_SPEED), (0.0, 20000.0, 1.0), " px/s");
        particle(ui, s, li, "Speed Variance", From::Setting("speedVariance"), (0.0, 100.0, 1.0), " %");
        particle(ui, s, li, "Direction", From::Slot(slot::PARTICLE_DIRECTION), (-3600.0, 3600.0, 1.0), "\u{00B0}");
        particle(ui, s, li, "Spread", From::Slot(slot::PARTICLE_SPREAD), (0.0, 360.0, 1.0), "\u{00B0}");
        particle(ui, s, li, "Gravity", From::Slot(slot::PARTICLE_GRAVITY), (-20000.0, 20000.0, 1.0), " px/s\u{00B2}");
        particle(ui, s, li, "Wind", From::Slot(slot::PARTICLE_WIND), (-20000.0, 20000.0, 1.0), " px/s\u{00B2}");
        particle(ui, s, li, "Drag", From::Setting("drag"), (0.0, 20.0, 0.1), "");
        particle(ui, s, li, "Turbulence", From::Slot(slot::PARTICLE_TURBULENCE), (0.0, 5000.0, 1.0), " px");
        particle(ui, s, li, "Wobble Speed", From::Setting("turbulenceFrequency"), (0.0, 20.0, 0.05), " /s");
        // In depth, on a 3D particle layer.
        if volume {
            particle(ui, s, li, "Depth", From::Setting("depth"), (0.0, 100000.0, 10.0), " px");
            particle(ui, s, li, "Z Speed", From::Setting("speedZ"), (-20000.0, 20000.0, 1.0), " px/s");
        }
        particle_choice(ui, s, li, "Space", "space", &["World: leaves a trail", "Layer: moves with it"]);
    });
    fold(ui, s, "Look", "Particles Look", true, |ui, s| {
        particle_choice(ui, s, li, "Particle Shape", "shape", &wavy_render::particles::SHAPE_NAMES);
        if wavy_render::particles::shape_of(&s.scene.layers[li]) == wavy_render::particles::LAYER_SHAPE {
            sprite_rows(ui, s, li);
        }
        particle(ui, s, li, "Particle Size", From::Slot(slot::PARTICLE_SIZE), (0.0, 5000.0, 0.5), " px");
        particle(ui, s, li, "Size Variance", From::Setting("sizeVariance"), (0.0, 100.0, 1.0), " %");
        particle(ui, s, li, "Size at End", From::Setting("sizeEnd"), (0.0, 1000.0, 1.0), " %");
        particle(ui, s, li, "Spin", From::Slot(slot::PARTICLE_SPIN), (-36000.0, 36000.0, 1.0), "\u{00B0}/s");
        particle_choice(ui, s, li, "Start Angle", "randomRotation", &["Upright", "Random"]);
        particle_colour(ui, s, li, "Start Color", "colorStart");
        particle_colour(ui, s, li, "End Color", "colorEnd");
        for (name, key) in [("Hue Variance", "colorVariance"), ("Particle Opacity", "opacity"), ("Opacity Variance", "opacityVariance"), ("Fade In", "fadeIn"), ("Fade Out", "fadeOut")] {
            particle(ui, s, li, name, From::Setting(key), (0.0, 100.0, 1.0), " %");
        }
        particle_choice(ui, s, li, "Blend", "blend", &["Normal", "Add (light)"]);
    });
    page::hint(
        ui,
        "Every frame is worked out from time alone, so scrubbing, jumping and rendering on every core give the same picture. Emission Rate, Life, Speed, Direction, Spread, Size, Gravity, Wind, Turbulence and Spin can be keyframed in the timeline under Particles.",
        false,
    );
}

// ---- Tracker ------------------------------------------------------------------------

/// A list `width` wide at least (and 240 at most), for the Tracker's two.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn track_list(ui: &mut egui::Ui, at: Pos2, salt: &str, current: &mut usize, items: &[String], on: bool) -> f32 {
    let room = Rect::from_min_size(at, Vec2::new(240.0, 18.0));
    let mut inside = page::place(ui, room, salt, on);
    params::choice(&mut inside, salt, current, items);
    inside.min_rect().right().max(at.x + 140.0)
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
fn tracker_page(ui: &mut egui::Ui, _s: &mut State, _li: Option<usize>) {
    page::title(ui, "Motion Tracker", 0x9090A8);
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn tracker_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    page::title(ui, "Motion Tracker", 0x9090A8);
    let Some(li) = li.filter(|&i| Tab::Tracker.fits(&s.scene.layers[i])) else { return };
    let busy = s.tracker.busy();
    let points = edit::layer_tracks(&s.scene.layers[li]);
    s.tracker.active = s.tracker.active.min(points.len().saturating_sub(1));
    let active = s.tracker.active;
    let point = points.get(active);
    let left = ui.max_rect().left();
    let margin = left + page::MARGIN;

    // The point the buttons work on.
    ui.add_space(1.0);
    let row = page::strip(ui, 21.0);
    let names: Vec<String> = points.iter().map(|p| p.name.to_string()).collect();
    let mut chosen = active;
    let after = track_list(ui, Pos2::new(margin, row.top() + 1.5), "track point", &mut chosen, &names, !busy && !points.is_empty());
    s.tracker.active = chosen;
    let add = page::button(ui, Pos2::new(after + 8.0, row.top()), "Add Point", "", !busy);
    if add.clicked() {
        crate::tracker::add_point(s);
    }
    if page::button(ui, Pos2::new(add.rect.right() + 8.0, row.top()), "Delete", "", !busy && !points.is_empty()).clicked() {
        crate::tracker::remove_point(s);
    }

    ui.add_space(10.0);
    let on = point.is_some() && !busy;
    let (mut feature, mut search) = point.map_or((8.0, 12.0), |p| (f64::from(p.feature), f64::from(p.search)));
    let tip = "The patch that is followed: big enough to hold some clear detail";
    let mut e = page::number(ui, Line::new("Feature Size").tip(tip).on(on), &mut feature, &Num::new(8.0, 400.0).decimals(0).suffix(" px"));
    let tip = "How far from where it should be the patch is looked for: larger for fast motion";
    e.merge(page::number(ui, Line::new("Search Size").tip(tip).on(on), &mut search, &Num::new(12.0, 1200.0).decimals(0).suffix(" px")));
    params::apply(s, e, |s| crate::tracker::set_sizes(s, li, active, feature as i32, search as i32));

    ui.add_space(5.0);
    let row = page::strip(ui, 23.0);
    let back = page::button(ui, Pos2::new(margin, row.top() + 1.0), "\u{25C0} Track Back", "", on);
    if back.clicked() {
        crate::tracker::start(s, false);
    }
    let forward = page::button(ui, Pos2::new(back.rect.right() + 8.0, row.top() + 1.0), "Track Forward \u{25B6}", "", on);
    if forward.clicked() {
        crate::tracker::start(s, true);
    }
    if page::button(ui, Pos2::new(forward.rect.right() + 8.0, row.top() + 1.0), "Stop", "", busy).clicked() {
        s.tracker.stop();
    }

    ui.add_space(8.0);
    let row = page::strip(ui, 15.0);
    let start = s.scene.layers[li].start;
    let status = match point {
        _ if !s.tracker.status.is_empty() => s.tracker.status.clone(),
        Some(p) if p.samples.len() <= 1 => format!("Placed at frame {}. Track forward or back from here.", p.samples.first().map_or(0.0, |x| x.frame + start)),
        Some(p) => format!(
            "{} frames tracked, {} to {}.",
            p.samples.len(),
            p.samples.first().map_or(0.0, |x| x.frame + start),
            p.samples.last().map_or(0.0, |x| x.frame + start)
        ),
        None => String::new(),
    };
    page::words(ui, Pos2::new(margin, row.center().y), &status, FontId::proportional(11.0), 0.0, hex(0xC8CCD8));

    ui.add_space(8.0);
    let row = page::strip(ui, 20.0);
    page::words(ui, Pos2::new(margin, row.top() + 13.0), "Use the track", theme::bold(10.0), 0.0, hex(0x9090A8));

    // What Apply Motion carries: another layer of the group being edited, or
    // one of the tracked layer's own masks (Track Mask).
    let mut targets: Vec<(Wtf8, String)> = s
        .scene
        .layers
        .iter()
        .enumerate()
        .filter(|&(i, l)| i != li && l.group_id == s.group && !matches!(l.kind.as_bytes(), b"audio" | b"camera" | b"light") && !l.is_structure())
        .map(|(_, l)| (l.id.clone(), l.name.to_string()))
        .collect();
    let mask_names: Vec<String> = s.scene.layers[li]
        .masks
        .iter()
        .enumerate()
        .map(|(m, mask)| mask.as_object().map(|o| o.text("name").to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Mask {}", m + 1)))
        .collect();
    targets.extend(mask_names.iter().enumerate().map(|(m, name)| (Wtf8::from(format!("#mask:{m}").as_str()), format!("{name} (this layer)"))));
    if s.tracker.target.as_ref().is_none_or(|t| !targets.iter().any(|o| o.0 == *t)) {
        s.tracker.target = targets.first().map(|o| o.0.clone());
    }
    ui.add_space(9.0);
    let row = page::strip(ui, 21.0);
    let now = s.tracker.target.as_ref().and_then(|t| targets.iter().position(|o| o.0 == *t)).unwrap_or(0);
    let mut picked = now;
    let names: Vec<String> = targets.iter().map(|o| o.1.clone()).collect();
    let after = track_list(ui, Pos2::new(margin, row.top() + 1.5), "track target", &mut picked, &names, true);
    if picked != now {
        s.tracker.target = targets.get(picked).map(|o| o.0.clone());
    }
    let on_mask: Option<usize> = s.tracker.target.as_ref().and_then(|t| t.to_string().strip_prefix("#mask:").and_then(|n| n.parse().ok()));
    let carried: Option<usize> = s.tracker.target.as_ref().and_then(|t| s.scene.layers.iter().position(|l| l.id == *t));
    let usable = !busy && point.is_some_and(|p| p.samples.len() >= 2);
    let tip = "Keys the chosen layer's Position -- or, for one of this layer's masks, its Mask Offset -- so it rides on the point, keeping where it is now relative to it";
    let apply = page::button(ui, Pos2::new(after + 8.0, row.top()), "Apply Motion", tip, usable && !targets.is_empty()).clicked();

    // The second point: any other of the layer's points, or none.
    if s.tracker.second.is_some_and(|p| p == active || p >= points.len()) {
        s.tracker.second = None;
    }
    let others: Vec<usize> = (0..points.len()).filter(|&p| p != active).collect();
    ui.add_space(7.0);
    let row = page::strip(ui, 27.0);
    page::words(ui, Pos2::new(margin, row.top() + 16.0), "With", FontId::proportional(11.0), 0.0, hex(0xC8CCD8));
    let can_pair = usable && on_mask.is_none() && !others.is_empty();
    let at = Rect::from_min_size(Pos2::new(left + 42.0, row.top() + 10.0), Vec2::new(112.0, 18.0));
    let mut inside = page::place(ui, at, "track with", can_pair);
    let mut choices = vec!["None".to_string()];
    choices.extend(others.iter().map(|&p| points[p].name.to_string()));
    let mut chosen = s.tracker.second.and_then(|p| others.iter().position(|&o| o == p)).map_or(0, |i| i + 1);
    let tip = "A second point: Apply Motion then turns and scales the layer as the line between the two points turns and stretches, as if it were laid on both";
    params::choice_tip(&mut inside, "track with", &mut chosen, &choices, tip, &[]);
    s.tracker.second = chosen.checked_sub(1).and_then(|i| others.get(i).copied());
    let paired = can_pair && s.tracker.second.is_some();
    for (words, x, tip) in [("Turn", 161.0, "Key Rotation as the line between the two points turns"), ("Scale", 208.0, "Key Scale as the line between the two points grows and shrinks")] {
        let at = Rect::from_min_size(Pos2::new(left + x, row.top() + 8.0), Vec2::new(46.0, 14.0));
        let mut inside = page::place(ui, at, words, paired);
        let off = if words == "Turn" { &mut s.tracker.no_turn } else { &mut s.tracker.no_scale };
        let mut checked = !*off;
        params::check_words(&mut inside, &mut checked, words, tip);
        *off = !checked;
    }

    if apply {
        if let Some(p) = point {
            let frame = s.scene.frame;
            if let Some(mask) = on_mask {
                let keys = s.change(|scene| wavy_script::tracking::apply_track_to_mask(scene, li, p, mask, frame));
                let name = mask_names.get(mask).map_or("The mask", String::as_str);
                s.tracker.status = format!("{name} now follows {}: {keys} Mask Offset keys.", p.name);
            } else if let Some(target) = carried {
                let pair = s.tracker.second.filter(|_| paired).and_then(|i| points.get(i));
                let (mut turn, mut scale) = (pair.is_some() && !s.tracker.no_turn, pair.is_some() && !s.tracker.no_scale);
                let keys = s.change(|scene| wavy_script::tracking::apply_track_to_pair(scene, li, p, target, frame, pair, turn, scale));
                let after = &s.scene.layers[target];
                // What was keyed: the pair may lie on one spot where the turn
                // is chosen, and then there is no line to follow.
                turn = turn && !after.p[slot::ROTATION].keys.is_empty();
                scale = scale && !after.p[slot::SCALE_X].keys.is_empty();
                let what = match (turn, scale) {
                    (true, true) => "Position, Rotation and Scale",
                    (true, false) => "Position and Rotation",
                    (false, true) => "Position and Scale",
                    _ => "Position",
                };
                let with = pair.filter(|_| turn || scale).map(|b| format!(" and {}", b.name)).unwrap_or_default();
                s.tracker.status = format!("{} now follows {}{with}: {keys} {what} keys.", after.name, p.name);
            }
        }
    }

    ui.add_space(8.0);
    let row = page::strip(ui, 21.0);
    let flat = !s.scene.layers[li].three_d;
    let tip = "Keys this layer's Anchor so the point holds still on screen";
    let stabilize = page::button(ui, Pos2::new(margin, row.top()), "Stabilize This Layer", tip, usable && flat);
    if stabilize.clicked() {
        if let Some(p) = point {
            let frame = s.scene.frame;
            let keys = s.change(|scene| wavy_script::tracking::stabilize_with_track(scene, li, p, frame));
            s.tracker.status = if keys > 0 { format!("Stabilized on {}: {keys} Anchor keys, Position held.", p.name) } else { "A 3D layer cannot be stabilized this way.".into() };
        }
    }
    let corners = points.iter().take(4).filter(|p| p.samples.len() >= 2).count();
    let can_pin = !busy && corners == 4 && on_mask.is_none() && carried.is_some() && crate::surfacecmds::corner_pin_loaded(s);
    let tip = "Lays the chosen layer onto four points with Corner Pin: points 1 to 4 become its top left, top right, bottom left and bottom right corners -- a screen, a sign, a page replaced";
    if page::button(ui, Pos2::new(stabilize.rect.right() + 8.0, row.top()), "Pin Corners", tip, can_pin).clicked() {
        if let Some(target) = carried {
            // Tried on a copy first, so a pin that cannot be made leaves no undo step.
            let mut trial = s.scene.clone();
            let frames = crate::surfacecmds::pin_corners_to_tracks(s, &mut trial, li, &points, target);
            if frames == 0 {
                s.tracker.status = "The four points were never tracked through the same frames: track them over the same stretch.".into();
            } else {
                let layer = trial.layers[target].clone();
                s.change(|scene| scene.layers[target] = layer);
                let name = s.scene.layers[target].name.to_string();
                s.tracker.status = format!("{name} is pinned to {}, {}, {} and {}: Corner Pin keyed on {frames} frames.", points[0].name, points[1].name, points[2].name, points[3].name);
            }
        }
    }

    ui.add_space(9.0);
    page::hint(
        ui,
        "Put the box on something with clear detail: a corner, a pattern, an edge that turns. Drag it in the viewer to place it, then track. Apply Motion carries another layer, or one of this layer's own masks (Track Mask), with the point from where it stands at this frame -- With a second point it turns and scales too. Pin Corners lays a layer on four points; Stabilize moves this footage so the point stays put.",
        false,
    );
}

// ---- Time ---------------------------------------------------------------------------

/// setVideoSpeed: Time Remap keys that play the footage from where the layer
/// starts in it now to its end at `percent` of its speed.
fn set_speed(s: &mut State, li: usize, percent: f64) {
    if percent.abs() < 0.01 {
        return;
    }
    let fps = f64::from(s.scene.fps.max(1));
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let from = if l.time_remap { l.p[slot::TIME_REMAP].keyed_at(0.0) } else { l.source_offset_ms / 1000.0 };
        let last = (l.duration.ceil() - 1.0).max(1.0);
        l.p[slot::TIME_REMAP].keys.edit(|list| {
            list.clear();
            keys::set(list, 0.0, from);
            keys::set(list, last, from + last / fps * percent / 100.0);
        });
        l.time_remap = true;
    });
}

/// Where in the footage the playhead shows the layer, and how fast there.
fn time_readout(s: &State, li: usize) -> String {
    let l = &s.scene.layers[li];
    let local = s.scene.frame - l.start;
    if local < 0.0 || local >= l.duration {
        return "The playhead is outside this layer.".into();
    }
    let fps = s.scene.fps;
    let frames = Frames::new(&s.scene);
    let at = |t: f64| wavy_media::footage::layer_footage_time(l, &frames, li, t, fps) as f64 / 1e7;
    let now = at(local);
    // The speed coming into this frame on the layer's last one.
    let last = local + 1.0 >= l.duration;
    let other = at(if last { local - 1.0 } else { local + 1.0 });
    let speed = if last { now - other } else { other - now } * f64::from(fps) * 100.0;
    if speed.abs() < 0.05 {
        format!("Showing the footage at {now:.3} s, held here.")
    } else {
        format!("Showing the footage at {now:.3} s, playing at {speed:.0}% here.")
    }
}

fn time_page(ui: &mut egui::Ui, s: &mut State, li: Option<usize>) {
    page::title(ui, "Time", 0x9090A8);
    let Some(li) = li.filter(|&i| Tab::Time.fits(&s.scene.layers[i])) else { return };
    let l = s.scene.layers[li].clone();
    let margin = ui.max_rect().left() + page::MARGIN;

    let row = page::strip(ui, 18.0);
    let at = Rect::from_min_size(Pos2::new(margin, row.top() + 2.0), Vec2::new(row.width() - 2.0 * page::MARGIN, 14.0));
    let mut inside = page::place(ui, at, "time remap", true);
    let mut remap = l.time_remap;
    let tip = "Drive the footage from the Time Remap keyframes in the timeline instead of straight on";
    if params::check_words(&mut inside, &mut remap, "Time Remap", tip).changed {
        let changing: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "video" && s.scene.layers[i].time_remap != remap).collect();
        if !changing.is_empty() {
            s.change(|scene| {
                for i in changing {
                    edit::set_time_remap(scene, i, remap);
                }
            });
        }
    }

    ui.add_space(8.0);
    let row = page::strip(ui, 21.0);
    page::words(ui, Pos2::new(margin, row.center().y), "Speed", FontId::proportional(11.0), 0.0, hex(0xD0D0D0));
    let number = Rect::from_min_size(Pos2::new(margin + 112.0, row.top() + 1.5), Vec2::new(96.0, 18.0));
    let mut speed = s.drawers.properties.speed.unwrap_or(50.0);
    let spec = Num::new(-1000.0, 1000.0).decimals(0).suffix(" %").tip("50% is half speed, 200% double; below zero plays backwards");
    page::number_in(ui, number, "speed", true, &mut speed, &spec);
    s.drawers.properties.speed = Some(speed);
    if page::button(ui, Pos2::new(number.right() + 8.0, row.top()), "Set Speed", "", true).clicked() {
        set_speed(s, li, speed);
    }

    ui.add_space(8.0);
    let row = page::strip(ui, 21.0);
    let tip = "Slow the footage down or speed it up about the playhead or every marker and back again, the picture there kept";
    if page::button(ui, Pos2::new(number.left(), row.top()), "Speed Ramp\u{2026}", tip, true).clicked() {
        crate::dialogs::open_speed_ramp(s);
    }

    ui.add_space(8.0);
    let row = page::strip(ui, 21.0);
    let mut x = margin;
    for (what, text, tip) in [
        ("freeze", "Freeze Frame", "Freeze the entire layer at the current playhead frame"),
        ("hold", "Hold From Playhead", "Freeze the picture at the playhead from here to the end of the layer"),
        ("reverse", "Reverse", ""),
    ] {
        let button = page::button(ui, Pos2::new(x, row.top()), text, tip, true);
        if button.clicked() {
            s.time_command(what);
        }
        x = button.rect.right() + 8.0;
    }

    ui.add_space(8.0);
    let mut blend = l.frame_blend.clamp(0, 2) as usize;
    let tip = "How a slowed-down time between two pictures shows: Frame Mix blends the two, so slow motion glides instead of stepping; Pixel Motion carries their pixels along the way they move, so it glides without doubled edges";
    if page::choice(ui, Line::new("Frame Blending").tip(tip), &mut blend, &["Off", "Frame Mix", "Pixel Motion"], &[]).changed {
        crate::commands::set_frame_blend(s, blend as i32);
    }
    let mut keep = crate::timecmds::keeps_pitch(&l);
    if page::check_words(ui, Line::new("Sound"), &mut keep, "Keep Pitch").changed {
        let layers = s.targets();
        crate::timecmds::set_keep_pitch(s, &layers, keep);
    }

    ui.add_space(5.0);
    let row = page::strip(ui, 15.0);
    let readout = time_readout(s, li);
    page::words(ui, Pos2::new(margin, row.center().y), &readout, FontId::proportional(11.0), 0.0, hex(0xC8CCD8));
    ui.add_space(8.0);
    page::hint(
        ui,
        "Time Remap puts a keyframeable clock on the layer, in seconds of its footage, under Transform in the timeline: two keys play it straight, closer values slow it, a flat stretch holds it, falling values run it backwards.",
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(s: &mut State) {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |ui| show(ui, s)).textures_delta.clear();
        }
    }

    #[test]
    fn every_tab_draws_on_every_layer_and_changes_nothing() {
        let mut s = State::for_tests();
        for kind in ["text", "shape", "fill", "camera", "light/Spot", "particles"] {
            s.add(kind);
        }
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.three_d = true;
            l.masks.push(Json::Object(Object::default()));
        });
        // A 3D fill, for Surface and Projected Picture.
        s.add("fill");
        Arc::make_mut(&mut s.scene.layers[0]).three_d = true;
        // A video with no file: its Tracker and Time pages still stand.
        s.add("fill");
        Arc::make_mut(&mut s.scene.layers[0]).kind = "video".into();
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            s.chosen = Some(0);
            crate::tracker::add_point(&mut s);
        }
        for i in 0..s.scene.layers.len() {
            let l = Arc::make_mut(&mut s.scene.layers[i]);
            if l.kind == "camera" {
                (l.dof_enabled, l.fog_enabled) = (true, true);
            }
        }
        // Every fold open, so each of its lines is drawn.
        for key in ["Appearance Geometry", "Trim Path", "Dashes", "Taper", "Modifiers", "3D Extrude", "Light Lamp", "Light Aim", "Light Surface", "Light Projection", "Particles Emitter", "Particles Motion", "Particles Look"] {
            s.drawers.properties.folds.insert(key, true);
        }
        let chosen: Vec<Option<usize>> = std::iter::once(None).chain((0..s.scene.layers.len()).map(Some)).collect();
        for li in chosen {
            for rule in &RULES {
                s.chosen = li;
                s.drawers.properties.tab = rule.tab;
                let (steps, changes) = (s.history.steps(), s.changes);
                draw(&mut s);
                assert_eq!((s.history.steps(), s.changes), (steps, changes), "{} on {li:?}: drawing changes nothing", rule.name);
            }
        }
    }

    /// Every number of the Repeater's page can be dragged, and changes what it says and
    /// nothing else.
    #[test]
    fn the_repeaters_numbers_are_each_its_own() {
        use egui::{pos2, vec2, Event, PointerButton};
        let mut s = State::for_tests();
        s.add("shape");
        s.chosen = Some(0);
        s.drawers.properties.tab = Tab::Repeater;
        let l = Arc::make_mut(&mut s.scene.layers[0]);
        (l.repeater_enabled, l.three_d, l.repeater_rows, l.repeater_time_offset) = (true, true, 4, 5.0);
        let told = |s: &State| {
            let l = &s.scene.layers[0];
            [
                ("Copies", f64::from(l.repeater_copies)),
                ("Offset", l.repeater_offset),
                ("Position X", l.repeater_position_x),
                ("Position Y", l.repeater_position_y),
                ("Position Z", l.repeater_position_z),
                ("Scale", l.repeater_scale),
                ("Rotation", l.repeater_rotation),
                ("Rows", f64::from(l.repeater_rows)),
                ("Row Position X", l.repeater_row_x),
                ("Row Position Y", l.repeater_row_y),
                ("Row Position Z", l.repeater_row_z),
                ("Time Offset", l.repeater_time_offset),
                ("Row Time Offset", l.repeater_row_time_offset),
                ("Time Loop", l.repeater_time_loop),
            ]
        };
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let button = |at, pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut seen = std::collections::BTreeMap::new();
        for (y, x) in (4..420).step_by(9).flat_map(|y| (150..340).step_by(11).map(move |x| (y, x))) {
            let (was, at) = (told(&s), pos2(x as f32, y as f32));
            let went = [vec![Event::PointerMoved(at)], vec![button(at, true)], vec![Event::PointerMoved(at + vec2(9.0, 0.0))], vec![Event::PointerMoved(at + vec2(18.0, 0.0))], vec![button(at + vec2(18.0, 0.0), false)]];
            for events in went {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(440.0, 900.0))), events, ..Default::default() };
                ctx.run_ui(input, |ui| show(ui, &mut s)).textures_delta.clear();
            }
            let others: Vec<&str> = told(&s).iter().zip(was).filter(|(now, was)| now.1 != was.1).map(|(now, _)| now.0).collect();
            assert!(others.len() <= 1, "{others:?} at {at:?}");
            for name in others {
                seen.entry(name).or_insert(y);
            }
        }
        // (All of them, and the later ones under those before.)
        let all = told(&s).map(|(name, _)| name);
        assert!(all.iter().all(|name| seen.contains_key(name)), "{seen:?}");
        assert!(all.windows(2).all(|pair| seen[pair[0]] <= seen[pair[1]]), "{seen:?}");
    }

    #[test]
    fn every_modifier_setting_has_its_line() {
        use wavy_render::modifiers::MODIFIERS;
        for m in &MODIFIERS {
            for &(p, _) in m.settings {
                assert_eq!(MODIFIER_SETTINGS.iter().filter(|row| row.0 == p).count(), 1, "{} {p}", m.name);
            }
        }
        assert_eq!(MODIFIER_SETTINGS.len(), MODIFIERS.iter().map(|m| m.settings.len()).sum::<usize>());
    }

    #[test]
    fn values_keep_their_range_and_depth_turns_3d_on() {
        let mut s = State::for_tests();
        s.add("shape");
        set_value(&mut s, 0, slot::SHAPE_WIDTH, -5.0);
        assert_eq!(s.scene.layers[0].p[slot::SHAPE_WIDTH].base, 0.01);
        assert!(!s.scene.layers[0].three_d);
        set_value(&mut s, 0, slot::EXTRUDE_DEPTH, 20.0);
        assert!(s.scene.layers[0].three_d);
        assert_eq!(s.scene.layers[0].p[slot::EXTRUDE_DEPTH].base, 20.0);
        // A locked layer keeps its values.
        Arc::make_mut(&mut s.scene.layers[0]).locked = true;
        set_value(&mut s, 0, slot::EXTRUDE_DEPTH, 40.0);
        assert_eq!(s.scene.layers[0].p[slot::EXTRUDE_DEPTH].base, 20.0);
    }

    #[test]
    fn a_tab_follows_the_layer_chosen() {
        let mut s = State::for_tests();
        s.add("shape");
        s.add("fill");
        let shape = s.scene.layers.iter().position(|l| l.kind == "shape").unwrap();
        s.chosen = Some(shape);
        follow(&mut s);
        assert_eq!(s.drawers.properties.tab, Tab::Shape);
        s.chosen = Some(1 - shape);
        follow(&mut s);
        assert_eq!(s.drawers.properties.tab, Tab::Main);
        assert_eq!(Tab::named("shape settings"), Some(Tab::Shape));
    }

    #[test]
    fn a_speed_keys_time_remap() {
        let mut s = State::for_tests();
        s.add("fill");
        Arc::make_mut(&mut s.scene.layers[0]).kind = "video".into();
        set_speed(&mut s, 0, 50.0);
        let l = &s.scene.layers[0];
        let last = l.duration.ceil() - 1.0;
        assert!(l.time_remap);
        assert_eq!(l.p[slot::TIME_REMAP].keyed_at(0.0), 0.0);
        assert!((l.p[slot::TIME_REMAP].keyed_at(last) - last / f64::from(s.scene.fps) / 2.0).abs() < 1e-9);
    }
}
