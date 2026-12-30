//! What the viewer draws over the picture for the things that draw nothing
//! (main.cpp's Preview): a lamp where each light stands, the line the chosen
//! one shines along, and, looked at from a side (View > 3D View,
//! paintThreeDView), the Main's frame, each 3D layer's outline, each camera
//! with what it takes in, each light, and which side it is.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Scene};

use crate::app::State;
use crate::camerasolve::project_scene_point;

const CHOSEN: Color32 = Color32::from_rgb(0x2D, 0x8C, 0xFF);

fn shade() -> Color32 {
    Color32::from_rgba_unmultiplied(20, 20, 26, 190)
}

fn aiming() -> Color32 {
    Color32::from_rgb(255, 210, 122)
}

/// The scene's point as a point on the screen, or None behind the camera.
fn on_screen(shown: &Scene, frame: f64, p: [f32; 3], to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Pos2> {
    let (x, y) = project_scene_point(shown, frame, [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])?;
    Some(to_screen(x, y))
}

/// A dashed line with its shade under it.
fn dashed(painter: &Painter, from: Pos2, to: Pos2) {
    for stroke in [Stroke::new(3.0, shade()), Stroke::new(1.2, aiming())] {
        painter.extend(Shape::dashed_line(&[from, to], stroke, 4.0, 3.0));
    }
}

fn rays(painter: &Painter, lamp: Pos2, inner: f32, outer: f32, stroke: Stroke) {
    for ray in 0..8 {
        let angle = ray as f32 * std::f32::consts::FRAC_PI_4;
        let way = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([lamp + way * inner, lamp + way * outer], stroke);
    }
}

fn light_colour(shown: &Scene, li: usize) -> Color32 {
    let c = shown.layers[li].color;
    if !c.valid {
        return Color32::WHITE;
    }
    let [r, g, b, _] = c.rgba_f();
    Color32::from_rgb((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

/// Where a light is aimed at `frame`: the layer it keeps aimed at, else its
/// own aim.
fn aim_of(frames: &Frames, li: usize, frame: f64, t: f64) -> [f32; 3] {
    frames.aim_point(li, frame).unwrap_or_else(|| [slot::LIGHT_AIM_X, slot::LIGHT_AIM_Y, slot::LIGHT_AIM_Z].map(|i| frames.value(li, i as i32, t) as f32))
}

fn anchor_of(frames: &Frames, li: usize, frame: f64, t: f64) -> [f32; 3] {
    let at = [slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z].map(|i| frames.value(li, i as i32, t) as f32);
    frames.world_matrix(li, frame).map(at)
}

/// A light draws nothing of its own: a lamp shows where each one is, and for
/// the chosen one, the line it shines along to its aim.
pub fn lamps(painter: &Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    if !s.scene.layers.iter().any(|l| l.kind == "light") {
        return;
    }
    let scene = &s.scene;
    let frame = scene.frame;
    let frames = Frames::new(scene);
    for (li, light) in scene.layers.iter().enumerate() {
        let t = frame - light.start;
        if light.kind != "light" || !light.visible || light.group_id != s.group || t < 0.0 || t >= light.duration {
            continue;
        }
        let Some(lamp) = on_screen(scene, frame, anchor_of(&frames, li, frame, t), to_screen) else { continue };
        let chosen = s.chosen == Some(li);
        let colour = light_colour(scene, li);
        // Spot and Sun shine somewhere.
        if chosen && (light.light_kind == 1 || light.light_kind == 2) {
            if let Some(target) = on_screen(scene, frame, aim_of(&frames, li, frame, t), to_screen) {
                dashed(painter, lamp, target);
                for way in [Vec2::new(5.0, 5.0), Vec2::new(5.0, -5.0)] {
                    painter.line_segment([target - way, target + way], Stroke::new(3.0, shade()));
                    painter.line_segment([target - way, target + way], Stroke::new(1.2, aiming()));
                }
            }
        }
        let radius = 6.0;
        rays(painter, lamp, radius + 3.0, radius + 7.0, Stroke::new(3.2, shade()));
        rays(painter, lamp, radius + 3.0, radius + 7.0, Stroke::new(1.4, colour));
        let rim = if chosen { Stroke::new(2.0, CHOSEN) } else { Stroke::new(1.5, Color32::from_rgb(20, 20, 26)) };
        painter.circle(lamp, radius, colour, rim);
    }
}

/// View > 3D View, over the picture: the Main's own frame, each 3D layer's
/// outline (a line when it is seen edge on), each camera with what it takes
/// in as far as its picture, each light.
pub fn side(painter: &Painter, s: &mut State, shown: &Scene, plate: Rect, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    marks(painter, s, shown, to_screen);
    // Which side this is, and the way back; with a layout of several views each
    // pane says which it is itself.
    if s.panes.layout == crate::panes::Layout::One {
        label(painter, plate, s.viewer.side.view);
    }
}

/// The marks of `side` without its label: what a pane of a layout draws over
/// its picture.
pub fn marks(painter: &Painter, s: &mut State, shown: &Scene, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    if shown.width <= 0 || shown.height <= 0 {
        return;
    }
    let frame = s.scene.frame;
    let chosen_id = s.chosen.and_then(|i| s.scene.layers.get(i)).map(|l| l.id.clone()).unwrap_or_default();
    let (w, h) = (shown.width as f32, shown.height as f32);
    let see = |p: [f32; 3]| on_screen(shown, frame, p, to_screen);
    // The Main's own frame at depth 0: where the 2D layers lie.
    let corners: Option<Vec<Pos2>> = [[0.0, 0.0, 0.0], [w, 0.0, 0.0], [w, h, 0.0], [0.0, h, 0.0]].into_iter().map(see).collect();
    if let Some(mut line) = corners {
        line.push(line[0]);
        painter.extend(Shape::dashed_line(&line, Stroke::new(1.0, Color32::from_white_alpha(80)), 4.0, 2.0));
    }
    let frames = Frames::new(shown);
    for li in 0..shown.layers.len() {
        let l = shown.layers[li].clone();
        if !l.three_d || !l.visible || frame < l.start || frame >= l.start + l.duration || l.kind == "audio" || l.is_structure() {
            continue;
        }
        let t = frame - l.start;
        let place = frames.world_matrix(li, frame);
        let chosen = l.id == chosen_id;
        if l.kind == "camera" {
            // Where it stands, and what it takes in as far as its picture lies.
            let zoom = frames.value(li, slot::CAMERA_ZOOM as i32, t).max(1.0) as f32;
            let (across, down) = (w / 2.0, h / 2.0);
            let Some(eye) = see(place.map([0.0, 0.0, 0.0])) else { continue };
            let picture: Option<Vec<Pos2>> = [[-across, -down, zoom], [across, -down, zoom], [across, down, zoom], [-across, down, zoom]].into_iter().map(|c| see(place.map(c))).collect();
            let Some(picture) = picture else { continue };
            let ink = if chosen { CHOSEN } else { Color32::from_rgb(200, 220, 255) };
            for stroke in [Stroke::new(3.0, shade()), Stroke::new(1.2, ink)] {
                for &corner in &picture {
                    painter.line_segment([eye, corner], stroke);
                }
                painter.add(Shape::closed_line(picture.clone(), stroke));
                let box_ = Rect::from_center_size(eye, Vec2::splat(8.0));
                painter.add(Shape::closed_line(vec![box_.left_top(), box_.right_top(), box_.right_bottom(), box_.left_bottom()], stroke));
            }
            // Keeping aimed at a layer: a dashed line to where it looks.
            if let Some(aimed) = frames.aim_point(li, frame).and_then(see) {
                dashed(painter, eye, aimed);
            }
            continue;
        }
        if l.kind == "light" {
            let Some(lamp) = see(anchor_of(&frames, li, frame, t)) else { continue };
            let colour = if chosen { CHOSEN } else { light_colour(shown, li) };
            if l.light_kind == 1 || l.light_kind == 2 {
                if let Some(aim) = see(aim_of(&frames, li, frame, t)) {
                    dashed(painter, lamp, aim);
                }
            }
            for stroke in [Stroke::new(3.2, shade()), Stroke::new(1.4, colour)] {
                painter.circle_stroke(lamp, 4.5, stroke);
                rays(painter, lamp, 7.0, 11.0, stroke);
            }
            continue;
        }
        // A layer's outline in its own plane.
        let b = s.renderer_ready().content_bounds(shown, li, frame);
        let outline: Option<Vec<Pos2>> = [(b.x, b.y), (b.x + b.w, b.y), (b.x + b.w, b.y + b.h), (b.x, b.y + b.h)].into_iter().map(|(x, y)| see(place.map([x as f32, y as f32, 0.0]))).collect();
        let Some(mut outline) = outline else { continue };
        let empty = l.kind == "empty";
        let ink = if chosen {
            CHOSEN
        } else if empty {
            Color32::from_rgb(0xFF, 0xB8, 0x4D)
        } else {
            Color32::from_rgba_unmultiplied(235, 235, 235, 220)
        };
        outline.push(outline[0]);
        for stroke in [Stroke::new(if chosen { 3.4 } else { 2.6 }, shade()), Stroke::new(if chosen { 1.6 } else { 1.0 }, ink)] {
            if empty {
                painter.extend(Shape::dashed_line(&outline, stroke, 4.0, 3.0));
            } else {
                painter.add(Shape::line(outline.clone(), stroke));
            }
        }
    }
}

/// Which side this is, and the way back.
fn label(painter: &Painter, plate: Rect, view: usize) {
    let words = if view == wavy_core::view3d::CUSTOM {
        "Custom View (the Camera tool turns it; F12: Active Camera)".to_string()
    } else {
        format!("{} (F12: Active Camera)", wavy_core::view3d::title(view))
    };
    let area = plate.intersect(painter.clip_rect());
    let text = painter.layout_no_wrap(words, eframe::egui::FontId::proportional(12.0), Color32::from_rgb(240, 240, 240));
    let at = Rect::from_min_size(area.left_top() + Vec2::new(6.0, 22.0), Vec2::new(text.size().x + 28.0, text.size().y + 8.0));
    painter.rect_filled(at, 5.0, Color32::from_black_alpha(160));
    painter.circle_filled(Pos2::new(at.left() + 12.0, at.center().y), 4.5, Color32::from_rgb(110, 190, 255));
    painter.galley(Pos2::new(at.left() + 22.0, at.center().y - text.size().y / 2.0), text, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;
    use std::sync::Arc;

    #[test]
    fn lamps_and_side_marks_draw() {
        let mut s = State::for_tests();
        s.add("light/Spot");
        s.add("camera");
        s.add("fill");
        Arc::make_mut(&mut s.scene.layers[0]).three_d = true;
        s.chosen = Some(2);
        let mut shown = s.scene.clone();
        let framed = wavy_core::view3d::ViewBox::of_main(&shown);
        wavy_core::view3d::aim(&mut shown, 2, &framed, 0.8, 0.0, 0.0);
        let ctx = egui::Context::default();
        let mut drawn = 0;
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let plate = ui.max_rect();
                let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
                lamps(ui.painter(), &s, &to_screen);
                side(ui.painter(), &mut s, &shown, plate, &to_screen);
            });
            out.textures_delta.clear();
            drawn = out.shapes.len();
        }
        // The frame's dashes, the camera, the lamp with its rays, the fill.
        assert!(drawn > 40, "{drawn}");
    }
}
