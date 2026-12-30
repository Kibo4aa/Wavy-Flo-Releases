//! The Timeline's marks (Timeline::paintBody's lambdas): the eye, the solo
//! ring, the padlock, the speaker, the cube, the motion blur dots, the tuck
//! tray, and each kind of layer's icon beside its name.

use eframe::egui::{Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

use crate::theme::hex;

fn p(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

fn cubic(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> Vec<Pos2> {
    (0..=10)
        .map(|k| {
            let t = k as f32 / 10.0;
            let u = 1.0 - t;
            p(
                u * u * u * a.x + 3.0 * u * u * t * b.x + 3.0 * u * t * t * c.x + t * t * t * d.x,
                u * u * u * a.y + 3.0 * u * u * t * b.y + 3.0 * u * t * t * c.y + t * t * t * d.y,
            )
        })
        .collect()
}

/// A shape whose every edge the middle sees (a star, a folder), filled as a
/// fan about it.
pub fn fan(painter: &Painter, middle: Pos2, points: &[Pos2], colour: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(middle, colour);
    for &at in points {
        mesh.colored_vertex(at, colour);
    }
    let n = points.len() as u32;
    for k in 0..n {
        mesh.add_triangle(0, 1 + k, 1 + (k + 1) % n);
    }
    painter.add(Shape::mesh(mesh));
}

pub fn eye(painter: &Painter, cx: f32, cy: f32, visible: bool) {
    if visible {
        let mut points = cubic(p(cx - 5.0, cy), p(cx - 2.5, cy - 3.5), p(cx + 2.5, cy - 3.5), p(cx + 5.0, cy));
        points.extend(cubic(p(cx + 5.0, cy), p(cx + 2.5, cy + 3.5), p(cx - 2.5, cy + 3.5), p(cx - 5.0, cy)));
        painter.add(Shape::closed_line(points, Stroke::new(1.0, hex(0xE2E2E2))));
        painter.circle_filled(p(cx, cy), 1.8, hex(0xE2E2E2));
    } else {
        painter.add(Shape::line(cubic(p(cx - 5.0, cy), p(cx - 2.5, cy + 2.5), p(cx + 2.5, cy + 2.5), p(cx + 5.0, cy)), Stroke::new(1.0, hex(0x555558))));
    }
}

/// Isolate: a ring with a dot, lit when the layer is isolated; faint when
/// another is and this one is not.
pub fn solo(painter: &Painter, cx: f32, cy: f32, on: bool, dimmed: bool) {
    let ink = hex(if on { 0xFFC94D } else if dimmed { 0x353538 } else { 0xB0B0B8 });
    painter.circle_stroke(p(cx, cy), 5.0, Stroke::new(1.2, ink));
    if on {
        painter.circle_filled(p(cx, cy), 2.4, ink);
    }
}

pub fn lock(painter: &Painter, cx: f32, cy: f32, locked: bool, unlocked: Color32) {
    padlock(painter, cx, cy, locked, if locked { hex(0xFFBE32) } else { unlocked });
}

/// The padlock in `ink`, shut or not.
pub fn padlock(painter: &Painter, cx: f32, cy: f32, locked: bool, ink: Color32) {
    let body = Rect::from_min_size(p(cx - 4.0, cy - 0.5), Vec2::new(8.0, 6.0));
    if locked {
        painter.rect_filled(body, 1.0, ink);
    }
    painter.rect_stroke(body, 1.0, Stroke::new(1.1, ink), StrokeKind::Middle);
    let top = if locked { cy - 1.0 } else { cy - 3.0 };
    let arc: Vec<Pos2> = (0..=8)
        .map(|k| {
            let a = std::f32::consts::PI * k as f32 / 8.0;
            p(cx - 3.0 * a.cos(), top - 3.0 * a.sin())
        })
        .collect();
    painter.add(Shape::line(arc, Stroke::new(1.1, ink)));
    let line = |a: Pos2, b: Pos2| painter.line_segment([a, b], Stroke::new(1.1, ink));
    if locked {
        line(p(cx - 3.0, cy - 1.0), p(cx - 3.0, cy - 0.5));
        line(p(cx + 3.0, cy - 1.0), p(cx + 3.0, cy - 0.5));
    } else {
        line(p(cx + 3.0, cy - 3.0), p(cx + 3.0, cy - 0.5));
    }
}

pub fn speaker(painter: &Painter, cx: f32, cy: f32, on: bool, ink: Color32) {
    painter.add(Shape::convex_polygon(vec![p(cx - 4.5, cy - 2.0), p(cx - 2.2, cy - 2.0), p(cx - 2.2, cy + 2.0), p(cx - 4.5, cy + 2.0)], ink, Stroke::NONE));
    painter.add(Shape::convex_polygon(vec![p(cx - 2.2, cy - 2.0), p(cx + 0.2, cy - 4.2), p(cx + 0.2, cy + 4.2), p(cx - 2.2, cy + 2.0)], ink, Stroke::NONE));
    let pen = Stroke::new(1.1, ink);
    if on {
        let quad = |a: Pos2, c: Pos2, b: Pos2| {
            let points: Vec<Pos2> = (0..=8)
                .map(|k| {
                    let t = k as f32 / 8.0;
                    let u = 1.0 - t;
                    p(u * u * a.x + 2.0 * u * t * c.x + t * t * b.x, u * u * a.y + 2.0 * u * t * c.y + t * t * b.y)
                })
                .collect();
            painter.add(Shape::line(points, pen));
        };
        quad(p(cx + 2.0, cy - 2.2), p(cx + 3.4, cy), p(cx + 2.0, cy + 2.2));
        quad(p(cx + 3.8, cy - 3.8), p(cx + 5.6, cy), p(cx + 3.8, cy + 3.8));
    } else {
        painter.line_segment([p(cx + 2.0, cy - 2.0), p(cx + 5.0, cy + 2.0)], pen);
        painter.line_segment([p(cx + 5.0, cy - 2.0), p(cx + 2.0, cy + 2.0)], pen);
    }
}

pub fn cube(painter: &Painter, cx: f32, cy: f32, ink: Color32) {
    cube_of(painter, p(cx, cy), 1.0, ink);
}

/// The same, `large` times as large.
pub fn cube_of(painter: &Painter, c: Pos2, large: f32, ink: Color32) {
    let pen = Stroke::new(1.1 * large.sqrt(), ink);
    let at = |x: f32, y: f32| p(c.x + x * large, c.y + y * large);
    painter.add(Shape::closed_line(vec![at(0.0, -4.5), at(3.8, -2.2), at(3.8, 2.2), at(0.0, 4.5), at(-3.8, 2.2), at(-3.8, -2.2)], pen));
    painter.line_segment([at(-3.8, -2.2), c], pen);
    painter.line_segment([at(3.8, -2.2), c], pen);
    painter.line_segment([c, at(0.0, 4.5)], pen);
}

pub fn blur_dots(painter: &Painter, cx: f32, cy: f32, ink: Color32) {
    blur_dots_of(painter, p(cx, cy), 1.0, ink);
}

/// The same, `large` times as large.
pub fn blur_dots_of(painter: &Painter, c: Pos2, large: f32, ink: Color32) {
    let with = |a: u8| Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), a);
    painter.circle_filled(p(c.x - 3.2 * large, c.y), 2.0 * large, with(75));
    painter.circle_filled(p(c.x - 0.4 * large, c.y), 2.5 * large, with(155));
    painter.circle_filled(p(c.x + 2.8 * large, c.y), 3.0 * large, ink);
}

/// A layer shown through another: a round window in a sheet; turned over, what is round is
/// the sheet.
pub fn matte(painter: &Painter, c: Pos2, large: f32, inverted: bool, ink: Color32) {
    let sheet = Rect::from_center_size(c, Vec2::splat(9.6 * large));
    let pen = Stroke::new(1.1 * large.sqrt(), ink);
    painter.rect_stroke(sheet, 1.0, pen, StrokeKind::Middle);
    if inverted {
        // (The sheet with a hole in it: a ring as wide as leaves the round window.)
        let (near, far) = (2.6 * large, 4.8 * large);
        let mut ring = Mesh::default();
        for k in 0..=32 {
            let a = std::f32::consts::TAU * k as f32 / 32.0;
            let (cos, sin) = (a.cos(), a.sin());
            // To the edge of the square in that direction.
            let to = far / cos.abs().max(sin.abs());
            ring.colored_vertex(p(c.x + cos * near, c.y + sin * near), ink);
            ring.colored_vertex(p(c.x + cos * to, c.y + sin * to), ink);
            if k > 0 {
                let n = ring.vertices.len() as u32;
                ring.add_triangle(n - 4, n - 3, n - 2);
                ring.add_triangle(n - 3, n - 2, n - 1);
            }
        }
        painter.add(Shape::mesh(ring));
    } else {
        painter.circle_filled(c, 2.7 * large, ink);
    }
}

pub fn tuck(painter: &Painter, cx: f32, cy: f32, tucked: bool, ink: Color32) {
    painter.add(Shape::line(vec![p(cx - 5.0, cy - 1.0), p(cx - 5.0, cy + 4.5), p(cx + 5.0, cy + 4.5), p(cx + 5.0, cy - 1.0)], Stroke::new(1.1, ink)));
    let row = Rect::from_min_size(p(cx - 3.2, if tucked { cy + 0.9 } else { cy - 4.9 }), Vec2::new(6.4, 2.2));
    painter.rect_filled(row, 1.0, ink);
}

/// A point of a 20-across picture shown 18 across about (cx, cy).
fn small(cx: f32, cy: f32, x: f32, y: f32) -> Pos2 {
    p(cx + (x - 10.0) * 0.9, cy + (y - 10.0) * 0.9)
}

/// Hide Tucked Layers: a row dropping into a tray that holds one already.
pub fn tuck_switch(painter: &Painter, cx: f32, cy: f32, ink: Color32) {
    let at = |x, y| small(cx, cy, x, y);
    painter.add(Shape::line(vec![at(3.5, 9.5), at(3.5, 16.3), at(16.5, 16.3), at(16.5, 9.5)], Stroke::new(1.3, ink)));
    painter.rect_filled(Rect::from_min_max(at(6.0, 12.2), at(14.0, 14.6)), 1.0, ink);
    painter.rect_filled(Rect::from_min_max(at(6.0, 2.6), at(14.0, 5.0)), 1.0, ink);
    painter.add(Shape::convex_polygon(vec![at(7.2, 6.6), at(12.8, 6.6), at(10.0, 9.6)], ink, Stroke::NONE));
}

/// Motion Blur: three discs trailing, as a layer's switch.
pub fn blur_switch(painter: &Painter, cx: f32, cy: f32, ink: Color32) {
    let at = |x, y| small(cx, cy, x, y);
    painter.circle_filled(at(5.5, 10.0), 2.34, ink.gamma_multiply(0.35));
    painter.circle_filled(at(9.2, 10.0), 2.79, ink.gamma_multiply(0.65));
    painter.circle_filled(at(13.6, 10.0), 3.24, ink);
}

/// Draft: a bolt.
pub fn bolt_switch(painter: &Painter, cx: f32, cy: f32, ink: Color32) {
    let at = |x, y| small(cx, cy, x, y);
    let bolt = [at(11.5, 2.5), at(5.0, 11.0), at(9.5, 11.0), at(8.0, 17.5), at(15.0, 8.5), at(10.5, 8.5)];
    fan(painter, at(10.0, 10.0), &bolt, ink);
}

/// The Graph Editor's buttons (easingIcon), drawn in 22 and shown 16.
pub fn easing(painter: &Painter, centre: Pos2, kind: &str, ink: Color32) {
    let at = |x: f32, y: f32| centre + Vec2::new(x - 11.0, y - 11.0) * (16.0 / 22.0);
    let pen = Stroke::new(1.1, ink);
    let line = |points: Vec<Pos2>| {
        painter.add(Shape::line(points, pen));
    };
    match kind {
        "linear" => line(vec![at(4.0, 18.0), at(18.0, 4.0)]),
        "easeIn" => line(cubic(at(4.0, 18.0), at(4.0, 18.0), at(14.0, 17.0), at(18.0, 4.0))),
        "easeOut" => line(cubic(at(4.0, 18.0), at(8.0, 5.0), at(18.0, 4.0), at(18.0, 4.0))),
        "easeInOut" => line(cubic(at(4.0, 18.0), at(4.0, 18.0), at(11.0, 4.0), at(18.0, 4.0))),
        "hold" => line(vec![at(4.0, 18.0), at(12.0, 18.0), at(12.0, 4.0), at(18.0, 4.0)]),
        "curves" => {
            line(cubic(at(4.0, 18.0), at(8.0, 1.0), at(11.0, 2.0), at(15.0, 7.0)));
            painter.add(Shape::convex_polygon(vec![at(14.0, 15.0), at(20.0, 15.0), at(17.0, 18.5)], ink, Stroke::NONE));
        }
        "speed" => {
            // A hump standing on a base line: how fast, over time.
            line(vec![at(3.0, 18.0), at(19.0, 18.0)]);
            line(cubic(at(3.0, 18.0), at(9.0, 18.0), at(7.0, 4.0), at(11.0, 4.0)));
            line(cubic(at(11.0, 4.0), at(15.0, 4.0), at(13.0, 18.0), at(19.0, 18.0)));
        }
        "fitkeys" => {
            line(vec![at(5.0, 5.0), at(17.0, 5.0), at(17.0, 17.0), at(5.0, 17.0), at(5.0, 5.0)]);
            for (a, b) in [((3.0, 3.0), (7.0, 7.0)), ((19.0, 3.0), (15.0, 7.0)), ((3.0, 19.0), (7.0, 15.0)), ((19.0, 19.0), (15.0, 15.0))] {
                line(vec![at(a.0, a.1), at(b.0, b.1)]);
            }
        }
        _ => {}
    }
}

/// The Graph Editor's: axes, an S curve and its two keys.
pub fn graph_switch(painter: &Painter, cx: f32, cy: f32, ink: Color32, on: bool) {
    let at = |x, y| small(cx, cy, x, y);
    let weight = if on { 1.4 } else { 1.1 };
    painter.add(Shape::line(vec![at(3.5, 3.5), at(3.5, 16.5), at(16.5, 16.5)], Stroke::new(weight, ink)));
    painter.add(Shape::line(cubic(at(5.0, 13.5), at(10.0, 13.5), at(8.0, 6.0), at(15.0, 6.0)), Stroke::new(weight + 0.3, ink)));
    painter.rect_filled(Rect::from_min_max(at(4.0, 12.5), at(6.5, 15.0)), 0.0, ink);
    painter.rect_filled(Rect::from_min_max(at(14.0, 5.0), at(16.5, 7.5)), 0.0, ink);
}

fn rect(painter: &Painter, x: f32, y: f32, w: f32, h: f32, radius: u8, fill: Color32, pen: Stroke) {
    painter.rect(Rect::from_min_size(p(x, y), Vec2::new(w, h)), CornerRadius::same(radius), fill, pen, StrokeKind::Middle);
}

/// The icon of a layer's kind, 14 square about (cx, cy).
pub fn kind(painter: &Painter, cx: f32, cy: f32, kind: &[u8], structure: bool, identity: Color32) {
    let none = Stroke::NONE;
    let poly = |points: Vec<Pos2>, fill: Color32| {
        painter.add(Shape::convex_polygon(points, fill, Stroke::NONE));
    };
    if structure {
        rect(painter, cx - 6.0, cy - 5.5, 12.0, 3.0, 1, identity, none);
        rect(painter, cx - 3.0, cy - 1.5, 9.0, 3.0, 1, identity, none);
        rect(painter, cx - 3.0, cy + 2.5, 9.0, 3.0, 1, identity, none);
        painter.line_segment([p(cx - 5.0, cy - 2.5), p(cx - 5.0, cy + 4.0)], Stroke::new(1.2, identity));
        return;
    }
    match kind {
        b"group" => {
            fan(painter, p(cx, cy + 1.0), &[p(cx - 6.0, cy - 4.0), p(cx - 2.0, cy - 4.0), p(cx, cy - 6.0), p(cx + 6.0, cy - 6.0), p(cx + 6.0, cy + 6.0), p(cx - 6.0, cy + 6.0)], hex(0xF6C84C));
            painter.line_segment([p(cx - 5.0, cy - 3.0), p(cx + 5.0, cy - 3.0)], Stroke::new(1.0, hex(0xFFE59A)));
        }
        b"text" => {
            let ink = hex(0xF5B83D);
            rect(painter, cx - 5.5, cy - 5.5, 11.0, 1.4, 0, ink, none);
            rect(painter, cx - 5.5, cy - 5.5, 1.6, 2.7, 0, ink, none);
            rect(painter, cx + 3.9, cy - 5.5, 1.6, 2.7, 0, ink, none);
            rect(painter, cx - 1.4, cy - 4.1, 2.8, 7.9, 0, ink, none);
            rect(painter, cx - 3.8, cy + 3.8, 7.6, 1.7, 0, ink, none);
            painter.line_segment([p(cx - 4.5, cy - 4.5), p(cx + 4.5, cy - 4.5)], Stroke::new(1.0, hex(0xFFE082)));
        }
        b"video" => {
            rect(painter, cx - 6.0, cy - 5.0, 12.0, 10.0, 2, hex(0x5C7282), none);
            painter.line_segment([p(cx - 4.0, cy - 3.5), p(cx + 4.0, cy - 3.5)], Stroke::new(1.0, hex(0x7A92A4)));
            poly(vec![p(cx - 1.5, cy - 2.5), p(cx + 2.5, cy), p(cx - 1.5, cy + 2.5)], hex(0xE2E2E2));
        }
        b"audio" => speaker(painter, cx, cy, true, hex(0x30C0B0)),
        b"shape" => {
            let star: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let r = if i % 2 == 0 { 5.5 } else { 2.4 };
                    p(cx + r * a.cos(), cy + r * a.sin())
                })
                .collect();
            fan(painter, p(cx, cy), &star, hex(0x00D4A0));
            painter.line_segment([p(cx, cy - 4.0), p(cx, cy - 1.0)], Stroke::new(1.0, hex(0x66FFD4)));
        }
        b"fill" => rect(painter, cx - 4.5, cy - 4.5, 9.0, 9.0, 2, hex(0xB070F0), Stroke::new(1.0, hex(0xD090FF))),
        b"camera" => {
            let ink = hex(0xF06080);
            rect(painter, cx - 5.0, cy - 2.5, 6.5, 5.5, 1, ink, none);
            rect(painter, cx - 3.5, cy - 4.5, 3.5, 2.0, 0, ink, none);
            poly(vec![p(cx + 1.5, cy - 1.5), p(cx + 5.5, cy - 3.5), p(cx + 5.5, cy + 3.5), p(cx + 1.5, cy + 1.5)], ink);
        }
        b"light" => {
            let ink = hex(0xFFD27A);
            painter.circle_filled(p(cx, cy - 1.0), 3.2, ink);
            rect(painter, cx - 1.5, cy + 2.2, 3.0, 2.0, 0, ink, none);
            let pen = Stroke::new(1.2, ink);
            painter.line_segment([p(cx - 4.5, cy - 1.0), p(cx - 3.5, cy - 1.0)], pen);
            painter.line_segment([p(cx + 3.5, cy - 1.0), p(cx + 4.5, cy - 1.0)], pen);
            painter.line_segment([p(cx, cy - 5.0), p(cx, cy - 4.0)], pen);
        }
        b"empty" => {
            rect(painter, cx - 4.5, cy - 4.5, 9.0, 9.0, 0, Color32::TRANSPARENT, Stroke::new(1.0, hex(0x808090)));
            let red = Stroke::new(1.2, hex(0xE84040));
            painter.line_segment([p(cx - 4.5, cy - 4.5), p(cx - 2.0, cy - 4.5)], red);
            painter.line_segment([p(cx - 4.5, cy - 4.5), p(cx - 4.5, cy - 2.0)], red);
            painter.line_segment([p(cx + 4.5, cy + 4.5), p(cx + 2.0, cy + 4.5)], red);
            painter.line_segment([p(cx + 4.5, cy + 4.5), p(cx + 4.5, cy + 2.0)], red);
        }
        b"effect" => {
            rect(painter, cx - 4.5, cy - 4.5, 9.0, 9.0, 0, Color32::TRANSPARENT, Stroke::new(1.0, hex(0xE8704A)));
            poly(vec![p(cx - 4.5, cy + 4.5), p(cx + 4.5, cy - 4.5), p(cx + 4.5, cy + 4.5)], hex(0xE8704A));
        }
        b"particles" => {
            let star = [p(cx, cy - 5.5), p(cx + 1.5, cy - 1.5), p(cx + 5.5, cy), p(cx + 1.5, cy + 1.5), p(cx, cy + 5.5), p(cx - 1.5, cy + 1.5), p(cx - 5.5, cy), p(cx - 1.5, cy - 1.5)];
            fan(painter, p(cx, cy), &star, hex(0xE878C8));
        }
        b"model" => {
            poly(vec![p(cx, cy - 5.5), p(cx + 5.0, cy - 3.0), p(cx, cy - 0.5), p(cx - 5.0, cy - 3.0)], hex(0xA8DCF8));
            poly(vec![p(cx - 5.0, cy - 3.0), p(cx, cy - 0.5), p(cx, cy + 5.5), p(cx - 5.0, cy + 3.0)], hex(0x5AB4E8));
            poly(vec![p(cx + 5.0, cy - 3.0), p(cx + 5.0, cy + 3.0), p(cx, cy + 5.5), p(cx, cy - 0.5)], hex(0x3A86B8));
        }
        _ => rect(painter, cx - 4.5, cy - 4.5, 9.0, 9.0, 2, identity, none),
    }
}
