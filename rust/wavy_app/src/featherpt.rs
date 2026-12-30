//! The Feather Point tool (G again; main.cpp's featherPress, featherMoveTo,
//! featherRelease and the feather part of paintMasks): feather points on the
//! chosen layer's masks. A click on a mask's outline puts one there, dragged
//! out of the mask or into it for how wide its edge fades at that place -- the
//! widths eased from one feather point to the next --; a point already there
//! is dragged by its handle (or its seat on the outline) to change it, and
//! Ctrl+click takes it away. A feather point is `{at, width}` on its mask,
//! `at` the point the segment starts at plus how far along it; the render
//! works them into the mask's shape (wavy_render::featherpts).
//!
//! A press and its drag are one undo step, so are taking one away and adding
//! one (the drag after adding it is part of that step).

use std::sync::Arc;

use eframe::egui::{self, Color32, Modifiers, Pos2, Shape, Stroke};
use wavy_core::project::{Json, Object, Wtf8};
use wavy_render::{featherpts, maskshapes};

use crate::app::State;
use crate::maskedit::{self, View};

type Point = (f64, f64);

/// The feather point held: which layer, which mask, which of its feather
/// points, and whether the gesture has its undo step yet.
struct Held {
    layer: Wtf8,
    mask: usize,
    index: usize,
    kept: bool,
}

#[derive(Default)]
pub struct FeatherTool {
    held: Option<Held>,
}

impl FeatherTool {
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }
}

fn feather_list(mask: &Object) -> Vec<Json> {
    mask.get("featherPoints").and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default()
}

/// The mask with its feather points set (none left: the key taken away).
fn with_list(mut mask: Object, list: Vec<Json>) -> Json {
    if list.is_empty() {
        mask.remove("featherPoints");
    } else {
        mask.insert("featherPoints", Json::Array(list));
    }
    Json::Object(mask)
}

/// Where feather point `at` sits on the outline and the way out of the mask
/// from there (nothing at a place the outline has no heading).
fn seat_and_out(points: &[Json], at: f64) -> (Point, Point) {
    featherpts::outward(points, at).unwrap_or_else(|| (featherpts::outline_place(points, at, true).map_or((0.0, 0.0), |p| p.0), (0.0, 0.0)))
}

/// The layer the tool works on: the chosen one, with masks, in the Main shown.
fn layer_of(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.masks.is_empty() && l.group_id == s.group))
}

/// A press at `at` on the screen with the tool in hand. True when it did
/// something (grabbed a feather point, took one away or put one down).
pub fn press(s: &mut State, at: Pos2, modifiers: Modifiers, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    release(s);
    let Some(li) = layer_of(s) else {
        s.status = "Select a layer with a mask: the Feather Point tool puts feather points on its outlines.".into();
        return false;
    };
    let layer_id = s.scene.layers[li].id.clone();
    let count = s.scene.layers[li].masks.len();
    let world = maskedit::world(s, li);
    let order = maskedit::order(count, maskedit::chosen_mask(s, li));
    let carries: Vec<Point> = (0..count).map(|m| maskedit::carry(s, li, m)).collect();
    let points: Vec<Vec<Json>> = (0..count).map(|m| maskedit::outline_points(s, li, m)).collect();
    let view = |m: usize| View { world: &world, carry: carries[m], to_screen };
    let taking = modifiers.command;
    // A feather point's handle, or where it sits on the outline.
    for &m in &order {
        let mask = maskedit::object(&s.scene.layers[li], m);
        let list = feather_list(&mask);
        for k in (0..list.len()).rev() {
            let Some(fp) = list[k].as_object() else { continue };
            let (seat, out) = seat_and_out(&points[m], fp.double_or("at", 0.0));
            let width = fp.double_or("width", 0.0);
            let reach = (seat.0 + out.0 * width, seat.1 + out.1 * width);
            if view(m).off(reach, at) > 7.0 && view(m).off(seat, at) > 7.0 {
                continue;
            }
            s.masks.selected = Some((layer_id.clone(), m));
            if taking {
                let mut kept = list.clone();
                kept.remove(k);
                s.change(|scene| Arc::make_mut(&mut scene.layers[li]).masks[m] = with_list(mask.clone(), kept));
                s.status = "Took the feather point away (Ctrl+Z brings it back).".into();
                return true;
            }
            s.feather_tool.held = Some(Held { layer: layer_id, mask: m, index: k, kept: false });
            return true;
        }
    }
    if taking {
        return false;
    }
    // The nearest outline within six pixels: a new feather point goes there.
    let mut best: Option<(usize, f64, f32)> = None;
    for &m in &order {
        let closed = maskshapes::closed(&maskedit::object(&s.scene.layers[li], m));
        for i in 0..points[m].len() {
            let Some(j) = maskshapes::next_node(&points[m], i, closed) else { continue };
            let (u, off) = maskedit::nearest_on(&view(m), &maskedit::segment(&points[m], i, j), at);
            if off < best.map_or(6.0, |b| b.2) {
                best = Some((m, i as f64 + u, off));
            }
        }
    }
    let Some((m, along, _)) = best else {
        s.status = "Click on a mask's outline to put a feather point there.".into();
        return false;
    };
    let mask = maskedit::object(&s.scene.layers[li], m);
    let mut list = feather_list(&mask);
    let mut fp = Object::new();
    fp.insert("at", Json::Double(along));
    fp.insert("width", Json::Double(0.0));
    list.push(Json::Object(fp));
    let index = list.len() - 1;
    s.change(|scene| Arc::make_mut(&mut scene.layers[li]).masks[m] = with_list(mask.clone(), list));
    s.masks.selected = Some((layer_id.clone(), m));
    s.feather_tool.held = Some(Held { layer: layer_id, mask: m, index, kept: true });
    true
}

/// A feather point held: its width is how far the pointer (`main`, in the
/// Main) is out of the mask -- or into it -- across the outline where it sits,
/// to a tenth of a pixel.
pub fn drag(s: &mut State, main: Point) {
    let Some((layer, m, index, kept)) = s.feather_tool.held.as_ref().map(|h| (h.layer.clone(), h.mask, h.index, h.kept)) else { return };
    let Some(li) = layer_of(s).filter(|&i| s.scene.layers[i].id == layer && m < s.scene.layers[i].masks.len()) else { return };
    let mask = maskedit::object(&s.scene.layers[li], m);
    let mut list = feather_list(&mask);
    let Some(mut fp) = list.get(index).and_then(Json::as_object).cloned() else { return };
    let Some(back) = wavy_render::raster::inverted(&maskedit::world(s, li)) else { return };
    let (seat, out) = seat_and_out(&maskedit::outline_points(s, li, m), fp.double_or("at", 0.0));
    let carry = maskedit::carry(s, li, m);
    let there = back.map(main.0, main.1);
    let local = (there.0 - carry.0, there.1 - carry.1);
    let width = (((local.0 - seat.0) * out.0 + (local.1 - seat.1) * out.1) * 10.0).round() / 10.0;
    let width = width.clamp(-10000.0, 10000.0);
    if (width - fp.double_or("width", 0.0)).abs() < 1e-9 {
        return;
    }
    if !kept {
        s.history.checkpoint(&s.scene);
        if let Some(h) = &mut s.feather_tool.held {
            h.kept = true;
        }
    }
    fp.insert("width", Json::Double(width));
    list[index] = Json::Object(fp);
    Arc::make_mut(&mut s.scene.layers[li]).masks[m] = with_list(mask, list);
    s.mark();
    s.status = format!("Feather point: {:.1} px {} the mask.", width.abs(), if width < 0.0 { "into" } else { "out of" });
}

pub fn release(s: &mut State) {
    s.feather_tool.held = None;
}

/// The feather points of mask `m` (its outline `points`, in colour `colour`):
/// each a diamond where it sits on the outline, its handle as far out (or in)
/// as its width, and -- dashed -- the line its edge fades to. `view` is the
/// mask's.
pub fn draw(painter: &egui::Painter, s: &State, view: &View, layer: &Wtf8, m: usize, points: &[Json], mask: &Object, colour: Color32) {
    let list = feather_list(mask);
    if list.is_empty() {
        return;
    }
    for ring in featherpts::edge(points, &list) {
        let line: Vec<Pos2> = ring.iter().map(|&p| view.screen(p)).collect();
        painter.extend(Shape::dashed_line(&line, Stroke::new(1.0, colour), 5.0, 3.0));
    }
    let dark = Color32::from_rgb(20, 22, 28);
    for (k, fp) in list.iter().enumerate() {
        let Some(fp) = fp.as_object() else { continue };
        let (place, out) = seat_and_out(points, fp.double_or("at", 0.0));
        let width = fp.double_or("width", 0.0);
        let seat = view.screen(place);
        let reach = view.screen((place.0 + out.0 * width, place.1 + out.1 * width));
        let held = s.feather_tool.held.as_ref().is_some_and(|h| h.layer == *layer && h.mask == m && h.index == k);
        painter.line_segment([seat, reach], Stroke::new(1.0, colour));
        let diamond = vec![seat + egui::vec2(0.0, -3.5), seat + egui::vec2(3.5, 0.0), seat + egui::vec2(0.0, 3.5), seat + egui::vec2(-3.5, 0.0)];
        painter.add(Shape::convex_polygon(diamond, dark, Stroke::new(1.0, colour)));
        painter.circle(reach, 3.5, if held { colour } else { dark }, Stroke::new(1.0, colour));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::Tool;
    use wavy_core::project::slot;

    fn state() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 50.0;
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        maskedit::test_mask(&mut s);
        s.viewer.tool = Tool::FeatherPoint;
        s
    }

    fn at(x: f64, y: f64) -> Pos2 {
        Pos2::new(x as f32, y as f32)
    }

    fn marks(s: &State) -> Vec<(f64, f64)> {
        let o = s.scene.layers[0].masks[0].as_object().unwrap();
        feather_list(o).iter().filter_map(Json::as_object).map(|fp| (fp.double_or("at", -1.0), fp.double_or("width", -1.0))).collect()
    }

    #[test]
    fn a_click_on_an_outline_puts_a_feather_point_and_a_drag_widens_it() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        let steps = s.history.steps().0;
        // The mask is (60, 10) to (140, 90) in the Main; its top edge's middle is (100, 10).
        assert!(press(&mut s, at(100.0, 12.0), Modifiers::NONE, &to_screen));
        assert!(s.feather_tool.is_held());
        let m = marks(&s);
        assert_eq!(m.len(), 1);
        assert!((m[0].0 - 0.5).abs() < 0.02 && m[0].1 == 0.0, "{m:?}");
        // Dragged 10.04 above the edge, to a tenth: 10 out of the mask; below it, 5 into it.
        drag(&mut s, (100.0, -0.04));
        assert_eq!(marks(&s)[0].1, 10.0);
        drag(&mut s, (100.0, 15.0));
        assert_eq!(marks(&s)[0].1, -5.0);
        release(&mut s);
        assert!(!s.feather_tool.is_held());
        assert_eq!(s.history.steps().0, steps + 1, "putting down and widening it is one step");
        // Held again by its handle (5 into the mask: at (100, 15)) and widened in a step of its own.
        assert!(press(&mut s, at(100.0, 15.0), Modifiers::NONE, &to_screen));
        assert_eq!(marks(&s).len(), 1);
        drag(&mut s, (100.0, 0.0));
        release(&mut s);
        assert_eq!(marks(&s)[0].1, 10.0);
        assert_eq!(s.history.steps().0, steps + 2);
        // Ctrl+click on its seat takes it away; one step, undone it is back.
        assert!(press(&mut s, at(100.0, 10.0), Modifiers::COMMAND, &to_screen));
        assert!(marks(&s).is_empty());
        assert!(s.scene.layers[0].masks[0].as_object().unwrap().get("featherPoints").is_none());
        s.undo();
        assert_eq!(marks(&s).len(), 1);
    }

    #[test]
    fn a_click_away_from_every_outline_does_nothing() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        let steps = s.history.steps().0;
        assert!(!press(&mut s, at(100.0, 50.0), Modifiers::NONE, &to_screen));
        assert_eq!(s.status, "Click on a mask's outline to put a feather point there.");
        assert_eq!(s.history.steps().0, steps);
        assert!(marks(&s).is_empty());
    }
}
