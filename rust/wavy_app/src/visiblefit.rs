//! Layer > Fit to Visible Pixels (visible_fit.cpp): a picture or a group
//! cut down to what it shows, so it is grabbed, turned and worked on (an
//! effect, Sway's pins) by its own pixels and not by the clear space round
//! them -- with nothing moving in the Main.
//!
//! A picture (an image layer) is cut to its visible pixels and two clear
//! ones round them, its masks and Sway's pins going with it. A group gets a
//! box of its own, the pixels its layers show over its length, and from then
//! on its own transform applies to it, about the middle of that box
//! (group_fitted); a group not fitted stays as big as the Main.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Color, Json, Layer, Object, Picture, Property, Scene, Wtf8};
use wavy_render::raster::Rect;
use wavy_render::Renderer;

use crate::app::State;

/// Where a picture is not clear: left, top, right, bottom, all inclusive.
fn visible_pixels(p: &Pixmap) -> Option<(i64, i64, i64, i64)> {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let data = p.data();
    let (mut left, mut top, mut right, mut bottom) = (w as i64, h as i64, -1i64, -1i64);
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        let Some(first) = (0..w).find(|&x| row[x * 4 + 3] != 0) else { continue };
        let last = (0..w).rev().find(|&x| row[x * 4 + 3] != 0).unwrap_or(first);
        left = left.min(first as i64);
        right = right.max(last as i64);
        if top == h as i64 {
            top = y as i64;
        }
        bottom = y as i64;
    }
    (right >= left).then_some((left, top, right, bottom))
}

/// canFitToVisiblePixels: a picture, or a group that is not 3D.
pub fn can_fit(l: &Layer) -> bool {
    (l.kind == "image" && (!matches!(l.picture, Picture::None) || !l.path.is_empty())) || (l.kind == "group" && !l.three_d)
}

/// A property animated: keyed or driven by an expression.
fn animated(p: &Property) -> bool {
    !p.keys.keys().is_empty() || p.has_expression()
}

/// fitImageToVisiblePixels: the picture (`pixels`, premultiplied) cut to
/// what shows, left where it was. False when there was nothing to cut.
fn fit_image(l: &mut Layer, pixels: &Pixmap) -> bool {
    let Some((x0, y0, x1, y1)) = visible_pixels(pixels) else { return false };
    let (w, h) = (i64::from(pixels.width()), i64::from(pixels.height()));
    // Two clear pixels kept round it where there are: drawn turned or
    // scaled, its edges blend into what was beside them before.
    let (kx0, ky0, kx1, ky1) = ((x0 - 2).max(0), (y0 - 2).max(0), (x1 + 2).min(w - 1), (y1 + 2).min(h - 1));
    if kx0 == 0 && ky0 == 0 && kx1 == w - 1 && ky1 == h - 1 {
        return false;
    }
    let (kw, kh) = (kx1 - kx0 + 1, ky1 - ky0 + 1);
    // How far the picture's middle moves, in its own coordinates.
    let shift = (kx0 as f64 + kw as f64 / 2.0 - w as f64 / 2.0, ky0 as f64 + kh as f64 / 2.0 - h as f64 / 2.0);
    let mut rgba = Vec::with_capacity((kw * kh * 4) as usize);
    for y in ky0..=ky1 {
        for x in kx0..=kx1 {
            let c = pixels.pixel(x as u32, y as u32).map(|c| c.demultiply()).unwrap_or_else(|| tiny_skia::ColorU8::from_rgba(0, 0, 0, 0));
            rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
        }
    }
    let Some(url) = crate::import::png_data_url(&rgba, kw as u32, kh as u32) else { return false };
    // Sway's pins are kept as fractions of the picture: worked out again.
    let pins = l.surface_effects.get("Sway").and_then(Json::as_object).and_then(|o| match o.get("pins") {
        Some(Json::String(t)) => wavy_core::sway::pins::decode(&wavy_render::base64(t.as_bytes())),
        _ => None,
    });
    if let Some(mut pins) = pins.filter(|p| !p.is_empty()) {
        for pin in &mut pins {
            pin.x = ((f64::from(pin.x) * w as f64 - kx0 as f64) / kw as f64) as f32;
            pin.y = ((f64::from(pin.y) * h as f64 - ky0 as f64) / kh as f64) as f32;
        }
        let mut sway = l.surface_effects.get("Sway").and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
        sway.insert("pins", Json::String(Wtf8::from(crate::import::base64_encode(&wavy_core::sway::pins::encode(&pins)).as_str())));
        l.surface_effects.insert("Sway", Json::Object(sway));
    }
    l.picture = Picture::Data(url);
    if wavy_render::raster::has_main_transform(l) {
        // The main transform takes the picture first: its anchor goes with
        // it, and what comes after -- masks too -- sees the same picture.
        l.main_anchor_x -= shift.0;
        l.main_anchor_y -= shift.1;
        return true;
    }
    // Masks are drawn in the picture's own coordinates.
    for mask in &mut l.masks {
        let Json::Object(m) = mask else { continue };
        if let Some(Json::Array(points)) = m.get_mut("points") {
            for node in points.iter_mut() {
                let Json::Object(n) = node else { continue };
                if let Some(Json::Array(p)) = n.get_mut("p") {
                    let (x, y) = (p.first().map_or(0.0, |v| v.to_double(0.0)), p.get(1).map_or(0.0, |v| v.to_double(0.0)));
                    *p = vec![Json::Double(x - shift.0), Json::Double(y - shift.1)];
                }
            }
        }
    }
    let moving = [slot::POSITION_X, slot::POSITION_Y, slot::SCALE_X, slot::SCALE_Y, slot::ROTATION, slot::ANCHOR_X, slot::ANCHOR_Y];
    let still = !l.three_d && l.additional_transforms.is_empty() && !moving.iter().any(|&k| animated(&l.p[k]));
    if still {
        // Nothing of it moves: the middle of what shows becomes the layer's
        // middle, as for a picture just brought in, and Position follows it.
        let (sx, sy) = (l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base);
        let (vx, vy) = ((shift.0 - l.p[slot::ANCHOR_X].base) * sx, (shift.1 - l.p[slot::ANCHOR_Y].base) * sy);
        let (sin, cos) = l.p[slot::ROTATION].base.to_radians().sin_cos();
        l.p[slot::POSITION_X].base += vx * cos - vy * sin;
        l.p[slot::POSITION_Y].base += vx * sin + vy * cos;
        l.p[slot::ANCHOR_X].base = 0.0;
        l.p[slot::ANCHOR_Y].base = 0.0;
    } else {
        // Moving: the anchor goes with the picture instead, every key with it.
        for (k, by) in [(slot::ANCHOR_X, shift.0), (slot::ANCHOR_Y, shift.1)] {
            l.p[k].base -= by;
            l.p[k].keys.edit(|list| {
                for key in list.keys_mut() {
                    key.value -= by;
                }
            });
        }
    }
    true
}

/// The group at `index` and every group inside it, by id.
fn group_and_inner(s: &Scene, index: usize) -> HashSet<Wtf8> {
    let mut inside: HashSet<Wtf8> = HashSet::from([s.layers[index].id.clone()]);
    loop {
        let more: Vec<Wtf8> = s.layers.iter().filter(|l| l.kind == "group" && inside.contains(&l.group_id) && !inside.contains(&l.id)).map(|l| l.id.clone()).collect();
        if more.is_empty() {
            return inside;
        }
        inside.extend(more);
    }
}

/// groupVisibleBox: the pixels the layers of the group at `index` show over
/// its length, in the Main's coordinates; None when they show none.
fn group_visible_box(s: &Scene, index: usize, renderer: &mut Renderer) -> Option<Rect> {
    let group = &s.layers[index];
    if group.kind != "group" {
        return None;
    }
    let inside = group_and_inner(s, index);
    // The group alone, as its layers show: nothing else drawn, and its own
    // effects, fit and matte left out -- what its layers cover is what is asked.
    let mut only = s.clone();
    only.exposure = 0.0;
    only.motion_blur = false;
    only.background = Color::rgba8(0, 0, 0, 0);
    // The group is measured whoever is isolated in the Main.
    for l in only.layers.iter_mut().filter(|l| l.isolated) {
        Arc::make_mut(l).isolated = false;
    }
    for i in 0..only.layers.len() {
        let kind = only.layers[i].kind.clone();
        if kind == "camera" || kind == "light" {
            continue; // they still see and light
        }
        if i == index {
            let l = Arc::make_mut(&mut only.layers[i]);
            // Drawn as a group of the Main itself, whatever group it is in.
            l.group_id = Wtf8::new();
            l.visible = true;
            l.group_fitted = false;
            l.group_box = [0.0; 4];
            l.applied_effects = Object::new();
            l.blur = 0.0;
            l.glow = 0.0;
            l.shadow = 0.0;
            l.repeater_enabled = false;
            l.track_matte_id = Wtf8::new();
            l.p[slot::OPACITY] = Property::with_base(1.0);
        } else if !inside.contains(&only.layers[i].group_id) && only.layers[i].visible {
            Arc::make_mut(&mut only.layers[i]).visible = false;
        }
    }
    // Over its length: a few moments from its first frame to its last.
    let samples = (group.duration.ceil() as i64).clamp(1, 12);
    let (mut seen, mut reach): (Option<(i64, i64, i64, i64)>, Option<Rect>) = (None, None);
    let (w, h) = (s.width.max(1) as u32, s.height.max(1) as u32);
    for k in 0..samples {
        let frame = group.start + if samples == 1 { 0.0 } else { (group.duration - 1.0) * k as f64 / (samples - 1) as f64 };
        only.frame = frame;
        if let Some(v) = visible_pixels(&renderer.render(&only, frame, w, h)) {
            seen = Some(match seen {
                Some(a) => (a.0.min(v.0), a.1.min(v.1), a.2.max(v.2), a.3.max(v.3)),
                None => v,
            });
        }
        // Where its layers' own boxes lie.
        let frames = Frames::new(&only);
        for (li, l) in only.layers.iter().enumerate() {
            if inside.contains(&l.group_id) && l.kind != "group" && l.visible && l.kind != "camera" && l.kind != "light" {
                let b = wavy_render::raster::map_rect(&frames.world_transform(li, frame), renderer.content_bounds(&only, li, frame));
                reach = Some(reach.map_or(b, |r| r.united(&b)));
            }
        }
    }
    let (left, top, right, bottom) = seen?;
    let (mut x0, mut y0, mut x1, mut y1) = (left as f64, top as f64, (right + 1) as f64, (bottom + 1) as f64);
    // Where it meets the Main's edges, out to its layers' own boxes: what
    // lies beyond the Main is not cut off.
    if let Some(r) = reach.filter(|r| !r.is_empty()) {
        if left <= 0 {
            x0 = x0.min(r.x.floor());
        }
        if top <= 0 {
            y0 = y0.min(r.y.floor());
        }
        if right >= i64::from(s.width) - 1 {
            x1 = x1.max(r.right().ceil());
        }
        if bottom >= i64::from(s.height) - 1 {
            y1 = y1.max(r.bottom().ceil());
        }
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// fitGroupToVisiblePixels: the group's transform put where it moves
/// nothing, about the middle of its box. False when it shows nothing, or
/// is 3D. A template's instances not fitted yet are fitted with it, each
/// where it moves nothing either.
pub(crate) fn fit_group(s: &mut Scene, index: usize, renderer: &mut Renderer) -> bool {
    if s.layers[index].kind != "group" || s.layers[index].three_d {
        return false;
    }
    let Some(b) = group_visible_box(s, index, renderer).filter(|b| !b.is_empty()) else { return false };
    settle_fitted(s, index, b);
    let id = s.layers[index].id.clone();
    for i in wavy_core::essential::instances_of(s, &id) {
        if !s.layers[i].group_fitted && !s.layers[i].three_d {
            settle_fitted(s, i, b);
        }
    }
    true
}

/// A group's transform about the middle of its box `b`, moving nothing.
fn settle_fitted(s: &mut Scene, index: usize, b: Rect) {
    // Carried by a parent, from where it is now: the parent moves it from here on.
    let mut bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let parent = s.layers[index].parent_id.clone();
    if !parent.is_empty() {
        if let Some(pi) = s.layers.iter().position(|p| p.id == parent) {
            if let Some(back) = wavy_core::edit::inverse_affine(&Frames::new(s).world_transform(pi, s.frame)) {
                bind = [back.m11(), back.m12(), back.m21(), back.m22(), back.dx(), back.dy()];
            }
        }
    }
    let g = Arc::make_mut(&mut s.layers[index]);
    let (cx, cy) = b.center();
    for (k, v) in [
        (slot::POSITION_X, cx),
        (slot::POSITION_Y, cy),
        (slot::ANCHOR_X, cx),
        (slot::ANCHOR_Y, cy),
        (slot::SCALE_X, 1.0),
        (slot::SCALE_Y, 1.0),
        (slot::ROTATION, 0.0),
    ] {
        g.p[k] = Property::with_base(v);
    }
    g.main_x = 0.0;
    g.main_y = 0.0;
    g.main_anchor_x = 0.0;
    g.main_anchor_y = 0.0;
    g.main_scale_x = 1.0;
    g.main_scale_y = 1.0;
    g.main_rotation = 0.0;
    g.additional_transforms.clear();
    g.parent_bind = bind;
    g.group_fitted = true;
    g.group_box = [b.x, b.y, b.w, b.h];
}

impl State {
    /// Layer > Fit to Visible Pixels (fitSelectedToVisiblePixels): every
    /// selected picture cut to what it shows, every selected group fitted
    /// to what its layers show; nothing moving in the Main; one step to undo.
    pub fn fit_to_visible_pixels(&mut self) {
        let mut picked: BTreeSet<usize> = self.picked.clone();
        picked.extend(self.chosen);
        let group = self.group.clone();
        let mut targets: Vec<usize> = picked
            .into_iter()
            .filter(|&i| i < self.scene.layers.len())
            .filter(|&i| {
                let l = &self.scene.layers[i];
                l.group_id == group && !l.locked && can_fit(l)
            })
            // An instance is fitted by its template, every instance with it.
            .map(|i| wavy_core::essential::template_index(&self.scene, i).unwrap_or(i))
            .collect();
        targets.sort_unstable();
        targets.dedup();
        if targets.is_empty() {
            self.status = "Select a picture or a group (pre-comp) to fit to its visible pixels.".into();
            return;
        }
        let mut scene = self.scene.clone();
        let (mut pictures, mut groups) = (0, 0);
        let renderer = self.renderer_ready();
        for &i in &targets {
            if scene.layers[i].kind == "group" {
                groups += usize::from(fit_group(&mut scene, i, renderer));
            } else if let Some(picture) = renderer.layer_picture(&scene.layers[i]) {
                pictures += usize::from(fit_image(Arc::make_mut(&mut scene.layers[i]), &picture));
            }
        }
        if pictures + groups == 0 {
            self.status = "Nothing to fit: the selection already fits what it shows, or shows nothing.".into();
            return;
        }
        self.change(|s| *s = scene);
        let mut what = Vec::new();
        if pictures > 0 {
            what.push(format!("{pictures} picture{}", if pictures == 1 { "" } else { "s" }));
        }
        if groups > 0 {
            what.push(format!("{groups} group{}", if groups == 1 { "" } else { "s" }));
        }
        self.status = format!("Fitted {} to the visible pixels; nothing moved in the Main.", what.join(" and "));
    }

    /// Layer > Create Shapes from Text (createShapesFromText): a shape layer
    /// above each selected text with its letters as paths -- filled with the
    /// text's colour, placed, timed and moved as the text is -- and the text
    /// turned off, as After Effects does. One step to undo.
    pub fn create_shapes_from_text(&mut self) -> bool {
        let mut texts: Vec<usize> = self.targets().into_iter().filter(|&i| self.scene.layers[i].kind == "text").collect();
        if texts.is_empty() {
            self.status = "Select a text layer to make shapes from it.".into();
            return false;
        }
        // From the bottom up, so each insertion leaves the indexes still to come alone.
        texts.sort_unstable_by(|a, b| b.cmp(a));
        let layers: Vec<Arc<Layer>> = texts.iter().map(|&i| self.scene.layers[i].clone()).collect();
        let renderer = self.renderer_ready();
        let outlines: Vec<Option<Vec<Json>>> =
            layers.iter().map(|l| renderer.text_outline(l).map(|p| wavy_render::shape_points_from_path(&p)).filter(|points| !points.is_empty())).collect();
        if outlines.iter().all(Option::is_none) {
            self.status = "The selected text has no letters to make shapes from.".into();
            return false;
        }
        let made = self.change(|scene| {
            let mut made = Vec::new();
            for (&index, points) in texts.iter().zip(outlines) {
                let Some(points) = points else { continue };
                let text = Arc::make_mut(&mut scene.layers[index]);
                let mut shape = text.clone();
                text.visible = false;
                shape.id = wavy_core::project::new_id();
                shape.kind = Wtf8::from("shape");
                shape.shape_kind = Wtf8::from("path");
                shape.name = Wtf8::from(format!("{} Outlines", shape.name));
                shape.shape_points = points;
                shape.shape_closed = true;
                shape.shape_fill = true;
                shape.character_animation = Object::new();
                shape.visible = true;
                scene.layers.insert(index, Arc::new(shape));
                made.push(index);
            }
            made
        });
        self.chosen = made.last().copied();
        self.picked.clear();
        self.picked.extend(self.chosen);
        self.keys.clear();
        let n = made.len();
        self.status = format!("Made shapes from {n} text layer{}.", if n == 1 { "" } else { "s" });
        true
    }

    /// Layer > Create Masks from Text (createMasksFromText): a Fill above each
    /// selected text with a mask round each letter -- the outline added, each
    /// hole in it taken away -- placed, timed and moved as the text is, and
    /// the text turned off. One step to undo. Says what it made (or why not)
    /// in the status, and returns whether it did.
    pub fn create_masks_from_text(&mut self) -> bool {
        let mut texts = crate::layertools::text_command_targets(self);
        texts.retain(|&i| !self.scene.layers[i].locked);
        if texts.is_empty() {
            self.status = "Select a text layer to make masks from it.".into();
            return false;
        }
        // From the bottom up, so each insertion leaves the indexes still to come alone.
        texts.sort_unstable_by(|a, b| b.cmp(a));
        let layers: Vec<Arc<Layer>> = texts.iter().map(|&i| self.scene.layers[i].clone()).collect();
        let renderer = self.renderer_ready();
        // Worked out first, so that a text with no letters leaves no undo step.
        let planned: Vec<Option<wavy_render::textmasks::TextMasks>> = layers.iter().map(|l| renderer.masks_from_text(l)).collect();
        if planned.iter().all(Option::is_none) {
            self.status = "The selected text has no letters to make masks from.".into();
            return false;
        }
        let (mut outlines, mut holes, mut past) = (0, 0, false);
        let main = (-f64::from(self.scene.width) / 2.0, -f64::from(self.scene.height) / 2.0, f64::from(self.scene.width) / 2.0, f64::from(self.scene.height) / 2.0);
        for plan in planned.iter().flatten() {
            outlines += plan.outlines;
            holes += plan.holes;
            // A Fill is as big as the Main, about its own middle: letters reaching
            // past that are cut at its edge.
            if let Some((l, t, r, b)) = plan.reach {
                past = past || l < main.0 || t < main.1 || r > main.2 || b > main.3;
            }
        }
        let made = self.change(|scene| {
            let mut made = Vec::new();
            for (&index, plan) in texts.iter().zip(planned) {
                let Some(plan) = plan else { continue };
                let text = Arc::make_mut(&mut scene.layers[index]);
                let mut solid = text.clone();
                text.visible = false;
                solid.id = wavy_core::project::new_id();
                solid.kind = Wtf8::from("fill");
                solid.name = Wtf8::from(format!("{} Masks", solid.name));
                solid.character_animation = Object::new();
                for id in solid.extra_curve_ids.clone() {
                    let id_bytes = id.as_bytes();
                    if id_bytes.starts_with(b"TextAnim/") || id_bytes.starts_with(b"Mask/") {
                        solid.remove_extra(&id);
                    }
                }
                solid.surface_effects.remove("Letters");
                solid.applied_effects.remove("Letters");
                solid.masks = plan.masks;
                solid.masks_expanded = true;
                solid.visible = true;
                scene.layers.insert(index, Arc::new(solid));
                made.push(index);
            }
            made
        });
        self.chosen = made.last().copied();
        self.picked.clear();
        self.picked.extend(self.chosen);
        self.keys.clear();
        let n = made.len();
        let masks = outlines + holes;
        self.status = format!(
            "Made {masks} mask{} from {n} text layer{}: {outlines} outline{} and {holes} hole{}.{}",
            if masks == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" },
            if outlines == 1 { "" } else { "s" },
            if holes == 1 { "" } else { "s" },
            if past { " Letters reaching past the Main's size are cut at the Fill's edge." } else { "" }
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text made into masks: a Fill above it with the letter's outline and
    /// the hole in it, the text turned off; one step to undo.
    #[test]
    fn text_made_masks_above_it_in_one_step() {
        let mut s = State::for_tests();
        s.create_masks_from_text();
        assert_eq!(s.status, "Select a text layer to make masks from it.");
        let li = wavy_core::edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a text");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.text = Wtf8::from("O");
            l.font_size = 80.0;
        }
        s.chosen = Some(li);
        s.picked.insert(li);
        let steps = s.history.steps().0;
        if !s.create_masks_from_text() {
            eprintln!("no face to lay the letter out: {}", s.status);
            return;
        }
        assert!(s.status.starts_with("Made 2 masks from 1 text layer: 1 outline and 1 hole."), "{}", s.status);
        assert_eq!(s.scene.layers.len(), 2);
        assert_eq!(s.history.steps().0, steps + 1);
        let (fill, text) = (&s.scene.layers[0], &s.scene.layers[1]);
        assert_eq!(fill.kind, "fill");
        assert!(fill.visible && !text.visible);
        assert_eq!(fill.masks.len(), 2);
        assert_eq!(fill.masks[1].as_object().unwrap().text("mode").to_string(), "Subtract");
        assert_eq!(s.chosen, Some(0));
        s.undo();
        assert_eq!(s.scene.layers.len(), 1);
        assert!(s.scene.layers[0].visible && s.scene.layers[0].masks.is_empty());
    }

    /// A picture with clear space round it cut to what it shows, nothing
    /// moving; a text made into shapes above it, the text turned off.
    #[test]
    fn pictures_fitted_and_text_made_shapes() {
        let mut s = State::for_tests();
        // A 40 x 30 picture, opaque only from (10, 5) to (19, 14).
        let mut rgba = vec![0u8; 40 * 30 * 4];
        for y in 5..15 {
            for x in 10..20 {
                rgba[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let li = wavy_core::edit::add_layer(&mut s.scene, "image", &Wtf8::new()).expect("a picture");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.picture = Picture::Data(crate::import::png_data_url(&rgba, 40, 30).expect("a PNG"));
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 50.0;
        }
        s.chosen = Some(li);
        s.picked.insert(li);
        let before = s.scene.clone();
        // Inside the red, in the Main: the picture's (15, 10) from its middle (20, 15).
        let middle = |s: &mut State, scene: &Scene| {
            let picture = s.renderer_ready().render(scene, 0.0, scene.width as u32, scene.height as u32);
            let p = picture.pixel(95, 45).expect("a pixel");
            (p.red(), p.alpha())
        };
        let was = middle(&mut s, &before);
        assert_eq!(was, (255, 255));
        s.fit_to_visible_pixels();
        assert!(s.status.starts_with("Fitted 1 picture"), "{}", s.status);
        let fitted = s.scene.layers[li].clone();
        let picture = s.renderer_ready().layer_picture(&fitted).expect("a picture");
        // 10 x 10 shown, two clear pixels round it.
        assert_eq!((picture.width(), picture.height()), (14, 14));
        let scene = s.scene.clone();
        assert_eq!(middle(&mut s, &scene), was);
        // Nothing more to cut.
        s.fit_to_visible_pixels();
        assert!(s.status.starts_with("Nothing to fit"), "{}", s.status);
        // A group: its box the pixels its rectangle shows, nothing moving.
        let ri = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        {
            let l = Arc::make_mut(&mut s.scene.layers[ri]);
            l.p[slot::POSITION_X].base = 300.0;
            l.p[slot::POSITION_Y].base = 200.0;
        }
        let gi = wavy_core::edit::group_layers(&mut s.scene, &[ri], &Wtf8::new(), "Group 1", false).expect("a group");
        let shown = |s: &mut State| {
            let scene = s.scene.clone();
            let picture = s.renderer_ready().render(&scene, 0.0, scene.width as u32, scene.height as u32);
            [(300, 200), (205, 145), (395, 255), (190, 200), (410, 200)].map(|(x, y)| picture.pixel(x, y).map_or(0, |p| p.alpha()))
        };
        let unfitted = shown(&mut s);
        assert_eq!(unfitted, [255, 255, 255, 0, 0]);
        s.picked.clear();
        s.picked.insert(gi);
        s.chosen = Some(gi);
        s.fit_to_visible_pixels();
        assert!(s.status.starts_with("Fitted 1 group"), "{}", s.status);
        let g = &s.scene.layers[gi];
        assert!(g.group_fitted, "fitted");
        let [x, y, w, h] = g.group_box;
        assert!((x - 200.0).abs() <= 1.0 && (y - 140.0).abs() <= 1.0 && (w - 200.0).abs() <= 2.0 && (h - 120.0).abs() <= 2.0, "{:?}", g.group_box);
        assert_eq!(shown(&mut s), unfitted);
        // A text into shapes.
        let ti = wavy_core::edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a text");
        s.picked.clear();
        s.picked.insert(ti);
        s.chosen = Some(ti);
        assert!(s.create_shapes_from_text());
        let (shape, text) = (&s.scene.layers[ti], &s.scene.layers[ti + 1]);
        assert_eq!((shape.kind.to_string(), shape.shape_kind.to_string()), ("shape".into(), "path".into()));
        assert!(shape.name.to_string().ends_with(" Outlines") && shape.shape_points.len() > 4 && shape.visible && !text.visible);
        assert!(shape.shape_points.iter().skip(1).any(|p| p.as_object().is_some_and(|o| o.bool_or("break", false))), "every letter a contour of its own");
    }
}
