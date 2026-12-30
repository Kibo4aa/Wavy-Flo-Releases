//! Letters dressed (engine.cpp's letterPaintFor): a background behind each
//! letter, word or line, and other layers' pictures laid into those
//! backgrounds or into the letters. Kept in the layer's "Letters" settings,
//! the Character panel's Background & Texture; its numbers may be animated
//! by curves "Letters/<key>".

use std::collections::HashMap;
use std::sync::Arc;

use tiny_skia::{FillRule, FilterQuality, Paint, Path, PathBuilder, Pattern, Pixmap, Shader, SpreadMode, Transform as Sk};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Color as QColor, Json, Layer, Object, Wtf8};

use crate::raster::Rect;
use crate::text::{Glyph, TextDoc};
use crate::{Placed, Still};

/// The "Letters" settings of a text layer.
pub fn settings(l: &Layer) -> Option<&Object> {
    (l.kind == "text").then(|| l.surface_effects.get("Letters").and_then(Json::as_object)).flatten()
}

/// Every layer a texture setting names: the one chosen and, when the choice
/// is animated, every one its keys move between ("<key>List").
fn texture_ids(o: &Object, key: &str) -> Vec<Wtf8> {
    let chosen = o.text(key);
    let listed = o.get(&format!("{key}List")).and_then(Json::as_array).unwrap_or(&[]);
    std::iter::once(chosen).chain(listed.iter().map(Json::to_text)).filter(|id| !id.is_empty()).collect()
}

/// Whether another layer's picture is laid into the letters or behind them.
pub fn uses_texture(l: &Layer) -> bool {
    settings(l).is_some_and(|o| !texture_ids(o, "letterTexture").is_empty() || (o.bool_or("background", false) && !texture_ids(o, "backgroundTexture").is_empty()))
}

/// The curve animating `key`, if one does.
fn curve(l: &Layer, key: &str) -> Option<usize> {
    l.find_extra(&Wtf8::from(format!("Letters/{key}").as_str()))
}

/// A number at layer frame `t`: its curve's when it is animated.
fn number(l: &Layer, o: &Object, frames: &Frames, li: usize, key: &str, fallback: f64, t: f64) -> f64 {
    match curve(l, key) {
        Some(at) => frames.value(li, at as i32, t),
        None => o.double_or(key, fallback),
    }
}

/// The largest a number is anywhere on its curve, for a box that must hold
/// every frame of it.
fn number_most(l: &Layer, o: &Object, key: &str, fallback: f64) -> f64 {
    let Some(p) = curve(l, key).and_then(|at| l.at(at)) else { return o.double_or(key, fallback) };
    let most = p.keys.keys().iter().fold(p.base, |most, k| most.max(k.value));
    if p.has_expression() {
        most.max(500.0)
    } else {
        most
    }
}

/// A setting kept as a whole number (QJsonValue::toInt): 0 for another.
fn whole(o: &Object, key: &str) -> i32 {
    let v = o.double_or(key, 0.0);
    if v.fract() == 0.0 {
        v as i32
    } else {
        0
    }
}

/// How far the backgrounds reach beyond the letters' own box
/// (letterBackgroundReach); `text` is the text's own size.
pub fn reach(l: &Layer, text: (f64, f64)) -> f64 {
    let Some(o) = settings(l) else { return 0.0 };
    if !o.bool_or("background", false) {
        return 0.0;
    }
    let padding = number_most(l, o, "padding", 10.0).clamp(0.0, 500.0);
    // Letters made the same size, or round, reach past a narrow letter's own box.
    let wider = if number_most(l, o, "shape", 0.0) > 0.0 { l.font_size * 0.7 } else { 0.0 };
    // A texture's picture in every box, laid larger than the box: half the
    // growth of the largest box it can be in.
    let mut larger = 0.0;
    let most = number_most(l, o, "textureScale", 100.0).clamp(1.0, 2000.0) / 100.0;
    if o.bool_or("textureEach", false) && most > 1.0 {
        let letter = l.font_size * 1.6 + 2.0 * padding;
        let b = if whole(o, "per") == 0 { letter } else { text.0.max(text.1).max(letter) + 2.0 * padding };
        larger = (most - 1.0) / 2.0 * b;
    }
    padding + wider + larger + 2.0
}

/// What fills a background, or the letters.
pub enum Fill {
    Colour(QColor),
    /// A picture laid by `at` (its pixels to the text's space), repeated.
    Picture { picture: Arc<Still>, at: Sk },
}

impl Fill {
    /// The paint at `opacity`, for a path in the text's space.
    pub fn paint(&self, opacity: f64) -> Paint<'_> {
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.shader = match self {
            Fill::Colour(c) => Shader::SolidColor(crate::colour(*c, opacity)),
            Fill::Picture { picture, at } => Pattern::new((**picture).as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, opacity.clamp(0.0, 1.0) as f32, *at),
        };
        paint
    }
}

/// A text's letters dressed at one frame.
pub struct Dress {
    /// One a letter, word or line, in the text's space, in drawing order.
    pub backgrounds: Vec<Path>,
    /// For each background, the letter whose animation carries it.
    pub carriers: Vec<usize>,
    fill: Fill,
    pub opacity: f64,
    /// textureEach: the texture's picture in every background (or two,
    /// crossfading between keys, a missing one the background's colour).
    pictures: Vec<(Option<Arc<Still>>, f64)>,
    picture_scale: f64,
    /// The letters' texture; None: each letter keeps its own colour.
    pub letters: Option<Fill>,
}

impl Dress {
    /// Where background `b` draws, in the text's space: its box, or the
    /// picture laid into it.
    pub fn bounds(&self, b: usize) -> Rect {
        let r = self.backgrounds[b].bounds();
        let r = Rect::new(f64::from(r.left()), f64::from(r.top()), f64::from(r.width()), f64::from(r.height()));
        if self.pictures.is_empty() {
            return r;
        }
        let (cx, cy) = r.center();
        let (w, h) = (r.w * self.picture_scale, r.h * self.picture_scale);
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// Background `b` through `place` at `opacity`; the box it drew in, in
    /// the picture's pixels.
    pub fn draw(&self, onto: &mut Pixmap, b: usize, place: &Placed, opacity: f64) -> Option<[u32; 4]> {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return Some([0; 4]);
        }
        let path = &self.backgrounds[b];
        let fill = |onto: &mut Pixmap, paint: &Paint| {
            if let Some((p, transform)) = crate::text::through(path, place) {
                onto.fill_path(&p, paint, FillRule::Winding, transform, None);
            }
        };
        if self.pictures.is_empty() {
            fill(onto, &self.fill.paint(opacity));
        } else {
            let at = self.bounds(b);
            for (picture, weight) in &self.pictures {
                match picture {
                    None => fill(onto, &self.fill.paint(opacity * weight)),
                    Some(picture) => draw_picture(onto, picture, at, place, opacity * weight),
                }
            }
        }
        device_box(self.bounds(b), place, onto.width(), onto.height())
    }
}

/// `picture` stretched over `at` of the text's space.
fn draw_picture(onto: &mut Pixmap, picture: &Pixmap, at: Rect, place: &Placed, opacity: f64) {
    if at.is_empty() {
        return;
    }
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    let lay = Transform::affine(at.w / w, 0.0, 0.0, at.h / h, at.x, at.y);
    let v = place.view;
    let view = Transform::affine(f64::from(v.sx), f64::from(v.ky), f64::from(v.kx), f64::from(v.sy), f64::from(v.tx), f64::from(v.ty));
    let all = lay.then(place.world).then(&view);
    if all.is_affine() {
        crate::draw_smooth(onto, picture, crate::affine(&all), opacity as f32);
        return;
    }
    // Seen in 3D: read point by point through the projection, faded first.
    let mut faded = picture.clone();
    if opacity < 1.0 {
        for channel in faded.data_mut() {
            *channel = (f64::from(*channel) * opacity).round() as u8;
        }
    }
    crate::raster::draw_projected(onto, &faded, &all);
}

/// The box `r` of the text's space lands in, in the picture's pixels, a pixel
/// round it.
fn device_box(r: Rect, place: &Placed, width: u32, height: u32) -> Option<[u32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (cx, cy) in [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())] {
        let (wx, wy) = place.world.map(cx, cy);
        let mut p = [tiny_skia::Point::from_xy(wx as f32, wy as f32)];
        place.view.map_points(&mut p);
        x0 = x0.min(f64::from(p[0].x));
        y0 = y0.min(f64::from(p[0].y));
        x1 = x1.max(f64::from(p[0].x));
        y1 = y1.max(f64::from(p[0].y));
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let (w, h) = (f64::from(width), f64::from(height));
    Some([
        (x0 - 1.0).floor().clamp(0.0, w) as u32,
        (y0 - 1.0).floor().clamp(0.0, h) as u32,
        (x1 + 1.0).ceil().clamp(0.0, w) as u32,
        (y1 + 1.0).ceil().clamp(0.0, h) as u32,
    ])
}

/// A rounded rectangle as QPainterPath::addRoundedRect makes it.
fn rounded(r: Rect, rx: f64, ry: f64) -> Option<Path> {
    let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
    let mut pb = PathBuilder::new();
    if !(rx > 0.0 && ry > 0.0) {
        pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    let (rx, ry) = (rx as f32, ry as f32);
    // How far a quarter's control points stand from its ends.
    let (kx, ky) = (rx * 0.552_284_8, ry * 0.552_284_8);
    let (right, bottom) = (x + w, y + h);
    pb.move_to(x + rx, y);
    pb.line_to(right - rx, y);
    pb.cubic_to(right - rx + kx, y, right, y + ry - ky, right, y + ry);
    pb.line_to(right, bottom - ry);
    pb.cubic_to(right, bottom - ry + ky, right - rx + kx, bottom, right - rx, bottom);
    pb.line_to(x + rx, bottom);
    pb.cubic_to(x + rx - kx, bottom, x, bottom - ry + ky, x, bottom - ry);
    pb.line_to(x, y + ry);
    pb.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
    pb.close();
    pb.finish()
}

/// A background for each letter, word or line (`per` 0, 1, 2), its carrier
/// the first of its letters: every one on its line's top and bottom.
fn cells(glyphs: &[Glyph], lines: &[(f64, f64)], per: i32) -> (Vec<Rect>, Vec<usize>) {
    let mut cells: Vec<Rect> = Vec::new();
    let mut carriers = Vec::new();
    let mut cell_of: HashMap<usize, usize> = HashMap::new();
    for (i, g) in glyphs.iter().enumerate() {
        let ink = g.bounds;
        if ink.is_empty() {
            continue;
        }
        // The line nearest the letter's middle, the first that holds it.
        let (mut line, mut nearest) = ((ink.y, ink.h), f64::MAX);
        for &(top, height) in lines {
            let y = g.center.1;
            let off = if y < top { top - y } else if y > top + height { y - top - height } else { 0.0 };
            if off < nearest {
                nearest = off;
                line = (top, height);
            }
        }
        let cell = Rect::new(ink.x, line.0, ink.w, line.1);
        let group = match per {
            1 => Some(g.word),
            2 => Some(g.line),
            _ => None,
        };
        if let Some(group) = group {
            if let Some(&k) = cell_of.get(&group) {
                cells[k] = cells[k].united(&cell);
                continue;
            }
            cell_of.insert(group, cells.len());
        }
        cells.push(cell);
        carriers.push(i);
    }
    (cells, carriers)
}

/// The cells made into the shapes asked: padded, rounded by `round` (0 to 1),
/// and as `shape` says -- 0 each as wide as its letters, 1 all as wide as the
/// widest, 2 circles, between them changing over.
fn shapes(cells: &[Rect], carriers: &[usize], padding: f64, round: f64, shape: f64) -> (Vec<Path>, Vec<usize>) {
    let widest = cells.iter().fold(0.0, |most: f64, c| most.max(c.w));
    let tallest = cells.iter().fold(0.0, |most: f64, c| most.max(c.h));
    let (pad_x, pad_y) = (padding, padding * 0.6);
    let (to_tile, to_circle) = (shape.min(1.0), (shape - 1.0).max(0.0));
    let mut paths = Vec::with_capacity(cells.len());
    let mut kept = Vec::with_capacity(cells.len());
    for (cell, &carrier) in cells.iter().zip(carriers) {
        let w = cell.w + (widest - cell.w) * to_tile + 2.0 * pad_x;
        let h = cell.h + 2.0 * pad_y;
        let d = (widest + 2.0 * pad_x).max(tallest + 2.0 * pad_y);
        let (bw, bh) = (w + (d - w) * to_circle, h + (d - h) * to_circle);
        let r0 = round * w.min(h) / 2.0;
        let r = r0 + (d / 2.0 - r0) * to_circle;
        let (mx, my) = (cell.center().0, cell.y + cell.h / 2.0);
        if let Some(path) = rounded(Rect::new(mx - bw / 2.0, my - bh / 2.0, bw, bh), r.min(bw / 2.0), r.min(bh / 2.0)) {
            paths.push(path);
            kept.push(carrier);
        }
    }
    (paths, kept)
}

/// A picture laid over `area` so that it covers it, centred, at `scale`.
fn covering(picture: Arc<Still>, area: Rect, scale: f64) -> Option<Fill> {
    let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
    if area.is_empty() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let k = (area.w / w).max(area.h / h) * scale;
    let (cx, cy) = area.center();
    let at = Sk::from_translate(-(w / 2.0) as f32, -(h / 2.0) as f32).post_scale(k as f32, k as f32).post_translate(cx as f32, cy as f32);
    Some(Fill::Picture { picture, at })
}

/// `a` with `b` laid over it at `f`, as one picture of `area`; `plain` stands
/// for a missing side.
fn mixed(a: Option<Fill>, b: Option<Fill>, f: f64, plain: QColor, area: Rect) -> Option<Fill> {
    if a.is_none() && b.is_none() {
        return None;
    }
    let longest = area.w.max(area.h);
    let k = if longest > 1024.0 { 1024.0 / longest } else { 1.0 };
    let mut picture = Pixmap::new((area.w * k).ceil().max(1.0) as u32, (area.h * k).ceil().max(1.0) as u32)?;
    let into = Sk::from_translate(-area.x as f32, -area.y as f32).post_scale(k as f32, k as f32);
    let rect = tiny_skia::Rect::from_xywh(area.x as f32, area.y as f32, area.w as f32, area.h as f32)?;
    let plain = Fill::Colour(plain);
    for (side, opacity) in [(&a, 1.0), (&b, f)] {
        picture.fill_rect(rect, &side.as_ref().unwrap_or(&plain).paint(opacity), into, None);
    }
    let at = Sk::from_scale(1.0 / k as f32, 1.0 / k as f32).post_translate(area.x as f32, area.y as f32);
    Some(Fill::Picture { picture: Arc::new(picture.into()), at })
}

/// The dressing of `doc`'s letters at layer frame `t`; None when the layer
/// asks for none. `picture` draws another layer alone, by its id.
pub fn dress(l: &Layer, doc: &TextDoc, frames: &Frames, li: usize, t: f64, picture: &mut dyn FnMut(&Wtf8) -> Option<Arc<Still>>) -> Option<Dress> {
    let o = settings(l)?;
    let background = o.bool_or("background", false);
    let textured = !texture_ids(o, "letterTexture").is_empty();
    if (!background && !textured) || doc.glyphs.is_empty() {
        return None;
    }
    let mut other = |id: &Wtf8| if id.is_empty() || *id == l.id { None } else { picture(id) };
    let scale = number(l, o, frames, li, "textureScale", 100.0, t).clamp(1.0, 2000.0) / 100.0;
    // The texture a setting gives at this frame: the layer chosen, or -- when
    // the choice is animated -- the one its curve is at, crossfading into the
    // next between keys. None: no texture either side.
    let texture = |other: &mut dyn FnMut(&Wtf8) -> Option<Arc<Still>>, key: &str, area: Rect, plain: QColor| -> Option<Fill> {
        let Some(at) = curve(l, key) else { return other(&o.text(key)).and_then(|p| covering(p, area, scale)) };
        let list = o.get(&format!("{key}List")).and_then(Json::as_array).filter(|a| !a.is_empty())?;
        let v = frames.value(li, at as i32, t).clamp(0.0, (list.len() - 1) as f64);
        let i = (v.floor().max(0.0) as usize).min(list.len() - 1);
        let f = v - i as f64;
        let a = other(&list[i].to_text()).and_then(|p| covering(p, area, scale));
        if f < 1e-4 || i + 1 >= list.len() {
            return a;
        }
        let b = other(&list[i + 1].to_text()).and_then(|p| covering(p, area, scale));
        mixed(a, b, f, plain, area)
    };

    let mut dress = Dress { backgrounds: Vec::new(), carriers: Vec::new(), fill: Fill::Colour(l.color), opacity: 1.0, pictures: Vec::new(), picture_scale: 1.0, letters: None };
    if background {
        let per = whole(o, "per").clamp(0, 2);
        let (boxes, carriers) = cells(&doc.glyphs, &doc.lines, per);
        let padding = number(l, o, frames, li, "padding", 10.0, t).clamp(0.0, 500.0);
        let round = number(l, o, frames, li, "round", 30.0, t).clamp(0.0, 100.0) / 100.0;
        // The shape as a number, so a key can move between shapes.
        let shape = number(l, o, frames, li, "shape", 0.0, t).clamp(0.0, 2.0);
        (dress.backgrounds, dress.carriers) = shapes(&boxes, &carriers, padding, round, shape);
        let area = (0..dress.backgrounds.len()).map(|b| dress.bounds(b)).reduce(|a, b| a.united(&b)).unwrap_or(Rect::NULL);
        // The colour, from its three curves when it is animated.
        let colour = if curve(l, "colorR").is_some() {
            let c = |key: &str| number(l, o, frames, li, key, 0.0, t).clamp(0.0, 255.0).round() as u8;
            QColor::rgba8(c("colorR"), c("colorG"), c("colorB"), 255)
        } else {
            let text = o.text("color").to_str().into_owned();
            QColor::from_str(if text.is_empty() { "#1d1d27" } else { &text })
        };
        dress.fill = Fill::Colour(colour);
        if o.bool_or("textureEach", false) {
            // Every background its own copy of the texture's picture.
            match curve(l, "backgroundTexture") {
                None => {
                    if let Some(one) = other(&o.text("backgroundTexture")) {
                        dress.pictures.push((Some(one), 1.0));
                    }
                }
                Some(at) => {
                    if let Some(list) = o.get("backgroundTextureList").and_then(Json::as_array).filter(|a| !a.is_empty()) {
                        let v = frames.value(li, at as i32, t).clamp(0.0, (list.len() - 1) as f64);
                        let i = (v.floor().max(0.0) as usize).min(list.len() - 1);
                        let f = v - i as f64;
                        dress.pictures.push((other(&list[i].to_text()), 1.0 - f));
                        if f > 1e-4 && i + 1 < list.len() {
                            dress.pictures.push((other(&list[i + 1].to_text()), f));
                        }
                        if dress.pictures.iter().all(|(p, _)| p.is_none()) {
                            dress.pictures.clear();
                        }
                    }
                }
            }
            dress.picture_scale = scale;
        } else if let Some(fill) = texture(&mut other, "backgroundTexture", area, colour) {
            dress.fill = fill;
        }
        dress.opacity = number(l, o, frames, li, "opacity", 100.0, t).clamp(0.0, 100.0) / 100.0;
    }
    if textured {
        let ink = doc.ink.unwrap_or(Rect::NULL);
        dress.letters = texture(&mut other, "letterTexture", ink, l.color);
    }
    Some(dress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Renderer;
    use wavy_core::project::{slot, Scene};

    fn object(members: &[(&str, Json)]) -> Object {
        let mut o = Object::new();
        for (k, v) in members {
            o.insert(k, v.clone());
        }
        o
    }

    fn text(value: &str) -> Json {
        Json::String(Wtf8::from(value))
    }

    /// White letters in the middle of 640x360, dressed as `letters` says, over
    /// a hidden green fill the textures can name.
    fn scene(letters: &[(&str, Json)]) -> Scene {
        let mut words = Layer::new();
        words.kind = "text".into();
        words.text = "HI HO".into();
        words.font_size = 72.0;
        words.duration = 10.0;
        words.color = QColor::from_str("#ffffff");
        words.p[slot::POSITION_X].base = 320.0;
        words.p[slot::POSITION_Y].base = 180.0;
        words.surface_effects.insert("Letters", Json::Object(object(letters)));
        let mut green = Layer::new();
        green.kind = "fill".into();
        green.id = "green".into();
        green.color = QColor::from_str("#00ff00");
        green.duration = 10.0;
        green.visible = false;
        Scene { width: 640, height: 360, fps: 30, frames: 10, layers: vec![Arc::new(words), Arc::new(green)], ..Scene::default() }
    }

    /// How many pixels are mostly one colour.
    fn count(picture: &Pixmap, rgb: [bool; 3]) -> usize {
        picture
            .pixels()
            .iter()
            .filter(|p| {
                let got = [p.red(), p.green(), p.blue()];
                p.alpha() > 200 && got.iter().zip(rgb).all(|(&c, on)| if on { c > 200 } else { c < 60 })
            })
            .count()
    }

    #[test]
    fn backgrounds_and_textures_are_drawn() {
        let mut r = Renderer::new();
        let mut draw = |letters: &[(&str, Json)]| r.render(&scene(letters), 0.0, 640, 360);
        let (white, red, green) = ([true, true, true], [true, false, false], [false, true, false]);
        let plain = draw(&[]);
        if count(&plain, white) == 0 {
            return; // no face to draw letters with here
        }
        assert_eq!((count(&plain, red), count(&plain, green)), (0, 0));
        let on = ("background", Json::Bool(true));
        let colour = ("color", text("#ff0000"));
        let each = draw(&[on.clone(), colour.clone()]);
        assert!(count(&each, red) > 500, "a box behind each letter");
        assert!(count(&each, white) > 0, "the letters over their boxes");
        // A word's box covers the gaps between its letters too (unpadded, so
        // the letters' boxes leave them).
        let bare = ("padding", Json::Double(0.0));
        let letters_apart = draw(&[on.clone(), colour.clone(), bare.clone()]);
        let words = draw(&[on.clone(), colour.clone(), bare, ("per", Json::Double(1.0))]);
        assert!(count(&words, red) > count(&letters_apart, red));
        // Faded to nothing, the boxes are gone.
        let faded = draw(&[on.clone(), colour.clone(), ("opacity", Json::Double(0.0))]);
        assert_eq!(count(&faded, red), 0);
        // Another layer's picture in the boxes, across them or in each.
        for each in [false, true] {
            let textured = draw(&[on.clone(), colour.clone(), ("backgroundTexture", text("green")), ("textureEach", Json::Bool(each))]);
            assert!(count(&textured, green) > 500, "textured boxes, each {each}");
            assert_eq!(count(&textured, red), 0, "the texture in place of the colour, each {each}");
        }
        // And in the letters themselves.
        let letters = draw(&[("letterTexture", text("green"))]);
        assert!(count(&letters, green) > 100);
        assert_eq!(count(&letters, white), 0, "the letters wear the picture");
    }
}
