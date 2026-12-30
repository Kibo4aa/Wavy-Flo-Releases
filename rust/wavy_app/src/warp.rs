//! The Warp Brush (main.cpp's warpPress, warpMove, warpDab and its menu): the
//! picture of a layer pushed, twirled, pinched or swelled where the brush is
//! held and goes, kept as the grid its Liquify effect reads
//! (wavy_sdk::warp_mesh).

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Painter, Pos2, Stroke as Line, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{Json, Layer, Object, Wtf8};
use wavy_render::packs;
use wavy_sdk::warp_mesh::{self, Mesh, Tool as Way};
use wavy_script::{settings, V};

use crate::app::State;

/// The effect the brush paints.
pub const EFFECT: &str = "liquify";

/// What the brush does, in the order of its menu.
pub const WAYS: [(&str, Way); 6] = [
    ("Push", Way::Push),
    ("Twirl Clockwise", Way::TwirlClockwise),
    ("Twirl Counterclockwise", Way::TwirlCounterclockwise),
    ("Pinch", Way::Pinch),
    ("Bloat", Way::Bloat),
    ("Restore", Way::Restore),
];

/// How often a held brush dabs again (all but Push).
const HELD: Duration = Duration::from_millis(40);

/// The brush's settings, kept between sessions, and a stroke under way.
pub struct Warp {
    /// How wide it reaches, in the Main's pixels.
    pub size: f64,
    /// How hard it presses, 0 to 1.
    pub pressure: f64,
    /// What it does: a place in WAYS.
    pub way: usize,
    /// Where its ring is shown.
    pub pointer: Option<Pos2>,
    stroke: Option<Stroke>,
}

struct Stroke {
    /// The layer warped, by id.
    layer: Wtf8,
    /// Its warp, painted on as the brush goes.
    mesh: Mesh,
    /// In the layer's own pixels.
    radius: f64,
    /// Where the brush was last, as a place in the layer's box.
    last: (f64, f64),
    /// Alt: the other way round.
    turned: bool,
    dabbed: Instant,
}

impl Default for Warp {
    fn default() -> Warp {
        Warp { size: 120.0, pressure: 0.5, way: 0, pointer: None, stroke: None }
    }
}

fn number(key: &str, default: f64) -> f64 {
    let n = match settings::app_get("warp", key) {
        V::Int(i) => f64::from(i),
        V::Num(n) => n,
        V::Str(t) => t.to_string().trim().parse().unwrap_or(default),
        _ => default,
    };
    if n.is_finite() {
        n
    } else {
        default
    }
}

fn keep(key: &str, value: String) {
    settings::app_set("warp", key, &V::from(value));
}

impl Warp {
    /// As the program last had them (QSettings "warp/...").
    pub fn kept() -> Warp {
        Warp {
            size: number("size", 120.0).clamp(2.0, 2000.0),
            pressure: number("pressure", 0.5).clamp(0.01, 1.0),
            way: (number("tool", 0.0) as i64).clamp(0, WAYS.len() as i64 - 1) as usize,
            ..Warp::default()
        }
    }

    /// Whether a stroke is under way.
    pub fn warping(&self) -> bool {
        self.stroke.is_some()
    }
}

fn program_has_liquify() -> bool {
    packs::program_packs(None).effect(EFFECT).is_some()
}

/// The layer's box at this frame, when it has one.
fn content_box(s: &mut State, li: usize) -> Option<(f64, f64, f64, f64)> {
    let (scene, frame) = (s.scene.clone(), s.scene.frame);
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    (b.w > 0.0 && b.h > 0.0).then_some((b.x, b.y, b.w, b.h))
}

/// A point of the Main as a place in a layer's box, in the box's own layer
/// pixels: where on the warp it falls.
fn place_of(s: &State, li: usize, b: (f64, f64, f64, f64), at: (f64, f64)) -> Option<(f64, f64)> {
    let back = wavy_core::edit::inverse_affine(&Frames::new(&s.scene).world_transform(li, s.scene.frame))?;
    let (x, y) = back.map(at.0, at.1);
    let place = (x - b.0, y - b.1);
    (place.0.is_finite() && place.1.is_finite()).then_some(place)
}

/// The layer's warp, on a grid fitted to its box as the box is now: none yet,
/// every offset nought; one painted when the box was another size (the text
/// has grown, the picture been replaced) read across onto it, place for place.
pub fn layer_mesh(l: &Layer, width: f64, height: f64) -> Mesh {
    let mut grid = warp_mesh::fitted(width, height);
    let packs = packs::program_packs(None);
    let Some(effect) = packs.effect(EFFECT) else { return grid };
    if grid.empty() {
        return grid;
    }
    let Some(kept) = warp_mesh::decode(&packs::data(l, effect, "mesh")) else { return grid };
    if (kept.columns, kept.rows, kept.spacing) == (grid.columns, grid.rows, grid.spacing) {
        return kept;
    }
    let spacing = f64::from(grid.spacing);
    let columns = grid.columns as usize;
    for (at, offset) in grid.offsets.chunks_exact_mut(2).enumerate() {
        let (x, y) = warp_mesh::offset_at(&kept, (at % columns) as f64 * spacing, (at / columns) as f64 * spacing);
        offset[0] = x;
        offset[1] = y;
    }
    grid
}

/// The warp kept on the layer, as Liquify reads it; a warp with nothing in it
/// is kept as none.
fn set_layer_mesh(l: &mut Layer, mesh: &Mesh) {
    let bytes = if warp_mesh::longest(mesh) > 0.0 { warp_mesh::encode(mesh) } else { Vec::new() };
    crate::effects::set_pack_data(l, EFFECT, "mesh", &bytes);
}

/// Liquify on a layer for the brush: at full strength unless it was there
/// already, and first in its chain, so what widens the picture after it -- a
/// stroke, a shadow, a glow -- is made from the picture as warped.
fn apply_liquify(l: &mut Layer) {
    let mut settings = l.surface_effects.get(EFFECT).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    if settings.get("strength").is_none() {
        settings.insert("strength", Json::Integer(100));
    }
    l.surface_effects.insert(EFFECT, Json::Object(settings));
    l.applied_effects.insert(EFFECT, Json::Bool(true));
    l.hidden_effects.remove(EFFECT);
    if !l.effect_order.iter().any(|v| matches!(v, Json::String(t) if t.to_str() == EFFECT)) {
        let mut order = vec![Json::String(Wtf8::from(EFFECT))];
        order.append(&mut l.effect_order);
        l.effect_order = order;
    }
}

/// The layer the brush works on: the one it is warping while held, else the
/// chosen one, when it can be warped now.
fn warp_layer(s: &State) -> Option<usize> {
    let li = match &s.warp.stroke {
        Some(stroke) => s.scene.layers.iter().position(|l| l.id == stroke.layer)?,
        None => s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.group_id == s.group))?,
    };
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    (crate::sway::takes_layer(l) && !l.locked && t >= 0.0 && t < l.duration).then_some(li)
}

/// Pressed: on the chosen layer when the brush is on its box, else on the
/// front one whose picture is under it, which is chosen. Liquify goes on it
/// (one undo step for the whole stroke); all but Push dab at once and go on
/// dabbing while the brush is held.
pub fn press(s: &mut State, at: (f64, f64), turned: bool) -> bool {
    release(s);
    if !program_has_liquify() {
        s.status = "The Warp Brush paints Liquify, from the Wavy-Motion effect pack, which is not installed.".into();
        return false;
    }
    let mut index = None;
    if let Some(chosen) = warp_layer(s) {
        if let Some(b) = content_box(s, chosen) {
            if place_of(s, chosen, b, at).is_some_and(|p| p.0 >= 0.0 && p.1 >= 0.0 && p.0 <= b.2 && p.1 <= b.3) {
                index = Some(chosen);
            }
        }
    }
    let Some(index) = index.or_else(|| crate::sway::layer_under(s, at)) else {
        s.status = "Nothing to warp here: the Warp Brush warps the selected layer, or the one under it.".into();
        return false;
    };
    let Some(b) = content_box(s, index) else { return false };
    let mesh = layer_mesh(&s.scene.layers[index], b.2, b.3);
    let Some(place) = place_of(s, index, b, at) else { return false };
    if mesh.empty() {
        return false;
    }
    if s.chosen != Some(index) {
        s.chosen = Some(index);
        s.picked.clear();
    }
    s.history.checkpoint(&s.scene);
    apply_liquify(Arc::make_mut(&mut s.scene.layers[index]));
    // The brush is as wide in the Main as its size says, whatever the layer's
    // scale: in the layer's own pixels, wider on a layer made smaller.
    let unit = wavy_core::edit::inverse_affine(&Frames::new(&s.scene).world_transform(index, s.scene.frame)).map_or(1.0, |back| {
        let (o, x, y) = (back.map(0.0, 0.0), back.map(1.0, 0.0), back.map(0.0, 1.0));
        ((x.0 - o.0) * (y.1 - o.1) - (x.1 - o.1) * (y.0 - o.0)).abs().sqrt()
    });
    let radius = (f64::from(mesh.spacing) * 1.5).max(s.warp.size / 2.0 * unit);
    s.warp.stroke = Some(Stroke { layer: s.scene.layers[index].id.clone(), mesh, radius, last: place, turned, dabbed: Instant::now() });
    if WAYS[s.warp.way.min(WAYS.len() - 1)].1 != Way::Push {
        dab(s, place, (0.0, 0.0));
    }
    store(s);
    true
}

/// Moved while held: a dab every quarter of the brush along the way, so a
/// quick stroke warps as evenly as a slow one; Push carries the picture by
/// the way each dab went.
pub fn moved(s: &mut State, at: (f64, f64)) {
    let Some(li) = warp_layer(s).filter(|_| s.warp.warping()) else { return };
    let Some(b) = content_box(s, li) else { return };
    let Some(place) = place_of(s, li, b, at) else { return };
    let Some(stroke) = &s.warp.stroke else { return };
    let (from, radius) = (stroke.last, stroke.radius);
    let way = (place.0 - from.0, place.1 - from.1);
    let travelled = way.0.hypot(way.1);
    let gap = (radius / 4.0).max(1.0);
    if travelled < gap {
        return;
    }
    let dabs = (travelled / gap).ceil().min(4096.0) as i32;
    for i in 1..=dabs {
        let along = f64::from(i) / f64::from(dabs);
        dab(s, (from.0 + way.0 * along, from.1 + way.1 * along), (way.0 / f64::from(dabs), way.1 / f64::from(dabs)));
    }
    if let Some(stroke) = &mut s.warp.stroke {
        stroke.last = place;
    }
    store(s);
}

/// Held where it is: all but Push go on dabbing.
pub fn held(s: &mut State) {
    let pushes = WAYS[s.warp.way.min(WAYS.len() - 1)].1 == Way::Push;
    let Some(stroke) = &s.warp.stroke else { return };
    if pushes || stroke.dabbed.elapsed() < HELD {
        return;
    }
    let last = stroke.last;
    dab(s, last, (0.0, 0.0));
    store(s);
}

fn dab(s: &mut State, at: (f64, f64), moved: (f64, f64)) {
    let mut way = WAYS[s.warp.way.min(WAYS.len() - 1)].1;
    let pressure = s.warp.pressure;
    let Some(stroke) = &mut s.warp.stroke else { return };
    // Alt: the other way round -- the other twirl, Bloat for Pinch.
    if stroke.turned {
        way = match way {
            Way::TwirlClockwise => Way::TwirlCounterclockwise,
            Way::TwirlCounterclockwise => Way::TwirlClockwise,
            Way::Pinch => Way::Bloat,
            Way::Bloat => Way::Pinch,
            other => other,
        };
    }
    warp_mesh::dab(&mut stroke.mesh, way, at.0, at.1, stroke.radius, pressure, moved);
    stroke.dabbed = Instant::now();
}

/// The warp so far onto the layer, and the picture drawn again with it.
fn store(s: &mut State) {
    let Some(li) = warp_layer(s) else { return };
    let Some(stroke) = &s.warp.stroke else { return };
    set_layer_mesh(Arc::make_mut(&mut s.scene.layers[li]), &stroke.mesh);
    s.mark();
}

/// The stroke is over.
pub fn release(s: &mut State) {
    s.warp.stroke = None;
}

/// The brush's settings, on a right-click of its button.
pub fn menu(ui: &mut egui::Ui, s: &mut State) {
    ui.horizontal(|ui| {
        ui.label("Size:").on_hover_text("How wide the Warp Brush reaches, in the Main's pixels.");
        if ui.add(egui::DragValue::new(&mut s.warp.size).range(2.0..=2000.0).speed(1.0).max_decimals(0).suffix(" px")).changed() {
            keep("size", s.warp.size.to_string());
        }
    });
    ui.horizontal(|ui| {
        ui.label("Pressure:").on_hover_text("How hard the Warp Brush presses: how far each dab of it carries the picture.");
        let mut percent = s.warp.pressure * 100.0;
        if ui.add(egui::DragValue::new(&mut percent).range(1.0..=100.0).speed(0.5).max_decimals(0).suffix(" %")).changed() {
            s.warp.pressure = percent / 100.0;
            keep("pressure", s.warp.pressure.to_string());
        }
    });
    ui.separator();
    for (at, (name, _)) in WAYS.iter().enumerate() {
        if ui.radio_value(&mut s.warp.way, at, *name).changed() {
            keep("tool", at.to_string());
        }
    }
}

/// The brush's ring: its reach, under the pointer.
pub fn draw(painter: &Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(c) = s.warp.pointer else { return };
    let scale = (to_screen(1.0, 0.0) - to_screen(0.0, 0.0)).length();
    let r = (s.warp.size as f32 * scale / 2.0).max(3.0);
    for line in [Line::new(3.0, Color32::from_black_alpha(150)), Line::new(1.2, Color32::from_white_alpha(230))] {
        painter.circle_stroke(c, r, line);
        painter.line_segment([c - Vec2::new(3.0, 0.0), c + Vec2::new(3.0, 0.0)], line);
        painter.line_segment([c - Vec2::new(0.0, 3.0), c + Vec2::new(0.0, 3.0)], line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Picture, Scene};

    fn shown(scene: &Scene) -> tiny_skia::Pixmap {
        // With the program's effects, as the viewer draws it: a renderer of
        // its own has none, and Liquify would not be run at all.
        let mut renderer = wavy_render::Renderer::new();
        renderer.set_packs(packs::program_packs(None));
        renderer.render(scene, scene.frame, 640, 360)
    }

    /// Where the line's middle is on a row: the dark between x 200 and 440,
    /// weighted by how dark.
    fn line_at(p: &tiny_skia::Pixmap, row: u32) -> f64 {
        let (mut sum, mut weight) = (0.0, 0.0);
        for x in 200..440 {
            let at = p.pixel(x, row).unwrap();
            let grey = (u32::from(at.red()) * 11 + u32::from(at.green()) * 16 + u32::from(at.blue()) * 5) / 32;
            let dark = 255.0 - f64::from(grey);
            if dark > 8.0 {
                sum += dark * (f64::from(x) + 0.5);
                weight += dark;
            }
        }
        if weight > 0.0 {
            sum / weight
        } else {
            -1.0
        }
    }

    /// The Qt program's checks of the Warp Brush: a white picture with a
    /// black line down its middle.
    #[test]
    fn the_warp_brush_carries_the_picture_where_it_goes() {
        // The effects beside the build (build.sh), unless the program's were
        // read before now.
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        if packs::program_packs(Some(&folder)).effect(EFFECT).is_none() {
            println!("skipped: the Wavy-Motion pack is not loaded");
            return;
        }
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.frames = 120;
        s.scene.layers.clear();
        let mut pixels = vec![255u8; 640 * 360 * 4];
        for y in 0..360 {
            for x in 318..322 {
                pixels[(y * 640 + x) * 4..(y * 640 + x) * 4 + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
        let mut l = Layer::new();
        l.kind = "image".into();
        l.name = Wtf8::from("Lined");
        l.picture = Picture::Data(crate::import::png_data_url(&pixels, 640, 360).unwrap());
        l.duration = 120.0;
        l.p[slot::POSITION_X].base = 320.0;
        l.p[slot::POSITION_Y].base = 180.0;
        l.p[slot::ANCHOR_X].base = 0.0;
        l.p[slot::ANCHOR_Y].base = 0.0;
        s.scene.layers.push(Arc::new(l));
        s.chosen = Some(0);
        s.warp = Warp { pressure: 1.0, ..Warp::default() };
        let before = line_at(&shown(&s.scene), 180);
        // A stroke from left of the line to right of it, along row 180.
        assert!(press(&mut s, (270.0, 180.0), false));
        for step in 1..=16 {
            moved(&mut s, (270.0 + f64::from(step) * 5.0, 180.0));
        }
        release(&mut s);
        let l = s.scene.layers[0].clone();
        assert!(l.applied_effects.bool_or(EFFECT, false));
        assert!(matches!(l.effect_order.first(), Some(Json::String(t)) if t.to_str() == EFFECT));
        assert!(warp_mesh::longest(&layer_mesh(&l, 640.0, 360.0)) > 5.0);
        let after = shown(&s.scene);
        let (middle, far) = (line_at(&after, 180), line_at(&after, 20));
        assert!(middle > before + 8.0, "{before} -> {middle}");
        assert!((far - before).abs() < 0.3, "{before} -> {far}");
        // One step takes the whole stroke back.
        s.undo();
        assert!(!s.scene.layers[0].applied_effects.bool_or(EFFECT, false));
        assert!((line_at(&shown(&s.scene), 180) - before).abs() < 0.3);
        // A twirl dabs as soon as it is pressed: above the middle the line
        // goes right, and with Alt the other way.
        s.warp.way = 1;
        assert!(press(&mut s, (320.0, 180.0), false));
        release(&mut s);
        let above = line_at(&shown(&s.scene), 150);
        s.undo();
        assert!(press(&mut s, (320.0, 180.0), true));
        release(&mut s);
        let turned = line_at(&shown(&s.scene), 150);
        s.undo();
        assert!(above > before + 0.3 && turned < before - 0.3, "{before} {above} {turned}");
        assert!(!s.warp.warping());
    }
}
