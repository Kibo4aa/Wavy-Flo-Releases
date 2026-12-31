//! The Timeline, as main.cpp's Timeline widget and its title draw it: the tab
//! row and the controls (the time, the search, Fill and Stroke, the master
//! switches), then the layer columns on the left -- eye, sound, solo, lock,
//! twirl, label, number, name, Parent, Mode, TrkMat, Tuck, 3D, Motion Blur --
//! and the ruler, the layers' bars and the keys on the right.
//!
//! A click on the ruler moves the playhead (a drag scrubs); a click on a row
//! picks its layer (Ctrl adds or takes away, Shift picks the run); a bar
//! dragged moves the picked layers in time, its ends trim it; a row's name
//! dragged up or down moves the layer in the stack; a key clicked is picked
//! (Ctrl adds) and dragged moves the picked keys; a name double-clicked is
//! renamed; Ctrl and the wheel zoom, Shift and the wheel scroll in time.

use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2};
use wavy_core::orientation;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Color, Json, Layer, Object as JsonObject, Scene, Wtf8, BLEND_MODES, PLACING};

use crate::app::{State, Tab, WindowAsk};
use crate::markers::{self, Grip, Held};
use crate::menus::item;
use crate::params::rows;
use crate::timelinerows::{layer_rows, percent, property_name, ExprRow, Keys, PropertyRow, Row};
use crate::touch::small::{self, Held as _};
use wavy_render::maskshapes;
use crate::{edit, params, theme, tlpaint};

mod finger;

/// What is being dragged, with the Main as it was when the drag began: each
/// step of the drag is that Main with the whole drag done to it.
pub enum Drag {
    Scrub,
    /// Bars moved in time: those picked, and `inside` (a Layer Struktur's
    /// layers).
    Move { base: Scene, by: f64, inside: Vec<usize> },
    TrimIn { base: Scene, layer: usize, by: f64 },
    TrimOut { base: Scene, layer: usize, by: f64 },
    Reorder { layer: usize, slot: Slot },
    /// The ruler's: a marker (or a layer's), the Play Range, the Main's end.
    Ruler { base: Scene, grip: Grip, moved: bool },
    /// A video or sound layer's footage moved under it (Alt on its bar, or a
    /// drag of the footage beyond its ends).
    Slip { base: Scene, layer: usize, moved: bool },
    /// Move Cut: Alt on the end of a bar where another layer meets it.
    Roll { base: Scene, cut: crate::timecmds::LayerCut, moved: bool },
    /// Keys or a handle held, or a box drawn round keys (graphedit.rs):
    /// where the pointer was last, so a still one changes nothing.
    Curve { gesture: Box<crate::graphedit::Gesture>, last: (Pos2, egui::Modifiers) },
    /// The Graph Editor panned: the middle button, or Alt off the keys.
    GraphPan { last: Pos2 },
    /// A keyframe icon (`watch`) or the key button pressed and swept down the
    /// rows as they were then: every one passed goes the same way.
    PropSweep { watch: bool, on: bool, rows: Vec<Row> },
    /// A rule of the label column.
    Column(Rule),
    /// A switch pressed and swept down the rows: every one passed goes the
    /// same way. `changed`: whether the step it left to undo holds anything.
    Sweep { switch: Switch, on: bool, changed: bool },
    /// The pick whip: a parent, or a track matte, dragged onto a row.
    Whip { layer: usize, matte: bool },
    /// The expression pick whip: a property, from its icon at `from`,
    /// dragged onto another for it to follow -- or, from an expression row
    /// (`into`), for what reads it to be put in that expression.
    Link { row: PropertyRow, from: Pos2, into: Option<ExprRow> },
    /// On a phone: the rows pushed along by one finger, or the time.
    Push { rows: bool },
}

/// Where a row taken up would go (reorderTarget): before which layer, inside
/// which Layer Struktur, and the line that says so.
#[derive(Clone, PartialEq)]
pub struct Slot {
    pub before: usize,
    pub into: Wtf8,
    /// Below the ruler, unscrolled.
    pub y: f32,
    pub indent: usize,
    /// The structure it would go into, outlined.
    pub onto: Option<usize>,
}

/// How deep inside Layer Struktur a layer is.
fn depth_of(scene: &Scene, i: usize) -> usize {
    let mut depth = 0;
    let mut at = scene.layers[i].structure_id.clone();
    while !at.is_empty() && depth < 16 {
        depth += 1;
        at = scene.layers.iter().find(|o| o.id == at).map(|o| o.structure_id.clone()).unwrap_or_default();
    }
    depth
}

/// reorderTarget: the middle of a Layer Struktur's row is into it; else
/// before or after the row, beside it (after an open one, inside it).
fn reorder_target(s: &State, rows: &[Row], tops: &[f32], total: f32, source: usize, y: f32) -> Slot {
    let mut taken = std::collections::BTreeSet::from([source]);
    taken.extend(edit::structure_contents(&s.scene, source));
    let searching = !s.timeline.search.trim().is_empty();
    for (row, &top) in rows.iter().zip(tops) {
        let &Row::Layer(i) = row else { continue };
        let l = &s.scene.layers[i];
        let structure = l.is_structure() && !taken.contains(&i);
        let open = structure && l.expanded && !searching;
        let depth = depth_of(&s.scene, i);
        if structure && y >= top + ROW() * 0.3 && y < top + ROW() * 0.7 {
            return Slot { before: i + 1, into: l.id.clone(), y: top + ROW(), indent: depth + 1, onto: Some(i) };
        }
        if y < top + ROW() / 2.0 {
            return Slot { before: i, into: l.structure_id.clone(), y: top, indent: depth, onto: None };
        }
        if y < top + ROW() {
            if open {
                return Slot { before: i + 1, into: l.id.clone(), y: top + ROW(), indent: depth + 1, onto: None };
            }
            let inside = edit::structure_contents(&s.scene, i);
            let before = inside.last().map_or(i + 1, |&n| n + 1);
            return Slot { before, into: l.structure_id.clone(), y: top + ROW(), indent: depth, onto: None };
        }
    }
    Slot { before: s.scene.layers.len(), into: Wtf8::new(), y: total, indent: 0, onto: None }
}

/// The frames a video, sound or group layer's footage runs over, where the
/// bar shows less than all of it.
fn footage_span(scene: &Scene, li: usize) -> Option<(f64, f64)> {
    let l = &scene.layers[li];
    let fps = f64::from(scene.fps.max(1));
    let base = l.start - l.source_offset_ms / 1000.0 * fps;
    let (from, to) = match l.kind.as_bytes() {
        b"video" | b"audio" if l.source_duration_ms > 0.0 => (base, base + l.source_duration_ms / 1000.0 * fps),
        b"group" => {
            let end = if l.source_duration_ms > 0.0 { base + l.source_duration_ms / 1000.0 * fps } else { l.start + l.duration };
            scene.layers.iter().filter(|c| c.group_id == l.id).fold((base, end), |(a, b), c| (a.min(c.start), b.max(c.start + c.duration)))
        }
        _ => return None,
    };
    (from < l.start - 0.01 || to > l.start + l.duration + 0.01).then_some((from, to))
}

/// The footage beyond the bar's ends: a hatched ghost with dashed edges and a
/// notch where the footage stops.
fn draw_ghost(painter: &egui::Painter, l: &Layer, colour: Color32, span: (f64, f64), top: f32, x_of: &dyn Fn(f64) -> f32) {
    let shade = |a: u8| Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), a);
    let (y, h) = (top + 2.0, ROW() - 4.0);
    let sides = [(span.0, l.start, true), (l.start + l.duration, span.1, false)];
    for (from, to, left_edge) in sides {
        if (left_edge && from >= l.start - 0.01) || (!left_edge && to <= l.start + l.duration + 0.01) {
            continue;
        }
        let (x1, x2) = (x_of(from), x_of(to));
        if x2 <= x1 {
            continue;
        }
        let seg = Rect::from_min_max(Pos2::new(x1, y), Pos2::new(x2, y + h));
        painter.rect_filled(seg, 0.0, theme::turned(Color32::from_rgba_unmultiplied(22, 23, 27, 210), theme::look()));
        painter.rect_filled(seg, 0.0, shade(38));
        let hatched = painter.with_clip_rect(seg.intersect(painter.clip_rect()));
        let step = 8.0;
        // Only the stripes in sight.
        let mut x = (x1.max(painter.clip_rect().left() - h) / step).floor() * step - h;
        while x < x2.min(painter.clip_rect().right() + h) + h {
            hatched.line_segment([Pos2::new(x, y + h), Pos2::new(x + h, y)], Stroke::new(1.0, shade(35)));
            x += step;
        }
        let dashed = Stroke::new(1.0, shade(90));
        for edge in [y, y + h] {
            painter.extend(Shape::dashed_line(&[Pos2::new(x1.max(painter.clip_rect().left() - 8.0), edge), Pos2::new(x2.min(painter.clip_rect().right() + 8.0), edge)], dashed, 4.0, 2.0));
        }
        let notch = Stroke::new(1.5, shade(180));
        let (end, inward) = if left_edge { (x1 + 0.5, 1.0) } else { (x2 - 0.5, -1.0) };
        painter.line_segment([Pos2::new(end, y), Pos2::new(end, y + h)], notch);
        for edge in [y, y + h] {
            painter.line_segment([Pos2::new(end, edge), Pos2::new(end + 3.0 * inward, edge)], notch);
        }
    }
}

/// A press on a layer's bar that slips its footage or moves a cut, if it is one.
fn slip_or_cut(s: &State, li: usize, x: f32, (a, b): (f32, f32), modifiers: egui::Modifiers, x_of: &dyn Fn(f64) -> f32) -> Option<Drag> {
    let l = &s.scene.layers[li];
    if l.locked {
        return None;
    }
    if crate::timecmds::can_slip(l) {
        let on_bar = x > a + 7.0 && x < b - 7.0;
        let on_faint = !l.time_remap
            && l.source_duration_ms > 0.0
            && footage_span(&s.scene, li).is_some_and(|(from, to)| (x < a - 7.0 && x >= x_of(from)) || (x > b + 7.0 && x <= x_of(to)));
        if (on_bar && modifiers.alt) || on_faint {
            return Some(Drag::Slip { base: s.scene.clone(), layer: li, moved: false });
        }
    }
    if modifiers.alt && !l.is_structure() && ((x - a).abs() < 7.0 || (x - b).abs() < 7.0) {
        let edge = if (x - b).abs() < (x - a).abs() { l.start + l.duration } else { l.start };
        let cut = crate::timecmds::cut_nearest(s, &[li], edge);
        if cut.real() && (cut.when - edge).abs() < 1e-6 {
            return Some(Drag::Roll { base: s.scene.clone(), cut, moved: false });
        }
    }
    None
}

/// A number key: the layer of that number picked, the digits typed within a
/// moment of each other making one number (selectLayerByNumber).
pub fn pick_by_number(s: &mut State, digit: usize) {
    let before = s.timeline.number_typed.take().filter(|(_, at)| at.elapsed() <= std::time::Duration::from_millis(800)).map_or(0, |(n, _)| n);
    let number = (before * 10 + digit).min(1_000_000);
    s.timeline.number_typed = Some((number, std::time::Instant::now()));
    let layer = number.checked_sub(1).filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.group_id == s.group && !l.locked));
    let Some(i) = layer else {
        s.status = format!("No layer {number} to select here.");
        return;
    };
    s.chosen = Some(i);
    s.picked = [i].into_iter().collect();
    s.timeline.picks.clear();
}

/// The frame under `at` as the Timeline was last drawn, if it is over its
/// time side.
fn frame_under(s: &State, at: Pos2) -> Option<f64> {
    let (area, origin, start, per) = s.timeline.time_map.filter(|m| m.0.contains(at))?;
    let _ = area;
    let frame = start + f64::from((at.x - origin) / per);
    Some(frame.round().clamp(0.0, f64::from((s.scene.frames - 1).max(0))))
}

/// Where the system's pointer is in the window: an OS drag sends no pointer
/// moves.
#[cfg(windows)]
pub fn system_pointer(ctx: &egui::Context) -> Option<Pos2> {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()? };
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    let ppp = ctx.pixels_per_point();
    Some(Pos2::new(p.x as f32 / ppp - inner.min.x, p.y as f32 / ppp - inner.min.y))
}

#[cfg(target_os = "macos")]
pub fn system_pointer(ctx: &egui::Context) -> Option<Pos2> {
    use objc2_app_kit::{NSEvent, NSScreen};
    // A Mac counts from the bottom left of its first screen, upwards; its points
    // are egui's but for the interface's own scale.
    let height = NSScreen::screens(objc2::MainThreadMarker::new()?).firstObject()?.frame().size.height;
    let at = NSEvent::mouseLocation();
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    let scale = ctx.zoom_factor();
    Some(Pos2::new(at.x as f32 / scale - inner.min.x, (height - at.y) as f32 / scale - inner.min.y))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_pointer(ctx: &egui::Context) -> Option<Pos2> {
    ctx.input(|i| i.pointer.latest_pos())
}

/// Files let go over the Timeline: imported, and put on it where they were
/// let go (dropMediaOnTimeline), one step. False when not over it.
pub fn drop_media(s: &mut State, paths: &[std::path::PathBuf], at: Pos2) -> bool {
    let Some(frame) = frame_under(s, at) else { return false };
    let before = s.scene.assets.len();
    if crate::import::import_paths(s, paths) == 0 {
        return true;
    }
    let held = s.history.hold();
    // Last to first, each on top, so the first file ends up on top.
    for asset in (before..s.scene.assets.len()).rev() {
        crate::import::add_asset(s, asset, frame);
    }
    s.history.release(held);
    true
}

/// = and - (by `factor`): time closer or further, the playhead kept where it
/// was on screen (brought to the middle when out of sight).
pub fn zoom_time(s: &mut State, factor: f64) {
    if s.timeline.graph {
        let Some(plot) = s.timeline.graph_plot else { return };
        let (x, first, per) = crate::graph::across(s, crate::graph::frame_area(plot));
        let at = x + (s.scene.frame - first) as f32 * per;
        crate::graph::zoom_time(s, plot, at, factor);
        return;
    }
    let Some((span, fit)) = s.timeline.time_span else { return };
    let per = f64::from(s.timeline.zoom.max(fit));
    let new = (per * factor).clamp(f64::from(fit), f64::from(fit.max(30.0)));
    let before = (s.scene.frame - s.timeline.first) * per;
    let want = if (0.0..=f64::from(span)).contains(&before) { before } else { f64::from(span) / 2.0 };
    s.timeline.zoom = new as f32;
    s.timeline.first = (s.scene.frame - want / new).max(0.0);
}

/// ; : between a frame's detail and the whole Main (Fit to View in the graph).
pub fn zoom_frames_or_all(s: &mut State) {
    if s.timeline.graph {
        crate::graph::fit(s);
        return;
    }
    let Some((_, fit)) = s.timeline.time_span else { return };
    let per = f64::from(s.timeline.zoom.max(fit));
    let detail = f64::from(fit.max(30.0));
    zoom_time(s, if per < detail * 0.999 { detail / per } else { f64::from(fit) / per });
}

/// The reveal keys, as After Effects has them: P, S, R, T, A, L (`property`),
/// U (-2), E, M or F (timelinerows' codes) open the chosen layer onto that
/// alone -- closed where that is all it shows. Pressed twice at once: UU what
/// was changed, and, on a layer that has them, TT the mask opacities, EE what
/// expressions drive, MM every mask setting. With Shift (`add`), added to what shows, or taken from it.
/// Every layer picked shows the same.
pub fn reveal(s: &mut State, property: i32, add: bool) {
    use crate::timelinerows::{EFFECTS_ONLY, EXPRESSIONS, MASK_ALL, MASK_OPACITIES, MASK_PATHS};
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else { return };
    let l = &s.scene.layers[li];
    // The reveals on show: none where the layer is closed or whole.
    let shown: Vec<i32> = if !l.expanded || l.transform_filter == -1 {
        Vec::new()
    } else {
        std::iter::once(l.transform_filter).chain(l.also_shown.iter().copied()).collect()
    };
    let (masked, driven) = (!l.masks.is_empty(), l.p.iter().chain(&l.extra_curves).any(|c| c.has_expression()));
    let other = match property {
        -2 => Some(-4),
        p if p == wavy_core::project::slot::OPACITY as i32 => masked.then_some(MASK_OPACITIES),
        EFFECTS_ONLY => driven.then_some(EXPRESSIONS),
        MASK_PATHS => masked.then_some(MASK_ALL),
        _ => None,
    };
    // Something of it folded by hand: the key brings that back first.
    let folded = s.timeline.reveal_folds.iter().any(|(id, ..)| *id == l.id);
    let twice = s.timeline.reveal_pressed.take().is_some_and(|(key, t)| key == property && t.elapsed() < std::time::Duration::from_millis(500));
    if let (true, Some(other)) = (twice, other) {
        // Shown already before the first press: folded away. With Shift, what
        // showed then stays and this joins it.
        let before = &s.timeline.shown_before;
        let codes = if before.contains(&other) {
            before.iter().copied().filter(|&c| c != other && add).collect()
        } else if add {
            before.iter().copied().chain([other]).collect()
        } else {
            vec![other]
        };
        show_filtered(s, li, codes);
        return;
    }
    if other.is_some() {
        s.timeline.reveal_pressed = Some((property, std::time::Instant::now()));
        s.timeline.shown_before = shown.clone();
    }
    let codes = if add {
        let mut codes = shown;
        match codes.iter().position(|&c| c == property) {
            Some(at) => drop(codes.remove(at)),
            None => codes.push(property),
        }
        codes
    } else {
        let visible = !folded && (shown == [property] || (property == -2 && shown == [-4]));
        if visible {
            Vec::new()
        } else {
            vec![property]
        }
    };
    show_filtered(s, li, codes);
    if property >= 0 {
        s.timeline.graph_prop = Some((li, property as usize));
    }
}

/// The chosen layer `li` and every one picked opened onto what `codes` reveal,
/// or closed where they reveal nothing.
fn show_filtered(s: &mut State, li: usize, codes: Vec<i32>) {
    let mut targets = s.targets();
    targets.push(li);
    targets.retain(|&i| i < s.scene.layers.len());
    for i in targets {
        if codes.is_empty() {
            open_layer(s, i, false);
        } else {
            show_only(s, i, &codes);
        }
    }
    s.dirty = true;
}

/// Layer `i` opened onto what the reveals `codes` show, every heading open.
pub(crate) fn show_only(s: &mut State, i: usize, codes: &[i32]) {
    let l = Arc::make_mut(&mut s.scene.layers[i]);
    (l.expanded, l.transform_filter, l.also_shown) = (true, codes[0], codes[1..].to_vec());
    s.timeline.reveal_folds.retain(|(id, ..)| *id != l.id);
}

/// Layer `i` opened or closed, as its arrow does: open, everything it has is
/// there again, whatever a reveal key showed last.
pub(crate) fn open_layer(s: &mut State, i: usize, open: bool) {
    let l = Arc::make_mut(&mut s.scene.layers[i]);
    (l.expanded, l.transform_filter, l.also_shown) = (open, -1, Vec::new());
}

/// Whether a heading's section shows its rows: `own`, as the layer keeps it,
/// or, while a reveal key picks the rows, unless it was folded since.
fn heading_open(s: &State, l: &Layer, section: u8, key: &Wtf8, own: bool) -> bool {
    if l.transform_filter == -1 { own } else { !s.timeline.reveal_folds.contains(&(l.id.clone(), section, key.clone())) }
}

/// A heading's arrow clicked.
fn fold_heading(s: &mut State, i: usize, section: u8, key: &Wtf8) {
    let l = &mut s.scene.layers[i];
    if l.transform_filter == -1 {
        toggle_section(Arc::make_mut(l), section, key);
    } else {
        let heading = (l.id.clone(), section, key.clone());
        if !s.timeline.reveal_folds.remove(&heading) {
            s.timeline.reveal_folds.insert(heading);
        }
    }
    s.dirty = true;
}

/// A layer row twice over (its name or its time side): a group opens, a Layer
/// Struktur folds, a text layer is typed into.
fn open_row(s: &mut State, i: usize, at: Pos2, left: f32, cols: Cols) -> bool {
    let x = at.x - left;
    let columns = at.x >= cols.parent() && at.x < cols.edge();
    let Some(l) = s.scene.layers.get(i) else { return false };
    if l.kind == "group" {
        s.open_group(i);
    } else if l.is_structure() && x >= cols.c.no && !columns {
        let open = !l.expanded;
        Arc::make_mut(&mut s.scene.layers[i]).expanded = open;
        s.dirty = true;
    } else if l.kind == "text" && x >= cols.c.no && !columns {
        if l.locked {
            s.status = locked_words(l);
        } else {
            crate::typing::start(s, i);
        }
    } else {
        return false;
    }
    true
}

/// Every key that can be picked, where it is drawn: the graph's curve, or
/// the property rows of unlocked layers in sight.
#[allow(clippy::too_many_arguments)]
fn key_points(s: &State, graph: bool, curve: Option<(usize, usize, crate::graph::Mapping)>, rows: &[Row], tops: &[f32], rows_rect: Rect, scrolled: f32, x_of: &dyn Fn(f64) -> f32) -> Vec<(crate::graphedit::Pick, Pos2)> {
    let mut points = Vec::new();
    if graph {
        if let Some((li, p, map)) = curve {
            if s.timeline.graph_speed {
                return crate::speedgraph::key_points(s, li, p, &map, x_of);
            }
            if let Some(l) = s.scene.layers.get(li) {
                for (k, key) in l.at(p).map_or(&[][..], |c| c.keys.keys()).iter().enumerate() {
                    points.push(((li, p, k), Pos2::new(x_of(l.start + key.frame), map.y_of(key.value))));
                }
            }
        }
        return points;
    }
    for (row, &top) in rows.iter().zip(tops) {
        let Row::Property(PropertyRow { layer: li, axes, .. }) = row else { continue };
        let y = rows_rect.top() + top - scrolled + PROP() / 2.0;
        let l = &s.scene.layers[*li];
        if l.locked || y < rows_rect.top() || y > rows_rect.bottom() {
            continue;
        }
        for &p in axes {
            for (k, key) in l.at(p).map_or(&[][..], |c| c.keys.keys()).iter().enumerate() {
                points.push(((*li, p, k), Pos2::new(x_of(l.start + key.frame), y)));
            }
        }
    }
    points
}

/// The layer marker under the pointer: on the upper part of its layer's bar.
fn marker_under(s: &State, rows: &[Row], tops: &[f32], y: f32, x: f32, x_of: &dyn Fn(f64) -> f32) -> Option<(usize, usize)> {
    let (row, _) = rows.iter().zip(tops).find(|(row, &top)| matches!(row, Row::Layer(_)) && y >= top && y < top + ROW() * 0.6)?;
    let i = layer_of(row);
    let l = s.scene.layers.get(i)?;
    let start = crate::layertools::source_start(l, s.scene.fps);
    crate::layertools::layer_markers(l)
        .iter()
        .enumerate()
        .map(|(m, marker)| (m, start + marker.frame))
        .filter(|&(_, at)| at >= l.start - 1e-6 && at <= l.start + l.duration + 1e-6 && (x_of(at) - x).abs() < 5.0)
        .min_by(|a, b| (x_of(a.1) - x).abs().total_cmp(&(x_of(b.1) - x).abs()))
        .map(|(m, _)| (i, m))
}

/// A layer's own markers: a small tab hanging from the top of its bar, a
/// faint line down it, its name beside it.
fn draw_layer_markers(painter: &egui::Painter, s: &State, l: &Layer, bar: Rect, x_of: &dyn Fn(f64) -> f32, picked: bool, taken: Option<Rect>) {
    let markers = crate::layertools::layer_markers(l);
    if markers.is_empty() {
        return;
    }
    let start = crate::layertools::source_start(l, s.scene.fps);
    let painter = painter.with_clip_rect(bar.expand2(Vec2::new(5.0, 2.0)).intersect(painter.clip_rect()));
    let mut last = f32::MIN;
    for m in &markers {
        let at = start + m.frame;
        if at < l.start - 1e-6 || at > l.start + l.duration + 1e-6 {
            continue;
        }
        let x = x_of(at);
        if x - last < 3.0 && m.label.is_empty() {
            continue;
        }
        last = x;
        let tab = if let Some(own) = markers::label_colour(m.color) {
            own
        } else if m.beat {
            theme::hex(0x8C98FF)
        } else {
            theme::hex(0xFFB84D)
        };
        let faded = |a: u8| Color32::from_rgba_unmultiplied(tab.r(), tab.g(), tab.b(), a);
        if m.duration > 0.0 {
            let end = x_of(at + m.duration);
            painter.rect_filled(Rect::from_min_max(Pos2::new(x, bar.top() + 1.0), Pos2::new(end.max(x + 1.0), bar.top() + 4.0)), 1.0, faded(160));
        }
        painter.line_segment([Pos2::new(x, bar.top() + 5.0), Pos2::new(x, bar.bottom())], Stroke::new(1.0, faded(110)));
        painter.add(Shape::convex_polygon(vec![Pos2::new(x - 3.5, bar.top()), Pos2::new(x + 3.5, bar.top()), Pos2::new(x, bar.top() + 5.0)], tab, Stroke::new(1.0, theme::hex(0x1E1E24))));
        // (Nor over what else is written there.)
        if !m.label.is_empty() && taken.is_none_or(|taken| x > taken.right() || x < taken.left() - 24.0) {
            let ink = if picked { Color32::WHITE } else { theme::hex(0xFFD9A0) };
            let room = Rect::from_min_size(Pos2::new(x + 4.0, bar.top()), Vec2::new(taken.filter(|taken| x < taken.left()).map_or(160.0, |taken| taken.left() - x - 6.0), bar.height()));
            elided(&painter, room, &m.label.to_string(), FontId::proportional(9.0), ink);
        }
    }
}

/// Where the Timeline is scrolled to and what it is doing.
#[derive(Default)]
pub struct View {
    pub scroll: f32,
    /// Pixels a frame; 0 fits the Main.
    pub zoom: f32,
    /// The first frame shown when zoomed in.
    pub first: f64,
    pub drag: Option<Drag>,
    /// A layer being renamed, and its name so far.
    pub renaming: Option<(usize, String)>,
    /// The layer a context menu was opened on.
    pub menu_layer: Option<usize>,
    /// The property row it was opened on, if it was one.
    pub menu_prop: Option<(usize, usize)>,
    /// The mask heading it was opened on, if it was one: layer and mask.
    pub menu_mask: Option<(usize, usize)>,
    /// The heading under a layer it was opened on: layer, section and key.
    pub menu_section: Option<(usize, u8, Wtf8)>,
    /// A menu opened where there is no row: the Main's.
    pub menu_empty: bool,
    /// The rows picked, and the one a Shift click reaches from.
    pub picks: Vec<crate::rowpicks::Pick>,
    pub anchor: Option<crate::rowpicks::Pick>,
    /// A menu opened on the ruler or on a marker.
    pub menu_mark: Option<markers::Menu>,
    /// The pointer over the Main's end in the ruler.
    pub end_hover: bool,
    /// A menu opened on a keyframe: the picked keyframes' own.
    pub menu_key: bool,
    /// A menu opened on the Graph Editor with no keyframe picked: its own.
    pub menu_graph: bool,
    /// The last press was taken by keys, the graph or the playhead: its
    /// click does nothing else.
    pub press_taken: bool,
    /// Which reveal key was last pressed and when, and what the layer showed
    /// before it: pressed again at once it reveals its other (UU, TT, EE, MM).
    pub reveal_pressed: Option<(i32, std::time::Instant)>,
    pub shown_before: Vec<i32>,
    /// The headings folded by hand while a reveal key picks their layer's rows:
    /// the layer's id, the section and its key.
    pub reveal_folds: std::collections::HashSet<(Wtf8, u8, Wtf8)>,
    /// The bars' width in pixels and the least pixels a frame, and the Graph
    /// Editor's plot, as last shown.
    pub time_span: Option<(f32, f32)>,
    pub graph_plot: Option<Rect>,
    /// A layer number being typed, and when.
    pub number_typed: Option<(usize, std::time::Instant)>,
    /// The label column's columns, and its width once its divider is
    /// dragged.
    pub widths: Widths,
    pub label_width: Option<f32>,
    /// That of a phone's.
    pub names_width: Option<f32>,
    /// On a phone: the layer it is chosen for what it hangs on, or (`true`) its matte, and
    /// where that was asked.
    pub choosing: Option<(usize, bool, Pos2)>,
    /// How fast the rows and the time go on after a finger that pushed them, in points a
    /// second.
    pub glides: Vec2,
    /// The time shown with the frame large (kept with the settings), and
    /// the frame its scrubbing began at.
    pub time_as_frames: Option<bool>,
    pub time_from: Option<f64>,
    /// Where frames were drawn: the area, frame `start`'s x and the pixels a
    /// frame.
    pub time_map: Option<(Rect, f32, f64, f32)>,
    /// The playhead's frame when the time was last followed (follow_playhead).
    pub followed: Option<f64>,
    /// The Graph Editor shown in place of the bars, and the property it
    /// shows (the one last picked).
    pub graph: bool,
    pub graph_prop: Option<(usize, usize)>,
    /// The Graph Editor's own zoom (0 or 1 fitted) and pan, and Fit Keys to
    /// View.
    pub graph_zoom: Vec2,
    pub graph_pan: Vec2,
    pub graph_fit_keys: bool,
    /// The Graph Editor draws the speed graph, not the value graph (kept with
    /// the settings, not with the project).
    pub graph_speed: bool,
    /// What the layers' names are searched for.
    pub search: String,
    /// The expression being written in its row (exprfield.rs).
    pub expression: Option<crate::exprfield::Writing>,
    /// What is wrong with each expression row shown, by layer id and its
    /// first property, as last worked out.
    pub expr_wrong: std::collections::HashMap<(Wtf8, usize), String>,
    /// The expressions whose Graph Editor curve shows what they make of it
    /// (Show Post-Expression Graph), by layer id and property.
    pub post_expression: std::collections::HashSet<(Wtf8, usize)>,
}

/// The tab row, and the controls under it.
const TABS: f32 = 24.0;
const CONTROLS: f32 = 38.0;
/// The ruler, a layer's row, a property's row. On a phone the ruler is as high as a finger
/// needs it; the rows are as low as what is on them lets them be, for there is little room,
/// and a property has two lines: its name, and under it its values.
#[allow(non_snake_case)]
fn RULER() -> f32 {
    small::pick(30.0, 26.0)
}
#[allow(non_snake_case)]
fn ROW() -> f32 {
    small::pick(21.0, 22.0)
}
#[allow(non_snake_case)]
fn PROP() -> f32 {
    small::pick(28.0, if for_a_finger() { 19.0 } else { 17.0 })
}
/// A heading's: as low as the rows under it, as After Effects has them.
#[allow(non_snake_case)]
fn HEAD() -> f32 {
    small::pick(ROW(), if for_a_finger() { ROW() } else { PROP() })
}
/// Whether the rows are touched, on an iPad as well as on a phone: they keep the height a
/// finger finds.
fn for_a_finger() -> bool {
    static TOUCHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TOUCHED.get_or_init(|| crate::touch::folder().is_some())
}
/// The first of those two lines: the second, where a finger changes the values, is higher.
const NAME: f32 = 12.0;
/// How near a bar's end a press trims it.
#[allow(non_snake_case)]
fn EDGE() -> f32 {
    small::pick(12.0, 6.0)
}
/// The least a phone's columns are given.
const NARROW: f32 = 110.0;
/// The room before frame 0, and with it that after the last.
#[allow(non_snake_case)]
fn LEAD() -> f32 {
    small::pick(finger::BEFORE_TIME, 12.0)
}
#[allow(non_snake_case)]
fn AROUND() -> f32 {
    small::pick(finger::BEFORE_TIME + finger::AFTER_TIME, 30.0)
}
/// How near the names a property's values begin at the nearest, and how much is kept for a line
/// of them, with the pick whip after it ([`Cols::values`]).
const NEAREST: f32 = 244.0;
const VALUES_TAKE: f32 = 180.0;
/// How far into its column the cell of a layer's mode is.
const MODE_IN: f32 = 2.0;
/// Where a property's keys are gone through, on a computer: under the switches of its layer,
/// as After Effects has it, in their middle.
const KEYS: f32 = BEFORE_WIDE / 2.0;

/// A layer's switches stand in two groups, their squares close together: those
/// before its name, in After Effects' order, and those after all else.
const BEFORE: [Switch; 4] = [Switch::Hide, Switch::Audio, Switch::Isolate, Switch::Lock];
const AFTER: [Switch; 3] = [Switch::Tuck, Switch::Three, Switch::Blur];
/// How wide each is, square and gap.
const SWITCH: f32 = 16.0;
/// How far those before the name reach: the layer's arrow and label are next.
const BEFORE_WIDE: f32 = SWITCH * BEFORE.len() as f32;
/// What keeps those after all else apart from the matte's cell and the time,
/// and how wide they are with it.
const APART: f32 = 6.0;
const AFTER_WIDE: f32 = APART + SWITCH * AFTER.len() as f32 + 4.0;
/// How much farther right the rows under a layer stand than their numbers say:
/// those are the Qt Timeline's, with three switches before a layer's arrow.
pub(crate) const UNDER: f32 = BEFORE_WIDE - 3.0 * SWITCH;

/// A layer's own colour (layerIdentityColor).
pub(crate) fn identity(l: &Layer) -> Color32 {
    if l.label_color.is_valid() {
        let [r, g, b, _] = l.label_color.rgba_f();
        let own = Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
        return theme::pick(mix(own, Color32::from_gray(0x80), 0.25), own);
    }
    if theme::classic() {
        // Quieter ones, for names in dark letters to be read on.
        return theme::two(0, match l.kind.as_bytes() {
            b"text" => 0xC4A24D,
            b"shape" => 0x5F9A86,
            b"fill" => 0x8A73A8,
            b"effect" => 0xB9644A,
            b"particles" => 0xA8688F,
            b"model" => 0x5D87A6,
            b"video" => 0x73879A,
            b"audio" => 0x4C9A93,
            b"image" => 0x6A9E70,
            b"camera" => 0xB3617A,
            b"light" => 0xC2A66C,
            _ if l.is_structure() => 0x8398B0,
            _ => 0x85858C,
        });
    }
    theme::hex(match l.kind.as_bytes() {
        b"text" => 0xF0C050,
        b"shape" => 0x00D4A0,
        b"fill" => 0xB070F0,
        b"effect" => 0xE8704A,
        b"particles" => 0xE878C8,
        b"model" => 0x5AB4E8,
        b"video" => 0x6B808E,
        b"audio" => 0x30C0B0,
        b"image" => 0x50C070,
        b"camera" => 0xF06080,
        b"light" => 0xFFD27A,
        b"empty" => 0x808090,
        _ if l.is_structure() => 0x8FA8C8,
        _ => 0x707080,
    })
}

/// A colour of the layer's as egui draws it.
pub(crate) fn seen(c: Color) -> Color32 {
    let [r, g, b, a] = c.rgba_f();
    Color32::from_rgba_unmultiplied((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, (a * 255.0) as u8)
}

fn mix(base: Color32, to: Color32, amount: f32) -> Color32 {
    let part = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount) as u8;
    Color32::from_rgb(part(base.r(), to.r()), part(base.g(), to.g()), part(base.b(), to.b()))
}

/// Where each row begins below the ruler, and where the last ends.
fn tops_of(rows: &[Row]) -> (Vec<f32>, f32) {
    let mut total = 0.0;
    let tops = rows
        .iter()
        .map(|row| {
            let top = total;
            total += height(row);
            top
        })
        .collect();
    (tops, total)
}

fn height(row: &Row) -> f32 {
    match row {
        Row::Property(..) => PROP(),
        Row::Group(..) => HEAD(),
        Row::Expression(e) => crate::exprfield::height(e),
        Row::Layer(_) => ROW(),
    }
}

fn layer_of(row: &Row) -> usize {
    match row {
        Row::Layer(i) | Row::Group(i, _, _) => *i,
        Row::Property(p) => p.layer,
        Row::Expression(e) => e.layer,
    }
}

pub(crate) fn rows_of(s: &State) -> Vec<Row> {
    let mut rows = Vec::new();
    let any_light = s.scene.layers.iter().any(|l| l.kind == "light");
    let query = s.timeline.search.trim().to_lowercase();
    // Under a Layer Struktur: shown while every fold above is open; tucked
    // away with a tucked one while Hide Tucked Layers is on. A structure comes
    // before its members, so one pass knows both.
    let hide = crate::layertools::hides_tucked(&s.scene);
    let mut holders: std::collections::HashMap<&Wtf8, (bool, bool)> = Default::default();
    for (i, l) in s.scene.layers.iter().enumerate() {
        if l.group_id != s.group {
            continue;
        }
        let (mut shown, mut tucked) = (true, hide && crate::layertools::switched(l, "tucked"));
        if let Some(&(open, away)) = holders.get(&l.structure_id).filter(|_| !l.structure_id.is_empty()) {
            shown = open;
            tucked = tucked || away;
        }
        if l.is_structure() {
            holders.insert(&l.id, (shown && l.expanded, tucked));
        }
        if tucked || if query.is_empty() { !shown } else { !l.name.to_string().to_lowercase().contains(&query) } {
            continue;
        }
        rows.push(Row::Layer(i));
        // A structure's fold opens onto its layers: it has no properties.
        if !l.expanded || l.is_structure() {
            continue;
        }
        let from = rows.len();
        layer_rows(&s.scene, i, any_light, &s.failing_expressions, &mut rows);
        if l.transform_filter != -1 {
            crate::timelinerows::fold(&mut rows, from, |section, key| !heading_open(s, l, section, key, true));
        }
        // After Effects' expression rows, under the properties they drive.
        let mut k = from;
        while k < rows.len() {
            if let Row::Property(p) = &rows[k] {
                let under = crate::exprfield::rows_under(s, p);
                let n = under.len();
                rows.splice(k + 1..k + 1, under.into_iter().map(Row::Expression));
                k += n;
            }
            k += 1;
        }
    }
    rows
}

/// The label column's adjustable widths, as the Qt Timeline keeps them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Widths {
    /// The right edges of the Label column and of the number column.
    pub hide: f32,
    pub no: f32,
    /// From Parent's left to the label column's right.
    pub link: f32,
    pub blend: f32,
    pub matte: f32,
}

impl Default for Widths {
    fn default() -> Widths {
        Widths { hide: BEFORE_WIDE + 36.0, no: BEFORE_WIDE + 60.0, link: 204.0 + AFTER_WIDE, blend: 64.0, matte: 80.0 }
    }
}

/// A rule of the label column that drags: a column's left, or the column's
/// own right edge.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rule {
    Hide,
    No,
    Link,
    Blend,
    Matte,
    Edge,
}

impl Widths {
    /// The least the columns take, a short name among them.
    fn narrowest(self) -> f32 {
        self.no + self.link + 50.0
    }

    /// `rule` dragged to `x` in a label column `w` wide (measured from its
    /// left), in a Timeline `width` wide: the Qt Timeline's limits.
    fn drag(&mut self, rule: Rule, x: f32, w: &mut f32, width: f32) {
        let after = *w - AFTER_WIDE;
        let matte_left = after - self.matte;
        let blend_left = matte_left - self.blend;
        let within = |v: f32, low: f32, high: f32| v.clamp(low, high.max(low));
        match rule {
            Rule::Edge => *w = within(x, self.narrowest(), width - 180.0),
            // (Never over the label.)
            Rule::Hide => self.hide = within(x, BEFORE_WIDE + 32.0, self.no - 20.0),
            Rule::No => self.no = within(x, self.hide + 20.0, *w - self.link - 30.0),
            Rule::Link => self.link = within(*w - x, AFTER_WIDE + self.blend + self.matte + 25.0, *w - self.no - 30.0),
            Rule::Blend => self.blend = within(matte_left - x, 35.0, matte_left - (*w - self.link) - 20.0),
            Rule::Matte => self.matte = within(after - x, 45.0, after - blend_left - 35.0),
        }
        // The Parent column keeps room for what stands after it.
        if matches!(rule, Rule::Blend | Rule::Matte) {
            self.link = self.link.max(AFTER_WIDE + self.blend + self.matte + 20.0);
        }
    }
}

#[derive(Clone, Copy)]
struct Cols {
    left: f32,
    /// How wide the columns are laid out, and how much of that shows: a
    /// Timeline too narrow for them all cuts the last ones off.
    w: f32,
    shown: f32,
    c: Widths,
    /// A phone's: of all of them the arrow, the eye and the name,
    few: bool,
    /// or, by the bars, which have the names, the marks of finger.rs.
    marks: bool,
}

/// Where a heading has what it has besides its name: the middle of its eye, what its picture
/// is counted from, and where the values begin under it, or what is touched at its end.
#[derive(Clone, Copy)]
pub(crate) struct Places {
    pub eye: f32,
    pub under: f32,
    pub values: f32,
}

/// How far each Layer Struktur a layer is in moves its name.
fn deeper() -> f32 {
    small::pick(12.0, 20.0)
}

impl Cols {
    /// The columns `shown` wide, none of them pushed into another.
    fn new(left: f32, shown: f32, c: Widths) -> Cols {
        Cols { left, w: shown.max(c.narrowest()), shown, c, few: false, marks: false }
    }
    /// In a phone's Graph Editor, where all of them would leave the time no room: a layer's
    /// arrow, its eye, and its name with what it is, `shown` wide. The rest of them lies past
    /// that, where nothing is drawn or touched: it is in the menu of a finger held on the name.
    fn names(left: f32, shown: f32) -> Cols {
        let c = Widths { hide: 46.0, no: 46.0, ..Widths::default() };
        Cols { left, w: shown + c.link, shown, c, few: true, marks: false }
    }
    /// A phone's by the bars: the marks, `shown` wide.
    fn marks(left: f32, shown: f32) -> Cols {
        let c = Widths { hide: shown, no: shown, ..Widths::default() };
        Cols { left, w: shown + c.link, shown, c, few: true, marks: true }
    }
    /// How wide each of the marks is.
    fn mark(self) -> f32 {
        self.shown / finger::MARKS
    }
    fn hide(self) -> f32 {
        self.left + self.c.hide
    }
    fn no(self) -> f32 {
        self.left + self.c.no
    }
    fn parent(self) -> f32 {
        self.left + if self.marks { self.shown - self.mark() } else { self.w - self.c.link }
    }
    fn blend(self) -> f32 {
        if self.marks { self.edge() } else { self.matte() - self.c.blend }
    }
    fn matte(self) -> f32 {
        self.after() - self.c.matte
    }
    /// Where the values of the rows under a layer begin, and what a heading has besides its
    /// name: one column, under the layers' modes, as far from the names as After Effects has
    /// them and like there taken along when the columns are dragged -- but never so near that
    /// the names have no room, nor so far that the values have none.
    fn values(self) -> f32 {
        self.left + (self.blend() + MODE_IN - self.left).min(self.shown - VALUES_TAKE).max(UNDER + NEAREST)
    }
    /// Where the switches after all else have their room.
    fn after(self) -> f32 {
        self.left + self.w - AFTER_WIDE
    }
    /// The two groups of switches, each with where its first one's room begins.
    fn groups(self) -> [(f32, &'static [Switch]); 2] {
        [(self.left, &BEFORE), (self.after() + APART, &AFTER)]
    }
    /// The middle of a switch.
    fn switch(self, switch: Switch) -> f32 {
        if self.marks {
            return finger::SWITCHES.iter().position(|&s| s == switch).map_or(f32::NAN, |n| self.left + self.mark() * (n as f32 + 1.5));
        }
        if self.few && BEFORE.contains(&switch) {
            // (The one there is, a sound's in place of the eye.)
            return self.left + 35.0;
        }
        let place = |(from, group): (f32, &[Switch])| group.iter().position(|&s| s == switch).map(|n| from + SWITCH * (n as f32 + 0.5));
        self.groups().into_iter().find_map(place).unwrap_or(f32::NAN)
    }
    /// The middles of a layer's arrow and of its label.
    fn arrow(self) -> f32 {
        self.left + if self.few { 13.0 } else { BEFORE_WIDE + 8.0 }
    }
    /// Whether that is touched at `x`.
    fn on_arrow(self, x: f32) -> bool {
        if self.few {
            return (self.left..self.left + if self.marks { self.mark() } else { 24.0 }).contains(&x);
        }
        (self.arrow() - x).abs() <= 8.0
    }
    fn label(self) -> f32 {
        self.left + BEFORE_WIDE + 24.0
    }
    /// What the numbers of the rows under a layer are counted from.
    fn under(self) -> f32 {
        self.left + if self.few { -59.0 } else { UNDER }
    }
    fn edge(self) -> f32 {
        self.left + self.shown
    }
    /// The name column's heading, shorter where the whole does not fit.
    fn name_heading(self) -> &'static str {
        if self.parent() - self.no() >= 72.0 { "Layer Name" } else { "Name" }
    }
    /// The rule under `x` that drags: a column's left only on the headings,
    /// the column's right edge anywhere.
    fn rule_at(self, x: f32, heading: bool) -> Option<Rule> {
        let near = |to: f32| (x - to).abs() < if self.few { 9.0 } else { 5.0 };
        if self.few {
            // (A finger's own: under the headings the keys and bars begin there.)
            return (heading && near(self.edge())).then_some(Rule::Edge);
        }
        let tops = [
            (self.hide(), Rule::Hide),
            (self.no(), Rule::No),
            (self.parent(), Rule::Link),
            (self.blend(), Rule::Blend),
            (self.matte(), Rule::Matte),
        ];
        tops.into_iter().find(|&(to, _)| heading && to < self.edge() && near(to)).map(|(_, rule)| rule).or_else(|| near(self.edge()).then_some(Rule::Edge))
    }
    fn parent_cell(self, top: f32) -> Rect {
        if self.marks {
            return Rect::from_min_max(Pos2::new(self.parent(), top), Pos2::new(self.edge(), top + ROW()));
        }
        Rect::from_min_max(Pos2::new(self.parent() + 4.0, top + 3.0), Pos2::new(self.blend() - 4.0, top + 19.0))
    }
    /// The matte's name, with room after it for its inverting.
    fn matte_cell(self, top: f32) -> Rect {
        if self.marks {
            return Rect::NOTHING;
        }
        Rect::from_min_size(Pos2::new(self.matte() + 2.0, top + 3.0), Vec2::new(self.c.matte - 24.0, 16.0))
    }
    /// The columns' rules, each of the switches before the name among them.
    fn rules(self) -> impl Iterator<Item = f32> {
        let switches = (1..=BEFORE.len()).map(move |n| self.left + SWITCH * n as f32);
        switches.chain([self.hide(), self.no(), self.parent(), self.blend(), self.matte(), self.after()])
    }
    /// The lines between Classic's headings, where After Effects has them: one from each
    /// column to the next, none among the switches of a group, each in the gap between the
    /// cells below it.
    fn dividers(self) -> [f32; 7] {
        [self.left + BEFORE_WIDE + 2.0, self.hide(), self.no(), self.parent(), self.blend() - 1.0, self.matte() - 1.0, self.after() + 1.0]
    }
}

/// The Timeline's Shift-snap (snap): a frame caught on the Main's first and
/// last frames, the playhead (`playhead`), the markers (and where those that
/// last end), the layers' own, and the keys of the layers' own properties --
/// not those in `skip` -- within `reach` frames.
pub fn snap_frame(scene: &Scene, f: f64, playhead: bool, skip: &std::collections::BTreeSet<(usize, usize, usize)>, reach: f64) -> f64 {
    snap_held(scene, f, playhead, skip, reach, Held::Nothing)
}

/// The same, a marker being dragged (or its end) left out.
pub fn snap_held(scene: &Scene, f: f64, playhead: bool, skip: &std::collections::BTreeSet<(usize, usize, usize)>, reach: f64, held: Held) -> f64 {
    let mut best = (f, reach);
    let mut test = |t: f64| {
        let gap = (t - f).abs();
        if gap < best.1 {
            best = (t, gap);
        }
    };
    test(0.0);
    test(f64::from(scene.frames - 1));
    if playhead {
        test(scene.frame);
    }
    for (i, m) in scene.markers.iter().enumerate() {
        if held != Held::Marker(i) {
            test(m.frame);
        }
        if m.duration > 0.0 && held != Held::MarkerSpan(i) {
            test(m.frame + m.duration);
        }
    }
    for (li, l) in scene.layers.iter().enumerate() {
        for (i, m) in wavy_core::project::layer_markers(l).iter().enumerate() {
            let at = wavy_core::project::layer_marker_frame(l, m, scene.fps);
            if held != Held::Layer(li, i) {
                test(at);
            }
            if m.duration > 0.0 && held != Held::LayerSpan(li, i) {
                test(at + m.duration);
            }
        }
    }
    for (li, l) in scene.layers.iter().enumerate() {
        for p in 0..wavy_core::project::PROPERTY_COUNT {
            if let Some(curve) = l.at(p) {
                for (k, key) in curve.keys.keys().iter().enumerate() {
                    if !playhead || !skip.contains(&(li, p, k)) {
                        test(l.start + key.frame);
                    }
                }
            }
        }
    }
    best.0
}

pub fn property_label(s: &State, li: usize, p: usize) -> String {
    property_name(&s.scene.layers[li], p)
}

/// How high that is which stands over the headings: the tab row and the controls, on a
/// phone the controls alone, with the way out over them in a group.
fn title_high(s: &State) -> f32 {
    CONTROLS + if !small::now() { TABS } else if s.group.is_empty() { 0.0 } else { WAY_OUT }
}
const WAY_OUT: f32 = 30.0;

/// The controls on a phone: a row pushed along by the finger, what is used the most first,
/// without the time, which stands under the picture there.
fn few_controls(ui: &mut egui::Ui, s: &mut State, area: Rect) {
    ui.painter_at(area).rect_filled(area, 0.0, theme::hex(0x1E1E1E));
    if !s.group.is_empty() {
        let way = Rect::from_min_size(area.min, Vec2::new(area.width(), WAY_OUT));
        let r = ui.interact(way, ui.scope_id().with("out of the group"), Sense::click());
        let painter = ui.painter_at(way);
        painter.rect_filled(way, 0.0, theme::hex(if r.is_pointer_button_down_on() { 0x333333 } else { 0x282828 }));
        let ink = theme::hex(0xE2E2E2);
        let x = way.left() + 14.0;
        painter.add(Shape::line(vec![Pos2::new(x + 3.0, way.center().y - 5.0), Pos2::new(x - 2.0, way.center().y), Pos2::new(x + 3.0, way.center().y + 5.0)], Stroke::new(1.6, ink)));
        let names = trail(s).into_iter().map(|(_, name)| name).collect::<Vec<_>>().join("  \u{203A}  ");
        elided(&painter, Rect::from_min_max(Pos2::new(x + 12.0, way.top()), way.max - Vec2::new(8.0, 0.0)), &names, FontId::proportional(12.0), ink);
        if r.clicked() {
            let out = s.scene.layers.iter().find(|l| l.id == s.group).map(|l| l.group_id.clone()).unwrap_or_default();
            s.leave_group(out);
        }
    }
    let row = Rect::from_min_max(Pos2::new(area.left(), area.bottom() - CONTROLS), area.max);
    let mut inside = ui.new_child(egui::UiBuilder::new().id_salt("timeline controls").max_rect(row));
    inside.set_clip_rect(row.intersect(ui.clip_rect()));
    small::along(&mut inside, "timeline controls along", CONTROLS, |ui| {
        const EACH: f32 = 34.0;
        // How the keys ease that are picked, and in the graph.
        let eases = s.timeline.graph || !s.keys.is_empty();
        let ease = if eases { 8.0 * EASE() + 10.0 } else { 0.0 };
        let (room, _) = ui.allocate_exact_size(Vec2::new(6.0 + 4.0 * EACH + 10.0 + ease + 164.0 + 166.0, CONTROLS), Sense::hover());
        let mid = room.center().y;
        let line = |ui: &egui::Ui, x: f32| {
            ui.painter().line_segment([Pos2::new(x, mid - 11.0), Pos2::new(x, mid + 11.0)], Stroke::new(1.0, theme::hex(0x3A3A3A)));
        };
        let mut x = room.left() + 6.0;
        let at = |n: f32| x + EACH * (n + 0.5);
        masters(ui, s, [at(3.0), at(1.0), at(2.0), at(0.0)], mid, Vec2::new(EACH - 2.0, 32.0));
        x += 4.0 * EACH + 5.0;
        line(ui, x);
        x += 5.0;
        if eases {
            easing_bar(ui, s, x + EASE() / 2.0, mid);
            x += 8.0 * EASE() + 5.0;
            line(ui, x);
            x += 5.0;
        }
        look_bar(ui, s, x - 276.0, mid);
        x += 164.0;
        search_field(ui, s, Rect::from_min_size(Pos2::new(x, mid - 12.0), Vec2::new(158.0, 24.0)));
    });
    let foot = area.bottom() - 0.5;
    ui.painter().line_segment([Pos2::new(area.left(), foot), Pos2::new(area.right(), foot)], Stroke::new(1.0, theme::hex(0x141416)));
}

/// The tab row and the controls under it (the timeline dock's title).
fn title(ui: &mut egui::Ui, s: &mut State, area: Rect) {
    if small::now() {
        return few_controls(ui, s, area);
    }
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, theme::hex(0x1E1E1E));
    let rule = Stroke::new(1.0, theme::hex(0x141416));
    for y in [area.top() + TABS - 0.5, area.bottom() - 0.5] {
        painter.line_segment([Pos2::new(area.left(), y), Pos2::new(area.right(), y)], rule);
    }
    let left = area.left();
    let mid = area.top() + TABS / 2.0;
    if theme::classic() {
        classic_tabs(ui, s, Rect::from_min_size(area.min, Vec2::new(area.width(), TABS)));
        controls(ui, s, area);
        return;
    }
    let handle = painter.text(Pos2::new(left + 10.0, mid), Align2::LEFT_CENTER, "\u{1F3AC} Timeline", theme::bold(10.0), theme::hex(0xA0A5B5));
    let grip = ui.interact(handle.expand2(Vec2::new(6.0, 4.0)), ui.scope_id().with("timeline grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
    crate::carry::start(s, Tab::Timeline, &grip);
    let mut x = handle.right() + 10.0;
    painter.line_segment([Pos2::new(x, mid - 6.0), Pos2::new(x, mid + 6.0)], Stroke::new(1.0, theme::hex(0x282828)));
    x += 8.0;

    // Where the Timeline is: the Main, and each group opened on the way.
    let trail = trail(s);
    let last = trail.len() - 1;
    let mut go = None;
    for (n, (id, name)) in trail.into_iter().enumerate() {
        let (ink, fill, edge) = if n == 0 { (0x2D8CFF, 0x1B2636, 0x285A9E) } else { (0x4DA3FF, 0x172435, 0x244C80) };
        let galley = painter.layout_no_wrap(name, theme::bold(10.0), theme::hex(ink));
        let place = Rect::from_min_size(Pos2::new(x, mid - 9.0), Vec2::new(galley.size().x + 14.0, 18.0));
        let r = ui.interact(place, ui.scope_id().with(("crumb", n)), Sense::click());
        painter.rect(place, CornerRadius::same(2), theme::hex(if r.hovered() { 0x223348 } else { fill }), Stroke::new(1.0, theme::hex(edge)), StrokeKind::Inside);
        painter.galley(Pos2::new(place.left() + 7.0, mid - galley.size().y / 2.0), galley, theme::hex(ink));
        if r.clicked() && n != last {
            go = Some(id);
        }
        x = place.right() + 3.0;
        if n != last {
            x = painter.text(Pos2::new(x, mid), Align2::LEFT_CENTER, "\u{203A}", theme::bold(11.0), theme::hex(0x555A6E)).right() + 3.0;
        }
    }
    if let Some(id) = go {
        s.leave_group(id);
    }
    // Float and close.
    for (k, (tip, ask)) in [("Close Timeline", WindowAsk::Close(Tab::Timeline)), ("Float / Dock Timeline", if s.carry.floating.contains(&Tab::Timeline) { WindowAsk::Dock(Tab::Timeline) } else { WindowAsk::Float(Tab::Timeline) })].into_iter().enumerate() {
        let at = Rect::from_center_size(Pos2::new(area.right() - 14.0 - 20.0 * k as f32, mid), Vec2::splat(16.0));
        let r = ui.interact(at, ui.scope_id().with(("timeline mark", k)), Sense::click()).on_hover_text(tip);
        if r.hovered() {
            painter.rect_filled(at, 2.0, theme::hex(0x282828));
        }
        let ink = Stroke::new(1.0, theme::hex(0x8A8E9C));
        painter.rect_stroke(at.shrink(2.0), 1.0, ink, StrokeKind::Inside);
        if k == 0 {
            let c = at.shrink(5.0);
            painter.line_segment([c.left_top(), c.right_bottom()], ink);
            painter.line_segment([c.right_top(), c.left_bottom()], ink);
        } else {
            painter.rect_stroke(at.shrink(4.5), 0.0, ink, StrokeKind::Inside);
        }
        if r.clicked() {
            s.window_asks.push(ask);
        }
    }

    controls(ui, s, area);
}

/// Where the Timeline is: the Main, and each group opened on the way.
fn trail(s: &State) -> Vec<(Wtf8, String)> {
    let mut trail = Vec::new();
    let mut at = s.group.clone();
    while !at.is_empty() {
        let Some(g) = s.scene.layers.iter().find(|l| l.id == at) else { break };
        trail.push((g.id.clone(), g.name.to_string()));
        at = g.group_id.clone();
    }
    trail.push((Wtf8::new(), crate::mainsettings::main_name(&s.scene)));
    trail.reverse();
    trail
}

/// Classic's tabs: the Main and each group opened, the one shown in front.
fn classic_tabs(ui: &mut egui::Ui, s: &mut State, strip: Rect) {
    crate::strip::ground(ui.painter(), strip);
    let trail = trail(s);
    let last = trail.len() - 1;
    let mut x = strip.left() + 4.0;
    let mut go = None;
    for (n, (id, name)) in trail.into_iter().enumerate() {
        let (r, closed) = crate::strip::tab(ui, strip, x, &name, n == last, true);
        crate::carry::start(s, Tab::Timeline, &r);
        x = r.rect.right() + 2.0;
        // The cross leaves the group; the Main's closes the Timeline.
        if closed && n > 0 {
            s.leave_group(s.scene.layers.iter().find(|l| l.id == id).map(|l| l.group_id.clone()).unwrap_or_default());
            return;
        } else if closed {
            s.window_asks.push(WindowAsk::Close(Tab::Timeline));
        } else if r.clicked() && n != last {
            go = Some(id);
        }
    }
    if let Some(id) = go {
        s.leave_group(id);
    }
    let menu = crate::strip::menu_mark(ui, Pos2::new(strip.right() - 11.0, strip.center().y + 1.0), "timeline", "Panel Options".into());
    egui::Popup::menu(&menu).show(|ui| crate::app::tab_menu(ui, s, Tab::Timeline));
}

/// The controls under the tab row.
fn controls(ui: &mut egui::Ui, s: &mut State, area: Rect) {
    let painter = ui.painter_at(area);
    let left = area.left();
    // The time, large and blue, with the frame and the rate under it: dragged
    // across it scrubs, clicked it asks for a time.
    let top = area.top() + TABS;
    let mid = top + CONTROLS / 2.0;
    let fps = i64::from(s.scene.fps.max(1));
    let f = s.scene.frame.round() as i64;
    let code = format!("00:{:02}:{:02}:{:02}", f / fps / 60, f / fps % 60, f % fps);
    let frame = format!("{f:05}");
    // Ctrl+click puts the frame large and the timecode under it, and back.
    let as_frames = *s.timeline.time_as_frames.get_or_insert_with(|| wavy_script::settings::app_bool("timeline", "timeAsFrames").unwrap_or(false));
    let (large, small) = if as_frames { (frame, code) } else { (code, frame) };
    let block = Rect::from_min_max(Pos2::new(left + 6.0, top + 2.0), Pos2::new(left + 118.0, top + CONTROLS - 2.0));
    painter.text(Pos2::new(left + 14.0, top + 3.0), Align2::LEFT_TOP, large, theme::mono_bold(16.0), theme::hex(0x38A4FF));
    painter.text(Pos2::new(left + 11.0, top + 22.0), Align2::LEFT_TOP, if theme::classic() { format!("{small} ({fps}.00 fps)") } else { format!("{small}  \u{B7}  {fps} fps") }, FontId::proportional(10.0), theme::hex(0x7D8696));
    let scrub = ui
        .interact(block, ui.scope_id().with("timecode"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text("Drag across to scrub the time (Shift: slower) \u{B7} click to go to a time (Alt+Shift+J) \u{B7} Ctrl+click: frames or timecode");
    // Two pixels a frame, eight with Shift.
    if scrub.drag_started_by(egui::PointerButton::Primary) {
        s.playing = None;
        s.timeline.time_from = Some(s.scene.frame);
    }
    if scrub.dragged_by(egui::PointerButton::Primary) {
        let across = ui.input(|i| i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(a, b)| b.x - a.x));
        if let (Some(from), Some(across)) = (s.timeline.time_from, across) {
            let per = if ui.input(|i| i.modifiers.shift) { 8.0 } else { 2.0 };
            s.scene.frame = (from + f64::from(across) / per).round().clamp(0.0, f64::from((s.scene.frames - 1).max(0)));
        }
    }
    if scrub.clicked() {
        if ui.input(|i| i.modifiers.command) {
            s.timeline.time_as_frames = Some(!as_frames);
            #[cfg(not(test))]
            wavy_script::settings::app_set("timeline", "timeAsFrames", &wavy_script::value::V::Bool(!as_frames));
        } else {
            s.go_to_time_dialog();
        }
    }
    let divider = |x: f32| {
        if !theme::classic() {
            painter.line_segment([Pos2::new(left + x, mid - 7.0), Pos2::new(left + x, mid + 7.0)], Stroke::new(1.0, theme::hex(0x282828)));
        }
    };
    divider(130.0);
    // Live layer filtering.
    search_field(ui, s, Rect::from_min_size(Pos2::new(left + 139.0, mid - 10.0), Vec2::new(130.0, 20.0)));
    divider(275.0);
    look_bar(ui, s, left, mid);
    masters(ui, s, [450.0, 477.0, 504.0, 531.0].map(|x| left + x), mid, Vec2::new(22.0, 20.0));
    if s.timeline.graph {
        easing_bar(ui, s, left + 556.0, mid);
    }
}

/// Where the layers are looked for by their names.
fn search_field(ui: &mut egui::Ui, s: &mut State, search: Rect) {
    let painter = ui.painter().clone();
    let mid = search.center().y;
    if theme::classic() {
        theme::field_box(&painter, search, false);
        crate::strip::glass(&painter, Pos2::new(search.left() + 12.0, mid), theme::two(0, 0x9A9A9A));
        let words = Rect::from_min_max(search.min + Vec2::new(20.0, 1.0), search.max - Vec2::new(4.0, 1.0));
        let hint = RichText::new("Search layers\u{2026}").size(11.0).color(theme::two(0, 0x9A9A9A));
        ui.put(words, small::level(egui::TextEdit::singleline(&mut s.timeline.search).frame(egui::Frame::NONE).font(FontId::proportional(11.0)).hint_text(hint)));
    } else {
        painter.rect(search, CornerRadius::same(3), theme::hex(0x161616), Stroke::new(1.0, theme::hex(0x282828)), StrokeKind::Inside);
        ui.put(search.shrink2(Vec2::new(4.0, 1.0)), small::level(egui::TextEdit::singleline(&mut s.timeline.search).frame(egui::Frame::NONE).font(FontId::proportional(10.0)).hint_text(RichText::new("\u{1F50D} Search layers...").size(10.0))));
    }
}

/// The master switches, then the Graph Editor's: the middles of Hide Tucked Layers, Motion
/// Blur, Draft and that, each so large to touch.
fn masters(ui: &mut egui::Ui, s: &mut State, [tucks, blurs, drafts, graphs]: [f32; 4], mid: f32, size: Vec2) {
    let painter = ui.painter().clone();
    let lit = [("tuck", crate::layertools::hides_tucked(&s.scene)), ("blur", s.scene.motion_blur), ("draft", s.draft), ("graph", s.timeline.graph)];
    let switch = |ui: &mut egui::Ui, x: f32, name: &str, tip: &str| {
        let at = Rect::from_center_size(Pos2::new(x, mid), size);
        let r = ui.interact(at, ui.scope_id().with(("master", name)), Sense::click()).on_hover_text(tip);
        if theme::classic() {
            let on = lit.iter().any(|&(n, on)| n == name && on);
            theme::button_face(ui.painter(), at.shrink2(Vec2::new(1.0, 0.0)), theme::Press { on, hovered: r.hovered(), down: r.is_pointer_button_down_on() });
        } else if r.hovered() {
            ui.painter().rect_filled(at, 2.0, theme::hex(0x282828));
        }
        r
    };
    // The master switches' pictures, as makeMasterSwitchIcon and
    // makeGraphToggleIcon draw them: 20 across, shown 18.
    let ink = |on: bool, hovered: bool| if theme::classic() { theme::button_ink(on, hovered, true) } else { theme::hex(if on { 0x38A4FF } else if hovered { 0xFFFFFF } else { 0x8C92A6 }) };
    let hidden = switch(ui, tucks, "tuck", "Hide Tucked Layers: layers with their Tuck switch on leave the timeline. They still render. Saved with the project.");
    tlpaint::tuck_switch(&painter, tucks, mid, ink(crate::layertools::hides_tucked(&s.scene), hidden.hovered()));
    if hidden.clicked() {
        crate::layertools::toggle_hide_tucked(s);
    }
    let blur = switch(ui, blurs, "blur", "Motion Blur: on, layers with their Motion Blur switch blur; off, none does. Saved with the project, in renders too.");
    tlpaint::blur_switch(&painter, blurs, mid, ink(s.scene.motion_blur, blur.hovered()));
    if blur.clicked() {
        s.change(|scene| scene.motion_blur = !scene.motion_blur);
    }
    let draft = switch(ui, drafts, "draft", "Draft: the viewer draws without motion blur, for speed. Exports and the Render Queue stay full.");
    tlpaint::bolt_switch(&painter, drafts, mid, ink(s.draft, draft.hovered()));
    if draft.clicked() {
        s.draft = !s.draft;
        s.changes += 1;
        s.status = if s.draft { "Draft: the viewer draws without motion blur, for speed. Exports stay full." } else { "Draft off: the viewer draws the real thing." }.into();
    }
    let graph = switch(ui, graphs, "graph", "Graph Editor \u{B7} Shift+F3");
    tlpaint::graph_switch(&painter, graphs, mid, ink(s.timeline.graph, graph.hovered()), s.timeline.graph);
    if graph.clicked() {
        crate::graph::toggle(s);
    }
}

/// What a key says with the pointer resting on it (After Effects' keyframe
/// tip): its time, as the viewer writes it, its property and value, and how
/// it eases on.
fn key_tip(s: &State, li: usize, p: usize, k: usize) -> Option<String> {
    let l = s.scene.layers.get(li)?;
    let key = l.at(p)?.keys.keys().get(k)?;
    let fps = i64::from(s.scene.fps.max(1));
    let frame = (l.start + key.frame).round() as i64;
    // As the property's row writes it: a percent, an angle in turns and
    // degrees, a number, each to a tenth.
    let value = if crate::timelinerows::percent(l, p) {
        let v = key.value * 100.0;
        format!("{}%", crate::params::written(v, if p == slot::OPACITY && whole(v) { 0 } else { 1 }))
    } else if crate::timelinerows::angle(l, p) {
        crate::params::Num::new(f64::MIN, f64::MAX).decimals(1).angle().text(key.value, crate::params::decimal_mark())
    } else if orientation::is_angle(l, p) {
        format!("{}\u{b0}", crate::params::written(orientation::wrapped(key.value), 1))
    } else {
        crate::params::written(key.value, 1)
    };
    let ease = match wavy_core::keys::ease_name(key.ease).as_str() {
        "linear" => "Linear".to_owned(),
        "hold" => "Hold".to_owned(),
        "easeIn" => "Ease In".to_owned(),
        "easeOut" => "Ease Out".to_owned(),
        "easeInOut" => "Easy Ease".to_owned(),
        "custom" => "Bezier".to_owned(),
        other => other.to_owned(),
    };
    Some(format!("00:{:02}:{:02}:{:02}   {} {}   {}", frame / fps / 60, frame / fps % 60, frame % fps, property_label(s, li, p), value, ease))
}

/// What a drag of keys says by the pointer: the first key's time, as the
/// viewer writes it, and how many frames it has gone; in the graph its value
/// too. None while no keys are dragged.
fn drag_readout(s: &State) -> Option<String> {
    let Some(Drag::Curve { gesture, .. }) = &s.timeline.drag else { return None };
    let crate::graphedit::Gesture::Keys { initial, .. } = &**gesture else { return None };
    let &((li, p, k), was, _) = initial.first()?;
    let l = s.scene.layers.get(li)?;
    let key = l.at(p)?.keys.keys().get(k)?;
    let fps = i64::from(s.scene.fps.max(1));
    let frame = (l.start + key.frame).round() as i64;
    let gone = (key.frame - was).round() as i64;
    let mut text = format!("00:{:02}:{:02}:{:02}   {}{} f", frame / fps / 60, frame / fps % 60, frame % fps, if gone >= 0 { "+" } else { "\u{2212}" }, gone.abs());
    if s.timeline.graph {
        let (shown, unit) = if crate::timelinerows::percent(l, p) {
            (key.value * 100.0, "%")
        } else if orientation::is_angle(l, p) {
            (orientation::wrapped(key.value), "\u{b0}")
        } else {
            (key.value, "")
        };
        text += &format!("   {}{unit}", crate::params::written(shown, 2));
    }
    Some(text)
}

/// How wide each of the easing's buttons is with its gap.
#[allow(non_snake_case)]
fn EASE() -> f32 {
    small::pick(32.0, 22.0)
}

/// The Graph Editor's buttons beside its switch (easingBar): how the picked
/// keys ease, the named curves, and Fit keys.
fn easing_bar(ui: &mut egui::Ui, s: &mut State, left: f32, mid: f32) {
    use wavy_core::keys::{KIND_EASE_IN, KIND_EASE_IN_OUT, KIND_EASE_OUT, KIND_HOLD, KIND_LINEAR};
    let button = |ui: &mut egui::Ui, k: usize, icon: &str, tip: &str, lit: bool| {
        let at = Rect::from_center_size(Pos2::new(left + EASE() * k as f32, mid), Vec2::splat(EASE() - 2.0));
        let r = ui.interact(at, ui.scope_id().with(("easing", k)), Sense::click()).on_hover_text(tip);
        if r.hovered() {
            ui.painter().rect_filled(at, 2.0, theme::hex(0x282828));
        }
        tlpaint::easing(ui.painter(), at.center(), icon, theme::hex(if lit { 0x38A4FF } else { 0x8C92A6 }));
        r
    };
    let eases = [("Linear", "linear", KIND_LINEAR), ("Ease In", "easeIn", KIND_EASE_IN), ("Ease Out", "easeOut", KIND_EASE_OUT), ("Easy Ease", "easeInOut", KIND_EASE_IN_OUT), ("Hold", "hold", KIND_HOLD)];
    for (k, (tip, icon, kind)) in eases.into_iter().enumerate() {
        if button(ui, k, icon, tip, false).clicked() {
            s.ease(kind);
        }
    }
    let curves = button(ui, 5, "curves", "Ease Curves: named curves for the picked keys, Copy and Paste Curve, kept curves", false);
    egui::Popup::menu(&curves).show(|ui| small::pushed(ui, |ui| crate::keyassist::ease_menu(ui, s)));
    let speed = s.timeline.graph_speed;
    if button(ui, 7, "speed", if speed { "Speed Graph (on): click for the Value Graph" } else { "Speed Graph: how fast the property changes, with a handle for the speed and influence of each move" }, speed).clicked() {
        crate::speedgraph::set(s, !speed);
    }
    if button(ui, 6, "fitkeys", "Fit keys", s.timeline.graph_fit_keys).clicked() {
        if s.timeline.graph_fit_keys {
            crate::graph::unfit(s);
        } else {
            crate::graph::fit_view(s);
        }
    }
}

/// Fill and Stroke of the chosen layer, with the stroke's width.
fn look_bar(ui: &mut egui::Ui, s: &mut State, left: f32, mid: f32) {
    let label = |ui: &egui::Ui, x: f32, text: &str| {
        ui.painter().text(Pos2::new(left + x, mid), Align2::LEFT_CENTER, text, theme::pick(FontId::proportional(11.0), theme::bold(10.0)), theme::two(0x8C92A6, 0xA2A2A2));
    };
    let chosen = s.chosen.filter(|&c| c < s.scene.layers.len());
    let kind = chosen.map(|c| s.scene.layers[c].kind.to_string()).unwrap_or_default();
    // A text's stroke kept the old way is its first Character stroke here
    // too, so the bar shows and sets it with the Character panel shut.
    if let Some(li) = chosen.filter(|_| kind == "text") {
        crate::character::adopt_stroke(s, li);
    }
    let fills = matches!(kind.as_str(), "text" | "fill" | "shape");
    let strokes = matches!(kind.as_str(), "text" | "shape");
    let layer = chosen.map(|c| s.scene.layers[c].clone());
    label(ui, theme::pick(277.0, 282.0), "Fill");
    label(ui, 320.0, "Stroke");
    // A shape's Fill and Stroke Options, as After Effects' tools have them:
    // the word clicked offers none, a solid colour, or a linear or radial
    // gradient.
    let gradients = layer.as_ref().is_some_and(|l| wavy_render::shapegradient::takes_gradients(l));
    if let Some(li) = chosen.filter(|_| gradients) {
        for (k, x, w) in [(0, theme::pick(277.0, 282.0), 20.0), (1, 320.0, 34.0)] {
            let at = Rect::from_min_size(Pos2::new(left + x - 2.0, mid - 9.0), Vec2::new(w, 18.0));
            let r = ui.interact(at, ui.scope_id().with(("look options", k)), Sense::click()).on_hover_text(if k == 0 {
                "Fill Options: none, a solid colour, a linear or a radial gradient"
            } else {
                "Stroke Options: none, a solid colour, a linear or a radial gradient"
            });
            if r.hovered() {
                ui.painter().rect_stroke(at, 2.0, Stroke::new(1.0, theme::hex(0x3A3E4C)), StrokeKind::Inside);
            }
            egui::Popup::menu(&r).show(|ui| look_options(ui, s, li, k == 1));
        }
    }
    for (k, x, name, on) in [(0, theme::pick(304.5, 308.0), "Fill Color", fills), (1, theme::pick(366.5, 364.0), "Stroke Color", strokes)] {
        let at = Rect::from_center_size(Pos2::new(left + x, mid), theme::pick(Vec2::new(17.0, 12.0), Vec2::splat(16.0)));
        let round = CornerRadius::same(theme::pick(0, 3));
        // A text's stroke is the one the Character panel is on
        // (timelineTextStroke).
        let colour = layer.as_ref().filter(|_| on).and_then(|l| {
            if k == 0 {
                Some(l.color)
            } else if kind == "shape" {
                (l.stroke_width > 0.0).then_some(l.stroke_color)
            } else {
                crate::character::chosen_stroke(ui, l).map(|at| l.text_strokes[at].color)
            }
        });
        // A gradient's swatch shows the gradient and opens its editor.
        let gradient = layer.as_ref().filter(|_| on).and_then(|l| wavy_render::shapegradient::gradient_of(l, k == 1)).filter(|_| k == 0 || layer.as_ref().is_some_and(|l| l.stroke_width > 0.0));
        let tip = match (&gradient, k) {
            (Some(_), 0) => "Gradient Fill: click to edit its colours",
            (Some(_), _) => "Gradient Stroke: click to edit its colours",
            (None, 1) if kind == "text" && colour.is_none() => "Stroke Color -- no stroke yet; picking a colour adds one",
            (None, 1) if kind == "shape" && colour.is_none() => "Stroke Color -- the stroke is 0 px wide",
            _ => name,
        };
        let r = ui.interact(at, ui.scope_id().with(("look", k)), Sense::click()).on_hover_text(tip);
        if let (Some(g), Some(li)) = (&gradient, chosen) {
            let painter = ui.painter();
            let inner = at;
            let values = wavy_sdk::gradient_values(&g.stops);
            let bands = 16;
            for b in 0..bands {
                let c = wavy_sdk::gradient_at(&values, (b as f32 + 0.5) / bands as f32);
                let strip = Rect::from_min_max(Pos2::new(inner.left() + inner.width() * b as f32 / bands as f32, inner.top()), Pos2::new(inner.left() + inner.width() * (b + 1) as f32 / bands as f32, inner.bottom()));
                painter.rect_filled(strip, 0.0, Color32::from_rgba_unmultiplied((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, 255));
            }
            if k == 1 && !theme::classic() {
                // A stroke's swatch stays a frame: its middle dark.
                painter.rect_filled(at.shrink(5.0), CornerRadius::same(1), theme::hex(0x222222));
            }
            painter.rect_stroke(at, round, Stroke::new(1.0, theme::hex(if r.hovered() { 0x9AA0B8 } else { 0x0F1015 })), StrokeKind::Inside);
            egui::Popup::menu(&r).width(280.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| gradient_editor(ui, s, li, k == 1));
            continue;
        }
        let painter = ui.painter();
        let edge = theme::hex(if r.hovered() && on { 0x9AA0B8 } else { 0x0F1015 });
        if theme::classic() {
            // Both full, in a dark line; none is grey, a stroke's with a slash.
            let edge = theme::two(0, if r.hovered() && on { 0xB0B0B0 } else { 0x1E1E1E });
            painter.rect(at, 0.0, colour.map_or(theme::two(0, 0x4A4A4A), seen), Stroke::new(1.0, edge), StrokeKind::Inside);
            if k == 1 && on && colour.is_none() {
                painter.line_segment([at.left_bottom() + Vec2::new(2.0, -2.0), at.right_top() + Vec2::new(-2.0, 2.0)], Stroke::new(1.5, theme::hex(0xE0505A)));
            }
        } else if k == 0 {
            // Fill is a full square: the colour it paints, grey where there
            // is none to set.
            painter.rect(at, CornerRadius::same(3), colour.map_or(theme::hex(0x3A3E4C), seen), Stroke::new(1.0, edge), StrokeKind::Inside);
        } else {
            // Stroke is a frame; with no stroke yet, grey with a slash.
            let frame = if !on { theme::hex(0x333333) } else { colour.map_or(theme::hex(0x404040), seen) };
            painter.rect(at, CornerRadius::same(3), theme::hex(if on { 0x222222 } else { 0x262626 }), Stroke::new(5.0, frame), StrokeKind::Inside);
            if colour.is_none() {
                painter.line_segment([at.center() - Vec2::splat(3.0), at.center() + Vec2::splat(3.0)], Stroke::new(1.5, theme::hex(0xE0505A)));
            }
        }
        let Some((li, l)) = chosen.zip(layer.clone()).filter(|_| on) else { continue };
        let title = match (k, l.kind == "text") {
            (0, true) => "Text Color",
            (0, false) => "Fill Color",
            _ => "Stroke Color",
        };
        let mut rgba = colour.unwrap_or(if k == 0 { l.color } else { l.stroke_color }).rgba_f();
        let edit = crate::colorpick::edit(ui, &r, r.id, title, false, &mut rgba);
        let picked = crate::character::chosen_stroke(ui, &l);
        let mut added = None;
        crate::params::apply(s, edit, |s| {
            let new = crate::properties::to_colour(rgba);
            let layer = Arc::make_mut(&mut s.scene.layers[li]);
            if k == 0 {
                layer.color = new;
                // A text's colour is every letter's, styled ones too
                // (changeCharacter).
                if layer.kind == "text" {
                    crate::richtext::whole_changed(layer, &[wavy_render::rich::Setting::Color]);
                }
            } else if layer.kind == "shape" {
                layer.stroke_color = new;
                if layer.stroke_width <= 0.0 {
                    layer.stroke_width = 2.0;
                }
            } else {
                // The stroke chosen in Character; with none yet, one added.
                added = crate::character::colour_stroke(layer, picked, new);
            }
        });
        if let Some(at) = added {
            crate::character::choose_stroke(ui, &s.scene.layers[li], at);
        }
    }
    let width = layer.as_ref().filter(|_| strokes).map_or(0.0, |l| {
        if kind == "shape" {
            l.stroke_width
        } else {
            crate::character::chosen_stroke(ui, l).map_or(0.0, |at| l.text_strokes[at].width)
        }
    });
    let mut shown = width;
    let high = small::pick(ui.spacing().interact_size.y, 20.0);
    let at = Rect::from_min_size(Pos2::new(left + 377.0, mid - high / 2.0), Vec2::new(58.0, high));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt("stroke width"));
    let widgets = &mut child.style_mut().visuals.widgets;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.fg_stroke.color = theme::two(0xDEDEDE, 0xE2AD49);
    if theme::classic() {
        // No box behind the number until it is typed in.
        for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.noninteractive] {
            w.weak_bg_fill = Color32::TRANSPARENT;
            w.bg_fill = Color32::TRANSPARENT;
            w.bg_stroke = Stroke::NONE;
        }
    }
    child.style_mut().override_font_id = Some(FontId::proportional(theme::pick(11.0, 10.0)));
    let field = child.add_enabled(strokes, egui::DragValue::new(&mut shown).speed(0.1).range(0.0..=100000.0).fixed_decimals(2).suffix(" px").custom_formatter(|v, _| params::written(v, 2)).custom_parser(params::typed_value));
    if let Some(li) = chosen.filter(|_| strokes) {
        s.continuous(&field);
        if field.changed() {
            let picked = crate::character::chosen_stroke(ui, &s.scene.layers[li]);
            let layer = Arc::make_mut(&mut s.scene.layers[li]);
            let mut added = None;
            if layer.kind == "shape" {
                layer.stroke_width = shown;
            } else {
                // The stroke chosen in Character; with none yet, a width
                // adds one.
                added = crate::character::widen_stroke(layer, picked, shown);
            }
            s.mark();
            if let Some(at) = added {
                crate::character::choose_stroke(ui, &s.scene.layers[li], at);
            }
        }
    }
}

/// After Effects' Fill Options (or Stroke Options) for shape `li`: none, a
/// solid colour, a linear or a radial gradient -- one step.
fn look_options(ui: &mut egui::Ui, s: &mut State, li: usize, stroke: bool) {
    use wavy_render::shapegradient::{self as sg, LINEAR, RADIAL, SOLID};
    let l = s.scene.layers[li].clone();
    let current = match sg::gradient_of(&l, stroke) {
        Some(g) if (stroke && l.stroke_width > 0.0) || (!stroke && l.shape_fill) => g.kind,
        _ if stroke && l.stroke_width <= 0.0 => -1,
        _ if !stroke && !l.shape_fill => -1,
        _ => SOLID,
    };
    let mut chosen = None;
    for (kind, name) in [(-1, "None"), (SOLID, "Solid Color"), (LINEAR, "Linear Gradient"), (RADIAL, "Radial Gradient")] {
        let enabled = stroke || kind < 0 || l.shape_closed;
        if ui.add_enabled(enabled, egui::Button::selectable(current == kind, name)).clicked() {
            chosen = Some(kind);
            ui.close();
        }
    }
    if let Some(kind) = chosen.filter(|&k| k != current) {
        set_look(s, li, stroke, kind);
    }
}

/// A shape's fill (or stroke) made none (-1), a solid colour, or a linear or
/// radial gradient -- its stops kept from before where it had some, its
/// points made across the shape where it had none. One step.
pub(crate) fn set_look(s: &mut State, li: usize, stroke: bool, kind: i32) {
    use wavy_render::shapegradient::{self as sg, ShapeGradient, LINEAR, RADIAL, SOLID};
    // Where its points go: across the shape as it stands now.
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let b = s.renderer_ready().own_bounds(&scene, li, frame);
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let kept = sg::gradient_of(l, stroke).map_or_else(|| sg::WHITE_TO_BLACK.to_vec(), |g| g.stops);
        match kind {
            -1 if stroke => l.stroke_width = 0.0,
            -1 => l.shape_fill = false,
            _ => {
                if stroke && l.stroke_width <= 0.0 {
                    l.stroke_width = 4.0;
                }
                if !stroke {
                    l.shape_fill = l.shape_closed;
                }
                if kind == SOLID {
                    sg::set_gradient(l, stroke, None);
                } else {
                    sg::set_gradient(l, stroke, Some(&ShapeGradient { kind, stops: kept }));
                    sg::ensure_points(l, stroke, kind, b);
                }
            }
        }
    });
    s.status = match kind {
        LINEAR | RADIAL => format!(
            "{} {}: click its swatch for its colours; its Start and End Points are under the layer in the Timeline.",
            if kind == LINEAR { "Linear" } else { "Radial" },
            if stroke { "Gradient Stroke" } else { "Gradient Fill" }
        ),
        _ => String::new(),
    };
}

/// A shape's Gradient Fill (or Stroke) editor: its kind and its stops.
fn gradient_editor(ui: &mut egui::Ui, s: &mut State, li: usize, stroke: bool) {
    use wavy_render::shapegradient::{self as sg, LINEAR, RADIAL};
    let Some(mut g) = s.scene.layers.get(li).and_then(|l| sg::gradient_of(l, stroke)) else { return };
    ui.set_min_width(260.0);
    ui.label(egui::RichText::new(if stroke { "Gradient Stroke" } else { "Gradient Fill" }).strong());
    let mut kind = usize::from(g.kind == RADIAL);
    let picked = params::choice(ui, ("gradient kind", stroke), &mut kind, &["Linear", "Radial"]);
    let mut stops = g.stops.clone();
    let edit = params::gradient(ui, ("shape gradient", li, stroke), &mut stops, "Click the bar to add a stop, drag one to move it, drag it down off the bar to take it away; right-click for more");
    let mut both = picked;
    both.merge(edit);
    params::apply(s, both, |s| {
        g.kind = if kind == 1 { RADIAL } else { LINEAR };
        g.stops = stops;
        sg::set_gradient(Arc::make_mut(&mut s.scene.layers[li]), stroke, Some(&g));
    });
}

/// The names of the layer columns, above the rows.
fn column_header(painter: &egui::Painter, s: &State, cols: Cols, top: f32) {
    let mid = top + RULER() / 2.0;
    let l = cols.left;
    if cols.few {
        let (foot, edge) = (top + RULER() - 0.5, cols.edge());
        painter.rect_filled(Rect::from_min_max(Pos2::new(l, top), Pos2::new(edge, top + RULER())), 0.0, theme::two(0x282A30, 0x424242));
        tlpaint::eye(painter, cols.switch(Switch::Hide), mid, true);
        if cols.marks {
            finger::heading(painter, cols, mid);
        } else {
            painter.text(Pos2::new(cols.no() + 4.0, mid), Align2::LEFT_CENTER, "Layers", FontId::proportional(11.0), theme::hex(0xC8C8D0));
        }
        painter.line_segment([Pos2::new(l, foot), Pos2::new(edge, foot)], Stroke::new(1.0, theme::two(0x141416, 0x292929)));
        // By this it is made wider.
        for x in [-5.0, -2.5] {
            painter.line_segment([Pos2::new(edge + x, mid - 5.0), Pos2::new(edge + x, mid + 5.0)], Stroke::new(1.0, theme::hex(0x7A7A84)));
        }
        return;
    }
    if theme::classic() {
        classic_header(painter, s, cols, top);
        return;
    }
    let ink = theme::hex(0xE2E2E2);
    tlpaint::eye(painter, cols.switch(Switch::Hide), mid, true);
    tlpaint::speaker(painter, cols.switch(Switch::Audio), mid, true, ink);
    tlpaint::solo(painter, cols.switch(Switch::Isolate), mid, false, false);
    tlpaint::lock(painter, cols.switch(Switch::Lock), mid, false, theme::hex(0xB0B0B8));
    let grey = theme::hex(0x70707A);
    let twirl = cols.arrow();
    painter.add(Shape::convex_polygon(vec![Pos2::new(twirl - 2.5, mid - 3.5), Pos2::new(twirl + 3.0, mid), Pos2::new(twirl - 2.5, mid + 3.5)], grey, Stroke::NONE));
    painter.rect(Rect::from_center_size(Pos2::new(cols.label(), mid), Vec2::splat(9.0)), CornerRadius::same(2), theme::hex(0x383842), Stroke::new(1.0, grey), StrokeKind::Middle);
    let word = |x: f32, align: Align2, text: &str| {
        painter.text(Pos2::new(x, mid), align, text, theme::bold(10.0), ink);
    };
    word((cols.hide() + cols.no()) / 2.0, Align2::CENTER_CENTER, "#");
    word(cols.no() + 8.0, Align2::LEFT_CENTER, cols.name_heading());
    let parent = cols.blend() - cols.parent();
    word(cols.parent() + parent / 2.0, Align2::CENTER_CENTER, if parent >= 75.0 { "Parent & Link" } else { "Parent" });
    word(cols.blend() + cols.c.blend / 2.0, Align2::CENTER_CENTER, "Mode");
    word(cols.matte() + cols.c.matte / 2.0, Align2::CENTER_CENTER, "TrkMat");
    tlpaint::tuck(painter, cols.switch(Switch::Tuck), mid, true, theme::hex(0x5A5A62));
    tlpaint::cube(painter, cols.switch(Switch::Three), mid, ink);
    tlpaint::blur_dots(painter, cols.switch(Switch::Blur), mid, theme::hex(if s.scene.motion_blur { 0xE2E2E2 } else { 0x5A5A62 }));
    let rule = Stroke::new(1.0, theme::hex(0x141416));
    for x in cols.rules() {
        painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + RULER())], rule);
    }
    painter.line_segment([Pos2::new(l, top + RULER() - 0.5), Pos2::new(cols.edge(), top + RULER() - 0.5)], rule);
}

/// Classic's column headings: plain names on a flat bar, each a little after the line
/// its column begins with and cut off at the next.
fn classic_header(painter: &egui::Painter, s: &State, cols: Cols, top: f32) {
    let mid = top + RULER() / 2.0;
    let l = cols.left;
    painter.rect_filled(Rect::from_min_max(Pos2::new(l, top), Pos2::new(cols.edge(), top + RULER())), 0.0, theme::bar());
    let ink = theme::TEXT();
    let dim = theme::two(0, 0x7A7A7A);
    tlpaint::eye(painter, cols.switch(Switch::Hide), mid, true);
    tlpaint::speaker(painter, cols.switch(Switch::Audio), mid, true, ink);
    painter.circle_filled(Pos2::new(cols.switch(Switch::Isolate), mid), 2.2, ink);
    tlpaint::padlock(painter, cols.switch(Switch::Lock), mid, true, ink);
    painter.rect_stroke(Rect::from_center_size(Pos2::new(cols.label(), mid), Vec2::splat(10.0)), 0.0, Stroke::new(1.0, theme::two(0, 0x8A8A8A)), StrokeKind::Inside);
    let lines = cols.dividers();
    for x in lines.into_iter().filter(|x| x + 2.0 <= cols.edge()) {
        theme::divider(painter, x, top, top + RULER() - 1.0);
    }
    painter.text(Pos2::new((cols.hide() + cols.no()) / 2.0, mid), Align2::CENTER_CENTER, "#", FontId::proportional(11.0), ink);
    let names = [cols.name_heading(), if cols.blend() - cols.parent() >= 80.0 { "Parent & Link" } else { "Parent" }, "Mode", "TrkMat"];
    for (name, column) in names.into_iter().zip(lines[2..].windows(2)) {
        let room = painter.clip_rect().intersect(Rect::everything_left_of(column[1] - 2.0));
        painter.with_clip_rect(room).text(Pos2::new(column[0] + 7.0, mid), Align2::LEFT_CENTER, name, FontId::proportional(11.0), ink);
    }
    tlpaint::tuck(painter, cols.switch(Switch::Tuck), mid, true, ink);
    tlpaint::cube(painter, cols.switch(Switch::Three), mid, ink);
    tlpaint::blur_dots(painter, cols.switch(Switch::Blur), mid, if s.scene.motion_blur { ink } else { dim });
    let y = top + RULER() - 0.5;
    painter.line_segment([Pos2::new(l, y), Pos2::new(cols.edge(), y)], Stroke::new(1.0, theme::RULE()));
}

/// A switch's tile about `middle`: lit when on, empty where the layer has none.
fn tile(painter: &egui::Painter, middle: f32, top: f32, active: bool, enabled: bool) -> Rect {
    let at = Rect::from_center_size(Pos2::new(middle, top + 11.0), Vec2::new(SWITCH - 2.0, 16.0));
    if theme::classic() {
        theme::cell(painter, at.center());
        return at;
    }
    let (pen, fill) = if !enabled {
        (0x202024, 0x141416)
    } else if active {
        (0x5A5A62, 0x2C2C32)
    } else {
        (0x2A2A2E, 0x1A1A1E)
    };
    painter.rect(at, CornerRadius::same(3), theme::hex(fill), Stroke::new(1.0, theme::hex(pen)), StrokeKind::Middle);
    at
}

/// A switch of a layer's row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Switch {
    Hide,
    Isolate,
    Lock,
    Tuck,
    Audio,
    Three,
    Blur,
}

/// The switch at `x` of a row.
fn switch_at(cols: Cols, x: f32) -> Option<Switch> {
    if x >= cols.edge() {
        return None;
    }
    if cols.marks {
        return finger::SWITCHES.iter().copied().find(|&switch| (cols.switch(switch) - x).abs() <= cols.mark() / 2.0);
    }
    if cols.few {
        return (24.0..46.0).contains(&(x - cols.left)).then_some(Switch::Hide);
    }
    cols.groups().into_iter().find_map(|(from, group)| group.get(((x - from) / SWITCH).floor() as usize).copied().filter(|_| x >= from))
}

/// What the pointer over a column heading or a layer's switch says, and
/// whether it shows a hand (the Qt Timeline's tooltips).
fn cell_tip(s: &State, cols: Cols, at: Pos2, heading: bool, row: Option<&Row>) -> Option<(&'static str, bool)> {
    let x = at.x - cols.left;
    if heading {
        let tip = match switch_at(cols, at.x) {
            Some(Switch::Hide) => "Video / Layer Visibility",
            Some(Switch::Audio) => "Audio (a layer's own sound, heard or not)",
            Some(Switch::Isolate) => "Solo (Isolate Layer)",
            Some(Switch::Lock) => "Lock (a locked layer cannot be selected or changed)",
            Some(Switch::Tuck) => "Tuck: a tucked layer leaves the timeline while Hide Tucked Layers, at the top of the timeline, is on",
            Some(Switch::Three) => "3D Layer",
            Some(Switch::Blur) => "Motion Blur: a layer with it on blurs while Motion Blur, at the top of the timeline, is on",
            None if cols.marks && x >= cols.shown - cols.mark() => "Parent",
            None if x < 0.0 => return None,
            None if cols.few && cols.on_arrow(at.x) => "Expand / Collapse",
            None if x < cols.c.hide => "> Label (Expand/Collapse & Label Color)",
            None if x < cols.c.no => "Layer Number",
            None => return None,
        };
        return Some((tip, false));
    }
    let Some(&Row::Layer(i)) = row else { return None };
    let l = s.scene.layers.get(i)?;
    let on = |switch| shown_on(&s.scene, i, switch);
    if let Some(switch) = switch_at(cols, at.x) {
        return Some(match switch {
            Switch::Hide => (if on(switch) { "Hide Video / Layer" } else { "Show Video / Layer" }, true),
            Switch::Isolate if l.group_id.is_empty() => (if on(switch) { "Disable Solo" } else { "Enable Solo (Isolate Layer)" }, true),
            Switch::Isolate => return None,
            Switch::Lock => (if on(switch) { "Unlock Layer" } else { "Lock Layer" }, true),
            Switch::Tuck => (if on(switch) { "Untuck Layer" } else { "Tuck Layer: out of the timeline while Hide Tucked Layers is on" }, true),
            Switch::Three if l.kind == "camera" => ("Camera is always 3D", false),
            Switch::Three if l.kind == "light" => ("A light is always 3D", false),
            Switch::Three => (if on(switch) { "Disable 3D Layer" } else { "Enable 3D Layer" }, true),
            Switch::Blur => (if on(switch) { "Disable Motion Blur" } else { "Enable Motion Blur" }, true),
            Switch::Audio if has_sound(&s.scene, i) => (if on(switch) { "Mute Audio" } else { "Unmute Audio" }, true),
            Switch::Audio => return None,
        });
    }
    if cols.on_arrow(at.x) {
        return Some((if l.expanded { "Collapse Layer" } else { "Expand Layer" }, true));
    }
    if !cols.few && (cols.label() - at.x).abs() <= 8.0 {
        return Some(("Layer Label Color (Click to change)", true));
    }
    None
}

/// Whether a layer has a sound of its own to switch.
fn sounds(l: &Layer) -> bool {
    matches!(l.kind.as_bytes(), b"video" | b"audio")
}

/// Whether layer `i`'s row has the sound's switch: its own, or for a Layer
/// Struktur that of what it holds.
fn has_sound(scene: &Scene, i: usize) -> bool {
    let l = &scene.layers[i];
    sounds(l) || l.is_structure() && edit::structure_contents(scene, i).into_iter().any(|n| sounds(&scene.layers[n]))
}

/// What a switch of layer `i` shows; a Layer Struktur's eye, sound, solo and
/// lock as what it holds shows them (structureSwitchShown).
fn shown_on(scene: &Scene, i: usize, switch: Switch) -> bool {
    let l = &scene.layers[i];
    let of = |l: &Layer| match switch {
        Switch::Hide => l.visible,
        Switch::Isolate => l.isolated,
        Switch::Lock => l.locked,
        Switch::Tuck => crate::layertools::switched(l, "tucked"),
        Switch::Audio => l.audio_enabled,
        Switch::Three => l.three_d,
        Switch::Blur => l.motion_blur,
    };
    if !l.is_structure() || switch == Switch::Tuck {
        return of(l);
    }
    let counts = |l: &&Arc<Layer>| if switch == Switch::Audio { sounds(l) } else { !l.is_structure() };
    let held: Vec<bool> = edit::structure_contents(scene, i).into_iter().map(|n| &scene.layers[n]).filter(counts).map(|l| of(l)).collect();
    match switch {
        _ if held.is_empty() => matches!(switch, Switch::Hide | Switch::Lock) && of(l),
        Switch::Lock => held.iter().all(|&on| on),
        _ => held.iter().any(|&on| on),
    }
}

/// setSwitch: a switch of one layer turned `on`; false where nothing changed.
/// A Layer Struktur's reach all it holds.
fn turn(scene: &mut Scene, i: usize, switch: Switch, on: bool) -> bool {
    let Some(l) = scene.layers.get(i) else { return false };
    if switch == Switch::Tuck {
        if shown_on(scene, i, switch) == on {
            return false;
        }
        let l = Arc::make_mut(&mut scene.layers[i]);
        if on {
            l.extra.insert("tucked", Json::Bool(true));
        } else {
            l.extra.remove("tucked");
        }
        return true;
    }
    if l.is_structure() {
        let reaches = match switch {
            Switch::Hide | Switch::Lock => true,
            Switch::Isolate => l.group_id.is_empty(),
            Switch::Audio => has_sound(scene, i),
            _ => false,
        };
        if !reaches || shown_on(scene, i, switch) == on {
            return false;
        }
        let mut held = edit::structure_contents(scene, i);
        held.push(i);
        for n in held {
            let l = &scene.layers[n];
            // Never a structure's own solo: an isolated layer that draws
            // nothing would leave the Main showing nothing at all. Nor the
            // sound of a layer that has none.
            if (switch == Switch::Isolate && l.is_structure()) || (switch == Switch::Audio && !sounds(l)) {
                continue;
            }
            let l = Arc::make_mut(&mut scene.layers[n]);
            match switch {
                Switch::Hide => l.visible = on,
                Switch::Audio => l.audio_enabled = on,
                Switch::Isolate => l.isolated = on,
                _ => l.locked = on,
            }
        }
        return true;
    }
    // 3D and motion blur change the layer: a locked one is passed over.
    let fits = match switch {
        Switch::Hide | Switch::Lock | Switch::Tuck => true,
        Switch::Isolate => l.group_id.is_empty(),
        Switch::Audio => sounds(l),
        Switch::Three => !l.locked && !matches!(l.kind.as_bytes(), b"camera" | b"light"),
        Switch::Blur => !l.locked,
    };
    if !fits || shown_on(scene, i, switch) == on {
        return false;
    }
    let l = Arc::make_mut(&mut scene.layers[i]);
    match switch {
        Switch::Hide => l.visible = on,
        Switch::Isolate => l.isolated = on,
        Switch::Lock => l.locked = on,
        Switch::Audio => l.audio_enabled = on,
        Switch::Three => edit::set_three_d(l, on),
        Switch::Blur => l.motion_blur = on,
        Switch::Tuck => {}
    }
    true
}

/// clickTargets: every picked layer when the row is among several picked,
/// else that row's alone.
fn click_targets(s: &State, i: usize) -> Vec<usize> {
    if s.picked.len() < 2 || !s.picked.contains(&i) {
        return vec![i];
    }
    let mut targets: Vec<usize> = s.picked.iter().copied().filter(|&n| s.scene.layers.get(n).is_some_and(|l| l.group_id == s.group)).collect();
    if !targets.contains(&i) {
        targets.push(i);
    }
    targets
}

/// soloOnly (Alt on a solo switch): this one alone -- a Layer Struktur, what it
/// holds -- or none, when it already is alone.
fn solo_only(s: &mut State, i: usize) {
    let scene = &s.scene;
    let chosen: Vec<usize> = if scene.layers[i].is_structure() { edit::structure_contents(scene, i).into_iter().filter(|&n| !scene.layers[n].is_structure()).collect() } else { vec![i] };
    let soloable: Vec<usize> = (0..scene.layers.len()).filter(|&n| !scene.layers[n].is_structure() && scene.layers[n].group_id.is_empty()).collect();
    let already = !chosen.is_empty() && soloable.iter().all(|&n| scene.layers[n].isolated == chosen.contains(&n));
    s.change(|scene| {
        for &n in &soloable {
            Arc::make_mut(&mut scene.layers[n]).isolated = !already && chosen.contains(&n);
        }
    });
}

/// What a locked layer says when one of its own is asked of it.
pub(crate) fn locked_words(l: &Layer) -> String {
    format!("{} is locked: click its lock, or press Ctrl+Shift+L, to unlock it.", l.name)
}

/// A switch pressed: turned at once for every layer it reaches, one undo step
/// for it and the rows swept after.
fn press_switch(s: &mut State, i: usize, switch: Switch, modifiers: egui::Modifiers) {
    let l = &s.scene.layers[i];
    if switch == Switch::Isolate && (l.is_structure() || l.group_id.is_empty()) && modifiers.alt {
        solo_only(s, i);
        return;
    }
    if l.locked && matches!(switch, Switch::Three | Switch::Blur) && !l.is_structure() {
        s.status = locked_words(l);
        return;
    }
    let on = !shown_on(&s.scene, i, switch);
    s.history.checkpoint(&s.scene);
    let mut changed = false;
    for n in click_targets(s, i) {
        changed |= turn(&mut s.scene, n, switch, on);
    }
    if changed {
        s.mark();
        if switch == Switch::Tuck && on && crate::layertools::hides_tucked(&s.scene) {
            s.status = "Tucked away: Hide Tucked Layers is on, so it left the timeline. The button at the top of the timeline lists tucked layers again.".into();
        }
    }
    s.timeline.drag = Some(Drag::Sweep { switch, on, changed });
}

/// A switch turned by one touch of it: [`press_switch`], with nothing swept after it.
fn tap_switch(s: &mut State, i: usize, switch: Switch, modifiers: egui::Modifiers) {
    press_switch(s, i, switch, modifiers);
    if let Some(Drag::Sweep { changed: false, .. }) = s.timeline.drag.take() {
        // (There is nothing to undo.)
        s.history.drop_last();
    }
}

/// Whether a layer has a blend mode and a track matte.
fn takes_blend(l: &Layer) -> bool {
    !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty")
}

/// Whether a layer can be another's track matte.
fn can_matte(l: &Layer) -> bool {
    takes_blend(l) && !l.is_structure() && l.group_id.is_empty()
}

/// Whether `parent` can carry `child`: not itself, and not one that hangs from
/// it.
fn can_hang(scene: &Scene, child: usize, parent: usize) -> bool {
    let l = &scene.layers[child];
    if child == parent || l.is_structure() || scene.layers[parent].is_structure() {
        return false;
    }
    let mut cursor = scene.layers[parent].id.clone();
    for _ in 0..=scene.layers.len() {
        if cursor.is_empty() {
            return true;
        }
        if cursor == l.id {
            return false;
        }
        cursor = scene.layers.iter().find(|c| c.id == cursor).map(|c| c.parent_id.clone()).unwrap_or_default();
    }
    false
}

/// setParentFrom: the row's layer (every picked one, when it is among them)
/// hung from `parent`; one undo step, none where nothing changes.
fn parent_from(s: &mut State, i: usize, parent: Option<usize>) {
    let parent_id = parent.map(|p| s.scene.layers[p].id.clone()).unwrap_or_default();
    let mut scene = s.scene.clone();
    let mut changed = false;
    for n in click_targets(s, i) {
        if Some(n) != parent && !scene.layers[n].is_structure() && scene.layers[n].parent_id != parent_id {
            changed |= edit::set_layer_parent(&mut scene, n, parent);
        }
    }
    if changed {
        s.history.checkpoint(&s.scene);
        s.scene = scene;
        s.mark();
    }
}

/// setMatteFrom: the same for the track matte (empty: none).
fn matte_from(s: &mut State, i: usize, matte: Wtf8) {
    let changing: Vec<usize> = click_targets(s, i)
        .into_iter()
        .filter(|&n| {
            let l = &s.scene.layers[n];
            takes_blend(l) && l.id != matte && l.track_matte_id != matte
        })
        .collect();
    if !changing.is_empty() {
        s.change(|scene| {
            for &n in &changing {
                Arc::make_mut(&mut scene.layers[n]).track_matte_id = matte.clone();
            }
        });
    }
}

/// The parent cell's menu (showParentMenu).
fn parent_menu(ui: &mut egui::Ui, s: &mut State, i: usize) {
    // (On a phone nothing else says which it is.)
    let is = |id: &Wtf8, now: &Wtf8| small::now() && id == now;
    let now = s.scene.layers[i].parent_id.clone();
    if ui.add(egui::Button::new("None").selected(is(&Wtf8::new(), &now))).clicked() {
        parent_from(s, i, None);
    }
    if ui.add_enabled(!s.scene.layers[i].is_structure(), egui::Button::new("New Empty")).clicked() {
        if click_targets(s, i).len() < 2 {
            s.pick(i, egui::Modifiers::NONE);
        }
        crate::commands::parent_to_empty(s);
    }
    ui.separator();
    egui::ScrollArea::vertical().max_height(small::pick(230.0, 360.0)).show(ui, |ui| {
        for n in 0..s.scene.layers.len() {
            let Some(other) = s.scene.layers.get(n).filter(|o| !o.is_structure()) else { continue };
            let label = format!("{}. {}", n + 1, other.name);
            if ui.add_enabled(can_hang(&s.scene, i, n), egui::Button::new(label).selected(is(&other.id, &now))).clicked() {
                parent_from(s, i, Some(n));
            }
        }
    });
}

/// The matte cell's menu.
fn matte_menu(ui: &mut egui::Ui, s: &mut State, i: usize) {
    let is = |id: &Wtf8, now: &Wtf8| small::now() && id == now;
    let now = s.scene.layers[i].track_matte_id.clone();
    if ui.add(egui::Button::new("No Matte").selected(is(&Wtf8::new(), &now))).clicked() {
        matte_from(s, i, Wtf8::new());
    }
    ui.separator();
    egui::ScrollArea::vertical().max_height(small::pick(230.0, 360.0)).show(ui, |ui| {
        for n in 0..s.scene.layers.len() {
            let Some(other) = s.scene.layers.get(n).filter(|o| n != i && can_matte(o)) else { continue };
            let (label, id) = (format!("{}. {}", n + 1, other.name), other.id.clone());
            if ui.add(egui::Button::new(label).selected(is(&id, &now))).clicked() {
                matte_from(s, i, id);
            }
        }
    });
}

/// A layer's label colours (showLabelMenu).
fn label_menu(ui: &mut egui::Ui, s: &mut State, i: usize) {
    let Some(l) = s.scene.layers.get(i).cloned() else { return };
    if ui.selectable_label(!l.label_color.valid, "None").clicked() {
        s.set_label(wavy_core::project::Color::INVALID);
    }
    ui.separator();
    for (n, (name, hex)) in wavy_core::edit::LABEL_COLOURS.iter().enumerate() {
        let colour = wavy_core::project::Color::from_str(hex);
        let [r, g, b, _] = colour.rgba_f();
        ui.horizontal(|ui| {
            ui.colored_label(Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8), "\u{25A0}");
            if ui.selectable_label(l.label_color.valid && l.label_color == colour, format!("{}. {name}", n + 1)).clicked() {
                s.set_label(colour);
            }
        });
    }
    ui.separator();
    if ui.button("Select Label Group").clicked() {
        s.select_label_group(i);
    }
}

/// The pick whip a press at `at` on layer `i`'s row (its top at `top`) draws:
/// Some(true) the matte's, Some(false) the parent's.
fn wire_at(scene: &Scene, cols: Cols, i: usize, top: f32, at: Pos2) -> Option<bool> {
    let l = &scene.layers[i];
    if l.is_structure() || l.locked {
        return None;
    }
    if takes_blend(l) && cols.matte_cell(top).contains(at) {
        return Some(true);
    }
    (at.x >= cols.parent() && at.x < cols.blend()).then_some(false)
}

/// Where the pick whip is: the row under it, and whether it takes the wire.
fn whip_target(scene: &Scene, row: Option<&Row>, source: usize, matte: bool) -> (Option<usize>, bool) {
    let Some(&Row::Layer(i)) = row else { return (None, false) };
    if matte {
        let fits = i != source && can_matte(&scene.layers[i]);
        return (fits.then_some(i), fits);
    }
    (Some(i), can_hang(scene, source, i))
}

/// A drop-down drawn in a row: its words, elided, and its chevron.
fn pill(painter: &egui::Painter, at: Rect, text: &str, active: bool, enabled: bool) {
    if theme::classic() {
        theme::button_face(painter, at, theme::Press { hovered: enabled && painter.ctx().rect_contains_pointer(painter.layer_id(), at.intersect(painter.clip_rect())), ..Default::default() });
        let words = Rect::from_min_max(Pos2::new(at.left() + 5.0, at.top()), Pos2::new(at.right() - 12.0, at.bottom()));
        elided(painter, words, text, FontId::proportional(11.0), theme::two(0, if enabled { 0xD8D8D8 } else { 0x7A7A7A }));
        if enabled {
            theme::list_arrow(painter, Pos2::new(at.right() - 7.0, at.center().y), theme::two(0, 0xD2D2D2));
        }
        return;
    }
    let (pen, fill, ink) = if !enabled {
        (0x1E1E22, 0x141416, 0x5A5A62)
    } else if active {
        (0x44444C, 0x222228, 0xE2E2E2)
    } else {
        (0x28282E, 0x18181C, 0xD0D0D6)
    };
    painter.rect(at, CornerRadius::same(3), theme::hex(fill), Stroke::new(1.0, theme::hex(pen)), StrokeKind::Middle);
    let words = Rect::from_min_max(Pos2::new(at.left() + 5.0, at.top()), Pos2::new(at.right() - 11.0, at.bottom()));
    elided(painter, words, text, FontId::proportional(10.0), theme::hex(ink));
    if enabled {
        let (cx, cy) = (at.right() - 6.5, at.center().y);
        let chevron = Stroke::new(1.2, theme::hex(if active { 0xE2E2E2 } else { 0x888890 }));
        painter.add(Shape::line(vec![Pos2::new(cx - 2.5, cy - 1.0), Pos2::new(cx, cy + 1.5), Pos2::new(cx + 2.5, cy - 1.0)], chevron));
    }
}

/// Words at the left of `room`, cut short with an ellipsis where they run past it.
fn elided(painter: &egui::Painter, room: Rect, text: &str, font: FontId, ink: Color32) -> f32 {
    if room.width() < 4.0 {
        return 0.0;
    }
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat::simple(font, ink));
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.width());
    let galley = painter.layout_job(job);
    let wide = galley.size().x;
    painter.galley(Pos2::new(room.left(), room.center().y - galley.size().y / 2.0), galley, ink);
    wide
}

/// Layer `i`'s columns on a phone: its eye (or a sound's speaker), its arrow, what it is, and
/// its name.
fn few_cells(s: &State, painter: &egui::Painter, cols: Cols, i: usize, top: f32, picked: bool) {
    let l = &s.scene.layers[i];
    let mid = top + ROW() / 2.0;
    if picked {
        let row = Rect::from_min_size(Pos2::new(cols.left, top), Vec2::new(cols.shown, ROW()));
        painter.rect_filled(row, 0.0, theme::two(0x253548, 0x4E4E4E));
        if !theme::classic() {
            painter.rect_filled(Rect::from_min_size(row.min, Vec2::new(3.0, ROW())), 0.0, theme::hex(0x2D8CFF));
        }
    }
    let x = cols.switch(Switch::Hide);
    if l.kind == "audio" {
        let heard = shown_on(&s.scene, i, Switch::Audio);
        tlpaint::speaker(painter, x, mid, heard, theme::hex(if heard { 0xE2E2E2 } else { 0x686870 }));
    } else {
        tlpaint::eye(painter, x, mid, shown_on(&s.scene, i, Switch::Hide));
    }
    // (Alone, and the others are not seen because of it.)
    if shown_on(&s.scene, i, Switch::Isolate) {
        painter.circle_filled(Pos2::new(x + 8.0, mid - 6.0), 2.4, theme::two(0xFFC94D, 0xE2AD49));
    }
    arrow(painter, cols.arrow(), mid, l.expanded);
    let depth = depth_of(&s.scene, i) as f32;
    for level in 0..depth as usize {
        let x = cols.no() + level as f32 * deeper() + 10.0;
        painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + ROW())], Stroke::new(1.0, theme::hex(0x4A4C58)));
    }
    let from = cols.no() + depth * deeper();
    let colour = identity(l);
    tlpaint::kind(painter, from + 11.0, mid, l.kind.as_bytes(), l.is_structure(), theme::pick(mix(colour, Color32::WHITE, 0.25), colour));
    let mut to = cols.edge() - 3.0;
    if shown_on(&s.scene, i, Switch::Lock) {
        to -= 14.0;
        tlpaint::padlock(painter, to + 8.0, mid, true, theme::two(0xFFBE32, 0xE2AD49));
    }
    // A Reference Layer's name is fainter.
    let faint = crate::layertools::switched(l, "reference");
    let ink = theme::hex(if picked { 0xFFFFFF } else if faint { 0x9A9AA6 } else { 0xC8C8D0 });
    elided(painter, Rect::from_min_max(Pos2::new(from + 22.0, top), Pos2::new(to, top + ROW())), &l.name.to_string(), FontId::proportional(11.0), ink);
}

/// Layer `i`'s columns, left of the time.
fn layer_cells(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, cols: Cols, i: usize, top: f32, picked: bool) {
    if cols.marks {
        return finger::cells(s, painter, cols, i, top, picked);
    }
    if cols.few {
        return few_cells(s, painter, cols, i, top, picked);
    }
    let l = s.scene.layers[i].clone();
    let mid = top + ROW() / 2.0;
    let left = cols.left;
    let row = Rect::from_min_size(Pos2::new(left, top), Vec2::new(cols.w, ROW()));
    let classic = theme::classic();
    if classic {
        if picked {
            painter.rect_filled(row, 0.0, theme::two(0, 0x4E4E4E));
        }
        for switch in BEFORE {
            theme::cell(painter, Pos2::new(cols.switch(switch), mid));
        }
    } else if picked {
        painter.rect_filled(row, 0.0, theme::hex(0x253548));
        painter.rect_filled(Rect::from_min_size(row.min, Vec2::new(3.0, ROW())), 0.0, theme::hex(0x2D8CFF));
        painter.rect_filled(Rect::from_min_max(Pos2::new(left + 3.0, top), Pos2::new(cols.no(), top + ROW())), 0.0, theme::hex(0x202D3E));
    }
    let on = |a: bool| theme::two(if a { 0xE2E2E2 } else { 0x686870 }, if a { 0xF0F0F0 } else { 0x7A7A7A });
    let seen_now = shown_on(&s.scene, i, Switch::Hide);
    // On Classic a switch that is off is its empty square.
    if seen_now || !classic {
        tlpaint::eye(painter, cols.switch(Switch::Hide), mid, seen_now);
    }
    if has_sound(&s.scene, i) {
        let heard = shown_on(&s.scene, i, Switch::Audio);
        if heard || !classic {
            tlpaint::speaker(painter, cols.switch(Switch::Audio), mid, heard, on(heard));
        }
    }
    if l.group_id.is_empty() {
        let any = s.scene.layers.iter().any(|o| o.isolated && o.group_id.is_empty());
        let solo = shown_on(&s.scene, i, Switch::Isolate);
        if !classic {
            tlpaint::solo(painter, cols.switch(Switch::Isolate), mid, solo, any && !solo);
        } else if solo {
            painter.circle_filled(Pos2::new(cols.switch(Switch::Isolate), mid), 2.8, theme::two(0, 0xE2AD49));
        }
    }
    let locked = shown_on(&s.scene, i, Switch::Lock);
    if locked || !classic {
        tlpaint::lock(painter, cols.switch(Switch::Lock), mid, locked, theme::hex(0x4E4E58));
    }
    arrow(painter, cols.arrow(), mid, l.expanded);
    let colour = identity(&l);
    painter.rect(Rect::from_center_size(Pos2::new(cols.label(), mid), Vec2::splat(10.0)), CornerRadius::same(theme::pick(0, 2)), colour, Stroke::new(1.0, Color32::from_black_alpha(120)), StrokeKind::Middle);
    let font = FontId::proportional(11.0);
    painter.text(Pos2::new((cols.hide() + cols.no()) / 2.0, mid), Align2::CENTER_CENTER, format!("{}", i + 1), font.clone(), theme::hex(0xE2E2E2));
    // How deep inside Layer Struktur it is.
    let mut depth = 0;
    let mut at = l.structure_id.clone();
    while !at.is_empty() && depth < 16 {
        depth += 1;
        at = s.scene.layers.iter().find(|o| o.id == at).map(|o| o.structure_id.clone()).unwrap_or_default();
    }
    let indent = depth as f32 * 20.0;
    for level in 0..depth {
        let x = cols.no() + level as f32 * 20.0 + 13.5;
        painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + ROW())], Stroke::new(1.0, theme::hex(0x4A4C58)));
    }
    let structure = l.is_structure();
    tlpaint::kind(painter, cols.no() + indent + 13.0, mid, l.kind.as_bytes(), structure, theme::pick(mix(colour, Color32::WHITE, 0.25), colour));
    let name_left = cols.no() + indent + 26.0;
    let room = Rect::from_min_max(Pos2::new(name_left, top), Pos2::new(if structure { cols.after() } else { cols.parent() } - 2.0, top + ROW()));
    let ink = theme::hex(if picked { 0xFFFFFF } else { 0xC8C8D0 });
    let renaming = matches!(&s.timeline.renaming, Some((at, _)) if *at == i);
    if !renaming {
        // A Reference Layer: its name fainter, "reference" after it.
        if crate::layertools::switched(&l, "reference") {
            let faint = theme::hex(if picked { 0xD8D8E0 } else { 0x9A9AA6 });
            let used = painter.layout_no_wrap(l.name.to_string(), font.clone(), faint).size().x;
            elided(painter, room, &l.name.to_string(), font, faint);
            if used + 76.0 < room.width() {
                painter.text(Pos2::new(room.left() + used + 6.0, mid), Align2::LEFT_CENTER, "reference", FontId::proportional(11.0), theme::hex(0x6E6E7A));
            }
        } else {
            elided(painter, room, &l.name.to_string(), font, ink);
        }
    }

    let id = ui.scope_id().with(("layer row", i));
    let click = |ui: &mut egui::Ui, at: Rect, what: &str| ui.interact(at, id.with(what), Sense::click());
    // Tuck.
    let tucked = crate::layertools::switched(&l, "tucked");
    let at = tile(painter, cols.switch(Switch::Tuck), top, tucked, true);
    tlpaint::tuck(painter, at.center().x, at.center().y, tucked, on(tucked));
    let tip = if tucked { "Untuck Layer" } else { "Tuck Layer: out of the timeline while Hide Tucked Layers is on" };
    ui.interact(at, id.with("tuck"), Sense::hover()).on_hover_text(tip);
    // The colour square: its label's menu.
    let square = Rect::from_center_size(Pos2::new(cols.label() + 2.0, mid), Vec2::new(20.0, ROW()));
    if !l.locked {
        let r = click(ui, square, "label");
        if r.clicked() && !s.picked.contains(&i) {
            s.pick(i, egui::Modifiers::NONE);
        }
        egui::Popup::menu(&r).show(|ui| label_menu(ui, s, i));
    }
    let rule = Stroke::new(1.0, theme::hex(0x141416));
    if structure {
        for x in cols.rules() {
            if !classic && (x <= cols.no() || x >= cols.after()) {
                painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + ROW())], rule);
            }
        }
        return;
    }
    // A locked layer's cells answer only with why they do not.
    let refused = |s: &mut State, r: &egui::Response| {
        if r.clicked() {
            s.status = locked_words(&l);
        }
    };
    // Parent.
    let named = |id: &Wtf8| s.scene.layers.iter().position(|o| !id.is_empty() && &o.id == id).map(|n| format!("{}. {}", n + 1, s.scene.layers[n].name));
    let parent = named(&l.parent_id);
    let matte = named(&l.track_matte_id);
    let at = cols.parent_cell(top);
    pill(painter, at, parent.as_deref().unwrap_or("None"), parent.is_some(), true);
    let r = click(ui, at, "parent").on_hover_text("Click to choose a parent, or drag to link");
    if l.locked {
        refused(s, &r);
    } else {
        egui::Popup::menu(&r).show(|ui| parent_menu(ui, s, i));
    }
    // Blend mode.
    let can_blend = !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty");
    let blend = if can_blend { BLEND_MODES.iter().find(|(k, _)| l.blend_mode.to_str() == *k).map_or("Normal", |(_, n)| n) } else { "\u{2014}" };
    let at = Rect::from_min_size(Pos2::new(cols.blend() + MODE_IN, top + 3.0), Vec2::new(cols.c.blend - 4.0, 16.0));
    pill(painter, at, blend, l.blend_mode != "normal", can_blend);
    let r = click(ui, at, "blend").on_hover_text(if can_blend { "Choose how this layer blends with layers below" } else { "This layer has no pixels to blend" });
    if can_blend && l.locked {
        refused(s, &r);
    } else if can_blend {
        egui::Popup::menu(&r).show(|ui| {
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (key, name) in BLEND_MODES {
                    if matches!(key, "darken" | "lighten" | "overlay" | "difference" | "hue") {
                        ui.separator();
                    }
                    if ui.selectable_label(l.blend_mode.to_str() == key, name).clicked() {
                        let targets: Vec<usize> = click_targets(s, i).into_iter().filter(|&n| takes_blend(&s.scene.layers[n])).collect();
                        s.change(|scene| {
                            for &n in &targets {
                                Arc::make_mut(&mut scene.layers[n]).blend_mode = Wtf8::from(key);
                            }
                        });
                    }
                }
            });
        });
    }
    // Track matte, and its inverting.
    let at = cols.matte_cell(top);
    pill(painter, at, matte.as_deref().unwrap_or("None"), matte.is_some(), can_blend);
    if can_blend {
        let r = click(ui, at, "matte").on_hover_text("Track Matte: Drag pick whip or click to choose layer");
        if l.locked {
            refused(s, &r);
        } else {
            egui::Popup::menu(&r).show(|ui| matte_menu(ui, s, i));
        }
        let at = Rect::from_min_size(Pos2::new(cols.matte() + cols.c.matte - 20.0, top + 3.0), Vec2::new(18.0, 16.0));
        let inv = l.track_matte_inverted;
        let c = at.center();
        if classic {
            theme::cell(painter, c);
        } else {
            painter.rect(at, CornerRadius::same(3), theme::hex(if inv { 0x2C2C32 } else { 0x18181C }), Stroke::new(1.0, theme::hex(if inv { 0x5A5A62 } else { 0x28282E })), StrokeKind::Middle);
        }
        let half = if inv {
            [Pos2::new(c.x - 4.0, c.y + 4.0), Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)]
        } else {
            [Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x - 4.0, c.y + 4.0)]
        };
        painter.add(Shape::convex_polygon(half.to_vec(), theme::two(if inv { 0xE2E2E2 } else { 0x707078 }, if inv { 0xE2AD49 } else { 0x9A9A9A }), Stroke::NONE));
        painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(8.0)), theme::pick(0.0, 1.5), Stroke::new(1.0, theme::two(if inv { 0xE2E2E2 } else { 0x404044 }, if inv { 0xE2AD49 } else { 0x9A9A9A })), StrokeKind::Middle);
        let tip = if inv { "Invert Matte: ON (Click to disable)" } else { "Invert Matte: OFF (Click to enable)" };
        let r = click(ui, at, "invert").on_hover_text(tip);
        if l.locked {
            refused(s, &r);
        } else if r.clicked() {
            let targets: Vec<usize> = click_targets(s, i).into_iter().filter(|&n| takes_blend(&s.scene.layers[n])).collect();
            s.change(|scene| {
                for &n in &targets {
                    Arc::make_mut(&mut scene.layers[n]).track_matte_inverted = !inv;
                }
            });
        }
    }
    // 3D.
    let can_3d = !matches!(l.kind.as_bytes(), b"camera" | b"light");
    let at = tile(painter, cols.switch(Switch::Three), top, l.three_d, can_3d);
    if can_3d && (l.three_d || !classic) {
        tlpaint::cube(painter, at.center().x, at.center().y, on(l.three_d));
    }
    // Motion blur.
    let at = tile(painter, cols.switch(Switch::Blur), top, l.motion_blur, true);
    if l.motion_blur || !classic {
        tlpaint::blur_dots(painter, at.center().x, at.center().y, on(l.motion_blur));
    }
    // Classic's columns are told apart by what is in them.
    for x in cols.rules().filter(|_| !classic) {
        painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + ROW())], rule);
    }
}

fn arrow(painter: &egui::Painter, cx: f32, cy: f32, open: bool) {
    let points = if open {
        vec![Pos2::new(cx - 4.0, cy - 2.5), Pos2::new(cx + 4.0, cy - 2.5), Pos2::new(cx, cy + 3.5)]
    } else {
        vec![Pos2::new(cx - 2.5, cy - 4.0), Pos2::new(cx + 3.5, cy), Pos2::new(cx - 2.5, cy + 4.0)]
    };
    painter.add(Shape::convex_polygon(points, theme::hex(0xD0D0D0), Stroke::NONE));
}

/// guideX: where a group line runs down a row's left.
fn guide_x(level: u8) -> f32 {
    56.0 + f32::from(level) * 16.0
}

/// The group lines down a row's left (main.cpp's guides).
fn guides(painter: &egui::Painter, left: f32, top: f32, h: f32, which: u8) {
    if theme::classic() {
        return;
    }
    for level in 0..3 {
        if which & (1 << level) != 0 {
            let x = left + inward(guide_x(level)) + 0.5;
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, top + h)], Stroke::new(1.0, theme::hex(0x282828)));
        }
    }
}

/// Where a section's arrow is, and how far from it a click still folds.
fn arrow_at(section: u8) -> (f32, f32) {
    match section {
        3 | 5 | 16 | 17 | 18 | 19 => (inward(88.0), 12.0),
        10 => (inward(104.0), 12.0),
        13 => (inward(88.0), 10.0),
        _ => (72.0, 12.0),
    }
}

/// How far in a heading within others stands, `x` on a computer: less so on a phone.
pub(crate) fn inward(x: f32) -> f32 {
    small::pick(72.0 + (x - 72.0) * 0.625, x)
}

/// A mask heading's menu (main.cpp's): rename it, copy it with its keys, work
/// its handles out from its points, stand its box in the viewer, delete it.
fn mask_menu(ui: &mut egui::Ui, s: &mut State, i: usize, m: usize) {
    let Some(mask) = s.scene.layers.get(i).and_then(|l| l.masks.get(m)).and_then(Json::as_object).cloned() else {
        ui.close();
        return;
    };
    if small::now() {
        // What its row has boxes for where there is room for them.
        let mut next = None;
        ui.menu_button("Mode", |ui| small::pushed(ui, |ui| next = mask_modes(ui, &mask)));
        if let Some(next) = next.or(mask_ticks(ui, &mask)) {
            ui.close();
            s.change(|scene| Arc::make_mut(&mut scene.layers[i]).masks[m] = Json::Object(next));
        }
        ui.separator();
    }
    if ui.button("Rename Mask\u{2026}").clicked() {
        ui.close();
        let name = mask.get("name").map_or_else(|| format!("Mask {}", m + 1), |n| n.to_text().to_string());
        if let Some(next) = wavy_script::dialogs::prompt("Mask Name:", &name, "Rename Mask").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[i]);
                let mut o = l.masks[m].as_object().cloned().unwrap_or_default();
                o.insert("name", Json::String(next.as_str().into()));
                l.masks[m] = Json::Object(o);
            });
        }
    }
    if ui.button("Duplicate Mask").clicked() {
        ui.close();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[i]);
            let mut copy = mask.clone();
            copy.insert("name", Json::String(format!("{} copy", mask.text("name")).as_str().into()));
            // At the end, its keys and Mask Path outlines with it.
            l.masks.push(Json::Object(copy));
            let to = l.masks.len() - 1;
            edit::copy_mask_curves(l, m, to);
        });
    }
    let mut roto = mask.bool_or("rotoBezier", false);
    if ui.checkbox(&mut roto, "RotoBezier").changed() {
        ui.close();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[i]);
            let mut o = l.masks[m].as_object().cloned().unwrap_or_default();
            o.insert("rotoBezier", Json::Bool(roto));
            maskshapes::bake_roto_bezier(&mut o);
            l.masks[m] = Json::Object(o);
        });
    }
    if ui.button("Mask Transform Box").clicked() {
        ui.close();
        s.pick(i, egui::Modifiers::NONE);
        s.masks.selected = Some((s.scene.layers[i].id.clone(), m));
        crate::maskbox::open(s, true, vec![m]);
    }
    ui.separator();
    if ui.button("Delete Mask").clicked() {
        ui.close();
        s.change(|scene| {
            edit::remove_layer_mask(Arc::make_mut(&mut scene.layers[i]), m);
        });
        s.masks.selected = None;
    }
}

/// A mask's colour in the timeline when it has none of its own.
const MASK_COLOURS: [u32; 8] = [0xE254FF, 0xFFFF00, 0x00E5FF, 0x50FF50, 0xFF8C00, 0xFF4040, 0x9D65FF, 0x00B0FF];

/// How a mask goes with those before it.
const MASK_MODES: [&str; 7] = ["Add", "Subtract", "Intersect", "Lighten", "Darken", "Difference", "None"];

/// That of `mask`.
fn mask_mode(mask: &JsonObject) -> String {
    mask.get("mode").map_or_else(|| if mask.bool_or("inverted", false) { "Subtract" } else { "Add" }.to_string(), |v| v.to_text().to_string())
}

/// `mask` in another mode. Inverted is how the timeline shows Subtract: leaving Subtract for
/// another mode leaves its inversion with it.
fn with_mask_mode(mask: &JsonObject, option: &str) -> JsonObject {
    let mut next = mask.clone();
    next.insert("mode", Json::String(option.into()));
    if option == "Subtract" {
        next.insert("inverted", Json::Bool(true));
    } else if option == "Add" || mask_mode(mask) == "Subtract" {
        next.insert("inverted", Json::Bool(false));
    }
    next
}

/// `mask` turned inside out, or back.
fn with_mask_inverted(mask: &JsonObject, inverted: bool) -> JsonObject {
    let (mut next, mode) = (mask.clone(), mask_mode(mask));
    next.insert("inverted", Json::Bool(inverted));
    if inverted && mode == "Add" {
        next.insert("mode", Json::String("Subtract".into()));
    } else if !inverted && mode == "Subtract" {
        next.insert("mode", Json::String("Add".into()));
    }
    next
}

/// In a menu, the modes for `mask` to choose from: it, in the one that is chosen.
fn mask_modes(ui: &mut egui::Ui, mask: &JsonObject) -> Option<JsonObject> {
    let (mode, mut next) = (mask_mode(mask), None);
    for option in MASK_MODES {
        if ui.selectable_label(mode == option, option).clicked() {
            next = Some(with_mask_mode(mask, option));
        }
    }
    next
}

/// And whether it is inverted, and locked.
fn mask_ticks(ui: &mut egui::Ui, mask: &JsonObject) -> Option<JsonObject> {
    let (mut inverts, mut locks) = (mask.bool_or("inverted", false), mask.bool_or("locked", false));
    let mut next = None;
    if ui.checkbox(&mut inverts, "Inverted").changed() {
        next = Some(with_mask_inverted(mask, inverts));
    }
    if ui.checkbox(&mut locks, "Locked").changed() {
        let mut locked = mask.clone();
        locked.insert("locked", Json::Bool(locks));
        next = Some(locked);
    }
    next
}

/// A mask's heading line: its colour, name, mode, Invert and lock. On a phone the last three
/// are words, which end at `end`, to be touched for others; where that is not, after the name.
#[allow(clippy::too_many_arguments)]
fn mask_heading(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, cols: Cols, i: usize, m: usize, top: f32, end: Option<(&egui::Painter, f32)>) {
    let left = cols.under();
    let Some(mask) = s.scene.layers[i].masks.get(m).and_then(Json::as_object).cloned() else { return };
    let mid = top + HEAD() / 2.0;
    let id = ui.scope_id().with(("mask line", i, m));
    let mut changed = None;
    let colour = mask
        .get("color")
        .map(|c| c.to_text().to_string())
        .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
        .unwrap_or(MASK_COLOURS[m % 8]);
    let swatch = if small::now() { Rect::from_center_size(Pos2::new(left + inward(88.0) + 21.0, mid), Vec2::splat(14.0)) } else { Rect::from_min_size(Pos2::new(left + 104.0, mid - 6.0), Vec2::splat(12.0)) };
    let channel = |at: u32| ((colour >> at) & 255) as f32 / 255.0;
    let mut rgba = [channel(16), channel(8), channel(0), 1.0];
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(swatch).id_salt(("mask swatch", i, m)));
    child.set_clip_rect(painter.clip_rect());
    child.spacing_mut().interact_size = swatch.size();
    let (edit, _) = theme::colour_field(&mut child, &mut rgba, "Mask Color", false);
    crate::params::apply(s, edit, |s| {
        let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut next = mask.clone();
        next.insert("color", Json::String(format!("#{:02x}{:02x}{:02x}", to8(rgba[0]), to8(rgba[1]), to8(rgba[2])).into()));
        Arc::make_mut(&mut s.scene.layers[i]).masks[m] = Json::Object(next);
    });
    let name = mask.get("name").map_or_else(|| format!("Mask {}", m + 1), |n| n.to_text().to_string());
    if small::now() {
        // (A finger held on the row has them in its menu.)
        let mode = mask_mode(&mask);
        let mut says = mode.clone();
        for (on, word) in [(mask.bool_or("inverted", false) && mode != "Subtract", "inverted"), (mask.bool_or("locked", false), "locked")] {
            if on {
                says += &format!(", {word}");
            }
        }
        let wide = |text: &str, large: f32| painter.layout_no_wrap(text.to_string(), FontId::proportional(large), Color32::WHITE).size().x + 1.0;
        let room = Rect::from_min_max(Pos2::new(swatch.right() + 6.0, top), Pos2::new(painter.clip_rect().right() - 3.0, top + HEAD()));
        let (letters, ink, said) = (FontId::proportional(11.0), theme::hex(0xEEEEEE), theme::two(0x4CA3FF, 0xE2AD49));
        let Some((across, right)) = end else {
            // (Of a long name as much as leaves what is said after it to be read.)
            let end = (room.left() + wide(&name, 11.0)).min((room.right() - wide(&says, 9.0) - 6.0).max(room.center().x));
            elided(painter, room.with_max_x(end), &name, letters, ink);
            elided(painter, room.with_min_x(end + 6.0), &says, FontId::proportional(9.0), said);
            return;
        };
        elided(painter, room, &name, letters.clone(), ink);
        across.text(Pos2::new(right, mid), Align2::RIGHT_CENTER, &says, letters, said);
        let words = Rect::from_min_max(Pos2::new(right - wide(&says, 11.0), top), Pos2::new(right, top + HEAD()));
        let hit = ui.interact(words.expand2(Vec2::new(6.0, -2.0)), id.with("ways"), Sense::click());
        egui::Popup::menu(&hit).show(|ui| {
            small::pushed(ui, |ui| {
                changed = mask_modes(ui, &mask);
                ui.separator();
                changed = changed.take().or(mask_ticks(ui, &mask));
            });
        });
        if let Some(next) = changed {
            egui::Popup::close_id(ui.ctx(), egui::Popup::default_response_id(&hit));
            s.change(|scene| Arc::make_mut(&mut scene.layers[i]).masks[m] = Json::Object(next));
        }
        return;
    }
    let values = cols.values();
    let room = Rect::from_min_max(Pos2::new(swatch.right() + 6.0, top), Pos2::new(values - 6.0, top + HEAD()));
    elided(painter, room, &name, FontId::proportional(11.0), theme::hex(0xD0D0D8));

    let inverted = mask.bool_or("inverted", false);
    let mode = mask_mode(&mask);
    let high = (HEAD() - 2.0).min(18.0);
    let mode_box = Rect::from_center_size(Pos2::new(values + 34.0, mid), Vec2::new(68.0, high));
    if theme::classic() {
        pill(painter, mode_box, &mode, false, true);
    } else {
        painter.rect(mode_box, 3.0, theme::hex(0x26262B), Stroke::new(1.0, theme::hex(0x3E3E46)), StrokeKind::Middle);
        painter.text(Pos2::new(mode_box.left() + 6.0, mid), Align2::LEFT_CENTER, &mode, FontId::proportional(11.0), theme::hex(0xD0D0D8));
        let tri = mode_box.right() - 8.0;
        painter.add(Shape::convex_polygon(vec![Pos2::new(tri - 3.0, mid - 2.0), Pos2::new(tri + 3.0, mid - 2.0), Pos2::new(tri, mid + 2.0)], theme::hex(0x85859D), Stroke::NONE));
    }
    let response = ui.interact(mode_box, id.with("mode"), Sense::click());
    egui::Popup::menu(&response).show(|ui| {
        for option in MASK_MODES {
            if ui.selectable_label(mode == option, option).clicked() {
                changed = Some(with_mask_mode(&mask, option));
                ui.close();
            }
        }
    });

    let tick = Rect::from_min_size(Pos2::new(values + 74.0, mid - 6.0), Vec2::splat(12.0));
    if theme::classic() {
        painter.rect_stroke(tick, 0.0, Stroke::new(1.0, theme::two(0, 0x858585)), StrokeKind::Inside);
    } else {
        painter.rect(tick, 2.0, theme::hex(if inverted { 0x2D8CFF } else { 0x26262B }), Stroke::new(1.0, theme::hex(0x3E3E46)), StrokeKind::Middle);
    }
    if inverted {
        let c = tick.center();
        painter.add(Shape::line(vec![Pos2::new(tick.left() + 2.5, c.y), Pos2::new(c.x, tick.bottom() - 2.5), Pos2::new(tick.right() - 2.5, tick.top() + 2.5)], Stroke::new(1.5, Color32::WHITE)));
    }
    painter.text(Pos2::new(tick.right() + 5.0, mid), Align2::LEFT_CENTER, "Invert", FontId::proportional(11.0), theme::hex(0xA0A0AC));
    if ui.interact(Rect::from_min_size(Pos2::new(tick.left(), top), Vec2::new(56.0, HEAD())), id.with("invert"), Sense::click()).clicked() {
        changed = Some(with_mask_inverted(&mask, !inverted));
    }

    let locked = mask.bool_or("locked", false);
    let lock = Rect::from_center_size(Pos2::new(values + 145.0, mid), Vec2::new(18.0, high));
    let ink = theme::hex(if locked { 0xFFBE32 } else { 0x5A5A66 });
    let c = lock.center();
    painter.rect(Rect::from_min_size(c + Vec2::new(-4.0, -1.0), Vec2::new(8.0, 6.0)), 1.0, if locked { ink } else { Color32::TRANSPARENT }, Stroke::new(1.0, ink), StrokeKind::Middle);
    painter.add(Shape::line(vec![c + Vec2::new(-3.0, -1.0), c + Vec2::new(-3.0, -3.0), c + Vec2::new(-1.5, -5.0), c + Vec2::new(1.5, -5.0), c + Vec2::new(3.0, -3.0), c + Vec2::new(3.0, -1.0)], Stroke::new(1.0, ink)));
    if ui.interact(lock, id.with("lock"), Sense::click()).clicked() {
        let mut next = mask.clone();
        next.insert("locked", Json::Bool(!locked));
        changed = Some(next);
    }
    if let Some(next) = changed {
        s.change(|scene| Arc::make_mut(&mut scene.layers[i]).masks[m] = Json::Object(next));
    }
}

/// audioLevelsText: Audio Levels as the timeline writes them.
pub(crate) fn audio_levels_text(decibels: f64) -> String {
    if !(decibels > -96.0) {
        return "-\u{221e} dB".into();
    }
    let d = if decibels.abs() < 0.005 { 0.0 } else { decibels };
    format!("{}{} dB", if d > 0.0 { "+" } else { "" }, params::written(d, 2))
}

/// A section heading: its arrow and name, at the section's indent.
fn section_heading(painter: &egui::Painter, s: &State, l: &Layer, section: u8, key: &Wtf8, left: f32, mid: f32, top: f32, h: f32) {
    let mut ink = theme::two(0xA0A0AC, 0xD8D8D8);
    let (indent, open, name, lines) = match section {
        1 => (72.0, l.transform_expanded, "Transform".to_string(), 0),
        2 => (72.0, l.effects_expanded, "Effect".to_string(), 0),
        3 => (88.0, l.text_animation_expanded, "Text Animation".to_string(), 1),
        4 => (72.0, l.contents_expanded, "Shape Setup".to_string(), 0),
        5 => {
            let name = match wavy_render::generator_kind(l) {
                b"rect" => "Rectangle Path",
                b"circle" => "Ellipse Path",
                b"star" => "Star Path",
                _ => "Polygon Path",
            };
            (88.0, l.path_expanded, name.to_string(), 1)
        }
        6 => (72.0, l.extrude_expanded, "3D Extrude".to_string(), 0),
        7 => (72.0, l.particles_expanded, "Particles".to_string(), 0),
        8 => (72.0, l.light_expanded, "Light".to_string(), 0),
        9 => (72.0, l.surface_expanded, "Surface".to_string(), 0),
        10 => {
            // One Text Animation of the stack: its place and name, dimmed when
            // off.
            let a = &l.character_animation;
            let order = wavy_core::edit::text_animator_order(a);
            let place = order.iter().position(|u| u == key).map_or(0, |n| n + 1);
            let here = wavy_core::edit::text_animator_uid(a);
            let settings = if *key == here {
                Some(a)
            } else {
                a.get("stack").and_then(Json::as_array).unwrap_or(&[]).iter().filter_map(Json::as_object).find(|o| o.text("uid") == *key)
            };
            let own = settings.map_or_else(String::new, |o| o.text("name").to_string());
            let off = settings.is_some_and(|o| o.get("off").is_some_and(|v| v.to_bool(false)));
            let mut title = format!("Text Animation {place}");
            if !own.is_empty() {
                title += &format!("  \u{b7}  {own}");
            }
            if off {
                title += "  (hidden)";
                ink = theme::hex(0x646A7C);
            } else if *key == here {
                ink = theme::hex(0x2D8CFF);
            }
            (104.0, !l.folded_text_animations.contains(key), title, 1)
        }
        12 => (72.0, l.masks_expanded, "Masks".to_string(), 0),
        15 => (72.0, essential_open(l), "Essential Properties".to_string(), 0),
        16 => (88.0, gradient_open(l, false), "Gradient Fill".to_string(), 1),
        17 => (88.0, gradient_open(l, true), "Gradient Stroke".to_string(), 1),
        // A shape modifier (shapemods.rs), dimmed while switched off.
        18 => {
            let id = key.to_string();
            if wavy_render::modifiers::is_off(l, &id) {
                ink = theme::hex(0x646A7C);
            }
            let name = wavy_render::modifiers::by_id(&id).map_or_else(|| id.clone(), |m| m.name.to_string());
            (88.0, wavy_render::modifiers::is_open(l, &id), name, 1)
        }
        // One of the layer's effects, dimmed while it is off.
        19 => {
            let id = key.to_string();
            if l.hidden_effects.bool_or(&id, false) {
                ink = theme::hex(0x646A7C);
            }
            (88.0, crate::timelinerows::effect_open(l, &id), crate::effectsetting::title(&id), 1)
        }
        13 => {
            let open = key.to_string().parse::<usize>().ok().and_then(|m| l.masks.get(m)).and_then(Json::as_object).is_none_or(|o| o.bool_or("expanded", true));
            (88.0, open, String::new(), 1)
        }
        11 => {
            let at = l.additional_transforms.iter().position(|a| a.id == *key);
            let own = at.map(|n| &l.additional_transforms[n]);
            let title = match own {
                Some(a) if !a.name.is_empty() => a.name.to_string(),
                _ => format!("Transform {}", at.map_or(0, |n| n + 2)),
            };
            (72.0, own.is_some_and(|a| a.expanded), title, 0)
        }
        _ => (72.0, audio_open(l), "Audio".to_string(), 0),
    };
    let indent = inward(indent);
    guides(painter, left, top, h, lines);
    // An effect with nothing keyed has nothing to fold.
    if section != 19 || crate::timelinerows::effect_keyed(l, &key.to_str()) {
        arrow(painter, left + indent, mid, heading_open(s, l, section, key, open));
    }
    // A modifier's name stands past its picture.
    let past = if section == 18 { crate::shapemods::NAME_PAST_PICTURE } else { 0.0 };
    let from = Pos2::new(left + indent + 14.0 + past, mid);
    if small::now() {
        // (In what the column has, before its eye.)
        let to = painter.clip_rect().right() - if matches!(section, 18 | 19) { KEY_HERE } else { 3.0 };
        elided(painter, Rect::from_min_max(Pos2::new(from.x, top), Pos2::new(to, top + h)), &name, FontId::proportional(11.0), ink);
        return;
    }
    painter.text(from, Align2::LEFT_CENTER, name, FontId::proportional(11.0), ink);
}

fn audio_open(l: &Layer) -> bool {
    l.extra.get("audioExpanded").is_none_or(|v| v.to_bool(true))
}

fn essential_open(l: &Layer) -> bool {
    l.extra.get(wavy_core::essential::OPEN).is_none_or(|v| v.to_bool(true))
}

/// Whether a shape's Gradient Fill (or Stroke) section is open in the Timeline.
pub(crate) fn gradient_open(l: &Layer, stroke: bool) -> bool {
    l.extra.get(if stroke { "gradientStrokeExpanded" } else { "gradientFillExpanded" }).is_none_or(|v| v.to_bool(true))
}

/// A heading clicked: its section folded or unfolded.
fn toggle_section(l: &mut Layer, section: u8, key: &Wtf8) {
    let flip = |v: &mut bool| *v = !*v;
    match section {
        1 => flip(&mut l.transform_expanded),
        2 => flip(&mut l.effects_expanded),
        3 => flip(&mut l.text_animation_expanded),
        4 => flip(&mut l.contents_expanded),
        5 => flip(&mut l.path_expanded),
        6 => flip(&mut l.extrude_expanded),
        7 => flip(&mut l.particles_expanded),
        8 => flip(&mut l.light_expanded),
        9 => flip(&mut l.surface_expanded),
        12 => flip(&mut l.masks_expanded),
        13 => {
            if let Some(m) = key.to_string().parse::<usize>().ok().filter(|&m| m < l.masks.len()) {
                let mut o = l.masks[m].as_object().cloned().unwrap_or_default();
                let open = o.bool_or("expanded", true);
                o.insert("expanded", Json::Bool(!open));
                l.masks[m] = Json::Object(o);
            }
        }
        10 => match l.folded_text_animations.iter().position(|u| u == key) {
            Some(n) => {
                l.folded_text_animations.remove(n);
            }
            None => l.folded_text_animations.push(key.clone()),
        },
        11 => {
            if let Some(at) = l.additional_transforms.iter_mut().find(|a| a.id == *key) {
                flip(&mut at.expanded);
            }
        }
        15 => {
            let open = essential_open(l);
            l.extra.insert(wavy_core::essential::OPEN, Json::Bool(!open));
        }
        16 | 17 => {
            let open = gradient_open(l, section == 17);
            l.extra.insert(if section == 17 { "gradientStrokeExpanded" } else { "gradientFillExpanded" }, Json::Bool(!open));
        }
        18 => crate::shapemods::toggle_open(l, &key.to_string()),
        19 => crate::timelinerows::toggle_effect_open(l, &key.to_string()),
        _ => {
            let open = audio_open(l);
            l.extra.insert("audioExpanded", Json::Bool(!open));
        }
    }
}

/// The row's curves, a mask setting's made (at the mask's own number) when it
/// has none.
fn made_curves(scene: &mut Scene, row: &PropertyRow, own: f64) -> Vec<usize> {
    match row.keys {
        Keys::MaskSetting(m, what) if row.axes.is_empty() => vec![Arc::make_mut(&mut scene.layers[row.layer]).add_extra(&Wtf8::from(format!("Mask/{m}/{what}")), own)],
        // An instance's own values, from its template's.
        Keys::Essential(k) if row.axes.is_empty() => crate::essential::row_curves(scene, row.layer, k),
        _ => row.axes.clone(),
    }
}

/// What a row with no curves yet shows: a mask setting's own number, or what
/// an instance's template has (and the layer and property that say how each
/// is written).
fn unmade(s: &State, row: &PropertyRow, own: f64) -> Vec<(f64, Option<(usize, usize)>)> {
    match row.keys {
        Keys::Essential(k) => crate::essential::followed(&s.scene, row.layer, k).into_iter().map(|(v, li, p)| (v, Some((li, p)))).collect(),
        _ => vec![(own, None)],
    }
}

/// A mask's own number for a setting, as its curve holds it (Opacity as a
/// share of one).
fn mask_own(l: &Layer, mask: usize, what: &str) -> f64 {
    let object = l.masks.get(mask).and_then(Json::as_object);
    let (default, scale) = if what == "opacity" { (100.0, 0.01) } else { (0.0, 1.0) };
    object.map_or(default, |o| o.double_or(what, default)) * scale
}

/// The room a property row's keyframe icon takes clicks in.
const WATCH: Vec2 = Vec2::new(14.0, 16.0);

/// How wide the place is where a finger puts a key, at the right of the names.
const KEY_HERE: f32 = 26.0;

/// A property row's left side: its keyframe icon, name, keyframe navigator and
/// values.
fn property_cells(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, cols: Cols, row: &PropertyRow, top: f32) {
    let (i, name, axes) = (row.layer, row.name.as_str(), row.axes.as_slice());
    let left = cols.under();
    // (On a phone in two lines, the key at the right end of the upper one: the numbers have
    // the lower one to themselves.)
    let (few, middle_of) = (cols.few, top + PROP() / 2.0);
    let name_left = match row.guides {
        _ if !few => row.name_left,
        0 | 1 => 98.0,
        _ => 104.0,
    };
    let l = s.scene.layers[i].clone();
    guides(painter, left, top, PROP(), row.guides);
    let frame = s.scene.frame;
    let t = frame - l.start;
    let animated = axes.iter().any(|&p| l.at(p).is_some_and(|c| !c.keys.is_empty()));
    // A mask's lines go by the mask: their curves may be made while in use.
    let salt = match row.keys {
        Keys::MaskPath(m) | Keys::MaskSetting(m, _) => (m, usize::MAX),
        Keys::Essential(k) => (k, usize::MAX - 1),
        _ => (usize::MAX, axes.first().copied().unwrap_or(usize::MAX)),
    };
    let id = ui.scope_id().with(("property", i, name, salt));
    let own = match row.keys {
        Keys::MaskSetting(m, what) => mask_own(&l, m, what),
        _ => 0.0,
    };
    let outline = matches!(row.keys, Keys::ShapePath | Keys::MaskPath(_));
    // The keyframe icon, clear of the name.
    let watch = Pos2::new(left + name_left - 11.0, middle_of);
    let around = if few { Vec2::new(26.0, PROP()) } else { WATCH };
    let curves: Vec<_> = axes.iter().filter_map(|&p| l.at(p)).collect();
    let expression = if outline || curves.is_empty() { rows::Expression::Never } else { crate::keying::expression_of(&curves) };
    let over = ui.rect_contains_pointer(Rect::from_center_size(watch, around));
    rows::paint_key(painter, watch, animated, expression == rows::Expression::On, over, !l.locked);
    // With no curves yet, what it shows -- and, for an instance's, the
    // template's layer and property that say how each value is written.
    let followed = if axes.is_empty() { unmade(s, row, own) } else { Vec::new() };
    let values: Vec<f64> = if axes.is_empty() {
        followed.iter().map(|f| f.0).collect()
    } else {
        let frames = Frames::new(&s.scene);
        axes.iter().map(|&p| frames.value(i, p as i32, t)).collect()
    };
    let watched = ui.interact(Rect::from_center_size(watch, around), id.with("watch"), Sense::click()).on_hover_text(match (animated, expression != rows::Expression::Never) {
        (true, true) => "Remove all keyframes (keeps the value here)\nAlt+click for an expression. Right-click for both.",
        (false, true) => "Animate (a key here)\nAlt+click for an expression. Right-click for both.",
        (true, false) => "Remove all keyframes (keeps the value here)",
        (false, false) => "Animate (a key here)",
    });
    if !l.locked {
        let mut asked = rows::Press::None;
        watched.held_menu(|ui| asked = rows::key_menu(ui, animated, expression));
        match asked {
            rows::Press::None => {}
            rows::Press::Expression => crate::exprfield::alt_click(s, i, axes),
            rows::Press::WriteExpression => {
                if !crate::exprfield::start(s, i, axes) {
                    crate::expressions::open(s, i, axes.to_vec());
                }
            }
            rows::Press::KeyHere if !(t >= 0.0 && t < l.duration) => s.status = "The playhead is outside the layer: no keyframe put.".into(),
            rows::Press::Keys | rows::Press::KeyHere => {
                s.history.checkpoint(&s.scene);
                let all = asked == rows::Press::Keys;
                sweep_row(s, row, all, !(all && animated));
                s.keys.clear();
            }
        }
    }
    // (On a phone by a tap: a finger that comes down there may be pushing the rows along.)
    let taken = |ui: &egui::Ui, r: &egui::Response| if few { r.clicked() } else { r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) };
    if taken(ui, &watched) {
        if ui.input(|i| i.modifiers.alt) {
            // Alt-clicked (After Effects'): an expression put on and written
            // in its row, or taken off.
            crate::exprfield::alt_click(s, i, axes);
        } else {
            // Held and drawn down the rows, every one passed goes the same
            // way, all one step.
            let rows = rows_of(s);
            s.history.checkpoint(&s.scene);
            sweep_row(s, row, true, !animated);
            if !few {
                s.timeline.drag = Some(Drag::PropSweep { watch: true, on: !animated, rows });
            }
        }
    }
    let name_room = if few {
        Rect::from_min_max(Pos2::new(left + name_left + 2.0, top + 1.0), Pos2::new(cols.edge() - KEY_HERE + 4.0, top + 1.0 + NAME))
    } else {
        Rect::from_min_max(Pos2::new(left + name_left, top), Pos2::new(cols.values() - 4.0, top + PROP()))
    };
    // The name cut where the values begin.
    let font = FontId::proportional(11.0);
    let cut = painter.layout_no_wrap(name.to_string(), font.clone(), Color32::WHITE).size().x > name_room.width();
    // (On Classic in the ink of the heading over it, as After Effects has them.)
    elided(painter, name_room, name, font, theme::two(0xEEEEEE, 0xD8D8D8));
    let mut label = ui.interact(name_room, id.with("name"), Sense::click());
    if cut {
        label = label.on_hover_text(name);
    }
    if label.clicked() {
        let modifiers = ui.input(|i| i.modifiers);
        crate::rowpicks::click(s, &Row::Property(row.clone()), modifiers);
        // Its keys picked with it, as After Effects picks a property's
        // keyframes when its name is clicked -- ready for F9, a drag, Copy --
        // with those picked before when Ctrl or Shift is held.
        if !modifiers.command && !modifiers.shift {
            s.keys.clear();
        }
        for &p in axes {
            let count = l.at(p).map_or(0, |c| c.keys.len());
            s.keys.extend((0..count).map(|k| (i, p, k)));
        }
    }
    if let Some(&first) = axes.first() {
        label.held_menu(|ui| crate::propmenu::menu(ui, s, i, first, name));
        if label.clicked() {
            s.timeline.graph_prop = Some((i, first));
        }
    }
    // The keyframe navigator: back, the key here, on. On a computer it is under the layer's
    // switches, and there only for what has keys to go through: the first one is put with the
    // keyframe icon.
    let times: Vec<f64> = axes.iter().filter_map(|&p| l.at(p)).flat_map(|c| c.keys.keys().iter().map(|k| k.frame)).collect();
    let before = times.iter().copied().filter(|&k| k < t - 1e-6).fold(None, |m: Option<f64>, k| Some(m.map_or(k, |m| m.max(k))));
    let after = times.iter().copied().filter(|&k| k > t + 1e-6).fold(None, |m: Option<f64>, k| Some(m.map_or(k, |m| m.min(k))));
    let here = times.iter().any(|&k| (k - t).abs() < 0.001);
    let gone_through = few || animated;
    let mid = if few { top + 1.0 + NAME / 2.0 } else { middle_of };
    let middle = Pos2::new(if few { cols.edge() - KEY_HERE / 2.0 } else { cols.left + KEYS }, mid);
    // (On a phone to the keys before and after go the marks beside Play.)
    for (side, some) in [(-1.0, before.is_some()), (1.0, after.is_some())].into_iter().filter(|_| animated && !few) {
        let x = |by: f32| middle.x + side * by;
        if theme::classic() {
            let ink = theme::two(0, if some { 0xBDBDBD } else { 0x5E5E5E });
            painter.add(Shape::convex_polygon(vec![Pos2::new(x(9.0), mid - 3.3), Pos2::new(x(14.0), mid), Pos2::new(x(9.0), mid + 3.3)], ink, Stroke::NONE));
        } else {
            let grey = Stroke::new(1.2, theme::hex(if some { 0x8E90A8 } else { 0x4A4C58 }));
            painter.add(Shape::line(vec![Pos2::new(x(10.0), mid - 3.0), Pos2::new(x(14.0), mid), Pos2::new(x(10.0), mid + 3.0)], grey));
        }
    }
    let eased = axes.iter().filter_map(|&p| l.at(p)).any(|c| {
        let keys = c.keys.keys();
        (0..keys.len()).any(|k| (keys[k].frame - t).abs() < 0.001 && (key_look(keys, k).into || key_look(keys, k).out))
    });
    let larger = small::pick(1.3, 1.0);
    let at = |x: f32, y: f32| middle + Vec2::new(x, y) * larger;
    if !gone_through {
        // Nothing to go through.
    } else if here && eased {
        let ink = theme::hex(0x38A4FF);
        let glass = [at(-3.3, -3.6), at(3.3, -3.6), at(1.2, 0.0), at(3.3, 3.6), at(-3.3, 3.6), at(-1.2, 0.0)];
        fill_star(painter, middle, &glass, ink);
        painter.add(Shape::closed_line(glass.to_vec(), Stroke::new(1.0, ink)));
    } else {
        let blue = theme::hex(0x2D8CFF);
        let diamond = vec![at(0.0, -3.5), at(3.5, 0.0), at(0.0, 3.5), at(-3.5, 0.0)];
        painter.add(Shape::convex_polygon(diamond, if here { blue } else { Color32::TRANSPARENT }, Stroke::new(1.0, if here { blue } else { theme::two(0x6E7088, if animated { 0xCACACA } else { 0x7A7A7A }) })));
    }
    for (side, what, tip, to) in [(-1.0, "back", "Go to Previous Keyframe", before), (1.0, "on", "Go to Next Keyframe", after)].into_iter().filter(|_| animated && !few) {
        let at = Rect::from_center_size(middle + Vec2::new(side * 13.0, 0.0), Vec2::new(12.0, PROP()));
        if ui.interact(at, id.with(what), Sense::click()).on_hover_text(tip).clicked() {
            if let Some(k) = to {
                s.playing = None;
                s.scene.frame = l.start + k;
            }
        }
    }
    // A key is put only within the layer's own time; held and drawn down the
    // rows, every one passed goes the same way.
    // (On a phone all of the row's end touches it, but for the numbers, which are over this.)
    let keyed = if few { Rect::from_min_max(Pos2::new(cols.edge() - KEY_HERE, top), Pos2::new(cols.edge(), top + PROP())) } else { Rect::from_center_size(middle, Vec2::new(14.0, PROP())) };
    if gone_through {
        let mut keyed = ui.interact(keyed, id.with("key"), Sense::click());
        if !few {
            keyed = keyed.on_hover_text(if here { "Remove the keyframe here" } else { "Add a keyframe here" });
        }
        if taken(ui, &keyed) && t >= 0.0 && t < l.duration {
            let rows = rows_of(s);
            s.history.checkpoint(&s.scene);
            sweep_row(s, row, false, !here);
            s.keys.clear();
            if !few {
                s.timeline.drag = Some(Drag::PropSweep { watch: false, on: !here, rows });
            }
        }
    }
    // The values, scrubbed or typed.
    let mut x = if few { left + name_left } else { cols.values() };
    // Their line: on a phone the lower one.
    let line = if few { Rect::from_min_max(Pos2::new(x, top + NAME), Pos2::new(cols.edge() - 1.0, top + PROP() - 1.0)) } else { Rect::from_min_max(Pos2::new(x, top + 1.0), Pos2::new(cols.edge(), top + PROP() - 1.0)) };
    let mid = if few { line.center().y - 1.0 } else { mid };
    let painter = &if few { painter.with_clip_rect(painter.clip_rect().intersect(line)) } else { painter.clone() };
    if outline {
        painter.text(Pos2::new(x, mid), Align2::LEFT_CENTER, "Shape...", FontId::proportional(11.0), theme::hex(0x2D8CFF));
        return;
    }
    // Scale, and an extra Transform's Scale: what holds theirs together.
    let extra_of = |p: usize| l.extra_curve_ids.get(p.wrapping_sub(wavy_core::project::PROPERTY_COUNT)).map(Wtf8::to_string);
    let at_transform = axes
        .first()
        .and_then(|&p| extra_of(p))
        .filter(|id| axes.len() > 1 && id.ends_with("/ScaleX"))
        .and_then(|id| l.additional_transforms.iter().position(|a| id.starts_with(&format!("Xform/{}/", a.id))));
    let scale = (axes.first() == Some(&slot::SCALE_X) && axes.len() > 1) || at_transform.is_some();
    let mut values = values;
    if scale {
        let locked = at_transform.map_or(l.lock_scale, |k| l.additional_transforms[k].lock_scale);
        // (On a phone the numbers that go with the first, and are the same, are not written.)
        if few && locked && values.iter().all(|v| (v - values[0]).abs() < 5e-4) {
            values.truncate(1);
        }
        let c = Pos2::new(params::transform::link_at(x), mid);
        params::transform::link(painter, c, locked, true);
        if ui.interact(Rect::from_center_size(c, Vec2::splat(15.0)), id.with("scale lock"), Sense::click()).on_hover_text(if locked { "Unlock Dimensions" } else { "Lock Dimensions" }).clicked() {
            let first = axes.first().copied().unwrap_or(slot::SCALE_X);
            s.change(|scene| {
                let layer = Arc::make_mut(&mut scene.layers[i]);
                match at_transform {
                    Some(k) => layer.additional_transforms[k].lock_scale = !locked,
                    None => {
                        layer.lock_scale = !locked;
                        if !locked {
                            // The proportion as they stand now is held.
                            let t = frame - layer.start;
                            let (x, y) = (layer.p[slot::SCALE_X].keyed_at(t), layer.p[slot::SCALE_Y].keyed_at(t));
                            if x.abs() > 1e-9 && y.abs() > 1e-9 {
                                layer.scale_ratio = y / x;
                            } else if !layer.scale_ratio.is_finite() || layer.scale_ratio.abs() <= 1e-9 {
                                layer.scale_ratio = 1.0;
                            }
                        }
                    }
                }
                if !locked {
                    // The other axes keyed as the keyed one is.
                    let keyed = |p: usize| scene.layers[i].at(p).is_some_and(|c| !c.keys.is_empty());
                    let src = axes.iter().copied().find(|&p| keyed(p)).unwrap_or(first);
                    crate::graphedit::sync_paired(scene, i, src, false);
                }
            });
            s.status = format!("Lock Dimensions: {}", if locked { "off" } else { "on" });
        }
        x += params::transform::LINK();
    }
    // A colour's channels are its swatch.
    if axes.first().and_then(|&p| wavy_core::project::parts::of(&l, p)).is_some_and(|parts| parts.colour()) && values.len() == 4 {
        colour_value(ui, s, painter, row, &values, Pos2::new(x, mid), id, t);
        pick_whip(ui, s, painter, cols, row, Pos2::new(cols.switch(Switch::Tuck), mid), id, &l);
        return;
    }
    let property = |n: usize| axes.get(n).copied().unwrap_or(usize::MAX);
    let manners: Vec<Manner> = (0..values.len())
        .map(|n| match followed.get(n).and_then(|f| f.1) {
            // Written as the property it shows is.
            Some((li, q)) => Manner::of(&s.scene.layers[li], q, row),
            None => Manner::of(&l, property(n), row),
        })
        .collect();
    // Each as it is shown, with how many places and its unit -- once, after the last of those
    // that share it, but for degrees.
    let shown: Vec<f64> = values.iter().zip(&manners).map(|(&v, m)| v * m.share()).collect();
    let mut looks: Vec<(usize, String)> = (0..values.len()).map(|n| manners[n].places(property(n), shown[n])).collect();
    for n in 1..looks.len() {
        if looks[n - 1].1 == looks[n].1 && !manners[n].turned {
            looks[n - 1].1.clear();
        }
    }
    // The panels' own numbers.
    let numbers: Vec<params::Num> = (0..values.len())
        .map(|n| {
            let (p, manner) = (property(n), &manners[n]);
            let spec = if manner.turning {
                let spec = params::Num::new(-1e9, 1e9).angle();
                if few && values.len() > 1 {
                    spec.short()
                } else {
                    spec
                }
            } else {
                // A pixel a unit (a percent for percent values), finer for a mask's feather and
                // expansion and for loudness; a tenth of it with Shift.
                let speed = match &manner.own_way {
                    Some(w) => w.step,
                    None if manner.pixels => 0.25,
                    None if p == slot::AUDIO_LEVELS => 0.1,
                    None => 1.0,
                };
                let all = if p == slot::AUDIO_LEVELS { (-96.0, 24.0) } else { (-1e9, 1e9) };
                let (low, high) = manner.own_way.as_ref().and_then(|w| w.range).filter(|(low, high)| low <= high).map_or(all, |(low, high)| (low * manner.share(), high * manner.share()));
                let (places, unit) = &looks[n];
                let mut spec = params::Num::new(low, high).step(speed).decimals((*places).max(6)).shown(*places).suffix(unit);
                if p == slot::AUDIO_LEVELS {
                    spec = spec.prefix(if shown[n] >= 0.005 { "+" } else { "" });
                    spec.special = "-\u{221e} dB";
                }
                spec
            };
            let spec = spec.tip("").sideways();
            if l.at(p).is_some_and(|c| c.has_expression()) {
                spec.ink(rows::EXPRESSION)
            } else {
                spec
            }
        })
        .collect();
    // On a phone several of them are written as small as it takes to see every one, and the
    // one that is typed into has the line to itself.
    let salt_of = |n: usize| id.with((if manners[n].turning { "angle" } else { "value" }, n));
    let typed = (0..values.len()).find(|&n| params::number_typing(ui, salt_of(n)));
    let several = few && values.len() > 1;
    let alone = typed.filter(|_| several);
    // As wide as it is written, and on a phone no narrower than a finger finds.
    let least = |n: usize| if manners[n].turning { 20.0 } else if several { 24.0 } else { 28.0 };
    let wide = |n: usize| {
        let written = params::number_width(ui, shown[n], &numbers[n]);
        if few {
            (written + 4.0).max(least(n))
        } else {
            written
        }
    };
    // What is before it: a comma, or for angles, that carry an "x" of their own, a gap.
    let gap = |n: usize| match n {
        0 => 0.0,
        _ if manners[n].turning => params::transform::APART,
        _ => params::transform::COMMA(),
    };
    let widths: Vec<f32> = (0..values.len()).map(wide).collect();
    let size = if several && alone.is_none() {
        const LEAST: f32 = 0.56;
        ((line.right() - x) / (0..values.len()).map(|n| gap(n) + widths[n]).sum::<f32>().max(1.0)).clamp(LEAST, 1.0)
    } else {
        1.0
    };
    // Where each begins, commas between them.
    let mut starts = vec![x; values.len()];
    for n in (0..values.len()).filter(|_| alone.is_none()) {
        if n > 0 && !manners[n].turning {
            params::transform::comma(painter, x + if few { params::number_width(ui, shown[n - 1], &numbers[n - 1].size(size)) - widths[n - 1] * size } else { 0.0 }, mid, size, true);
        }
        x += gap(n) * size;
        starts[n] = x;
        x += widths[n] * size;
    }
    // The one typed into last: on a computer its field lies over what follows, and nothing moves.
    let mut order: Vec<usize> = (0..values.len()).filter(|&n| alone.is_none_or(|alone| alone == n)).collect();
    order.sort_by_key(|&n| typed == Some(n));
    for n in order {
        let spec = numbers[n].size(size);
        let typed = typed == Some(n);
        let width = match typed {
            false => widths[n] * size,
            true if few && !manners[n].turning => widths[n] * size + 24.0,
            true if few => widths[n] * size + 32.0,
            true if manners[n].turning => widths[n] + 36.0,
            true => widths[n].max(40.0) + 16.0,
        };
        let at = Rect::from_min_size(Pos2::new(starts[n], line.top()), Vec2::new(width, line.height()));
        if typed && !few && !theme::classic() {
            painter.rect(at.expand2(Vec2::new(3.0, 0.0)), 3.0, theme::hex(0x181818), Stroke::new(1.0, theme::hex(0x2D8CFF)), StrokeKind::Inside);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(salt_of(n)));
        child.set_clip_rect(painter.clip_rect());
        let mut v = shown[n];
        let edit = params::number_at(&mut child, at, salt_of(n), &mut v, &spec);
        params::apply(s, edit, |s| set_row_value(s, row, own, n, (values[n], v / manners[n].share()), t, !typed));
    }
    pick_whip(ui, s, painter, cols, row, Pos2::new(cols.switch(Switch::Tuck), mid), id, &l);
}

/// A keyed colour on its row: a swatch, its dialog the panels' own; a change is
/// a key on each of its channels, on every layer picked that has them.
#[allow(clippy::too_many_arguments)]
fn colour_value(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, row: &PropertyRow, values: &[f64], at: Pos2, id: egui::Id, t: f64) {
    let rect = Rect::from_min_size(Pos2::new(at.x + 1.0, at.y - 6.0), Vec2::new(30.0, 12.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(id.with("colour")));
    child.set_clip_rect(painter.clip_rect());
    let mut rgba = [0, 1, 2, 3].map(|k| values[k].clamp(0.0, 1.0) as f32);
    let was = rgba;
    let shown = crate::effects::colour_name(rgba);
    let edit = params::swatch_at(&mut child, rect, id, &mut rgba, &shown, params::SwatchFrame { edge: 0x50566A, lit: 0xD8DCE6, round: 2.0, width: 1.0 }, (&row.name, true)).0;
    params::apply(s, edit, |s| {
        for n in 0..4 {
            set_row_value(s, row, 0.0, n, (f64::from(was[n]), f64::from(rgba[n])), t, false);
        }
    });
}

/// The expression pick whip, in the column the layers' Tuck switch has, on the
/// row pointed at or one an expression drives: dragged onto another property,
/// this one follows it.
#[allow(clippy::too_many_arguments)]
fn pick_whip(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, cols: Cols, row: &PropertyRow, at: Pos2, id: egui::Id, l: &Layer) {
    if cols.few || l.locked || row.axes.is_empty() || !matches!(row.keys, Keys::Numbers | Keys::MaskSetting(..)) {
        return;
    }
    let driven = row.axes.iter().any(|&p| l.at(p).is_some_and(|c| c.has_expression()));
    let line = Rect::from_min_max(Pos2::new(cols.left, at.y - PROP() / 2.0), Pos2::new(cols.edge(), at.y + PROP() / 2.0));
    if !driven && !ui.rect_contains_pointer(line.intersect(painter.clip_rect())) {
        return;
    }
    let held = ui.interact(Rect::from_center_size(at, Vec2::splat(14.0)), id.with("whip"), Sense::click()).on_hover_text("Expression pick whip: drag onto another property and this one follows it");
    let ink = theme::hex(if held.hovered() { 0x2D8CFF } else { 0x8E8E9A });
    painter.circle_stroke(at, 4.5, Stroke::new(1.2, ink));
    painter.circle_filled(at, 1.6, ink);
    painter.line_segment([at + Vec2::new(3.2, 3.2), at + Vec2::new(6.0, 6.0)], Stroke::new(1.2, ink));
    if held.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        s.timeline.drag = Some(Drag::Link { row: row.clone(), from: at, into: None });
    }
}

/// The `n`th value of a property row, changed from `was` to `to`: set, and
/// among several layers picked theirs move with it -- the same property, by
/// the same amount when dragged, to the same number when typed.
fn set_row_value(s: &mut State, row: &PropertyRow, own: f64, n: usize, (was, to): (f64, f64), t: f64, dragged: bool) {
    let i = row.layer;
    let Some(&p) = made_curves(&mut s.scene, row, own).get(n) else { return };
    set_linked(s, i, p, to, t);
    for other in click_targets(s, i).into_iter().filter(|&o| o != i) {
        let Some(q) = same_property(&s.scene, i, p, other) else { continue };
        let their = s.scene.frame - s.scene.layers[other].start;
        let new = if dragged { Frames::new(&s.scene).value(other, q as i32, their) + (to - was) } else { to };
        set_linked(s, other, q, new, their);
    }
}

/// How a value of a property row is written.
struct Manner {
    /// An angle that turns.
    turning: bool,
    /// One of an Orientation, that is once around.
    turned: bool,
    percent: bool,
    /// A percentage that is written without places when it is whole: an opacity.
    opacity: bool,
    pixels: bool,
    /// An effect's setting, as Effect Setting writes it.
    own_way: Option<crate::effects::Written>,
}

impl Manner {
    /// That of property `p` of `l`, a value of `row`.
    fn of(l: &Layer, p: usize, row: &PropertyRow) -> Manner {
        let extra = l.extra_curve_ids.get(p.wrapping_sub(wavy_core::project::PROPERTY_COUNT)).map(Wtf8::to_string).unwrap_or_default();
        Manner {
            turning: crate::timelinerows::angle(l, p),
            turned: orientation::is_angle(l, p),
            percent: percent(l, p) || matches!(row.keys, Keys::MaskSetting(_, "opacity")),
            opacity: p == slot::OPACITY || matches!(row.keys, Keys::MaskSetting(_, "opacity")),
            pixels: extra.ends_with("/feather") || extra.ends_with("/expansion") || matches!(row.keys, Keys::MaskSetting(_, what) if what != "opacity"),
            own_way: crate::timelinerows::written_as(l, p),
        }
    }

    /// How much of what is written one of the value is.
    fn share(&self) -> f64 {
        if self.percent {
            100.0
        } else {
            1.0
        }
    }

    /// How many places `v`, of property `p`, is written to, and its unit.
    fn places(&self, p: usize, v: f64) -> (usize, String) {
        match &self.own_way {
            Some(w) => (w.decimals, params::unit(&w.unit).to_string()),
            None if p == slot::TIME_REMAP => (3, " s".into()),
            None if p == slot::AUDIO_LEVELS => (2, " dB".into()),
            None if self.opacity && whole(v) => (0, "%".into()),
            None if self.percent => (1, "%".into()),
            None if self.pixels => (2, " px".into()),
            None if self.turned => (1, "\u{b0}".into()),
            None => (1, String::new()),
        }
    }
}

/// Whether `v` is a whole number, as far as it is written.
fn whole(v: f64) -> bool {
    (v - v.round()).abs() < 0.05
}

/// A property set, the axes its scale lock holds kept in proportion --
/// through nought too: a scale dragged to its mirror image and back brings
/// the others with it (edit::locked_scale_step).
fn set_linked(s: &mut State, li: usize, p: usize, value: f64, t: f64) {
    let axes = crate::keyassist::locked_axes(&s.scene.layers[li], p);
    if axes.len() > 1 {
        let new = edit::locked_scale_step(Arc::make_mut(&mut s.scene.layers[li]), &axes, p, value, t);
        for (q, v) in new {
            edit::set_property(&mut s.scene, li, q, t, v);
        }
        return;
    }
    edit::set_property(&mut s.scene, li, p, t, value);
}

/// samePropertyOn: another layer's own copy of property `p` of layer `li`:
/// the transform and opacity on any layer, the rest on one of the same kind,
/// an added curve by its name.
fn same_property(scene: &Scene, li: usize, p: usize, other: usize) -> Option<usize> {
    let (from, to) = (&scene.layers[li], &scene.layers[other]);
    if to.is_structure() || to.locked {
        return None;
    }
    if p >= wavy_core::project::PROPERTY_COUNT {
        return to.find_extra(from.extra_curve_ids.get(p - wavy_core::project::PROPERTY_COUNT)?);
    }
    let group = crate::timelinerows::group_of(p);
    let transform = p == slot::OPACITY || [slot::POSITION_X, slot::SCALE_X, slot::ORIENTATION_X, slot::ROTATION, slot::ANCHOR_X].contains(&group);
    (transform || from.kind == to.kind).then_some(p)
}

/// A property row's keyframe icon set (`watch`) or its keyframe at the playhead
/// put (`on`) or taken: whether anything changed. The step is the caller's.
fn sweep_row(s: &mut State, row: &PropertyRow, watch: bool, on: bool) -> bool {
    let i = row.layer;
    let Some(l) = s.scene.layers.get(i).filter(|l| !l.locked).cloned() else { return false };
    let t = s.scene.frame - l.start;
    let outline = matches!(row.keys, Keys::ShapePath | Keys::MaskPath(_));
    let own = match row.keys {
        Keys::MaskSetting(m, what) => mask_own(&l, m, what),
        _ => 0.0,
    };
    let keys_of = |p: usize| l.at(p).map_or(&[][..], |c| c.keys.keys());
    let mut axes = row.axes.clone();
    // The axes a scale lock holds go with them.
    if let Some(&first) = row.axes.first().filter(|_| !outline) {
        axes.extend(crate::keyassist::locked_axes(&l, first).into_iter().filter(|p| !row.axes.contains(p)));
    }
    let state = if watch {
        axes.iter().any(|&p| !keys_of(p).is_empty())
    } else {
        !axes.is_empty() && axes.iter().all(|&p| keys_of(p).iter().any(|k| (k.frame - t).abs() < 0.001))
    };
    if state == on || (!watch && !(t >= 0.0 && t < l.duration)) {
        return false;
    }
    // Its own values: what an expression gives is not baked into the keys.
    let values: Vec<f64> = axes.iter().map(|&p| l.keyed_at(p, t)).collect();
    let values = if axes.is_empty() { unmade(s, row, own).into_iter().map(|f| f.0).collect() } else { values };
    if watch && !on {
        for &p in &axes {
            s.keys.retain(|&(li, pi, _)| li != i || pi != p);
        }
    }
    let scene = &mut s.scene;
    if outline && (watch || on) {
        let layer = Arc::make_mut(&mut scene.layers[i]);
        match (row.keys, watch, on) {
            (Keys::ShapePath, true, false) => wavy_render::unkey_shape_path(layer, t),
            (Keys::ShapePath, _, _) => wavy_render::key_shape_path(layer, t),
            (Keys::MaskPath(m), true, false) => maskshapes::unkey_path(layer, m, t),
            (Keys::MaskPath(m), _, _) => maskshapes::key_path(layer, m, t),
            _ => {}
        }
    } else {
        let mut made = made_curves(scene, row, own);
        made.extend(axes.iter().copied().filter(|p| !row.axes.contains(p)));
        for (p, &v) in made.into_iter().zip(&values) {
            if watch {
                edit::set_animated(scene, i, p, t, v, on);
            } else if scene.layers[i].at(p).is_some_and(|c| c.keys.keys().iter().any(|k| (k.frame - t).abs() < 0.001)) != on {
                edit::toggle_key(scene, i, p, t, v);
            }
        }
    }
    s.mark();
    true
}

/// How a keyframe is marked (Timeline::paint): the moves either side of it,
/// whether it holds, where it stands in its curve and its label.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct KeyLook {
    pub into: bool,
    pub out: bool,
    pub hold: bool,
    pub first: bool,
    pub last: bool,
    pub label: u8,
}

/// isSegmentGraphed: the move out of a key drawn by hand or eased, rather
/// than straight or held.
fn graphed(key: &wavy_core::keys::Key) -> bool {
    use wavy_core::keys::{ease_name, KIND_HOLD, KIND_LINEAR, KIND_NAMED};
    key.custom
        || match key.ease.kind {
            KIND_LINEAR | KIND_HOLD => false,
            KIND_NAMED => !ease_name(key.ease).is_empty(),
            _ => true,
        }
}

pub(crate) fn key_look(keys: &[wavy_core::keys::Key], k: usize) -> KeyLook {
    let holds = |k: usize| keys[k].ease.kind == wavy_core::keys::KIND_HOLD;
    let last = k + 1 == keys.len();
    KeyLook {
        into: k > 0 && graphed(&keys[k - 1]),
        out: !last && graphed(&keys[k]),
        hold: if last { k > 0 && holds(k - 1) } else { holds(k) },
        first: k == 0,
        last,
        label: keys[k].label,
    }
}

impl KeyLook {
    /// The marks of a property's axes at one frame as one: the moves of
    /// either, the first label, the later axis's place in its curve.
    fn with(self, other: KeyLook) -> KeyLook {
        KeyLook {
            into: self.into || other.into,
            out: self.out || other.out,
            hold: self.hold || other.hold,
            first: other.first,
            last: other.last,
            label: if self.label != 0 { self.label } else { other.label },
        }
    }
}

/// The frames of the keys on a property row, whether one of them is picked and
/// how each is marked. A locked layer's are not marked (picks()).
fn row_keys(s: &State, i: usize, axes: &[usize]) -> Vec<(f64, bool, KeyLook)> {
    let mut found: Vec<(f64, bool, KeyLook)> = Vec::new();
    if s.scene.layers[i].locked {
        return found;
    }
    for &p in axes {
        let Some(curve) = s.scene.layers[i].at(p) else { continue };
        let keys = curve.keys.keys();
        for (k, key) in keys.iter().enumerate() {
            let picked = s.keys.contains(&(i, p, k));
            let look = key_look(keys, k);
            match found.iter_mut().find(|f| (f.0 - key.frame).abs() < 1e-6) {
                Some(f) => {
                    f.1 |= picked;
                    f.2 = f.2.with(look);
                }
                None => found.push((key.frame, picked, look)),
            }
        }
    }
    found
}

/// The keys of a property row at `frame`, one for each axis that has one.
fn keys_at(s: &State, i: usize, axes: &[usize], frame: f64) -> Vec<(usize, usize, usize)> {
    axes.iter().filter_map(|&p| s.scene.layers[i].at(p).and_then(|c| c.keys.keys().iter().position(|k| (k.frame - frame).abs() < 1e-6)).map(|k| (i, p, k))).collect()
}

const SCROLL_BAR: f32 = 9.0;

/// Zoomed in, the time shown goes along with the playhead: a page on as it
/// plays past the end, and to it when a key, a step or a jump takes it out of
/// sight. Not while it is dragged, nor when only the view was moved.
fn follow_playhead(s: &mut State, visible: f64) {
    let frame = s.scene.frame;
    let was = s.timeline.followed.replace(frame);
    if was.is_none_or(|was| was == frame) || s.timeline.drag.is_some() || !s.viewer.shows.follow_playhead {
        return;
    }
    let first = s.timeline.first;
    if frame < first || frame > first + visible {
        // Playing, a page on with a little of what came before; else to its middle.
        s.timeline.first = frame - visible * if s.playing.is_some() { 0.05 } else { 0.5 };
    }
}

/// The bar under the rows: as long a handle as what is on screen is of the
/// whole Main, dragged to go along it.
fn scroll_in_time(ui: &mut egui::Ui, s: &mut State, bar: Rect, frames: f64, visible: f64) {
    let painter = ui.painter_at(bar);
    painter.rect_filled(bar, 0.0, theme::two(0x1E1E1E, 0x2E2E2E));
    let room = f64::from((bar.width() - 4.0).max(1.0));
    let held = ui.interact(bar, ui.scope_id().with("timeline scroll"), Sense::click_and_drag());
    let length = (visible / frames).min(1.0) * room;
    if held.dragged() {
        s.timeline.first += f64::from(held.drag_delta().x) / room * frames;
    } else if held.clicked() {
        if let Some(p) = held.interact_pointer_pos() {
            s.timeline.first = f64::from(p.x - bar.left() - 2.0) / room * frames - visible / 2.0;
        }
    }
    s.timeline.first = s.timeline.first.clamp(0.0, (frames - visible).max(0.0));
    let x = bar.left() + 2.0 + (s.timeline.first / frames * room) as f32;
    let handle = Rect::from_min_size(Pos2::new(x, bar.top() + 2.0), Vec2::new((length as f32).max(20.0), 5.0));
    let lit = if held.dragged() || held.hovered() { 0x4A4A4A } else { 0x383838 };
    painter.rect_filled(handle, 2.0, theme::two(lit, if lit == 0x383838 { 0x555555 } else { 0x6A6A6A }));
}

/// Classic's time navigator, over the ruler: a bar as long as what is shown is
/// of the Main, dragged to go along it, its gold ends dragged to show less or
/// more. `view` is the Main's frames, the pixels it has and how many of them a
/// frame has at the least.
fn navigator(ui: &mut egui::Ui, s: &mut State, rail: Rect, view: (f64, f32, f32)) {
    let (frames, span, fit) = view;
    if rail.width() < 60.0 {
        return;
    }
    let shown = f64::from(span / s.timeline.zoom.max(fit)).min(frames);
    let first = s.timeline.first.clamp(0.0, (frames - shown).max(0.0));
    let x_of = |f: f64| rail.left() + (f / frames) as f32 * rail.width();
    let (a, b) = (x_of(first), x_of(first + shown));
    // The closest look the wheel gives too.
    let least = f64::from(span / fit.max(30.0)).min(frames);
    let id = ui.scope_id().with("time navigator");
    let bar = ui.interact(Rect::from_min_max(Pos2::new(a, rail.top()), Pos2::new(b, rail.bottom())), id, Sense::drag());
    let mut to = None;
    if bar.dragged() {
        to = Some((first + f64::from(bar.drag_delta().x / rail.width()) * frames, shown));
    }
    let mut lit = [false; 2];
    for (k, x) in [a, b].into_iter().enumerate() {
        let r = ui.interact(Rect::from_center_size(Pos2::new(x, rail.center().y), Vec2::new(10.0, 14.0)), id.with(k), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text("Drag to show less or more of the time");
        lit[k] = r.hovered() || r.dragged();
        if let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            let f = f64::from((at.x - rail.left()) / rail.width()) * frames;
            to = Some(if k == 0 {
                let end = first + shown;
                let from = f.clamp(0.0, (end - least).max(0.0));
                (from, end - from)
            } else {
                (first, (f - first).clamp(least, (frames - first).max(least)))
            });
        }
    }
    if let Some((from, wide)) = to {
        s.timeline.zoom = (f64::from(span) / wide.max(1e-3)) as f32;
        s.timeline.first = from.clamp(0.0, (frames - wide).max(0.0));
    }
    let painter = ui.painter();
    let y = rail.center().y;
    painter.rect_filled(Rect::from_min_max(Pos2::new(rail.left(), y - 3.5), Pos2::new(rail.right(), y + 3.5)), 0.0, theme::two(0, 0x282828));
    painter.rect_filled(Rect::from_min_max(Pos2::new(a, y - 3.5), Pos2::new(b, y + 3.5)), 0.0, theme::two(0, if bar.hovered() || bar.dragged() { 0x858585 } else { 0x757575 }));
    for (x, lit) in [(a, lit[0]), (b, lit[1])] {
        painter.rect(Rect::from_center_size(Pos2::new(x, y), Vec2::new(5.0, 11.0)), 1.5, theme::two(0, if lit { 0xF4CB78 } else { 0xE2AD49 }), Stroke::new(1.0, theme::two(0, 0x5A421A)), StrokeKind::Middle);
    }
}

/// A frame as the ruler writes it.
fn ruler_time(f: i32, fps: i32) -> String {
    let (at, over) = (f / fps, f % fps);
    if !theme::classic() {
        return format!("{at}:{over:02}");
    }
    // "05s", "1:05s"; between seconds "05:12f", as After Effects has it.
    let whole = if at >= 60 { format!("{}:{:02}", at / 60, at % 60) } else { format!("{at:02}") };
    if over == 0 {
        format!("{whole}s")
    } else {
        format!("{whole}:{over:02}f")
    }
}

/// The Transform heading's Reset, where an effect's is: each value as a new
/// layer has it, a key at the playhead where it is animated.
fn transform_reset(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, left: f32, i: usize, top: f32) {
    if !theme::classic() && !small::now() {
        return;
    }
    let at = Rect::from_min_size(Pos2::new(left, top + 1.0), Vec2::new(34.0, HEAD() - 2.0));
    let r = ui.interact(at, ui.scope_id().with(("transform reset", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    painter.text(at.left_center() + Vec2::new(small::pick(2.0, 0.0), 0.0), Align2::LEFT_CENTER, "Reset", FontId::proportional(11.0), theme::two(0x4CA3FF, if r.hovered() { 0xF0C267 } else { 0xE2AD49 }));
    if r.on_hover_text("Reset the Transform to a new layer's (a key at the playhead where it is animated)").clicked() {
        ask_reset_transform(s, i);
    }
}

fn ask_reset_transform(s: &mut State, i: usize) {
    if s.scene.layers[i].locked {
        s.status = locked_words(&s.scene.layers[i]);
    } else {
        reset_transform(s, i);
    }
}

/// Layer `i`'s Transform as a new layer of its kind has it, in one step.
fn reset_transform(s: &mut State, i: usize) {
    let mut blank = Scene { width: s.scene.width, height: s.scene.height, ..Scene::default() };
    edit::add_layer(&mut blank, &s.scene.layers[i].kind.to_str(), &Wtf8::new());
    let Some(new) = blank.layers.first().cloned() else { return };
    let l = &s.scene.layers[i];
    let t = s.scene.frame - l.start;
    // A camera stands as far back as its own lens asks for.
    let back = if l.kind == "camera" { -l.p[slot::CAMERA_ZOOM].keyed_at(t) } else { new.p[slot::POSITION_Z].base };
    s.change(|scene| {
        // A locked scale starts over from as wide as high.
        Arc::make_mut(&mut scene.layers[i]).scale_ratio = 1.0;
        for p in PLACING.into_iter().chain([slot::OPACITY]) {
            edit::set_property(scene, i, p, t, if p == slot::POSITION_Z { back } else { new.p[p].base });
        }
    });
    s.status = "Transform reset".into();
}

/// How much the wheel zooms: a fifth a notch, as the Qt Timeline's 1.2; `pinch`
/// is what egui made of Ctrl and the wheel.
fn wheel_factor(delta: f32, pinch: f32) -> f64 {
    let points = if pinch != 1.0 { 200.0 * f64::from(pinch).ln() } else { f64::from(delta) };
    1.2f64.powf((points / 40.0).clamp(-4.0, 4.0))
}

/// The wheel over the Graph Editor: Shift pans in time; plain zooms time about
/// the pointer; Ctrl zooms the values, Ctrl+Alt both.
fn graph_wheel(ui: &mut egui::Ui, s: &mut State, plot: Rect) {
    let (wheel, pinch, modifiers, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers, i.pointer.hover_pos()));
    let Some(at) = pointer else { return };
    let delta = if wheel.y != 0.0 { wheel.y } else { wheel.x };
    if modifiers.shift && delta != 0.0 {
        // Qt pans 120 a notch.
        s.timeline.graph_pan.x += delta * 3.0;
        crate::graph::clamp(s, crate::graph::frame_area(plot));
        return;
    }
    let factor = wheel_factor(delta, pinch);
    if factor == 1.0 {
        return;
    }
    if modifiers.command {
        if modifiers.alt {
            crate::graph::zoom_time(s, plot, at.x, factor);
        }
        crate::graph::zoom_values(s, plot, at.y, factor);
    } else {
        crate::graph::zoom_time(s, plot, at.x, factor);
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    let (full, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let few = small::now();
    let high = title_high(s);
    if few && full.height() < high + RULER() + 4.0 {
        // (The line over it is pulled down: there is hardly any of it.)
        return title(ui, s, Rect::from_min_size(full.min, Vec2::new(full.width(), high)));
    }
    if !few && (full.width() < 300.0 || full.height() < high + RULER() + 4.0) {
        // Too small a place: its title alone, to take it elsewhere by.
        let strip = Rect::from_min_size(full.min, Vec2::new(full.width(), TABS));
        ui.set_clip_rect(full.intersect(ui.clip_rect()));
        if theme::classic() {
            classic_tabs(ui, s, strip);
        } else {
            ui.painter().text(Pos2::new(full.left() + 10.0, strip.center().y), Align2::LEFT_CENTER, "\u{1F3AC} Timeline", theme::bold(10.0), theme::hex(0xA0A5B5));
            let grip = ui.interact(strip, ui.scope_id().with("timeline grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
            crate::carry::start(s, Tab::Timeline, &grip);
        }
        return;
    }
    title(ui, s, Rect::from_min_size(full.min, Vec2::new(full.width(), high)));
    // The scroll bar in time, along the bottom.
    let bar = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - SCROLL_BAR), full.max);
    let rect = Rect::from_min_max(Pos2::new(full.left(), full.top() + high), Pos2::new(full.right(), bar.top()));
    let response = ui.interact(rect, ui.scope_id().with("timeline body"), Sense::click_and_drag());
    // The label column: its divider dragged, never narrower than its columns
    // nor leaving the bars under 180 pixels.
    let widths = s.timeline.widths;
    let narrowest = widths.narrowest();
    let wide = s.timeline.label_width.map_or_else(|| (rect.width() * 0.55).clamp(430.0, 546.0), |w| w.clamp(narrowest, (rect.width() - 180.0).max(narrowest))).min(rect.width() - 60.0);
    let cols = if few {
        let most = (rect.width() - 110.0).max(NARROW);
        let wide = s.timeline.names_width.unwrap_or_else(|| (rect.width() * 0.38).clamp(120.0, 150.0)).clamp(NARROW, most);
        if s.timeline.graph { Cols::names(rect.left(), wide) } else { Cols::marks(rect.left(), wide) }
    } else {
        Cols::new(rect.left(), wide, widths)
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::hex(0x1E1E1E));
    let frames = f64::from(s.scene.frames.max(1));
    let time = Rect::from_min_max(Pos2::new(cols.edge(), rect.top()), rect.max);
    painter.rect_filled(time, 0.0, theme::two(0x33353B, 0x2B2B2B));
    let span = (time.width() - AROUND()).max(1.0);
    // Zoom: pixels a frame, the Main fitted when not zoomed in.
    // Dragging the Main's end holds the view still under the pointer.
    let fit_frames = match s.timeline.drag {
        Some(Drag::Ruler { grip: Grip::End { frames: was }, .. }) => f64::from(was.max(1)),
        _ => frames,
    };
    let fit = span / fit_frames as f32;
    if theme::classic() && !s.timeline.graph && !few {
        // Over the time, and never on the controls beside it.
        let from = (time.left() + LEAD()).max(full.left() + 556.0);
        let y = full.top() + TABS + CONTROLS / 2.0;
        navigator(ui, s, Rect::from_min_max(Pos2::new(from, y - 6.0), Pos2::new(time.right() - 14.0, y + 6.0)), (frames, span, fit));
    }
    let per_frame = if s.timeline.zoom > fit { s.timeline.zoom } else { fit };
    if per_frame <= fit {
        s.timeline.first = 0.0;
    }
    let visible_frames = f64::from(span / per_frame);
    follow_playhead(s, visible_frames);
    s.timeline.first = s.timeline.first.clamp(0.0, (frames - visible_frames).max(0.0));
    scroll_in_time(ui, s, bar, frames, visible_frames);
    let first = s.timeline.first;
    // The Graph Editor lays frames out by its own zoom and pan.
    let graph_plot = crate::graph::plot(time, time.top() + RULER(), rect.bottom());
    s.timeline.time_span = Some((span, fit));
    s.timeline.graph_plot = Some(graph_plot);
    let two = crate::touch::two_fingers(ui, rect);
    if let (Some(two), true) = (&two, s.timeline.graph) {
        crate::graph::held_by_two(s, graph_plot, two);
    } else if s.timeline.graph && response.hovered() {
        graph_wheel(ui, s, graph_plot);
    }
    let (origin, start_frame, per) = if s.timeline.graph {
        let area = crate::graph::frame_area(graph_plot);
        crate::graph::clamp(s, area);
        crate::graph::across(s, area)
    } else {
        (time.left() + LEAD(), first, per_frame)
    };
    let x_of = |f: f64| origin + ((f - start_frame) as f32) * per;
    let frame_of = |x: f32| start_frame + f64::from((x - origin) / per);
    let frame_at = |x: f32| frame_of(x).round().clamp(0.0, frames - 1.0);
    s.timeline.time_map = Some((Rect::from_min_max(time.min, rect.max), origin, start_frame, per));

    // What one finger pushes goes on for a while after it is let go.
    if few {
        let (pressed, dt) = ui.input(|i| (i.pointer.any_down(), i.stable_dt.min(0.05)));
        if pressed || s.timeline.glides.length() < 12.0 {
            s.timeline.glides = Vec2::ZERO;
        } else {
            let by = s.timeline.glides * dt;
            s.timeline.glides *= (-4.0 * dt).exp();
            s.timeline.scroll -= by.y;
            if !s.timeline.graph {
                s.timeline.first -= f64::from(by.x / per_frame);
            }
            ui.ctx().request_repaint();
        }
    }
    // Two fingers on the bars keep hold of the time and the rows they are on. The wheel over
    // them: Ctrl or Alt zooms (from the Main's start), Shift scrolls in time, plain scrolls
    // the rows.
    if let (Some(two), false) = (two, s.timeline.graph) {
        let at = two.center_pos.x.max(origin);
        let held = frame_of(at - two.translation_delta.x);
        let per = (per_frame * two.zoom_delta).clamp(fit, fit.max(30.0));
        s.timeline.zoom = per;
        s.timeline.first = held - f64::from((at - origin) / per);
        s.timeline.scroll -= two.translation_delta.y;
    } else if !s.timeline.graph && response.hovered() {
        let (wheel, pinch, modifiers) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        let delta = if wheel.y != 0.0 { wheel.y } else { wheel.x };
        let factor = wheel_factor(if modifiers.alt { delta } else { 0.0 }, pinch);
        if factor != 1.0 {
            s.timeline.zoom = (per_frame * factor as f32).clamp(fit, fit.max(30.0));
            s.timeline.first = 0.0;
        } else if modifiers.shift && delta != 0.0 {
            s.timeline.first -= f64::from(delta / per_frame);
        } else if wheel.x.abs() > wheel.y.abs() {
            s.timeline.first -= f64::from(wheel.x / per_frame);
        } else {
            s.timeline.scroll -= wheel.y;
        }
    }

    // The rows, and where each is.
    let ruler = Rect::from_min_max(time.min, Pos2::new(time.right(), time.top() + RULER()));
    let rows_rect = Rect::from_min_max(Pos2::new(rect.left(), ruler.bottom()), rect.max);
    // A sweep down the rows keeps them as they were at the press.
    let rows = match &s.timeline.drag {
        Some(Drag::PropSweep { rows, .. }) => rows.clone(),
        _ => rows_of(s),
    };
    let (tops, total) = tops_of(&rows);
    // What is wrong with the expressions shown, for their rows' next frame.
    crate::exprfield::refresh_wrong(s, &rows);
    s.timeline.scroll = s.timeline.scroll.clamp(0.0, (total - rows_rect.height() + ROW()).max(0.0));
    let scrolled = s.timeline.scroll;
    let top_of = |r: usize| rows_rect.top() + tops.get(r).copied().unwrap_or(total) - scrolled;
    // The columns' side; all of the row while every column shows.
    let label_rect = if cols.w > cols.shown { Rect::from_min_max(rows_rect.min, Pos2::new(cols.edge(), rows_rect.bottom())) } else { rows_rect };
    let row_painter = painter.with_clip_rect(label_rect);
    let track = time.intersect(rows_rect);
    let track_painter = painter.with_clip_rect(track);
    let divider = Stroke::new(1.0, theme::two(0x222429, 0x232323));
    let rule = Stroke::new(1.0, theme::two(0x141416, 0x292929));
    // What comes down the tracks from the ruler, under the keys.
    let under = (!s.timeline.graph).then(|| markers::Under::new(&s.scene, time, &x_of));
    if let Some(under) = &under {
        under.paint(&track_painter, rows_rect.top() + total - scrolled, rows_rect.bottom());
    }
    // The empty rows under the last.
    let mut y = rows_rect.top() + total - scrolled;
    while y < rows_rect.bottom() {
        y += ROW();
        track_painter.line_segment([Pos2::new(time.left(), y - 0.5), Pos2::new(time.right(), y - 0.5)], divider);
        row_painter.line_segment([Pos2::new(rect.left(), y - 0.5), Pos2::new(cols.edge(), y - 0.5)], rule);
    }
    // With rows picked on the layers picked, they alone are lit (isRowSelected).
    let targets = s.targets();
    let rows_picked = s.timeline.picks.iter().any(|p| targets.iter().any(|&t| s.scene.layers.get(t).is_some_and(|l| l.id == p.layer)));
    if few {
        small::pushes_are_mine();
    }
    // What a finger is on, and what is on the bars there (finger.rs).
    let under_finger = ui.input(|i| i.pointer.interact_pos()).filter(|_| response.is_pointer_button_down_on() && s.timeline.drag.is_none());
    let mut tags: Vec<finger::Tag> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let top = top_of(r);
        let h = height(row);
        if top + h < rows_rect.top() {
            continue;
        }
        if top > rows_rect.bottom() {
            break;
        }
        let i = layer_of(row);
        if i >= s.scene.layers.len() {
            continue;
        }
        let picked = s.picked.contains(&i) || s.chosen == Some(i);
        let sel = rows_picked && s.timeline.picks.contains(&crate::rowpicks::of(s, row));
        let mid = top + h / 2.0;
        // The cells and their widgets, clipped to the rows.
        let mut area = ui.new_child(egui::UiBuilder::new().max_rect(rows_rect).id_salt(("timeline row", r)));
        // (On a phone what is done with all of a group is at the other end of its row, where
        // there is no bar and no key; beside the graph it is in the heading's menu alone.)
        let far = few && !s.timeline.graph;
        area.set_clip_rect(if matches!(row, Row::Expression(_)) || far && matches!(row, Row::Group(..)) { rows_rect } else { label_rect });
        if sel && !matches!(row, Row::Layer(_)) {
            let label = Rect::from_min_max(Pos2::new(rect.left(), top), Pos2::new(cols.edge(), top + h));
            row_painter.rect_filled(label, 0.0, theme::two(0x253548, 0x4E4E4E));
            if !theme::classic() {
                row_painter.rect_filled(Rect::from_min_size(label.min, Vec2::new(3.0, h)), 0.0, theme::hex(0x2D8CFF));
            }
        }
        // (On a phone names are read there: what runs down from the ruler is under them.)
        if let Some(under) = under.as_ref().filter(|_| cols.marks) {
            under.paint(&track_painter, top, top + h);
        }
        match row {
            Row::Layer(_) => {
                if picked {
                    track_painter.rect_filled(Rect::from_min_size(Pos2::new(time.left(), top), Vec2::new(time.width(), h)), 0.0, theme::two(0x2A374A, 0x424242));
                }
                layer_cells(&mut area, s, &row_painter, cols, i, top, if rows_picked { sel } else { picked });
                let Some(l) = s.scene.layers.get(i).cloned() else { continue };
                let colour = identity(&l);
                let a = x_of(l.start);
                let b = x_of(l.start + l.duration).max(a + 4.0);
                let bar = Rect::from_min_max(Pos2::new(a, top + 2.0), Pos2::new(b, top + ROW() - 2.0));
                let tag = cols.marks.then(|| finger::Tag::of(s, &track_painter, i, bar, time));
                let over = tag.as_ref().is_some_and(|t| !t.inside);
                if l.is_structure() {
                    let band = Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), if picked { 140 } else { 80 });
                    track_painter.rect_filled(bar.shrink2(Vec2::new(0.0, 5.0)), 0.0, band);
                    let pen = Stroke::new(1.6, if picked { Color32::WHITE } else { colour });
                    let arm = 6.0f32.min(bar.width() / 2.0);
                    let (hi, lo) = (top + 4.0, top + ROW() - 4.0);
                    for (x, d) in [(a, arm), (b, -arm)] {
                        track_painter.add(Shape::line(vec![Pos2::new(x + d, hi), Pos2::new(x, hi), Pos2::new(x, lo), Pos2::new(x + d, lo)], pen));
                    }
                } else if let Some((from, to)) = footage_span(&s.scene, i).filter(|_| !l.is_structure()) {
                    draw_ghost(&track_painter, &l, identity(&l), (from, to), top, &x_of);
                }
                if !l.is_structure() && bar.right() >= time.left() && bar.left() <= time.right() {
                    if let Some(tag) = tag.as_ref().filter(|_| over) {
                        tag.field(&track_painter, colour, picked, l.locked);
                    } else if theme::classic() {
                        // One flat colour, lighter while picked, the layer's
                        // name on it in dark letters.
                        let calm = mix(Color32::BLACK, colour, 0.93);
                        let (fill, edge) = if picked { (mix(calm, Color32::WHITE, 0.24), Color32::from_white_alpha(140)) } else { (calm, Color32::from_black_alpha(130)) };
                        track_painter.rect(bar, 0.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
                        let shown = bar.intersect(Rect::from_x_y_ranges(time.left()..=time.right(), bar.y_range())).shrink2(Vec2::new(6.0, 0.0));
                        if shown.width() > 16.0 && !cols.marks {
                            elided(&track_painter, shown, &l.name.to_string(), FontId::proportional(11.0), theme::two(0, 0x1B1B1B));
                        }
                    } else {
                    let base = theme::hex(0x282A32);
                    let (up, down) = if picked { (1.0, 0.80) } else { (0.92, 0.72) };
                    let mut mesh = egui::Mesh::default();
                    for (at, c) in [(bar.left_top(), mix(base, colour, up)), (bar.right_top(), mix(base, colour, up)), (bar.right_bottom(), mix(base, colour, down)), (bar.left_bottom(), mix(base, colour, down))] {
                        mesh.colored_vertex(at, c);
                    }
                    mesh.add_triangle(0, 1, 2);
                    mesh.add_triangle(0, 2, 3);
                    track_painter.add(Shape::mesh(mesh));
                    let pen = if picked { Stroke::new(1.2, Color32::WHITE) } else { Stroke::new(1.0, mix(base, colour, 0.95)) };
                    track_painter.rect_stroke(bar, 0.0, pen, StrokeKind::Inside);
                    // A text layer's words in its bar.
                    if l.kind == "text" && !cols.marks {
                        let bright = 0.299 * f32::from(colour.r()) + 0.587 * f32::from(colour.g()) + 0.114 * f32::from(colour.b()) > 140.0;
                        let ink = match (bright, picked) {
                            (true, true) => Color32::BLACK,
                            (true, false) => theme::hex(0x1A1A1E),
                            (false, true) => Color32::WHITE,
                            (false, false) => theme::hex(0xE2E2E2),
                        };
                        let room = bar.shrink2(Vec2::new(7.0, 0.0));
                        if room.width() > 16.0 {
                            elided(&track_painter, room, &l.name.to_string(), FontId::proportional(11.0), ink);
                        }
                    }
                    }
                    // Its sound, as loud as it is along the bar, and faint
                    // along the footage beyond it.
                    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
                    if (l.kind == "audio" || l.kind == "video") && !l.path.is_empty() && !over {
                        if let Some(peaks) = s.media.peaks(ui.ctx(), &l.path.to_string()) {
                            let fps = f64::from(s.scene.fps.max(1));
                            let per_pixel = 1.0 / f64::from(per_frame);
                            let draw = |left: f32, right: f32, mid: f32, half: f32, ghost: bool| {
                                let (loud, body) = if ghost { (35, 60) } else if picked { (120, 200) } else { (60, 150) };
                                let mut x = left.max(time.left()).floor();
                                while x < right.min(rows_rect.right()) {
                                    let t0 = (frame_of(x) - l.start) / fps + l.source_offset_ms / 1000.0;
                                    let t1 = t0 + per_pixel / fps;
                                    let (peak, rms) = peaks.range(t0, t1.max(t0 + 1e-4));
                                    if peak > 0.0 {
                                        let h = (peak as f32 * half).max(0.5);
                                        track_painter.line_segment([Pos2::new(x + 0.5, mid - h), Pos2::new(x + 0.5, mid + h)], Stroke::new(1.0, Color32::from_white_alpha(loud)));
                                        let r = rms as f32 * half;
                                        if r >= 0.5 {
                                            track_painter.line_segment([Pos2::new(x + 0.5, mid - r), Pos2::new(x + 0.5, mid + r)], Stroke::new(1.0, Color32::from_white_alpha(body)));
                                        }
                                    }
                                    x += 1.0;
                                }
                            };
                            draw(bar.left() + 2.0, bar.right() - 2.0, bar.center().y, bar.height() / 2.0 - 2.5, false);
                            if let Some((from, to)) = footage_span(&s.scene, i) {
                                let (mid, half) = (top + 4.5 + (ROW() - 9.0) / 2.0, (ROW() - 9.0) / 2.0);
                                if from < l.start - 0.01 {
                                    draw(x_of(from), x_of(l.start), mid, half, true);
                                }
                                if to > l.start + l.duration + 0.01 {
                                    draw(x_of(l.start + l.duration), x_of(to), mid, half, true);
                                }
                            }
                        }
                    }
                }
                if !l.is_structure() {
                    draw_layer_markers(&track_painter, s, &l, bar, &x_of, picked, tag.as_ref().map(finger::Tag::whole));
                }
                if let Some(tag) = tag {
                    let held = under_finger.filter(|at| rows_rect.contains(*at)).and_then(|at| tag.part(at));
                    tag.paint(s, &track_painter, picked, held);
                    tags.push(tag);
                }
            }
            Row::Group(_, section, key) => {
                // A heading of the picked layer lights with it.
                let across = Rect::from_min_size(Pos2::new(time.left(), top), Vec2::new(time.width(), h));
                if theme::classic() {
                    track_painter.rect_filled(across, 0.0, Color32::from_white_alpha(9));
                } else if picked {
                    track_painter.rect_filled(across, 0.0, theme::hex(0x2A374A));
                }
                section_heading(&row_painter, s, &s.scene.layers[i], *section, key, cols.under(), mid, top, h);
                // What else is on it: its eye, on a phone where a property's key is, and what
                // is done with all of it.
                let end = if *section == 4 { 85.0 } else { 42.0 };
                let places = Places { eye: if few { cols.edge() - KEY_HERE / 2.0 } else { cols.left + 8.0 }, under: cols.under(), values: if few { time.right() - end } else { cols.values() } };
                let across = if far { painter.with_clip_rect(rows_rect) } else { row_painter.clone() };
                if *section == 1 && !matches!(s.scene.layers[i].kind.as_bytes(), b"camera" | b"light") {
                    transform_reset(&mut area, s, &across, places.values, i, top);
                }
                if *section == 4 || *section == 18 {
                    crate::shapemods::heading_cells(&mut area, s, &across, places, i, *section, key, top, h);
                }
                if *section == 19 {
                    crate::effectsetting::timeline_cells(&mut area, s, &across, places, i, &key.to_string(), top, h);
                }
                if *section == 13 {
                    if let Ok(m) = key.to_string().parse() {
                        mask_heading(&mut area, s, &row_painter, cols, i, m, top, far.then_some((&across, time.right() - 12.5)));
                    }
                }
            }
            Row::Property(row) => {
                property_cells(&mut area, s, &row_painter, cols, row, top);
                if let Some(under) = under.as_ref().filter(|_| !cols.marks) {
                    under.paint(&track_painter, top, top + h);
                }
                let start = s.scene.layers[i].start;
                for (frame, chosen, look) in row_keys(s, i, &row.axes) {
                    key_mark(&track_painter, Pos2::new(x_of(start + frame), mid), chosen, look);
                }
            }
            Row::Expression(e) => {
                guides(&row_painter, cols.under(), top, h, e.guides);
                if let Some(from) = crate::exprfield::cells(&mut area, s, &row_painter, (cols.under(), cols.values(), few.then_some((cols.left + cols.mark(), cols.mark()))), e, top) {
                    let row = PropertyRow { layer: e.layer, name: e.name.clone(), axes: e.axes.clone(), name_left: e.name_left, guides: e.guides, keys: Keys::Numbers };
                    s.timeline.drag = Some(Drag::Link { row, from, into: Some(e.clone()) });
                }
                if !s.timeline.graph {
                    let across = Rect::from_min_max(Pos2::new(time.left() + 3.0, top + 2.0), Pos2::new(time.right() - 3.0, top + h - 1.0));
                    crate::exprfield::field(&mut area, s, across, e);
                }
            }
        }
        if let Some(under) = under.as_ref().filter(|_| !cols.marks && !matches!(row, Row::Property(_) | Row::Expression(_))) {
            under.paint(&track_painter, top, top + h);
        }
        track_painter.line_segment([Pos2::new(time.left(), top + h - 0.5), Pos2::new(time.right(), top + h - 0.5)], divider);
        row_painter.line_segment([Pos2::new(rect.left(), top + h - 0.5), Pos2::new(cols.edge(), top + h - 0.5)], rule);
    }
    painter.line_segment([Pos2::new(time.left(), rect.top()), Pos2::new(time.left(), rect.bottom())], Stroke::new(1.0, theme::two(0x202227, 0x232323)));

    // The ruler, over the rows.
    painter.rect_filled(ruler, 0.0, theme::two(0x282A30, 0x424242));
    column_header(&painter.with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(label_rect.right(), rect.bottom()))), s, cols, rect.top());
    let ruler_painter = painter.with_clip_rect(ruler);
    let fps = s.scene.fps.max(1);
    let graph = s.timeline.graph;
    let target = 60.0 / per_frame;
    let interval = if graph {
        (80.0 / per.abs().max(0.0001)).ceil().max(1.0) as i32
    } else {
        [1, 2, 5, 10, 15, fps, fps * 2, fps * 5, fps * 10, fps * 30, fps * 60, fps * 300, fps * 600].into_iter().find(|&c| c as f32 >= target).unwrap_or(fps * 600).max(1)
    };
    let end = x_of(frames);
    let mut f = if graph { 0 } else { (first as i32 / interval) * interval };
    while f < s.scene.frames {
        let x = x_of(f64::from(f));
        if graph && (x < graph_plot.left() || x > graph_plot.right()) {
            f += interval;
            continue;
        }
        let sub = if interval >= 10 { interval / 5 } else if interval >= 4 { interval / 2 } else { 1 }.max(1);
        if !graph && interval >= 2 {
            let mut m = f + sub;
            while m < f + interval && m < s.scene.frames {
                let mx = x_of(f64::from(m));
                if mx > end - 5.0 {
                    break;
                }
                ruler_painter.line_segment([Pos2::new(mx, ruler.bottom() - 4.0), Pos2::new(mx, ruler.bottom())], Stroke::new(1.0, theme::two(0x404040, 0x7A7A7A)));
                m += sub;
            }
        }
        if x <= end - 55.0 {
            ruler_painter.line_segment([Pos2::new(x, ruler.bottom() - 9.0), Pos2::new(x, ruler.bottom())], Stroke::new(1.0, theme::two(0x666666, 0xA8A8A8)));
            let time = ruler_painter.layout_no_wrap(ruler_time(f, fps), FontId::proportional(theme::pick(10.0, 11.0)), theme::two(0x9E9E9E, 0xE4E4E4));
            let at = Rect::from_min_size(Pos2::new(x + 3.0, ruler.bottom() - 5.0 - time.size().y), time.size());
            // (On a phone markers stand close by each other: no time half under one.)
            if graph || !few || !s.scene.markers.iter().any(|m| !m.beat && (at.left() - 5.0..at.right() + 5.0).contains(&x_of(m.frame))) {
                ruler_painter.galley(at.min, time, Color32::WHITE);
            }
        }
        f += interval;
    }
    let mut end_time = f32::INFINITY;
    if !graph || end <= graph_plot.right() + 0.01 {
        let written = ruler_painter.text(Pos2::new(end - 6.0, ruler.top() + 8.0), Align2::RIGHT_CENTER, ruler_time(s.scene.frames, fps), FontId::proportional(theme::pick(10.0, 11.0)), theme::two(0x808090, 0xA2A2A2));
        end_time = written.left();
        painter.with_clip_rect(time).line_segment([Pos2::new(end, rect.top() + 18.0), Pos2::new(end, rect.bottom())], Stroke::new(1.0, theme::two(0x444444, 0x3A3A3A)));
    }
    // The Main's end, a handle in the ruler; the Play Range's bar.
    if !s.timeline.graph {
        let lit = s.timeline.end_hover || matches!(s.timeline.drag, Some(Drag::Ruler { grip: Grip::End { .. }, .. }));
        let colour = theme::hex(if lit { 0x2D8CFF } else { 0x5A606E });
        ruler_painter.rect_filled(Rect::from_min_max(Pos2::new(end - 3.0, ruler.top() + 8.0), Pos2::new(end, ruler.bottom() - 1.0)), 0.0, colour);
        markers::paint_play_range(&painter, &s.scene, ruler, time, &x_of);
    }
    // The frames drawn ahead and kept: a green line along the ruler's foot,
    // as After Effects marks its RAM preview.
    for (a, b) in s.prerender.kept_runs() {
        let (xa, xb) = (x_of(f64::from(a)).max(time.left()), x_of(f64::from(b) + 1.0).min(time.right()));
        if xb > xa {
            ruler_painter.rect_filled(Rect::from_min_max(Pos2::new(xa, ruler.bottom() - 2.5), Pos2::new(xb, ruler.bottom() - 0.5)), 0.0, theme::two(0x388E3C, 0x57B14B));
        }
    }
    if !s.timeline.graph {
        markers::paint_markers(&painter, &s.scene, ruler, time, end_time, &x_of);
    }
    if !graph {
        painter.line_segment([Pos2::new(time.left(), ruler.bottom() - 0.5), Pos2::new(time.right(), ruler.bottom() - 0.5)], Stroke::new(1.0, theme::two(0x292B31, 0x232323)));
    }

    // The Graph Editor, over the bars.
    let graph_area = Rect::from_min_max(Pos2::new(time.left() + 1.0, rows_rect.top()), rect.max);
    let mut graph_map = None;
    if s.timeline.graph {
        let graph_painter = painter.with_clip_rect(graph_area);
        graph_painter.rect_filled(graph_area, 0.0, theme::hex(0x1C1E24));
        match crate::graph::shown(s) {
            Some((li, p)) => graph_map = Some((li, p, crate::graph::draw(&graph_painter, time, graph_plot, s, li, p, &x_of, per))),
            None => {
                graph_painter.text(graph_area.center(), Align2::CENTER_CENTER, "Pick an animated property's row to see its graph.", FontId::proportional(12.0), theme::QUIET());
            }
        }
    }

    // The playhead: a shield in the ruler, a needle down the rows.
    let c = x_of(s.scene.frame);
    if c >= time.left() {
        let top = rect.top();
        if theme::classic() {
            painter.line_segment([Pos2::new(c, top + 16.0), Pos2::new(c, rect.bottom())], Stroke::new(1.0, theme::two(0, 0xE0392D)));
            let head = [(-5.5, 3.0), (5.5, 3.0), (5.5, 10.5), (0.0, 16.0), (-5.5, 10.5)].map(|(x, y)| Pos2::new(c + x, top + y)).to_vec();
            painter.add(Shape::convex_polygon(head, theme::two(0, 0xE2AD49), Stroke::new(1.0, theme::two(0, 0x5A421A))));
            for x in [-2.0, 0.0, 2.0] {
                painter.line_segment([Pos2::new(c + x, top + 5.5), Pos2::new(c + x, top + 9.5)], Stroke::new(1.0, theme::two(0, 0x7A5A1E)));
            }
        } else {
        painter.line_segment([Pos2::new(c, top + 21.0), Pos2::new(c, rect.bottom())], Stroke::new(1.0, theme::hex(0x2175EB)));
        painter.add(Shape::convex_polygon(
            vec![Pos2::new(c - 6.0, top + 2.0), Pos2::new(c + 6.0, top + 2.0), Pos2::new(c + 6.0, top + 13.0), Pos2::new(c, top + 21.0), Pos2::new(c - 6.0, top + 13.0)],
            theme::hex(0x2175EB),
            Stroke::new(1.0, theme::hex(0x114CA3)),
        ));
        painter.line_segment([Pos2::new(c - 5.0, top + 3.0), Pos2::new(c + 5.0, top + 3.0)], Stroke::new(1.0, theme::hex(0x6CB2FF)));
        painter.line_segment([Pos2::new(c, top + 4.0), Pos2::new(c, top + 11.0)], Stroke::new(1.0, theme::hex(0x96CBFF)));
        }
    }
    // A box drawn round keys, over everything (the gesture "box"): its edge,
    // and a faint fill.
    if let Some(Drag::Curve { gesture, .. }) = &s.timeline.drag {
        if let crate::graphedit::Gesture::Box { origin, to, .. } = &**gesture {
            let over = Rect::from_min_max(Pos2::new(time.left(), rows_rect.top()), Pos2::new(time.right(), rect.bottom()));
            let boxed = painter.with_clip_rect(over.intersect(painter.clip_rect()));
            boxed.rect(Rect::from_two_pos(*origin, *to), 0.0, Color32::from_rgba_unmultiplied(45, 140, 255, 30), Stroke::new(1.0, theme::hex(0x2D8CFF)), StrokeKind::Inside);
        }
    }
    // Keys being dragged: by the pointer, where the first of them is now --
    // its time and how far it has gone, in the graph its value too -- as
    // After Effects' Info tells it.
    if let (Some(text), Some(at)) = (drag_readout(s), ui.input(|i| i.pointer.hover_pos())) {
        let galley = painter.layout_no_wrap(text, FontId::proportional(11.0), theme::hex(0xEEEEEE));
        let place = Rect::from_min_size(at + Vec2::new(14.0, -28.0), galley.size() + Vec2::new(10.0, 6.0));
        painter.rect(place, 3.0, theme::hex(0x15161B), Stroke::new(1.0, theme::hex(0x2D8CFF)), StrokeKind::Inside);
        painter.galley(place.min + Vec2::new(5.0, 3.0), galley, theme::hex(0xEEEEEE));
    }
    // Where a layer being moved in the stack would go.
    if let Some(Drag::Reorder { slot, .. }) = &s.timeline.drag {
        let y = rows_rect.top() + slot.y - scrolled;
        let x = cols.no() + slot.indent as f32 * deeper();
        painter.line_segment([Pos2::new(x, y), Pos2::new(rect.right(), y)], Stroke::new(2.0, theme::hex(0x2D8CFF)));
        if let Some(r) = slot.onto.and_then(|onto| rows.iter().position(|row| *row == Row::Layer(onto))) {
            let row = Rect::from_min_size(Pos2::new(rect.left(), top_of(r)), Vec2::new(if cols.marks { rect.width() } else { cols.edge() - rect.left() }, ROW()));
            painter.rect_stroke(row.shrink(1.0), 2.0, Stroke::new(1.5, theme::hex(0x2D8CFF)), StrokeKind::Inside);
        }
    }

    // Renaming in place.
    if let Some((i, mut name)) = s.timeline.renaming.take() {
        if let Some(r) = rows.iter().position(|row| *row == Row::Layer(i)) {
            // (On a phone as wide as there is room: the names' column has too little.)
            let right = if few { rect.right() - 6.0 } else { cols.parent() - 4.0 };
            let left = tags.iter().find(|t| t.layer == i).map_or(cols.no() + small::pick(20.0, 24.0), |t| t.room(finger::Part::Name).left());
            let field = Rect::from_min_max(Pos2::new(left, top_of(r) + 1.0), Pos2::new(right, top_of(r) + ROW() - 1.0));
            let edit = ui.put(field, small::level(egui::TextEdit::singleline(&mut name).font(FontId::proportional(11.0))));
            edit.request_focus();
            small::whole(ui, &edit, &name);
            let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if escape {
                // Left as it was.
            } else if enter || edit.lost_focus() {
                if !name.trim().is_empty() && name.trim() != s.scene.layers[i].name.to_string() {
                    s.change(|scene| {
                        let was = scene.layers[i].name.clone();
                        let l = Arc::make_mut(&mut scene.layers[i]);
                        l.name = Wtf8::from(name.trim());
                        l.named_by_hand = true;
                        let now = l.name.clone();
                        wavy_core::edit::follow_layer_renames(scene, &[(was, now)]);
                    });
                }
            } else {
                s.timeline.renaming = Some((i, name));
            }
        }
    }

    // F over the Graph Editor: Fit to View.
    if s.timeline.graph && response.hovered() && !ui.ctx().egui_wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F)) {
        crate::graph::fit_view(s);
    }

    // Pointing.
    let row_at = |y: f32| -> Option<Row> {
        if y < rows_rect.top() {
            return None;
        }
        let at = y - rows_rect.top() + scrolled;
        rows.iter().zip(&tops).find(|(row, &top)| at >= top && at < top + height(row)).map(|(row, _)| row.clone())
    };
    let (modifiers, pointer) = ui.input(|i| (i.modifiers, i.pointer.interact_pos()));
    let px_frames = |dx: f32| f64::from(dx / per_frame).round();
    let graph_on = s.timeline.graph;
    let in_graph = |at: Pos2| graph_on && graph_area.contains(at);
    // The key under the pointer on a property row.
    let key_under = |s: &State, i: usize, axes: &[usize], x: f32| {
        let start = s.scene.layers[i].start;
        row_keys(s, i, axes).into_iter().find(|k| (x_of(start + k.0) - x).abs() < crate::graphedit::REACH).map(|k| k.0)
    };
    let catch = f64::from(8.0 / per_frame).abs();
    let snap = |scene: &Scene, f: f64, picks: &std::collections::BTreeSet<(usize, usize, usize)>| snap_frame(scene, f, true, picks, catch);
    // What keys are picked on: the graph's curve, or the property rows seen.
    macro_rules! key_screen {
        () => {
            crate::graphedit::Screen {
                graph: graph_on,
                speed: graph_on && s.timeline.graph_speed,
                points: key_points(s, graph_on, graph_map, &rows, &tops, rows_rect, scrolled, &x_of),
                curve: graph_map,
                x_of: &x_of,
                frame_of: &frame_of,
                snap: &snap,
            }
        };
    }
    // A key the pointer rests on says what it is (key_tip), by the pointer.
    if s.timeline.drag.is_none() && response.hovered() {
        if let Some(at) = pointer.filter(|at| at.y >= rows_rect.top() && at.x >= time.left()) {
            if ui.input(|i| i.pointer.time_since_last_movement()) < 0.35 {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
            } else {
                let sc = key_screen!();
                let under = sc.points.iter().filter(|(_, q)| q.distance(at) < 7.0).min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)));
                if let Some(text) = under.and_then(|&((li, p, k), _)| key_tip(s, li, p, k)) {
                    let galley = painter.layout_no_wrap(text, FontId::proportional(11.0), theme::hex(0xEEEEEE));
                    let place = Rect::from_min_size(at + Vec2::new(14.0, -28.0), galley.size() + Vec2::new(10.0, 6.0));
                    painter.rect(place, 3.0, theme::hex(0x15161B), Stroke::new(1.0, theme::hex(0x4A4F60)), StrokeKind::Inside);
                    painter.galley(place.min + Vec2::new(5.0, 3.0), galley, theme::hex(0xEEEEEE));
                }
            }
        }
    }
    // A switch pressed is turned at once; the rows passed while it is held go
    // the same way. Escape lets a pick whip go.
    let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
    if pressed && response.is_pointer_button_down_on() {
        if let Some(at) = pointer.filter(|at| at.y >= rows_rect.top() && at.x < cols.edge()) {
            if let (Some(Row::Layer(i)), Some(switch), false) = (row_at(at.y), switch_at(cols, at.x), few) {
                press_switch(s, i, switch, modifiers);
            }
        }
    } else if let Some(Drag::Sweep { switch, on, mut changed }) = s.timeline.drag {
        if !down {
            if !changed {
                s.history.drop_last();
            }
            s.timeline.drag = None;
        } else if let Some(Row::Layer(i)) = pointer.and_then(|at| row_at(at.y)) {
            // A row tucked while tucked rows are hidden leaves the list at
            // once: the one moving up under the pointer is not tucked after it.
            if !(switch == Switch::Tuck && on && crate::layertools::hides_tucked(&s.scene)) && turn(&mut s.scene, i, switch, on) {
                changed = true;
                s.mark();
            }
            s.timeline.drag = Some(Drag::Sweep { switch, on, changed });
        }
    }
    if matches!(s.timeline.drag, Some(Drag::Whip { .. } | Drag::Link { .. })) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        s.timeline.drag = None;
    }
    // On a phone one finger pushes the rows and the time along where it takes hold of
    // nothing, and up or down over the bars too: along them they are moved and trimmed. (The
    // mouse on the screen does as a mouse does.)
    let pushes = few && ui.input(egui::InputState::any_touches);
    // Keys, handles, the playhead's line and the graph take the press at once.
    let middle = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle));
    if pressed || middle {
        s.timeline.press_taken = false;
    }
    let button = if pressed { Some(egui::PointerButton::Primary) } else { middle.then_some(egui::PointerButton::Middle) };
    // (What is on a bar there comes before the playhead that lies over it.)
    let on_tag = |at: Pos2| tags.iter().find_map(|t| t.part(at).filter(|_| rows_rect.contains(at)).map(|part| (t, part)));
    let below = pointer.filter(|at| at.y >= ruler.bottom() && at.x >= time.left() && response.is_pointer_button_down_on() && s.timeline.drag.is_none() && on_tag(*at).is_none());
    if let (Some(button), Some(at)) = (button, below) {
        let on_marker = !graph_on && marker_under(s, &rows, &tops, at.y - rows_rect.top() + scrolled, at.x, &x_of).is_some();
        if !on_marker {
            use crate::graphedit::{Gesture, Pressed};
            let sc = key_screen!();
            let taken = match crate::graphedit::press(s, &sc, at, modifiers, button) {
                Pressed::Nothing => {
                    // Off the bars, a box round keys.
                    let free = button == egui::PointerButton::Primary
                        && match row_at(at.y) {
                            Some(Row::Layer(i)) => {
                                let l = &s.scene.layers[i];
                                let (a, b) = (x_of(l.start), x_of(l.start + l.duration));
                                !(at.x >= a - 7.0 && at.x <= b + 7.0) && slip_or_cut(s, i, at.x, (a, b), modifiers, &x_of).is_none()
                            }
                            _ => true,
                        };
                    if free && few && pushes {
                        // (Drawn on, it pushes them; a touch lets the keys go.)
                        s.keys.clear();
                        s.timeline.picks.clear();
                        false
                    } else if free {
                        if !modifiers.command {
                            s.keys.clear();
                        }
                        s.timeline.drag = Some(Drag::Curve { gesture: Box::new(Gesture::Box { origin: at, to: at, kept: s.keys.clone() }), last: (at, modifiers) });
                        true
                    } else {
                        false
                    }
                }
                Pressed::Done => true,
                Pressed::Playhead => {
                    s.playing = None;
                    s.scene.frame = frame_at(at.x);
                    s.media.begin_scrub(ui.ctx(), &s.scene);
                    s.media.hear_scrub(ui.ctx(), &s.scene, modifiers.command);
                    s.timeline.drag = Some(Drag::Scrub);
                    true
                }
                Pressed::Pan => {
                    s.timeline.drag = Some(Drag::GraphPan { last: at });
                    true
                }
                Pressed::Drag(g) => {
                    s.timeline.drag = Some(Drag::Curve { gesture: Box::new(g), last: (at, modifiers) });
                    true
                }
            };
            s.timeline.press_taken = taken;
        }
    } else if matches!(s.timeline.drag, Some(Drag::Curve { .. })) {
        let held = ui.input(|i| i.pointer.primary_down() || i.pointer.middle_down());
        if let Some(Drag::Curve { mut gesture, mut last }) = s.timeline.drag.take() {
            let sc = key_screen!();
            if held {
                if let Some(at) = ui.input(|i| i.pointer.latest_pos()) {
                    // A click that trembles moves nothing.
                    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
                    if (at, modifiers) != last && (last.0 != origin || origin.distance(at) > 2.0) {
                        crate::graphedit::moved(s, &sc, &mut gesture, at, modifiers);
                        last = (at, modifiers);
                    }
                }
                s.timeline.drag = Some(Drag::Curve { gesture, last });
            } else {
                crate::graphedit::released(s, &sc, *gesture);
            }
        }
    }
    if pressed && s.timeline.drag.is_none() && response.is_pointer_button_down_on() {
        if let Some(rule) = pointer.and_then(|at| cols.rule_at(at.x, at.y < ruler.bottom())) {
            s.timeline.drag = Some(Drag::Column(rule));
            s.timeline.press_taken = true;
        }
    }
    if let Some(Drag::Column(rule)) = s.timeline.drag {
        match ui.input(|i| i.pointer.latest_pos().filter(|_| i.pointer.primary_down())) {
            Some(at) if few => {
                s.timeline.names_width = Some(at.x - rect.left());
                ui.ctx().request_repaint();
            }
            Some(at) => {
                let mut w = cols.w;
                s.timeline.widths.drag(rule, at.x - rect.left(), &mut w, rect.width());
                if rule == Rule::Edge {
                    s.timeline.label_width = Some(w);
                }
                ui.ctx().request_repaint();
            }
            None => s.timeline.drag = None,
        }
    }
    if response.drag_started() && s.timeline.drag.is_none() && !s.timeline.press_taken {
        if let Some(at) = ui.input(|i| i.pointer.press_origin()).or(pointer) {
            let on_ruler = at.y < ruler.bottom() && at.x >= time.left();
            let down = pointer.is_some_and(|to| (to.y - at.y).abs() > (to.x - at.x).abs());
            // On a phone: a layer that is picked is taken to another place among them by its
            // picture, up or down; its bar, and what lies beside that, are pulled along the
            // time; and from the mark of what a layer hangs on a wire is pulled to another. (In
            // the Graph Editor there are the names, and by its picture any of them is taken.)
            let is_picked = |s: &State, i: usize| s.picked.contains(&i) || s.chosen == Some(i);
            let by_picture = few
                && match row_at(at.y) {
                    Some(Row::Layer(i)) if cols.marks => down && on_tag(at).is_some_and(|(_, part)| part == finger::Part::Picture) && (is_picked(s, i) || !pushes),
                    Some(Row::Layer(i)) => at.x < time.left() && (0.0..24.0).contains(&(at.x - cols.no() - depth_of(&s.scene, i) as f32 * deeper())),
                    _ => false,
                };
            let on_bar = match row_at(at.y) {
                Some(Row::Layer(i)) if at.x >= time.left() && is_picked(s, i) => {
                    let l = &s.scene.layers[i];
                    on_tag(at).is_some() || at.x >= x_of(l.start) - EDGE() && at.x <= x_of(l.start + l.duration) + EDGE()
                }
                _ => false,
            };
            let by_wire = cols.marks && !down && matches!(row_at(at.y), Some(Row::Layer(i)) if wire_at(&s.scene, cols, i, 0.0, at).is_some());
            if pushes && !on_ruler && !in_graph(at) && !by_picture && !by_wire && (down || !on_bar) {
                s.timeline.drag = Some(Drag::Push { rows: down || at.x < time.left() });
            } else if let (true, Some(Row::Layer(i))) = (by_picture && !s.scene.layers[row_at(at.y).as_ref().map_or(0, layer_of)].locked, row_at(at.y)) {
                if !is_picked(s, i) {
                    s.pick(i, modifiers);
                }
                let slot = Slot { before: i, into: s.scene.layers[i].structure_id.clone(), y: 0.0, indent: 0, onto: None };
                s.timeline.drag = Some(Drag::Reorder { layer: i, slot });
            } else if on_ruler {
                let grip = if graph_on { None } else { markers::pressed(&s.scene, at, ruler, &x_of, &frame_of, modifiers.alt) };
                match grip {
                    Some(grip) => s.timeline.drag = Some(Drag::Ruler { base: s.scene.clone(), grip, moved: false }),
                    None => {
                        s.media.begin_scrub(ui.ctx(), &s.scene);
                        s.timeline.drag = Some(Drag::Scrub);
                    }
                }
            } else if in_graph(at) {
                // The graph's own presses are taken as they are made.
            } else if let Some((i, m)) = marker_under(s, &rows, &tops, at.y - rows_rect.top() + scrolled, at.x, &x_of).filter(|&(i, _)| at.x >= time.left() && !s.scene.layers[i].locked) {
                let l = &s.scene.layers[i];
                let from = wavy_core::project::layer_markers(l).get(m).map_or(0.0, |k| wavy_core::project::layer_marker_frame(l, k, s.scene.fps));
                let grip = Grip::Layer { layer: i, index: m, span: modifiers.alt, grab: at.x - x_of(from) };
                s.timeline.drag = Some(Drag::Ruler { base: s.scene.clone(), grip, moved: false });
            } else if let Some(row) = row_at(at.y) {
                match row {
                    Row::Layer(i) if at.x >= time.left() => {
                        let l = &s.scene.layers[i];
                        let (a, b) = (x_of(l.start), x_of(l.start + l.duration));
                        let near = EDGE().max(7.0);
                        let here = at.x >= a - near && at.x <= b + near || on_tag(at).is_some();
                        let locked_here = l.locked && here;
                        if locked_here {
                            s.status = format!("{} is locked: click its lock, or press Ctrl+Shift+L, to unlock it.", l.name);
                        } else if l.is_structure() && here {
                            // A Layer Struktur's bar carries what it holds; it
                            // is never trimmed.
                            if !s.picked.contains(&i) && s.chosen != Some(i) {
                                s.pick(i, modifiers);
                            }
                            let inside = s.picked.iter().copied().chain(s.chosen).chain([i]).flat_map(|n| edit::structure_contents(&s.scene, n)).collect();
                            s.timeline.drag = Some(Drag::Move { base: s.scene.clone(), by: 0.0, inside });
                        } else if let Some(drag) = slip_or_cut(s, i, at.x, (a, b), modifiers, &x_of) {
                            if !modifiers.shift && !modifiers.command {
                                s.picked.clear();
                                s.picked.insert(i);
                            }
                            s.chosen = Some(i);
                            s.timeline.drag = Some(drag);
                        } else if !l.locked && (at.x - a).abs() <= EDGE() {
                            s.timeline.drag = Some(Drag::TrimIn { base: s.scene.clone(), layer: i, by: 0.0 });
                        } else if !l.locked && (at.x - b).abs() <= EDGE() {
                            s.timeline.drag = Some(Drag::TrimOut { base: s.scene.clone(), layer: i, by: 0.0 });
                        } else if at.x > a && at.x < b || !l.locked && on_tag(at).is_some() {
                            if !s.picked.contains(&i) && s.chosen != Some(i) {
                                s.pick(i, modifiers);
                            }
                            s.timeline.drag = Some(Drag::Move { base: s.scene.clone(), by: 0.0, inside: Vec::new() });
                        }
                    }
                    Row::Layer(i) if at.x >= cols.hide() && at.x < cols.parent() && !s.scene.layers[i].locked => {
                        s.pick(i, modifiers);
                        let slot = Slot { before: i, into: s.scene.layers[i].structure_id.clone(), y: 0.0, indent: 0, onto: None };
                        s.timeline.drag = Some(Drag::Reorder { layer: i, slot });
                    }
                    Row::Layer(i) if at.x >= cols.parent() && at.x < cols.after().min(cols.edge()) => {
                        let top = rows.iter().position(|r| *r == Row::Layer(i)).map_or(0.0, top_of);
                        if let Some(matte) = wire_at(&s.scene, cols, i, top, at) {
                            // A picked run is left as it is: the wire reaches all of it.
                            if click_targets(s, i).len() < 2 {
                                s.pick(i, egui::Modifiers::NONE);
                            }
                            s.timeline.drag = Some(Drag::Whip { layer: i, matte });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let (Some(Drag::Reorder { layer, .. }), Some(at)) = (&s.timeline.drag, pointer) {
        let layer = *layer;
        let target = reorder_target(s, &rows, &tops, total, layer, at.y - rows_rect.top() + scrolled);
        if let Some(Drag::Reorder { slot, .. }) = &mut s.timeline.drag {
            *slot = target;
        }
    }
    // The expression pick whip let go over a property.
    if matches!(s.timeline.drag, Some(Drag::Link { .. })) && !ui.input(|i| i.pointer.primary_down()) {
        if let Some(Drag::Link { row, into, .. }) = s.timeline.drag.take() {
            // (A finger that is lifted has no latest place any more, but it was let go here.)
            if let Some(Row::Property(to)) = ui.input(|i| i.pointer.interact_pos()).and_then(|at| row_at(at.y)) {
                match into {
                    Some(e) => crate::exprfield::whip_into(ui.ctx(), s, &e, &to),
                    None => crate::expressions::link(s, (row.layer, &row.axes), (to.layer, &to.axes)),
                }
            }
        }
    }
    if let Some(Drag::PropSweep { watch, on, .. }) = s.timeline.drag {
        if ui.input(|i| i.pointer.primary_down()) {
            if let Some(Row::Property(row)) = ui.input(|i| i.pointer.latest_pos()).and_then(|at| row_at(at.y)) {
                let before = s.scene.clone();
                // A sweep down the keyframe icons is one step; each key passed its own.
                if sweep_row(s, &row, watch, on) && !watch {
                    s.history.checkpoint(&before);
                }
            }
        } else {
            s.timeline.drag = None;
        }
    }
    // One that began on a value goes on though the value's row leaves the screen.
    let pushed = small::pushed_so_far();
    if few && pushed != 0.0 && s.timeline.drag.is_none() && ui.input(|i| i.pointer.primary_down()) {
        s.timeline.drag = Some(Drag::Push { rows: true });
    }
    if let Some(Drag::Push { rows }) = s.timeline.drag {
        let (down, by, fast) = ui.input(|i| (i.pointer.primary_down(), i.pointer.delta(), i.pointer.velocity()));
        if !down {
            s.timeline.drag = None;
        } else if rows {
            s.timeline.scroll -= by.y;
            s.timeline.glides = Vec2::new(0.0, fast.y);
        } else {
            s.timeline.first -= f64::from(by.x / per_frame);
            s.timeline.glides = Vec2::new(fast.x, 0.0);
        }
    }
    if response.dragged() {
        let total_dx = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map_or(0.0, |(a, b)| b.x - a.x));
        let fps = s.scene.fps;
        let mut live: Option<Scene> = None;
        // Shift: caught on the Main's ends, the playhead, markers and keys,
        // within eight pixels.
        let shift = modifiers.shift;
        let reach = f64::from(8.0 / per_frame).abs();
        let none = std::collections::BTreeSet::new();
        let lead = s.chosen.or_else(|| s.picked.iter().next().copied());
        match &mut s.timeline.drag {
            Some(Drag::Scrub) => {
                if let Some(at) = pointer {
                    s.playing = None;
                    // Past the ends of the time shown, it goes on: the further,
                    // the faster.
                    let beyond = if at.x > time.right() - 20.0 { at.x - time.right() + 20.0 } else if at.x < time.left() + 20.0 { at.x - time.left() - 20.0 } else { 0.0 };
                    if beyond != 0.0 && !graph_on {
                        let step = ui.input(|i| i.stable_dt.min(0.05)) / 0.016;
                        s.timeline.first += f64::from((beyond * 0.6).clamp(-40.0, 40.0) * step / per_frame);
                        ui.ctx().request_repaint();
                    }
                    s.scene.frame = if shift { snap_frame(&s.scene, frame_of(at.x), false, &none, reach).round().clamp(0.0, frames - 1.0) } else { frame_at(at.x) };
                    let ctrl = ui.input(|i| i.modifiers.command);
                    s.media.hear_scrub(ui.ctx(), &s.scene, ctrl);
                }
            }
            Some(Drag::Move { base, by, inside }) => {
                let mut want = px_frames(total_dx);
                if let Some(li) = lead.filter(|&li| shift && li < base.layers.len()) {
                    let start = base.layers[li].start;
                    want = (snap_frame(base, start + want, true, &none, reach) - start).round();
                }
                if want != *by {
                    *by = want;
                    let mut scene = base.clone();
                    for i in s.picked.iter().copied().chain(s.chosen).chain(inside.iter().copied()) {
                        if let Some(l) = scene.layers.get_mut(i) {
                            if !l.locked {
                                Arc::make_mut(l).start = base.layers[i].start + want;
                            }
                        }
                    }
                    live = Some(scene);
                }
            }
            Some(Drag::TrimIn { base, layer, by }) => {
                let l = &base.layers[*layer];
                let mut want = px_frames(total_dx).min(l.duration - 1.0);
                if l.source_duration_ms > 0.0 && !l.time_remap {
                    want = want.max(-l.source_offset_ms * f64::from(fps.max(1)) / 1000.0);
                }
                if want != *by {
                    *by = want;
                    let mut scene = base.clone();
                    edit::drop_opening(Arc::make_mut(&mut scene.layers[*layer]), want, fps);
                    live = Some(scene);
                }
            }
            Some(Drag::TrimOut { base, layer, by }) => {
                let l = &base.layers[*layer];
                let mut want = px_frames(total_dx).max(1.0 - l.duration);
                if l.source_duration_ms > 0.0 && !l.time_remap && l.kind != "group" {
                    let most = (l.source_duration_ms - l.source_offset_ms) * f64::from(fps.max(1)) / 1000.0;
                    want = want.min((most - l.duration).max(0.0));
                }
                if want != *by {
                    *by = want;
                    let mut scene = base.clone();
                    Arc::make_mut(&mut scene.layers[*layer]).duration = l.duration + want;
                    live = Some(scene);
                }
            }
            Some(Drag::Slip { base, layer, moved }) => {
                if let Some(at) = pointer {
                    // The footage goes the way the mouse does: dragged later,
                    // the layer shows what lay earlier in it.
                    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
                    let dragged = (frame_of(at.x) - frame_of(origin.x)).round();
                    let mut scene = base.clone();
                    let l = Arc::make_mut(&mut scene.layers[*layer]);
                    let went = crate::timecmds::slip_layer_footage(l, -dragged, fps);
                    s.status = crate::timecmds::slip_saying(l, went, fps);
                    *moved = went.abs() > 0.0;
                    live = Some(scene);
                }
            }
            Some(Drag::Roll { base, cut, .. }) => {
                if let Some(at) = pointer {
                    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
                    let dragged = (frame_of(at.x) - frame_of(origin.x)).round();
                    let (base, cut) = (base.clone(), cut.clone());
                    s.scene = base;
                    let (earliest, latest, _, _) = crate::timecmds::cut_room(s, &cut);
                    let to = (cut.when + dragged).max(earliest).min(latest);
                    crate::timecmds::roll_cut(s, &cut, to);
                    s.changes += 1;
                    s.status = format!("Cut at frame {to} (it was at {}).", cut.when);
                    if let Some(Drag::Roll { moved, .. }) = &mut s.timeline.drag {
                        *moved = to != cut.when;
                    }
                }
            }
            Some(Drag::Ruler { grip, moved, .. }) => {
                if let Some(at) = pointer {
                    let snap = |f: f64, held: Held| if shift { snap_held(&s.scene, f, true, &s.keys, reach, held) } else { f };
                    if let Some((scene, said)) = markers::drag(&s.scene, *grip, at.x, &frame_of, &snap) {
                        *moved = true;
                        live = Some(scene);
                        if let Some(said) = said {
                            s.status = said;
                        }
                    }
                }
            }
            Some(Drag::GraphPan { last }) => {
                if let Some(at) = pointer {
                    s.timeline.graph_pan += at - *last;
                    *last = at;
                }
            }
            Some(Drag::Push { .. }) => {}
            Some(Drag::Reorder { .. }) => {}
            Some(Drag::Sweep { .. }) | Some(Drag::Whip { .. }) | Some(Drag::Link { .. }) | Some(Drag::Curve { .. }) | Some(Drag::PropSweep { .. }) | Some(Drag::Column(_)) => {}
            None => {}
        }
        if let Some(scene) = live {
            s.live(scene);
        }
    }
    if response.drag_stopped() {
        match s.timeline.drag.take() {
            Some(Drag::Slip { base, moved, .. }) | Some(Drag::Roll { base, moved, .. }) => {
                if moved {
                    s.history.checkpoint(&base);
                    s.dirty = true;
                    s.changes += 1;
                } else {
                    s.scene = base;
                    s.changes += 1;
                }
            }
            Some(Drag::Ruler { base, grip, moved }) => {
                if moved {
                    markers::released(&mut s.scene, grip);
                    s.history.checkpoint(&base);
                    s.dirty = true;
                    s.changes += 1;
                } else if let Some(at) = pointer.filter(|_| markers::clicks_through(grip)) {
                    s.playing = None;
                    s.scene.frame = frame_at(at.x);
                }
            }
            Some(Drag::Move { base, by, .. }) | Some(Drag::TrimIn { base, by, .. }) | Some(Drag::TrimOut { base, by, .. }) => {
                if by != 0.0 {
                    s.history.checkpoint(&base);
                    s.dirty = true;
                } else {
                    s.scene = base;
                    s.changes += 1;
                }
            }
            Some(Drag::Whip { layer, matte }) => {
                let row = pointer.and_then(|at| row_at(at.y));
                if let (Some(target), true) = whip_target(&s.scene, row.as_ref(), layer, matte) {
                    if matte {
                        let id = s.scene.layers[target].id.clone();
                        matte_from(s, layer, id);
                    } else {
                        parent_from(s, layer, Some(target));
                    }
                }
            }
            Some(Drag::Reorder { layer, slot }) => {
                let id = s.scene.layers.get(layer).map(|l| l.id.clone());
                let mut next = s.scene.clone();
                if edit::move_block(&mut next, layer, slot.before, &slot.into) {
                    s.history.checkpoint(&s.scene);
                    s.scene = next;
                    s.mark();
                    s.chosen = id.and_then(|id| s.scene.layers.iter().position(|l| l.id == id));
                    s.picked.clear();
                    s.keys.clear();
                }
            }
            _ => {}
        }
    }
    // A scrub or pan taken at the press ends when the button does.
    if matches!(s.timeline.drag, Some(Drag::Scrub) | Some(Drag::GraphPan { .. })) && !ui.input(|i| i.pointer.primary_down() || i.pointer.middle_down()) {
        s.timeline.drag = None;
    }
    // Over the Main's end or the Play Range's bar: the pointer says so.
    let over = if graph_on { None } else { response.hover_pos().filter(|at| at.x >= time.left() && at.y < ruler.bottom()) };
    let on_divider = s.timeline.drag.is_none() && response.hover_pos().is_some_and(|at| cols.rule_at(at.x, at.y < ruler.bottom()).is_some());
    let held = match s.timeline.drag {
        Some(Drag::Column(_)) => Some(egui::CursorIcon::ResizeHorizontal),
        Some(Drag::Ruler { grip: Grip::End { .. }, .. }) => Some(egui::CursorIcon::ResizeHorizontal),
        Some(Drag::Ruler { grip: Grip::Range { part, .. }, .. }) => Some(if part == markers::Part::Move { egui::CursorIcon::Grabbing } else { egui::CursorIcon::ResizeHorizontal }),
        _ => None,
    };
    let on_end = over.is_some_and(|at| markers::main_end_at(&s.scene, &x_of, at.x, at.y - ruler.top()));
    if on_end && !s.timeline.end_hover && s.timeline.drag.is_none() {
        s.status = "Drag the Main's end to make it longer or shorter \u{b7} Shift catches it on keyframes, markers and the playhead".into();
    }
    s.timeline.end_hover = on_end;
    let cursor = held.or_else(|| {
        if on_end || on_divider {
            return Some(egui::CursorIcon::ResizeHorizontal);
        }
        let at = over?;
        let part = markers::range_part_at(&s.scene, &x_of, at.x, at.y - ruler.top())?;
        Some(if part == markers::Part::Move { egui::CursorIcon::Grab } else { egui::CursorIcon::ResizeHorizontal })
    });
    if s.timeline.drag.is_none() {
        if let Some(at) = response.hover_pos() {
            let heading = at.y < ruler.bottom();
            let row = if heading { None } else { row_at(at.y) };
            if let Some((tip, hand)) = cell_tip(s, cols, at, heading, row.as_ref()) {
                if hand {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                response.clone().on_hover_text_at_pointer(tip);
            }
        }
    }
    if let Some(cursor) = cursor {
        ui.ctx().set_cursor_icon(cursor);
    }
    // A right click picks the row's layer (keeping a picked run it is in)
    // and opens its menu.
    if response.secondary_clicked() {
        s.timeline.menu_layer = None;
        s.timeline.menu_prop = None;
        s.timeline.menu_mask = None;
        s.timeline.menu_mark = None;
        s.timeline.menu_key = false;
        s.timeline.menu_graph = false;
        s.timeline.menu_section = None;
        s.timeline.menu_empty = false;
        if let Some(at) = pointer.filter(|at| in_graph(*at)) {
            // The Graph Editor: a keyframe under the pointer picked, and the
            // keyframes' menu -- with keyframes picked, that menu anywhere on
            // the graph; else the graph's own.
            let points = key_points(s, true, graph_map, &rows, &tops, rows_rect, scrolled, &x_of);
            if let Some(&(pick, _)) = points.iter().find(|(_, q)| q.distance(at) < crate::graphedit::REACH) {
                if !s.keys.contains(&pick) {
                    if !ui.input(|input| input.modifiers.shift) {
                        s.keys.clear();
                    }
                    s.keys.insert(pick);
                }
            }
            if s.keys.is_empty() {
                s.timeline.menu_graph = true;
            } else {
                s.timeline.menu_key = true;
            }
        } else if let Some(at) = pointer.filter(|at| at.y < ruler.bottom() && at.x >= time.left()) {
            // The ruler: the Play Range's bar, or its markers.
            if !graph_on {
                s.timeline.menu_mark = Some(markers::menu_at(&s.scene, at, ruler, &x_of));
            }
        } else if let Some((i, m)) = pointer.filter(|at| !graph_on && at.x >= time.left()).and_then(|at| marker_under(s, &rows, &tops, at.y - rows_rect.top() + scrolled, at.x, &x_of)) {
            s.timeline.menu_mark = Some(markers::Menu::Layer(i, m));
        } else if let Some(at) = pointer {
            match row_at(at.y) {
                // A locked layer's rows: only unlocking.
                Some(row) if s.scene.layers[layer_of(&row)].locked => s.timeline.menu_layer = Some(layer_of(&row)),
                Some(row) => {
                    let i = layer_of(&row);
                    if s.chosen != Some(i) && !s.picked.contains(&i) {
                        s.pick(i, egui::Modifiers::NONE);
                    }
                    // The one clicked is the one acted on, the rest kept.
                    if matches!(row, Row::Layer(_)) && s.picked.contains(&i) {
                        s.chosen = Some(i);
                    }
                    s.timeline.menu_layer = Some(i);
                    // A mask's heading has a menu of its own; so have some of
                    // the other headings.
                    if let Row::Group(i, section, key) = &row {
                        if *section == 13 {
                            s.timeline.menu_mask = key.to_string().parse().ok().map(|m| (*i, m));
                        }
                        s.timeline.menu_section = Some((*i, *section, key.clone()));
                    }
                    if let Row::Property(PropertyRow { layer: i, axes, .. }) = row {
                        if let Some(&p) = axes.first() {
                            s.timeline.menu_prop = Some((i, p));
                        }
                        // A keyframe under the pointer: picked (with those
                        // already picked, when it is one of them), and its menu.
                        if let Some(frame) = key_under(s, i, &axes, at.x) {
                            let here = keys_at(s, i, &axes, frame);
                            if !here.iter().any(|k| s.keys.contains(k)) {
                                if !ui.input(|input| input.modifiers.command) {
                                    s.keys.clear();
                                }
                                s.keys.extend(here);
                            }
                            s.timeline.menu_key = true;
                        }
                    }
                }
                None => s.timeline.menu_empty = true,
            }
        }
    }
    let locked = s.timeline.menu_layer.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.locked));
    if let Some(which) = s.timeline.menu_mark {
        response.held_menu(|ui| markers::menu(ui, s, which));
    } else if s.timeline.menu_key && locked.is_none() {
        response.held_menu(|ui| key_menu(ui, s));
    } else if s.timeline.menu_graph {
        response.held_menu(|ui| graph_menu(ui, s));
    } else if let Some(i) = locked {
        response.held_menu(|ui| locked_menu(ui, s, i));
    } else if let Some((i, m)) = s.timeline.menu_mask {
        response.held_menu(|ui| mask_menu(ui, s, i, m));
    } else if let Some((i, section, key)) = s.timeline.menu_section.clone() {
        response.held_menu(|ui| section_menu(ui, s, i, section, &key));
    } else if s.timeline.menu_empty {
        response.held_menu(|ui| empty_menu(ui, s));
    } else if s.timeline.menu_layer.is_some() {
        // A property row's own menu; a layer's, anywhere else on it.
        response.held_menu(|ui| match s.timeline.menu_prop.filter(|&(i, p)| s.scene.layers.get(i).is_some_and(|l| l.at(p).is_some())) {
            Some((i, p)) => {
                let name = property_label(s, i, p);
                crate::propmenu::menu(ui, s, i, p, &name);
            }
            None => layer_menu(ui, s),
        });
    }
    // A Project item dragged over: where it would start; let go, its layer.
    if let (Some(_), Some(at)) = (response.dnd_hover_payload::<crate::projectpanel::AssetDrag>(), pointer) {
        if let Some(frame) = frame_under(s, at) {
            painter.line_segment([Pos2::new(x_of(frame), rect.top()), Pos2::new(x_of(frame), rect.bottom())], Stroke::new(1.5, theme::hex(0x2D8CFF)));
        }
    }
    if let (Some(drag), Some(at)) = (response.dnd_release_payload::<crate::projectpanel::AssetDrag>(), pointer) {
        // Over the names: from the first frame.
        crate::import::add_asset(s, drag.0, frame_under(s, at).unwrap_or(0.0));
    }
    if response.double_clicked() && s.timeline.press_taken && !graph_on {
        // A key twice over opens its graph; off the bars, the row opens as
        // its bar would.
        if let Some(at) = pointer {
            let points = key_points(s, false, None, &rows, &tops, rows_rect, scrolled, &x_of);
            if let Some(&((li, p, _), _)) = points.iter().find(|(_, q)| q.distance(at) < crate::graphedit::REACH) {
                s.chosen = Some(li);
                s.timeline.graph_prop = Some((li, p));
                s.timeline.graph = true;
            } else if let Some(Row::Layer(i)) = row_at(at.y) {
                open_row(s, i, at, rect.left(), cols);
            }
        }
    }
    let mut asked = false;
    if (response.clicked() || response.double_clicked()) && !s.timeline.press_taken {
        if let Some(at) = pointer {
            let on_ruler = at.y < ruler.bottom() && at.x >= time.left();
            // On a phone: what is on a layer's bar, and the marks beside the time.
            let after = match row_at(at.y) {
                Some(Row::Layer(i)) if cols.marks && at.x < cols.edge() => finger::touch_mark(s, cols, i, at.x, modifiers),
                Some(Row::Layer(i)) if cols.marks => on_tag(at).map_or(finger::After::Pick, |(_, part)| finger::touch(s, i, part, modifiers)),
                _ => finger::After::Pick,
            };
            if let finger::After::Choose(matte) = after {
                s.timeline.choosing = row_at(at.y).map(|row| (layer_of(&row), matte, at));
                asked = true;
            }
            if after != finger::After::Pick {
                // (That was all it was for.)
            } else if on_ruler {
                let twice = response.double_clicked() && !graph_on;
                let grip = if graph_on { None } else { markers::pressed(&s.scene, at, ruler, &x_of, &frame_of, modifiers.alt) };
                if twice && markers::range_part_at(&s.scene, &x_of, at.x, at.y - ruler.top()) == Some(markers::Part::Move) {
                    // The middle of the Play Range's bar, twice: the range let go.
                    s.clear_play_range();
                } else if let Some(m) = markers::at_point(&s.scene.markers, &x_of, at.x).filter(|_| twice) {
                    markers::edit_marker(s, m);
                } else if grip.is_none_or(markers::clicks_through) {
                    s.playing = None;
                    s.scene.frame = frame_at(at.x);
                    // The frame pressed on is heard even where the playhead
                    // already stood.
                    s.media.begin_scrub(ui.ctx(), &s.scene);
                    let ctrl = ui.input(|i| i.modifiers.command);
                    s.media.hear_scrub(ui.ctx(), &s.scene, ctrl);
                }
            } else if let Some((i, m)) = marker_under(s, &rows, &tops, at.y - rows_rect.top() + scrolled, at.x, &x_of).filter(|&(i, _)| !graph_on && at.x >= time.left() && (response.double_clicked() || !s.scene.layers[i].locked)) {
                if response.double_clicked() {
                    markers::edit_layer_marker(s, i, m);
                } else if !modifiers.alt {
                    s.playing = None;
                    s.scene.frame = frame_at(at.x);
                }
            } else if let Some(row) = row_at(at.y) {
                match row {
                    Row::Layer(i) => {
                        if let Some(switch) = switch_at(cols, at.x).filter(|_| !cols.marks) {
                            // The press turned it; on a phone, where a finger that comes down
                            // on it may be pushing the rows, a tap does. (A sound is heard, not
                            // seen: its own switch is there.)
                            if few {
                                tap_switch(s, i, if s.scene.layers[i].kind == "audio" { Switch::Audio } else { switch }, modifiers);
                            }
                        } else if cols.on_arrow(at.x) {
                            // Opened or closed (Ctrl: every picked one): how it is shown, kept in the project, not a step to undo.
                            let open = !s.scene.layers[i].expanded;
                            for n in if modifiers.command { click_targets(s, i) } else { vec![i] } {
                                open_layer(s, n, open);
                            }
                            s.dirty = true;
                        } else if response.double_clicked() && open_row(s, i, at, rect.left(), cols) {
                            // Opened, folded or typed into.
                        } else if s.scene.layers[i].locked {
                            s.status = locked_words(&s.scene.layers[i]);
                        } else {
                            s.pick(i, modifiers);
                            // The layer itself, not an effect of it: its own
                            // handles are the ones in the viewer.
                            crate::effectsetting::unpick(s);
                            crate::rowpicks::click(s, &Row::Layer(i), modifiers);
                            if !modifiers.command {
                                s.keys.clear();
                            }
                        }
                    }
                    Row::Group(i, section, key) => {
                        // Its arrow folds it; a click elsewhere picks the heading.
                        let (x, reach) = arrow_at(section);
                        let folds = section != 19 || crate::timelinerows::effect_keyed(&s.scene.layers[i], &key.to_str());
                        if folds && (at.x - cols.under() - x).abs() <= reach + small::pick(4.0, 0.0) {
                            fold_heading(s, i, section, &key);
                        } else if s.scene.layers[i].locked {
                            s.status = locked_words(&s.scene.layers[i]);
                        } else if at.x < cols.edge() {
                            crate::rowpicks::click(s, &Row::Group(i, section, key.clone()), modifiers);
                            // An animation's heading: it is the one edited.
                            if section == 10 {
                                crate::textanim::edit_in_effect_setting(s, i, &key);
                            }
                            // Text Animation's own, all there is while there is one.
                            if section == 3 {
                                let edited = edit::text_animator_uid(&s.scene.layers[i].character_animation);
                                crate::textanim::edit_in_effect_setting(s, i, &edited);
                            }
                            // An effect's: it is the one picked in Effect Setting.
                            if section == 19 {
                                crate::effectsetting::pick(s, &key.to_string());
                            }
                        }
                    }
                    Row::Property(PropertyRow { layer: i, .. }) if s.scene.layers[i].locked => {
                        s.status = locked_words(&s.scene.layers[i]);
                    }
                    Row::Property(PropertyRow { layer: i, axes, .. }) => {
                        if at.x < time.left() {
                            if let Some(&p) = axes.first() {
                                s.timeline.graph_prop = Some((i, p));
                            }
                        }
                    }
                    // Its switches and its field take their own clicks.
                    Row::Expression(_) => {}
                }
            } else {
                s.keys.clear();
                s.timeline.picks.clear();
                if at.x < time.left() || cols.marks && row_at(at.y).is_none() {
                    s.deselect();
                }
            }
        }
    }
    if cols.marks {
        finger::choose(ui, s, &response, asked);
    }
    // The pick whip being dragged, over everything: blue over a row that takes
    // it, red over one that cannot.
    if let (Some(Drag::Whip { layer, matte }), Some(at)) = (&s.timeline.drag, pointer) {
        let (layer, matte) = (*layer, *matte);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        if let Some(r) = rows.iter().position(|row| *row == Row::Layer(layer)) {
            let cell = if matte { cols.matte_cell(top_of(r)) } else { cols.parent_cell(top_of(r)) };
            let from = cell.center();
            let (hover, fits) = whip_target(&s.scene, row_at(at.y).as_ref(), layer, matte);
            let wire = theme::hex(if fits { 0x2D8CFF } else if hover.is_some() { 0xFF5F76 } else { 0x8B8BA5 });
            if let Some(h) = hover.and_then(|h| rows.iter().position(|row| *row == Row::Layer(h))) {
                let tint = Color32::from_rgba_unmultiplied(wire.r(), wire.g(), wire.b(), 30);
                // (On a phone with the bar, for that has its name.)
                let (on, wide) = if cols.marks { (painter.with_clip_rect(rows_rect), rect.width()) } else { (row_painter.clone(), cols.w) };
                on.rect_filled(Rect::from_min_size(Pos2::new(cols.left, top_of(h)), Vec2::new(wide, ROW())), 0.0, tint);
            }
            let bend = ((at.x - from.x).abs() * 0.45).max(28.0);
            let points = [from, from + Vec2::new(bend, 0.0), at - Vec2::new(bend, 0.0), at];
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::new(1.7, wire)));
            painter.circle_filled(at, 3.2, wire);
        }
    }
    // The expression pick whip: the same, over property rows.
    if let (Some(Drag::Link { row, from, .. }), Some(at)) = (&s.timeline.drag, pointer) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        let over = match row_at(at.y) {
            Some(Row::Property(to)) => Some(to),
            _ => None,
        };
        let fits = over.as_ref().is_some_and(|to| crate::expressions::may_link(s, (row.layer, &row.axes), (to.layer, &to.axes)));
        let wire = theme::hex(if fits { 0x2D8CFF } else if over.is_some() { 0xFF5F76 } else { 0x8B8BA5 });
        if let Some(h) = over.and_then(|to| rows.iter().position(|r| *r == Row::Property(to.clone()))) {
            let tint = Color32::from_rgba_unmultiplied(wire.r(), wire.g(), wire.b(), 30);
            row_painter.rect_filled(Rect::from_min_size(Pos2::new(cols.left, top_of(h)), Vec2::new(cols.w, PROP())), 0.0, tint);
        }
        let bend = ((at.x - from.x).abs() * 0.45).max(28.0);
        let points = [*from, *from + Vec2::new(bend, 0.0), at - Vec2::new(bend, 0.0), at];
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::new(1.7, wire)));
        painter.circle_filled(at, 3.2, wire);
    }
}

/// A keyframe's mark: an hourglass where it eases both ways (or at the end of
/// its curve), half of one where one side eases, a square where it holds, a
/// diamond where it goes straight; orange when picked, else its label's colour.
pub(crate) fn key_mark(painter: &egui::Painter, at: Pos2, picked: bool, look: KeyLook) {
    let eased = look.into || look.out;
    let line = theme::two(if picked { 0xFFF0B3 } else if eased { 0x101824 } else { 0x18181C }, 0x222222);
    let label = usize::from(look.label)
        .checked_sub(1)
        .and_then(|n| wavy_core::edit::LABEL_COLOURS.get(n))
        .and_then(|(_, hex)| u32::from_str_radix(&hex[1..], 16).ok());
    let fill = match label {
        _ if picked => theme::two(0xF5A623, 0xEEBC58),
        // A label's colour is its own, in every theme.
        Some(c) => Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8),
        None => theme::two(if eased { 0x38A4FF } else if look.hold { 0x9D82FF } else { 0xD0D4DF }, 0xCACACA),
    };
    let shape: &[(f32, f32)] = if eased {
        if (look.into && look.out) || (look.first && look.out) || (look.last && look.into) {
            &[(-4.2, -4.5), (4.2, -4.5), (1.5, 0.0), (4.2, 4.5), (-4.2, 4.5), (-1.5, 0.0)]
        } else if look.into {
            &[(-4.2, -4.5), (0.0, -4.5), (4.5, 0.0), (0.0, 4.5), (-4.2, 4.5), (-1.5, 0.0)]
        } else {
            &[(0.0, -4.5), (4.2, -4.5), (1.5, 0.0), (4.2, 4.5), (0.0, 4.5), (-4.5, 0.0)]
        }
    } else if look.hold {
        &[(-3.8, -3.8), (3.8, -3.8), (3.8, 3.8), (-3.8, 3.8)]
    } else {
        &[(0.0, -4.5), (4.5, 0.0), (0.0, 4.5), (-4.5, 0.0)]
    };
    let points: Vec<Pos2> = shape.iter().map(|&(x, y)| at + Vec2::new(x, y)).collect();
    fill_star(painter, at, &points, fill);
    painter.add(Shape::closed_line(points, Stroke::new(1.0, line)));
}

/// A shape filled that can be seen whole from `middle` -- an hourglass is not
/// convex -- as triangles from there; its outline smooths the edges.
fn fill_star(painter: &egui::Painter, middle: Pos2, points: &[Pos2], fill: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(middle, fill);
    for &p in points {
        mesh.colored_vertex(p, fill);
    }
    let n = points.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(Shape::mesh(mesh));
}

/// A locked layer's rows: nothing of it is offered but its unlocking.
fn locked_menu(ui: &mut egui::Ui, s: &mut State, i: usize) {
    if ui.button("Unlock Layer").clicked() {
        s.change(|scene| Arc::make_mut(&mut scene.layers[i]).locked = false);
    }
    if item(ui, "Unlock All Layers\tCtrl+Shift+L", true) {
        s.unlock_all();
    }
}

/// A heading under a layer: the Masks, an Additional Transform, the
/// Transform, a Text Animation -- the rest offer the Main's.
fn section_menu(ui: &mut egui::Ui, s: &mut State, i: usize, section: u8, key: &Wtf8) {
    if i >= s.scene.layers.len() {
        ui.close();
        return;
    }
    match section {
        4 => {
            let l = s.scene.layers[i].clone();
            ui.menu_button("Add Modifier", |ui| small::pushed(ui, |ui| crate::shapemods::add_menu(ui, s, i, &l)));
        }
        18 => crate::shapemods::menu(ui, s, i, key),
        19 => crate::effectsetting::timeline_menu(ui, s, i, &key.to_string()),
        3 => crate::effectsetting::timeline_menu(ui, s, i, "Text-Animation"),
        12 => {
            if ui.button("Delete All Masks").clicked() {
                s.change(|scene| {
                    let l = Arc::make_mut(&mut scene.layers[i]);
                    while !l.masks.is_empty() {
                        edit::remove_layer_mask(l, l.masks.len() - 1);
                    }
                });
                s.masks.selected = None;
            }
        }
        11 => {
            if ui.button("Rename Transform...").clicked() {
                ui.close();
                let now = s.scene.layers[i].additional_transforms.iter().find(|t| t.id == *key).map(|t| t.name.to_string()).unwrap_or_default();
                if let Some(next) = wavy_script::dialogs::prompt("Transform Name:", &now, "Rename Transform").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
                    s.change(|scene| {
                        if let Some(t) = Arc::make_mut(&mut scene.layers[i]).additional_transforms.iter_mut().find(|t| t.id == *key) {
                            t.name = next.as_str().into();
                        }
                    });
                }
            }
            if ui.button("Reset Transform").clicked() {
                s.change(|scene| edit::reset_additional_transform(Arc::make_mut(&mut scene.layers[i]), key));
            }
            ui.separator();
            if ui.button("Delete Transform").clicked() {
                s.keys.clear();
                s.change(|scene| edit::remove_additional_transform(Arc::make_mut(&mut scene.layers[i]), key));
            }
        }
        1 => {
            // (On a phone the word of the heading that does this lies out of sight.)
            if small::now() && !matches!(s.scene.layers[i].kind.as_bytes(), b"camera" | b"light") && ui.button("Reset Transform").clicked() {
                ui.close();
                ask_reset_transform(s, i);
            }
            if ui.button("Add Additional Transform").clicked() {
                s.change(|scene| {
                    let l = Arc::make_mut(&mut scene.layers[i]);
                    edit::add_additional_transform(l, "");
                    l.expanded = true;
                });
            }
        }
        10 => crate::textanim::row_menu(ui, s, i, key),
        _ => empty_menu(ui, s),
    }
}

/// Where there is no row of a layer: the Main's settings, layers to add, the
/// keys and the selection.
fn empty_menu(ui: &mut egui::Ui, s: &mut State) {
    markers::main_settings_entry(ui, s);
    ui.separator();
    crate::viewermenu::new_layers(ui, s, false);
    ui.separator();
    if !s.keys.is_empty() && item(ui, "Copy Keyframes\tCtrl+C", true) {
        s.copy();
    }
    if !s.key_clipboard.keys.is_empty() && item(ui, "Paste Keyframes\tCtrl+V", true) {
        s.paste();
    }
    if s.keys.len() >= 2 {
        if ui.button("Time-Reverse Keyframes").clicked() {
            s.reverse_keys();
        }
        if item(ui, "Stretch / Shrink Keyframes\u{2026}\tAlt+S", true) {
            s.stretch_keys_dialog();
        }
    }
    ui.separator();
    if item(ui, "Select All Layers\tCtrl+A", true) {
        s.select_all();
    }
    if item(ui, "Deselect All\tCtrl+Shift+A", true) {
        s.deselect();
    }
}

/// The picked keyframes' menu (showKeyframeMenu): the assistants, how they
/// ease, cut, copy, paste and delete.
fn key_menu(ui: &mut egui::Ui, s: &mut State) {
    use wavy_core::keys::{KIND_EASE_IN, KIND_EASE_IN_OUT, KIND_EASE_OUT, KIND_HOLD, KIND_LINEAR};
    let n = s.keys.len();
    if ui.add_enabled(n >= 2, egui::Button::new("Time-Reverse Keyframes")).clicked() {
        s.reverse_keys();
    }
    ui.menu_button("Keyframe Assistant", |ui| {
        if ui.add_enabled(n >= 2, egui::Button::new("Time-Reverse Keyframes")).clicked() {
            s.reverse_keys();
        }
        ui.separator();
        for (label, kind) in [("Easy Ease\tF9", KIND_EASE_IN_OUT), ("Easy Ease In\tShift+F9", KIND_EASE_IN), ("Easy Ease Out\tCtrl+Shift+F9", KIND_EASE_OUT)] {
            if item(ui, label, true) {
                s.ease(kind);
            }
        }
        ui.menu_button("Ease Curves", |ui| small::pushed(ui, |ui| crate::keyassist::ease_menu(ui, s)));
        ui.separator();
        if ui.add_enabled(n >= 3, egui::Button::new("Space Keyframes Evenly")).clicked() {
            crate::commands::space_keys_evenly(s);
        }
        if ui.add_enabled(n >= 3, egui::Button::new("Even Speed")).clicked() {
            crate::keyassist::even_speed(s);
        }
        if ui.add_enabled(n > 0 && !s.scene.markers.is_empty(), egui::Button::new("Snap to Nearest Marker")).clicked() {
            crate::commands::snap_keys_to_markers(s);
        }
        if ui.add_enabled(n >= 2, egui::Button::new("Exponential Scale")).clicked() {
            crate::keyassist::exponential_scale(s);
        }
    });
    ui.menu_button("Keyframe Interpolation", |ui| {
        for (label, kind) in [("Linear", KIND_LINEAR), ("Hold", KIND_HOLD), ("Bezier (Smooth)", KIND_EASE_IN_OUT)] {
            if item(ui, label, true) {
                s.ease(kind);
            }
        }
    });
    if item(ui, "Toggle Hold Keyframe\tCtrl+Alt+H", true) {
        s.toggle_hold();
    }
    if item(ui, "Keyframe Speed\u{2026}\tCtrl+Shift+K", true) {
        crate::keyassist::open_speed(s);
    }
    ui.menu_button("Label", |ui| small::pushed(ui, |ui| crate::commands::key_label_menu(ui, s)));
    ui.separator();
    for (name, how) in [("Select Equal Keyframes", 0), ("Select Previous Keyframes", -1), ("Select Following Keyframes", 1)] {
        if ui.add_enabled(n > 0, egui::Button::new(name)).clicked() {
            crate::commands::select_related_keys(s, how);
        }
    }
    ui.separator();
    if item(ui, "Stretch / Shrink Keyframes\u{2026}\tAlt+S", n >= 2) {
        s.stretch_keys_dialog();
    }
    ui.separator();
    if item(ui, "Cut Keyframes\tCtrl+X", n > 0) {
        s.cut();
    }
    if item(ui, "Copy Keyframes\tCtrl+C", n > 0) {
        s.copy();
    }
    if item(ui, "Paste Keyframes\tCtrl+V", !s.key_clipboard.keys.is_empty()) {
        s.paste();
    }
    ui.separator();
    if item(ui, "Delete Keyframe(s)\tDelete", n > 0) {
        s.delete();
    }
}

/// The Graph Editor's own menu, with no keyframe picked: a keyframe added
/// at the playhead on the curve shown, its keyframes all picked, keyframes
/// pasted.
fn graph_menu(ui: &mut egui::Ui, s: &mut State) {
    if let Some((li, p)) = crate::graph::shown(s) {
        if ui.button("Add Keyframe at Playhead").clicked() {
            let t = s.scene.frame - s.scene.layers[li].start;
            s.change(|scene| {
                let l = &scene.layers[li];
                let curves = if orientation::is_angle(l, p) { l.dimensions_with(p) } else { vec![p] };
                let values: Vec<(usize, f64)> = curves.into_iter().map(|q| (q, orientation::written(l, q, t, l.keyed_at(q, t)))).collect();
                let l = Arc::make_mut(&mut scene.layers[li]);
                for (q, value) in values {
                    if let Some(c) = l.at_mut(q) {
                        c.keys.edit(|list| wavy_core::keys::set(list, t, value));
                    }
                }
            });
        }
        if item(ui, "Select All Keyframes\tCtrl+A", true) {
            let count = s.scene.layers[li].at(p).map_or(0, |c| c.keys.len());
            s.keys.clear();
            for k in 0..count {
                s.keys.insert((li, p, k));
            }
        }
    }
    if !s.key_clipboard.keys.is_empty() && item(ui, "Paste Keyframes\tCtrl+V", true) {
        s.paste();
    }
    ui.separator();
    let speed = s.timeline.graph_speed;
    if ui.selectable_label(!speed, "Edit Value Graph").clicked() {
        crate::speedgraph::set(s, false);
        ui.close();
    }
    if ui.selectable_label(speed, "Edit Speed Graph").clicked() {
        crate::speedgraph::set(s, true);
        ui.close();
    }
    ui.separator();
    if crate::menus::plain_button(ui, "Fit to View", "F", true).clicked() {
        crate::graph::fit(s);
    }
    let mut fitted = s.timeline.graph_fit_keys;
    if ui.checkbox(&mut fitted, "Fit Keys to View").changed() {
        if fitted {
            crate::graph::fit(s);
        } else {
            s.timeline.graph_fit_keys = false;
        }
        ui.close();
    }
}

/// What the columns are for that a phone has no room for: a layer's switches, its parent and
/// its track matte.
fn columns_menu(ui: &mut egui::Ui, s: &mut State, i: usize) {
    let l = s.scene.layers[i].clone();
    ui.menu_button("Switches", |ui| {
        let sound = has_sound(&s.scene, i);
        let solid = !matches!(l.kind.as_bytes(), b"camera" | b"light") && !l.is_structure();
        for (switch, name, there) in [
            (Switch::Hide, "Visible", true),
            (Switch::Audio, "Audio", sound),
            (Switch::Isolate, "Solo", l.group_id.is_empty()),
            (Switch::Lock, "Lock", true),
            (Switch::Three, "3D Layer", solid),
            (Switch::Blur, "Motion Blur", !l.is_structure()),
            (Switch::Tuck, "Tuck", true),
        ] {
            let mut on = shown_on(&s.scene, i, switch);
            if there && ui.checkbox(&mut on, name).changed() {
                tap_switch(s, i, switch, egui::Modifiers::NONE);
                ui.close();
            }
        }
    });
    if l.is_structure() {
        return;
    }
    ui.menu_button("Parent", |ui| parent_menu(ui, s, i));
    if takes_blend(&l) {
        ui.menu_button("Track Matte", |ui| matte_choice(ui, s, i));
    }
}

/// A layer's matte, and whether it is turned over, where there is one menu for both.
fn matte_choice(ui: &mut egui::Ui, s: &mut State, i: usize) {
    let mut inverted = s.scene.layers[i].track_matte_inverted;
    if ui.checkbox(&mut inverted, "Inverted").changed() {
        let targets: Vec<usize> = click_targets(s, i).into_iter().filter(|&n| takes_blend(&s.scene.layers[n])).collect();
        s.change(|scene| {
            for &n in &targets {
                Arc::make_mut(&mut scene.layers[n]).track_matte_inverted = inverted;
            }
        });
        ui.close();
    }
    matte_menu(ui, s, i);
}

/// A layer's menu: what it is called and moved by first, then the clipboard,
/// its effects, its time, what it is grouped in, the viewer, and last the
/// menus that open further, together. What only some layers have is there for
/// those alone.
fn layer_menu(ui: &mut egui::Ui, s: &mut State) {
    let Some(i) = s.timeline.menu_layer.filter(|&i| i < s.scene.layers.len()) else { return };
    let l = s.scene.layers[i].clone();
    let structure = l.is_structure();
    if item(ui, "Rename Layer\u{2026}\tEnter", true) {
        s.timeline.renaming = Some((i, l.name.to_string()));
    }
    if small::now() {
        columns_menu(ui, s, i);
    }
    if item(ui, "Add Additional Transform", !structure) {
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[i]);
            wavy_core::edit::add_additional_transform(l, "");
            l.expanded = true;
        });
    }
    ui.separator();
    if item(ui, "Cut\tCtrl+X", true) {
        s.cut();
    }
    if item(ui, "Copy\tCtrl+C", true) {
        s.copy();
    }
    let pasteable = !s.clipboard.is_empty() || !s.key_clipboard.keys.is_empty() || !s.effect_clipboard.is_empty() || s.value_clipboard.is_some();
    if item(ui, "Paste\tCtrl+V", pasteable) {
        s.paste();
    }
    if item(ui, "Duplicate\tCtrl+D", true) {
        s.duplicate();
    }
    if item(ui, "Delete\tDelete", true) {
        s.delete();
    }
    if !structure {
        ui.separator();
        if item(ui, "Copy Effects", true) {
            s.copy_effects();
        }
        if item(ui, "Paste Effects", !s.effect_clipboard.is_empty()) {
            s.paste_effects();
        }
    }
    ui.separator();
    if item(ui, "Split at Playhead\tCtrl+Shift+D", true) {
        s.split();
    }
    if item(ui, "Trim In to Playhead\tAlt+[", true) {
        s.trim(true);
    }
    if item(ui, "Trim Out to Playhead\tAlt+]", true) {
        s.trim(false);
    }
    if item(ui, "Move In to Playhead\t[", true) {
        s.move_to(true);
    }
    if item(ui, "Move Out to Playhead\t]", true) {
        s.move_to(false);
    }
    ui.separator();
    if item(ui, "Pre-compose / Group Layers\u{2026}\tCtrl+G", true) {
        s.ask_precompose();
    }
    // Layer Struktur: held together under a fold here, never gone into.
    if item(ui, "Put into New Layer Struktur\tCtrl+Alt+G", true) {
        s.wrap_in_structure();
    }
    if !l.structure_id.is_empty() && item(ui, "Take out of Layer Struktur\tCtrl+Alt+Shift+G", true) {
        s.take_out_of_structure();
    }
    if structure && item(ui, "Remove Layer Struktur, Keep Layers\tCtrl+Shift+G", true) {
        s.ungroup();
    }
    if l.kind == "group" {
        let mut shared = l.shares_main_view;
        if ui.checkbox(&mut shared, "Share the Main's Camera and Lights").on_hover_text("On, 3D layers inside the group look as they would outside it").changed() {
            s.change(|scene| Arc::make_mut(&mut scene.layers[i]).shares_main_view = shared);
        }
    }
    ui.separator();
    if item(ui, "Frame in Viewer", true) {
        s.viewer.frame_selected = true;
    }
    if item(ui, "Fit to Visible Pixels", true) {
        s.fit_to_visible_pixels();
    }
    ui.separator();
    ui.menu_button("Arrange", |ui| {
        for (label, by) in [("Bring to Front\tCtrl+Shift+]", -2), ("Bring Forward\tCtrl+]", -1), ("Send Backward\tCtrl+[", 1), ("Send to Back\tCtrl+Shift+[", 2)] {
            if item(ui, label, true) {
                s.arrange(by);
            }
        }
        ui.separator();
        for (how, label) in ["Reverse Order", "Order by Start Time", "Order by Name", "Order Left to Right", "Order Top to Bottom", "Shuffle Order"].into_iter().enumerate() {
            if item(ui, label, true) {
                crate::commands::reorder(s, how as u8);
            }
        }
    });
    let drawn = !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty");
    if drawn {
        let modes = |ui: &mut egui::Ui| {
            for (key, label) in wavy_core::project::BLEND_MODES {
                if matches!(key, "darken" | "lighten" | "overlay" | "difference" | "hue") {
                    ui.separator();
                }
                if ui.selectable_label(l.blend_mode == key, label).clicked() {
                    s.set_blend(key);
                }
            }
        };
        ui.menu_button("Blend Mode", |ui| small::pushed(ui, modes));
    }
    ui.menu_button("Label", |ui| small::pushed(ui, |ui| label_menu(ui, s, i)));
    if l.kind == "video" {
        ui.menu_button("Time", |ui| {
            if item(ui, "Enable Time Remapping\tCtrl+Alt+T", true) {
                let on = !l.time_remap;
                s.chosen = Some(i);
                s.change(|scene| edit::set_time_remap(scene, i, on));
                crate::properties::follow(s);
                s.drawers.properties.tab = crate::properties::Tab::Time;
                s.drawers.show("properties");
            }
            if item(ui, "Speed Ramp\u{2026}", true) {
                s.chosen = Some(i);
                crate::dialogs::open_speed_ramp(s);
            }
            for (label, what) in [("Freeze Frame", "freeze"), ("Freeze from CTI (Hold)", "hold"), ("Freeze on Last Frame", "last")] {
                if item(ui, label, true) {
                    s.time_command(what);
                }
            }
            ui.separator();
            if item(ui, "Time-Reverse Layer", true) {
                s.time_command("reverse");
            }
            if item(ui, "Loop Footage", true) {
                crate::timecmds::loop_footage(s);
            }
        });
    }
    if drawn {
        let shapes = |ui: &mut egui::Ui| {
            for (kind, label) in [("rect", "Rectangle"), ("circle", "Ellipse"), ("polygon", "Polygon"), ("star", "Star")] {
                if item(ui, label, true) {
                    s.add(kind);
                }
            }
            ui.separator();
            for (preset, label) in crate::layermenu::SHAPE_PRESETS {
                if item(ui, label, true) {
                    crate::layermenu::add_shape_preset(s, preset);
                }
            }
        };
        ui.menu_button("Add Shape Layer", |ui| small::pushed(ui, shapes));
    }
    if crate::layermenu::combines(&l) {
        let shapes = s.picked.iter().copied().chain(s.chosen).collect::<std::collections::BTreeSet<_>>();
        let shapes = shapes.into_iter().filter(|&k| s.scene.layers.get(k).is_some_and(|l| crate::layermenu::combines(l))).count();
        ui.add_enabled_ui(shapes >= 2, |ui| {
            ui.menu_button("Combine Shapes", |ui| {
                for (operation, label) in [("unite", "Unite"), ("subtract", "Subtract (top shape cuts the ones below)"), ("intersect", "Intersect"), ("exclude", "Exclude Overlap")] {
                    if item(ui, label, true) {
                        crate::layermenu::combine_shapes(s, operation);
                    }
                }
            });
        })
        .response
        .on_disabled_hover_text("Select two or more shape layers to combine them.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's report: a locked Scale dragged in the Timeline through
    /// nought to its mirror image and back -- every axis comes with it, kept
    /// or keyed, in the proportion it was in.
    #[test]
    fn a_locked_scale_follows_through_nought_in_the_timeline() {
        for keyed in [false, true] {
            let mut s = State::for_tests();
            s.change(|scene| {
                let mut l = Layer::new();
                l.duration = 60.0;
                l.three_d = true;
                l.lock_scale = true;
                l.scale_ratio = 0.5;
                for (q, v) in [(slot::SCALE_X, 1.0), (slot::SCALE_Y, 0.5), (slot::SCALE_Z, 1.5)] {
                    l.p[q] = wavy_core::project::Property::with_base(v);
                    if keyed {
                        l.p[q].keys.edit(|list| wavy_core::keys::set(list, 0.0, v));
                    }
                }
                scene.layers = vec![Arc::new(l)];
            });
            let all = |s: &State| [slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z].map(|q| Frames::new(&s.scene).value(0, q as i32, 0.0));
            for y in [0.25, 0.0, -0.57, 0.0, 0.8] {
                set_linked(&mut s, 0, slot::SCALE_Y, y, 0.0);
                let (got, want) = (all(&s), [y * 2.0, y, y * 3.0]);
                assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9), "keyed {keyed}, Y at {y}: {got:?}, not {want:?}");
            }
        }
    }

    /// Shift-snapping: caught on a marker, the playhead (when it counts) and
    /// the Main's last frame; left alone out of reach.
    #[test]
    fn frames_caught_on_markers_the_playhead_and_the_end() {
        let mut scene = Scene::default();
        scene.frames = 100;
        scene.frame = 50.0;
        scene.markers.push(wavy_core::project::Marker { frame: 30.0, label: Wtf8::new(), beat: false, ..Default::default() });
        let none = std::collections::BTreeSet::new();
        assert_eq!(snap_frame(&scene, 32.0, true, &none, 4.0), 30.0);
        assert_eq!(snap_frame(&scene, 52.5, true, &none, 4.0), 50.0);
        assert_eq!(snap_frame(&scene, 52.5, false, &none, 4.0), 52.5);
        assert_eq!(snap_frame(&scene, 97.0, false, &none, 4.0), 99.0);
        assert_eq!(snap_frame(&scene, 70.0, true, &none, 4.0), 70.0);
    }

    /// Reset on the Transform heading: every value as a new layer of that kind
    /// has it, a locked scale's too, a key where one is animated; one step.
    #[test]
    fn a_transform_is_reset_as_a_new_layer_has_it() {
        let mut s = State::for_tests();
        s.change(|scene| {
            (scene.width, scene.height, scene.frame) = (1000, 500, 10.0);
            scene.layers.clear();
            edit::add_layer(scene, "rect", &Wtf8::new());
            edit::add_layer(scene, "camera", &Wtf8::new());
            for l in &mut scene.layers {
                let l = Arc::make_mut(l);
                for p in [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::SCALE_X, slot::SCALE_Y, slot::ROTATION, slot::OPACITY] {
                    l.p[p].base = 0.25;
                }
                (l.lock_scale, l.scale_ratio) = (true, 0.5);
                l.p[slot::CAMERA_ZOOM].base = 800.0;
                l.p[slot::ROTATION].keys.edit(|list| wavy_core::keys::set(list, 0.0, 90.0));
            }
        });
        let before = s.scene.clone();
        let of = |s: &State, i: usize, p: usize| s.scene.layers[i].p[p].keyed_at(10.0);
        for i in 0..2 {
            reset_transform(&mut s, i);
            let back = if s.scene.layers[i].kind == "camera" { -800.0 } else { 0.0 };
            let got = [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::SCALE_X, slot::SCALE_Y, slot::ROTATION, slot::OPACITY].map(|p| of(&s, i, p));
            assert_eq!(got, [500.0, 250.0, back, 1.0, 1.0, 0.0, 1.0]);
            assert_eq!(s.scene.layers[i].p[slot::ROTATION].keys.keys().len(), 2, "a key at the playhead, the one there was kept");
            assert_eq!(s.scene.layers[i].scale_ratio, 1.0);
            s.undo();
            assert_eq!(wavy_core::project::write_project(&s.scene, true), wavy_core::project::write_project(&before, true));
        }
    }

    /// The time navigator: an end dragged shows less of the time, the bar
    /// dragged goes along it, and neither leaves the Main.
    #[test]
    fn the_time_navigator_zooms_and_goes_along() {
        use crate::params::testing::{button, moved, Bench};
        let mut s = State::for_tests();
        let (frames, span) = (300.0, 600.0);
        let fit = span / frames as f32;
        (s.timeline.zoom, s.timeline.first) = (fit, 0.0);
        let rail = Rect::from_min_max(Pos2::new(20.0, 10.0), Pos2::new(320.0, 24.0));
        let mut bench = Bench::new();
        let mut drag = |s: &mut State, from: f32, to: f32| {
            for events in [vec![moved(from, 17.0)], vec![button(from, 17.0, true)], vec![moved((from + to) / 2.0, 17.0)], vec![moved(to, 17.0)], vec![button(to, 17.0, false)], vec![moved(200.0, 200.0)]] {
                bench.frame(events, |ui| navigator(ui, s, rail, (frames, span, fit)));
            }
            (s.timeline.first, f64::from(span / s.timeline.zoom))
        };
        let near = |a: (f64, f64), b: (f64, f64)| assert!((a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5, "{a:?}, not {b:?}");
        near(drag(&mut s, 320.0, 170.0), (0.0, 150.0));
        near(drag(&mut s, 95.0, 145.0), (50.0, 150.0));
        near(drag(&mut s, 70.0, 120.0), (100.0, 100.0));
        near(drag(&mut s, 170.0, 900.0), (200.0, 100.0));
        near(drag(&mut s, 220.0, -400.0), (0.0, 300.0));
    }

    /// In a Timeline narrower than its columns none is laid over another: the
    /// last ones are cut off, and nothing past the cut is taken hold of.
    #[test]
    fn a_narrow_timeline_cuts_its_last_columns_off() {
        for shown in [240.0, 387.0, 430.0, 546.0] {
            let cols = Cols::new(0.0, shown, Widths::default());
            let lefts = [cols.label(), cols.hide(), cols.no() + 50.0, cols.parent(), cols.blend(), cols.matte(), cols.after(), cols.switch(Switch::Tuck)];
            assert!(lefts.windows(2).all(|w| w[0] <= w[1]), "{shown}: {lefts:?}");
            assert_eq!(cols.edge(), shown);
            assert_eq!(cols.rule_at(shown + 20.0, true), None, "{shown}");
            assert_eq!(switch_at(cols, shown + 1.0), None, "{shown}");
        }
        // On a phone a layer's arrow, its eye and its name are all there is of them.
        let cols = Cols::names(0.0, 130.0);
        assert_eq!((cols.edge(), cols.parent()), (130.0, 130.0));
        assert!(cols.arrow() < cols.switch(Switch::Hide) && cols.switch(Switch::Hide) < cols.no() && cols.no() < 60.0);
        let mut seen: Vec<Switch> = (0..220).filter_map(|x| switch_at(cols, x as f32)).collect();
        seen.dedup();
        assert_eq!(seen, [Switch::Hide]);
        assert!((0..130).all(|x| !cols.on_arrow(x as f32) || switch_at(cols, x as f32).is_none()), "one touch does one thing");
    }

    /// A layer's switches stand in two groups, sixteen pixels each: eye, sound,
    /// solo and lock before its name, tuck, 3D and motion blur after all else --
    /// each named by its heading and turned where it is drawn, the room beside
    /// them turning nothing.
    #[test]
    fn a_layers_switches_stand_in_two_groups() {
        use Switch::*;
        let mut w = Window::new();
        let cols = Cols::new(0.0, 546.0, Widths::default());
        let (before, after) = ([Hide, Audio, Isolate, Lock], [Tuck, Three, Blur]);
        for group in [&before[..], &after[..]] {
            for (n, &switch) in group.iter().enumerate() {
                let middle = cols.switch(switch);
                assert_eq!(middle, cols.switch(group[0]) + 16.0 * n as f32);
                assert!([-7.9, 0.0, 7.9].iter().all(|d| switch_at(cols, middle + d) == Some(switch)), "{switch:?}");
                assert!(cell_tip(&w.s, cols, Pos2::new(middle, 5.0), true, None).is_some(), "{switch:?} has no name");
            }
        }
        assert_eq!(cols.switch(Hide), 8.0);
        // Past each group nothing is turned: the arrow, the matte's inverting,
        // and the column's own edge, that a press takes hold of.
        assert!([cols.arrow(), cols.label(), cols.after() - 11.0, cols.after() + 3.0, cols.edge() - 2.0].iter().all(|&x| switch_at(cols, x).is_none()));
        assert_eq!(cols.rule_at(cols.edge() - 2.0, false), Some(Rule::Edge));

        // Pressed on a layer with sound: each turns its own.
        w.s.change(|scene| Arc::make_mut(&mut scene.layers[1]).kind = "video".into());
        w.frame(Vec::new());
        let all = [Hide, Audio, Isolate, Lock, Tuck, Three, Blur];
        let now = |w: &Window, i: usize| all.map(|switch| shown_on(&w.s.scene, i, switch));
        for (n, &switch) in all.iter().enumerate().filter(|&(_, &s)| s != Lock) {
            let was = now(&w, 1);
            let at = w.at(cols.switch(switch), 1);
            w.drag(at, &[]);
            let is = now(&w, 1);
            assert!((0..all.len()).all(|k| (is[k] != was[k]) == (k == n)), "{switch:?}: {was:?} {is:?}");
        }
        // One without says nothing of a sound, and keeps what it is set to.
        let was = w.s.scene.layers[0].audio_enabled;
        let at = w.at(cols.switch(Audio), 0);
        w.drag(at, &[]);
        assert_eq!(w.s.scene.layers[0].audio_enabled, was);
        let tip = |w: &Window, i: usize| cell_tip(&w.s, cols, Pos2::new(cols.switch(Audio), 5.0), false, Some(&Row::Layer(i))).map(|(tip, _)| tip);
        assert_eq!((tip(&w, 0), tip(&w, 1)), (None, Some("Unmute Audio")));
        // In a phone's Graph Editor there is one of them: the eye, and for a sound whether it
        // is heard. (Over the bars: finger.rs.)
        let _phone = small::Phone::new();
        w.s.timeline.graph = true;
        w.s.change(|scene| Arc::make_mut(&mut scene.layers[2]).kind = "audio".into());
        w.frame(Vec::new());
        let one = Cols::names(0.0, 130.0).switch(Hide);
        for (i, switch) in [(1, Hide), (2, Audio)] {
            let was = now(&w, i);
            let at = w.at(one, i);
            w.drag(at, &[]);
            let is = now(&w, i);
            assert!(all.iter().enumerate().all(|(k, &s)| (is[k] != was[k]) == (s == switch)), "{switch:?}: {was:?} {is:?}");
        }
    }

    /// A Layer Struktur's sound switch, among its eye, solo and lock, is that of
    /// all it holds: off, all of it is silent; and one that holds no sound has
    /// none.
    #[test]
    fn a_structures_sound_switch_reaches_what_it_holds() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            for _ in 0..4 {
                edit::add_layer(scene, "rect", &Wtf8::new());
            }
            for (i, kind) in [(1, "video"), (2, "audio")] {
                Arc::make_mut(&mut scene.layers[i]).kind = kind.into();
            }
            edit::wrap_in_structure(scene, &[1, 2, 3], &Wtf8::new()).expect("a structure round them");
        });
        let at = s.scene.layers.iter().position(|l| l.is_structure()).expect("the structure");
        let on = |s: &State| s.scene.layers.iter().filter(|l| matches!(l.kind.as_bytes(), b"video" | b"audio")).map(|l| l.audio_enabled).collect::<Vec<_>>();
        assert!(has_sound(&s.scene, at) && shown_on(&s.scene, at, Switch::Audio));
        assert!(turn(&mut s.scene, at, Switch::Audio, false));
        assert_eq!((on(&s), shown_on(&s.scene, at, Switch::Audio)), (vec![false, false], false));
        assert!(!turn(&mut s.scene, at, Switch::Audio, false), "off already");
        assert!(turn(&mut s.scene, at, Switch::Audio, true));
        assert_eq!((on(&s), shown_on(&s.scene, at, Switch::Audio)), (vec![true, true], true));
        for l in &mut s.scene.layers {
            if matches!(l.kind.as_bytes(), b"video" | b"audio") {
                Arc::make_mut(l).kind = "rect".into();
            }
        }
        assert!(!has_sound(&s.scene, at) && !turn(&mut s.scene, at, Switch::Audio, false));
    }

    /// The columns' rules dragged keep to their limits: the number never comes
    /// over the label, and the matte's cell never under the switches after it.
    #[test]
    fn the_columns_rules_keep_to_their_limits() {
        let mut widths = Widths::default();
        let mut w = 546.0;
        for (rule, x) in [(Rule::Hide, 0.0), (Rule::No, 0.0), (Rule::Link, 900.0), (Rule::Matte, 900.0), (Rule::Blend, 900.0), (Rule::Edge, 0.0)] {
            widths.drag(rule, x, &mut w, 1200.0);
            let cols = Cols::new(0.0, w, widths);
            let lefts = [cols.label() + 8.0, cols.hide(), cols.no(), cols.parent(), cols.blend(), cols.matte(), cols.after()];
            assert!(lefts.windows(2).all(|w| w[0] <= w[1]), "{rule:?}: {lefts:?}");
            assert_eq!(cols.after() + APART + 8.0, cols.switch(Switch::Tuck));
        }
    }

    /// Classic's headings have After Effects' lines between them: one from each
    /// column to the next, in the gap between the cells below it and where the
    /// pointer takes hold of that column -- and no name runs into one, however
    /// narrow its column is dragged.
    #[test]
    fn a_line_stands_between_each_two_of_classics_headings() {
        let _look = theme::wear(theme::Look::Classic);
        let cols = Cols::new(0.0, 546.0, Widths::default());
        let square = SWITCH / 2.0 - 1.0;
        let number = (cols.hide() + cols.no()) / 2.0;
        let (parent, matte) = (cols.parent_cell(0.0), cols.matte_cell(0.0));
        let gaps = [
            (cols.switch(Switch::Lock) + square, cols.arrow() - 2.5),
            (cols.label() + 5.0, number - 7.0),
            (number + 7.0, cols.no() + 6.0),
            (cols.parent() - 2.0, parent.left()),
            (parent.right(), cols.blend() + 2.0),
            (cols.matte() - 2.0, matte.left()),
            (cols.after() - 4.0, cols.switch(Switch::Tuck) - square),
        ];
        let lines = cols.dividers();
        for (x, (from, to)) in lines.into_iter().zip(gaps) {
            assert!(from <= x - 1.0 && x + 2.0 <= to, "{x} is not between {from} and {to}");
        }
        assert_eq!(lines.map(|x| cols.rule_at(x + 0.5, true)), [None, Some(Rule::Hide), Some(Rule::No), Some(Rule::Link), Some(Rule::Blend), Some(Rule::Matte), None]);

        // As they are drawn: the lines' lefts, and how far each heading's words show.
        let headings = |w: &mut Window| {
            let mut out = (Vec::new(), Vec::new());
            let all = w.drawn(Vec::new(), 400.0);
            let bar = w.full.top() + title_high(&w.s);
            for one in all.iter().filter(|s| s.shape.visual_bounding_rect().top() >= bar && s.shape.visual_bounding_rect().bottom() <= bar + RULER()) {
                match &one.shape {
                    egui::Shape::Rect(r) if r.fill == Color32::from_rgb(0x1E, 0x1E, 0x1E) && r.rect.width() == 1.0 => out.0.push(r.rect.left() - w.full.left()),
                    egui::Shape::Text(t) => out.1.push((t.galley.text().to_string(), t.visual_bounding_rect().intersect(one.clip_rect).translate(-w.full.left_top().to_vec2()))),
                    _ => {}
                }
            }
            out
        };
        let mut w = Window::new();
        assert_eq!(headings(&mut w).0, lines);
        let mut wide = 546.0;
        for (rule, x) in [(Rule::Hide, 0.0), (Rule::No, 0.0), (Rule::Link, 900.0), (Rule::Matte, 900.0), (Rule::Blend, 900.0), (Rule::Edge, 0.0)] {
            w.s.timeline.widths.drag(rule, x, &mut wide, 1200.0);
            w.s.timeline.label_width = Some(wide);
            let (lines, words) = headings(&mut w);
            assert_eq!(lines.len(), 7, "{rule:?}");
            for name in ["#", "Mode", "TrkMat"] {
                let (_, at) = words.iter().find(|(word, _)| word == name).unwrap_or_else(|| panic!("no {name}"));
                assert!(at.width() > 4.0 && lines.iter().all(|x| at.right() < x - 1.0 || at.left() > x + 2.0), "{rule:?}: {name} at {at:?}, the lines at {lines:?}");
            }
            for (name, at) in &words {
                assert!(lines.iter().all(|x| at.right() < x - 1.0 || at.left() > x + 2.0) || at.left() > wide, "{rule:?}: {name} at {at:?}, the lines at {lines:?}");
            }
        }
        // On a phone they are pictures, and in the Graph Editor there is one heading.
        let _phone = small::Phone::new();
        let mut w = Window::new();
        for (graph, headed) in [(false, vec![]), (true, vec!["Layers"])] {
            w.s.timeline.graph = graph;
            w.frame(Vec::new());
            let (lines, words) = headings(&mut w);
            let named: Vec<&str> = words.iter().filter(|(_, at)| at.right() < 118.0).map(|(word, _)| word.as_str()).collect();
            assert!(lines.is_empty() && named == headed, "{lines:?} {words:?}");
        }
    }

    /// The timeline in a window wide enough for all its columns: three shape
    /// layers, one row each. (finger.rs has one as wide as a phone.)
    pub(super) struct Window {
        pub ctx: egui::Context,
        time: f64,
        wide: f32,
        pub full: Rect,
        pub s: State,
    }

    impl Window {
        fn new() -> Window {
            Window::of(1200.0)
        }

        pub fn of(wide: f32) -> Window {
            let mut s = State::for_tests();
            s.change(|scene| {
                scene.layers.clear();
                for _ in 0..3 {
                    edit::add_layer(scene, "rect", &Wtf8::new());
                }
                for l in &mut scene.layers {
                    Arc::make_mut(l).expanded = false;
                }
            });
            s.picked.clear();
            s.chosen = None;
            let mut w = Window { ctx: egui::Context::default(), time: 0.0, wide, full: Rect::NOTHING, s };
            w.frame(Vec::new());
            w
        }

        /// A frame with these keys held from it on (till another says).
        fn frame_with(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
            self.frame(std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect());
        }

        pub fn frame(&mut self, events: Vec<egui::Event>) {
            self.shown(events, 400.0);
        }

        /// A frame in a window this tall: the words it shows, and where.
        pub fn shown(&mut self, events: Vec<egui::Event>, tall: f32) -> Vec<(String, Rect)> {
            fn words(shape: &egui::Shape, into: &mut Vec<(String, Rect)>) {
                match shape {
                    egui::Shape::Text(t) => into.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                    egui::Shape::Vec(all) => all.iter().for_each(|s| words(s, into)),
                    _ => {}
                }
            }
            let mut all = Vec::new();
            for s in self.drawn(events, tall) {
                let mut here = Vec::new();
                words(&s.shape, &mut here);
                all.extend(here.into_iter().filter(|(_, at)| at.intersects(s.clip_rect)));
            }
            all
        }

        /// A frame in a window this tall: all it draws.
        pub fn drawn(&mut self, events: Vec<egui::Event>, tall: f32) -> Vec<egui::epaint::ClippedShape> {
            self.time += 1.0 / 30.0;
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.wide, tall));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (s, full) = (&mut self.s, &mut self.full);
            let out = self.ctx.run_ui(input, |ui| {
                *full = ui.available_rect_before_wrap();
                show(ui, s);
            });
            let mut out = out;
            out.textures_delta.clear();
            out.shapes
        }

        /// The middle of layer `i`'s row, `x` from its left.
        pub fn at(&self, x: f32, i: usize) -> Pos2 {
            Pos2::new(self.full.left() + x, self.full.top() + title_high(&self.s) + RULER() + ROW() * (i as f32 + 0.5))
        }

        /// Pressed at `from`, taken through `through`, let go at the last.
        pub fn drag(&mut self, from: Pos2, through: &[Pos2]) {
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            for &p in through {
                self.frame(vec![egui::Event::PointerMoved(p)]);
                self.frame(Vec::new());
            }
            let last = through.last().copied().unwrap_or(from);
            self.frame(vec![button(last, false)]);
            self.frame(Vec::new());
        }
    }

    /// Two fingers on the bars: what was under each stays under it, and nothing is taken hold
    /// of or chosen.
    #[test]
    fn two_fingers_hold_the_time_they_are_on() {
        use egui::{Event, TouchPhase};
        for (graph, name) in [(false, "bars"), (true, "graph")] {
            let mut w = Window::new();
            if graph {
                w.s.chosen = Some(0);
                w.s.timeline.graph = true;
                w.frame(Vec::new());
            }
            let (chosen, starts) = (w.s.chosen, w.s.scene.layers.iter().map(|l| l.start).collect::<Vec<_>>());
            let (area, ..) = w.s.timeline.time_map.expect("laid out");
            let y = area.top() + 70.0;
            let touch = |id: u64, phase: TouchPhase, x: f32, y: f32| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos: Pos2::new(x, y), force: None };
            let under = |w: &Window, x: f32| {
                let (_, origin, first, per) = w.s.timeline.time_map.unwrap();
                first + f64::from((x - origin) / per)
            };
            let (a, b) = (area.left() + 300.0, area.left() + 400.0);
            w.frame(vec![Event::PointerMoved(Pos2::new(a, y))]);
            w.frame(vec![touch(1, TouchPhase::Start, a, y), touch(2, TouchPhase::Start, b, y), Event::PointerMoved(Pos2::new((a + b) / 2.0, y))]);
            let held = [under(&w, a), under(&w, b)];
            let (mut to, mut other) = (a, b);
            for _ in 0..10 {
                (to, other) = (to - 8.0, other + 14.0);
                w.frame(vec![touch(1, TouchPhase::Move, to, y), touch(2, TouchPhase::Move, other, y), Event::PointerMoved(Pos2::new((to + other) / 2.0, y))]);
            }
            w.frame(Vec::new());
            let now = [under(&w, to), under(&w, other)];
            assert!(held.iter().zip(now).all(|(h, n)| (h - n).abs() < 0.6), "{name}: {held:?} was under them, {now:?} is");
            w.frame(vec![touch(1, TouchPhase::End, to, y), touch(2, TouchPhase::End, other, y), Event::PointerGone]);
            w.frame(Vec::new());
            assert_eq!((w.s.chosen, w.s.scene.layers.iter().map(|l| l.start).collect::<Vec<_>>()), (chosen, starts), "{name}");
        }
    }

    /// After Effects' expression field: Alt+click on Rotation's keyframe icon puts
    /// an expression on, its row under the property, its text selected; what
    /// is typed takes its place and goes on with Ctrl+Enter, one step to undo;
    /// a click into the field writes there too; Escape leaves it as it was; a
    /// mistake is said on a line of its own; Alt+click again takes it off.
    #[test]
    fn expressions_are_written_in_their_row() {
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
        });
        w.frame(Vec::new());
        let rotation = |s: &State| String::from_utf16_lossy(s.scene.layers[0].p[slot::ROTATION].expression.text());
        let expression_row = |s: &State| rows_of(s).into_iter().position(|r| matches!(&r, Row::Expression(e) if e.layer == 0 && e.axes == [slot::ROTATION]));
        let steps = w.s.history.steps().0;
        crate::exprfield::alt_click(&mut w.s, 0, &[slot::ROTATION]);
        assert_eq!(rotation(&w.s), "value");
        w.frame(Vec::new());
        w.frame(Vec::new());
        assert!(expression_row(&w.s).is_some(), "its row under Rotation");
        // Typed over the selected text, put on with Ctrl+Enter.
        w.frame(vec![egui::Event::Text("time * 90".into())]);
        assert_eq!(w.s.timeline.expression.as_ref().map(|x| x.text.as_str()), Some("time * 90"));
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: ctrl };
        w.frame_with(vec![enter], ctrl);
        w.frame_with(Vec::new(), egui::Modifiers::NONE);
        assert_eq!(rotation(&w.s), "time * 90");
        assert!(w.s.timeline.expression.is_none());
        assert_eq!(w.s.history.steps().0, steps + 2, "putting it on and writing it: two steps");
        w.s.undo();
        assert_eq!(rotation(&w.s), "value");
        w.s.redo();
        // Clicked into: written there; Escape leaves it as it was.
        w.frame(Vec::new());
        let rows = rows_of(&w.s);
        let (tops, _) = tops_of(&rows);
        let r = expression_row(&w.s).expect("the row");
        // The label column as wide as it is in a window this size.
        let label = w.s.timeline.label_width.unwrap_or(546.0);
        let inside = Pos2::new(w.full.left() + label + 80.0, w.full.top() + TABS + CONTROLS + RULER() + tops[r] + 9.0);
        w.frame(vec![egui::Event::PointerMoved(inside)]);
        w.frame(vec![egui::Event::PointerButton { pos: inside, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        w.frame(vec![egui::Event::PointerButton { pos: inside, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        assert!(w.s.timeline.expression.is_some(), "a click writes in the field");
        w.frame(vec![egui::Event::Text(" + 1".into())]);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        w.frame(vec![escape]);
        w.frame(Vec::new());
        assert_eq!(rotation(&w.s), "time * 90");
        assert!(w.s.timeline.expression.is_none());
        // A mistake, said under it.
        w.s.change(|scene| edit::set_expression(scene, 0, slot::ROTATION, "wiggle(2, "));
        w.frame(Vec::new());
        w.frame(Vec::new());
        let wrong = rows_of(&w.s).into_iter().find_map(|r| match r {
            Row::Expression(e) => e.wrong,
            _ => None,
        });
        assert!(wrong.is_some(), "the mistake said");
        // Switched off (=): its row stays, to be switched on again.
        w.s.change(|scene| {
            edit::set_expression(scene, 0, slot::ROTATION, "time * 90");
            Arc::make_mut(&mut scene.layers[0]).p[slot::ROTATION].expression_on = false;
        });
        w.frame(Vec::new());
        assert!(expression_row(&w.s).is_some(), "a switched-off expression keeps its row");
        // The pick whip from the row: what reads another property put in the
        // text where its cursor is.
        let e = rows_of(&w.s).into_iter().find_map(|r| match r {
            Row::Expression(e) => Some(e),
            _ => None,
        });
        let to = PropertyRow { layer: 1, name: "Rotation".into(), axes: vec![slot::ROTATION], name_left: 0.0, guides: 0, keys: Keys::Numbers };
        let ctx = w.ctx.clone();
        crate::exprfield::whip_into(&ctx, &mut w.s, &e.expect("the row"), &to);
        let name = w.s.scene.layers[1].name.to_string();
        assert_eq!(w.s.timeline.expression.as_ref().map(|x| x.text.clone()), Some(format!("time * 90thisComp.layer(\"{name}\").transform.rotation")));
        w.s.timeline.expression = None;
        // Alt+click again: taken off, and its row with it.
        crate::exprfield::alt_click(&mut w.s, 0, &[slot::ROTATION]);
        assert!(rotation(&w.s).is_empty() && expression_row(&w.s).is_none());
    }

    /// Fill and Stroke Options: a shape's fill made a linear gradient (white to
    /// black, across it), then radial keeping its stops, solid, and none; its
    /// stroke a gradient too, wide enough to show. The bar draws them.
    #[test]
    fn fill_and_stroke_options_make_gradients() {
        use wavy_render::shapegradient::{self as sg, LINEAR, RADIAL, SOLID};
        let mut w = Window::new();
        w.s.chosen = Some(0);
        set_look(&mut w.s, 0, false, LINEAR);
        let g = sg::gradient_of(&w.s.scene.layers[0], false).expect("a gradient fill");
        assert_eq!((g.kind, g.stops.len()), (LINEAR, 2));
        assert!(sg::point_curve(false, true, 0).to_string().len() > 0 && w.s.scene.layers[0].find_extra(&sg::point_curve(false, true, 0)).is_some());
        let mut stops = g.stops.clone();
        stops[0].rgba = [1.0, 0.0, 0.0, 1.0];
        sg::set_gradient(std::sync::Arc::make_mut(&mut w.s.scene.layers[0]), false, Some(&sg::ShapeGradient { kind: LINEAR, stops }));
        set_look(&mut w.s, 0, false, RADIAL);
        let g = sg::gradient_of(&w.s.scene.layers[0], false).unwrap();
        assert_eq!((g.kind, g.stops[0].rgba), (RADIAL, [1.0, 0.0, 0.0, 1.0]), "its stops kept");
        set_look(&mut w.s, 0, true, LINEAR);
        assert!(w.s.scene.layers[0].stroke_width > 0.0 && sg::gradient_of(&w.s.scene.layers[0], true).is_some());
        w.frame(Vec::new());
        w.frame(Vec::new());
        set_look(&mut w.s, 0, false, SOLID);
        assert!(sg::gradient_of(&w.s.scene.layers[0], false).is_none() && w.s.scene.layers[0].shape_fill);
        set_look(&mut w.s, 0, false, -1);
        assert!(!w.s.scene.layers[0].shape_fill);
        // Each choice one step to undo.
        assert!(w.s.history.steps().0 >= 5);
    }

    /// A text's stroke from the bar (timelineTextStroke): the stroke chosen
    /// in Character takes the colour and the width; a text with none gets
    /// one outside -- 4 px from a colour, as wide as typed from a width --
    /// and a stroke kept the old way is the first, with Character shut.
    #[test]
    fn the_bar_sets_a_texts_chosen_stroke() {
        use crate::character::{colour_stroke, widen_stroke};
        use wavy_core::project::TextStroke;
        let text = || {
            let mut l = Layer::new();
            l.kind = "text".into();
            l
        };
        let (red, blue) = (Color::from_str("#ff0000"), Color::from_str("#0000ff"));
        let mut l = text();
        assert_eq!(colour_stroke(&mut l, None, red), Some(0));
        assert_eq!(l.text_strokes, vec![TextStroke { width: 4.0, color: red, mode: 1, join: 0 }]);
        assert_eq!((l.stroke_width, l.stroke_color, l.stroke_mode), (4.0, red, 1), "the old fields in step");
        l.text_strokes.push(TextStroke { width: 8.0, ..TextStroke::default() });
        assert_eq!(colour_stroke(&mut l, Some(1), blue), None);
        assert_eq!(widen_stroke(&mut l, Some(1), 12.0), None);
        assert_eq!((l.text_strokes[0].color, l.text_strokes[1].color, l.text_strokes[1].width), (red, blue, 12.0), "the second chosen, the second set");
        assert_eq!(l.stroke_width, 4.0, "the old fields follow the first");
        let mut bare = text();
        assert_eq!(widen_stroke(&mut bare, None, 0.0), None);
        assert!(bare.text_strokes.is_empty(), "nought adds none");
        bare.stroke_color = blue;
        assert_eq!(widen_stroke(&mut bare, None, 6.0), Some(0));
        assert_eq!((bare.text_strokes[0].width, bare.text_strokes[0].color, bare.text_strokes[0].mode), (6.0, blue, 1));
        // A stroke kept the old way, Character shut: the bar adopts it.
        let mut w = Window::new();
        {
            let l = Arc::make_mut(&mut w.s.scene.layers[0]);
            l.kind = "text".into();
            l.text = "Hi".into();
            (l.stroke_width, l.stroke_color, l.stroke_mode) = (7.0, red, 0);
        }
        w.s.chosen = Some(0);
        w.frame(Vec::new());
        assert_eq!(w.s.scene.layers[0].text_strokes, vec![TextStroke { width: 7.0, color: red, mode: 0, join: 0 }]);
    }

    /// An instance's Essential Properties: under their heading, the
    /// template's values until the keyframe icon makes them the instance's own,
    /// keyed in its own time.
    #[test]
    fn an_instance_shows_its_essential_properties_and_keys_its_own() {
        use wavy_core::essential;
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.chosen = Some(2);
        w.s.picked.clear();
        w.s.group_layers("Box", false, false);
        let t = w.s.scene.layers.iter().position(|l| l.kind == "group").expect("the group");
        let inner = essential::contents(&w.s.scene, t)[0];
        let fade = crate::essential::with_control(&mut w.s, t, inner, "property", &[slot::OPACITY]);
        w.s.chosen = Some(t);
        crate::essential::create_instance_of_chosen(&mut w.s);
        let i = w.s.chosen.expect("the instance");
        w.s.change(|scene| Arc::make_mut(&mut scene.layers[i]).expanded = true);
        w.frame(Vec::new());
        let rows = rows_of(&w.s);
        assert!(rows.iter().any(|r| matches!(r, Row::Group(at, 15, _) if *at == i)), "{rows:?}");
        let row = rows.iter().find_map(|r| match r {
            Row::Property(p) if p.layer == i && matches!(p.keys, Keys::Essential(_)) => Some(p.clone()),
            _ => None,
        });
        let row = row.expect("the fade's row");
        assert!(row.axes.is_empty(), "following its template");
        assert_eq!(row.name, "Opacity");
        // The keyframe icon: its own curve, keyed where the playhead is.
        w.s.history.checkpoint(&w.s.scene);
        assert!(sweep_row(&mut w.s, &row, true, true));
        assert!(essential::is_own(&w.s.scene.layers[i], &fade));
        let rows = rows_of(&w.s);
        let own = rows.iter().find_map(|r| match r {
            Row::Property(p) if p.layer == i && matches!(p.keys, Keys::Essential(_)) => Some(p.clone()),
            _ => None,
        });
        let own = own.expect("the row");
        assert_eq!(own.axes.len(), 1);
        assert_eq!(w.s.scene.layers[i].at(own.axes[0]).map(|c| c.keys.len()), Some(1));
        assert!(crate::timelinerows::percent(&w.s.scene.layers[i], own.axes[0]), "shown as the opacity it stands for");
        w.frame(Vec::new());
    }

    /// Renamed on a phone, a layer's name is typed anew over what it was; on a computer the
    /// cursor stands at its end.
    #[test]
    fn a_name_is_typed_anew_on_a_phone() {
        for phone in [false, true] {
            let _phone = phone.then(small::Phone::new);
            let mut w = Window::new();
            let was = w.s.scene.layers[1].name.to_string();
            w.s.timeline.renaming = Some((1, was.clone()));
            for _ in 0..3 {
                w.frame(Vec::new());
            }
            w.frame(vec![egui::Event::Text("Baru".into())]);
            w.frame(vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            w.frame(Vec::new());
            assert!(w.s.timeline.renaming.is_none());
            assert_eq!(w.s.scene.layers[1].name.to_string(), if phone { "Baru".into() } else { format!("{was}Baru") });
        }
    }

    /// A layer's menu begins with its name and an Additional Transform under
    /// it, its shortcuts end in one line at the right, and only a video has
    /// Time, only a shape Combine Shapes.
    #[test]
    fn a_layers_menu_is_in_order_and_its_shortcuts_in_line() {
        for kind in ["rect", "text", "video"] {
            let mut w = Window::new();
            w.s.change(|scene| Arc::make_mut(&mut scene.layers[1]).kind = kind.into());
            let at = w.at(150.0, 1);
            let right = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
            w.shown(vec![egui::Event::PointerMoved(at)], 900.0);
            w.shown(vec![right(true)], 900.0);
            w.shown(vec![right(false)], 900.0);
            w.shown(Vec::new(), 900.0);
            let words = w.shown(Vec::new(), 900.0);
            let place = |name: &str| words.iter().position(|(t, _)| t == name).map(|k| words[k].1);
            let rename = place("Rename Layer\u{2026}").expect("the menu");
            let below: Vec<f32> = ["Add Additional Transform", "Cut", "Delete", "Copy Effects", "Split at Playhead", "Pre-compose / Group Layers\u{2026}", "Frame in Viewer", "Arrange", "Label"]
                .iter()
                .map(|n| place(n).unwrap_or_else(|| panic!("{n} in {kind}'s menu")).top())
                .collect();
            assert!(rename.top() < below[0] && below[0] - rename.top() < 30.0, "right under the name");
            assert!(below.windows(2).all(|p| p[0] < p[1]), "{below:?}");
            let ends = ["Enter", "Ctrl+X", "Ctrl+Shift+D", "Alt+[", "Ctrl+G"].map(|k| place(k).unwrap_or_else(|| panic!("{k}")).right());
            assert!(ends.iter().all(|x| (x - ends[0]).abs() < 2.0), "{ends:?}");
            assert_eq!(place("Time").is_some(), kind == "video");
            assert_eq!(place("Combine Shapes").is_some(), kind == "rect");
        }
    }

    /// Keyed while an expression drives it, a property takes its own value as
    /// the key, not what the expression makes of it, and keeps the expression
    /// as its keys come off again.
    #[test]
    fn a_key_is_the_propertys_own_value_under_an_expression() {
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
            l.p[slot::ROTATION].base = 5.0;
            edit::set_expression(scene, 0, slot::ROTATION, "value + 100");
        });
        let row = rows_of(&w.s).into_iter().find_map(|r| match r {
            Row::Property(p) if p.axes == [slot::ROTATION] => Some(p),
            _ => None,
        });
        let row = row.expect("the rotation row");
        assert_eq!(Frames::new(&w.s.scene).value(0, slot::ROTATION as i32, 0.0), 105.0);
        assert!(sweep_row(&mut w.s, &row, true, true));
        let p = |s: &State| s.scene.layers[0].p[slot::ROTATION].clone();
        assert_eq!(p(&w.s).keys.keys().iter().map(|k| k.value).collect::<Vec<_>>(), [5.0]);
        assert!(sweep_row(&mut w.s, &row, true, false));
        assert!(p(&w.s).keys.is_empty() && p(&w.s).base == 5.0 && p(&w.s).has_expression());
    }

    /// The keys of a property row take the pointer: a box from the empty
    /// track picks them, a drag moves them in one step, a double click on one
    /// opens its graph, and a click on the empty names lets the layers go.
    #[test]
    fn keys_boxed_dragged_and_opened_on_the_rows() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 30.0, 0.0);
                wavy_core::keys::set(list, 60.0, 90.0);
            });
        });
        w.frame(Vec::new());
        let row = rows_of(&w.s).iter().position(|r| matches!(r, Row::Property(p) if p.axes == [slot::ROTATION])).expect("the rotation row");
        let (tops, _) = tops_of(&rows_of(&w.s));
        let y = TABS + CONTROLS + RULER() + tops[row] + PROP() / 2.0;
        // Where the keys are drawn, found by the press itself.
        let held = |w: &mut Window, x: f32| {
            w.s.keys.clear();
            let at = Pos2::new(w.full.left() + x, w.full.top() + y);
            w.drag(at, &[]);
            !w.s.keys.is_empty()
        };
        let xs: Vec<f32> = (547..1196).step_by(2).map(|x| x as f32).filter(|&x| held(&mut w, x)).collect();
        let first = xs.iter().copied().take_while(|x| x - xs[0] < 30.0).collect::<Vec<_>>();
        let x0 = (first[0] + first[first.len() - 1]) / 2.0;
        let second = xs.iter().copied().filter(|x| *x > x0 + 30.0).collect::<Vec<_>>();
        let x1 = (second[0] + second[second.len() - 1]) / 2.0;
        let per = (x1 - x0) / 30.0;
        let at = |w: &Window, x: f32, dy: f32| Pos2::new(w.full.left() + x, w.full.top() + y + dy);
        // A box round both.
        w.s.keys.clear();
        let (from, to) = (at(&w, x0 - 20.0, -6.0), at(&w, x1 + 20.0, 6.0));
        w.drag(from, &[to]);
        assert_eq!(w.s.keys.len(), 2, "both boxed");
        assert!(w.s.history.top().is_some());
        // Dragged ten frames, together, one step.
        let (from, to) = (at(&w, x1, 0.0), at(&w, x1 + per * 10.0, 0.0));
        w.drag(from, &[at(&w, x1 + per * 5.0, 0.0), to]);
        let frames = |w: &Window| w.s.scene.layers[0].p[slot::ROTATION].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>();
        assert_eq!(frames(&w), [40.0, 70.0]);
        w.s.undo();
        assert_eq!(frames(&w), [30.0, 60.0]);
        // Twice over a key: its graph. (A second apart from the last press.)
        w.time += 1.0;
        let key = at(&w, x0, 0.0);
        w.drag(key, &[]);
        w.drag(key, &[]);
        assert!(w.s.timeline.graph && w.s.timeline.graph_prop == Some((0, slot::ROTATION)));
        w.s.timeline.graph = false;
        // The names' empty space lets the layers go.
        w.time += 1.0;
        Arc::make_mut(&mut w.s.scene.layers[0]).expanded = false;
        w.frame(Vec::new());
        w.s.chosen = Some(0);
        w.s.picked.insert(0);
        let below = tops_of(&rows_of(&w.s)).1 + 12.0;
        let empty = Pos2::new(w.full.left() + 300.0, w.full.top() + TABS + CONTROLS + RULER() + below);
        w.drag(empty, &[]);
        assert!(w.s.picked.is_empty() && w.s.chosen.is_none());
    }

    /// As After Effects has them: whatever a property belongs to, its value begins in the one
    /// column, a heading's Reset and Add too, and no name runs into it. The first Transform is
    /// in its order, each rotation of a layer in depth for itself.
    #[test]
    fn all_values_begin_in_one_column() {
        let _look = theme::wear(theme::Look::Classic);
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            crate::effects::apply_to(l, "Drop Shadow");
            (l.expanded, l.transform_expanded, l.contents_expanded, l.path_expanded, l.extrude_expanded, l.masks_expanded, l.effects_expanded, l.three_d) = (true, true, true, true, true, true, true, true);
            l.masks.push(Json::Object(Default::default()));
            let at = l.add_extra(&Wtf8::from("Drop Shadow/distance"), 5.0);
            l.at_mut(at).expect("made").keys.edit(|list| wavy_core::keys::set(list, 0.0, 5.0));
        });
        let words = w.shown(Vec::new(), 900.0);
        let rows = rows_of(&w.s);
        let (tops, _) = tops_of(&rows);
        let zero = w.full.top() + title_high(&w.s) + RULER();
        let values = w.full.left() + Cols::new(0.0, 546.0, Widths::default()).values();
        let mut seen = std::collections::BTreeSet::new();
        for (row, top) in rows.iter().zip(tops) {
            let line = zero + top..=zero + top + height(row);
            let mut there: Vec<&(String, Rect)> = words.iter().filter(|(_, at)| line.contains(&at.center().y) && at.right() < w.full.left() + 500.0).collect();
            there.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            let (name, first) = match row {
                Row::Property(p) => {
                    seen.insert(p.guides);
                    // (Scale's comes after what holds its numbers together.)
                    (p.name.as_str(), if p.name == "Scale" { params::transform::LINK() } else { 0.0 })
                }
                Row::Group(_, 1, _) => ("Transform", 0.0),
                Row::Group(_, 19, _) => ("Drop Shadow", 0.0),
                _ => continue,
            };
            assert!(there.len() > 1 && there[0].0 == name && there[0].1.right() < values - 3.0, "{name}: {there:?}");
            assert!((there[1].1.left() - values - first).abs() < 1.6, "{name}: {:?} should begin at {values}", there[1]);
            if name == "Anchor Point" {
                // (There, 3.4 times as far from where the names begin as this one is wide.)
                let far = (values - there[0].1.left()) / there[0].1.width();
                assert!((3.2..3.7).contains(&far), "as far from the names as After Effects has them, not {far}");
            }
        }
        assert!(seen.len() > 1, "rows at more than one level: {seen:?}");
        let order: Vec<&str> = rows.iter().filter_map(|r| if let Row::Property(p) = r { Some(p.name.as_str()) } else { None }).take(8).collect();
        assert_eq!(order, ["Anchor Point", "Position", "Scale", "Orientation", "X Rotation", "Y Rotation", "Z Rotation", "Opacity"]);
    }

    /// The values stand under the layers' modes and go along when the columns are dragged, never
    /// so near that the names have no room, nor so far that a line of them has none.
    #[test]
    fn the_values_stand_under_the_modes() {
        let at = |shown: f32, widths: Widths| Cols::new(10.0, shown, widths);
        let usual = at(546.0, Widths::default());
        assert_eq!(usual.values(), usual.blend() + MODE_IN);
        assert_eq!(at(700.0, Widths::default()).values() - usual.values(), 154.0);
        for narrow in [240.0, 430.0, 460.0] {
            assert_eq!(at(narrow, Widths::default()).values(), 10.0 + UNDER + NEAREST, "{narrow}");
        }
        let (mut widths, mut w) = (Widths::default(), 546.0);
        widths.drag(Rule::Link, 300.0, &mut w, 1200.0);
        assert_eq!(at(w, widths).values(), usual.values(), "the names' own column alone");
        for rule in [Rule::Matte, Rule::Blend] {
            widths.drag(rule, 900.0, &mut w, 1200.0);
        }
        let last = at(w, widths);
        assert!(last.blend() > last.values());
        assert_eq!(last.values(), last.edge() - VALUES_TAKE);
    }

    /// An Orientation as After Effects writes it, each angle with a degree sign of its own; one
    /// keyframe icon for the three; an angle pulled past the whole way round begins again; and
    /// Reset lays it back.
    #[test]
    fn an_orientation_is_written_keyed_and_pulled_as_one() {
        let _look = theme::wear(theme::Look::Classic);
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            (l.expanded, l.transform_expanded, l.three_d) = (true, true, true);
        });
        w.s.scene.frame = 10.0;
        let mark = params::decimal_mark();
        let row = |w: &Window| {
            let rows = rows_of(&w.s);
            let r = rows.iter().position(|r| matches!(r, Row::Property(row) if row.axes.contains(&slot::ORIENTATION_X))).expect("its row");
            w.full.top() + title_high(&w.s) + RULER() + tops_of(&rows).0[r] + PROP() / 2.0
        };
        let line = |w: &mut Window| {
            let y = row(w);
            let mut there: Vec<(String, Rect)> = w.shown(Vec::new(), 900.0).into_iter().filter(|(_, at)| (y - 5.0..y + 8.0).contains(&at.center().y) && at.right() < w.full.left() + 500.0).collect();
            there.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            there
        };
        let text = |w: &mut Window| line(w).into_iter().map(|(word, _)| word).collect::<String>().replace(if mark == ',' { ';' } else { ',' }, "|").replace(mark, ".");
        assert_eq!(text(&mut w), "Orientation0.0\u{b0}|0.0\u{b0}|0.0\u{b0}");
        let ink = |w: &mut Window| line(w).iter().find(|(word, _)| word.starts_with("0")).map(|(_, at)| at.center()).expect("its first number");

        // The icon keys the three.
        let keys = |w: &Window| orientation::SLOTS.map(|p| w.s.scene.layers[0].p[p].keys.keys().iter().map(|k| (k.frame as i64, k.value.round() as i64)).collect::<Vec<_>>());
        let icon = Pos2::new(w.full.left() + UNDER + 116.0 - 11.0, row(&w));
        w.time += 1.0;
        w.drag(icon, &[]);
        assert_eq!(keys(&w), [[(10, 0)], [(10, 0)], [(10, 0)]]);
        // Pulled down from nought: from the whole way round.
        w.s.scene.frame = 40.0;
        w.time += 1.0;
        let from = ink(&mut w);
        w.drag(from, &[from - Vec2::new(10.0, 0.0), from - Vec2::new(20.0, 0.0)]);
        let now = w.s.scene.layers[0].keyed_at(slot::ORIENTATION_X, 40.0);
        assert!((330.0..360.0).contains(&now), "{now}");
        let held = keys(&w);
        assert!(held[0].len() == 2 && held[0][1].1 < 0 && held[0][1].1 > -31, "its keys go on from one another: {held:?}");
        assert_eq!(held[1..], [[(10, 0), (40, 0)], [(10, 0), (40, 0)]]);
        assert!(text(&mut w).starts_with(&format!("Orientation{:.1}\u{b0}|0.0", now)), "{}", text(&mut w));
        // What a key says of itself is that angle too.
        let tip = key_tip(&w.s, 0, slot::ORIENTATION_X, 1).expect("its key").replace(mark, ".");
        assert!(tip.contains(&format!("{now:.1}\u{b0}")), "{tip}");

        w.s.change(|scene| edit::set_property(scene, 0, slot::ROTATION_Y, 0.0, 20.0));
        reset_transform(&mut w.s, 0);
        let l = &w.s.scene.layers[0];
        assert!(orientation::SLOTS.iter().chain(&[slot::ROTATION_Y]).all(|&p| l.keyed_at(p, 40.0) == 0.0), "{:?}", keys(&w));
    }

    /// The keys of a property are gone through under its layer's switches, where there are
    /// some: nothing is there before the first, which the keyframe icon puts.
    #[test]
    fn keys_are_gone_through_only_where_there_are_some() {
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            (l.expanded, l.transform_expanded, l.three_d) = (true, true, true);
        });
        w.s.scene.frame = 10.0;
        w.frame(Vec::new());
        let click = |w: &mut Window, p: usize, x: f32| {
            w.time += 1.0;
            let rows = rows_of(&w.s);
            let r = rows.iter().position(|r| matches!(r, Row::Property(row) if row.axes.contains(&p))).expect("its row");
            let at = Pos2::new(w.full.left() + x, w.full.top() + title_high(&w.s) + RULER() + tops_of(&rows).0[r] + PROP() / 2.0);
            w.drag(at, &[]);
        };
        let keys = |w: &Window| [slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION].map(|p| w.s.scene.layers[0].p[p].keys.keys().iter().map(|k| k.frame as i64).collect::<Vec<_>>());
        let steps = w.s.history.steps().0;
        for x in [KEYS, KEYS - 13.0, KEYS + 13.0] {
            click(&mut w, slot::ROTATION_Y, x);
        }
        assert_eq!((keys(&w), w.s.history.steps().0), ([vec![], vec![], vec![]], steps), "nothing there yet");
        // The icon keys this rotation alone, and then there is.
        click(&mut w, slot::ROTATION_Y, UNDER + 116.0 - 11.0);
        assert_eq!(keys(&w), [vec![], vec![10], vec![]]);
        w.s.scene.frame = 40.0;
        click(&mut w, slot::ROTATION_Y, KEYS);
        assert_eq!(keys(&w), [vec![], vec![10, 40], vec![]]);
        click(&mut w, slot::ROTATION_Y, KEYS - 13.0);
        assert_eq!(w.s.scene.frame, 10.0);
        click(&mut w, slot::ROTATION_Y, KEYS + 13.0);
        assert_eq!(w.s.scene.frame, 40.0);
        click(&mut w, slot::ROTATION_Y, KEYS);
        assert_eq!(keys(&w), [vec![], vec![10], vec![]]);
        click(&mut w, slot::ROTATION, KEYS);
        assert_eq!(keys(&w), [vec![], vec![10], vec![]], "the others have none to go through");
    }

    /// A value is typed where it stands, with nothing beside it moved; Tab goes on to the next.
    #[test]
    fn a_value_is_typed_in_its_place_and_tab_goes_on() {
        let _look = theme::wear(theme::Look::Classic);
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            (l.expanded, l.transform_expanded) = (true, true);
            for (p, v) in [(slot::POSITION_X, 960.0), (slot::POSITION_Y, 540.0), (slot::SCALE_X, 1.0), (slot::SCALE_Y, 1.0), (slot::OPACITY, 0.565)] {
                l.p[p].base = v;
            }
            l.lock_scale = false;
        });
        let mark = params::decimal_mark();
        let written = |text: &str| text.replace('.', &mark.to_string());
        let place = |w: &mut Window, number: &str| w.shown(Vec::new(), 400.0).into_iter().find(|(word, _)| *word == written(number)).map(|(_, at)| at);
        let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let (across, down) = (place(&mut w, "960.0").expect("X"), place(&mut w, "540.0").expect("Y"));
        w.drag(across.center(), &[]);
        assert_eq!(place(&mut w, "540.0"), Some(down), "what follows stays where it is");
        let typed = place(&mut w, "960.0").expect("what is typed over");
        assert!((typed.center() - across.center()).length() < 1.1, "{typed:?} for {across:?}");
        let steps = w.s.history.steps().0;
        for (says, then) in [("1920/2+7", egui::Key::Tab), ("+=10", egui::Key::Tab), ("50", egui::Key::Tab), ("25", egui::Key::Enter)] {
            w.frame(vec![egui::Event::Text(says.into())]);
            w.frame(vec![key(then)]);
            for _ in 0..3 {
                w.frame(Vec::new());
            }
        }
        let l = &w.s.scene.layers[0];
        assert_eq!([slot::POSITION_X, slot::POSITION_Y, slot::SCALE_X, slot::SCALE_Y].map(|p| l.p[p].base), [967.0, 550.0, 0.5, 0.25]);
        assert_eq!(w.s.history.steps().0, steps + 4, "a step each");
        // An opacity is written with a place only where it has one.
        assert!(place(&mut w, "56.5").is_some());
        Arc::make_mut(&mut w.s.scene.layers[0]).p[slot::OPACITY].base = 0.5;
        assert!(place(&mut w, "50").is_some() && place(&mut w, "50.0").is_some(), "Opacity, and the Scale's");
    }

    /// A key rested on says its time, its property and value, and its ease.
    #[test]
    fn a_key_tells_what_it_is() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 30.0, 0.0);
                wavy_core::keys::set(list, 45.0, 90.0);
            });
            l.p[slot::OPACITY].keys.edit(|list| wavy_core::keys::set(list, 10.0, 0.5));
        });
        let tip = key_tip(&w.s, 0, slot::ROTATION, 1).expect("a key");
        let mark = crate::params::decimal_mark();
        assert!(tip.starts_with(&format!("00:00:01:15   Rotation 0x+90{mark}0\u{b0}   ")), "{tip}");
        let tip = key_tip(&w.s, 0, slot::OPACITY, 0).expect("a key");
        assert!(tip.contains("Opacity 50%  "), "{tip}");
        assert!(key_tip(&w.s, 0, slot::ROTATION, 7).is_none());
    }

    /// A key dragged says by the pointer where it is and how far it has gone;
    /// let go, nothing is said.
    #[test]
    fn a_dragged_key_tells_its_time() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 30.0, 0.0);
                wavy_core::keys::set(list, 60.0, 90.0);
            });
        });
        w.frame(Vec::new());
        let row = rows_of(&w.s).iter().position(|r| matches!(r, Row::Property(p) if p.axes == [slot::ROTATION])).expect("the rotation row");
        let (tops, _) = tops_of(&rows_of(&w.s));
        let y = TABS + CONTROLS + RULER() + tops[row] + PROP() / 2.0;
        let held = |w: &mut Window, x: f32| {
            w.s.keys.clear();
            w.drag(Pos2::new(w.full.left() + x, w.full.top() + y), &[]);
            !w.s.keys.is_empty()
        };
        let xs: Vec<f32> = (547..1196).step_by(2).map(|x| x as f32).filter(|&x| held(&mut w, x)).collect();
        let first: Vec<f32> = xs.iter().copied().take_while(|x| x - xs[0] < 30.0).collect();
        let x0 = (first[0] + first[first.len() - 1]) / 2.0;
        let x1 = xs.iter().copied().filter(|x| *x > x0 + 30.0).fold(0.0f32, f32::max);
        let per = (x1 - x0) / 30.0;
        w.time += 1.0;
        let from = Pos2::new(w.full.left() + x0, w.full.top() + y);
        let to = from + Vec2::new(per * 10.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.frame(vec![button(from, true)]);
        w.frame(vec![egui::Event::PointerMoved(from + Vec2::new(per * 5.0, 0.0))]);
        w.frame(vec![egui::Event::PointerMoved(to)]);
        w.frame(Vec::new());
        let said = drag_readout(&w.s).expect("said while dragged");
        let now = w.s.scene.layers[0].p[slot::ROTATION].keys.keys()[0].frame as i64;
        assert!((38..=42).contains(&now), "about ten frames on: {now}");
        assert_eq!(said, format!("00:00:{:02}:{:02}   +{} f", now / 30, now % 30, now - 30));
        w.frame(vec![button(to, false)]);
        w.frame(Vec::new());
        assert!(drag_readout(&w.s).is_none());
    }

    /// An effect's heading under its layer: the eye switches it off and on, Reset
    /// puts it back, the arrow folds its keyed settings, the name picks it and
    /// lets Delete take it off; a keyed colour is a row with a swatch.
    #[test]
    fn an_effects_heading_answers_on_the_timeline() {
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            crate::effects::apply_to(l, "Drop Shadow");
            (l.expanded, l.effects_expanded, l.shadow) = (true, true, 40.0);
            for (channel, v) in ["r", "g", "b", "a"].iter().zip([1.0, 0.5, 0.0, 1.0]) {
                let at = l.add_extra(&Wtf8::from(format!("Drop Shadow/color.{channel}")), v);
                l.at_mut(at).expect("made").keys.edit(|list| wavy_core::keys::set(list, 0.0, v));
            }
        });
        w.frame(Vec::new());
        let place = |w: &Window, r: usize, x: f32| Pos2::new(w.full.left() + x, w.full.top() + TABS + CONTROLS + RULER() + tops_of(&rows_of(&w.s)).0[r] + 10.0);
        let heading = |w: &Window| rows_of(&w.s).iter().position(|r| matches!(r, Row::Group(0, 19, _))).expect("the effect's heading");
        let click = |w: &mut Window, x: f32| {
            w.time += 1.0;
            let at = place(w, heading(w), x);
            w.drag(at, &[]);
        };
        let rows = rows_of(&w.s);
        let Row::Property(colour) = &rows[heading(&w) + 1] else { panic!("a row under it") };
        assert_eq!((colour.name.as_str(), colour.axes.len()), ("Shadow Color", 4));
        let off = |w: &Window| w.s.scene.layers[0].hidden_effects.bool_or("Drop Shadow", false);
        click(&mut w, 8.0);
        assert!(off(&w));
        click(&mut w, 8.0);
        assert!(!off(&w));
        let count = rows_of(&w.s).len();
        click(&mut w, UNDER + arrow_at(19).0);
        assert_eq!(rows_of(&w.s).len(), count - 1);
        click(&mut w, UNDER + arrow_at(19).0);
        assert_eq!(rows_of(&w.s).len(), count);
        click(&mut w, 130.0);
        assert_eq!((w.s.effect_setting.picked(), w.s.chosen), (Some("Drop Shadow"), Some(0)));
        click(&mut w, Cols::new(0.0, 546.0, Widths::default()).values() + 12.0);
        assert!(w.s.scene.layers[0].extra_curve_ids.is_empty() && w.s.scene.layers[0].shadow != 40.0, "Reset");
        click(&mut w, 130.0);
        w.s.delete();
        assert_eq!(w.s.scene.layers.len(), 3);
        assert!(!wavy_core::edit::effect_present(&w.s.scene.layers[0], "Drop Shadow"));
    }

    /// Text Animation's heading brings out Effect Setting, where its settings
    /// are, and so does each animation's where there are more than one: that
    /// animation is then the one edited.
    #[test]
    fn a_text_animations_heading_brings_out_effect_setting() {
        let mut w = Window::new();
        let fade = edit::built_in_text_animation_presets().into_iter().find(|p| p.text("name").to_str() == "Fade Up").expect("Fade Up");
        w.s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "text", &Wtf8::new());
            let l = Arc::make_mut(&mut scene.layers[0]);
            edit::add_text_animation_from_preset(l, &fade, 0.0);
            (l.expanded, l.effects_expanded, l.text_animation_expanded) = (true, true, true);
        });
        w.frame(Vec::new());
        let click = |w: &mut Window, section: u8, nth: usize| {
            w.time += 1.0;
            w.s.window_asks.clear();
            w.s.effect_setting = Default::default();
            let (r, key) = rows_of(&w.s).iter().enumerate().filter_map(|(r, row)| if let Row::Group(0, k, key) = row { (*k == section).then(|| (r, key.clone())) } else { None }).nth(nth).expect("its heading");
            let at = Pos2::new(w.full.left() + 150.0, w.full.top() + TABS + CONTROLS + RULER() + tops_of(&rows_of(&w.s)).0[r] + 10.0);
            w.drag(at, &[]);
            assert_eq!((w.s.effect_setting.picked(), w.s.chosen), (Some("Text-Animation"), Some(0)));
            assert!(w.s.window_asks.iter().any(|a| matches!(a, crate::app::WindowAsk::Show(crate::app::Tab::Controls))));
            key
        };
        click(&mut w, 3, 0);
        w.s.change(|scene| edit::add_text_animation_from_preset(Arc::make_mut(&mut scene.layers[0]), &fade, 0.0));
        w.frame(Vec::new());
        for nth in [0, 1] {
            let key = click(&mut w, 10, nth);
            assert_eq!(edit::text_animator_uid(&w.s.scene.layers[0].character_animation), key);
        }
    }

    /// Zoomed in, the time goes along with the playhead, but not when only
    /// the view was moved, nor when it is told not to.
    #[test]
    fn the_time_shown_goes_along_with_the_playhead() {
        let mut w = Window::new();
        w.s.scene.frames = 1000;
        w.s.scene.frame = 0.0;
        w.s.timeline.zoom = 10.0;
        w.frame(Vec::new());
        let visible = |w: &Window| f64::from(w.s.timeline.time_span.expect("drawn").0 / 10.0);
        let (step, seen) = (visible(&w) / 2.0, |w: &Window| (w.s.timeline.first..=w.s.timeline.first + visible(w)).contains(&w.s.scene.frame));
        w.s.scene.frame = step.floor();
        w.frame(Vec::new());
        assert_eq!(w.s.timeline.first, 0.0, "still in sight");
        w.s.scene.frame = 500.0;
        w.frame(Vec::new());
        assert!(seen(&w) && w.s.timeline.first > 0.0, "{}", w.s.timeline.first);
        // The view scrolled away stays there.
        w.s.timeline.first = 10.0;
        w.frame(Vec::new());
        assert_eq!(w.s.timeline.first, 10.0);
        w.s.viewer.shows.follow_playhead = false;
        w.s.scene.frame = 700.0;
        w.frame(Vec::new());
        assert_eq!(w.s.timeline.first, 10.0);
    }

    /// A property's name clicked picks its keys (After Effects), ready for
    /// F9 or a drag; Ctrl adds another property's.
    #[test]
    fn a_property_name_clicked_picks_its_keys() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 30.0, 0.0);
                wavy_core::keys::set(list, 60.0, 90.0);
            });
            l.p[slot::OPACITY].keys.edit(|list| {
                wavy_core::keys::set(list, 10.0, 1.0);
                wavy_core::keys::set(list, 20.0, 0.5);
                wavy_core::keys::set(list, 80.0, 0.0);
            });
        });
        w.frame(Vec::new());
        let rows = rows_of(&w.s);
        let (tops, _) = tops_of(&rows);
        let name_of = |w: &Window, p: usize| {
            let r = rows.iter().position(|r| matches!(r, Row::Property(row) if row.axes == [p])).expect("the row");
            let Row::Property(row) = &rows[r] else { unreachable!() };
            Pos2::new(w.full.left() + UNDER + row.name_left + 12.0, w.full.top() + TABS + CONTROLS + RULER() + tops[r] + PROP() / 2.0)
        };
        let at = name_of(&w, slot::ROTATION);
        w.drag(at, &[]);
        assert_eq!(w.s.keys.iter().copied().collect::<Vec<_>>(), vec![(0, slot::ROTATION, 0), (0, slot::ROTATION, 1)]);
        w.time += 1.0;
        let at = name_of(&w, slot::OPACITY);
        w.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND)]);
        w.drag(at, &[]);
        w.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(w.s.keys.len(), 5, "Ctrl: Opacity's three with Rotation's two");
    }

    /// A box drawn round keys on the rows is there while it is drawn (the
    /// timeline paints it) and picks the keys inside as it grows, not only
    /// once let go; the Graph Editor opened then shows the curve of the keys
    /// picked, not the curve looked at before (followSelection).
    #[test]
    fn a_box_shows_and_picks_as_it_grows_and_the_graph_opens_on_its_keys() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.expanded = true;
            l.transform_expanded = true;
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 30.0, 0.0);
                wavy_core::keys::set(list, 60.0, 90.0);
            });
            l.p[slot::OPACITY].keys.edit(|list| {
                wavy_core::keys::set(list, 10.0, 1.0);
                wavy_core::keys::set(list, 80.0, 0.0);
            });
        });
        w.frame(Vec::new());
        let row = rows_of(&w.s).iter().position(|r| matches!(r, Row::Property(p) if p.axes == [slot::ROTATION])).expect("the rotation row");
        let (tops, _) = tops_of(&rows_of(&w.s));
        let y = TABS + CONTROLS + RULER() + tops[row] + PROP() / 2.0;
        let held = |w: &mut Window, x: f32| {
            w.s.keys.clear();
            let at = Pos2::new(w.full.left() + x, w.full.top() + y);
            w.drag(at, &[]);
            !w.s.keys.is_empty()
        };
        let xs: Vec<f32> = (547..1196).step_by(2).map(|x| x as f32).filter(|&x| held(&mut w, x)).collect();
        let x0 = xs[0];
        let x1 = *xs.iter().filter(|&&x| x > x0 + 30.0).collect::<Vec<_>>().last().expect("the second key");
        let at = |w: &Window, x: f32, dy: f32| Pos2::new(w.full.left() + x, w.full.top() + y + dy);
        // The Opacity curve looked at last.
        w.s.timeline.graph_prop = Some((0, slot::OPACITY));
        w.s.keys.clear();
        w.time += 1.0;
        let (from, to) = (at(&w, x0 - 20.0, -6.0), at(&w, x1 + 20.0, 6.0));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.frame(vec![button(from, true)]);
        w.frame(vec![egui::Event::PointerMoved(to)]);
        w.frame(Vec::new());
        assert!(matches!(&w.s.timeline.drag, Some(Drag::Curve { gesture, .. }) if matches!(**gesture, crate::graphedit::Gesture::Box { .. })), "a box being drawn");
        assert_eq!(w.s.keys.len(), 2, "both picked while the box is drawn");
        w.frame(vec![button(to, false)]);
        w.frame(Vec::new());
        assert_eq!(w.s.keys.len(), 2, "and kept when it is let go");
        assert!(w.s.keys.iter().all(|&(_, p, _)| p == slot::ROTATION));
        crate::graph::toggle(&mut w.s);
        assert!(w.s.timeline.graph && w.s.timeline.graph_fit_keys);
        assert_eq!(crate::graph::shown(&w.s), Some((0, slot::ROTATION)), "the graph of the keys picked");
        w.frame(Vec::new());
        crate::graph::toggle(&mut w.s);
        assert!(!w.s.timeline.graph);
        // Nothing picked: the curve looked at stays, keyed as it is.
        w.s.keys.clear();
        w.s.timeline.graph_prop = Some((0, slot::OPACITY));
        crate::graph::toggle(&mut w.s);
        assert_eq!(crate::graph::shown(&w.s), Some((0, slot::OPACITY)));
    }

    #[test]
    fn a_swipe_down_the_eyes_hides_every_row_passed_in_one_step() {
        let mut w = Window::new();
        let (a, b, c) = (w.at(8.0, 0), w.at(8.0, 1), w.at(8.0, 2));
        w.drag(a, &[b, c]);
        assert_eq!(w.s.scene.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [false, false, false]);
        w.s.undo();
        assert_eq!(w.s.scene.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [true, true, true]);
    }

    #[test]
    fn the_reveal_keys_toggle_add_and_double_as_after_effects_does() {
        use crate::timelinerows::{EFFECTS_ONLY, EXPRESSIONS, MASK_ALL, MASK_OPACITIES, MASK_PATHS};
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.chosen = Some(0);
        w.s.change(|scene| {
            edit::set_expression(scene, 0, slot::ROTATION, "time");
            Arc::make_mut(&mut scene.layers[0]).masks.push(Json::Object(Default::default()));
        });
        let shown = |w: &Window| {
            let l = &w.s.scene.layers[0];
            std::iter::once(l.transform_filter).chain(l.also_shown.iter().copied()).collect::<Vec<_>>()
        };
        let (p, t) = (slot::POSITION_X as i32, slot::OPACITY as i32);
        reveal(&mut w.s, p, false);
        assert_eq!(shown(&w), [p]);
        reveal(&mut w.s, p, false);
        assert!(!w.s.scene.layers[0].expanded, "the layer closed");
        assert_eq!(shown(&w), [-1], "and whole again once its arrow opens it");
        reveal(&mut w.s, p, false);
        reveal(&mut w.s, MASK_PATHS, true);
        assert_eq!(shown(&w), [p, MASK_PATHS]);
        reveal(&mut w.s, p, true);
        assert_eq!(shown(&w), [MASK_PATHS]);
        // T, and T again at once: the mask opacities.
        reveal(&mut w.s, t, false);
        reveal(&mut w.s, t, false);
        assert_eq!(shown(&w), [MASK_OPACITIES]);
        reveal(&mut w.s, p, false);
        reveal(&mut w.s, t, true);
        reveal(&mut w.s, t, true);
        assert_eq!(shown(&w), [p, MASK_OPACITIES]);
        reveal(&mut w.s, EFFECTS_ONLY, false);
        reveal(&mut w.s, EFFECTS_ONLY, false);
        assert_eq!(shown(&w), [EXPRESSIONS]);
        reveal(&mut w.s, MASK_PATHS, false);
        reveal(&mut w.s, MASK_PATHS, false);
        assert_eq!(shown(&w), [MASK_ALL]);
        reveal(&mut w.s, -2, false);
        reveal(&mut w.s, -2, false);
        assert_eq!(shown(&w), [-4]);
    }

    /// The owner's report: S shows the Scale of every Transform the layer has
    /// and nothing else, S again closes the layer, an arrow folds what S shows,
    /// and the layer's own arrow has everything there again.
    #[test]
    fn s_shows_the_scales_and_again_closes_the_layer() {
        let mut w = Window::new();
        w.s.chosen = Some(0);
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            edit::add_additional_transform(l, "");
            l.additional_transforms[0].expanded = false;
        });
        let names = |w: &Window| {
            rows_of(&w.s)
                .into_iter()
                .filter_map(|r| match r {
                    Row::Group(0, section, _) => Some(format!("# {section}")),
                    Row::Property(p) if p.layer == 0 => Some(p.name),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let s = slot::SCALE_X as i32;
        reveal(&mut w.s, s, false);
        assert_eq!(names(&w), ["# 1", "Scale", "# 11", "Scale"]);
        // The second Transform's arrow, clicked.
        let click = |w: &mut Window, row: &str, nth: usize| {
            w.frame(Vec::new());
            let rows = rows_of(&w.s);
            let (tops, _) = tops_of(&rows);
            let at = rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Group(0, section, _) if format!("# {section}") == row)).nth(nth).expect("a heading").0;
            let at = Pos2::new(w.full.left() + UNDER + arrow_at(11).0, w.full.top() + TABS + CONTROLS + RULER() + tops[at] + 9.0);
            w.drag(at, &[]);
        };
        click(&mut w, "# 11", 0);
        assert_eq!(names(&w), ["# 1", "Scale", "# 11"], "folded");
        click(&mut w, "# 11", 0);
        assert_eq!(names(&w), ["# 1", "Scale", "# 11", "Scale"], "and back");
        // Folded, S brings it back; all there, S closes the layer.
        click(&mut w, "# 1", 0);
        reveal(&mut w.s, s, false);
        assert_eq!(names(&w), ["# 1", "Scale", "# 11", "Scale"]);
        reveal(&mut w.s, s, false);
        assert!(!w.s.scene.layers[0].expanded && names(&w).is_empty());
        // Opened by its arrow: every section, folded as it was before.
        let arrow = w.at(Cols::new(0.0, 546.0, Widths::default()).arrow(), 0);
        w.drag(arrow, &[]);
        assert!(w.s.scene.layers[0].expanded);
        let all = names(&w);
        assert!(all.contains(&"# 2".to_string()) && all.contains(&"# 11".to_string()), "{all:?}");
        click(&mut w, "# 11", 0);
        assert!(names(&w).contains(&"Anchor Point".to_string()), "all of Transform 2");
    }

    #[test]
    fn an_expression_pick_whip_makes_one_property_follow_another() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            for l in &mut scene.layers[..2] {
                let l = Arc::make_mut(l);
                l.expanded = true;
                l.transform_expanded = true;
            }
        });
        w.s.chosen = None;
        w.frame(Vec::new());
        let rows = rows_of(&w.s);
        let (tops, _) = tops_of(&rows);
        let find = |layer: usize, p: usize| rows.iter().position(|r| matches!(r, Row::Property(q) if q.layer == layer && q.axes.first() == Some(&p))).expect("a row");
        let (left, top) = (w.full.left(), w.full.top());
        let y = |row: usize| top + TABS + CONTROLS + RULER() + tops[row] + PROP() / 2.0;
        let cols = Cols::new(0.0, 546.0, Widths::default());
        let whip = |row: usize| Pos2::new(left + cols.switch(Switch::Tuck), y(row));
        let (own, other) = (find(0, slot::ROTATION), find(1, slot::ROTATION));
        // Pointed at first: the icon is only there then.
        let (from, to) = (whip(own), Pos2::new(left + 150.0, y(other)));
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.drag(from, &[to]);
        let text = |l: &Layer| String::from_utf16_lossy(l.p[slot::ROTATION].expression.text());
        assert_eq!(text(&w.s.scene.layers[0]), format!("thisComp.layer(\"{}\").transform.rotation", w.s.scene.layers[1].name));
        assert!(text(&w.s.scene.layers[1]).is_empty());
        w.s.undo();
        assert!(text(&w.s.scene.layers[0]).is_empty());
        // Two onto one: position follows scale's first, and onto itself nothing.
        let (position, scale) = (find(0, slot::POSITION_X), find(1, slot::SCALE_X));
        let (from, to) = (whip(position), Pos2::new(left + 150.0, y(scale)));
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.drag(from, &[to]);
        let l = &w.s.scene.layers[0];
        let name = w.s.scene.layers[1].name.to_string();
        assert_eq!(String::from_utf16_lossy(l.p[slot::POSITION_X].expression.text()), format!("thisComp.layer(\"{name}\").transform.scale[0]"));
        assert_eq!(String::from_utf16_lossy(l.p[slot::POSITION_Y].expression.text()), format!("thisComp.layer(\"{name}\").transform.scale[1]"));
        w.s.undo();
        let (from, to) = (whip(own), Pos2::new(left + 150.0, y(own)));
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.drag(from, &[to]);
        assert!(text(&w.s.scene.layers[0]).is_empty(), "not onto itself");
        // By a finger: as that is lifted the pointer is gone with it.
        let to = Pos2::new(left + 150.0, y(other));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.frame(vec![button(from, true)]);
        for k in 1..=4 {
            w.frame(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
        }
        w.frame(vec![button(to, false), egui::Event::PointerGone]);
        assert_eq!(text(&w.s.scene.layers[0]), format!("thisComp.layer(\"{name}\").transform.rotation"));
    }

    /// The Speed Graph on the window: a handle is taken where it is drawn and
    /// follows the pointer by a fixed measure, though the graph would rescale
    /// round it.
    #[test]
    fn the_speed_graph_is_taken_by_its_handles_on_the_window() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            scene.fps = 30;
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 0.0);
                wavy_core::keys::set(list, 30.0, 90.0);
                for k in list.keys_mut() {
                    k.ease = wavy_core::keys::ease_by_name("easeInOut");
                }
            });
        });
        w.s.chosen = Some(0);
        w.s.timeline.graph = true;
        w.s.timeline.graph_speed = true;
        w.s.timeline.graph_prop = Some((0, slot::ROTATION));
        w.frame(Vec::new());
        // Where a frame and a speed are drawn now.
        let place = |w: &Window, frame: f64, speed: f64| {
            let plot = w.s.timeline.graph_plot.expect("the plot");
            let (x, first, per) = crate::graph::across(&w.s, crate::graph::frame_area(plot));
            let map = crate::graph::mapping(&w.s, plot, 0, slot::ROTATION);
            Pos2::new(x + ((w.s.scene.layers[0].start + frame - first) as f32) * per, map.y_of(speed))
        };
        let out = |w: &Window| crate::speedgraph::Model::new(&w.s.scene, 0, slot::ROTATION).keys[0].out;
        // The handle leaving the first key, taken to 20 frames on and 150 a second.
        let (from, to) = (place(&w, 12.6, 0.0), place(&w, 20.0, 150.0));
        w.drag(from, &[to]);
        let side = out(&w);
        assert!((side.speed - 150.0).abs() < 0.05 && (side.influence - 20.0 / 30.0).abs() < 1e-3, "{} {}", side.speed, side.influence);
        assert!(w.s.history.top().is_some(), "one step to undo");
        // Held and moved up a pixel at a time, far above the plot: the speed
        // goes up by the same each time, and does not run off.
        let plot = w.s.timeline.graph_plot.expect("the plot");
        let per_pixel = crate::graph::mapping(&w.s, plot, 0, slot::ROTATION).per_pixel();
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let from = place(&w, 20.0, side.speed);
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.frame(vec![button(from, true)]);
        let high = Pos2::new(from.x, plot.top() - 40.0);
        w.frame(vec![egui::Event::PointerMoved(high)]);
        w.frame(Vec::new());
        let first = out(&w).speed;
        for n in 1..=6 {
            w.frame(vec![egui::Event::PointerMoved(high - Vec2::new(0.0, n as f32))]);
            w.frame(Vec::new());
        }
        let last = out(&w).speed;
        w.frame(vec![button(high, false)]);
        assert!(first > side.speed + 20.0, "{first}");
        assert!((last - first - 6.0 * per_pixel).abs() < 1e-3, "{first} {last} {per_pixel}");
    }

    /// The same of the value graph (Timeline::bounds does not move under a
    /// handle): held far above the plot and moved a pixel at a time, a handle's
    /// value goes up by the same each time.
    #[test]
    fn a_value_handle_follows_the_pointer_by_a_fixed_measure() {
        use wavy_core::project::slot;
        let mut w = Window::new();
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::ROTATION].keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 0.0);
                wavy_core::keys::set(list, 30.0, 90.0);
                for k in list.keys_mut() {
                    k.ease = wavy_core::keys::ease_by_name("easeInOut");
                }
            });
        });
        w.s.chosen = Some(0);
        w.s.timeline.graph = true;
        w.s.timeline.graph_prop = Some((0, slot::ROTATION));
        w.frame(Vec::new());
        let plot = w.s.timeline.graph_plot.expect("the plot");
        let (x, first, per) = crate::graph::across(&w.s, crate::graph::frame_area(plot));
        let map = crate::graph::mapping(&w.s, plot, 0, slot::ROTATION);
        let handle = |w: &Window| {
            let keys = w.s.scene.layers[0].p[slot::ROTATION].keys.keys();
            wavy_core::keys::segment_points(&keys[0], &keys[1])[1]
        };
        let from = Pos2::new(x + ((12.6 - first) as f32) * per, map.y_of(handle(&w).y));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        w.frame(vec![egui::Event::PointerMoved(from)]);
        w.frame(vec![button(from, true)]);
        let high = Pos2::new(from.x, plot.top() - 40.0);
        w.frame(vec![egui::Event::PointerMoved(high)]);
        w.frame(Vec::new());
        let before = handle(&w).y;
        for n in 1..=6 {
            w.frame(vec![egui::Event::PointerMoved(high - Vec2::new(0.0, n as f32))]);
            w.frame(Vec::new());
        }
        let after = handle(&w).y;
        w.frame(vec![button(high, false)]);
        assert!(before > 90.0, "taken above the plot: {before}");
        assert!((after - before - 6.0 * map.per_pixel()).abs() < 1e-3, "{before} {after} {}", map.per_pixel());
    }

    #[test]
    fn a_pick_whip_gives_a_parent_and_a_matte() {
        let mut w = Window::new();
        let cols = Cols::new(0.0, 546.0, Widths::default());
        let (parent, matte) = (cols.parent() + 20.0, cols.matte() + 20.0);
        let ids: Vec<Wtf8> = w.s.scene.layers.iter().map(|l| l.id.clone()).collect();
        let (from, to) = (w.at(parent, 0), w.at(150.0, 2));
        w.drag(from, &[w.at(150.0, 1), to]);
        assert_eq!(w.s.scene.layers[0].parent_id, ids[2]);
        let (from, to) = (w.at(matte, 0), w.at(150.0, 1));
        w.drag(from, &[to]);
        assert_eq!(w.s.scene.layers[0].track_matte_id, ids[1]);
    }

    #[test]
    fn a_locked_layer_gives_no_wire_and_keeps_its_switches() {
        let mut w = Window::new();
        w.s.change(|scene| Arc::make_mut(&mut scene.layers[0]).locked = true);
        w.frame(Vec::new());
        let parent = Cols::new(0.0, 546.0, Widths::default()).parent() + 20.0;
        let (from, to) = (w.at(parent, 0), w.at(150.0, 2));
        w.drag(from, &[to]);
        assert!(w.s.scene.layers[0].parent_id.is_empty());
        let eye = w.at(8.0, 0);
        w.drag(eye, &[]);
        assert!(!w.s.scene.layers[0].visible, "a locked layer can still be hidden");
    }
}
