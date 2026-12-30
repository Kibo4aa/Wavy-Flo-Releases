//! The points of a pack's effect as handles in the viewer: Corner Pin's corners,
//! Grid Warp's grid, a flare's centre, a bolt's start and end -- every 2D point
//! an effect declares, with nothing asked of the effect. As in After Effects
//! they show for the effect picked in Effect Setting (the one just put on, or
//! whose heading was clicked), and dragging one writes what its numbers would:
//! a key at the playhead where it is animated.
//!
//! A point is kept in percent of the layer's effect box, so it stays on the
//! picture whatever the layer's size, place or turn.

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::Layer;
use wavy_render::packs;
use wavy_sdk::{WFX_CONTROL_HIDDEN, WFX_PARAM_STILL, WFX_POINT};

use crate::app::State;
use crate::effects::{point_curve, point_now, set_point, text};
use crate::ofxhost::PointHandle;

/// The picked effect's points on layer `li` at its frame `t`. Not one an
/// expression works out: that would not move.
pub(crate) fn handles(s: &mut State, li: usize, l: &Layer, t: f64) -> Vec<PointHandle> {
    let Some(name) = s.effect_setting.picked().map(str::to_string) else { return Vec::new() };
    if !l.applied_effects.bool_or(&name, false) || l.hidden_effects.bool_or(&name, false) {
        return Vec::new();
    }
    let packs = packs::program_packs(None);
    let Some(e) = packs.effect(&name) else { return Vec::new() };
    let parameters = packs::parameters(&e.api);
    if !parameters.iter().any(|p| p.kind == WFX_POINT) {
        return Vec::new();
    }
    let frames = Frames::new(&s.scene);
    let values = packs::values(l, e, &frames, li, t);
    let mut out: Vec<PointHandle> = Vec::new();
    for (index, p) in parameters.iter().enumerate().filter(|(_, p)| p.kind == WFX_POINT) {
        let id = text(p.id);
        let driven = (0..2).any(|k| l.find_extra(&point_curve(&name, &id, k)).and_then(|c| l.at(c)).is_some_and(|c| c.has_expression()));
        if driven || packs::control_state(e, &values, index) & WFX_CONTROL_HIDDEN != 0 {
            continue;
        }
        let now = point_now(s, li, &name, &id, &[f64::from(p.initial_color[0]), f64::from(p.initial_color[1])]);
        out.push(PointHandle { effect: name.clone(), x_id: id, label: text(p.label), value: (now[0], now[1]), ..PointHandle::default() });
    }
    if out.is_empty() {
        return out;
    }
    let frame = s.scene.frame;
    let world = Frames::new(&s.scene).world_transform(li, frame);
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    for h in &mut out {
        h.at = world.map(b.x + b.w * h.value.0 / 100.0, b.y + b.h * h.value.1 / 100.0);
    }
    out.retain(|h| h.at.0.is_finite() && h.at.1.is_finite());
    out
}

/// Whether `h` is a point of a pack's effect: its two numbers are one setting.
pub(crate) fn is_one(h: &PointHandle) -> bool {
    h.y_id.is_empty()
}

/// Handle `h` of layer `li` put at `at` in the Main.
pub(crate) fn move_point(s: &mut State, li: usize, h: &PointHandle, at: (f64, f64)) {
    let (scene, frame) = (s.scene.clone(), s.scene.frame);
    let Some((x, y)) = s.renderer_ready().effect_box_percent(&scene, li, frame, at) else { return };
    let packs = packs::program_packs(None);
    let Some(p) = packs.effect(&h.effect).and_then(|e| packs::parameters(&e.api).iter().find(|p| text(p.id) == h.x_id)) else { return };
    let (low, high) = (f64::from(p.minimum), f64::from(p.maximum));
    let hold = |v: f64| if high > low { v.clamp(low, high) } else { v };
    set_point(s, li, &h.effect, &h.x_id, &[hold(x), hold(y)], p.flags & WFX_PARAM_STILL == 0);
}

/// Which of an effect's points are joined by a line, by their ids: a start and
/// its end, the corners of a pin round their picture, a grid's points along its
/// rows and columns ("a1" to "d4").
fn joined(ids: &[&str]) -> Vec<(usize, usize)> {
    let at = |id: &str| ids.iter().position(|i| *i == id);
    let mut out = Vec::new();
    let mut join = |a: Option<usize>, b: Option<usize>| out.extend(a.zip(b));
    for (a, b) in [("start", "end"), ("from", "to"), ("upperLeft", "upperRight"), ("upperRight", "lowerRight"), ("lowerRight", "lowerLeft"), ("lowerLeft", "upperLeft")] {
        join(at(a), at(b));
    }
    for (k, id) in ids.iter().enumerate() {
        let &[row, column] = id.as_bytes() else { continue };
        if row.is_ascii_lowercase() && column.is_ascii_digit() {
            let next = |row: u8, column: u8| at(&format!("{}{}", row as char, column as char));
            join(Some(k), next(row, column + 1));
            join(Some(k), next(row + 1, column));
        }
    }
    out
}

/// The lines between the picked effect's points, under their handles.
pub(crate) fn draw_lines(painter: &egui::Painter, handles: &[PointHandle], to_screen: &dyn Fn(f64, f64) -> egui::Pos2) {
    let points: Vec<&PointHandle> = handles.iter().filter(|h| is_one(h)).collect();
    let ids: Vec<&str> = points.iter().map(|h| h.x_id.as_str()).collect();
    for (a, b) in joined(&ids) {
        let line = [a, b].map(|k| to_screen(points[k].at.0, points[k].at.1));
        painter.line_segment(line, egui::Stroke::new(3.0, egui::Color32::from_black_alpha(120)));
        painter.line_segment(line, egui::Stroke::new(1.2, egui::Color32::from_rgb(0xFF, 0x9A, 0x4A)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_that_belong_together_are_joined() {
        assert_eq!(joined(&["center"]), []);
        assert_eq!(joined(&["start", "end"]), [(0, 1)]);
        assert_eq!(joined(&["upperLeft", "upperRight", "lowerLeft", "lowerRight"]).len(), 4);
        let grid: Vec<String> = ('a'..='d').flat_map(|r| (1..=4).map(move |c| format!("{r}{c}"))).collect();
        let grid: Vec<&str> = grid.iter().map(String::as_str).collect();
        assert_eq!(joined(&grid).len(), 24);
    }
}
