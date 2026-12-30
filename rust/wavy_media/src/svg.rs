//! What an SVG draws (svg_shapes.cpp): its paths, rectangles, circles,
//! ellipses, lines and polygons, each with its fill and stroke --
//! presentation attributes, inline style, and the simple class, id and tag
//! rules of a `<style>` block. Groups' transforms and opacity carry down;
//! `<use>` draws what it points at. Text, pictures, masks and clip paths are
//! left out.
//!
//! Gradients (past the Qt program, which made each one colour, its stops'
//! average): linear and radial, their stops' colours and opacity, their units,
//! gradientTransform and what they take from the gradient their href names --
//! as a shape layer's Gradient Fill or Stroke keeps one, from a Start Point to
//! an End Point; the average stays as the shape's colour.
//!
//! The same shapes are made again as shape layers (Layer > Shapes from SVG
//! Layer) and drawn as the picture of an SVG brought in as footage.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node, ParsingOptions};
use wavy_core::project::Color;

const PI: f64 = std::f64::consts::PI;

/// A piece of an outline, in the box asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cubic((f64, f64), (f64, f64), (f64, f64)),
    Close,
}

/// One thing an SVG draws, as a shape layer draws it.
#[derive(Clone, Debug)]
pub struct Shape {
    /// Its id, or what it is and which ("path 3").
    pub name: String,
    pub path: Vec<Seg>,
    pub fill: Option<[f64; 4]>,
    pub stroke: Option<[f64; 4]>,
    /// In the box's units, centred on the outline.
    pub stroke_width: f64,
    /// Its own, its groups', and its paint's.
    pub opacity: f64,
    /// Drawn as a loop: filled outlines always are.
    pub closed: bool,
    /// The fill is by the even-odd rule; otherwise by winding.
    pub even_odd: bool,
    /// Drawn point by point, so it may cross itself.
    pub may_cross: bool,
    /// Stroke ends and corners as the file asks (SVG's butt and miter).
    pub cap: u8,
    pub join: u8,
    pub miter: f64,
    /// Its fill's and its stroke's gradients, where they are ones.
    pub fill_gradient: Option<Gradient>,
    pub stroke_gradient: Option<Gradient>,
}

/// A fill's or a stroke's gradient as a shape layer keeps one: linear from its
/// Start Point to its End Point, or radial, centred on Start and reaching to
/// End -- both in the box asked for -- through its stops: where along it
/// (0..1) and the colour there, its alpha the stop's opacity (and, where the
/// shape keeps two opacities apart, its fill's or stroke's).
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub radial: bool,
    pub start: (f64, f64),
    pub end: (f64, f64),
    pub stops: Vec<(f64, [f64; 4])>,
}

/// A gradient as the file defines it -- its own attributes and stops, or
/// those of the gradient its href names -- in its own space, before the
/// shape's box or transform.
#[derive(Clone, Debug)]
struct GradientDef {
    radial: bool,
    /// Its numbers are shares of the shape's box (objectBoundingBox).
    of_box: bool,
    /// gradientTransform.
    turn: Mat,
    /// Linear: x1, y1, x2, y2. Radial: cx, cy, r and r.
    at: [f64; 4],
    stops: Vec<(f64, [f64; 4])>,
}

/// x' = m11 x + m21 y + dx, y' = m12 x + m22 y + dy (QTransform's order).
#[derive(Clone, Copy, Debug)]
struct Mat {
    m11: f64,
    m12: f64,
    m21: f64,
    m22: f64,
    dx: f64,
    dy: f64,
}

impl Mat {
    const ONE: Mat = Mat { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 0.0, dy: 0.0 };

    fn new(m11: f64, m12: f64, m21: f64, m22: f64, dx: f64, dy: f64) -> Mat {
        Mat { m11, m12, m21, m22, dx, dy }
    }

    fn translate(x: f64, y: f64) -> Mat {
        Mat::new(1.0, 0.0, 0.0, 1.0, x, y)
    }

    /// This one first, then `next`.
    fn then(self, n: Mat) -> Mat {
        Mat::new(
            self.m11 * n.m11 + self.m12 * n.m21,
            self.m11 * n.m12 + self.m12 * n.m22,
            self.m21 * n.m11 + self.m22 * n.m21,
            self.m21 * n.m12 + self.m22 * n.m22,
            self.dx * n.m11 + self.dy * n.m21 + n.dx,
            self.dx * n.m12 + self.dy * n.m22 + n.dy,
        )
    }

    fn map(self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.m11 * x + self.m21 * y + self.dx, self.m12 * x + self.m22 * y + self.dy)
    }

    fn determinant(self) -> f64 {
        self.m11 * self.m22 - self.m12 * self.m21
    }
}

/// Numbers as SVG writes them, one after another: "-1.5e3", ".5", "1.5.5"
/// read as 1.5 and .5, "10-5" as 10 and -5, commas or spaces between or none.
struct Reader<'a> {
    s: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader { s: text.as_bytes(), at: 0 }
    }

    fn skip(&mut self) {
        while self.at < self.s.len() && (self.s[self.at].is_ascii_whitespace() || self.s[self.at] == b',') {
            self.at += 1;
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let begin = self.at;
        if matches!(self.s.get(self.at), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let (mut digits, mut dot) = (false, false);
        while let Some(&c) = self.s.get(self.at) {
            if c.is_ascii_digit() {
                digits = true;
            } else if c == b'.' && !dot {
                dot = true;
            } else {
                break;
            }
            self.at += 1;
        }
        if !digits {
            self.at = begin;
            return None;
        }
        if matches!(self.s.get(self.at), Some(b'e' | b'E')) {
            let mut e = self.at + 1;
            if matches!(self.s.get(e), Some(b'+' | b'-')) {
                e += 1;
            }
            if self.s.get(e).is_some_and(u8::is_ascii_digit) {
                self.at = e;
                while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
            }
        }
        let v: f64 = std::str::from_utf8(&self.s[begin..self.at]).ok()?.parse().ok()?;
        v.is_finite().then_some(v)
    }

    /// An arc's flag: a single 0 or 1, which may run into what follows.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.at)?;
        if c == b'0' || c == b'1' {
            self.at += 1;
            return Some(c == b'1');
        }
        None
    }

    fn rest(&self) -> &'a str {
        std::str::from_utf8(&self.s[self.at..]).unwrap_or("")
    }
}

/// A length in user units: px or none, pt, pc, mm, cm, in, or a percentage of
/// `whole`.
fn length(text: &str, fallback: f64, whole: f64) -> f64 {
    let t = text.trim();
    let mut r = Reader::new(t);
    let Some(v) = r.number() else { return fallback };
    match r.rest().trim().to_ascii_lowercase().as_str() {
        "pt" => v * 4.0 / 3.0,
        "pc" => v * 16.0,
        "mm" => v * 96.0 / 25.4,
        "cm" => v * 96.0 / 2.54,
        "in" => v * 96.0,
        "%" => v / 100.0 * whole,
        _ => v,
    }
}

fn opacity(text: &str, fallback: f64) -> f64 {
    let mut r = Reader::new(text.trim());
    let Some(mut v) = r.number() else { return fallback };
    if r.rest().trim() == "%" {
        v /= 100.0;
    }
    v.clamp(0.0, 1.0)
}

enum Painted {
    /// Not said, or not understood.
    Unknown,
    None,
    Colour([f64; 4]),
}

/// A colour: a name, #rgb, #rrggbb, rgb() or rgba(), a gradient's average by
/// url(#id), or none.
fn colour(text: &str, paints: &HashMap<String, [f64; 4]>) -> Painted {
    let v = text.trim();
    if v.is_empty() {
        return Painted::Unknown;
    }
    if v == "none" || v == "transparent" {
        return Painted::None;
    }
    if v.starts_with("url(") {
        let (hash, close) = (v.find('#'), v.find(')'));
        if let (Some(h), Some(c)) = (hash, close) {
            if c > h {
                if let Some(&found) = paints.get(v[h + 1..c].trim()) {
                    return Painted::Colour(found);
                }
            }
        }
        // A colour may follow the url, for when it cannot be reached.
        if let Some(c) = close.filter(|&c| c + 1 < v.len()) {
            return colour(&v[c + 1..], paints);
        }
        return Painted::Colour([0.0, 0.0, 0.0, 1.0]);
    }
    if v.len() >= 3 && v[..3].eq_ignore_ascii_case("rgb") {
        let (Some(open), Some(close)) = (v.find('('), v.rfind(')')) else { return Painted::Unknown };
        if close < open {
            return Painted::Unknown;
        }
        let inside = &v[open + 1..close];
        let mut r = Reader::new(inside);
        let mut part = [0.0, 0.0, 0.0, 1.0];
        for (k, slot) in part.iter_mut().enumerate() {
            let Some(n) = r.number() else { break };
            let percent = r.rest().starts_with('%');
            if percent {
                r.at += 1;
            }
            *slot = if k < 3 { (if percent { n * 2.55 } else { n }) / 255.0 } else if percent { n / 100.0 } else { n };
            r.skip();
            if r.rest().starts_with('/') {
                r.at += 1;
            }
        }
        // As a QColor keeps them.
        return Painted::Colour(part.map(|p| f64::from(p.clamp(0.0, 1.0) as f32)));
    }
    let c = Color::from_name(&v.encode_utf16().collect::<Vec<u16>>());
    if c.valid {
        Painted::Colour(c.rgba_f().map(f64::from))
    } else {
        Painted::Unknown
    }
}

/// transform="...": matrix, translate, scale, rotate (round a point too),
/// skewX and skewY, the last listed applied first.
fn transform(text: &str) -> Mat {
    let mut total = Mat::ONE;
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        let name_end = rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len());
        let name = &rest[..name_end];
        let after = rest[name_end..].trim_start();
        if name.is_empty() || !after.starts_with('(') {
            break;
        }
        let Some(close) = after.find(')') else { break };
        let mut r = Reader::new(&after[1..close]);
        let mut v = Vec::new();
        while let Some(n) = r.number() {
            v.push(n);
        }
        rest = &after[close + 1..];
        let arg = |i: usize, fallback: f64| v.get(i).copied().unwrap_or(fallback);
        let t = match name {
            "matrix" if v.len() >= 6 => Mat::new(v[0], v[1], v[2], v[3], v[4], v[5]),
            "translate" => Mat::translate(arg(0, 0.0), arg(1, 0.0)),
            "scale" => Mat::new(arg(0, 1.0), 0.0, 0.0, arg(1, arg(0, 1.0)), 0.0, 0.0),
            "rotate" => {
                let (cx, cy) = (arg(1, 0.0), arg(2, 0.0));
                let a = arg(0, 0.0) * PI / 180.0;
                Mat::translate(-cx, -cy).then(Mat::new(a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0)).then(Mat::translate(cx, cy))
            }
            "skewX" => Mat::new(1.0, 0.0, (arg(0, 0.0) * PI / 180.0).tan(), 1.0, 0.0, 0.0),
            "skewY" => Mat::new(1.0, (arg(0, 0.0) * PI / 180.0).tan(), 0.0, 1.0, 0.0, 0.0),
            _ => Mat::ONE,
        };
        total = t.then(total);
    }
    total
}

/// An outline being drawn, with where the pen is.
#[derive(Default)]
struct Pen {
    path: Vec<Seg>,
}

impl Pen {
    fn move_to(&mut self, p: (f64, f64)) {
        self.path.push(Seg::Move(p.0, p.1));
    }

    fn line_to(&mut self, p: (f64, f64)) {
        self.path.push(Seg::Line(p.0, p.1));
    }

    fn cubic(&mut self, a: (f64, f64), b: (f64, f64), p: (f64, f64)) {
        self.path.push(Seg::Cubic(a, b, p));
    }

    fn quad(&mut self, from: (f64, f64), q: (f64, f64), p: (f64, f64)) {
        let third = |a: (f64, f64)| (a.0 + (q.0 - a.0) * 2.0 / 3.0, a.1 + (q.1 - a.1) * 2.0 / 3.0);
        self.cubic(third(from), third(p), p);
    }

    fn close(&mut self) {
        self.path.push(Seg::Close);
    }

    /// An elliptical arc as SVG gives it, drawn as cubic curves of at most a
    /// quarter turn each.
    #[allow(clippy::too_many_arguments)]
    fn arc(&mut self, from: (f64, f64), rx: f64, ry: f64, degrees: f64, large: bool, sweep: bool, to: (f64, f64)) {
        if from == to {
            return;
        }
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx < 1e-12 || ry < 1e-12 {
            self.line_to(to);
            return;
        }
        let phi = degrees * PI / 180.0;
        let (cs, sn) = (phi.cos(), phi.sin());
        let (dx2, dy2) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
        let (x1, y1) = (cs * dx2 + sn * dy2, -sn * dx2 + cs * dy2);
        let reach = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
        if reach > 1.0 {
            rx *= reach.sqrt();
            ry *= reach.sqrt();
        }
        let (rx2, ry2) = (rx * rx, ry * ry);
        let num = rx2 * ry2 - rx2 * y1 * y1 - ry2 * x1 * x1;
        let den = rx2 * y1 * y1 + ry2 * x1 * x1;
        let coef = if large != sweep { 1.0 } else { -1.0 } * (if den > 0.0 { num / den } else { 0.0f64 }).max(0.0).sqrt();
        let (cxp, cyp) = (coef * rx * y1 / ry, -coef * ry * x1 / rx);
        let (cx, cy) = (cs * cxp - sn * cyp + (from.0 + to.0) / 2.0, sn * cxp + cs * cyp + (from.1 + to.1) / 2.0);
        let angle = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        let (ux, uy, vx, vy) = ((x1 - cxp) / rx, (y1 - cyp) / ry, (-x1 - cxp) / rx, (-y1 - cyp) / ry);
        let start = angle(1.0, 0.0, ux, uy);
        let mut turn = angle(ux, uy, vx, vy);
        if !sweep && turn > 0.0 {
            turn -= 2.0 * PI;
        } else if sweep && turn < 0.0 {
            turn += 2.0 * PI;
        }
        let pieces = ((turn.abs() / (PI / 2.0) - 1e-9).ceil() as i32).max(1);
        let step = turn / f64::from(pieces);
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let place = |x: f64, y: f64| (cx + rx * cs * x - ry * sn * y, cy + rx * sn * x + ry * cs * y);
        for i in 0..pieces {
            let a = start + f64::from(i) * step;
            let b = a + step;
            let c1 = place(a.cos() - k * a.sin(), a.sin() + k * a.cos());
            let c2 = place(b.cos() + k * b.sin(), b.sin() - k * b.cos());
            self.cubic(c1, c2, if i + 1 == pieces { to } else { place(b.cos(), b.sin()) });
        }
    }

    /// QPainterPath::addEllipse: from three o'clock, downward first.
    fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        const K: f64 = 0.552_284_749_830_793_6;
        let (kx, ky) = (rx * K, ry * K);
        self.move_to((cx + rx, cy));
        self.cubic((cx + rx, cy + ky), (cx + kx, cy + ry), (cx, cy + ry));
        self.cubic((cx - kx, cy + ry), (cx - rx, cy + ky), (cx - rx, cy));
        self.cubic((cx - rx, cy - ky), (cx - kx, cy - ry), (cx, cy - ry));
        self.cubic((cx + kx, cy - ry), (cx + rx, cy - ky), (cx + rx, cy));
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.move_to((x, y));
        self.line_to((x + w, y));
        self.line_to((x + w, y + h));
        self.line_to((x, y + h));
        self.line_to((x, y));
        self.close();
    }

    /// QPainterPath::addRoundedRect: from the left edge, round to the right.
    fn rounded(&mut self, x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) {
        const K: f64 = 0.552_284_749_830_793_6;
        let (kx, ky) = (rx * (1.0 - K), ry * (1.0 - K));
        self.move_to((x, y + ry));
        self.cubic((x, y + ky), (x + kx, y), (x + rx, y));
        self.line_to((x + w - rx, y));
        self.cubic((x + w - kx, y), (x + w, y + ky), (x + w, y + ry));
        self.line_to((x + w, y + h - ry));
        self.cubic((x + w, y + h - ky), (x + w - kx, y + h), (x + w - rx, y + h));
        self.line_to((x + rx, y + h));
        self.cubic((x + kx, y + h), (x, y + h - ky), (x, y + h - ry));
        self.line_to((x, y + ry));
        self.close();
    }
}

/// A path's d attribute: every command, absolute and relative; and whether
/// every outline in it was closed with Z.
fn path_data(d: &str) -> (Vec<Seg>, bool) {
    let mut pen = Pen::default();
    let mut r = Reader::new(d);
    let mut command: u8 = 0;
    let (mut current, mut start, mut control) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
    let mut previous = 0u8;
    let (mut open, mut all_closed) = (false, true);
    loop {
        r.skip();
        if r.at >= r.s.len() {
            break;
        }
        let c = r.s[r.at];
        if c.is_ascii_alphabetic() {
            command = c;
            r.at += 1;
        } else if command == 0 {
            break;
        }
        let relative = command.is_ascii_lowercase();
        let what = command.to_ascii_uppercase();
        let point = |r: &mut Reader, current: (f64, f64)| -> Option<(f64, f64)> {
            let x = r.number()?;
            let y = r.number()?;
            Some(if relative { (current.0 + x, current.1 + y) } else { (x, y) })
        };
        if what == b'Z' {
            if open {
                pen.close();
            }
            open = false;
            current = start;
            previous = b'Z';
            command = 0;
            continue;
        }
        if what == b'M' {
            let Some(p) = point(&mut r, current) else { break };
            if open {
                all_closed = false;
            }
            open = false;
            pen.move_to(p);
            current = p;
            start = p;
            previous = b'M';
            command = if relative { b'l' } else { b'L' }; // pairs after the first are lines
            continue;
        }
        let drawn = (|| -> Option<()> {
            // A command after Z starts again from where the outline began.
            if previous == b'Z' {
                pen.move_to(current);
            }
            match what {
                b'L' => {
                    let p = point(&mut r, current)?;
                    pen.line_to(p);
                    current = p;
                }
                b'H' => {
                    let x = r.number()?;
                    current.0 = if relative { current.0 + x } else { x };
                    pen.line_to(current);
                }
                b'V' => {
                    let y = r.number()?;
                    current.1 = if relative { current.1 + y } else { y };
                    pen.line_to(current);
                }
                b'C' => {
                    let c1 = point(&mut r, current)?;
                    let c2 = point(&mut r, current)?;
                    let p = point(&mut r, current)?;
                    pen.cubic(c1, c2, p);
                    control = c2;
                    current = p;
                }
                b'S' => {
                    let c2 = point(&mut r, current)?;
                    let p = point(&mut r, current)?;
                    let c1 = if previous == b'C' || previous == b'S' { (current.0 * 2.0 - control.0, current.1 * 2.0 - control.1) } else { current };
                    pen.cubic(c1, c2, p);
                    control = c2;
                    current = p;
                }
                b'Q' => {
                    let q = point(&mut r, current)?;
                    let p = point(&mut r, current)?;
                    pen.quad(current, q, p);
                    control = q;
                    current = p;
                }
                b'T' => {
                    let p = point(&mut r, current)?;
                    let q = if previous == b'Q' || previous == b'T' { (current.0 * 2.0 - control.0, current.1 * 2.0 - control.1) } else { current };
                    pen.quad(current, q, p);
                    control = q;
                    current = p;
                }
                b'A' => {
                    let rx = r.number()?;
                    let ry = r.number()?;
                    let degrees = r.number()?;
                    let large = r.flag()?;
                    let sweep = r.flag()?;
                    let p = point(&mut r, current)?;
                    pen.arc(current, rx, ry, degrees, large, sweep, p);
                    current = p;
                }
                _ => return None,
            }
            Some(())
        })();
        if drawn.is_none() {
            break;
        }
        open = true;
        previous = what;
    }
    if open {
        all_closed = false;
    }
    (pen.path, all_closed)
}

fn attr<'a>(e: Node<'a, '_>, name: &str) -> Option<&'a str> {
    e.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// The outline an element draws in its own user units; None when it draws
/// none. `view` (width, height) sizes percentages.
fn outline(e: Node, view: (f64, f64)) -> Option<(Vec<Seg>, bool)> {
    let (w, h) = view;
    let diagonal = w.hypot(h) / 2f64.sqrt();
    let num = |key: &str, fallback: f64, whole: f64| length(attr(e, key).unwrap_or(""), fallback, whole);
    let mut pen = Pen::default();
    let mut closed = true;
    match e.tag_name().name() {
        "path" => {
            let (path, shut) = path_data(attr(e, "d").unwrap_or(""));
            pen.path = path;
            closed = shut;
        }
        "rect" => {
            let (width, height) = (num("width", 0.0, w), num("height", 0.0, h));
            if width <= 0.0 || height <= 0.0 {
                return None;
            }
            let (mut rx, mut ry) = (num("rx", -1.0, w), num("ry", -1.0, h));
            if rx < 0.0 {
                rx = ry;
            }
            if ry < 0.0 {
                ry = rx;
            }
            let (rx, ry) = (rx.clamp(0.0, width / 2.0), ry.clamp(0.0, height / 2.0));
            let (x, y) = (num("x", 0.0, w), num("y", 0.0, h));
            if rx > 0.0 && ry > 0.0 {
                pen.rounded(x, y, width, height, rx, ry);
            } else {
                pen.rect(x, y, width, height);
            }
        }
        "circle" => {
            let radius = num("r", 0.0, diagonal);
            if radius <= 0.0 {
                return None;
            }
            pen.ellipse(num("cx", 0.0, w), num("cy", 0.0, h), radius, radius);
        }
        "ellipse" => {
            let (rx, ry) = (num("rx", 0.0, w), num("ry", 0.0, h));
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            pen.ellipse(num("cx", 0.0, w), num("cy", 0.0, h), rx, ry);
        }
        "line" => {
            pen.move_to((num("x1", 0.0, w), num("y1", 0.0, h)));
            pen.line_to((num("x2", 0.0, w), num("y2", 0.0, h)));
            closed = false;
        }
        name @ ("polyline" | "polygon") => {
            let mut r = Reader::new(attr(e, "points").unwrap_or(""));
            let mut first = true;
            while let (Some(x), Some(y)) = (r.number(), r.number()) {
                if first {
                    pen.move_to((x, y));
                } else {
                    pen.line_to((x, y));
                }
                first = false;
            }
            if pen.path.len() < 2 {
                return None;
            }
            if name == "polygon" {
                pen.close();
            } else {
                closed = false;
            }
        }
        _ => return None,
    }
    // QPainterPath::isEmpty: nothing, or a lone move.
    (pen.path.iter().any(|s| !matches!(s, Seg::Move(..)))).then_some((pen.path, closed))
}

/// "name: value; name: value", the names in lower case.
fn declarations(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for part in text.split(';') {
        let Some(colon) = part.find(':').filter(|&c| c > 0) else { continue };
        let mut value = part[colon + 1..].trim();
        if let Some(cut) = value.strip_suffix("!important") {
            value = cut.trim();
        }
        out.insert(part[..colon].trim().to_lowercase(), value.to_string());
    }
    out
}

type Rules = HashMap<String, HashMap<String, String>>;

/// A `<style>` block's rules by selector: ".name", "#id", "tag", "tag.name".
fn read_rules(text: &str, rules: &mut Rules) {
    let mut clean = text.to_string();
    while let Some(open) = clean.find("/*") {
        match clean[open + 2..].find("*/") {
            Some(end) => clean.replace_range(open..open + 2 + end + 2, ""),
            None => clean.truncate(open),
        }
    }
    let mut at = 0;
    while at < clean.len() {
        let Some(open) = clean[at..].find('{').map(|i| i + at) else { break };
        let Some(close) = clean[open..].find('}').map(|i| i + open) else { break };
        let found = declarations(&clean[open + 1..close]);
        for selector in clean[at..open].split(',') {
            let key = selector.trim();
            if key.is_empty() || key.starts_with('@') {
                continue;
            }
            let into = rules.entry(key.to_string()).or_default();
            into.extend(found.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        at = close + 1;
    }
}

const STYLE_KEYS: [&str; 13] = [
    "fill", "stroke", "stroke-width", "fill-opacity", "stroke-opacity", "opacity", "fill-rule", "color", "display", "visibility", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit",
];

/// What styles an element: its presentation attributes, then the rules for
/// its tag, classes and id, then its own style attribute.
fn style_of(e: Node, rules: &Rules) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for key in STYLE_KEYS {
        if let Some(v) = attr(e, key) {
            out.insert(key.to_string(), v.to_string());
        }
    }
    let mut take = |selector: &str| {
        if let Some(found) = rules.get(selector) {
            out.extend(found.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    };
    let tag = e.tag_name().name();
    take(tag);
    for name in attr(e, "class").unwrap_or("").split_whitespace() {
        take(&format!(".{name}"));
        take(&format!("{tag}.{name}"));
    }
    if let Some(id) = attr(e, "id") {
        take(&format!("#{id}"));
    }
    out.extend(declarations(attr(e, "style").unwrap_or("")));
    out
}

fn gradient_colour<'a>(g: Node<'a, '_>, by_id: &HashMap<&'a str, Node<'a, '_>>, depth: u32) -> [f64; 4] {
    let (mut sum, mut count) = ([0.0f64; 4], 0);
    for stop in g.children().filter(|c| c.is_element() && c.tag_name().name() == "stop") {
        let style = declarations(attr(stop, "style").unwrap_or(""));
        let named = style.get("stop-color").map(String::as_str).or_else(|| attr(stop, "stop-color")).unwrap_or("black");
        let c = match colour(named, &HashMap::new()) {
            Painted::Colour(c) => c,
            _ => [0.0, 0.0, 0.0, 1.0],
        };
        let said = style.get("stop-opacity").map(String::as_str).or_else(|| attr(stop, "stop-opacity")).unwrap_or("1");
        for k in 0..3 {
            sum[k] += c[k];
        }
        sum[3] += opacity(said, 1.0) * c[3];
        count += 1;
    }
    if count == 0 {
        let href = attr(g, "href").unwrap_or("").trim();
        if depth < 8 {
            if let Some(&other) = href.strip_prefix('#').and_then(|id| by_id.get(id)) {
                return gradient_colour(other, by_id, depth + 1);
            }
        }
        return [0.0, 0.0, 0.0, 1.0];
    }
    sum.map(|v| v / f64::from(count))
}

/// A stop's colour, its alpha its opacity too (black where unsaid).
fn stop_colour(stop: Node) -> [f64; 4] {
    let style = declarations(attr(stop, "style").unwrap_or(""));
    let named = style.get("stop-color").map(String::as_str).or_else(|| attr(stop, "stop-color")).unwrap_or("black");
    let mut c = match colour(named, &HashMap::new()) {
        Painted::Colour(c) => c,
        _ => [0.0, 0.0, 0.0, 1.0],
    };
    let said = style.get("stop-opacity").map(String::as_str).or_else(|| attr(stop, "stop-opacity")).unwrap_or("1");
    c[3] *= opacity(said, 1.0);
    c
}

/// A gradient's definition: what it says, else what the gradient its href
/// names says, and so on; `view` sizes the percentages of one in user units.
fn gradient_def<'a>(g: Node<'a, '_>, by_id: &HashMap<&'a str, Node<'a, '_>>, view: (f64, f64)) -> GradientDef {
    let named = |node: Node<'a, '_>| attr(node, "href").map(str::trim).and_then(|h| h.strip_prefix('#')).and_then(|id| by_id.get(id).copied());
    let said = |name: &str| -> Option<&'a str> {
        let mut node = g;
        for _ in 0..8 {
            if let Some(v) = attr(node, name) {
                return Some(v);
            }
            node = named(node)?;
        }
        None
    };
    let radial = g.tag_name().name() == "radialGradient";
    let of_box = said("gradientUnits").map_or(true, |u| u.trim() != "userSpaceOnUse");
    let turn = transform(said("gradientTransform").unwrap_or(""));
    let (w, h) = if of_box { (1.0, 1.0) } else { view };
    let diagonal = w.hypot(h) / 2f64.sqrt();
    let len = |name: &str, fallback: f64, whole: f64| said(name).map_or(fallback, |v| length(v, fallback, whole));
    let at = if radial {
        let r = len("r", 0.5 * diagonal, diagonal);
        [len("cx", 0.5 * w, w), len("cy", 0.5 * h, h), r, r]
    } else {
        [len("x1", 0.0, w), len("y1", 0.0, h), len("x2", w, w), len("y2", 0.0, h)]
    };
    // Its own stops, else those of the one it names.
    let mut stops = Vec::new();
    let mut node = Some(g);
    for _ in 0..8 {
        let Some(here) = node else { break };
        for stop in here.children().filter(|c| c.is_element() && c.tag_name().name() == "stop") {
            let offset = length(attr(stop, "offset").unwrap_or("0"), 0.0, 1.0).clamp(0.0, 1.0);
            let before = stops.last().map_or(0.0, |s: &(f64, [f64; 4])| s.0);
            stops.push((offset.max(before), stop_colour(stop)));
        }
        if !stops.is_empty() {
            break;
        }
        node = named(here);
    }
    GradientDef { radial, of_box, turn, at, stops }
}

/// The gradient `d` for an outline whose own box (left, top, right, bottom,
/// in its own units) is `b`, carried by `here` into the box asked for. None
/// where it cannot be one: fewer than two stops (one is a colour), or shares
/// of a box with no area.
fn placed_gradient(d: &GradientDef, b: [f64; 4], here: Mat) -> Option<Gradient> {
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    if d.stops.len() < 2 || (d.of_box && !(bw > 0.0 && bh > 0.0)) {
        return None;
    }
    let to_user = |p: (f64, f64)| {
        let p = d.turn.map(p);
        if d.of_box {
            (b[0] + p.0 * bw, b[1] + p.1 * bh)
        } else {
            p
        }
    };
    let (start, end) = if d.radial { ((d.at[0], d.at[1]), (d.at[0] + d.at[2], d.at[1])) } else { ((d.at[0], d.at[1]), (d.at[2], d.at[3])) };
    Some(Gradient { radial: d.radial, start: here.map(to_user(start)), end: here.map(to_user(end)), stops: d.stops.clone() })
}

/// The id a `url(#id)` paint names.
fn url_id(text: &str) -> Option<&str> {
    let v = text.trim();
    let inside = v.strip_prefix("url(")?;
    let (open, close) = (inside.find('#')?, inside.find(')')?);
    (close > open).then(|| inside[open + 1..close].trim())
}

/// The paint that carries down from group to group.
#[derive(Clone, Copy)]
struct Paint {
    fill: Option<[f64; 4]>,
    fill_none: bool,
    /// Which of the file's gradients the fill and the stroke are, if any.
    fill_gradient: Option<usize>,
    stroke_gradient: Option<usize>,
    stroke: Option<[f64; 4]>,
    stroke_none: bool,
    stroke_width: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    even_odd: bool,
    hidden: bool,
    /// What currentColor is.
    current: [f64; 4],
    cap: u8,
    join: u8,
    miter: f64,
}

struct Walk<'a, 'i> {
    rules: Rules,
    by_id: HashMap<&'a str, Node<'a, 'i>>,
    paints: HashMap<String, [f64; 4]>,
    /// The file's gradients, and their places by id.
    gradients: Vec<GradientDef>,
    gradient_ids: HashMap<String, usize>,
    view: (f64, f64),
    out: Vec<Shape>,
    /// How many of each kind have no id.
    unnamed: HashMap<String, usize>,
    texts: usize,
    pictures: usize,
    /// `<use>` pointing at `<use>` can multiply without end.
    visits: usize,
}

const UNSEEN: [&str; 14] = ["defs", "clipPath", "mask", "symbol", "pattern", "marker", "title", "desc", "metadata", "style", "linearGradient", "radialGradient", "filter", "script"];

fn walk<'a, 'i>(w: &mut Walk<'a, 'i>, e: Node<'a, 'i>, parent: Mat, mut paint: Paint, shade: f64, depth: u32) {
    w.visits += 1;
    if depth > 48 || w.visits > 200_000 || w.out.len() >= 4000 {
        return;
    }
    let tag = e.tag_name().name();
    if UNSEEN.contains(&tag) || tag == "foreignObject" {
        return;
    }
    if tag == "text" {
        w.texts += 1;
        return;
    }
    if tag == "image" {
        w.pictures += 1;
        return;
    }
    let style = style_of(e, &w.rules);
    if style.get("display").is_some_and(|v| v.trim() == "none") {
        return;
    }
    if let Some(v) = style.get("color") {
        if let Painted::Colour(c) = colour(v, &w.paints) {
            paint.current = c;
        }
    }
    let current = paint.current;
    let paints = &w.paints;
    let paint_of = |key: &str, shown: &mut Option<[f64; 4]>, none: &mut bool| {
        let Some(v) = style.get(key).map(|v| v.trim()) else { return };
        if v == "inherit" {
            return;
        }
        if v == "currentColor" {
            *shown = Some(current);
            *none = false;
            return;
        }
        match colour(v, paints) {
            Painted::None => *none = true,
            Painted::Colour(c) => {
                *shown = Some(c);
                *none = false;
            }
            Painted::Unknown => {}
        }
    };
    paint_of("fill", &mut paint.fill, &mut paint.fill_none);
    paint_of("stroke", &mut paint.stroke, &mut paint.stroke_none);
    // A paint said anew is a gradient or not; inherit leaves it as it was.
    // A gradient's colour (its stops' average) is opaque: its stops keep
    // their own opacity.
    for (key, gradient, shown) in [("fill", &mut paint.fill_gradient, &mut paint.fill), ("stroke", &mut paint.stroke_gradient, &mut paint.stroke)] {
        let Some(v) = style.get(key).map(|v| v.trim()).filter(|v| *v != "inherit") else { continue };
        *gradient = url_id(v).and_then(|id| w.gradient_ids.get(id).copied());
        if gradient.is_some() {
            if let Some(c) = shown.as_mut() {
                c[3] = 1.0;
            }
        }
    }
    let diagonal = w.view.0.hypot(w.view.1) / 2f64.sqrt();
    if let Some(v) = style.get("stroke-width") {
        paint.stroke_width = length(v, paint.stroke_width, diagonal);
    }
    if let Some(v) = style.get("fill-opacity") {
        paint.fill_opacity = opacity(v, paint.fill_opacity);
    }
    if let Some(v) = style.get("stroke-opacity") {
        paint.stroke_opacity = opacity(v, paint.stroke_opacity);
    }
    if let Some(v) = style.get("fill-rule") {
        paint.even_odd = v.trim() == "evenodd";
    }
    if let Some(v) = style.get("visibility") {
        paint.hidden = matches!(v.trim(), "hidden" | "collapse");
    }
    if let Some(v) = style.get("stroke-linecap") {
        paint.cap = match v.trim() {
            "round" => 1,
            "square" => 2,
            _ => 0,
        };
    }
    if let Some(v) = style.get("stroke-linejoin") {
        paint.join = match v.trim() {
            "round" => 1,
            "bevel" => 2,
            _ => 0,
        };
    }
    if let Some(v) = style.get("stroke-miterlimit") {
        paint.miter = length(v, paint.miter, 0.0);
    }
    let own = style.get("opacity").map_or(1.0, |v| opacity(v, 1.0));
    let here = transform(attr(e, "transform").unwrap_or("")).then(parent);
    if matches!(tag, "g" | "svg" | "a" | "switch") {
        for child in e.children().filter(|c| c.is_element()) {
            walk(w, child, here, paint, shade * own, depth + 1);
        }
        return;
    }
    if tag == "use" {
        let href = attr(e, "href").unwrap_or("").trim();
        let Some(&target) = href.strip_prefix('#').and_then(|id| w.by_id.get(id)) else { return };
        let moved = Mat::translate(length(attr(e, "x").unwrap_or(""), 0.0, w.view.0), length(attr(e, "y").unwrap_or(""), 0.0, w.view.1)).then(here);
        if target.tag_name().name() == "symbol" {
            for child in target.children().filter(|c| c.is_element()) {
                walk(w, child, moved, paint, shade * own, depth + 1);
            }
        } else {
            walk(w, target, moved, paint, shade * own, depth + 1);
        }
        return;
    }
    if paint.hidden {
        return;
    }
    let Some((local, closed)) = outline(e, w.view) else { return };
    let faded = |c: Option<[f64; 4]>, by: f64| {
        c.map(|c| [c[0], c[1], c[2], c[3] * by]).filter(|c| c[3] > 0.0)
    };
    let fill = if !paint.fill_none && tag != "line" { faded(paint.fill, paint.fill_opacity) } else { None };
    let width = paint.stroke_width * here.determinant().abs().sqrt();
    let stroke = if !paint.stroke_none && width > 0.0 { faded(paint.stroke, paint.stroke_opacity) } else { None };
    if fill.is_none() && stroke.is_none() {
        return;
    }
    let mut name = attr(e, "id").unwrap_or("").trim().to_string();
    if name.is_empty() {
        let n = w.unnamed.entry(tag.to_string()).or_insert(0);
        *n += 1;
        name = format!("{tag} {n}");
    }
    // Only an outline drawn point by point can cross itself.
    let may_cross = matches!(tag, "path" | "polygon" | "polyline");
    let mapped: Vec<Seg> = local
        .iter()
        .map(|s| match *s {
            Seg::Move(x, y) => {
                let p = here.map((x, y));
                Seg::Move(p.0, p.1)
            }
            Seg::Line(x, y) => {
                let p = here.map((x, y));
                Seg::Line(p.0, p.1)
            }
            Seg::Cubic(a, b, p) => Seg::Cubic(here.map(a), here.map(b), here.map(p)),
            Seg::Close => Seg::Close,
        })
        .collect();
    // Its gradients where it is painted with them, placed by its own box.
    let mut own_box = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for s in &local {
        let points: &[(f64, f64)] = match s {
            Seg::Move(x, y) | Seg::Line(x, y) => &[(*x, *y)],
            Seg::Cubic(a, b, p) => &[*a, *b, *p],
            Seg::Close => &[],
        };
        for &(x, y) in points {
            own_box = [own_box[0].min(x), own_box[1].min(y), own_box[2].max(x), own_box[3].max(y)];
        }
    }
    let fill_gradient = paint.fill_gradient.filter(|_| fill.is_some()).and_then(|i| placed_gradient(&w.gradients[i], own_box, here));
    let stroke_gradient = paint.stroke_gradient.filter(|_| stroke.is_some()).and_then(|i| placed_gradient(&w.gradients[i], own_box, here));
    // One shape as a shape layer draws it. The opacity of its fill or stroke
    // is the layer's when that is all it draws, or when both share it; kept
    // apart, a gradient's goes into its stops.
    let add = |out: &mut Vec<Shape>, called: String, mut f: Option<[f64; 4]>, mut s: Option<[f64; 4]>, mut fg: Option<Gradient>, mut sg: Option<Gradient>, shut: bool| {
        let mut shown = shade * own;
        let alike = matches!((f, s), (Some(a), Some(b)) if (a[3] - b[3]).abs() * 1e5 <= a[3].abs().min(b[3].abs()));
        if f.is_some() != s.is_some() || alike {
            shown *= f.or(s).map_or(1.0, |c| c[3]);
            if let Some(c) = f.as_mut() {
                c[3] = 1.0;
            }
            if let Some(c) = s.as_mut() {
                c[3] = 1.0;
            }
        } else {
            for (g, c) in [(fg.as_mut(), f), (sg.as_mut(), s)] {
                if let (Some(g), Some(c)) = (g, c) {
                    for stop in &mut g.stops {
                        stop.1[3] *= c[3];
                    }
                }
            }
        }
        out.push(Shape {
            name: called,
            path: mapped.clone(),
            fill: f,
            stroke: s,
            stroke_width: if s.is_some() { width } else { 0.0 },
            opacity: shown,
            closed: shut,
            even_odd: paint.even_odd,
            may_cross,
            cap: paint.cap,
            join: paint.join,
            miter: paint.miter,
            fill_gradient: fg.filter(|_| f.is_some()),
            stroke_gradient: sg.filter(|_| s.is_some()),
        });
    };
    if !closed && fill.is_some() && stroke.is_some() {
        // SVG fills an open outline as though it were closed, and strokes only
        // what is there: a shape for each, the fill below.
        add(&mut w.out, format!("{name} Fill"), fill, None, fill_gradient, None, true);
        add(&mut w.out, name, None, stroke, None, stroke_gradient, false);
    } else {
        add(&mut w.out, name, fill, stroke, fill_gradient, stroke_gradient, closed || fill.is_some());
    }
}

/// The text of an SVG file, its byte order mark taken off (UTF-8 or UTF-16).
fn text_of(data: &[u8]) -> String {
    if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        let big = data[0] == 0xFE;
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data)).into_owned()
}

fn parse(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    Document::parse_with_options(text, options).ok().filter(|d| d.root_element().tag_name().name() == "svg")
}

fn view_box(root: Node) -> Option<[f64; 4]> {
    let mut r = Reader::new(attr(root, "viewBox")?);
    let v = [r.number()?, r.number()?, r.number()?, r.number()?];
    (v[2] > 0.0 && v[3] > 0.0).then_some(v)
}

/// The size the file asks to be shown at: its width and height, or the
/// viewBox's where it gives none (or a percentage).
pub fn size(data: &[u8]) -> Option<(f64, f64)> {
    let text = text_of(data);
    let doc = parse(&text)?;
    let root = doc.root_element();
    let view = view_box(root);
    let side = |key: &str, from: Option<f64>| {
        let said = attr(root, key).unwrap_or("").trim();
        if said.is_empty() || said.ends_with('%') {
            return from;
        }
        Some(length(said, from.unwrap_or(0.0), 0.0)).filter(|v| *v > 0.0).or(from)
    };
    let w = side("width", view.map(|v| v[2]))?;
    let h = side("height", view.map(|v| v[3]))?;
    Some((w, h))
}

/// The shapes an SVG draws, first drawn first, mapped so its viewBox (or its
/// width and height) fills `into` (left, top, width, height) as an SVG is
/// shown: centred, its proportions kept unless it says otherwise.
pub fn shapes(data: &[u8], into: [f64; 4]) -> Result<Vec<Shape>, String> {
    let text = text_of(data);
    let Some(doc) = parse(&text) else { return Err("This is not an SVG: it has no <svg> element.".into()) };
    let [left, top, width, height] = into;
    if width <= 0.0 || height <= 0.0 {
        return Err("The SVG layer has no size to fit the shapes to.".into());
    }
    let root = doc.root_element();
    let area = view_box(root).unwrap_or_else(|| {
        let w = length(attr(root, "width").unwrap_or(""), width, width);
        let h = length(attr(root, "height").unwrap_or(""), height, height);
        [0.0, 0.0, if w > 0.0 { w } else { width }, if h > 0.0 { h } else { height }]
    });
    let (mut sx, mut sy) = (width / area[2], height / area[3]);
    if !attr(root, "preserveAspectRatio").unwrap_or("").trim().starts_with("none") {
        let least = sx.min(sy);
        sx = least;
        sy = least;
    }
    let fit = Mat::new(sx, 0.0, 0.0, sy, left + (width - area[2] * sx) / 2.0 - area[0] * sx, top + (height - area[3] * sy) / 2.0 - area[1] * sy);
    let mut w = Walk {
        rules: Rules::new(),
        by_id: HashMap::new(),
        paints: HashMap::new(),
        gradients: Vec::new(),
        gradient_ids: HashMap::new(),
        view: (area[2], area[3]),
        out: Vec::new(),
        unnamed: HashMap::new(),
        texts: 0,
        pictures: 0,
        visits: 0,
    };
    let mut seen: HashSet<&str> = HashSet::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.tag_name().name() == "style" {
            let rules: String = node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
            read_rules(&rules, &mut w.rules);
        }
        if let Some(id) = attr(node, "id").filter(|id| !id.is_empty()) {
            if seen.insert(id) {
                w.by_id.insert(id, node);
            }
        }
    }
    for (&id, &node) in &w.by_id {
        if matches!(node.tag_name().name(), "linearGradient" | "radialGradient") {
            w.paints.insert(id.to_string(), gradient_colour(node, &w.by_id, 0));
            w.gradient_ids.insert(id.to_string(), w.gradients.len());
            w.gradients.push(gradient_def(node, &w.by_id, w.view));
        }
    }
    let paint = Paint { fill: Some([0.0, 0.0, 0.0, 1.0]), fill_none: false, fill_gradient: None, stroke_gradient: None, stroke: None, stroke_none: true, stroke_width: 1.0, fill_opacity: 1.0, stroke_opacity: 1.0, even_odd: false, hidden: false, current: [0.0, 0.0, 0.0, 1.0], cap: 0, join: 0, miter: 4.0 };
    walk(&mut w, root, fit, paint, 1.0, 0);
    if w.out.is_empty() {
        return Err(if w.texts > 0 || w.pictures > 0 {
            "The SVG draws only text or pictures: make text with the Text tool.".into()
        } else {
            "The SVG draws nothing that can be a shape.".into()
        });
    }
    Ok(w.out)
}

/// An outline as tiny-skia draws it.
pub fn path_of(segs: &[Seg]) -> Option<tiny_skia::Path> {
    let mut b = tiny_skia::PathBuilder::new();
    for s in segs {
        match *s {
            Seg::Move(x, y) => b.move_to(x as f32, y as f32),
            Seg::Line(x, y) => b.line_to(x as f32, y as f32),
            Seg::Cubic(a, c, p) => b.cubic_to(a.0 as f32, a.1 as f32, c.0 as f32, c.1 as f32, p.0 as f32, p.1 as f32),
            Seg::Close => b.close(),
        }
    }
    b.finish()
}

/// The largest side an SVG is drawn at.
const MOST_SIDE: f64 = 8192.0;

/// A gradient as tiny-skia paints it, its stops `opacity` as opaque.
fn gradient_shader(g: &Gradient, opacity: f64) -> Option<tiny_skia::Shader<'static>> {
    let stops: Vec<tiny_skia::GradientStop> = g
        .stops
        .iter()
        .map(|&(at, c)| tiny_skia::GradientStop::new(at as f32, tiny_skia::Color::from_rgba(c[0] as f32, c[1] as f32, c[2] as f32, (c[3] * opacity).clamp(0.0, 1.0) as f32).unwrap_or(tiny_skia::Color::BLACK)))
        .collect();
    let (start, end) = (tiny_skia::Point::from_xy(g.start.0 as f32, g.start.1 as f32), tiny_skia::Point::from_xy(g.end.0 as f32, g.end.1 as f32));
    if g.radial {
        let reach = ((g.end.0 - g.start.0).hypot(g.end.1 - g.start.1)) as f32;
        tiny_skia::RadialGradient::new(start, 0.0, start, reach, stops, tiny_skia::SpreadMode::Pad, tiny_skia::Transform::identity())
    } else {
        tiny_skia::LinearGradient::new(start, end, stops, tiny_skia::SpreadMode::Pad, tiny_skia::Transform::identity())
    }
}

/// An SVG drawn at its own size, premultiplied RGBA: (width, height, pixels).
pub fn draw(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h) = size(data).ok_or("the SVG has no size")?;
    let shrink = (MOST_SIDE / w.max(h)).min(1.0);
    let (w, h) = ((w * shrink).round().max(1.0), (h * shrink).round().max(1.0));
    let mut picture = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or("the SVG is too large")?;
    // Text and pictures only: an empty picture of its size, as far as this
    // goes.
    let found = shapes(data, [0.0, 0.0, w, h]).unwrap_or_default();
    for shape in found {
        let Some(path) = path_of(&shape.path) else { continue };
        let paint = |c: [f64; 4], g: Option<&Gradient>| {
            let mut p = tiny_skia::Paint::default();
            p.set_color(tiny_skia::Color::from_rgba(c[0] as f32, c[1] as f32, c[2] as f32, (c[3] * shape.opacity).clamp(0.0, 1.0) as f32).unwrap_or(tiny_skia::Color::BLACK));
            if let Some(shader) = g.and_then(|g| gradient_shader(g, shape.opacity)) {
                p.shader = shader;
            }
            p.anti_alias = true;
            p
        };
        if let Some(fill) = shape.fill {
            let rule = if shape.even_odd { tiny_skia::FillRule::EvenOdd } else { tiny_skia::FillRule::Winding };
            picture.fill_path(&path, &paint(fill, shape.fill_gradient.as_ref()), rule, tiny_skia::Transform::identity(), None);
        }
        if let Some(colour) = shape.stroke {
            let stroke = tiny_skia::Stroke {
                width: shape.stroke_width as f32,
                line_cap: match shape.cap {
                    1 => tiny_skia::LineCap::Round,
                    2 => tiny_skia::LineCap::Square,
                    _ => tiny_skia::LineCap::Butt,
                },
                line_join: match shape.join {
                    1 => tiny_skia::LineJoin::Round,
                    2 => tiny_skia::LineJoin::Bevel,
                    _ => tiny_skia::LineJoin::Miter,
                },
                miter_limit: shape.miter as f32,
                ..tiny_skia::Stroke::default()
            };
            picture.stroke_path(&path, &paint(colour, shape.stroke_gradient.as_ref()), &stroke, tiny_skia::Transform::identity(), None);
        }
    }
    Ok((picture.width(), picture.height(), picture.take()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWING: &str = r##"<?xml version="1.0"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 50">
  <style>/* by class */ .blue { fill: #0000ff } rect { stroke: none }</style>
  <defs>
    <linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" style="stop-color:blue"/></linearGradient>
    <circle id="dot" r="5"/>
  </defs>
  <rect id="box" x="10" y="10" width="20" height="10" fill="url(#g)"/>
  <g transform="translate(50 0)" opacity="0.5">
    <rect class="blue" width="10" height="10" rx="2"/>
    <use xlink:href="#dot" x="30" y="25" style="fill: rgb(0, 100%, 0)"/>
  </g>
  <path d="M10 40l10-5 10 5" fill="red" stroke="black" stroke-width="2"/>
  <text x="0" y="0">not drawn</text>
</svg>"##;

    #[test]
    fn shapes_read_with_their_paint_and_transforms() {
        let found = shapes(DRAWING.as_bytes(), [0.0, 0.0, 200.0, 100.0]).unwrap();
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["box", "rect 1", "dot", "path 1 Fill", "path 1"]);
        // The gradient as its stops' average.
        assert_eq!(found[0].fill, Some([0.5, 0.0, 0.5, 1.0]));
        assert!(found[0].stroke.is_none());
        assert_eq!(found[0].path[0], Seg::Move(20.0, 20.0));
        // The group's half opacity, its class fill, its translate.
        assert_eq!((found[1].fill, found[1].opacity), (Some([0.0, 0.0, 1.0, 1.0]), 0.5));
        assert_eq!(found[1].path[0], Seg::Move(100.0, 4.0));
        // Used where the use puts it: centre (80, 25) times two.
        assert_eq!(found[2].fill, Some([0.0, 1.0, 0.0, 1.0]));
        assert_eq!(found[2].path[0], Seg::Move(170.0, 50.0));
        // Open and both painted: a fill and a stroke, two shapes.
        assert!(found[3].closed && found[3].stroke.is_none() && !found[4].closed && found[4].fill.is_none());
        assert_eq!(found[4].stroke_width, 4.0);
        assert_eq!(size(DRAWING.as_bytes()), Some((100.0, 50.0)));
    }

    /// Gradients come as gradients: placed by the shape's box or in user
    /// units, through gradientTransform, taking what their href names; the
    /// average stays as the colour.
    #[test]
    fn gradients_are_read_as_gradients() {
        let found = shapes(DRAWING.as_bytes(), [0.0, 0.0, 200.0, 100.0]).unwrap();
        let g = found[0].fill_gradient.as_ref().expect("the box's gradient");
        assert!(!g.radial);
        // Across the top of its box (10, 10, 20 x 10), twice as large.
        assert_eq!((g.start, g.end), ((20.0, 20.0), (60.0, 20.0)));
        assert_eq!(g.stops, vec![(0.0, [1.0, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])]);
        assert!(found[1].fill_gradient.is_none() && found[0].stroke_gradient.is_none());

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100">
          <defs>
            <linearGradient id="base" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#fff"/><stop offset="50%" stop-color="#000" stop-opacity="0.5"/></linearGradient>
            <linearGradient id="kid" xlink:href="#base" x2="1"/>
            <radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="20" gradientTransform="translate(10 0)"><stop offset="0" stop-color="yellow"/><stop offset="1" stop-color="red"/></radialGradient>
            <linearGradient id="one"><stop offset="0" stop-color="#0f0"/></linearGradient>
          </defs>
          <rect id="a" x="0" y="0" width="40" height="20" fill="url(#kid)" opacity="0.5"/>
          <circle id="b" cx="50" cy="50" r="30" fill="url(#glow)" fill-opacity="0.5" stroke="#00f" stroke-opacity="0.25"/>
          <rect id="c" x="0" y="80" width="10" height="10" fill="url(#one)"/>
        </svg>"##;
        let found = shapes(svg, [0.0, 0.0, 100.0, 100.0]).unwrap();
        // Its stops and y2 from the one it names, its x2 its own.
        let a = found[0].fill_gradient.as_ref().expect("a");
        assert_eq!((a.start, a.end), ((0.0, 0.0), (40.0, 20.0)));
        assert_eq!(a.stops, vec![(0.0, [1.0, 1.0, 1.0, 1.0]), (0.5, [0.0, 0.0, 0.0, 0.5])]);
        // The opacity is the layer's, the colour opaque: the stops keep theirs.
        assert_eq!((found[0].opacity, found[0].fill.map(|c| c[3])), (0.5, Some(1.0)));
        // In user units, moved by its transform; a radial one reaches to End.
        let b = found[1].fill_gradient.as_ref().expect("b");
        assert!(b.radial);
        assert_eq!((b.start, b.end), ((60.0, 50.0), (80.0, 50.0)));
        // Fill and stroke at opacities of their own: the fill's in its stops.
        assert_eq!(b.stops.iter().map(|s| s.1[3]).collect::<Vec<_>>(), vec![0.5, 0.5]);
        assert_eq!(found[1].stroke.map(|c| c[3]), Some(0.25));
        // One stop is a colour.
        assert!(found[2].fill_gradient.is_none());
        assert_eq!(found[2].fill, Some([0.0, 1.0, 0.0, 1.0]));
    }

    /// An SVG shown as footage draws its gradients.
    #[test]
    fn gradients_are_drawn_in_the_picture() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="10"><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><rect width="100" height="10" fill="url(#g)"/></svg>"##;
        let (w, _, pixels) = draw(svg).unwrap();
        let red = |x: usize| pixels[(5 * w as usize + x) * 4];
        assert!(red(2) < 15 && red(97) > 240 && (i32::from(red(50)) - 128).abs() < 12, "{} {} {}", red(2), red(50), red(97));
    }

    #[test]
    fn path_commands_and_arcs() {
        let (p, closed) = path_data("M0 0 h10 v10 H0z");
        assert!(closed);
        assert_eq!(p, vec![Seg::Move(0.0, 0.0), Seg::Line(10.0, 0.0), Seg::Line(10.0, 10.0), Seg::Line(0.0, 10.0), Seg::Close]);
        let (p, closed) = path_data("M0 0 A10 10 0 0 1 10 10");
        assert!(!closed);
        let Some(Seg::Cubic(_, _, end)) = p.last() else { panic!("{p:?}") };
        assert_eq!(*end, (10.0, 10.0));
        let (p, _) = path_data("m1.5.5 10-5");
        assert_eq!(p, vec![Seg::Move(1.5, 0.5), Seg::Line(11.5, -4.5)]);
    }

    #[test]
    fn drawn_as_a_picture_and_refused_when_not_svg() {
        let (w, h, pixels) = draw(br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="#f00"/></svg>"##).unwrap();
        assert_eq!((w, h), (20, 10));
        let at = |x: usize, y: usize| &pixels[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
        assert_eq!(at(5, 5), [255, 0, 0, 255]);
        assert_eq!(at(15, 5), [0, 0, 0, 0]);
        assert!(shapes(b"<html></html>", [0.0, 0.0, 1.0, 1.0]).is_err());
    }
}
