//! The bar under the viewer, as the Qt program has it, and the ways of
//! looking it switches: a channel on its own, the exposure, a snapshot
//! compared, a Region of Interest and the Onion Skin. None of them is
//! rendered or saved with the project.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use wavy_core::project::{slot, Layer, Scene, Wtf8};
use wavy_script::V;

use crate::app::State;
use crate::{icons, preview, theme};
use crate::touch::small::Held as _;

/// The channel's name as a sentence says it.
const CHANNELS: [&str; 5] = ["every channel", "the red channel", "the green channel", "the blue channel", "the alpha channel"];

/// View > Show Channel: 0 all, 1 red, 2 green, 3 blue, 4 alpha; the same
/// again shows every channel.
pub fn show_channel(s: &mut State, channel: u8) {
    let channel = if s.viewer.shows.channel == channel { 0 } else { channel.min(4) };
    s.viewer.shows.channel = channel;
    s.drawn = None;
    let again = if channel != 0 { " The same key again shows every channel." } else { "" };
    s.status = format!("The viewer shows {}.{again}", CHANNELS[usize::from(channel)]);
}

/// View > Viewer Exposure: -10 to 10 stops, in tenths.
pub fn set_exposure(s: &mut State, stops: f64) {
    let stops = ((stops * 10.0).round() / 10.0).clamp(-10.0, 10.0);
    if stops == s.viewer.shows.exposure {
        return;
    }
    s.viewer.shows.exposure = stops;
    if stops != 0.0 {
        s.viewer.shows.last_exposure = stops;
    }
    s.drawn = None;
    s.status = if stops == 0.0 {
        "The viewer shows the picture as it renders.".into()
    } else {
        let n = stops.abs();
        format!("The viewer shows the picture {n} stop{} {}; renders are unchanged.", if n == 1.0 { "" } else { "s" }, if stops > 0.0 { "brighter" } else { "darker" })
    };
}

/// The picture as the viewer shows it: exposed, then one channel as grey.
pub fn looked(image: &mut egui::ColorImage, exposure: f64, channel: u8) {
    if exposure != 0.0 {
        let gain = exposure.exp2();
        let mut lifted = [0u8; 256];
        for (v, out) in lifted.iter_mut().enumerate() {
            *out = (v as f64 * gain).round().min(255.0) as u8;
        }
        for p in &mut image.pixels {
            let [r, g, b, a] = p.to_array();
            *p = Color32::from_rgba_premultiplied(lifted[usize::from(r)].min(a), lifted[usize::from(g)].min(a), lifted[usize::from(b)].min(a), a);
        }
    }
    if (1..=4).contains(&channel) {
        for p in &mut image.pixels {
            let v = p.to_array()[if channel == 4 { 3 } else { usize::from(channel - 1) }];
            *p = Color32::from_rgb(v, v, v);
        }
    }
}

pub fn set_comparing(s: &mut State, on: bool) {
    if on && s.viewer.shows.snapshot.is_none() {
        s.status = "Take a snapshot first (Shift+F5).".into();
        return;
    }
    s.viewer.shows.comparing = on;
    s.viewer.shows.compare_at = 0.5;
}

/// Region of Interest on or off; on with none yet, the next drag draws one.
pub fn set_region(s: &mut State, on: bool) {
    s.viewer.shows.roi_on = on;
    if on && s.viewer.shows.roi.is_none() {
        draw_region(s);
    }
}

pub fn draw_region(s: &mut State) {
    s.viewer.shows.roi_on = true;
    s.viewer.shows.drawing_roi = true;
    s.status = "Drag across the viewer to draw the Region of Interest.".into();
}

/// The Region of Interest as a rectangle of the screen.
pub fn region_on_screen(roi: [f64; 4], plate: Rect, w: f64, h: f64) -> Rect {
    let at = |x: f64, y: f64| Pos2::new(plate.left() + (x / w) as f32 * plate.width(), plate.top() + (y / h) as f32 * plate.height());
    Rect::from_two_pos(at(roi[0], roi[1]), at(roi[2], roi[3])).intersect(plate)
}

/// Outside the region nothing is drawn: the viewer's own grey over that part
/// -- lighter while one is drawn or its edges dragged, when the whole picture
/// shows through -- and a dashed edge, with handles for the Select tool.
pub fn paint_region(painter: &egui::Painter, plate: Rect, r: Rect, live: bool, select: bool) {
    let ink = theme::hex(0x1E1E1E);
    let veil = Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), if live { 140 } else { 235 });
    let r = r.intersect(plate);
    for part in [
        Rect::from_min_max(plate.min, Pos2::new(plate.right(), r.top())),
        Rect::from_min_max(Pos2::new(plate.left(), r.bottom()), plate.max),
        Rect::from_min_max(Pos2::new(plate.left(), r.top()), Pos2::new(r.left(), r.bottom())),
        Rect::from_min_max(Pos2::new(r.right(), r.top()), Pos2::new(plate.right(), r.bottom())),
    ] {
        if part.is_positive() {
            painter.rect_filled(part, 0.0, veil);
        }
    }
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_black_alpha(170)), StrokeKind::Middle);
    dashed(painter, r, Color32::from_white_alpha(230));
    if !live && select {
        let c = r.center();
        for h in [r.left_top(), Pos2::new(c.x, r.top()), r.right_top(), Pos2::new(r.right(), c.y), r.right_bottom(), Pos2::new(c.x, r.bottom()), r.left_bottom(), Pos2::new(r.left(), c.y)] {
            painter.rect(Rect::from_center_size(h, Vec2::splat(5.0)), 0.0, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(200)), StrokeKind::Middle);
        }
    }
}

/// The edges of the region a press at `p` would take (1 left, 2 right, 4
/// top, 8 bottom; a corner both of its own); 0 for none.
fn region_edge_at(r: Rect, p: Pos2) -> u8 {
    const REACH: f32 = 5.0;
    if !r.is_positive() || !r.expand(REACH).contains(p) {
        return 0;
    }
    let mut edge = 0;
    if (p.x - r.left()).abs() <= REACH {
        edge |= 1;
    } else if (p.x - r.right()).abs() <= REACH {
        edge |= 2;
    }
    if (p.y - r.top()).abs() <= REACH {
        edge |= 4;
    } else if (p.y - r.bottom()).abs() <= REACH {
        edge |= 8;
    }
    edge
}

/// The region from `start` with the `edges` it is held by taken to `at`, a
/// pixel at least between two of them.
fn region_moved(start: [f64; 4], edges: u8, at: (f64, f64)) -> [f64; 4] {
    let (mut l, mut t) = (start[0].min(start[2]), start[1].min(start[3]));
    let (mut r, mut b) = (start[0].max(start[2]), start[1].max(start[3]));
    if edges & 1 != 0 {
        l = at.0.min(r - 1.0);
    }
    if edges & 2 != 0 {
        r = at.0.max(l + 1.0);
    }
    if edges & 4 != 0 {
        t = at.1.min(b - 1.0);
    }
    if edges & 8 != 0 {
        b = at.1.max(t + 1.0);
    }
    [l, t, r, b]
}

/// The pointer and a Region of Interest: one drawn, or its edges and corners
/// taken with the Select tool. Whether it took the pointer. `pointer` is on
/// the screen and in the Main.
#[allow(clippy::too_many_arguments)]
pub fn region_pointing(ui: &egui::Ui, s: &mut State, response: &egui::Response, pointer: Option<(Pos2, (f64, f64))>, size: (f64, f64), plate: Rect, down: bool, pressed: bool) -> bool {
    let pixel = |(x, y): (f64, f64)| (x.round().clamp(0.0, size.0), y.round().clamp(0.0, size.1));
    if !s.viewer.shows.drawing_roi && !s.viewer.shows.dragging_roi {
        let grabbable = s.viewer.shows.roi_on && s.viewer.tool == preview::Tool::Select && s.viewer.typing.is_none() && !ui.input(|i| i.key_down(egui::Key::Space));
        let Some((p, _)) = pointer.filter(|_| grabbable && response.hovered()) else { return false };
        let Some(roi) = s.viewer.shows.roi else { return false };
        let edge = region_edge_at(region_on_screen(roi, plate, size.0, size.1), p);
        if edge == 0 {
            return false;
        }
        ui.ctx().set_cursor_icon(if edge & 3 == 0 {
            egui::CursorIcon::ResizeVertical
        } else if edge & 12 == 0 {
            egui::CursorIcon::ResizeHorizontal
        } else if edge == 5 || edge == 10 {
            egui::CursorIcon::ResizeNwSe
        } else {
            egui::CursorIcon::ResizeNeSw
        });
        if !pressed {
            return false;
        }
        s.viewer.shows.dragging_roi = true;
        s.viewer.shows.roi_edges = edge;
        s.viewer.shows.roi_before = s.viewer.shows.roi;
        return true;
    }
    let Some((_, at)) = pointer else { return true };
    let (x, y) = pixel(at);
    let shows = &mut s.viewer.shows;
    if !shows.dragging_roi {
        if pressed && response.hovered() {
            shows.roi_before = shows.roi;
            shows.roi_edges = 0;
            shows.roi = Some([x, y, x, y]);
            shows.dragging_roi = true;
        }
        return true;
    }
    if shows.roi_edges == 0 {
        if let Some(r) = shows.roi.as_mut() {
            r[2] = x;
            r[3] = y;
        }
    } else if let Some(start) = shows.roi_before {
        shows.roi = Some(region_moved(start, shows.roi_edges, (x, y)));
    }
    if down {
        return true;
    }
    shows.dragging_roi = false;
    if shows.roi_edges == 0 {
        shows.drawing_roi = false;
        // A click draws none: the one before stays, and with none it goes off.
        if shows.roi.is_some_and(|r| (r[2] - r[0]).abs() < 2.0 || (r[3] - r[1]).abs() < 2.0) {
            shows.roi = shows.roi_before;
        }
        if shows.roi.is_none() {
            shows.roi_on = false;
            s.status = "No Region of Interest drawn: all of the Main is drawn.".into();
            return true;
        }
    }
    if let Some(r) = shows.roi {
        let (l, t) = (r[0].min(r[2]), r[1].min(r[3]));
        let (w, h) = ((r[2] - r[0]).abs(), (r[3] - r[1]).abs());
        s.status = format!("Region of Interest {w} x {h} at {l}, {t}: only that part of the Main is drawn in the viewer. Export draws all of it.");
    }
    true
}

pub fn dashed(painter: &egui::Painter, r: Rect, colour: Color32) {
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for pair in corners.windows(2) {
        painter.extend(egui::Shape::dashed_line(pair, Stroke::new(1.0, colour), 5.0, 3.0));
    }
}

/// View > Onion Skin.
pub fn toggle_onion(s: &mut State) {
    s.viewer.shows.onion = !s.viewer.shows.onion;
    s.viewer.shows.onion_picture = None;
    wavy_script::settings::app_set("preview", "onionSkin", &V::from(s.viewer.shows.onion));
    s.status = if s.viewer.shows.onion { "Onion Skin: the selected layers' frames before and after, faint.".into() } else { "Onion Skin off.".into() };
}

/// The Onion Skin menu: how many ghosts, how far apart, tinted or not.
pub fn onion_items(ui: &mut egui::Ui, s: &mut State) {
    let mut changed = false;
    let shows = &mut s.viewer.shows;
    let mut choice = |ui: &mut egui::Ui, text: &str, checked: bool| {
        let clicked = crate::menus::tick_button(ui, text, "", checked, true).clicked();
        if clicked {
            changed = true;
            ui.close();
        }
        clicked
    };
    for n in [1u8, 2, 3, 5] {
        let text = if n == 1 { "1 Ghost Each Side".to_string() } else { format!("{n} Ghosts Each Side") };
        if choice(ui, &text, shows.onion_count == n) {
            shows.onion_count = n;
        }
    }
    ui.separator();
    for (step, text) in [(1u8, "Every Frame"), (2, "Every 2 Frames"), (4, "Every 4 Frames"), (0, "At Keyframes")] {
        if choice(ui, text, shows.onion_step == step) {
            shows.onion_step = step;
        }
    }
    ui.separator();
    if choice(ui, "Tint Before and After", shows.onion_tinted) {
        shows.onion_tinted = !shows.onion_tinted;
    }
    if changed {
        shows.onion_picture = None;
        wavy_script::settings::app_set("preview", "onionCount", &V::Int(i32::from(shows.onion_count)));
        wavy_script::settings::app_set("preview", "onionStep", &V::Int(i32::from(shows.onion_step)));
        wavy_script::settings::app_set("preview", "onionTint", &V::from(shows.onion_tinted));
    }
}

/// What an Onion Skin picture was made from.
#[derive(Clone, PartialEq)]
pub struct OnionKey {
    frame: f64,
    size: [usize; 2],
    changes: u64,
    count: u8,
    step: u8,
    tinted: bool,
    chosen: Vec<usize>,
}

/// The frames ghosted round `frame`, inside the Main, each with where it
/// stands (-1 the nearest before the playhead, +1 the nearest after). With
/// `step` 0, at the keys of the ghosted layers (`ghosted` empty: every one)
/// and of what they hang from -- a part of a rig is moved by its root's keys
/// as much as by its own (onion::ghostFrames).
fn ghost_frames(scene: &Scene, ghosted: &HashSet<Wtf8>, frame: f64, count: u8, step: u8) -> Vec<(f64, i32)> {
    let count = i32::from(count.clamp(1, 10));
    let last = f64::from((scene.frames - 1).max(0));
    let mut ghosts = Vec::new();
    if step > 0 {
        let step = f64::from(step.min(100));
        for side in [-1, 1] {
            for k in 1..=count {
                let at = frame + f64::from(side * k) * step;
                if at < 0.0 || at > last {
                    break;
                }
                ghosts.push((at, side * k));
            }
        }
        return ghosts;
    }
    let mut keyed = ghosted.clone();
    if !ghosted.is_empty() {
        let by_id: HashMap<&Wtf8, &Layer> = scene.layers.iter().map(|l| (&l.id, l.as_ref())).collect();
        for id in ghosted {
            let mut up = id.clone();
            for _ in 0..1000 {
                let Some(l) = by_id.get(&up) else { break };
                keyed.insert(up.clone());
                up = if !l.parent_id.is_empty() { l.parent_id.clone() } else { l.group_id.clone() };
            }
        }
    }
    let mut keys = Vec::new();
    for l in scene.layers.iter().filter(|l| ghosted.is_empty() || keyed.contains(&l.id)) {
        // A fade's keys are no pose to show.
        let fixed = l.p.iter().enumerate().filter(|&(p, _)| p != slot::AUDIO_LEVELS).map(|(_, property)| property);
        for property in fixed.chain(&l.extra_curves) {
            keys.extend(property.keys.keys().iter().map(|k| k.frame + l.start));
        }
    }
    keys.sort_by(f64::total_cmp);
    keys.dedup();
    let inside = |k: f64| k >= 0.0 && k <= last;
    let count = count as usize;
    let before = keys.iter().rev().copied().filter(|&k| k < frame - 1e-3 && inside(k)).take(count);
    ghosts.extend(before.zip(1..).map(|(k, i)| (k, -i)));
    let after = keys.iter().copied().filter(|&k| k > frame + 1e-3 && inside(k)).take(count);
    ghosts.extend(after.zip(1..).map(|(k, i)| (k, i)));
    ghosts
}

/// The ghosts of the chosen layers (none chosen: every one) at the frames
/// round the playhead, drawn together, kept until what they show changes.
pub fn onion(ui: &egui::Ui, s: &mut State, size: [usize; 2]) -> Option<egui::TextureId> {
    if !s.viewer.shows.onion || s.playing.is_some() {
        return None;
    }
    let mut chosen: Vec<usize> = s.picked.iter().copied().collect();
    chosen.extend(s.chosen);
    chosen.sort_unstable();
    chosen.dedup();
    chosen.retain(|&i| i < s.scene.layers.len());
    let shows = &s.viewer.shows;
    let key = OnionKey { frame: s.scene.frame, size, changes: s.changes, count: shows.onion_count, step: shows.onion_step, tinted: shows.onion_tinted, chosen: chosen.clone() };
    if let Some((kept, texture)) = &shows.onion_picture {
        if *kept == key {
            return texture.as_ref().map(egui::TextureHandle::id);
        }
    }
    // The layers ghosted: the chosen and what hangs from them.
    let mut ids: std::collections::HashSet<wavy_core::project::Wtf8> = chosen.iter().map(|&i| s.scene.layers[i].id.clone()).collect();
    if !ids.is_empty() {
        loop {
            let before = ids.len();
            for l in &s.scene.layers {
                if !ids.contains(&l.id) && [&l.parent_id, &l.group_id, &l.structure_id].iter().any(|p| !p.is_empty() && ids.contains(*p)) {
                    ids.insert(l.id.clone());
                }
            }
            if ids.len() == before {
                break;
            }
        }
    }
    // The groups a ghosted layer is drawn inside stay on.
    let mut holders = std::collections::HashSet::new();
    for id in &ids {
        let mut at = s.scene.layers.iter().find(|l| &l.id == id);
        for _ in 0..1000 {
            let Some(l) = at.filter(|l| !l.group_id.is_empty()) else { break };
            holders.insert(l.group_id.clone());
            at = s.scene.layers.iter().find(|c| c.id == l.group_id);
        }
    }
    let mut ghosts = s.scene.clone();
    // The ghosts are sharp (onion_skin.cpp).
    ghosts.motion_blur = false;
    for l in &mut ghosts.layers {
        if matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio") || l.is_structure() {
            continue;
        }
        let hide = l.kind == "video" || (!ids.is_empty() && !ids.contains(&l.id) && !holders.contains(&l.id));
        if hide && l.visible {
            Arc::make_mut(l).visible = false;
        }
    }
    let mut isolated = None;
    if !s.group.is_empty() {
        isolated = Some(wavy_core::edit::composition_scene(&ghosts, &s.group));
    }
    let shown = isolated.as_ref().unwrap_or(&ghosts);
    let mut order = ghost_frames(&s.scene, &ids, key.frame, key.count, key.step);
    // The furthest first, so the nearest lie on top.
    order.sort_by_key(|&(_, offset)| std::cmp::Reverse(offset.abs()));
    let [w, h] = size;
    let mut sum = vec![0f32; w * h * 4];
    let renderer = s.renderer_ready();
    for (at, offset) in &order {
        let picture = renderer.render(shown, *at, w as u32, h as u32);
        if picture.width() as usize != w || picture.height() as usize != h {
            continue;
        }
        let tint = if *offset < 0 { [255.0, 108.0, 64.0] } else { [64.0, 168.0, 255.0] };
        let opacity = 0.42 * 0.68f32.powi(offset.abs().max(1) - 1);
        for (out, p) in sum.chunks_exact_mut(4).zip(picture.data().chunks_exact(4)) {
            let alpha = f32::from(p[3]);
            if alpha == 0.0 {
                continue;
            }
            let a = alpha / 255.0 * opacity;
            for c in 0..3 {
                let mut v = f32::from(p[c]);
                if key.tinted {
                    v = tint[c] * 0.72 * alpha / 255.0 + v * 0.28;
                }
                out[c] = v * opacity + out[c] * (1.0 - a);
            }
            out[3] = alpha * opacity + out[3] * (1.0 - a);
        }
    }
    let bytes: Vec<u8> = sum.iter().map(|&v| v.round().clamp(0.0, 255.0) as u8).collect();
    let image = egui::ColorImage::from_rgba_premultiplied([w, h], &bytes);
    let texture = (!order.is_empty()).then(|| ui.ctx().load_texture("onion", image, egui::TextureOptions::LINEAR));
    let id = texture.as_ref().map(egui::TextureHandle::id);
    s.viewer.shows.onion_picture = Some((key, texture));
    id
}

// ---- The bar itself -------------------------------------------------------------------

fn framed(ui: &egui::Ui, r: Rect, on: bool, hovered: bool) {
    if theme::classic() {
        theme::button_face(ui.painter(), r, theme::Press { on, hovered, down: false });
        return;
    }
    let (fill, line) = match (on, hovered) {
        (true, _) => (0x1D2C44, 0x2D8CFF),
        (false, true) => (0x2E3038, 0x434652),
        (false, false) => (0x26272D, 0x33353D),
    };
    ui.painter().rect(r, CornerRadius::same(3), theme::hex(fill), Stroke::new(1.0, theme::hex(line)), StrokeKind::Inside);
}

pub(crate) fn icon_button(ui: &mut egui::Ui, icon: &str, on: bool, enabled: bool, tip: &str) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, response) = ui.allocate_exact_size(Vec2::new(22.0, 20.0), sense);
    framed(ui, r, on, enabled && response.hovered());
    let ink = if theme::classic() {
        theme::button_ink(on, enabled && response.hovered(), enabled)
    } else if !enabled {
        theme::hex(0x5A5C66)
    } else if on || response.hovered() {
        Color32::WHITE
    } else {
        theme::hex(0xB6BAC8)
    };
    icons::paint(ui.painter(), r.center(), icon, ink, 14.0, icon == "onion");
    response.on_hover_text(tip)
}

fn text_button(ui: &mut egui::Ui, text: &str, width: f32, tip: &str) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::click());
    framed(ui, r, false, response.hovered());
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(11.0), theme::hex(0xE0E2EA));
    response.on_hover_text(tip)
}

/// A number dragged or typed, in blue on a dark field.
fn field(ui: &mut egui::Ui, width: f32, value: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, decimals: usize) -> egui::Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        for w in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
            w.weak_bg_fill = theme::hex(0x17181C);
            w.bg_fill = theme::hex(0x17181C);
            w.fg_stroke.color = theme::hex(0x3E9BFF);
            if theme::classic() {
                // No box behind a value.
                w.weak_bg_fill = Color32::TRANSPARENT;
                w.bg_fill = Color32::TRANSPARENT;
                w.bg_stroke = Stroke::NONE;
            }
        }
        ui.add_sized([width, 20.0], egui::DragValue::new(value).range(range).speed(speed).fixed_decimals(decimals))
    })
    .inner
}

const ICON: f32 = 22.0;
const EV: f32 = 26.0;
const STOPS: f32 = 40.0;
/// What is left clear between the controls at the right and the time.
const BESIDE_TIME: f32 = 10.0;

/// The controls at the bar's right, beside the time: what there is room for,
/// in their order, the first left out being the last.
#[derive(Default)]
struct Aside {
    /// Region of Interest, Snapping, Onion Skin and Take Snapshot.
    icons: usize,
    exposure: bool,
    /// 3D View, and Select view layout.
    views: (bool, bool),
    /// All of them, with a gap after each.
    width: f32,
}

impl Aside {
    fn within(free: f32, gap: f32) -> Aside {
        let mut a = Aside::default();
        while a.icons < 4 && a.takes(free, ICON + gap) {
            a.icons += 1;
        }
        a.exposure = a.icons == 4 && a.takes(free, EV + STOPS + 2.0 * gap);
        if a.exposure {
            a.views = crate::panes::footer_room(free - a.width, gap);
            a.width += if a.views.0 { crate::panes::VIEW_POPUP + gap } else { 0.0 } + if a.views.1 { crate::panes::LAYOUT_BUTTON + gap } else { 0.0 };
        }
        a
    }

    fn takes(&mut self, free: f32, wide: f32) -> bool {
        let room = self.width + wide <= free;
        if room {
            self.width += wide;
        }
        room
    }
}

/// The bar under the viewer: the zoom, the resolution and what shows over the
/// picture at the left, the other controls at the right beside the time.
///
/// In a narrow viewer the controls there is no room for are left out, from the
/// right, so that the time is always read: the View menu has them all.
pub fn footer(ui: &mut egui::Ui, s: &mut State) {
    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), theme::pick(31.0, 35.0)), Sense::hover());
    ui.painter().rect_filled(bar, 0.0, theme::two(0x1E1E1E, 0x3B3B3B));
    if theme::classic() {
        ui.painter().line_segment([bar.left_top() + Vec2::new(0.0, 0.5), bar.right_top() + Vec2::new(0.0, 0.5)], Stroke::new(1.0, theme::RULE()));
    }
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(7.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.set_clip_rect(bar.intersect(ui.clip_rect()));
    let ui = &mut row;
    ui.spacing_mut().item_spacing.x = theme::pick(5.0, 7.0);
    if theme::classic() {
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().button_padding.y = 1.0;
    }
    if text_button(ui, "Fit", 32.0, "The whole Main in the viewer").clicked() {
        crate::commands::fit_viewer(s);
    }
    let mut percent = f64::from(s.viewer.zoom) * 100.0;
    if field(ui, 47.0, &mut percent, 10.0..=800.0, 1.0, 0).on_hover_text("Display magnification only. Render resolution is controlled by Full / Half / Third / Quarter.").changed() {
        s.viewer.zoom = (percent / 100.0) as f32;
    }
    ui.label(RichText::new("%").size(11.0).color(theme::hex(0xD0D2DA)));
    const NAMES: [&str; 5] = ["Auto", "Full", "Half", "Third", "Quarter"];
    let mut resolution = s.viewer.shows.resolution;
    egui::ComboBox::from_id_salt("preview resolution")
        .width(82.0)
        .selected_text(RichText::new(NAMES[usize::from(resolution.min(4))]).size(11.0))
        .show_ui(ui, |ui| {
            for (k, name) in NAMES.iter().enumerate() {
                ui.selectable_value(&mut resolution, k as u8, *name);
            }
        })
        .response
        .on_hover_text("Preview resolution. Auto: as many pixels as the viewer shows the Main at, full from 100% zoom up. Full: every pixel of the Main whatever the viewer size. Half: 1/4 pixels; Third: 1/9; Quarter: 1/16. Playing and dragging draw no more pixels than the viewer shows; View > Playback > Play at the Resolution Chosen draws them all. Export resolution is unchanged.");
    if resolution != s.viewer.shows.resolution {
        crate::commands::set_resolution(s, resolution, NAMES[usize::from(resolution.min(4))]);
    }
    let time = preview::viewer_time(s);
    let time_width = ui.painter().layout_no_wrap(time.clone(), theme::mono_bold(theme::pick(13.0, 11.0)), Color32::WHITE).size().x;
    // Whether controls `wide` in all, and a gap for each of the `n`, leave the
    // time its place; once some do not, none after them is shown.
    let mut full = false;
    let mut fits = |ui: &egui::Ui, wide: f32, n: f32| {
        full |= ui.available_width() < wide + n * ui.spacing().item_spacing.x + time_width + 4.0;
        !full
    };
    // What shows over the picture, at the left.
    if fits(ui, ICON, 1.0) && icon_button(ui, "transparency", s.viewer.shows.transparency, true, "Toggle Transparency Grid (preview only)").clicked() {
        s.viewer.shows.transparency = !s.viewer.shows.transparency;
    }
    if fits(ui, ICON, 1.0) && icon_button(ui, "grid", s.viewer.shows.grid, true, "Grid \u{00b7} Ctrl+' \u{00b7} View > Grids and Guides > Grid Settings sets its columns and rows, colour and strength").clicked() {
        crate::guides::toggle_grid(s);
    }
    if fits(ui, ICON, 1.0) && icon_button(ui, "rulers", s.viewer.shows.rulers.rulers, true, "Rulers \u{00b7} Ctrl+R \u{00b7} drag from one onto the picture for a guide").clicked() {
        crate::guides::toggle_rulers(s);
    }
    if fits(ui, ICON, 1.0) && icon_button(ui, "safe", s.viewer.shows.safe, true, "Title / Action Safe \u{00b7} ' \u{00b7} a guide only, never rendered").clicked() {
        s.viewer.shows.safe = !s.viewer.shows.safe;
    }
    if fits(ui, ICON, 1.0) && icon_button(ui, "box", s.viewer.shows.layer_box, true, "Show the selected layer's outline, its corner handles, its anchor point and its motion path \u{00b7} Ctrl+Shift+H").clicked() {
        s.toggle_layer_controls();
    }
    // The others at the right, beside the time.
    let free = if fits(ui, 0.0, 0.0) { ui.available_width() - time_width - 4.0 } else { 0.0 };
    let aside = Aside::within(free, ui.spacing().item_spacing.x);
    ui.add_space((free - aside.width - BESIDE_TIME).max(0.0));
    if aside.icons > 0 && icon_button(ui, "roi", s.viewer.shows.roi_on, true, "Region of Interest \u{00b7} only the part of the Main inside it is drawn in the viewer").clicked() {
        let on = !s.viewer.shows.roi_on;
        set_region(s, on);
    }
    if aside.icons > 1 && icon_button(ui, "snap", s.viewer.shows.snapping, true, "Snapping \u{00b7} Catch on the edges and middles of the Main and of other layers \u{00b7} hold Ctrl to suspend it for one drag").clicked() {
        s.viewer.shows.snapping = !s.viewer.shows.snapping;
        wavy_script::settings::app_set("preview", "snapping", &V::from(s.viewer.shows.snapping));
    }
    if aside.icons > 2 {
        let onion = icon_button(ui, "onion", s.viewer.shows.onion, true, "Onion Skin \u{00b7} Alt+Shift+O \u{00b7} the selected layers' frames before (warm) and after (cool) the playhead \u{00b7} right-click for how many and how far apart");
        if onion.clicked() {
            toggle_onion(s);
        }
        onion.held_menu(|ui| onion_items(ui, s));
    }
    if aside.icons > 3 && icon_button(ui, "snapshot", false, true, "Take Snapshot \u{00b7} Shift+F5 \u{00b7} the frame goes to the clipboard and, once the project is saved, into a Snapshots folder beside it").clicked() {
        s.take_snapshot = true;
    }
    // The snapshot over the frame, while F5 is held.
    let f5 = ui.input(|i| i.key_down(egui::Key::F5) && !i.modifiers.shift && !i.modifiers.command);
    s.viewer.shows.showing_snapshot = f5 && s.viewer.shows.snapshot.is_some();
    if aside.exposure && text_button(ui, "EV", EV, "Viewer Exposure \u{00b7} back to 0 stops, and again to the stops used last").clicked() {
        let to = if s.viewer.shows.exposure != 0.0 { 0.0 } else { s.viewer.shows.last_exposure };
        set_exposure(s, to);
    }
    let mut stops = s.viewer.shows.exposure;
    if aside.exposure && field(ui, STOPS, &mut stops, -10.0..=10.0, 0.05, 1).on_hover_text("Viewer Exposure in stops \u{00b7} a way of looking: renders are unchanged").changed() {
        set_exposure(s, stops);
    }
    crate::panes::footer_controls(ui, s, aside.views);
    if ui.available_width() < time_width + 4.0 {
        return;
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(4.0);
        ui.label(RichText::new(time).font(theme::mono_bold(theme::pick(13.0, 11.0))).color(theme::hex(0x38A4FF)));
    });
}

#[cfg(test)]
mod tests {
    /// The owner's arrangement: what shows over the picture at the left, the
    /// other controls at the right beside the time, and the time read at any
    /// width.
    #[test]
    fn the_bars_other_controls_lie_beside_the_time() {
        use eframe::egui::{self, Rect, Shape, Vec2};
        fn texts(shape: &Shape, into: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Text(t) => into.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                Shape::Vec(all) => all.iter().for_each(|s| texts(s, into)),
                _ => {}
            }
        }
        let mut s = crate::app::State::for_tests();
        let ctx = egui::Context::default();
        let time = crate::preview::viewer_time(&s);
        let mut at = |wide: f32| {
            let mut all = Vec::new();
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(wide, 60.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| super::footer(ui, &mut s));
                out.textures_delta.clear();
                all.clear();
                out.shapes.iter().for_each(|c| texts(&c.shape, &mut all));
            }
            all
        };
        let find = |all: &[(String, Rect)], text: &str| all.iter().find(|(t, _)| t == text).map(|(_, r)| *r);
        let wide = at(1600.0);
        let (fit, ev, view, clock) = (find(&wide, "Fit").unwrap(), find(&wide, "EV").unwrap(), find(&wide, "Active Camera").unwrap(), find(&wide, &time).unwrap());
        assert!(fit.left() < 40.0 && ev.left() > 1100.0 && view.left() > ev.right() && clock.left() > view.right() && clock.right() > 1570.0, "{fit:?} {ev:?} {view:?} {clock:?}");
        // The narrower, the fewer, and never under the time.
        for wide in (420..1600).step_by(3) {
            let all = at(wide as f32);
            let clock = find(&all, &time).unwrap_or_else(|| panic!("no time at {wide}"));
            for (text, r) in all.iter().filter(|(t, _)| *t != time) {
                assert!(r.right() <= clock.left(), "{text} under the time at {wide}: {r:?} {clock:?}");
            }
        }
    }

    #[test]
    fn the_bars_right_leaves_out_its_last_first() {
        let has = |free: f32| {
            let a = super::Aside::within(free, 5.0);
            assert!(a.width <= free.max(0.0), "{free}");
            (a.icons, a.exposure, a.views)
        };
        assert_eq!(has(0.0), (0, false, (false, false)));
        assert_eq!(has(80.0), (2, false, (false, false)));
        assert_eq!(has(108.0), (4, false, (false, false)));
        assert_eq!(has(184.0), (4, true, (false, false)));
        assert_eq!(has(240.0), (4, true, (false, true)));
        assert_eq!(has(900.0), (4, true, (true, true)));
    }

    /// Edges and corners taken, never past the one across.
    #[test]
    fn a_region_resized_by_its_edges() {
        let r = eframe::egui::Rect::from_min_max(eframe::egui::pos2(10.0, 10.0), eframe::egui::pos2(110.0, 60.0));
        let at = |x, y| super::region_edge_at(r, eframe::egui::pos2(x, y));
        assert_eq!([at(10.0, 35.0), at(112.0, 58.0), at(60.0, 9.0), at(60.0, 35.0), at(200.0, 35.0)], [1, 10, 4, 0, 0]);
        assert_eq!(super::region_moved([200.0, 100.0, 50.0, 20.0], 1 | 8, (400.0, 0.0)), [199.0, 20.0, 200.0, 21.0]);
        assert_eq!(super::region_moved([50.0, 20.0, 200.0, 100.0], 2 | 4, (90.0, 40.0)), [50.0, 40.0, 90.0, 100.0]);
    }

    /// At the keys, of the ghosted layer and what it hangs from, nearest
    /// first on each side.
    #[test]
    fn onion_skin_ghosts_at_the_keys() {
        use wavy_core::project::{slot, Layer, Scene};
        let mut scene = Scene { frames: 100, ..Scene::default() };
        let keyed = |name: &str, start: f64, parent: &str, frames: &[f64]| {
            let mut l = Layer::new();
            l.id = name.into();
            l.start = start;
            l.duration = 100.0;
            l.parent_id = parent.into();
            l.p[slot::POSITION_X].keys.edit(|list| frames.iter().for_each(|&f| wavy_core::keys::set(list, f, f)));
            std::sync::Arc::new(l)
        };
        scene.layers = vec![keyed("root", 10.0, "", &[0.0, 30.0]), keyed("part", 0.0, "root", &[5.0, 20.0, 90.0]), keyed("other", 0.0, "", &[22.0])];
        let ghosted = std::iter::once("part".into()).collect();
        assert_eq!(super::ghost_frames(&scene, &ghosted, 20.0, 2, 0), [(10.0, -1), (5.0, -2), (40.0, 1), (90.0, 2)]);
        assert_eq!(super::ghost_frames(&scene, &ghosted, 1.0, 3, 1), [(0.0, -1), (2.0, 1), (3.0, 2), (4.0, 3)]);
    }
}
