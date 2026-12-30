//! A gradient of colour stops, as the gradient editors of After Effects and
//! Photoshop show one: the gradient on a bar over a checkerboard, its stops
//! as markers beneath it, and above it a diamond between each two stops.
//!
//! * A press on a stop picks it; dragged along the bar it moves, and dragged
//!   well below the bar it is taken away (two always stay).
//! * A press on the bar where no stop is adds one there, of the colour there.
//! * A diamond dragged moves where the two stops' colours meet half and half.
//! * Under the bar, the picked stop's colour and place, to set by hand.
//! * Right-click: reverse it, or back to black and white.
//!
//! The stops are wavy_sdk's, as an effect's WFX_GRADIENT parameter keeps them.

use std::hash::Hash;

use eframe::egui::{self, epaint::Vertex, Color32, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use wavy_sdk::{gradient_at, gradient_tidied, gradient_values, GradientStop, PLAIN_GRADIENT, WFX_GRADIENT_STOPS};

use super::{Edit, Num};
use crate::theme::hex;
use crate::touch::small::Held as _;

/// The bar's height, and how far it stands in from the sides.
const BAR: f32 = 16.0;
const SIDE: f32 = 8.0;
/// The room above the bar, for the diamonds, and the whole of the drawing.
const ABOVE: f32 = 11.0;
const HEIGHT: f32 = 46.0;
/// How far below the drawing a stop is dragged to be taken away.
const AWAY: f32 = 18.0;

/// What is held between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Stop(usize),
    Mid(usize),
}

#[derive(Clone, Copy, Debug, Default)]
struct Kept {
    picked: usize,
    held: Option<Held>,
    /// The stop held is below the bar far enough to go on release.
    away: bool,
    /// The press has changed something: its undo step is under way.
    began: bool,
}

/// The colour at `t` of these stops.
fn sample(stops: &[GradientStop], t: f32) -> [f32; 4] {
    gradient_at(&gradient_values(stops), t)
}

/// Stop `k` moved to its place among the others by place; where it is now.
fn reorder(stops: &mut [GradientStop], mut k: usize) -> usize {
    while k > 0 && stops[k - 1].at > stops[k].at {
        stops.swap(k - 1, k);
        k -= 1;
    }
    while k + 1 < stops.len() && stops[k + 1].at < stops[k].at {
        stops.swap(k, k + 1);
        k += 1;
    }
    k
}

fn colour32(c: [f32; 4]) -> Color32 {
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(to8(c[0]), to8(c[1]), to8(c[2]), to8(c[3]))
}

/// The gradient `stops` (put right as it is drawn): what an edit of it did.
pub fn gradient(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, stops: &mut Vec<GradientStop>, help: &str) -> Edit {
    let id = ui.scope_id().with(("params gradient", salt));
    let mut kept: Kept = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut edit = Edit::default();
    let tidy = gradient_tidied(stops);
    if *stops != tidy {
        *stops = tidy;
    }
    let width = ui.available_width().max(80.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::click_and_drag());
    let bar = Rect::from_min_size(Pos2::new(rect.left() + SIDE, rect.top() + ABOVE), Vec2::new(rect.width() - 2.0 * SIDE, BAR));
    let x_of = |t: f32| bar.left() + t * bar.width();
    let t_of = |x: f32| ((x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    let mid_x = |stops: &[GradientStop], k: usize| x_of(stops[k].at + (stops[k + 1].at - stops[k].at) * stops[k].mid);
    let (pressed, down, pointer) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos()));
    let enabled = ui.is_enabled();

    // A press: the stop, the diamond or the place on the bar under it.
    if pressed && enabled {
        if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
            let on_stop = (0..stops.len()).rev().find(|&k| (p.x - x_of(stops[k].at)).abs() <= 7.0 && p.y >= bar.bottom() - 2.0);
            let on_mid = (0..stops.len() - 1).find(|&k| (p.x - mid_x(stops, k)).abs() <= 5.0 && p.y < bar.top());
            if let Some(k) = on_stop {
                kept = Kept { picked: k, held: Some(Held::Stop(k)), away: false, began: false };
            } else if let Some(k) = on_mid {
                kept = Kept { held: Some(Held::Mid(k)), away: false, began: false, ..kept };
            } else if bar.expand2(Vec2::new(0.0, 3.0)).contains(p) && stops.len() < WFX_GRADIENT_STOPS {
                let at = t_of(p.x);
                stops.push(GradientStop::new(at, sample(stops, at)));
                let last = stops.len() - 1;
                let k = reorder(stops, last);
                kept = Kept { picked: k, held: Some(Held::Stop(k)), away: false, began: true };
                edit.began = true;
                edit.changed = true;
            }
        }
    }
    // A drag of what was pressed, and its end.
    if let Some(held) = kept.held {
        if down {
            if let Some(p) = pointer {
                let before = stops.clone();
                match held {
                    Held::Stop(k) if k < stops.len() => {
                        stops[k].at = t_of(p.x);
                        kept.away = stops.len() > 2 && p.y > rect.bottom() + AWAY;
                        let k = reorder(stops, k);
                        kept.picked = k;
                        kept.held = Some(Held::Stop(k));
                    }
                    Held::Mid(k) if k + 1 < stops.len() => {
                        let (a, b) = (x_of(stops[k].at), x_of(stops[k + 1].at));
                        if b - a > 1.0 {
                            stops[k].mid = ((p.x - a) / (b - a)).clamp(0.05, 0.95);
                        }
                    }
                    _ => kept.held = None,
                }
                if *stops != before {
                    edit.began |= !kept.began;
                    kept.began = true;
                    edit.changed = true;
                }
            }
        } else {
            if let (Some(Held::Stop(k)), true) = (kept.held, kept.away) {
                if k < stops.len() && stops.len() > 2 {
                    stops.remove(k);
                    kept.picked = k.min(stops.len() - 1);
                    edit.began |= !kept.began;
                    kept.began = true;
                    edit.changed = true;
                }
            }
            edit.ended |= kept.began;
            kept = Kept { picked: kept.picked, ..Kept::default() };
        }
    }
    kept.picked = kept.picked.min(stops.len() - 1);

    // The checkerboard under the bar, for where it is clear.
    let painter = ui.painter();
    let cell = 5.0;
    let mut y = bar.top();
    let mut row = 0;
    while y < bar.bottom() {
        let mut x = bar.left();
        let mut column = row;
        while x < bar.right() {
            let square = Rect::from_min_max(Pos2::new(x, y), Pos2::new((x + cell).min(bar.right()), (y + cell).min(bar.bottom())));
            painter.rect_filled(square, 0.0, hex(if column % 2 == 0 { 0x5A5A5A } else { 0x3A3A3A }));
            x += cell;
            column += 1;
        }
        y += cell;
        row += 1;
    }
    // The gradient itself, in thin columns blended one into the next.
    let values = gradient_values(stops);
    let mut mesh = Mesh::default();
    let columns = (bar.width() / 3.0).ceil().max(2.0) as usize;
    for i in 0..=columns {
        let t = i as f32 / columns as f32;
        let colour = colour32(gradient_at(&values, t));
        let x = x_of(t);
        mesh.vertices.push(Vertex { pos: Pos2::new(x, bar.top()), uv: egui::epaint::WHITE_UV, color: colour });
        mesh.vertices.push(Vertex { pos: Pos2::new(x, bar.bottom()), uv: egui::epaint::WHITE_UV, color: colour });
        if i > 0 {
            let at = (i as u32) * 2;
            mesh.indices.extend_from_slice(&[at - 2, at - 1, at, at - 1, at + 1, at]);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(bar, 1.0, Stroke::new(1.0, hex(0x50566A)), StrokeKind::Outside);
    // The diamonds between the stops.
    for k in 0..stops.len() - 1 {
        let x = mid_x(stops, k);
        let c = Pos2::new(x, bar.top() - 5.0);
        let lit = kept.held == Some(Held::Mid(k));
        let points = vec![Pos2::new(c.x, c.y - 4.0), Pos2::new(c.x + 4.0, c.y), Pos2::new(c.x, c.y + 4.0), Pos2::new(c.x - 4.0, c.y)];
        painter.add(Shape::convex_polygon(points, hex(if lit { 0xFFFFFF } else { 0x8A94A6 }), Stroke::NONE));
    }
    // The stops, the picked one ringed in white; one about to go, faint.
    for (k, s) in stops.iter().enumerate() {
        let x = x_of(s.at);
        let top = bar.bottom() + 1.0;
        let going = kept.away && kept.held == Some(Held::Stop(k));
        let [r, g, b, _] = colour32([s.rgba[0], s.rgba[1], s.rgba[2], 1.0]).to_array();
        let fill = Color32::from_rgba_unmultiplied(r, g, b, if going { 70 } else { 255 });
        let edge = if k == kept.picked { hex(0xFFFFFF) } else { hex(0x6C7A8F) };
        let points = vec![Pos2::new(x, top), Pos2::new(x + 6.0, top + 6.0), Pos2::new(x + 6.0, top + 15.0), Pos2::new(x - 6.0, top + 15.0), Pos2::new(x - 6.0, top + 6.0)];
        painter.add(Shape::convex_polygon(points, fill, Stroke::new(if k == kept.picked { 1.5 } else { 1.0 }, edge)));
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let response = if help.is_empty() { response } else { response.on_hover_text(help) };
    // Its menu: reversed, or plain again.
    response.held_menu(|ui| {
        if ui.button("Reverse Gradient").clicked() {
            let reversed: Vec<GradientStop> = stops.iter().rev().zip(stops.iter().rev().skip(1).map(|s| s.mid).chain(std::iter::once(0.5))).map(|(s, mid)| GradientStop { at: 1.0 - s.at, rgba: s.rgba, mid: 1.0 - mid }).collect();
            *stops = gradient_tidied(&reversed);
            edit.merge(Edit::AT_ONCE);
            ui.close();
        }
        if ui.button("Black to White").clicked() {
            *stops = PLAIN_GRADIENT.to_vec();
            edit.merge(Edit::AT_ONCE);
            ui.close();
        }
    });

    // The picked stop's colour and place, and a way to take it away.
    let k = kept.picked;
    ui.horizontal(|ui| {
        ui.add_space(SIDE);
        let (at, _) = ui.allocate_exact_size(Vec2::new(30.0, 14.0), Sense::hover());
        let mut rgba = stops[k].rgba;
        let (picked, _) = super::swatch_at(ui, at, ("gradient stop colour", id), &mut rgba, "The picked stop's colour", super::swatch::LINE, ("Gradient Stop", true));
        if picked.changed {
            stops[k].rgba = rgba;
        }
        edit.merge(picked);
        ui.add_space(6.0);
        let mut place = f64::from(stops[k].at) * 100.0;
        let moved = super::number(ui, ("gradient stop place", id), &mut place, &Num::new(0.0, 100.0).step(0.1).decimals(1).suffix(" %"));
        if moved.changed {
            stops[k].at = (place / 100.0) as f32;
            kept.picked = reorder(stops, k);
        }
        edit.merge(moved);
        ui.add_space(6.0);
        let gone = ui.add_enabled(stops.len() > 2 && enabled, egui::Button::new("Remove Stop").small()).on_hover_text("Take the picked stop away (or drag it off the bar)");
        if gone.clicked() && stops.len() > 2 {
            stops.remove(k);
            kept.picked = k.min(stops.len() - 1);
            edit.merge(Edit::AT_ONCE);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, kept));
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::Event;

    /// The editor drawn 216 wide at the top left: its bar runs from x 8 to
    /// 208, its top at 11 and its bottom at 27; the stops' markers below.
    fn draw(bench: &mut Bench, events: Vec<Event>, stops: &mut Vec<GradientStop>, edits: &mut Vec<Edit>) {
        bench.frame(events, |ui| {
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(216.0, 140.0))));
            let edit = gradient(&mut inside, "test", stops, "");
            if edit != Edit::default() {
                edits.push(edit);
            }
        });
    }

    /// A press on the bar adds a stop of the colour there; a stop dragged
    /// moves, and dragged far below goes; a diamond dragged moves where two
    /// stops meet halfway. Each press is one undo step.
    #[test]
    fn stops_are_added_moved_and_taken_away() {
        let mut bench = Bench::new();
        let mut stops = PLAIN_GRADIENT.to_vec();
        let mut edits = Vec::new();
        draw(&mut bench, vec![moved(108.0, 19.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(108.0, 19.0, true)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(108.0, 19.0, false)], &mut stops, &mut edits);
        assert_eq!(stops.len(), 3);
        assert!((stops[1].at - 0.5).abs() < 1e-6 && (stops[1].rgba[0] - 0.5).abs() < 0.01, "{stops:?}");
        // The new stop dragged along to three quarters.
        draw(&mut bench, vec![moved(108.0, 35.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(108.0, 35.0, true)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(130.0, 35.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(158.0, 35.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(158.0, 35.0, false)], &mut stops, &mut edits);
        assert!((stops[1].at - 0.75).abs() < 1e-6, "{stops:?}");
        // The diamond between the first two, from halfway to a quarter.
        let x = 8.0 + 200.0 * 0.375;
        draw(&mut bench, vec![moved(x, 6.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(x, 6.0, true)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(x - 20.0, 6.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(8.0 + 200.0 * 0.1875, 6.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(8.0 + 200.0 * 0.1875, 6.0, false)], &mut stops, &mut edits);
        assert!((stops[0].mid - 0.25).abs() < 1e-3, "{stops:?}");
        // The middle stop dragged off below: taken away on release.
        draw(&mut bench, vec![moved(158.0, 35.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(158.0, 35.0, true)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(158.0, 80.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(158.0, 100.0)], &mut stops, &mut edits);
        assert_eq!(stops.len(), 3, "still there while held");
        draw(&mut bench, vec![button(158.0, 100.0, false)], &mut stops, &mut edits);
        assert_eq!(stops.len(), 2);
        // Four presses, four undo steps, each ended.
        assert_eq!(edits.iter().filter(|e| e.began).count(), 4, "{edits:?}");
        assert_eq!(edits.iter().filter(|e| e.ended).count(), 4, "{edits:?}");
        // The two that stay cannot be taken away.
        draw(&mut bench, vec![moved(8.0, 35.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(8.0, 35.0, true)], &mut stops, &mut edits);
        draw(&mut bench, vec![moved(8.0, 100.0)], &mut stops, &mut edits);
        draw(&mut bench, vec![button(8.0, 100.0, false)], &mut stops, &mut edits);
        assert_eq!(stops.len(), 2);
    }
}
