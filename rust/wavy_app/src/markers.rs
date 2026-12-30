//! The Main's markers and the layers' own in the Timeline, and the ruler's
//! other handles -- the Play Range's bar and the Main's end -- as the Qt
//! program has them: drawn (paintPlayRange, paintMarkers, the bars' tabs),
//! caught and dragged (a marker moved, or stretched with Alt or by the end of
//! one that lasts; the Play Range resized or moved; the Main made longer or
//! shorter), their menus, and the Marker dialogs.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui::{self, text::LayoutJob, Align2, Color32, FontId, Key, Pos2, Rect, Shape, Stroke, TextFormat};
use wavy_core::edit::LABEL_COLOURS;
use wavy_core::project::{layer_marker_frame, layer_markers, layer_source_start, set_layer_markers, Marker, Scene, Wtf8};

use crate::app::State;
use crate::theme;

/// The ruler's height, as the Timeline has it.
const RULER: f32 = 26.0;

/// The label colour `label` (1 and on), or none for 0.
pub fn label_colour(label: i32) -> Option<Color32> {
    let hex = LABEL_COLOURS.get(usize::try_from(label).ok()?.checked_sub(1)?)?.1;
    u32::from_str_radix(hex.trim_start_matches('#'), 16).ok().map(theme::hex)
}

/// A colour of Dark's with an alpha, in the look that is on (ui_theme::ink).
fn ink(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    theme::turned(Color32::from_rgba_unmultiplied(r, g, b, a), theme::look())
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

// ---- What is under the pointer -----------------------------------------------------------

/// markerAt: the marker whose place in the ruler is within 5 pixels of `x`.
/// Beats a few pixels apart cannot be told apart by the pointer, so they are
/// caught only once zoomed far enough in; one placed by hand wins over a beat.
pub fn at_point(markers: &[Marker], x_of: &dyn Fn(f64) -> f32, x: f32) -> Option<usize> {
    let mut best = None;
    let mut distance = 5.0;
    for (i, m) in markers.iter().enumerate() {
        let at = x_of(m.frame);
        let d = (at - x).abs();
        if m.beat {
            let mut room = f32::MAX;
            if i > 0 {
                room = room.min(at - x_of(markers[i - 1].frame));
            }
            if let Some(next) = markers.get(i + 1) {
                room = room.min(x_of(next.frame) - at);
            }
            if room < 12.0 {
                continue;
            }
        }
        if d < distance || best.is_some_and(|b: usize| d <= distance && markers[b].beat && !m.beat) {
            distance = d;
            best = Some(i);
        }
    }
    best
}

/// markerEndAt: the end of a marker that lasts, at the foot of the ruler
/// (`y` from the ruler's top).
pub fn end_at_point(markers: &[Marker], x_of: &dyn Fn(f64) -> f32, x: f32, y: f32) -> Option<usize> {
    if !(RULER - 9.0..RULER).contains(&y) {
        return None;
    }
    let mut best = None;
    let mut distance = 4.0;
    for (i, m) in markers.iter().enumerate() {
        let d = (x_of(m.frame + m.duration) - x).abs();
        if m.duration > 0.0 && d < distance {
            distance = d;
            best = Some(i);
        }
    }
    best
}

/// A part of the Play Range's bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Start,
    End,
    Move,
}

/// playRangePartAt: the bar at the very top of the ruler.
pub fn range_part_at(scene: &Scene, x_of: &dyn Fn(f64) -> f32, x: f32, y: f32) -> Option<Part> {
    if !scene.has_play_range() || !(0.0..=7.0).contains(&y) {
        return None;
    }
    let (left, right) = (x_of(f64::from(scene.play_start)), x_of(f64::from(scene.play_last()) + 1.0));
    if (x - left).abs() <= 6.0 {
        Some(Part::Start)
    } else if (x - right).abs() <= 6.0 {
        Some(Part::End)
    } else {
        (x > left && x < right).then_some(Part::Move)
    }
}

/// mainEndAt: the Main's end, a handle in the ruler under the Play Range's bar.
pub fn main_end_at(scene: &Scene, x_of: &dyn Fn(f64) -> f32, x: f32, y: f32) -> bool {
    (8.0..RULER).contains(&y) && (x - x_of(f64::from(scene.frames))).abs() <= 6.0
}

// ---- Taken hold of, and dragged ----------------------------------------------------------

/// What a drag in the ruler (or of a layer's marker) has hold of.
#[derive(Clone, Copy, Debug)]
pub enum Grip {
    /// The Main's end; how long the Main was, the view held so while dragged.
    End { frames: i32 },
    /// The Play Range's bar, `grab` frames from its start.
    Range { part: Part, grab: f64 },
    /// A marker of the Main, moved, or (`span`) stretched; `grab` pixels from it.
    Marker { index: usize, span: bool, grab: f32 },
    /// A layer's own.
    Layer { layer: usize, index: usize, span: bool, grab: f32 },
}

/// The ruler pressed at `at`: the Main's end, the Play Range's bar, then a
/// marker (by its tab to move it, with Alt to stretch it; by its end to
/// stretch it). None: the playhead's.
pub fn pressed(scene: &Scene, at: Pos2, ruler: Rect, x_of: &dyn Fn(f64) -> f32, frame_of: &dyn Fn(f32) -> f64, alt: bool) -> Option<Grip> {
    let y = at.y - ruler.top();
    if main_end_at(scene, x_of, at.x, y) {
        return Some(Grip::End { frames: scene.frames });
    }
    if let Some(part) = range_part_at(scene, x_of, at.x, y) {
        return Some(Grip::Range { part, grab: frame_of(at.x) - f64::from(scene.play_start) });
    }
    if !(0.0..RULER).contains(&y) {
        return None;
    }
    let marker = at_point(&scene.markers, x_of, at.x);
    let stretched = if marker.is_some() { None } else { end_at_point(&scene.markers, x_of, at.x, y) };
    let index = marker.or(stretched)?;
    Some(Grip::Marker { index, span: stretched.is_some() || alt, grab: at.x - x_of(scene.markers[index].frame) })
}

/// What the Shift-snap leaves out: the marker (or its end) being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Held {
    #[default]
    Nothing,
    Marker(usize),
    MarkerSpan(usize),
    Layer(usize, usize),
    LayerSpan(usize, usize),
}

fn held_of(grip: Grip) -> Held {
    match grip {
        Grip::Marker { index, span: false, .. } => Held::Marker(index),
        Grip::Marker { index, span: true, .. } => Held::MarkerSpan(index),
        Grip::Layer { layer, index, span: false, .. } => Held::Layer(layer, index),
        Grip::Layer { layer, index, span: true, .. } => Held::LayerSpan(layer, index),
        _ => Held::Nothing,
    }
}

/// The drag at `x`: the scene as it is now changed, and what the status bar
/// says of it; None where nothing changes.
pub fn drag(scene: &Scene, grip: Grip, x: f32, frame_of: &dyn Fn(f32) -> f64, snap: &dyn Fn(f64, Held) -> f64) -> Option<(Scene, Option<String>)> {
    let caught = |f: f64| snap(f, held_of(grip));
    match grip {
        Grip::End { .. } => {
            let f = caught(frame_of(x));
            let limit = scene.frames.max(300 * scene.fps.max(1));
            let frames = (f.round() as i64).clamp(1, i64::from(limit)) as i32;
            if frames == scene.frames {
                return None;
            }
            let mut next = scene.clone();
            next.frames = frames;
            next.frame = next.frame.min(f64::from(frames - 1));
            if next.has_play_range() && next.play_end > frames - 1 {
                next.play_end = frames - 1;
                if next.play_start >= next.play_end {
                    (next.play_start, next.play_end) = (-1, -1);
                }
            }
            let said = format!("Main: {frames} frames ({})", crate::mainsettings::duration_text(frames, next.fps, crate::params::decimal_mark()));
            Some((next, Some(said)))
        }
        Grip::Range { part, grab } => {
            if !scene.has_play_range() {
                return None;
            }
            let last = (scene.frames - 1).max(1);
            let f = caught(if part == Part::Move { frame_of(x) - grab } else { frame_of(x) });
            let at = f.round() as i32;
            let (mut start, mut end) = (scene.play_start, scene.play_end);
            match part {
                Part::Start => start = at.clamp(0, (end - 1).max(0)),
                // The bar ends after its last frame.
                Part::End => end = (at - 1).clamp(start + 1, last.max(start + 1)),
                Part::Move => {
                    let length = end - start;
                    start = at.clamp(0, (last - length).max(0));
                    end = start + length;
                }
            }
            if (start, end) == (scene.play_start, scene.play_end) {
                return None;
            }
            let mut next = scene.clone();
            (next.play_start, next.play_end) = (start, end);
            Some((next, Some(format!("Play Range: frames {start} to {end}"))))
        }
        Grip::Marker { index, span, grab } => {
            let m = scene.markers.get(index)?;
            let mut next = scene.clone();
            if span {
                // How long it lasts, to the Main's end at most.
                let length = (caught(frame_of(x)) - m.frame).round().clamp(0.0, (f64::from(scene.frames) - m.frame).max(0.0));
                if length == m.duration {
                    return None;
                }
                next.markers[index].duration = length;
            } else {
                let f = caught(frame_of(x - grab)).round().clamp(0.0, f64::from((scene.frames - 1).max(0)));
                if f == m.frame {
                    return None;
                }
                next.markers[index].frame = f;
            }
            Some((next, None))
        }
        Grip::Layer { layer, index, span, grab } => {
            let l = scene.layers.get(layer)?;
            let mut markers = layer_markers(l);
            let m = markers.get_mut(index)?;
            if span {
                let from = layer_marker_frame(l, m, scene.fps);
                let length = (caught(frame_of(x)) - from).round().clamp(0.0, 1e7);
                if length == m.duration {
                    return None;
                }
                m.duration = length;
            } else {
                // It stays on its bar, on a whole frame of the Main.
                let first = (l.start - 1e-9).ceil();
                let f = caught(frame_of(x - grab)).round().clamp(first, (l.start + l.duration - 1.0 + 1e-9).floor().max(first));
                let local = f - layer_source_start(l, scene.fps);
                if (local - m.frame).abs() < 1e-9 {
                    return None;
                }
                m.frame = local;
            }
            let mut next = scene.clone();
            set_layer_markers(Arc::make_mut(&mut next.layers[layer]), &markers);
            Some((next, None))
        }
    }
}

/// The drag let go after a move: a moved marker's list put in order again.
pub fn released(scene: &mut Scene, grip: Grip) {
    let by_frame = |a: &Marker, b: &Marker| a.frame.total_cmp(&b.frame);
    match grip {
        Grip::Marker { span: false, .. } => scene.markers.sort_by(by_frame),
        Grip::Layer { layer, span: false, .. } => {
            if let Some(l) = scene.layers.get_mut(layer) {
                let mut markers = layer_markers(l);
                markers.sort_by(by_frame);
                set_layer_markers(Arc::make_mut(l), &markers);
            }
        }
        _ => {}
    }
}

/// Whether a press there let go without a drag puts the playhead there (a
/// press on a marker not dragged is a press in the ruler).
pub fn clicks_through(grip: Grip) -> bool {
    matches!(grip, Grip::Marker { span: false, .. } | Grip::Layer { span: false, .. })
}

// ---- Drawn ------------------------------------------------------------------------------

/// What runs down the tracks from the ruler: outside the Play Range shaded,
/// its two edges, and each marker's faint line -- under the keys.
pub struct Under {
    range: Option<(f32, f32)>,
    marks: Vec<(f32, Color32)>,
    time: Rect,
}

impl Under {
    pub fn new(scene: &Scene, time: Rect, x_of: &dyn Fn(f64) -> f32) -> Under {
        let range = scene.has_play_range().then(|| (x_of(f64::from(scene.play_start)), x_of(f64::from(scene.play_last()) + 1.0)));
        let mut marks = Vec::new();
        let mut last_beat = f32::MIN;
        for m in &scene.markers {
            let x = x_of(m.frame);
            let own = label_colour(m.color);
            if m.beat {
                if x - last_beat < 3.0 && m.label.is_empty() {
                    continue;
                }
                let roomy = x - last_beat >= 6.0;
                last_beat = x;
                if roomy {
                    marks.push((x, own.map_or_else(|| ink(125, 139, 255, 26), |c| with_alpha(c, 26))));
                }
            } else {
                marks.push((x, own.map_or_else(|| ink(255, 184, 77, 70), |c| with_alpha(c, 70))));
            }
        }
        marks.retain(|&(x, _)| x >= time.left() && x <= time.right());
        Under { range, marks, time }
    }

    /// Painted from `top` to `bottom`.
    pub fn paint(&self, painter: &egui::Painter, top: f32, bottom: f32) {
        let painter = painter.with_clip_rect(self.time.intersect(painter.clip_rect()));
        if let Some((left, right)) = self.range {
            let outside = ink(10, 10, 14, 110);
            if left > self.time.left() {
                painter.rect_filled(Rect::from_min_max(Pos2::new(self.time.left(), top), Pos2::new(left, bottom)), 0.0, outside);
            }
            if right < self.time.right() {
                painter.rect_filled(Rect::from_min_max(Pos2::new(right, top), Pos2::new(self.time.right(), bottom)), 0.0, outside);
            }
            for x in [left, right] {
                painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], Stroke::new(1.0, ink(90, 100, 120, 80)));
            }
        }
        for &(x, colour) in &self.marks {
            painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], Stroke::new(1.0, colour));
        }
    }
}

/// paintPlayRange's ruler part: the work area bar with its bracket handles.
pub fn paint_play_range(painter: &egui::Painter, scene: &Scene, ruler: Rect, time: Rect, x_of: &dyn Fn(f64) -> f32) {
    if !scene.has_play_range() {
        return;
    }
    let painter = painter.with_clip_rect(Rect::from_min_max(Pos2::new(time.left(), ruler.top()), ruler.max));
    let (left, right) = (x_of(f64::from(scene.play_start)), x_of(f64::from(scene.play_last()) + 1.0));
    let top = ruler.top();
    let outside = ink(10, 10, 14, 110);
    if left > time.left() {
        painter.rect_filled(Rect::from_min_max(Pos2::new(time.left(), top), Pos2::new(left, ruler.bottom())), 0.0, outside);
    }
    if right < time.right() {
        painter.rect_filled(Rect::from_min_max(Pos2::new(right, top), Pos2::new(time.right(), ruler.bottom())), 0.0, outside);
    }
    let bar = Rect::from_min_max(Pos2::new(left, top + 1.0), Pos2::new(right.max(left + 2.0), top + 6.0));
    if crate::theme::classic() {
        painter.rect_filled(bar, 0.0, ink(0x9A, 0x9A, 0x9A, 255));
        for x in [bar.left() + 1.5, bar.right() - 1.5] {
            painter.rect_filled(Rect::from_center_size(Pos2::new(x, bar.center().y), eframe::egui::Vec2::new(3.0, 7.0)), 0.0, ink(0xD2, 0xD2, 0xD2, 255));
        }
        return;
    }
    let mut mesh = egui::Mesh::default();
    let (high, low) = (ink(0x5A, 0x60, 0x6E, 255), ink(0x3E, 0x42, 0x4C, 255));
    mesh.colored_vertex(bar.left_top(), high);
    mesh.colored_vertex(bar.right_top(), high);
    mesh.colored_vertex(bar.right_bottom(), low);
    mesh.colored_vertex(bar.left_bottom(), low);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
    painter.line_segment([Pos2::new(left, top + 1.0), Pos2::new(right, top + 1.0)], Stroke::new(1.0, ink(0x6E, 0x75, 0x85, 255)));
    painter.line_segment([Pos2::new(left, top + 6.0), Pos2::new(right, top + 6.0)], Stroke::new(1.0, ink(0x26, 0x29, 0x30, 255)));
    let pen = Stroke::new(1.0, ink(0x8A, 0x93, 0xA4, 255));
    for (x, inward) in [(left, 1.0), (right, -1.0)] {
        let handle = Rect::from_two_pos(Pos2::new(x, top), Pos2::new(x + 5.0 * inward, top + 8.0));
        painter.rect_filled(handle, 0.0, ink(0x5A, 0x60, 0x6E, 255));
        let edge = x + 0.5 * inward;
        painter.line_segment([Pos2::new(edge, top), Pos2::new(edge, top + 7.5)], pen);
        painter.line_segment([Pos2::new(edge, top + 0.5), Pos2::new(x + 4.5 * inward, top + 0.5)], pen);
        painter.line_segment([Pos2::new(edge, top + 7.5), Pos2::new(x + 4.5 * inward, top + 7.5)], pen);
    }
}

/// paintMarkers's ruler part: placed markers as tabs (numbered ones bigger,
/// their number in them), beats as ticks thinned out when too close, a bar to
/// where one that lasts ends, and the names. (On a phone these stop at
/// `written`, where the Main's end is told.)
pub fn paint_markers(painter: &egui::Painter, scene: &Scene, ruler: Rect, time: Rect, written: f32, x_of: &dyn Fn(f64) -> f32) {
    if scene.markers.is_empty() {
        return;
    }
    let painter = painter.with_clip_rect(Rect::from_min_max(Pos2::new(time.left(), ruler.top()), ruler.max));
    let top = ruler.top();
    let base = top + RULER;
    let small = FontId::proportional(10.0);
    let mut last_beat = f32::MIN;
    for m in &scene.markers {
        let mx = x_of(m.frame);
        let end_x = if m.duration > 0.0 { x_of(m.frame + m.duration) } else { mx };
        if end_x < time.left() - 40.0 || mx > time.right() + 2.0 {
            continue;
        }
        let own = label_colour(m.color);
        let shade = |usual: Color32, alpha: u8| own.map_or(usual, |c| with_alpha(c, alpha));
        // One that lasts: a bar along the foot of the ruler to where it ends.
        if m.duration > 0.0 {
            let fill = shade(if m.beat { ink(140, 152, 255, 150) } else { ink(255, 184, 77, 150) }, 150);
            painter.rect_filled(Rect::from_min_max(Pos2::new(mx, base - 5.0), Pos2::new(end_x.max(mx + 1.0), base - 1.0)), 1.5, fill);
            let edge = shade(if m.beat { ink(140, 152, 255, 255) } else { ink(0xFF, 0xB8, 0x4D, 255) }, 255);
            painter.line_segment([Pos2::new(end_x, base - 8.0), Pos2::new(end_x, base - 1.0)], Stroke::new(1.2, edge));
            if mx < time.left() - 40.0 {
                continue;
            }
        }
        if m.beat {
            if mx - last_beat < 3.0 && m.label.is_empty() {
                continue;
            }
            last_beat = mx;
            painter.line_segment([Pos2::new(mx, base - 6.0), Pos2::new(mx, base - 1.0)], Stroke::new(1.4, shade(ink(140, 152, 255, 220), 220)));
        } else {
            let numbered = m.number >= 0;
            let half = if numbered { 5.5 } else { 4.0 };
            let from = if numbered { base - 13.0 } else { base - 10.0 };
            let edge = ink(0x1E, 0x1E, 0x24, 255);
            painter.add(Shape::convex_polygon(
                vec![Pos2::new(mx - half, from), Pos2::new(mx + half, from), Pos2::new(mx + half, base - 4.0), Pos2::new(mx, base - 1.0), Pos2::new(mx - half, base - 4.0)],
                shade(ink(0xFF, 0xB8, 0x4D, 255), 255),
                Stroke::new(1.0, edge),
            ));
            if numbered {
                let area = Rect::from_min_max(Pos2::new(mx - half, from), Pos2::new(mx + half, base - 4.0));
                painter.text(area.center(), Align2::CENTER_CENTER, m.number.to_string(), theme::bold(8.7), edge);
            }
        }
        if !m.label.is_empty() {
            let colour = if m.beat { ink(170, 180, 255, 255) } else { ink(0xFF, 0xD9, 0xA0, 255) };
            if !crate::touch::small::now() {
                painter.text(Pos2::new(mx + 5.0, top), Align2::LEFT_TOP, m.label.to_str(), small.clone(), colour);
                continue;
            }
            // A phone's time is short: a name goes as far as to the next one there.
            let named = |n: &&Marker| !n.label.is_empty() && n.frame > m.frame;
            let room = scene.markers.iter().filter(named).map(|n| x_of(n.frame)).fold(written, f32::min) - mx - 7.0;
            if room >= 18.0 {
                let mut job = LayoutJob::single_section(m.label.to_string(), TextFormat { font_id: small.clone(), color: colour, ..Default::default() });
                job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, ..Default::default() };
                painter.galley(Pos2::new(mx + 5.0, top), painter.layout_job(job), colour);
            }
        }
    }
}

// ---- The menus ---------------------------------------------------------------------------

/// The menu a right click on the ruler or on a marker opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Range,
    Layer(usize, usize),
    Ruler(Option<usize>),
}

/// Which of them a right click at `at` (in the ruler) opens.
pub fn menu_at(scene: &Scene, at: Pos2, ruler: Rect, x_of: &dyn Fn(f64) -> f32) -> Menu {
    if range_part_at(scene, x_of, at.x, at.y - ruler.top()).is_some() {
        Menu::Range
    } else {
        Menu::Ruler(at_point(&scene.markers, x_of, at.x))
    }
}

pub fn menu(ui: &mut egui::Ui, s: &mut State, which: Menu) {
    match which {
        // The Play Range's bar: what is done with the range.
        Menu::Range => {
            play_range_entries(ui, s, false);
            ui.separator();
            if entry(ui, "Trim Main to Layers", "", true) {
                s.trim_main(true);
            }
            ui.separator();
            main_settings_entry(ui, s);
        }
        // A layer's own marker on its bar.
        Menu::Layer(li, m) => {
            if entry(ui, "Rename Layer Marker\u{2026}", "", true) {
                edit_layer_marker(s, li, m);
            }
            if entry(ui, "Delete Layer Marker", "", true) {
                delete_layer_marker(s, li, m);
            }
        }
        Menu::Ruler(marker) => {
            if let Some(m) = marker.filter(|&m| m < s.scene.markers.len()) {
                if entry(ui, "Rename Marker\u{2026}", "", true) {
                    edit_marker(s, m);
                }
                if entry(ui, "Delete Marker", "", true) {
                    s.change(|scene| {
                        scene.markers.remove(m);
                    });
                }
                // One that lasts: playback loops over it.
                let lasts = s.scene.markers.get(m).is_some_and(|m| m.duration > 1.0);
                if entry(ui, "Play Range to Marker", "", lasts) {
                    play_range_to_marker(s, m);
                }
                ui.separator();
            }
            if entry(ui, "Add Marker at Playhead", "", true) {
                s.add_marker();
            }
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            if entry(ui, "Detect Beats from Audio\u{2026}", "", true) {
                crate::beats::open(s);
            }
            if entry(ui, "Import Markers\u{2026}", "", true) {
                crate::commands::import_markers(s);
            }
            if entry(ui, "Export Markers\u{2026}", "", true) {
                crate::commands::export_markers(s);
            }
            ui.separator();
            if entry(ui, "Remove Beat Markers", "", true) {
                s.remove_markers(true);
            }
            if entry(ui, "Remove All Markers", "", true) {
                s.remove_markers(false);
            }
            ui.separator();
            ui.menu_button("Play Range", |ui| play_range_entries(ui, s, true));
            if entry(ui, "Trim Main to Layers", "", true) {
                s.trim_main(true);
            }
            ui.separator();
            main_settings_entry(ui, s);
        }
    }
}

/// A menu's entry, the key that does the same beside it: picked, the menu shut.
fn entry(ui: &mut egui::Ui, text: &str, keys: &str, enabled: bool) -> bool {
    let button = if keys.is_empty() { egui::Button::new(text) } else { egui::Button::new(text).shortcut_text(keys) };
    let picked = ui.add_enabled(enabled, button).clicked();
    if picked {
        ui.close();
    }
    picked
}

fn play_range_entries(ui: &mut egui::Ui, s: &mut State, setting_too: bool) {
    let set = s.scene.has_play_range();
    if setting_too {
        if entry(ui, "Play Range Start at Playhead", "B", true) {
            s.set_play_range(true);
        }
        if entry(ui, "Play Range End at Playhead", "N", true) {
            s.set_play_range(false);
        }
        ui.separator();
    }
    if entry(ui, "Lift Play Range", "", set) {
        s.lift_play_range(false);
    }
    if entry(ui, "Extract Play Range", "", set) {
        s.lift_play_range(true);
    }
    if entry(ui, "Trim Main to Play Range", "Ctrl+Shift+X", set) {
        s.trim_main(false);
    }
    ui.separator();
    if entry(ui, "Play Range to Selected Layers", "Ctrl+Alt+B", true) {
        s.play_range_to_layers();
    }
    if entry(ui, "Clear Play Range", "", set) {
        s.clear_play_range();
    }
}

pub(crate) fn main_settings_entry(ui: &mut egui::Ui, s: &mut State) {
    if entry(ui, "Main Settings\u{2026}", "Ctrl+K", true) {
        s.dialogs.open_main_settings(&s.scene);
    }
}

/// Play Range to Marker: the frames it lasts -- from its own frame to the one
/// before it ends -- are what playback loops.
pub fn play_range_to_marker(s: &mut State, index: usize) -> bool {
    let Some(m) = s.scene.markers.get(index) else { return false };
    let first = m.frame.round() as i32;
    let last = ((m.frame + m.duration).round() as i32 - 1).min(s.scene.frames - 1);
    if m.duration <= 0.0 || first < 0 || last <= first {
        s.status = if m.duration <= 0.0 {
            "This marker lasts no time: Alt-drag its tab to give it a length first.".into()
        } else {
            "This marker is too short for a Play Range: it takes two frames at least.".into()
        };
        return false;
    }
    s.change(|scene| (scene.play_start, scene.play_end) = (first, last));
    s.status = format!("Play Range: frames {first} to {last}");
    true
}

pub fn delete_layer_marker(s: &mut State, li: usize, index: usize) {
    let Some(mut markers) = s.scene.layers.get(li).map(|l| layer_markers(l)) else { return };
    if index >= markers.len() {
        return;
    }
    markers.remove(index);
    s.change(|scene| set_layer_markers(Arc::make_mut(&mut scene.layers[li]), &markers));
}

// ---- The dialogs -------------------------------------------------------------------------

/// Marker, or Layer Marker: its name, number, how long it lasts and its colour.
pub struct Dialog {
    /// None: a marker of the Main; else that layer's (by its id).
    pub layer: Option<Wtf8>,
    pub index: usize,
    pub label: String,
    pub number: i32,
    pub length: i32,
    pub colour: i32,
    /// The marker as it was when the dialog opened.
    was: Marker,
    first: bool,
}

impl Dialog {
    fn new(layer: Option<Wtf8>, index: usize, m: Marker, longest: i32) -> Box<Dialog> {
        let length = m.duration.min(f64::from(longest.max(0))).round() as i32;
        Box::new(Dialog { layer, index, label: m.label.to_string(), number: m.number, length, colour: m.color.max(0), was: m, first: true })
    }

    /// The length the box says: the marker's own when the whole frames shown
    /// are its own, so OK alone changes nothing.
    fn lasts(&self) -> f64 {
        if (f64::from(self.length) - self.was.duration).abs() < 0.5 {
            self.was.duration
        } else {
            f64::from(self.length)
        }
    }
}

fn longest_in_main(scene: &Scene, m: &Marker) -> i32 {
    (f64::from(scene.frames) - m.frame).floor().max(0.0) as i32
}

pub fn edit_marker(s: &mut State, index: usize) {
    let Some(m) = s.scene.markers.get(index).cloned() else { return };
    let longest = longest_in_main(&s.scene, &m);
    s.marker_dialog = Some(Dialog::new(None, index, m, longest));
}

pub fn edit_layer_marker(s: &mut State, li: usize, index: usize) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let Some(m) = layer_markers(l).get(index).cloned() else { return };
    s.marker_dialog = Some(Dialog::new(Some(l.id.clone()), index, m, 10_000_000));
}

/// OK (or Delete) pressed: one step, nothing where nothing changed.
pub fn accept(s: &mut State, d: &Dialog, removing: bool) {
    let label: String = d.label.chars().take(200).collect();
    let lasts = d.lasts();
    let changed = d.label != d.was.label.to_string() || d.number != d.was.number || lasts != d.was.duration || d.colour != d.was.color;
    if !removing && !changed {
        return;
    }
    match &d.layer {
        None => {
            if d.index >= s.scene.markers.len() {
                return;
            }
            s.change(|scene| {
                if removing {
                    scene.markers.remove(d.index);
                    return;
                }
                // One marker to a number: another that had it gives it up.
                if d.number >= 0 {
                    for m in &mut scene.markers {
                        if m.number == d.number {
                            m.number = -1;
                        }
                    }
                }
                let m = &mut scene.markers[d.index];
                (m.label, m.number, m.duration, m.color) = (label.as_str().into(), d.number, lasts, d.colour);
            });
        }
        Some(id) => {
            let Some(li) = s.scene.layers.iter().position(|l| l.id == *id) else { return };
            if removing {
                delete_layer_marker(s, li, d.index);
                return;
            }
            let mut markers = layer_markers(&s.scene.layers[li]);
            let Some(m) = markers.get_mut(d.index) else { return };
            (m.label, m.duration, m.color) = (label.as_str().into(), lasts, d.colour);
            s.change(|scene| set_layer_markers(Arc::make_mut(&mut scene.layers[li]), &markers));
        }
    }
}

pub fn dialog(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.marker_dialog.take() else { return };
    let fps = s.scene.fps.max(1);
    let (title, heading, longest) = match &d.layer {
        None => {
            let at = d.was.frame.round() as i32;
            ("Marker", format!("At {}:{:02}", at / fps, at % fps), longest_in_main(&s.scene, &d.was))
        }
        Some(id) => {
            let Some(l) = s.scene.layers.iter().find(|l| l.id == *id) else { return };
            let at = (layer_marker_frame(l, &d.was, fps).round() as i32).max(0);
            ("Layer Marker", format!("On {}, at {}:{:02}", l.name, at / fps, at % fps), 10_000_000)
        }
    };
    let (mut ok, mut cancel, mut remove) = (false, false, false);
    let first = std::mem::take(&mut d.first);
    egui::Window::new(title).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.set_min_width(300.0);
        ui.label(heading);
        let id = egui::Id::unique("marker dialog name");
        let field = egui::TextEdit::singleline(&mut d.label).id(id).hint_text("Name, cue or lyric").desired_width(f32::INFINITY).show(ui);
        if first {
            field.response.request_focus();
            let mut state = field.state;
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(d.label.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        if d.layer.is_none() {
            // Its number: the number key goes to it.
            let named = |n: i32| if n < 0 { "No number".into() } else { format!("Marker {n} (the {n} key goes to it)") };
            ui.add_enabled_ui(!d.was.beat, |ui| {
                egui::ComboBox::from_id_salt("marker number").selected_text(named(d.number)).width(ui.available_width()).show_ui(ui, |ui| {
                    for n in [-1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0] {
                        ui.selectable_value(&mut d.number, n, named(n));
                    }
                });
            });
        }
        ui.horizontal(|ui| {
            ui.label("Lasts");
            ui.add(crate::params::DialogNumber::new(&mut d.length).range(0..=longest).speed(1.0).suffix(" frames"));
            ui.label(format!("{:.2} s", f64::from(d.length) / f64::from(fps)));
        });
        let swatch = |colour: Option<Color32>, text: String, ui: &egui::Ui| {
            let mut job = LayoutJob::default();
            let font = FontId::proportional(13.0);
            job.append("\u{25a0}  ", 0.0, TextFormat { font_id: font.clone(), color: colour.unwrap_or(Color32::TRANSPARENT), ..Default::default() });
            job.append(&text, 0.0, TextFormat { font_id: font, color: ui.visuals().text_color(), ..Default::default() });
            job
        };
        let name_of = |i: i32| match usize::try_from(i - 1).ok().and_then(|k| LABEL_COLOURS.get(k)) {
            Some((name, _)) => format!("{i}. {name}"),
            None => "Usual Colour".into(),
        };
        let chosen = swatch(label_colour(d.colour), name_of(d.colour), ui);
        egui::ComboBox::from_id_salt("marker colour").selected_text(chosen).width(ui.available_width()).show_ui(ui, |ui| {
            for i in 0..=LABEL_COLOURS.len() as i32 {
                let text = swatch(label_colour(i), name_of(i), ui);
                ui.selectable_value(&mut d.colour, i, text);
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            remove = ui.button("Delete").clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ok = ui.button("OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        ok |= ui.input(|i| i.key_pressed(Key::Enter));
        cancel |= ui.input(|i| i.key_pressed(Key::Escape));
    });
    if remove || ok {
        accept(s, &d, remove);
    } else if !cancel {
        s.marker_dialog = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;

    fn marked() -> State {
        let mut s = State::for_tests();
        s.scene.frames = 100;
        s.scene.markers = vec![
            Marker { frame: 20.0, label: "one".into(), number: -1, ..Default::default() },
            Marker { frame: 40.0, duration: 10.0, number: -1, ..Default::default() },
        ];
        s
    }

    /// On a phone, where the time is short, a marker's name goes no farther than the next
    /// one that has a name; elsewhere all of it is written.
    #[test]
    fn a_phones_markers_names_do_not_run_into_each_other() {
        let mut s = marked();
        s.scene.markers[0].label = "a name that is longer than its room".into();
        s.scene.markers[1].label = "two".into();
        let ruler = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 30.0));
        let names = |s: &State| {
            let ctx = egui::Context::default();
            let input = egui::RawInput { screen_rect: Some(ruler), ..Default::default() };
            let out = ctx.run_ui(input, |ui| paint_markers(ui.painter(), &s.scene, ruler, ruler, f32::INFINITY, &|f| f as f32 * 4.0));
            out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.pos.x, t.pos.x + t.galley.size().x)) } else { None }).collect::<Vec<_>>()
        };
        let whole = names(&s);
        assert!(whole.len() == 2 && whole[0].2 > whole[1].1, "{whole:?}");
        let _phone = crate::touch::small::Phone::new();
        let cut = names(&s);
        assert!(cut.len() == 2 && cut[0].2 <= cut[1].1, "{cut:?}");
    }

    /// The ruler caught: a marker moved and stretched, the Play Range resized
    /// and moved, the Main's end dragged; each as the pointer says.
    #[test]
    fn the_rulers_handles() {
        let mut s = marked();
        let ruler = Rect::from_min_size(Pos2::ZERO, Vec2::new(2000.0, RULER));
        let x_of = |f: f64| f as f32 * 10.0;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let none = |f: f64, _: Held| f;
        let press = |s: &State, x: f32, y: f32, alt: bool| pressed(&s.scene, Pos2::new(x, y), ruler, &x_of, &frame_of, alt);

        // A tab moved; its new place in order once let go.
        let grip = press(&s, 201.0, 20.0, false).expect("the first");
        assert!(matches!(grip, Grip::Marker { index: 0, span: false, .. }) && clicks_through(grip));
        let (mut next, _) = drag(&s.scene, grip, 601.0, &frame_of, &none).expect("moved");
        assert_eq!(next.markers[0].frame, 60.0);
        released(&mut next, grip);
        assert_eq!(next.markers.iter().map(|m| m.frame).collect::<Vec<_>>(), vec![40.0, 60.0]);
        // The one that lasts stretched by its end; with Alt, by its tab.
        let grip = press(&s, 500.0, 22.0, false).expect("its end");
        assert!(matches!(grip, Grip::Marker { index: 1, span: true, .. }));
        let (next, _) = drag(&s.scene, grip, 700.0, &frame_of, &none).expect("stretched");
        assert_eq!(next.markers[1].duration, 30.0);
        assert!(matches!(press(&s, 200.0, 20.0, true), Some(Grip::Marker { index: 0, span: true, .. })));
        // Past the Main's end, no further.
        let (next, _) = drag(&s.scene, grip, 5000.0, &frame_of, &none).expect("to the end");
        assert_eq!(next.markers[1].duration, 60.0);

        // The Play Range: its ends and the whole.
        (s.scene.play_start, s.scene.play_end) = (10, 29);
        let grip = press(&s, 300.0, 3.0, false).expect("its right end");
        assert!(matches!(grip, Grip::Range { part: Part::End, .. }));
        let (next, said) = drag(&s.scene, grip, 500.0, &frame_of, &none).expect("longer");
        assert_eq!((next.play_start, next.play_end, said.as_deref()), (10, 49, Some("Play Range: frames 10 to 49")));
        let grip = press(&s, 150.0, 3.0, false).expect("its middle");
        let (next, _) = drag(&s.scene, grip, 950.0, &frame_of, &none).expect("moved along");
        assert_eq!((next.play_start, next.play_end), (80, 99));

        // The Main's end: longer, or shorter, the range kept within it.
        let grip = press(&s, 1000.0, 20.0, false).expect("the end");
        assert!(matches!(grip, Grip::End { frames: 100 }) && !clicks_through(grip));
        let (next, said) = drag(&s.scene, grip, 200.0, &frame_of, &none).expect("shorter");
        assert_eq!((next.frames, next.play_start, next.play_end), (20, 10, 19));
        assert!(said.is_some_and(|t| t.starts_with("Main: 20 frames (")));
    }

    /// The dialog's OK: the number taken from whoever had it, the length and
    /// colour put; Play Range to Marker over the frames it lasts.
    #[test]
    fn a_marker_edited() {
        let mut s = marked();
        s.scene.markers[0].number = 3;
        edit_marker(&mut s, 1);
        let mut d = s.marker_dialog.take().expect("open");
        assert_eq!((d.length, d.number), (10, -1));
        d.number = 3;
        d.length = 25;
        d.colour = 2;
        accept(&mut s, &d, false);
        assert_eq!(s.scene.markers[0].number, -1);
        assert_eq!((s.scene.markers[1].number, s.scene.markers[1].duration, s.scene.markers[1].color), (3, 25.0, 2));
        // OK with nothing changed: no step.
        let steps = s.history.steps().0;
        edit_marker(&mut s, 0);
        let d = s.marker_dialog.take().expect("open");
        accept(&mut s, &d, false);
        assert_eq!(s.history.steps().0, steps);

        assert!(play_range_to_marker(&mut s, 1));
        assert_eq!((s.scene.play_start, s.scene.play_end), (40, 64));
        assert!(!play_range_to_marker(&mut s, 0));
        assert!(s.status.starts_with("This marker lasts no time"));
    }
}
