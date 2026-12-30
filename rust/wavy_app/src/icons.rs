//! The toolbar's and the viewer bar's icons, drawn as the Qt program draws
//! them (renderToolPixmap), term for term, with tiny-skia: 22 units across,
//! scaled to the size asked for.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32};
use tiny_skia::{BlendMode, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform};

const KAPPA: f32 = 0.552_284_8;

/// Qt's dash patterns, in pen widths.
#[derive(Clone, Copy)]
enum Dash {
    Solid,
    Dash,
    Dot,
}

struct Pen {
    width: f32,
    cap: LineCap,
    join: LineJoin,
    dash: Dash,
}

/// QPen(ink, width): a square cap and a bevel join, Qt's own.
fn pen(width: f32) -> Pen {
    Pen { width, cap: LineCap::Square, join: LineJoin::Bevel, dash: Dash::Solid }
}

/// The icons' usual pen: round, 1.35 wide.
fn round(width: f32) -> Pen {
    Pen { width, cap: LineCap::Round, join: LineJoin::Round, dash: Dash::Solid }
}

impl Pen {
    fn cap(mut self, cap: LineCap) -> Pen {
        self.cap = cap;
        self
    }
    fn join(mut self, join: LineJoin) -> Pen {
        self.join = join;
        self
    }
    fn dashed(mut self) -> Pen {
        self.dash = Dash::Dash;
        self
    }
    fn dotted(mut self) -> Pen {
        self.dash = Dash::Dot;
        self
    }
}

struct Canvas {
    pix: Pixmap,
    /// The icon's own 22 units onto the pixels.
    base: Transform,
    ts: Transform,
    ink: Color32,
    clip: Option<Mask>,
}

impl Canvas {
    fn paint(&self, blend: BlendMode) -> Paint<'static> {
        let [r, g, b, a] = self.ink.to_srgba_unmultiplied();
        let mut p = Paint::default();
        p.set_color_rgba8(r, g, b, a);
        p.anti_alias = true;
        p.blend_mode = blend;
        p
    }

    fn fill(&mut self, path: Option<Path>) {
        let paint = self.paint(BlendMode::SourceOver);
        if let Some(path) = path {
            self.pix.fill_path(&path, &paint, FillRule::Winding, self.ts, self.clip.as_ref());
        }
    }

    /// What is under the path taken away (a path subtracted from the one filled).
    fn punch(&mut self, path: Option<Path>) {
        let paint = self.paint(BlendMode::DestinationOut);
        if let Some(path) = path {
            self.pix.fill_path(&path, &paint, FillRule::Winding, self.ts, self.clip.as_ref());
        }
    }

    fn stroke(&mut self, path: Option<Path>, pen: &Pen) {
        let paint = self.paint(BlendMode::SourceOver);
        let dash = match pen.dash {
            Dash::Solid => None,
            Dash::Dash => StrokeDash::new(vec![4.0 * pen.width, 2.0 * pen.width], 0.0),
            Dash::Dot => StrokeDash::new(vec![1.0 * pen.width, 2.0 * pen.width], 0.0),
        };
        let stroke = Stroke { width: pen.width, line_cap: pen.cap, line_join: pen.join, miter_limit: 4.0, dash };
        if let Some(path) = path {
            self.pix.stroke_path(&path, &paint, &stroke, self.ts, self.clip.as_ref());
        }
    }

    fn translate(&mut self, x: f32, y: f32) {
        self.ts = self.ts.pre_translate(x, y);
    }
    fn rotate(&mut self, degrees: f32) {
        self.ts = self.ts.pre_concat(Transform::from_rotate(degrees));
    }
    fn scale(&mut self, x: f32, y: f32) {
        self.ts = self.ts.pre_scale(x, y);
    }
    fn restore(&mut self) {
        self.ts = self.base;
        self.clip = None;
    }
}

fn polygon(points: &[(f32, f32)]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for (k, &(x, y)) in points.iter().enumerate() {
        if k == 0 {
            b.move_to(x, y);
        } else {
            b.line_to(x, y);
        }
    }
    b.close();
    b.finish()
}

fn polyline(points: &[(f32, f32)]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for (k, &(x, y)) in points.iter().enumerate() {
        if k == 0 {
            b.move_to(x, y);
        } else {
            b.line_to(x, y);
        }
    }
    b.finish()
}

fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Option<Path> {
    polyline(&[(x1, y1), (x2, y2)])
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect)
}

/// drawRoundedRect with the same radius both ways.
fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let rx = radius.min(w / 2.0);
    let ry = radius.min(h / 2.0);
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let (r, b) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + rx, y);
    p.line_to(r - rx, y);
    p.cubic_to(r - rx + kx, y, r, y + ry - ky, r, y + ry);
    p.line_to(r, b - ry);
    p.cubic_to(r, b - ry + ky, r - rx + kx, b, r - rx, b);
    p.line_to(x + rx, b);
    p.cubic_to(x + rx - kx, b, x, b - ry + ky, x, b - ry);
    p.line_to(x, y + ry);
    p.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
    p.close();
    p.finish()
}

/// drawEllipse about a middle.
fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0).and_then(PathBuilder::from_oval)
}

/// The arc of the ellipse in the box, as Qt names angles: degrees, from
/// three o'clock, counter-clockwise on the screen. Added to `p`, begun with a
/// move or (`join`) a line to its start.
fn arc_to(p: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32, join: bool) {
    let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
    let parts = (sweep.abs() / 90.0).ceil().max(1.0) as i32;
    let step = (sweep / parts as f32).to_radians();
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start.to_radians();
    let at = |a: f32| (cx + rx * a.cos(), cy - ry * a.sin());
    let (sx, sy) = at(a);
    if join {
        p.line_to(sx, sy);
    } else {
        p.move_to(sx, sy);
    }
    for _ in 0..parts {
        let b = a + step;
        let (x1, y1) = at(a);
        let (x2, y2) = at(b);
        p.cubic_to(x1 - k * rx * a.sin(), y1 - k * ry * a.cos(), x2 + k * rx * b.sin(), y2 + k * ry * b.cos(), x2, y2);
        a = b;
    }
}

fn arc(x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> Option<Path> {
    let mut p = PathBuilder::new();
    arc_to(&mut p, x, y, w, h, start, sweep, false);
    p.finish()
}

fn path(build: impl FnOnce(&mut PathBuilder)) -> Option<Path> {
    let mut p = PathBuilder::new();
    build(&mut p);
    p.finish()
}

/// renderToolPixmap: the icon `tool` in `ink`, `size` pixels square, with the
/// corner mark of a button that holds more (`dropdown`).
pub fn render(tool: &str, ink: Color32, size: u32, dropdown: bool) -> Option<Pixmap> {
    let pix = Pixmap::new(size.max(1), size.max(1))?;
    // The Align panel's marks are drawn on 18 units, the rest on 22.
    let units = if tool.starts_with("align/") || tool.starts_with("distribute/") || tool.starts_with("anchor/") { 18.0 } else { 22.0 };
    let base = Transform::from_scale(size as f32 / units, size as f32 / units);
    let mut p = Canvas { pix, base, ts: base, ink, clip: None };
    let stroke = round(1.35);
    match tool {
        "select" => p.fill(polygon(&[(5.0, 3.0), (5.0, 17.5), (8.8, 13.8), (11.2, 19.0), (13.4, 18.0), (11.1, 13.0), (16.0, 12.6)])),
        "hand" => {
            p.fill(rounded(6.2, 8.0, 9.6, 11.0, 4.0));
            for x in [6.2f32, 9.3, 12.4] {
                let middle = x == 9.3;
                p.fill(rounded(x, if middle { 3.0 } else { 4.6 }, 2.6, if middle { 8.0 } else { 6.5 }, 1.3));
            }
            p.fill(rounded(3.2, 9.5, 2.6, 6.0, 1.3));
        }
        "zoom" => {
            p.stroke(ellipse(9.25, 9.25, 5.75, 5.75), &stroke);
            p.stroke(line(14.2, 14.2, 18.5, 18.5), &stroke);
        }
        "rotate" => {
            p.stroke(arc(4.0, 4.0, 14.0, 14.0, 30.0, 280.0), &stroke);
            p.fill(polygon(&[(15.6, 3.6), (19.0, 7.4), (13.9, 8.4)]));
        }
        "undo" | "redo" => {
            if tool == "redo" {
                p.translate(22.0, 0.0);
                p.scale(-1.0, 1.0);
            }
            p.stroke(
                path(|h| {
                    h.move_to(7.5, 8.0);
                    h.line_to(12.5, 8.0);
                    h.cubic_to(16.2, 8.0, 18.5, 10.4, 18.5, 13.25);
                    h.cubic_to(18.5, 16.1, 16.2, 18.5, 12.5, 18.5);
                    h.line_to(9.5, 18.5);
                }),
                &stroke,
            );
            p.fill(polygon(&[(3.2, 8.0), (8.2, 4.0), (8.2, 12.0)]));
            p.restore();
        }
        "anchor" => {
            p.stroke(line(11.0, 2.5, 11.0, 19.5), &stroke);
            p.stroke(line(2.5, 11.0, 19.5, 11.0), &stroke);
            p.stroke(ellipse(11.0, 11.0, 3.4, 3.4), &stroke);
        }
        "rect" => p.stroke(rounded(3.5, 5.5, 15.0, 11.0, 1.5), &stroke),
        "circle" => p.stroke(ellipse(11.0, 11.0, 7.5, 7.5), &stroke),
        "polygon" | "star" => {
            let star = tool == "star";
            let points = if star { 10 } else { 5 };
            let shape: Vec<(f32, f32)> = (0..points)
                .map(|i| {
                    let angle = -std::f64::consts::FRAC_PI_2 + f64::from(i) * 2.0 * std::f64::consts::PI / f64::from(points);
                    let radius = if star && i % 2 != 0 { 3.6 } else { 8.4 };
                    ((11.0 + angle.cos() * radius) as f32, (11.0 + angle.sin() * radius) as f32)
                })
                .collect();
            p.stroke(polygon(&shape), &stroke);
        }
        "pen" => {
            p.translate(11.0, 11.0);
            p.rotate(45.0);
            p.translate(0.0, -1.8);
            p.fill(polygon(&[(0.0, 10.0), (-4.6, 3.2), (-4.6, -2.2), (4.6, -2.2), (4.6, 3.2)]));
            p.punch(ellipse(0.0, 2.4, 1.25, 1.25));
            p.punch(rect(-0.55, 3.4, 1.1, 7.2));
            p.fill(rounded(-4.6, -6.4, 9.2, 3.0, 1.2));
            p.restore();
        }
        "clone" => {
            p.fill(ellipse(11.0, 5.2, 3.0, 3.0));
            p.fill(rect(9.6, 7.0, 2.8, 5.0));
            p.fill(rounded(4.5, 11.6, 13.0, 3.6, 1.2));
            p.fill(rect(3.5, 15.6, 15.0, 1.6));
            p.stroke(line(4.0, 19.6, 18.0, 19.6), &pen(1.2).cap(LineCap::Round));
        }
        "eraser" => {
            p.translate(12.0, 9.5);
            p.rotate(-35.0);
            p.stroke(rounded(-4.2, -8.0, 8.4, 14.0, 1.6), &round(1.3));
            p.fill(rounded(-4.2, 1.6, 8.4, 4.4, 1.4));
            p.restore();
            p.stroke(line(3.0, 19.5, 12.5, 19.5), &pen(1.3).cap(LineCap::Round).dotted());
        }
        "brush" => {
            p.translate(12.5, 9.5);
            p.rotate(40.0);
            p.fill(rounded(-1.6, -9.0, 3.2, 8.5, 1.4));
            p.fill(rect(-2.2, -0.8, 4.4, 2.2));
            p.fill(path(|t| {
                t.move_to(-2.2, 1.6);
                t.cubic_to(-2.6, 4.2, -1.0, 6.4, 0.0, 7.4);
                t.cubic_to(1.0, 6.4, 2.6, 4.2, 2.2, 1.6);
                t.close();
            }));
            p.restore();
            p.stroke(
                path(|t| {
                    t.move_to(3.0, 19.0);
                    t.cubic_to(5.5, 16.5, 7.5, 20.5, 10.5, 17.8);
                }),
                &pen(1.3).cap(LineCap::Round),
            );
        }
        "pin" => {
            p.translate(11.0, 11.0);
            p.rotate(40.0);
            p.fill(rounded(-3.6, -9.6, 7.2, 3.0, 1.2));
            p.fill(rect(-2.0, -6.8, 4.0, 4.8));
            p.fill(rounded(-5.0, -2.4, 10.0, 2.6, 1.1));
            p.stroke(line(0.0, 0.4, 0.0, 9.6), &pen(1.4).cap(LineCap::Round));
            p.restore();
        }
        "mask" => {
            p.stroke(rect(2.8, 4.8, 16.4, 12.4), &pen(1.2).dashed());
            p.stroke(ellipse(11.0, 11.0, 5.0, 4.4), &stroke);
        }
        "featherPoint" => {
            p.stroke(
                path(|e| {
                    e.move_to(3.5, 18.0);
                    e.cubic_to(5.0, 10.0, 17.0, 10.0, 18.5, 18.0);
                }),
                &round(1.4),
            );
            p.stroke(
                path(|f| {
                    f.move_to(2.5, 12.0);
                    f.cubic_to(4.5, 2.5, 17.5, 2.5, 19.5, 12.0);
                }),
                &pen(1.0).cap(LineCap::Round).dashed(),
            );
            p.stroke(line(11.0, 12.0, 11.0, 5.4), &pen(1.1));
            p.fill(ellipse(11.0, 5.0, 2.0, 2.0));
            p.fill(polygon(&[(11.0, 10.0), (13.0, 12.0), (11.0, 14.0), (9.0, 12.0)]));
        }
        "text" => {
            p.fill(rect(4.0, 4.5, 14.0, 2.4));
            p.fill(rect(9.8, 4.5, 2.4, 13.0));
        }
        "vtext" => {
            p.fill(rect(2.5, 4.5, 11.5, 2.4));
            p.fill(rect(7.05, 4.5, 2.4, 13.0));
            p.stroke(line(17.5, 4.5, 17.5, 17.5), &round(1.5));
            p.stroke(polyline(&[(15.1, 15.1), (17.5, 17.6), (19.9, 15.1)]), &round(1.5));
        }
        "clock" => {
            p.stroke(ellipse(11.0, 11.0, 7.0, 7.0), &stroke);
            p.stroke(line(11.0, 11.0, 11.0, 6.8), &stroke);
            p.stroke(line(11.0, 11.0, 14.2, 12.6), &stroke);
            p.stroke(arc(1.5, 1.5, 19.0, 19.0, 30.0, 70.0), &stroke);
        }
        "track" => {
            p.stroke(rect(10.0, 3.5, 8.5, 8.5), &stroke);
            p.stroke(line(14.25, 5.5, 14.25, 10.0), &stroke);
            p.stroke(line(12.0, 7.75, 16.5, 7.75), &stroke);
            p.stroke(polyline(&[(3.0, 19.0), (6.0, 15.5), (8.5, 16.5), (11.5, 12.5)]), &pen(1.3).cap(LineCap::Round).dotted());
        }
        "repeater" => {
            for copy in 0..3 {
                let step = copy as f32 * 5.5;
                p.stroke(rounded(3.0 + step, 13.0 - step, 6.0, 6.0, 1.0), &round(1.0));
            }
        }
        "particles" => {
            for (x, y, r) in [(4.5, 17.5, 1.5), (8.5, 12.0, 1.3), (10.5, 16.5, 1.1), (12.5, 6.5, 1.8), (14.0, 12.5, 1.6), (18.2, 8.6, 2.1), (17.5, 16.0, 1.3)] {
                p.fill(ellipse(x, y, r, r));
            }
        }
        "light" => {
            p.stroke(ellipse(7.0, 7.0, 3.3, 3.3), &stroke);
            p.stroke(line(9.6, 9.2, 19.0, 13.5), &stroke);
            p.stroke(line(9.2, 9.6, 13.5, 19.0), &stroke);
            p.stroke(line(10.5, 10.5, 17.0, 17.0), &pen(1.2).cap(LineCap::Round).dotted());
        }
        "orbit" => {
            p.stroke(rounded(6.5, 9.0, 7.0, 5.5, 1.2), &stroke);
            p.stroke(polygon(&[(13.5, 10.6), (16.4, 9.3), (16.4, 14.2), (13.5, 12.9)]), &stroke);
            p.stroke(arc(2.5, 5.5, 17.0, 11.0, 60.0, -300.0), &stroke);
            p.fill(polygon(&[(9.2, 5.3), (7.4, 8.0), (6.1, 4.5)]));
        }
        "camera" => {
            p.stroke(rounded(3.0, 6.5, 16.0, 11.0, 2.0), &stroke);
            p.stroke(rounded(8.0, 3.5, 6.0, 3.5, 1.0), &stroke);
            p.stroke(ellipse(11.0, 12.0, 3.6, 3.6), &stroke);
        }
        "transparency" => {
            let outline = rounded(3.5, 3.5, 15.0, 15.0, 1.5);
            if let (Some(mut mask), Some(outline)) = (Mask::new(size.max(1), size.max(1)), outline.clone()) {
                mask.fill_path(&outline, FillRule::Winding, true, p.ts);
                p.clip = Some(mask);
            }
            p.stroke(outline, &stroke);
            for r in 0..4 {
                for c in 0..4 {
                    if (r + c) % 2 == 0 {
                        p.fill(rect(3.5 + c as f32 * 3.75, 3.5 + r as f32 * 3.75, 3.75, 3.75));
                    }
                }
            }
            p.restore();
        }
        "grid" => {
            p.stroke(rounded(3.5, 3.5, 15.0, 15.0, 1.5), &stroke);
            for v in [8.5f32, 13.5] {
                p.stroke(line(v, 3.5, v, 18.5), &stroke);
                p.stroke(line(3.5, v, 18.5, v), &stroke);
            }
        }
        // The two rulers as they lie about the viewer, with their marks.
        "rulers" => {
            let edge = pen(1.2).join(LineJoin::Miter);
            p.stroke(polyline(&[(3.5, 3.5), (18.5, 3.5), (18.5, 9.0), (9.0, 9.0), (9.0, 18.5), (3.5, 18.5), (3.5, 3.5), (18.5, 3.5)]), &edge);
            for v in [12.0f32, 15.2] {
                p.stroke(line(v, 3.5, v, 6.5), &edge);
                p.stroke(line(3.5, v, 6.5, v), &edge);
            }
        }
        "safe" => {
            p.stroke(rounded(2.5, 4.5, 17.0, 13.0, 1.5), &stroke);
            p.stroke(rect(5.5, 7.5, 11.0, 7.0), &stroke);
            p.stroke(line(9.5, 11.0, 12.5, 11.0), &stroke);
            p.stroke(line(11.0, 9.5, 11.0, 12.5), &stroke);
        }
        "roi" => {
            p.stroke(rect(6.5, 6.5, 9.0, 9.0), &pen(1.2).cap(LineCap::Butt).dashed());
            let corner = pen(1.4).cap(LineCap::Square).join(LineJoin::Miter);
            p.stroke(polyline(&[(3.5, 7.5), (3.5, 3.5), (7.5, 3.5)]), &corner);
            p.stroke(polyline(&[(14.5, 3.5), (18.5, 3.5), (18.5, 7.5)]), &corner);
            p.stroke(polyline(&[(18.5, 14.5), (18.5, 18.5), (14.5, 18.5)]), &corner);
            p.stroke(polyline(&[(7.5, 18.5), (3.5, 18.5), (3.5, 14.5)]), &corner);
        }
        "snap" => {
            p.stroke(
                path(|m| {
                    m.move_to(5.0, 5.0);
                    m.line_to(5.0, 12.0);
                    arc_to(m, 5.0, 6.0, 12.0, 12.0, 180.0, 180.0, true);
                    m.line_to(17.0, 5.0);
                    m.line_to(13.5, 5.0);
                    m.line_to(13.5, 12.0);
                    arc_to(m, 8.5, 9.5, 5.0, 5.0, 0.0, -180.0, true);
                    m.line_to(8.5, 5.0);
                    m.close();
                }),
                &stroke,
            );
            p.fill(rect(5.0, 5.0, 3.5, 3.2));
            p.fill(rect(13.5, 5.0, 3.5, 3.2));
        }
        "box" => {
            p.stroke(rect(5.5, 5.5, 11.0, 11.0), &round(1.2));
            for (x, y) in [(4.0, 4.0), (15.0, 4.0), (4.0, 15.0), (15.0, 15.0)] {
                p.fill(rect(x, y, 3.0, 3.0));
            }
            p.fill(ellipse(11.0, 11.0, 1.3, 1.3));
        }
        "snapshot" => {
            p.stroke(rounded(3.5, 7.0, 15.0, 10.5, 2.0), &round(1.2));
            p.stroke(ellipse(11.0, 12.2, 2.7, 2.7), &round(1.2));
            p.stroke(polyline(&[(8.0, 7.0), (9.2, 5.0), (12.8, 5.0), (14.0, 7.0)]), &round(1.2));
        }
        // One picture large, others small below it.
        "gallery" => {
            p.stroke(rounded(3.5, 3.5, 15.0, 10.0, 1.5), &round(1.2));
            p.stroke(polyline(&[(5.5, 11.5), (9.0, 7.5), (11.5, 10.0), (13.5, 8.2), (16.5, 11.5)]), &round(1.1));
            for x in [3.5, 9.0, 14.5] {
                p.stroke(rounded(x, 16.0, 4.0, 2.8, 0.6), &round(1.1));
            }
        }
        // Two sheets, one over the other.
        "copyFrame" => {
            p.stroke(polyline(&[(14.0, 6.5), (14.0, 3.5), (3.5, 3.5), (3.5, 14.0), (6.5, 14.0)]), &round(1.2));
            p.stroke(rounded(7.5, 7.5, 11.0, 11.0, 1.5), &round(1.2));
        }
        // Down into a tray.
        "saveFrame" => {
            p.stroke(polyline(&[(3.5, 13.5), (3.5, 18.0), (18.5, 18.0), (18.5, 13.5)]), &round(1.3));
            p.stroke(line(11.0, 3.5, 11.0, 13.5), &round(1.3));
            p.stroke(polyline(&[(7.2, 10.0), (11.0, 13.8), (14.8, 10.0)]), &round(1.3));
        }
        "gear" => {
            let teeth: Vec<(f32, f32)> = (0..32)
                .map(|i| {
                    let (angle, far) = (std::f32::consts::TAU * (i as f32 - 0.5) / 32.0, if i % 4 < 2 { 8.4 } else { 6.2 });
                    (11.0 + angle.cos() * far, 11.0 + angle.sin() * far)
                })
                .collect();
            p.stroke(polygon(&teeth), &round(1.2));
            p.stroke(ellipse(11.0, 11.0, 2.6, 2.6), &round(1.2));
        }
        // A star kept, and one to keep.
        "favorite" | "favoriteNot" => {
            let shape: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let (angle, far) = (std::f32::consts::PI * (i as f32 / 5.0 - 0.5), if i % 2 == 0 { 9.0 } else { 3.9 });
                    (11.0 + angle.cos() * far, 11.8 + angle.sin() * far)
                })
                .collect();
            if tool == "favorite" {
                p.fill(polygon(&shape));
            }
            p.stroke(polygon(&shape), &round(1.2));
        }
        "warp" => {
            p.stroke(ellipse(11.0, 11.0, 8.5, 8.5), &pen(1.1).cap(LineCap::Round).dotted());
            p.stroke(
                path(|w| {
                    w.move_to(11.0, 11.0);
                    w.cubic_to(13.2, 11.0, 13.2, 8.0, 11.0, 8.0);
                    w.cubic_to(7.6, 8.0, 7.4, 14.2, 11.0, 14.6);
                    w.cubic_to(14.6, 15.0, 16.2, 11.6, 15.2, 8.4);
                }),
                &round(1.4),
            );
            p.stroke(line(15.2, 8.4, 14.5, 10.5), &round(1.4));
            p.stroke(line(15.2, 8.4, 16.9, 9.7), &round(1.4));
        }
        "subject" => {
            p.fill(ellipse(11.0, 7.4, 3.1, 3.1));
            p.fill(path(|b| {
                b.move_to(5.0, 17.5);
                b.cubic_to(5.0, 12.2, 17.0, 12.2, 17.0, 17.5);
                b.close();
            }));
            p.stroke(rounded(2.5, 2.5, 17.0, 17.0, 4.0), &pen(1.0).cap(LineCap::Round).dotted());
        }
        "onion" => {
            p.stroke(ellipse(5.5, 15.0, 3.0, 3.0), &pen(1.1).cap(LineCap::Round).dotted());
            p.stroke(ellipse(10.0, 10.5, 3.3, 3.3), &pen(1.2).cap(LineCap::Butt).dashed());
            p.fill(ellipse(15.5, 7.0, 3.6, 3.6));
        }
        _ => align_mark(&mut p, tool),
    }
    if dropdown {
        p.restore();
        p.fill(polygon(&[(16.0, 20.5), (20.5, 20.5), (20.5, 16.0)]));
    }
    Some(p.pix)
}

/// The Align panel's buttons: "align/0".."align/6" (left, middle, right,
/// top, middle, bottom, centre in the Main), "distribute/0".."distribute/5"
/// and "anchor/0".."anchor/8".
fn align_mark(p: &mut Canvas, tool: &str) {
    let Some((family, number)) = tool.split_once('/') else { return };
    let Ok(i) = number.parse::<i32>() else { return };
    let line_pen = pen(1.8);
    match family {
        "align" if i == 6 => {
            p.stroke(line(9.0, 1.0, 9.0, 17.0), &line_pen);
            p.stroke(line(1.0, 9.0, 17.0, 9.0), &line_pen);
            p.fill(rect(5.5, 5.5, 7.0, 7.0));
        }
        "align" => {
            if i >= 3 {
                p.translate(18.0, 0.0);
                p.rotate(90.0);
            }
            let mode = i % 3;
            let axis = [3.0f32, 9.0, 15.0][mode as usize];
            p.stroke(line(axis, 1.0, axis, 17.0), &line_pen);
            for row in 0..2 {
                let w: i32 = if row == 1 { 6 } else { 10 };
                let x = match mode {
                    0 => axis,
                    1 => axis - (w / 2) as f32,
                    _ => axis - w as f32,
                };
                p.fill(rect(x, if row == 1 { 10.5 } else { 3.5 }, w as f32, 4.5));
            }
        }
        "distribute" => {
            if i >= 3 {
                p.translate(18.0, 0.0);
                p.rotate(90.0);
            }
            let edge = i % 3;
            let (bw, bx1, bx2) = (4.5, 2.0, 11.5);
            p.fill(rect(bx1, 3.5, bw, 10.5));
            p.fill(rect(bx2, 5.5, bw, 7.0));
            let off = edge as f32 * bw / 2.0;
            p.stroke(line(bx1 + off, 1.5, bx1 + off, 16.5), &line_pen);
            p.stroke(line(bx2 + off, 1.5, bx2 + off, 16.5), &line_pen);
        }
        "anchor" => {
            let (column, row) = (i % 3, i / 3);
            // The box a little darker than the dot, until the pointer is on it.
            let ink = p.ink;
            if ink != Color32::WHITE {
                p.ink = crate::theme::hex(0xAAAAAA);
            }
            p.stroke(rect(3.0, 3.0, 12.0, 12.0), &pen(1.2));
            p.ink = ink;
            p.fill(ellipse(3.0 + column as f32 * 6.0, 3.0 + row as f32 * 6.0, 2.0, 2.0));
        }
        _ => {}
    }
}

/// The icons already drawn, kept with the window's own context.
#[derive(Clone, Default)]
struct Drawn(Arc<Mutex<HashMap<(String, u32, u32, bool), egui::TextureHandle>>>);

/// The icon `tool` in `ink`, `size` points square about `middle`.
pub fn paint(painter: &egui::Painter, middle: egui::Pos2, tool: &str, ink: Color32, size: f32, dropdown: bool) {
    let ctx = painter.ctx().clone();
    let scale = ctx.pixels_per_point();
    let pixels = (size * scale).round().max(1.0) as u32;
    let drawn: Drawn = ctx.data_mut(|d| d.get_temp_mut_or_default::<Drawn>(egui::Id::NULL).clone());
    let key = (tool.to_owned(), u32::from_le_bytes(ink.to_array()), pixels, dropdown);
    let Ok(mut kept) = drawn.0.lock() else { return };
    if !kept.contains_key(&key) {
        let Some(pix) = render(tool, ink, pixels, dropdown) else { return };
        let image = egui::ColorImage::from_rgba_premultiplied([pixels as usize, pixels as usize], pix.data());
        kept.insert(key.clone(), ctx.load_texture(format!("icon {tool}"), image, egui::TextureOptions::LINEAR));
    }
    let Some(texture) = kept.get(&key) else { return };
    // On whole pixels, so the icon is not read between them.
    let side = pixels as f32 / scale;
    let corner = egui::pos2(((middle.x - side / 2.0) * scale).round() / scale, ((middle.y - side / 2.0) * scale).round() / scale);
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(texture.id(), egui::Rect::from_min_size(corner, egui::Vec2::splat(side)), whole, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon the toolbar and the viewer's bar ask for draws something.
    #[test]
    fn every_icon_draws() {
        let names = [
            "select", "hand", "zoom", "rotate", "undo", "redo", "anchor", "rect", "circle", "polygon", "star", "pen", "clone", "eraser", "brush", "pin", "mask", "featherPoint", "text", "vtext", "clock", "track",
            "particles", "light", "orbit", "camera", "transparency", "grid", "rulers", "safe", "roi", "snap", "box", "snapshot", "warp", "subject", "onion",
            "gallery", "copyFrame", "saveFrame", "gear", "favorite", "favoriteNot",
        ];
        for name in names {
            let pix = render(name, Color32::WHITE, 32, false).expect("a picture");
            assert!(pix.data().chunks_exact(4).any(|px| px[3] > 0), "{name} drew nothing");
        }
    }
}
