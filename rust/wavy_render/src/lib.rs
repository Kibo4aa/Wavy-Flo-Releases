//! A frame drawn (ALL-RUST.md, stage 4), on tiny-skia for paths and pictures
//! and cosmic-text with swash for letters, in place of Qt's QPainter.
//!
//! What is drawn follows engine.cpp's paintComposition: the layers from the
//! last to the first, 3D runs back to front, each where its transform
//! (project/frame.rs) puts it, with its opacity and blend mode, a matte's
//! layer held back. Each layer's own picture is drawn as drawLayer draws it,
//! in the layer's own space about its middle: a fill the Main's size, a
//! shape from its generator or its points, a picture at its own size, text
//! as its lines lay it out.
//!
//! A layer with effects, or text laid flat, goes through a picture of its
//! own as there (raster.rs), its effects run over it (effects.rs): so far
//! the Gaussian Blur, the Glow and the Drop Shadow. Masks, mattes, the
//! other effects, text animation, particles, lights, extrusion and motion
//! blur come after it; until then those layers are drawn without them.

mod ahead;
mod answers;
mod between;
pub mod bands;
pub mod blend;
pub mod booleans;
pub mod card;
mod sheets;
pub mod staged;
pub mod cover;
mod crossings;
mod dress;
pub mod effects;
mod enough;
pub mod extrude;
mod field;
mod flock;
mod filled;
pub mod film;
pub mod fog;
pub mod lut;
pub use wavy_core::sung;
pub mod textmasks;
pub mod fontplaces;
pub mod fonts;
pub mod featherpts;
pub mod maskshapes;
pub mod hands;
mod handwriting;
pub mod host;
pub mod instances;
pub mod legacy;
mod library;
mod follow;
mod hinted;
mod keys;
pub mod lay;
mod lens;
pub mod lights;
pub mod machine;
pub mod masks;
pub mod model;
pub mod packs;
mod painted;
mod perspective;
pub mod proof;
pub mod plate;
pub mod particles;
pub mod pixels;
mod places;
mod ramps;
mod reads;
mod recipe;
pub mod records;
mod repeat;
mod reserve;
pub mod projection;
pub mod priority;
pub mod same;
pub mod modifiers;
mod names;
pub mod needs;
mod once;
mod outlines;
mod over;
mod own;
pub mod shapegradient;
pub mod share;
pub use wavy_media::pixelmotion;
pub mod subject;
pub mod raster;
pub mod rich;
mod scramble;
mod seen;
mod shade;
mod rims;
mod shapes;
mod shutter;
mod sketch;
mod softer;
mod around;
pub mod strokefield;
mod taper;
mod together;
mod travel;
mod wanted;
pub use shapes::{generator_kind, parametric, shape_points_from_path};

/// A shape layer's outline at Main frame `frame`, in its own space (shapeGeometry).
pub fn shape_outline(s: &Scene, li: usize, frame: f64) -> Option<tiny_skia::Path> {
    let l = s.layers.get(li)?;
    shapes::outline(l, &Frames::new(s), li, frame - l.start)
}

/// A shape's outline the other way round, as shape points: its own points
/// (or what its generator draws), before modifiers, at Main frame `frame`.
/// Empty when it has none.
pub fn shape_reversed_outline(s: &Scene, li: usize, frame: f64) -> Vec<wavy_core::project::Json> {
    match s.layers.get(li) {
        Some(l) => shapes::reversed_outline(l, &Frames::new(s), li, frame - l.start),
        None => Vec::new(),
    }
}

/// The first contour of a path layer `li` carries at its frame `t`: mask
/// `mask`, else a shape's own outline; in the layer's own coordinates.
pub fn path_outline(s: &Scene, li: usize, mask: Option<usize>, t: f64) -> Option<wavy_core::project::services::Outline> {
    use wavy_core::project::services::Services as _;
    s.layers.get(li)?;
    answers::Answers.outline(&Frames::new(s), li, mask, t).ok()
}

/// That path (Follow a Path's) as segments of four points in the Main's
/// pixels at Main frame `frame`.
pub fn path_segments_in_main(s: &Scene, li: usize, mask: Option<usize>, frame: f64) -> Vec<[(f64, f64); 4]> {
    s.layers.get(li).map_or_else(Vec::new, |l| shapes::segments_in_main(l, &Frames::new(s), li, mask, frame))
}

/// Every mask of a layer as one outline in the Main's pixels at `frame`,
/// and whether all of them are closed (Masks to Shape Layer).
pub fn masks_outline_in_main(s: &Scene, li: usize, frame: f64) -> Option<(tiny_skia::Path, bool)> {
    shapes::masks_in_main(s.layers.get(li)?, &Frames::new(s), li, frame)
}

/// An outline in the Main's pixels as the points of layer `li`, through the
/// transform it is drawn with at `frame` (placeShapeOutline).
pub fn swept_rings(path: &tiny_skia::Path, width: f32) -> booleans::Contours {
    booleans::swept(path, width)
}

pub fn outline_as_layer_points(s: &Scene, li: usize, frame: f64, main: &tiny_skia::Path) -> Option<Vec<wavy_core::project::Json>> {
    shapes::points_in_layer(&Frames::new(s).world_transform(li, frame), main)
}

/// Shape points the other way round (reversedShapePoints).
pub fn shape_reversed_points(points: &[wavy_core::project::Json], closed: bool) -> Vec<wavy_core::project::Json> {
    shapes::reversed_points(points, closed)
}

/// Whether a layer is a shape its numbers generate (parametricShape).
pub fn shape_is_parametric(l: &Layer) -> bool {
    shapes::parametric(l)
}

/// Whether a shape is drawn from points of its own (shapeFromPoints).
pub fn shape_is_points(l: &Layer) -> bool {
    shapes::drawn_from_points(l)
}

/// A path shape's outline at the layer's frame `t`, its Path keys and all.
pub fn shape_points_at(l: &Layer, t: f64) -> Vec<wavy_core::project::Json> {
    shapes::points_at(l, t).into_owned()
}

/// The outline a key of the curve `p` stands for at the layer's frame `t`: a
/// shape's Path or a Mask Path; empty for any other curve.
pub fn key_outline(l: &Layer, p: usize, t: f64) -> Vec<wavy_core::project::Json> {
    let Some(id) = p.checked_sub(wavy_core::project::PROPERTY_COUNT).and_then(|at| l.extra_curve_ids.get(at)) else { return Vec::new() };
    let id = id.to_string();
    if id == "Shape/path" {
        return shape_points_at(l, t);
    }
    match id.strip_prefix("Mask/").and_then(|rest| rest.strip_suffix("/path")).and_then(|m| m.parse().ok()) {
        Some(mask) => maskshapes::points_at(l, mask, t),
        None => Vec::new(),
    }
}

/// That outline set at `t`: into the Path key there, or a new one.
pub fn set_shape_points_at(l: &mut Layer, t: f64, points: Vec<wavy_core::project::Json>) {
    shapes::set_points_at(l, t, points)
}

/// From a layer's own points to the Main's pixels at `frame`, its Main
/// Transform too.
pub fn to_main(s: &Scene, li: usize, frame: f64) -> Transform {
    let world = Frames::new(s).world_transform(li, frame);
    match s.layers.get(li) {
        Some(l) if raster::has_main_transform(l) => main_transform(l).then(&world),
        _ => world,
    }
}

/// The layer's outline before its modifiers at its own frame `t`, every point
/// put through `map`, as shape points.
pub fn outline_points(s: &Scene, li: usize, t: f64, map: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<wavy_core::project::Json> {
    s.layers.get(li).map_or_else(Vec::new, |l| shapes::outline_points(l, &Frames::new(s), li, t, map))
}

/// Is the layer's outline made of points of its own (shapeFromPoints)?
pub fn shape_from_points(l: &Layer) -> bool {
    (l.kind == "shape" && l.shape_kind == "path") || !l.shape_points.is_empty()
}

/// The outline shown at `t` keyed there (keyShapePath).
pub fn key_shape_path(l: &mut Layer, t: f64) {
    shapes::key_path(l, t)
}

/// The Path keys taken away, what shows at `t` staying (unkeyShapePath).
pub fn unkey_shape_path(l: &mut Layer, t: f64) {
    shapes::unkey_path(l, t)
}
pub mod sound;
pub mod voice;
pub mod surface;
pub mod timing;
pub mod wfxs;
mod cutcheck;
mod viewercheck;
mod text;
/// The tests go through the program's allocator too.
#[cfg(test)]
#[global_allocator]
static MEMORY: wavy_sdk::memory::Kept = wavy_sdk::memory::Kept;
#[cfg(test)]
mod cut_tests;
#[cfg(test)]
mod drag_costs;
#[cfg(test)]
mod follow_tests;
#[cfg(test)]
mod lens_tests;
#[cfg(test)]
mod light_tests;
#[cfg(test)]
mod look_tests;
#[cfg(test)]
mod memory_tests;
#[cfg(test)]
mod own_tests;
#[cfg(test)]
mod repeat_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod sketch_tests;
#[cfg(test)]
mod stage_tests;
#[cfg(test)]
mod stopped_tests;
#[cfg(test)]
mod wanted_tests;
#[cfg(test)]
mod shader_check;
#[cfg(test)]
mod worn_look_tests;
#[cfg(test)]
mod trail_tests;
pub use text::set_screen_scale;
pub mod textpath;
pub use textpath::applied as text_along_path;

use std::collections::HashMap;
use std::sync::Arc;

use effects::Floats;
use rayon::prelude::*;
pub use keys::Pictures;
/// A layer's picture, in memory or on the card alone until its pixels are read.
pub use wavy_gpu::Still;
pub use raster::Rect;

use tiny_skia::{BlendMode, Color, FillRule, PathBuilder, Pixmap, PixmapPaint, Transform as Sk};
use wavy_core::lights::Shows;
use wavy_core::project::frame::{shown_layer, with_shown, Frames};
use wavy_core::project::roster::Roster;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Layer, Picture, Scene, Wtf8};

use wanted::Wanted;

pub use text::{emoji_picture, Letters};

/// A layer whose fills and strokes each take the painter's opacity by
/// themselves, as Qt paints a layer drawn straight onto the frame: the
/// opacity carried in its colours (QRgba64's combineAlpha256), so a stroke
/// over its fill is the heavier where they overlap.
fn inked(l: &Layer, opacity: f64) -> Layer {
    let held = lay::opacity_256(opacity);
    let ink = |c: &mut wavy_core::project::Color| c.alpha = ((u32::from(c.alpha) * held) >> 8) as u16;
    let mut out = l.clone();
    ink(&mut out.color);
    ink(&mut out.stroke_color);
    for stroke in &mut out.text_strokes {
        ink(&mut stroke.color);
    }
    // A gradient's stops carry their own alpha, not the colour's.
    for stroke in [false, true] {
        if let Some(mut gradient) = shapegradient::gradient_of(&out, stroke) {
            for stop in &mut gradient.stops {
                stop.rgba[3] *= held as f32 / 256.0;
            }
            shapegradient::set_gradient(&mut out, stroke, Some(&gradient));
        }
    }
    out
}

/// A layer's colour as tiny-skia takes it.
pub fn colour(c: wavy_core::project::Color, opacity: f64) -> Color {
    let [r, g, b, a] = c.rgba_f();
    Color::from_rgba(r, g, b, (f64::from(a) * opacity.clamp(0.0, 1.0)) as f32).unwrap_or(Color::TRANSPARENT)
}

/// tiny-skia's transform for QTransform's affine part.
pub fn affine(t: &Transform) -> Sk {
    Sk::from_row(t.m11() as f32, t.m12() as f32, t.m21() as f32, t.m22() as f32, t.dx() as f32, t.dy() as f32)
}

/// layerMainTransform: the rotation, scale and anchor a layer carries ahead
/// of its effects.
pub(crate) fn main_transform(l: &Layer) -> Transform {
    let mut t = Transform::identity();
    t.rotate(l.main_rotation);
    t.scale(l.main_scale_x, l.main_scale_y);
    t.translate(-l.main_anchor_x, -l.main_anchor_y);
    t
}

/// sceneIsolates: whether a layer of the Main is isolated (its solo switch),
/// and only those are drawn.
fn isolates(s: &Scene) -> bool {
    s.layers.iter().any(|l| l.isolated && l.group_id.is_empty())
}

/// isolatedScene: the Main with every other layer that draws switched off;
/// cameras, lights and sound stay as they are, and a hidden layer still works
/// as a matte.
fn isolated_scene(s: &Scene) -> Scene {
    let mut only = s.clone();
    for l in &mut only.layers {
        let off = l.visible && l.group_id.is_empty() && !l.isolated && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio");
        if off || l.isolated {
            let l = Arc::make_mut(l);
            l.visible &= !off;
            l.isolated = false;
        }
    }
    only
}

/// The layers in the order they are drawn (scene3d.cpp's layerPaintOrder):
/// the last first; a run of 3D layers back to front by their depth.
fn paint_order(s: &Scene, frames: &Frames, frame: f64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..s.layers.len())
        .rev()
        .filter(|&i| {
            let l = &s.layers[i];
            !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty") && !l.is_structure() && l.group_id.is_empty()
        })
        .collect();
    let mut begin = 0;
    while begin < order.len() {
        if !s.layers[order[begin]].three_d {
            begin += 1;
            continue;
        }
        let mut end = begin + 1;
        while end < order.len() && s.layers[order[end]].three_d {
            end += 1;
        }
        let depth = |i: usize| {
            let (view, _) = frames.camera_view(frame);
            let m = view.mul(&frames.world_matrix(i, frame));
            f64::from(m.map([0.0, 0.0, 0.0])[2])
        };
        let mut run: Vec<(usize, f64)> = order[begin..end].iter().map(|&i| (i, depth(i))).collect();
        run.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (k, (i, _)) in run.into_iter().enumerate() {
            order[begin + k] = i;
        }
        begin = end;
    }
    order
}

/// The picture under `key` as it is kept, or as another renderer is making it
/// now; else made here and kept. Without a key it is made.
fn kept_or_made(shelf: &keys::Shelf, key: Option<u64>, given_up: &dyn Fn() -> bool, make: impl FnOnce() -> Option<Pixmap>) -> Option<Arc<Still>> {
    let Some(key) = key else { return make().map(|p| Arc::new(p.into())) };
    let _making = match shelf.get_or_make(key, given_up) {
        Ok(picture) => return Some(picture),
        Err(making) => making,
    };
    let picture = Arc::new(Still::from(make()?));
    if !given_up() {
        shelf.put(key, picture.clone());
    }
    Some(picture)
}

/// A group's layers as a Main of their own (paintComposition's sub-scene):
/// every layer inside it however deep, its own members taken out of it,
/// those of groups inside it left in them; no background. The same layers each
/// time (names::taken), as long as those of the Main are the same.
pub fn group_scene(s: &Scene, group: usize) -> Scene {
    let within = Roster::of(&s.layers).once(group as u64 * 2, || grouped(s, group));
    Scene { background: wavy_core::project::Color::rgba8(0, 0, 0, 0), layers: within.to_vec(), ..besides(s) }
}

/// The same with the cameras and lights it shares with the Main round it
/// (`add_shared_view`), where it does.
fn group_scene_seen(s: &Scene, group: usize) -> Scene {
    if !s.layers[group].shares_main_view {
        return group_scene(s, group);
    }
    let within = Roster::of(&s.layers).once(group as u64 * 2 + 1, || {
        let mut inner = grouped(s, group);
        if !inner.is_empty() {
            add_shared_view(&mut inner, s, &s.layers[group].group_id);
        }
        inner
    });
    Scene { background: wavy_core::project::Color::rgba8(0, 0, 0, 0), layers: within.to_vec(), ..besides(s) }
}

/// A Main as it is but for its layers, which are none.
fn besides(s: &Scene) -> Scene {
    let Scene {
        width,
        height,
        fps,
        frames,
        processing_depth,
        frame,
        layers: _,
        assets,
        plugin_settings,
        background,
        selected,
        motion_blur,
        exposure,
        markers,
        render_queue,
        linear_light,
        play_start,
        play_end,
        view_camera_on,
        view_camera,
        view_camera_zoom,
        extra,
        composition_extra,
    } = s;
    Scene {
        width: *width,
        height: *height,
        fps: *fps,
        frames: *frames,
        processing_depth: *processing_depth,
        frame: *frame,
        layers: Vec::new(),
        assets: assets.clone(),
        plugin_settings: plugin_settings.clone(),
        background: *background,
        selected: selected.clone(),
        motion_blur: *motion_blur,
        exposure: *exposure,
        markers: markers.clone(),
        render_queue: render_queue.clone(),
        linear_light: *linear_light,
        play_start: *play_start,
        play_end: *play_end,
        view_camera_on: *view_camera_on,
        view_camera: view_camera.clone(),
        view_camera_zoom: *view_camera_zoom,
        extra: extra.clone(),
        composition_extra: composition_extra.clone(),
    }
}

fn grouped(s: &Scene, group: usize) -> Vec<Arc<Layer>> {
    let id = &s.layers[group].id;
    let mut contained = vec![id.clone()];
    let mut more = true;
    while more {
        more = false;
        for l in &s.layers {
            if l.kind == "group" && contained.contains(&l.group_id) && !contained.contains(&l.id) {
                contained.push(l.id.clone());
                more = true;
            }
        }
    }
    let inside = s.layers.iter().filter(|l| contained.contains(&l.group_id));
    inside.map(|l| if l.group_id == *id { names::taken(l, names::Taken::FromGroup) } else { l.clone() }).collect()
}

/// addSharedView: for a group that shares the Main's view, the cameras and
/// lights of the group's own level in its Main, with what they hang from and
/// what a camera keeps aimed at, hidden so those draw nothing.
fn add_shared_view(inner: &mut Vec<Arc<Layer>>, outer: &Scene, level: &Wtf8) {
    let mut present: Vec<Wtf8> = inner.iter().map(|l| l.id.clone()).collect();
    let find = |id: &Wtf8| outer.layers.iter().find(|l| &l.id == id);
    let mut extra = Vec::new();
    for l in &outer.layers {
        if (l.kind != "camera" && l.kind != "light") || l.group_id != *level || present.contains(&l.id) {
            continue;
        }
        extra.push(names::taken(l, names::Taken::FromGroup));
        present.push(l.id.clone());
        for start in [l.parent_id.clone(), l.aim_at_id()] {
            let mut seen: Vec<Wtf8> = Vec::new();
            let mut at = find(&start);
            while let Some(held) = at {
                if seen.contains(&held.id) {
                    break;
                }
                seen.push(held.id.clone());
                if !present.contains(&held.id) {
                    extra.push(names::taken(held, names::Taken::Unseen));
                    present.push(held.id.clone());
                }
                at = find(&held.parent_id);
            }
        }
    }
    inner.extend(extra);
}

/// Whether a group is drawn over its own box and laid down by its transform.
fn group_is_fitted(l: &Layer) -> bool {
    l.group_fitted && l.group_box[2] > 0.0 && l.group_box[3] > 0.0 && !l.three_d
}

/// A layer's picture cut by its track matte's (matteCut): kept as much as the
/// matte is there, or `inverted` as much as it is not.
fn cut_by_matte(owner: &mut Pixmap, matte: &Pixmap, inverted: bool) {
    let (width, height) = (owner.width(), owner.height());
    assert_eq!((width, height), (matte.width(), matte.height()));
    let stride = width as isize * 4;
    // SAFETY: both are width x height, four bytes a pixel.
    unsafe { wavy_core::composite::matte_cut(owner.data_mut().as_mut_ptr(), stride, matte.data().as_ptr(), stride, width as i32, height as i32, inverted, effects::rows()) };
}

/// Whether a group has a halo or an effect on.
fn group_has_effects(l: &Layer) -> bool {
    let hidden = |n: &str| l.hidden_effects.bool_or(n, false);
    (l.blur > 0.0 && !hidden("Gaussian Blur"))
        || (l.glow > 0.0 && !hidden("Glow"))
        || (l.shadow > 0.0 && !hidden("Drop Shadow"))
        || l.applied_effects.members().iter().any(|m| m.value.to_bool(false) && !hidden(&m.key.to_str()))
}

/// layerMatteSource: the layer that shapes layer `owner` as its track
/// matte, if one does.
fn matte_source(s: &Scene, owner: usize) -> Option<usize> {
    let l = &s.layers[owner];
    if l.track_matte_id.is_empty() {
        return None;
    }
    let i = s.layers.iter().position(|x| x.id == l.track_matte_id)?;
    let m = &s.layers[i];
    if matches!(m.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio") || m.is_structure() || !m.group_id.is_empty() {
        return None;
    }
    Some(i)
}

/// The layers another layer takes as its matte: not drawn on their own.
fn mattes(s: &Scene, roster: &Roster) -> Vec<bool> {
    let mut held = vec![false; s.layers.len()];
    for m in roster.matted().iter().filter_map(|&i| matte_source(s, i)) {
        held[m] = true;
    }
    held
}

/// A piece of a text (a line, word or letter): where it stands in the text as
/// typed, in UTF-16 offsets, and its ink about the layer's middle.
#[derive(Clone, Debug)]
pub struct TextRange {
    pub from: usize,
    pub to: usize,
    pub ink: Rect,
}

/// A frame under way (`Renderer::render_ahead`).
pub struct Ahead {
    /// None where it was given up (`Renderer::set_stop`).
    picture: Option<Arc<Still>>,
    lost: u64,
}

impl Ahead {
    /// The frame, once it is there. None where the card could not make a picture
    /// it was asked for meanwhile, whoever asked: it is to be drawn again; nor
    /// where it was given up.
    pub fn pixels(self) -> Option<Pixmap> {
        let made = Arc::try_unwrap(self.picture?).map_or_else(|kept| kept.pixels().clone(), Still::into_pixels);
        (wavy_gpu::lost() == self.lost).then_some(made)
    }
}

/// What draws frames: the faces and the pictures it has read, kept, and
/// the effect packs.
pub struct Renderer {
    letters: Letters,
    pictures: HashMap<(Wtf8, u64), Option<Arc<Still>>>,
    /// Those the renderers beside this one have read.
    decoded: keys::Decoded,
    packs: Arc<packs::Packs>,
    /// The slice of depth the entry being drawn draws of a particle volume
    /// (the C++'s g_volumeWindow): [near, far) from the camera.
    volume_window: (f64, f64),
    /// Layers set to motion blur are sampled across the shutter (an
    /// export's frames; the preview's are drawn at the frame).
    motion_blur: bool,
    /// The preview's most samples of a shutter (setPreviewMotionBlurCap):
    /// 0, as many as a render takes.
    blur_cap: usize,
    /// The pictures video layers show in the frame being drawn, by layer
    /// id: set by whoever decodes their footage (an export, the preview's
    /// frame server), as the C++ set a video layer's image.
    pub footage: HashMap<Wtf8, Footage>,
    /// Set to Some to have what each of the Main's layers took of a frame
    /// noted, (layer, milliseconds) -- the benchmark's layer costs.
    pub layer_costs: Option<Vec<(usize, f64)>>,
    /// How deep the painting is: the Main's own layers are at 1.
    depth: u32,
    /// Clear pictures the frame's size, kept for the next layer pass.
    spare: Vec<Pixmap>,
    /// Each picture layer's picture's fingerprint, by layer: where its
    /// bytes were, how many, a sample of them, and the fingerprint.
    data_keys: HashMap<Wtf8, (usize, usize, u64, u64)>,
    /// The pictures layers were drawn through, effects run, kept for the
    /// frames that would make them again.
    rasters: keys::Rasters,
    /// The box the last layer drawn into a picture of its own drew in, when
    /// its drawing knows (so that picture need not be looked through).
    hint: Option<[u32; 4]>,
    /// The frame's sheets waiting to be laid (sheets.rs); None while a layer
    /// is drawn on its own.
    sheets: Option<sheets::Gathered>,
    /// The picture (by its address) a layer is drawn into when its picture
    /// may go to the sheets instead (draw_through_picture), 0 for none; the
    /// opacity it goes with; whether it went.
    sheet_target: usize,
    sheet_opacity: f32,
    sheeted: bool,
    /// The box round all a pass of layers laid, when known.
    last_laid: Option<[u32; 4]>,
    /// Whether the boxes drawings say they drew in are taken (set off, every
    /// layer's picture is looked through: what a check compares with).
    pub trust_boxes: bool,
    /// Whether what a full opaque layer hides is left undrawn (cover.rs; set
    /// off, every layer is drawn: what a check compares with).
    pub cover_culling: bool,
    /// Painting over a kept picture of what lies beneath this layer (plate.rs):
    /// the Main's own layers under it are in the canvas already.
    over: Option<usize>,
    /// The layers a drag under way changes (by id): their pictures drawn at
    /// the steps of size a keyed scale's are (raster.rs), so the next step of
    /// the drag finds one kept rather than drawing it and its effects again;
    /// let go, the frame is drawn at its own size.
    dragged: Vec<Wtf8>,
    /// Those of them whose size the drag changes: drawn at steps of size.
    sized: Vec<Wtf8>,
    /// The layers a drag changes otherwise than by moving them (set_changing).
    changing: Vec<Wtf8>,
    /// The layer last asked for was not drawn: none of it shows in the frame.
    unseen: bool,
    /// The preview's, at rest or answering a drag (set_interactive).
    interactive: bool,
    /// A layer's last picture was laid for want of the one it should have
    /// (set_quick).
    lacked: bool,
    /// Set by whoever asked for the frame when it is no longer wanted.
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Answering a drag at once on the window's thread: a sizeable layer
    /// picture that is not kept is not made there, the frame given up
    /// (`gave_up`) for a worker to draw while the window goes on.
    quick: bool,
    gave_up: bool,
    /// What the pictures made for this quick frame have taken, in ms.
    making: f64,
    /// Drawing only a part of the frame (render_region): the frame's size and
    /// where the part begins in it -- the Main's own layers placed as in the
    /// whole frame, moved back by that much.
    region: Option<(u32, u32, u32, u32)>,
    /// The times files were read again (the viewer's count), which the layer
    /// pictures this renderer makes are kept under: kept with other
    /// renderers', one made from a file as it was is never found by a renderer
    /// that has read it again.
    files: u64,
    /// The Main's frame being made, which masks are read at -- by a shutter's
    /// samples and Time Trails' copies too (the C++ reads them at
    /// Scene::frame).
    made_for: f64,
    /// The threads the moments of a shutter are drawn on (shutter.rs), and
    /// whether this renderer may use them.
    lanes: shutter::Lanes,
    sample_lanes: bool,
    /// From how long the moments left would take (ms) they are taken.
    lanes_from: f64,
    /// What a moment of each blurred layer took when last drawn, in ms (by
    /// shutter::What::name): the next frame's are shared out from the first.
    moments_took: HashMap<u64, f64>,
    /// The layers alone the next pass draws: a run of them blurred together.
    only: Option<Arc<[usize]>>,
    /// The layers whose effects are read at each moment of the shutter, what
    /// they move showing (shutter.rs). Any other's are read at the frame.
    looks: Arc<[usize]>,
    /// The moments of the shutter whose one is being drawn (shutter.rs); none: the frame
    /// as it is.
    moments: Option<Arc<wanted::Moments>>,
    /// What the next picture laid goes through on the way (lay.rs).
    dress: Option<lay::Dress>,
    /// The lights the next pass draws in, where they are worked out already.
    light: Option<Arc<lights::SceneLighting>>,
    /// What is known of the Repeaters of this frame whose copies stand in rows or
    /// run late (repeat.rs).
    fields: Vec<Arc<repeat::Field>>,
    /// Whether an effect of these layers tells what it draws at the frame being drawn, so
    /// late (field.rs).
    telling: Vec<((u64, u64, u64), bool)>,
    /// What was drawn of the layers of the pass being painted from what they tell, before
    /// any of them is laid (field.rs).
    told_ahead: field::Ahead,
    /// Only what a layer is drawn through is asked for: that, as it came.
    alone: Option<Vec<shutter::Came>>,
    /// Whether a fogged or faded layer's picture is laid so, or pass by pass
    /// as it was (for the tests to compare).
    dresses: bool,
    /// Drawing small to see whether that is so: the moment they are read at.
    /// Nothing made is kept.
    trying: Option<f64>,
    /// What is known of the look being tested (shutter.rs).
    looking: Option<shutter::Looking>,
    /// A layer's picture is blurred by the lens whole, whatever of it shows.
    #[cfg(test)]
    whole_lens: bool,
    /// A renderer of its own for what a host effect asks while a layer is
    /// drawn -- the layer at other times, other layers as its inputs --
    /// this one's pictures being in use; made when first wanted.
    aside: Option<Box<Renderer>>,
    /// How many inputs deep this renderer draws: an input whose effects
    /// take another is followed once, no further.
    input_depth: u32,
    /// The sums motion-blur samples are added into, by the size of picture
    /// they are for: clear between layers.
    blur_sums: Vec<Vec<u16>>,
    /// Set by a blurred layer's sample loop: the layer drawn alone onto a
    /// clear canvas leaves its opacity to be taken as the sample is summed
    /// (`deferred_fade`, 0 to 255) rather than fading its picture first.
    defer_fade: bool,
    deferred_fade: Option<u32>,
    /// Set by the same loop: what the pass lays is to be noted rather than laid
    /// where that can be (places.rs); by the pass, for the picture it has laid
    /// next; what it noted, and how many bytes of that were cut out of its
    /// canvas.
    noting: bool,
    note_here: bool,
    notes: Vec<places::Place>,
    notes_cut: usize,
    /// Whether that is done at all (for the tests to compare).
    places: bool,
    /// Of the pass being painted, where the card puts its canvas together
    /// (staged.rs): what is to be done for it so far, what is noted since and
    /// what the canvas holds coming after.
    stage: Option<Vec<staged::Act>>,
    /// How often the acts of a pass were done before its end.
    realised: u64,
    /// What the pass painted next may take from the last step of a drag, and
    /// what one of a group's layers may, drawn by this pass (records.rs).
    kept: Option<records::Pass>,
    kept_within: Option<records::Pass>,
    /// What the steps of a drag before found of the layers it changes.
    found_lately: Option<Arc<records::Looks>>,
    /// Tests of a look noted for once the frame is handed over, the layer and the
    /// frame; None where nobody asks for them then (shutter.rs's `look_on`).
    looks_ahead: Option<Vec<(usize, f64)>>,
    /// Whether the pass painted next may leave its picture on the card, and the
    /// one the last that did so left (its canvas clear then).
    hold: bool,
    held: Option<Arc<Still>>,
    /// Frames still to be made with nothing left on the card but what comes
    /// back from it: it could not make a picture it was asked for.
    wary: u32,
    /// How many it had not made when a frame was last asked for ahead.
    lost: u64,
    /// The Main's space to the pixels being painted -- (sx, sy, dx, dy) --
    /// where they are not the whole frame: the layers of a group fitted to
    /// its pixels, drawn over its box.
    sub_view: Option<(f64, f64, f64, f64)>,
    /// What shows of the pass being painted is all of its canvas, a fitted group's
    /// picture, whatever of that the frame shows (`sight`).
    boxed_in: bool,
    /// Layers are asked about by whoever does not know where they are put.
    unplaced: bool,
    /// Layers' pictures are only made, for a pass to find them, and nothing is laid
    /// (together.rs): what came of it.
    scouts: Option<together::Scout>,
    /// What was found out ahead of the layers' looks, for the passes being painted.
    looks_found: Vec<together::Looks>,
    /// The frame is another than the last one drawn.
    moved: bool,
}

impl Default for Renderer {
    fn default() -> Renderer {
        Renderer::new()
    }
}

impl Renderer {
    pub fn new() -> Renderer {
        answers::install();
        Renderer {
            letters: Letters::new(),
            pictures: HashMap::new(),
            decoded: keys::Decoded::default(),
            packs: Arc::new(packs::Packs::default()),
            volume_window: (-1e300, 1e300),
            // As renderCPU: blurred unless asked not to be.
            motion_blur: true,
            blur_cap: 0,
            footage: HashMap::new(),
            layer_costs: None,
            depth: 0,
            spare: Vec::new(),
            data_keys: HashMap::new(),
            rasters: keys::Rasters::default(),
            hint: None,
            sheets: None,
            sheet_target: 0,
            sheet_opacity: 1.0,
            sheeted: false,
            last_laid: None,
            trust_boxes: true,
            cover_culling: true,
            over: None,
            dragged: Vec::new(),
            sized: Vec::new(),
            changing: Vec::new(),
            unseen: false,
            interactive: false,
            lacked: false,
            stop: None,
            quick: false,
            gave_up: false,
            making: 0.0,
            region: None,
            files: 0,
            made_for: 0.0,
            lanes: shutter::Lanes::default(),
            sample_lanes: true,
            lanes_from: shutter::WORTH_LANES,
            moments_took: HashMap::new(),
            only: None,
            looks: Arc::default(),
            moments: None,
            dress: None,
            light: None,
            fields: Vec::new(),
            telling: Vec::new(),
            told_ahead: field::Ahead::default(),
            alone: None,
            dresses: true,
            trying: None,
            looking: None,
            #[cfg(test)]
            whole_lens: false,
            aside: None,
            input_depth: 0,
            blur_sums: Vec::new(),
            defer_fade: false,
            deferred_fade: None,
            noting: false,
            note_here: false,
            hold: false,
            held: None,
            wary: 0,
            lost: wavy_gpu::lost(),
            places: true,
            stage: None,
            realised: 0,
            kept: None,
            kept_within: None,
            found_lately: None,
            looks_ahead: None,
            notes: Vec::new(),
            notes_cut: 0,
            sub_view: None,
            boxed_in: false,
            unplaced: false,
            scouts: None,
            looks_found: Vec::new(),
            moved: true,
        }
    }

    /// The next thing `asked` of the thread this renderer draws on; None once nobody can
    /// ask any more. With nothing to do for a while it lets go of what it only works in: a
    /// dozen clear pictures the size of the frame, 100 MB of them at full HD, lay with
    /// every one of the threads that draw ahead for as long as the program ran.
    pub fn next_of<T>(&mut self, asked: &std::sync::mpsc::Receiver<T>) -> Option<T> {
        use std::sync::mpsc::RecvTimeoutError;
        match asked.recv_timeout(AT_WORK) {
            Err(RecvTimeoutError::Timeout) => {
                self.rest();
                asked.recv().ok()
            }
            came => came.ok(),
        }
    }

    /// What it works in let go of, and those who draw for it: made again when next needed.
    /// What it keeps of the layers stays.
    pub fn rest(&mut self) {
        (self.spare, self.blur_sums) = (Vec::new(), Vec::new());
        self.aside = None;
        self.lanes = shutter::Lanes::default();
    }

    /// Pictures read from files read again when next drawn.
    pub fn forget_files(&mut self) {
        self.pictures.clear();
        self.data_keys.clear();
        self.forget_pictures();
    }

    /// For a renderer drawing beside another: its layer pictures held to one
    /// part in `parts` of what a renderer alone keeps (the C++'s jobs shared
    /// one store).
    pub fn keep_a_part(&mut self, parts: usize) {
        self.rasters = keys::Rasters::part(parts);
    }

    /// Its layer pictures kept in `pictures`, with those of the renderers
    /// kept there: what one of them made, the others find (the C++'s threads
    /// shared its one rasterCache).
    pub fn share_pictures(&mut self, pictures: &Pictures) {
        self.rasters = keys::Rasters::kept_in(pictures);
        self.decoded = pictures.decoded().clone();
    }

    /// The times files have been read again, as the one who asks for frames
    /// counts them (forget_files having been called as often): the layer
    /// pictures made from now on are kept under it.
    pub fn set_files_read(&mut self, count: u64) {
        self.files = count;
    }

    /// Whether a sizeable layer picture that is not kept is left unmade: a
    /// drag answered at once, where only what is kept is quick. The layer is
    /// then drawn by the picture it was last drawn through, laid where the
    /// layer is now (`lacked`), whole and at its own resolution; where it has
    /// none at this frame, the frame is given up (`gave_up`). Either way the
    /// frame proper is to be drawn by a renderer that may take its time.
    pub fn set_quick(&mut self, on: bool) {
        self.quick = on;
        self.gave_up = false;
        self.lacked = false;
        self.making = 0.0;
    }

    /// Whether the frame just drawn was given up (set_quick, set_stop): it is
    /// not the frame.
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }

    /// Whether the frame just drawn has a layer drawn by its last picture for
    /// want of the one it should have (set_quick).
    pub fn lacked(&self) -> bool {
        self.lacked
    }

    /// Whether this draws the preview at rest or during a drag, not frame
    /// after frame: what the next change will want is kept (follow.rs) --
    /// each layer's last picture, the picture as it reaches the effect being
    /// changed, a video layer's picture with its effects run.
    pub fn set_interactive(&mut self, on: bool) {
        self.interactive = on;
        self.rasters.set_lasting(on);
    }

    /// A flag that, once set, has the frame being drawn given up at the next
    /// effect or layer picture: it is no longer wanted.
    pub fn set_stop(&mut self, stop: Option<Arc<std::sync::atomic::AtomicBool>>) {
        self.stop = stop;
        self.gave_up = false;
    }

    fn stopped(&mut self) -> bool {
        #[cfg(test)]
        stopped_tests::asked();
        self.gave_up |= self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        self.gave_up
    }

    /// Set quick, whether making the picture of `l` of `pixels`, its effects
    /// run, takes longer than a drag may wait: by its size, by what its
    /// effects took when they last ran, or because the frame's others have
    /// taken what there was.
    fn too_slow(&self, l: &Layer, pixels: f64) -> bool {
        self.quick && (pixels > QUICK_MAKES || self.making > QUICK_FRAME || {
            let who = l.id.to_str();
            let took: f64 = recipe::known(l).map_or_else(|| effects::effect_order(l).into(), |r| r.order.clone()).iter().filter_map(|name| timing::cost(&who, name)).map(|c| c.usual).sum();
            took > QUICK_TAKES
        })
    }

    /// Whether the picture `layer` was last drawn through is a part of it
    /// only, cut to the frame: a drag of it wants all of it.
    pub fn drawn_in_part(&self, layer: &Wtf8) -> bool {
        self.rasters.shelf().memory(|m| m.clipped(layer))
    }

    /// The picture `l` was last drawn through at this frame, laid for want of
    /// the one it should have; none: the frame is given up.
    fn last_picture(&mut self, l: &Layer, part: u8) -> Option<follow::Last> {
        let frame = self.made_for;
        let last = self.rasters.shelf().memory(|m| m.last(&l.id, part, frame));
        match last {
            Some(_) => self.lacked = true,
            None => self.gave_up = true,
        }
        last
    }

    /// `found`, or the picture under `key` as soon as the renderer making it
    /// now has made it; else the making of it, for the others to wait for. A
    /// quick frame waits for none.
    fn waited_for(&mut self, found: Option<Arc<Still>>, key: Option<u64>) -> (Option<Arc<Still>>, Option<keys::Making>) {
        let Some(key) = key.filter(|_| found.is_none() && !self.quick) else { return (found, None) };
        let stop = self.stop.clone();
        // (Who makes pictures ahead goes on to the next: this one is being made.)
        let scouts = self.scouts.is_some();
        let given_up = || scouts || stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        match self.rasters.shelf().get_or_make(key, &given_up) {
            Ok(picture) => (Some(picture), None),
            Err(making) => (None, making),
        }
    }

    /// A layer's picture put with those that are kept.
    fn keep_picture(&mut self, key: u64, picture: Arc<Still>) {
        #[cfg(test)]
        {
            let ahead = usize::from(self.scouts.is_some());
            self.rasters.shelf().memory(|m| m.made_to_keep = (m.made_to_keep.0 + 1, m.made_to_keep.1 + ahead));
        }
        let kept = self.rasters.put(key, picture);
        if let Some(came) = self.scouts.as_mut() {
            came.full |= !kept;
        }
    }

    /// Whether the picture of `l`, of so many `pixels`, had to be made -- in all that was
    /// spent on making any since `before` -- or was there: what the next frame goes by for
    /// what it has to make (together.rs).
    fn note_making(&mut self, l: &Layer, before: f64, pixels: f64) {
        if self.trying.is_some() || self.looking.is_some() || self.alone.is_some() {
            return;
        }
        if let Some(came) = self.scouts.as_mut() {
            came.asked = true;
        }
        let (took, moved) = (self.making - before, self.moved);
        if took > 0.0 {
            let alone = rayon::current_num_threads() < 2;
            self.rasters.shelf().memory(|m| m.past(&l.id).made(moved, took, alone, pixels));
        } else if self.scouts.is_some() {
            self.rasters.shelf().memory(|m| m.past(&l.id).was_there(moved));
        }
    }

    /// The picture `l` is drawn through now, remembered for that.
    fn remember_picture(&self, l: &Layer, part: u8, last: &follow::Last, clipped: bool, kept: bool) {
        if self.interactive && self.trying.is_none() {
            let shelf = self.rasters.shelf();
            let room = shelf.budget() / 4;
            shelf.memory(|m| m.set_last(&l.id, part, self.made_for, last, clipped, !kept, room));
        }
    }

    /// Every kept picture let go: the next frames are drawn from nothing.
    pub fn forget_pictures(&mut self) {
        self.rasters.clear();
        self.aside = None;
        self.lanes = shutter::Lanes::default();
    }

    /// Whether the moments of a shutter (shutter.rs) may be drawn on several
    /// threads at once; set off for a renderer that draws frames beside others.
    /// The picture is the same either way.
    pub fn set_sample_lanes(&mut self, on: bool) {
        self.sample_lanes = on;
        if !on {
            self.lanes = shutter::Lanes::default();
        }
    }

    /// How many layer pictures were taken from those kept, and how many made.
    pub fn picture_counts(&self) -> (u64, u64) {
        (self.rasters.hits, self.rasters.made)
    }

    /// The effect packs layers' effects are run by.
    pub fn set_packs(&mut self, packs: Arc<packs::Packs>) {
        answers::set_packs(packs.clone());
        self.packs = packs;
    }

    pub fn packs(&self) -> &Arc<packs::Packs> {
        &self.packs
    }

    /// The layers a drag under way changes (their ids; none once let go).
    pub fn set_dragged(&mut self, ids: Vec<Wtf8>) {
        self.dragged = ids;
    }

    /// Those of the layers dragged whose size the drag changes.
    pub fn set_sized(&mut self, ids: Vec<Wtf8>) {
        self.sized = ids;
    }

    /// The layers a drag changes otherwise than by moving them -- a slider of
    /// an effect, a colour: their pictures keep their size from one step to
    /// the next, however far their effects then reach, so that only the
    /// effect changed and those after it run again. As with a dragged
    /// layer's, such a picture is the drag's: the frame is drawn again once let
    /// go.
    pub fn set_changing(&mut self, ids: Vec<Wtf8>) {
        self.changing = ids;
    }

    /// Whether a drag under way changes the layer, or what it hangs from.
    fn being_dragged(&self, l: &Layer, s: &Scene) -> bool {
        self.hangs_from(l, s, &self.dragged)
    }

    /// How many pixels a dragged layer's picture may have and be of all of it:
    /// what a store holding every dragged layer's twice over leaves each.
    fn dragged_whole(&self) -> f64 {
        let each = self.rasters.shelf().budget() / 2 / 4 / self.dragged.len().max(1);
        (each as f64).clamp(raster::WHOLE, DRAG_WHOLE)
    }

    /// Whether the layer is one of `ids`, or hangs from one.
    fn hangs_from(&self, l: &Layer, s: &Scene, ids: &[Wtf8]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let mut current = Some(l);
        for _ in 0..16 {
            let Some(c) = current else { return false };
            if ids.contains(&c.id) {
                return true;
            }
            if c.parent_id.is_empty() {
                return false;
            }
            current = s.layers.iter().find(|x| x.id == c.parent_id).map(|a| &**a);
        }
        false
    }

    /// Whether layers set to motion blur are sampled across the shutter.
    /// On unless turned off; the pictures effects are handed are never
    /// blurred (renderCPU's blur = false).
    pub fn set_motion_blur(&mut self, on: bool) {
        self.motion_blur = on;
    }

    /// A preview's motion blur: at most `samples` of a shutter (main.cpp's
    /// setPreviewMotionBlurCap), and only for what moves two pixels or
    /// more; 0, every sample a render takes.
    pub fn set_blur_cap(&mut self, samples: usize) {
        self.blur_cap = samples;
    }

    /// The frame at `frame`, `width` x `height` pixels, premultiplied RGBA,
    /// clear where no layer draws: the Main's background is the viewer's
    /// and the export's to lay under it, as with engine.cpp's renderCPU.
    pub fn render(&mut self, s: &Scene, frame: f64, width: u32, height: u32) -> Pixmap {
        // Every instance with its template's layers (Essential Graphics).
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let alone = isolates(s).then(|| isolated_scene(s));
        let s = alone.as_ref().unwrap_or(s);
        // Each Source Text worked out first (sceneWithShownText).
        let shown = with_shown(s, frame);
        let s = shown.as_ref().unwrap_or(s);
        let mut canvas = Pixmap::new(width.max(1), height.max(1)).unwrap_or_else(|| Pixmap::new(1, 1).expect("a pixel"));
        self.paint_frame(&mut canvas, s, frame);
        canvas
    }

    /// The same had before it is there: a frame the card puts together is asked
    /// for, and on its way while the next is drawn here.
    pub fn render_ahead(&mut self, s: &Scene, frame: f64, width: u32, height: u32) -> Ahead {
        let lost = wavy_gpu::lost();
        if std::mem::replace(&mut self.lost, lost) != lost {
            // Something the card was to make was not to be had, whoever asked
            // for it: everything looked at for a while.
            self.wary = WARY;
        }
        self.hold = self.stays();
        self.looks_ahead = Some(Vec::new());
        let canvas = self.render(s, frame, width, height);
        self.hold = false;
        let held = self.held.take();
        if self.gave_up {
            return Ahead { picture: None, lost };
        }
        let picture = held.unwrap_or_else(|| Arc::new(canvas.into()));
        picture.fetch();
        Ahead { picture: Some(picture), lost }
    }

    /// The part `region` -- x, y, width and height in the frame's pixels -- of
    /// the frame at `frame` drawn `width` x `height` (renderRegion): only its
    /// pixels drawn, each as the whole frame has it, where nothing in the Main
    /// reads past its own picture; else the whole frame drawn and the part cut
    /// from it. The viewer zoomed in draws what it shows and no more.
    pub fn render_region(&mut self, s: &Scene, frame: f64, width: u32, height: u32, region: [u32; 4]) -> Pixmap {
        let (width, height) = (width.max(1), height.max(1));
        let (x, y) = (region[0].min(width - 1), region[1].min(height - 1));
        let (w, h) = (region[2].clamp(1, width - x), region[3].clamp(1, height - y));
        if (x, y, w, h) == (0, 0, width, height) {
            return self.render(s, frame, width, height);
        }
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let alone = isolates(s).then(|| isolated_scene(s));
        let s = alone.as_ref().unwrap_or(s);
        let shown = with_shown(s, frame);
        let s = shown.as_ref().unwrap_or(s);
        if !self.draws_a_part(s, frame) {
            let whole = self.render(s, frame, width, height);
            return cut_from(&whole, x, y, w, h);
        }
        let mut canvas = Pixmap::new(w, h).unwrap_or_else(|| Pixmap::new(1, 1).expect("a pixel"));
        self.region = Some((width, height, x, y));
        self.paint_frame(&mut canvas, s, frame);
        self.region = None;
        canvas
    }

    /// Whether a part of the frame of `s` drawn alone comes out as that part of
    /// the whole: not where an Effect Layer works on what lies beneath it (its
    /// blur reaching past the part), or a layer's effect reads other layers,
    /// other moments or a host's pictures, or wears another layer's picture.
    fn draws_a_part(&mut self, s: &Scene, frame: f64) -> bool {
        let hosts = host::host_effects();
        s.layers.iter().all(|l| {
            if !l.visible || frame < l.start || frame >= l.start + l.duration {
                return true;
            }
            let reads = self.packs.applied(l).any(|e| {
                e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0 || packs::parameters(&e.api).iter().any(|p| p.kind == wavy_sdk::WFX_LAYER)
            });
            let hosted = hosts.as_deref().is_some_and(|h| host::hosted(h, l).next().is_some());
            l.kind != "effect" && !reads && !hosted && !self.packs.asks_host(l) && !dress::uses_texture(l)
        })
    }

    /// The Main's layers at `frame` onto `canvas`.
    fn paint_frame(&mut self, canvas: &mut Pixmap, s: &Scene, frame: f64) {
        self.paint_at(canvas, s, frame, frame);
    }

    /// Whether a picture the card makes may stay there: the frame is put
    /// together on it.
    fn stays(&self) -> bool {
        self.wary == 0 && staged::on()
    }

    /// The same at the time `frame`, for the frame `center` being made.
    fn paint_at(&mut self, canvas: &mut Pixmap, s: &Scene, frame: f64, center: f64) {
        if self.depth == 0 {
            self.rasters.draws(hands::apart());
        }
        self.rasters.begin_frame(center);
        self.moved = self.rasters.shelf().memory(|m| m.last_begun.replace(center.to_bits()) != Some(center.to_bits()));
        if self.depth == 0 {
            // (Whatever became of the frame before.)
            self.scouts = None;
            self.looks_found.clear();
        }
        self.fields.clear();
        self.telling.clear();
        bands::set_on(self.trust_boxes);
        // A frame of its own, also when asked for while another is painted;
        // the frame being made, only the part of it asked for (render_region).
        let part = self.region.filter(|_| self.depth == 0).map(|(w, h, x, y)| {
            (f64::from(w) / f64::from(s.width.max(1)), f64::from(h) / f64::from(s.height.max(1)), -f64::from(x), -f64::from(y))
        });
        let outer = (std::mem::replace(&mut self.sub_view, part), std::mem::take(&mut self.boxed_in));
        let before = std::mem::replace(&mut self.made_for, center);
        self.wary = self.wary.saturating_sub(1);
        let lost = wavy_gpu::lost();
        self.paint(canvas, s, frame, None, center);
        if self.wary == 0 && wavy_gpu::lost() != lost {
            // A picture was left to the card that it could not make: the frame
            // drawn again, everything it makes brought back and looked at.
            self.wary = WARY;
            canvas.data_mut().fill(0);
            self.paint(canvas, s, frame, None, center);
        }
        self.made_for = before;
        (self.sub_view, self.boxed_in) = outer;
    }

    /// The Main's layers onto `canvas` (paintComposition).
    /// With `isolate`, that layer alone, drawn whether its eye is on or not
    /// and without its matte (a pass drawing one layer on its own), onto a
    /// canvas that must be clear.
    /// `frame` is the time it is drawn at -- one sample of a shutter when a
    /// layer blurs itself -- and `center` the frame being made, which says
    /// whether a layer is on at all.
    fn paint(&mut self, canvas: &mut Pixmap, s: &Scene, frame: f64, isolate: Option<usize>, center: f64) {
        // The moment a layer that draws the sound hears: this one, unless this is a
        // group's own layers inside a Main already being drawn.
        let _sound_moment = sound::SoundMomentScope::new(s, frame);
        self.depth += 1;
        let mut layer = self.clear_picture(canvas.width(), canvas.height());
        let dirty = self.paint_layers(canvas, &mut layer, s, frame, isolate, center);
        self.give_back(layer, dirty);
        self.depth -= 1;
    }

    /// An extruded layer seen from behind (C++ SolidAfterFace): the solid over
    /// its face, and on its back the layer's own picture again -- fill, stroke,
    /// effects -- set back by the depth and lit where it faces (backFace). One
    /// copy of a Repeater cannot be drawn alone: its back stays the side colour.
    #[allow(clippy::too_many_arguments)]
    fn draw_back_solid(&mut self, canvas: &mut Pixmap, w: &extrude::Walls, pieces: &[extrude::Piece], lighting: Option<&lights::SceneLighting>, at: f64, center: f64) {
        extrude::draw_walls(canvas, w, pieces, lighting);
        if repeater_copies(w.l) != 1 {
            return;
        }
        let mut back = w.s.clone();
        let behind = Arc::make_mut(&mut back.layers[w.li]);
        let anchor = &mut behind.p[slot::ANCHOR_Z];
        anchor.base -= w.depth;
        if !anchor.keys.is_empty() {
            anchor.keys.edit(|list| {
                for key in list.keys_mut() {
                    key.value -= w.depth;
                }
            });
        }
        behind.p[slot::EXTRUDE_DEPTH] = Default::default();
        let mut face = self.clear_picture(canvas.width(), canvas.height());
        self.paint(&mut face, &back, at, Some(w.li), center);
        canvas.draw_pixmap(0, 0, face.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        self.give_back(face, true);
    }

    /// A clear picture the size given: one given back before, or a new one.
    fn clear_picture(&mut self, width: u32, height: u32) -> Pixmap {
        match self.spare.iter().position(|p| p.width() == width && p.height() == height) {
            Some(at) => self.spare.swap_remove(at),
            None => Pixmap::new(width.max(1), height.max(1)).expect("a picture as big as the frame"),
        }
    }

    /// A picture given back for another time, cleared first if it is not.
    fn give_back(&mut self, mut picture: Pixmap, dirty: bool) {
        if dirty {
            if let Some(b) = lay::drawn_box(&picture) {
                lay::clear_box(&mut picture, b);
            }
        }
        if self.spare.len() < SPARES {
            self.spare.push(picture);
        }
    }

    /// The layers onto `canvas`, each drawn into `layer` (clear, the size of
    /// the canvas) and laid from there. Whether `layer` was left drawn on.
    fn paint_layers(&mut self, canvas: &mut Pixmap, layer: &mut Pixmap, s: &Scene, frame: f64, isolate: Option<usize>, center: f64) -> bool {
        let (width, height) = (canvas.width(), canvas.height());
        let looks_found = self.looks_found.len();
        // Of the pass's layers these alone (a run at a moment of the shutter).
        let only = self.only.take();
        let hold = std::mem::take(&mut self.hold);
        self.held = None;
        let noting = std::mem::take(&mut self.noting) && (isolate.is_some() || only.is_some());
        // Put together on the card, its canvas: what is laid is noted for it
        // (an outer pass's kept aside meanwhile). A layer drawn on its own is
        // noted by whoever asks for it; a group is put together as a frame is.
        let staging = only.is_none() && isolate.is_none_or(|i| s.layers[i].kind == "group") && staged::on();
        let kept = self.kept.take().filter(|_| staging && isolate.is_none());
        let outer_notes = if staging { std::mem::take(&mut self.notes) } else { Vec::new() };
        let outer_stage = std::mem::replace(&mut self.stage, staging.then(Vec::new));
        let noting = noting || staging;
        let frames = Frames::about(s, center);
        let (vx, vy, dx, dy) = self
            .sub_view
            .unwrap_or_else(|| (f64::from(width) / f64::from(s.width.max(1)), f64::from(height) / f64::from(s.height.max(1)), 0.0, 0.0));
        let view = Sk::from_scale(vx as f32, vy as f32).post_translate(dx as f32, dy as f32);
        // The painter's own scale, as QPainter::scale makes it.
        let mut view_t = Transform::identity();
        if dx != 0.0 || dy != 0.0 {
            view_t.translate(dx, dy);
        }
        view_t.scale(vx, vy);
        // What each of the Main's own layers takes, when asked -- and the
        // frame's own steps before them, as layers usize::MAX (the lights)
        // and usize::MAX - 1 (the order and the particle volumes).
        let timed = self.depth == 1 && self.layer_costs.is_some();
        let step_began = std::time::Instant::now();
        let step = |costs: &mut Option<Vec<(usize, f64)>>, which: usize, since: &mut std::time::Instant| {
            if timed {
                if let Some(costs) = costs.as_mut() {
                    costs.push((which, since.elapsed().as_secs_f64() * 1000.0));
                }
            }
            *since = std::time::Instant::now();
        };
        let mut since = step_began;
        let animated = frames.roster().keyed_motion();
        // The lights, worked out once for the frame where any layer of this
        // pass takes light (sceneLighting) -- a layer drawn alone, for its
        // blend, matte or blur, lit as in the whole.
        let takes_light = match (isolate, &only) {
            (Some(k), _) => lights::can_take_light(&s.layers[k]),
            (None, Some(only)) => only.iter().any(|&k| lights::can_take_light(&s.layers[k])),
            (None, None) => s.layers.iter().any(|l| lights::can_take_light(l)),
        };
        // (Worked out as the first of them is drawn.)
        let lit = takes_light && self.scouts.is_none() && lights::scene_has_lights(s, center);
        let (mut lighting, lit_at): (Option<Arc<lights::SceneLighting>>, f64) = (self.light.take(), frame);
        // The camera's Depth Fog for the frame (sceneDepthFog).
        let fog = fog::scene_depth_fog(s, &frames, frame);
        step(&mut self.layer_costs, usize::MAX, &mut since);
        let whole = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        // What a layer's drawing says it touched, as far as that is on the canvas.
        let on_canvas = |b: [u32; 4]| [b[0].min(width), b[1].min(height), b[2].min(width), b[3].min(height)];
        let held = mattes(s, frames.roster());
        // Whether `layer` holds what was drawn and not laid.
        let mut dirty = false;
        // The box round all that was laid on the canvas, while every change
        // to it was a lay whose box is known (left in `last_laid`).
        let mut laid: Option<[u32; 4]> = None;
        let mut laid_known = true;
        // A layer drawn on its own is drawn onto a clear canvas: until
        // something is laid there, a layer's picture can simply become it.
        let mut canvas_clear = isolate.is_some() && self.trust_boxes;
        // What the layers lay is gathered as sheets from here (sheets.rs) --
        // the shapes, drawn at once, and what comes behind them -- the outer
        // pass's (a group's) set aside meanwhile.
        let outer_sheets = self.sheets.take();
        let outer_target = self.sheet_target;
        if isolate.is_none() {
            self.sheets = Some(sheets::Gathered::default());
        }
        let (order, windows) = match (isolate, &only) {
            (None, Some(only)) => (only.to_vec(), vec![(-1e300, 1e300); only.len()]),
            (None, None) => {
                let order = paint_order(s, &frames, frame);
                self.slice_volumes(s, &frames, frame, order)
            }
            (Some(k), _) => {
                let c = &s.layers[k];
                if matches!(c.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio") || !c.group_id.is_empty() {
                    (Vec::new(), Vec::new())
                } else {
                    // One layer on its own keeps the slice it was asked for.
                    (vec![k], vec![self.volume_window])
                }
            }
        };
        // Nothing beneath a layer that hides the whole canvas (topmostCover):
        // the pass begins at that layer.
        let packs = self.packs.clone();
        let blurs = self.motion_blur;
        let hides = |me: &mut Renderer, i: usize| {
            let l = &s.layers[i];
            if held[i] || (lit && lights::can_take_light(l)) || (fog.any() && fog::can_take(l)) {
                return false;
            }
            cover::stands(s, &frames, &packs, i, (frame, center), blurs).is_some_and(|t| match cover::footage(l) {
                true => me.filled_by(l, &frames, i, t, view, (width, height)),
                false => cover::covers(s, &frames, i, t, view, width, height),
            })
        };
        // Over a kept picture, the Main's layers beneath it are painted already
        // (and nothing is passed over as hidden, as in the C++).
        let over = self.over.filter(|_| self.depth == 1 && isolate.is_none());
        laid_known &= over.is_none();
        let first = if isolate.is_none() && over.is_none() && self.cover_culling { order.iter().rposition(|&i| hides(self, i)).unwrap_or(0) } else { 0 };
        step(&mut self.layer_costs, usize::MAX - 1, &mut since);
        let outer_window = self.volume_window;
        // Noted as the next begins, whichever way the one before ended.
        let mut timing: Option<(usize, std::time::Instant)> = None;
        // What moves is drawn at moments of the shutter: layers next to one
        // another that all do, together.
        let blurs = self.motion_blur && isolate.is_none() && s.motion_blur && s.layers.iter().any(|l| l.motion_blur);
        let shown = |i: usize| !held[i] && over.is_none_or(|low| i <= low);
        let (mut runs, mut moving, apart) = if blurs { self.blur_runs(s, &frames, &order, &windows, &shown, first, center, width, height) } else { Default::default() };
        // What a drag leaves as it is, as its last step had it (records.rs).
        let mut walk = kept.map(|kept| {
            let shows = |i: usize| shown(i) && s.layers[i].visible && !s.layers[i].casts_only() && center >= s.layers[i].start && center < s.layers[i].start + s.layers[i].duration;
            kept.walk(s, &records::Order { layers: &order, windows: &windows, first, runs: &runs, shows: &shows, size: (width, height), view: self.sub_view })
        });
        if let Some(walk) = &walk {
            moving.retain(|&i| walk.draws[i] || held[i]);
        }
        self.foresee_looks(s, &moving, center);
        if isolate.is_none() && only.is_none() && walk.is_none() {
            self.make_together(s, &frames, &together::Pass { order: &order, first, runs: &runs, moving: &moving, frame, center, size: (width, height) }, &shown);
        }
        // What is drawn at moments of its own, drawn already where that was worth it.
        let ahead = if staging { None } else { self.draw_ahead(s, apart, center, (width, height)) };
        let drawn_for = |at: usize, samples: usize, timing: &mut Option<(usize, std::time::Instant)>| {
            let (drawn, took) = ahead.as_ref()?.drawn_for(at, samples)?;
            // (The time it took is that layer's all the same.)
            if let Some((_, began)) = timing {
                *began = began.checked_sub(std::time::Duration::from_secs_f64(took / 1000.0)).unwrap_or(*began);
            }
            Some(drawn)
        };
        // What effects tell is drawn by the card all at once, whatever lies between.
        let outer_told = std::mem::take(&mut self.told_ahead);
        if staging && isolate.is_none() && only.is_none() && self.scouts.is_none() {
            let comes = |i: usize| {
                let l = &s.layers[i];
                let drawn = walk.as_ref().is_none_or(|walk| walk.draws[i]);
                drawn && shown(i) && l.visible && !l.casts_only() && center >= l.start && center < l.start + l.duration && !(lit && lights::can_take_light(l))
            };
            let groups = self.telling_ones(s, &frames, (&order, first, &runs), (frame, center, blurs), (width, height), &comes);
            self.tell_ahead(s, &groups, center, &field::Pass { size: (width, height), view, light: None, staging });
        }
        let mut past = 0;
        let note = |costs: &mut Option<Vec<(usize, f64)>>, timing: &mut Option<(usize, std::time::Instant)>| {
            if let (Some(costs), Some((k, began))) = (costs.as_mut(), timing.take()) {
                costs.push((k, began.elapsed().as_secs_f64() * 1000.0));
            }
        };
        for (slot_at, i) in order.into_iter().enumerate().skip(first) {
            if slot_at < past {
                continue;
            }
            if let Some(to) = walk.as_mut().and_then(|walk| self.walk_to(walk, slot_at, canvas, &mut laid, &mut laid_known)) {
                past = to;
                continue;
            }
            note(&mut self.layer_costs, &mut timing);
            // Given up: nothing more of it is wanted.
            if self.stopped() {
                break;
            }
            if timed {
                timing = Some((i, std::time::Instant::now()));
            }
            // What it took, shared between those of a run.
            let shared = |costs: &mut Option<Vec<(usize, f64)>>, timing: &mut Option<(usize, std::time::Instant)>, layers: &[usize]| {
                if let (Some(costs), Some((_, began))) = (costs.as_mut(), timing.take()) {
                    let each = began.elapsed().as_secs_f64() * 1000.0 / layers.len() as f64;
                    costs.extend(layers.iter().map(|&k| (k, each)));
                }
            };
            // Drawn from what their effects tell, all of them at once (field.rs); or one by
            // one after all.
            if let Some(run) = runs.get(&slot_at).filter(|run| run.told) {
                if let Some(acts) = self.told_together(s, &run.layers, center, &field::Pass { size: (width, height), view, light: None, staging }) {
                    self.flush_sheets(canvas);
                    self.stage_canvas(canvas, &mut laid, &mut laid_known);
                    if staging {
                        acts.into_iter().for_each(|act| self.stage_act(act));
                    } else if let Some(b) = staged::here(canvas, acts) {
                        laid = Some(lay::union(laid, b));
                        canvas_clear = false;
                    }
                    past = run.last + 1;
                    shared(&mut self.layer_costs, &mut timing, &run.layers);
                    continue;
                }
            }
            if let Some(run) = runs.remove(&slot_at).filter(|run| !run.told) {
                self.flush_sheets(canvas);
                self.stage_canvas(canvas, &mut laid, &mut laid_known);
                let changed = match drawn_for(slot_at, run.samples, &mut timing) {
                    Some(drawn) => self.lay_drawn(canvas, drawn, run.samples, blend::NORMAL),
                    None => self.average(canvas, s, &run.what(), run.samples, center, blend::NORMAL, staging),
                };
                if let Some(b) = changed {
                    laid = Some(lay::union(laid, b));
                }
                canvas_clear = false;
                past = run.last + 1;
                shared(&mut self.layer_costs, &mut timing, &run.layers);
                continue;
            }
            self.volume_window = windows.get(slot_at).copied().unwrap_or((-1e300, 1e300));
            let l = &s.layers[i];
            // (A copy drawn apart is one that is there: repeat.rs. One that only throws
            // its shadow is not seen itself.)
            let on = l.repeater_only.is_some() || (center >= l.start && center < l.start + l.duration);
            if (isolate.is_none() && held[i]) || ((!l.visible || l.casts_only()) && isolate != Some(i)) || !on || over.is_some_and(|low| i > low) {
                continue;
            }
            let late = l.repeater_runs_late();
            // Its own time: a shutter's sample for a layer that blurs itself,
            // held to its span, and Posterize Time's steps.
            let own_time = |me: &Renderer, at: f64| posterized(&me.packs, l, s, &frames, i, (at - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
            let t = own_time(self, if l.motion_blur { frame } else { center });
            // Its effects are read at the frame, whichever moment of the
            // shutter it is drawn at, as After Effects reads them -- unless
            // what they move shows.
            let still = if l.motion_blur && frame != center { own_time(self, center) } else { t };
            let look = match self.trying {
                Some(at) => own_time(self, at),
                None if self.looks.contains(&i) => t,
                None => still,
            };
            let pass_frame = frame;
            let frame = l.start + t;
            if lit && lighting.is_none() && lights::can_take_light(l) {
                let pictures = self.environment_pictures(s, &frames, lit_at);
                let packs = self.packs.clone();
                let mut on = None;
                let mut thrown = |by: &lights::Cast| {
                    let c = &s.layers[by.layer];
                    if !c.casts_its_effects() {
                        return self.silhouette_then(s, &frames, by.layer, by.frame - c.start, by.softness);
                    }
                    let on = on.get_or_insert_with(|| self.grounds(s, &frames, (lit_at, center), (width, height)));
                    self.thrown(s, &frames, by, on)
                };
                lighting = Some(Arc::new(lights::scene_lighting(s, &frames, (lit_at, center), &packs, &mut thrown, &pictures)));
            }
            if !late && cover::ended(l, s.fps, t) {
                continue;
            }
            let opacity = frames.value(i, slot::OPACITY as i32, t).clamp(0.0, 1.0);
            let blended = blend::of(l.blend_mode.as_bytes());
            let reveals = blended == blend::Mode::Qt(BlendMode::DestinationIn);
            if opacity <= 0.0 && !late {
                // Reveal Below with nothing of it to be seen keeps nothing
                // beneath it, as it keeps less and less on the way there.
                if reveals && isolate != Some(i) {
                    if let Some(pending) = self.sheets.as_mut() {
                        pending.clear();
                    }
                    canvas.data_mut().fill(0);
                    laid = (!staging).then_some([0, 0, width, height]);
                    if let Some(acts) = self.stage.as_mut() {
                        acts.clear();
                        self.notes.clear();
                        laid_known = true;
                    }
                }
                continue;
            }
            // Drawn on its own, a layer is laid as it is: its blend is for
            // the pass that lays it on what lies beneath. (A group blends
            // either way, as the Qt program draws one.)
            let mut mode = if isolate == Some(i) && l.kind != "group" { blend::NORMAL } else { blended };
            // Particles set to Add are laid added onto what is beneath, as
            // drawStates lays their picture.
            if l.kind == "particles" && mode == blend::NORMAL {
                mode = shutter::laid_as(l);
            }
            // Time Trails: the layer drawn alone as it stood at earlier times,
            // laid under it, the oldest first; not before it begins nor after
            // it ends. A track matte cuts them where it stands now, as it cuts
            // the layer itself: After Effects has its Echo under the matte too.
            if isolate.is_none() && l.kind != "group" && !reveals {
                if let Some(trails) = time_trails(&self.packs, l, &frames, i, t) {
                    let shape = matte_source(s, i).map(|m| {
                        let mut shape = self.clear_picture(width, height);
                        match if blurs { self.moments_of(s, &frames, m, center, width, height) } else { 0 } {
                            0 => self.paint(&mut shape, s, pass_frame, Some(m), center),
                            shifts => drop(self.paint_blurred(&mut shape, s, m, shifts, center)),
                        }
                        shape
                    });
                    let mode = match trails.mode {
                        1 => blend::Mode::Qt(BlendMode::Plus),
                        2 => blend::Mode::Qt(BlendMode::Screen),
                        _ => blended,
                    };
                    self.flush_sheets(canvas);
                    for k in (1..=trails.copies).rev() {
                        let back = f64::from(k) * trails.spacing;
                        let (at, mid) = (pass_frame - back, center - back);
                        let strength = trails.opacity * (1.0 - trails.fade).powf(f64::from(k - 1));
                        if mid < l.start || mid >= l.start + l.duration || strength < 1.0 / 512.0 {
                            continue;
                        }
                        let mut copy = self.clear_picture(width, height);
                        self.paint(&mut copy, s, at, Some(i), mid);
                        if let Some(shape) = &shape {
                            cut_by_matte(&mut copy, shape, l.track_matte_inverted);
                        }
                        if staging {
                            self.stage_canvas(canvas, &mut laid, &mut laid_known);
                            self.stage_part(&mut copy, None, strength as f32, mode);
                            self.give_back(copy, false);
                            continue;
                        }
                        if let Some(b) = blend::lay_at(canvas, &mut copy, strength as f32, mode) {
                            laid = Some(lay::union(laid, b));
                        }
                        canvas_clear = false;
                        self.give_back(copy, true);
                    }
                    if let Some(shape) = shape {
                        self.give_back(shape, true);
                    }
                    self.hint = None;
                }
            }
            // Shaped by its track matte: the layer and the matte each drawn on
            // their own, the layer cut by the matte's alpha (or what is left of
            // it) and laid with its blend (engine.cpp's matte pass).
            if isolate.is_none() {
                if let Some(m) = matte_source(s, i) {
                    // Both on the move, they are cut at every sample; one alone
                    // is blurred by itself and cut once.
                    let (moves, shifts) = if blurs { (self.moments_of(s, &frames, i, center, width, height), self.moments_of(s, &frames, m, center, width, height)) } else { (0, 0) };
                    // On the stage all of that is one act of the card's.
                    if let Some(act) = if staging { self.matted(s, (i, m), (moves, shifts), pass_frame, center, (width, height), blended) } else { None } {
                        self.stage_canvas(canvas, &mut laid, &mut laid_known);
                        self.stage_act(act);
                        continue;
                    }
                    let changed = if moves > 0 && shifts > 0 {
                        self.flush_sheets(canvas);
                        self.stage_canvas(canvas, &mut laid, &mut laid_known);
                        match drawn_for(slot_at, moves.max(shifts), &mut timing) {
                            Some(drawn) => self.lay_drawn(canvas, drawn, moves.max(shifts), blended),
                            None => self.average(canvas, s, &shutter::What::Matted { owner: i, matte: m }, moves.max(shifts), center, blended, staging),
                        }
                    } else {
                        let mut owner = self.clear_picture(width, height);
                        let within = if moves + shifts > 0 {
                            let within = self.paint_blurred(&mut owner, s, i, moves, center);
                            let mut shape = self.clear_picture(width, height);
                            self.paint_blurred(&mut shape, s, m, shifts, center);
                            cut_by_matte(&mut owner, &shape, l.track_matte_inverted);
                            self.give_back(shape, true);
                            within
                        } else {
                            self.paint_matted(&mut owner, s, i, m, pass_frame, center)
                        };
                        self.flush_sheets(canvas);
                        let changed = if staging {
                            self.stage_canvas(canvas, &mut laid, &mut laid_known);
                            self.stage_part(&mut owner, within, 1.0, blended);
                            None
                        } else {
                            blend::lay_within(canvas, &mut owner, within, 1.0, blended, None)
                        };
                        self.give_back(owner, false);
                        changed
                    };
                    if let Some(b) = changed {
                        laid = Some(lay::union(laid, b));
                    }
                    canvas_clear = false;
                    continue;
                }
            }
            // A Repeater's copies that stand in rows or run late, all at once
            // (field.rs): over the whole shutter, or at the moment asked for.
            let pass = || field::Pass { size: (width, height), view, light: lighting.clone(), staging };
            let field = repeat::makes_a_field(l).then(pass);
            // One whose effect tells what it draws, as one copy.
            let field = field.or_else(|| (isolate.is_none() && self.told_alone(s, i, center, (width, height))).then(pass));
            if let Some(pass) = field.as_ref().filter(|_| isolate.is_none()) {
                let at_once = blurs || (pass_frame == center && self.field(s, i, center, (width, height)).moments().0 == 0);
                if let Some(acts) = if at_once { self.field_acts(s, i, center, pass, mode) } else { None } {
                    self.flush_sheets(canvas);
                    self.stage_canvas(canvas, &mut laid, &mut laid_known);
                    if staging {
                        acts.into_iter().for_each(|act| self.stage_act(act));
                    } else if let Some(b) = staged::here(canvas, acts) {
                        laid = Some(lay::union(laid, b));
                        canvas_clear = false;
                    }
                    continue;
                }
            }
            // Blurred across the shutter: drawn on its own at every sample and
            // the samples averaged, each blended with what lies beneath first
            // when it has a blend mode (shutter.rs). The rest went in runs.
            if blurs && l.motion_blur && !matches!(l.kind.as_bytes(), b"group" | b"effect") {
                let samples = self.blur_samples(l, s, &frames, i, t, center, width, height);
                if samples > 0 {
                    self.flush_sheets(canvas);
                    self.stage_canvas(canvas, &mut laid, &mut laid_known);
                    let changed = match drawn_for(slot_at, samples, &mut timing) {
                        Some(drawn) => self.lay_drawn(canvas, drawn, samples, shutter::laid_as(l)),
                        None => self.average(canvas, s, &shutter::What::One(i), samples, center, shutter::laid_as(l), staging),
                    };
                    if let Some(b) = changed {
                        laid = Some(lay::union(laid, b));
                    }
                    canvas_clear = false;
                    continue;
                }
            }
            // Any other blend mode: the layer flattened on its own first, then
            // combined with what lies beneath as one picture. Blending every
            // copy, stroke and glyph separately would let it blend with itself.
            if blended != blend::NORMAL && isolate != Some(i) && l.kind != "group" && l.kind != "effect" {
                if staging {
                    let places = self.noted_alone(s, pass_frame, i, center, (width, height));
                    self.stage_canvas(canvas, &mut laid, &mut laid_known);
                    self.stage_act(staged::Act::new(vec![places], 1, blended));
                    continue;
                }
                let mut flat = self.clear_picture(width, height);
                self.last_laid = None;
                self.paint(&mut flat, s, pass_frame, Some(i), center);
                let within = self.last_laid.take();
                self.flush_sheets(canvas);
                if let Some(b) = blend::lay_within(canvas, &mut flat, within, 1.0, blended, None) {
                    laid = Some(lay::union(laid, b));
                    canvas_clear = false;
                }
                self.give_back(flat, false);
                continue;
            }
            // One by one where they are not to be had at once, those that run late:
            // each as the layer was then.
            let copies = field.as_ref().and_then(|pass| self.field_places(s, i, (pass_frame, center), pass)).map(|places| vec![places]);
            let copies = copies.or_else(|| {
                let lit = lighting.as_ref().filter(|_| l.kind != "group");
                late.then(|| self.late_copies(s, i, (pass_frame, center), (width, height), lit, mode != blend::NORMAL))
            });
            if let Some(copies) = copies {
                for places in copies {
                    if mode == blend::NORMAL && noting {
                        self.note_canvas(canvas, &mut laid, &mut laid_known);
                        self.notes.extend(places);
                        continue;
                    }
                    self.flush_sheets(canvas);
                    if staging {
                        self.stage_canvas(canvas, &mut laid, &mut laid_known);
                        self.stage_act(staged::Act::new(vec![places], 1, mode));
                        continue;
                    }
                    if let Some(b) = self.lay_noted(canvas, places, mode) {
                        laid = Some(lay::union(laid, b));
                    }
                    canvas_clear = false;
                }
                continue;
            }
            // The camera's Depth of Field: over the layer as its effects leave
            // it (out_of_focus), as After Effects has it, and as it is at the
            // frame. (The C++ added it to the layer's own blur, before the
            // packs' effects: each ran again as the camera moved.)
            let focus = depth_of_field_blur(l, s, &frames, i, l.start + still);
            // A hidden blur, glow or shadow left out (paintComposition's
            // `adjusted`).
            let adjusted = without_hidden(l);
            let l: &Layer = adjusted.as_ref().unwrap_or(l);
            if l.kind == "group" {
                self.flush_sheets(canvas);
                self.stage_canvas(canvas, &mut laid, &mut laid_known);
                self.kept_within = walk.as_ref().map(|walk| walk.pass.clone());
                if let Some(b) = self.draw_group(canvas, s, &frames, l, i, (t, look, focus), pass_frame, center, view, &view_t, opacity, mode) {
                    laid = Some(lay::union(laid, b));
                }
                canvas_clear = false;
                continue;
            }
            let placed = frames.world_transform(i, frame);
            if l.kind == "effect" {
                // An Effect Layer works on what is beneath it.
                self.flush_sheets(canvas);
                self.stage_canvas(canvas, &mut laid, &mut laid_known);
                let under = Under { l, s, frames: &frames, li: i, t, placed: &placed, view_t: &view_t, view, opacity };
                if self.effect_layer_staged(&under, (width, height)) {
                    continue;
                }
                self.realise(canvas);
                self.apply_effect_layer(canvas, &under);
                laid_known = false;
                canvas_clear = false;
                continue;
            }
            // A 3D model (model3d.h): its triangles seen through the camera,
            // the nearer covering the farther, lit by the Main's lights or by
            // its own. Like particles in depth it is not a picture on a
            // plane: no pixel effects, masks or repeater.
            if l.kind == "model" {
                if dirty {
                    if let Some(b) = lay::drawn_box(layer) {
                        lay::clear_box(layer, b);
                    }
                }
                dirty = false;
                let lit = lighting.as_deref().filter(|_| lights::can_take_light(l));
                if let Some(drawn) = model::draw::draw(layer, &frames, i, t, &view_t, lit) {
                    let hint = Some(drawn).filter(|_| self.trust_boxes);
                    self.flush_sheets(canvas);
                    if staging && mode != blend::NORMAL {
                        self.stage_canvas(canvas, &mut laid, &mut laid_known);
                        self.stage_part(layer, hint, opacity as f32, mode);
                        continue;
                    }
                    if let Some(b) = blend::lay_within(canvas, layer, hint, opacity as f32, mode, None) {
                        laid = Some(lay::union(laid, b));
                    }
                    canvas_clear = false;
                }
                continue;
            }
            let main = main_transform(l);
            // Showing only the shadows on it, with no light to throw one: nothing.
            let shows = lights::shows(l);
            let shadows_only = shows != Shows::Lit;
            if shadows_only && lights::can_take_light(l) && lighting.is_none() {
                continue;
            }
            // Picture Projection: a picture cast onto it from a camera, laid
            // on its face before any light or fog falls on it.
            let cast = if !shadows_only && self.scouts.is_none() && projection::can_show(l) && !l.projection().picture.is_empty() {
                self.picture_cast(s, &frames, l, l.start + t)
            } else {
                None
            };
            // Each copy of a Repeater drawn on its own, the first lowest.
            // 3D Extrude: its outline, once for every copy.
            let depth = if shadows_only || self.scouts.is_some() { 0.0 } else { extrude::depth(l, &frames, i, t) };
            let pieces = if depth > 0.0 { self.extrude_pieces(l, s, &frames, i, t) } else { Vec::new() };
            let centre = if depth > 0.0 { self.layer_bounds(l, s, &frames, i, t).center() } else { (0.0, 0.0) };
            let mut smear: Option<Vec<f64>> = None;
            // Its outline for the card, once for every copy.
            let mut shape_of_all: Option<Option<outlines::Shape>> = None;
            for copy in repeater_range(l) {
                let placed = if !l.repeater_enabled {
                    placed.clone()
                } else if l.three_d {
                    project_repeater_copy(s, &frames, l, i, frame, copy)
                } else {
                    repeater_transform(l, copy).then(&placed)
                };
                let world = main.then(&placed);
                let painter = placed.then(&view_t);
                // Its walls under its face; seen from behind, over it, and
                // the back capped.
                let walls = (!pieces.is_empty()).then(|| {
                    let model = repeater_copy_world(&frames, l, i, frame, copy);
                    let behind = !extrude::front_faces_camera(&frames, &model, frame, centre);
                    extrude::Walls { l, s, frames: &frames, li: i, frame, model, depth, view, opacity, back_cap: behind, centre }
                });
                if let Some(w) = walls.as_ref().filter(|w| !w.back_cap) {
                    self.flush_sheets(canvas);
                    extrude::draw_walls(canvas, w, &pieces, lighting.as_deref().filter(|_| lights::can_take_light(l)));
                    laid_known = false;
                    canvas_clear = false;
                }
                self.hint = None;
                let hosted = host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some());
                let mut through = raster::needs_raster(l, painter.is_affine(), &self.packs) || hosted || masks::has_feathered(l) || focus > 0.0;
                if through && smear.is_none() {
                    smear = Some(self.smeared_at(l, s, &frames, i, t, center, width, height));
                }
                // Where it lies as its effects are read, at the frame itself: for
                // one shown another layer from there, and for the part of it
                // that is drawn, the same all through the shutter.
                let seen = (look != t && (through || l.three_d)).then(|| {
                    let there = if l.three_d && l.repeater_enabled {
                        project_repeater_copy(s, &frames, l, i, l.start + look, copy)
                    } else {
                        let there = frames.world_transform(i, l.start + look);
                        if l.repeater_enabled { repeater_transform(l, copy).then(&there) } else { there }
                    };
                    there.then(&view_t)
                });
                if l.three_d && !through {
                    // Drawn point by point through the camera: not where none
                    // of it shows, and where it passes the camera through a
                    // picture instead -- points behind the camera would come
                    // out before it, turned about. (A picture or footage is
                    // read back through the projection as it is.)
                    let room = l.stroke_width.max(0.0) + 12.0;
                    let own = raster::map_rect(&main, self.layer_bounds(l, s, &frames, i, t)).adjusted(-room, -room, room, room);
                    match raster::shown_in(&painter, own, whole) {
                        Some(shown) => through = !shown.in_front && !matches!(l.kind.as_bytes(), b"image" | b"video"),
                        None => {
                            if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                                self.flush_sheets(canvas);
                                self.draw_back_solid(canvas, w, &pieces, lighting.as_deref().filter(|_| lights::can_take_light(l)), pass_frame, center);
                                laid_known = false;
                                canvas_clear = false;
                            }
                            continue;
                        }
                    }
                }
                // (Its picture is all that is asked for: the same one for every copy.)
                if self.scouts.is_some() {
                    if through {
                        let job = Job { l, s, frames: &frames, li: i, t, look, main: &main, world: &world, painter: &painter, seen: seen.as_ref().unwrap_or(&painter), focus, smear: smear.as_deref().unwrap_or(&[]), view, animated, opacity, whole };
                        self.draw_through_picture(layer, &job);
                        self.unseen = false;
                    }
                    break;
                }
                // Drawn straight, a faded layer's fill and stroke are faded
                // each by itself, and the whole is then laid as it is.
                let straight = !through && opacity < 1.0 && !l.three_d && !l.particles_on && matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text");
                let faded = straight.then(|| inked(l, opacity));
                let laid_opacity = if straight { 1.0 } else { opacity };
                // Its masks as the painter's clip, unless they feathered it already.
                let clip = if masks::has_feathered(l) { None } else { self.hard_mask(l, s, &frames, i, t, &placed, view, width, height) };
                // A layer that only lays a picture over what is there --
                // Normal, whole, flat, nothing cast, lit or fogged on it after
                // it is drawn, no mask to clip it -- has its picture laid
                // straight onto the frame instead of onto a clear one that is
                // then laid and cleared: the same sums, rounded as closely
                // (lay.rs's straight_onto_the_frame tests). A picture only:
                // tiny-skia's own blending onto what is there rounds less
                // closely, so shapes and letters drawn by it (and a halo's
                // layer drawn over its halo) still go the long way.
                let picture_only = if through {
                    l.glow == 0.0 && l.shadow == 0.0
                } else {
                    matches!(l.kind.as_bytes(), b"image" | b"video")
                };
                // A moment of the shutter: a picture put somewhere and a shape are
                // noted, to be laid with the other moments' a few rows at a time;
                // so is, as one more picture, what the pass drew beneath them.
                // (Lit, it is where the card lays it that the light falls on it.)
                let lit = lighting.as_ref().filter(|_| lights::can_take_light(l));
                let lit_there = lit.filter(|lighting| noting && mode == blend::NORMAL && staged::on() && lighting.for_the_card());
                let fogged = fog.any() && fog::can_take(l) && shows != Shows::Shadows;
                // What is laid on the card in the light and the fog, faded; none
                // where only shadows on it would show, and none can.
                let in_the_light = |opacity: f64| {
                    let world3 = repeater_copy_world(&frames, l, i, frame, copy);
                    let of = |which: usize| (frames.value(i, which as i32, t).clamp(0.0, 100.0) / 100.0) as f32;
                    let light = lit.and_then(|lighting| lights::OnPlane::new(&painter, &world3, lighting, (of(slot::SURFACE_SHINE), of(slot::SURFACE_GLOSS)), i as i32, shows));
                    let mist = if fogged { fog::OnPlane::new(&painter, &world3, &fog) } else { None };
                    (light.is_some() || !shadows_only).then(|| lay::Dress::new(mist, opacity as f32).lit(light))
                };
                // (An extruded one's walls are a part of the canvas under its face,
                // or over it: the face is the card's to lay, where it lays any.)
                let notes = noting
                    && mode == blend::NORMAL
                    && clip.is_none()
                    && cast.is_none()
                    && (walls.is_none() || staged::on())
                    && if lit.is_some() { lit_there.is_some() } else { !shadows_only }
                    && !l.particles_on
                    && matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image" | b"video");
                if notes {
                    let noted = 'face: {
                        let mist = if fogged && lit.is_none() { fog::OnPlane::new(&painter, &repeater_copy_world(&frames, l, i, frame, copy), &fog) } else { None };
                        // All its moment lays, it is faded as it is summed.
                        let alone = self.defer_fade && mist.is_none() && lit.is_none() && walls.is_none();
                        let fade = if alone { lay::opacity_byte(laid_opacity as f32) } else { 255 };
                        let dress = if lit.is_some() {
                            let Some(dress) = in_the_light(laid_opacity) else { break 'face true };
                            Some(dress)
                        } else {
                            (!alone && (mist.is_some() || laid_opacity < 1.0)).then(|| lay::Dress::new(mist, laid_opacity as f32))
                        };
                        let is_shape = matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon");
                        if !through && is_shape && staged::on() {
                            let shape = shape_of_all.get_or_insert_with(|| outlines::Shape::of(l, &frames, i, t));
                            let Some(shape) = shape else { break 'face true };
                            match shape.put(faded.as_ref(), &Placed { world: &world, view }, (width, height)) {
                                outlines::Put::There(laid_there, b) => {
                                    self.note_canvas(canvas, &mut laid, &mut laid_known);
                                    self.notes.push(places::Place { thing: places::Thing::Laid(laid_there, b), dress, fade });
                                    break 'face true;
                                }
                                outlines::Put::Nothing => break 'face true,
                                // (Drawn here, and what it drew noted.)
                                outlines::Put::Not => {}
                            }
                        } else if !through && is_shape {
                            let Some(shape) = shapes::prepare(faded.as_ref().unwrap_or(l), &frames, i, t, &Placed { world: &world, view }) else { break 'face true };
                            if let Some(b) = shape.by_rows(width, height) {
                                if b[2] > b[0] && b[3] > b[1] {
                                    self.note_canvas(canvas, &mut laid, &mut laid_known);
                                    self.notes.push(places::Place { thing: places::Thing::Shape(Box::new(shape), b), dress, fade });
                                }
                                break 'face true;
                            }
                        } else if picture_only || through {
                            self.note_canvas(canvas, &mut laid, &mut laid_known);
                            if std::mem::take(&mut dirty) {
                                if let Some(b) = lay::drawn_box(layer) {
                                    lay::clear_box(layer, b);
                                }
                            }
                            let before = self.notes.len();
                            (self.dress, self.note_here) = (dress, true);
                            let drew = if through {
                                let job = Job { l, s, frames: &frames, li: i, t, look, main: &main, world: &world, painter: &painter, seen: seen.as_ref().unwrap_or(&painter), focus, smear: smear.as_deref().unwrap_or(&[]), view, animated, opacity, whole };
                                self.draw_through_picture(layer, &job)
                            } else {
                                self.draw_layer(layer, l, s, &frames, i, t, &world, view)
                            };
                            (self.note_here, self.unseen) = (false, false);
                            let dress = self.dress.take();
                            if self.notes.len() == before && drew {
                                // Drawn after all: too large a picture to be made.
                                if let Some((b, own)) = lay::drawn_box(layer).and_then(|b| Some((b, lay::cut_box(layer, b)?))) {
                                    self.notes_cut += own.data().len();
                                    self.notes.push(places::Place { dress, ..places::Place::part(own, (b[0], b[1])) });
                                }
                            }
                            if let Some(place) = self.notes.get_mut(before) {
                                place.fade = fade;
                            }
                            break 'face true;
                        }
                        false
                    };
                    if noted {
                        if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                            self.flush_sheets(canvas);
                            self.draw_back_solid(canvas, w, &pieces, lit.map(|lighting| &**lighting), pass_frame, center);
                            laid_known = false;
                            canvas_clear = false;
                        }
                        continue;
                    }
                }
                // (Faded, a picture is drawn apart and faded.)
                let waits = self.sheets.as_ref().is_some_and(sheets::Gathered::wait);
                let sheet_way = picture_only
                    && through
                    && waits
                    && laid_opacity >= 1.0
                    && mode == blend::NORMAL
                    && painter.is_affine()
                    && matches!(read_of(l), tiny_skia::FilterQuality::Bilinear | tiny_skia::FilterQuality::Nearest)
                    && clip.is_none()
                    && cast.is_none()
                    && walls.is_none()
                    && !(lighting.is_some() && lights::can_take_light(l))
                    && !(fog.any() && fog::can_take(l) && !shadows_only)
                    && !l.three_d
                    && !l.particles_on;
                // (A picture read as it is, an image's or a video's, is laid
                // at once here, whatever waits laid first: drawn apart it
                // would be copied twice.)
                let direct = picture_only
                    && (!waits || !through)
                    && !canvas_clear
                    && mode == blend::NORMAL
                    && laid_opacity >= 1.0
                    && painter.is_affine()
                    && matches!(read_of(l), tiny_skia::FilterQuality::Bilinear | tiny_skia::FilterQuality::Nearest)
                    && clip.is_none()
                    && cast.is_none()
                    && walls.is_none()
                    && !(lighting.is_some() && lights::can_take_light(l))
                    && !(fog.any() && fog::can_take(l) && !shadows_only)
                    && !l.three_d
                    && !l.particles_on
                    && matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image" | b"video");
                if direct {
                    self.flush_sheets(canvas);
                    let drew = if through {
                        let job = Job { l, s, frames: &frames, li: i, t, look, main: &main, world: &world, painter: &painter, seen: seen.as_ref().unwrap_or(&painter), focus, smear: smear.as_deref().unwrap_or(&[]), view, animated, opacity, whole };
                        self.draw_through_picture(canvas, &job)
                    } else {
                        self.draw_layer(canvas, faded.as_ref().unwrap_or(l), s, &frames, i, t, &world, view)
                    };
                    if drew {
                        match self.hint.take().filter(|_| self.trust_boxes) {
                            Some(b) => laid = Some(lay::union(laid, on_canvas(b))),
                            None => laid_known = false,
                        }
                    }
                    continue;
                }
                // Fogged, faded or seen in perspective, its picture is laid at
                // once as well, dressed on the way.
                let dressed = self.dresses
                    && picture_only
                    && !waits
                    && (fogged || !canvas_clear)
                    && mode == blend::NORMAL
                    && matches!(read_of(l), tiny_skia::FilterQuality::Bilinear | tiny_skia::FilterQuality::Nearest)
                    && clip.is_none()
                    && cast.is_none()
                    && walls.is_none()
                    && !(lighting.is_some() && lights::can_take_light(l))
                    && !l.particles_on
                    && matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image" | b"video");
                if dressed {
                    self.flush_sheets(canvas);
                    let mist = if fogged { fog::OnPlane::new(&painter, &repeater_copy_world(&frames, l, i, frame, copy), &fog) } else { None };
                    self.dress = Some(lay::Dress::new(mist, laid_opacity as f32));
                    let drew = if through {
                        let job = Job { l, s, frames: &frames, li: i, t, look, main: &main, world: &world, painter: &painter, seen: seen.as_ref().unwrap_or(&painter), focus, smear: smear.as_deref().unwrap_or(&[]), view, animated, opacity, whole };
                        self.draw_through_picture(canvas, &job)
                    } else {
                        self.draw_layer(canvas, l, s, &frames, i, t, &world, view)
                    };
                    self.dress = None;
                    self.unseen = false;
                    if drew {
                        match self.hint.take().filter(|_| self.trust_boxes) {
                            Some(b) => laid = Some(lay::union(laid, on_canvas(b))),
                            None => laid_known = false,
                        }
                        canvas_clear = false;
                    }
                    continue;
                }
                // A shape in solid colours, small enough to be drawn in one
                // strip: made ready here and drawn apart, with the frame's
                // other shapes at once, when the sheets are laid -- the same
                // pixels (bands.rs's in_its_own_box test).
                let plain = mode == blend::NORMAL
                    && laid_opacity >= 1.0
                    && painter.is_affine()
                    && clip.is_none()
                    && cast.is_none()
                    && walls.is_none()
                    && !(lighting.is_some() && lights::can_take_light(l))
                    && !(fog.any() && fog::can_take(l) && !shadows_only)
                    && !l.three_d
                    && !l.particles_on;
                // One that is not so (large, or in a gradient) is drawn below,
                // as it is made ready here.
                let mut ready = None;
                if plain && !through && self.sheets.is_some() && matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon") {
                    let at = Placed { world: &world, view };
                    // (Nothing to draw, or nothing of it within the frame:
                    // on to the next layer.)
                    let Some(shape) = shapes::prepare(faded.as_ref().unwrap_or(l), &frames, i, t, &at) else { continue };
                    match shape.apart(width, height) {
                        Some(b) => {
                            if b[2] > b[0] && b[3] > b[1] {
                                self.gather(canvas, sheets::Pending { pixels: sheets::Pixels::Shape(Box::new(shape), b), way: sheets::Way::Put(b[0] as i32, b[1] as i32), opacity: 1.0 });
                                laid = Some(lay::union(laid, b));
                                laid_known &= self.trust_boxes;
                                canvas_clear = false;
                            }
                            continue;
                        }
                        None => ready = Some(shape),
                    }
                }
                if dirty {
                    if let Some(b) = lay::drawn_box(layer) {
                        lay::clear_box(layer, b);
                    }
                }
                dirty = true;
                if sheet_way && self.sheets.is_some() {
                    self.sheet_target = layer as *const Pixmap as usize;
                    self.sheet_opacity = laid_opacity as f32;
                    self.sheeted = false;
                }
                let drew = if let Some(shape) = &ready {
                    let (drew, area) = shapes::draw_prepared(layer, faded.as_ref().unwrap_or(l), &frames, i, t, shape);
                    self.hint = area;
                    drew
                } else if through {
                    let job = Job { l, s, frames: &frames, li: i, t, look, main: &main, world: &world, painter: &painter, seen: seen.as_ref().unwrap_or(&painter), focus, smear: smear.as_deref().unwrap_or(&[]), view, animated, opacity, whole };
                    self.draw_through_picture(layer, &job)
                } else {
                    self.draw_layer(layer, faded.as_ref().unwrap_or(l), s, &frames, i, t, &world, view)
                };
                self.sheet_target = 0;
                if drew && std::mem::take(&mut self.sheeted) {
                    // Its picture went to the sheets as it is: nothing drawn
                    // here to lay, and the picture to draw in still clear.
                    dirty = false;
                    match self.hint.take().filter(|_| self.trust_boxes) {
                        Some(b) => laid = Some(lay::union(laid, on_canvas(b))),
                        None => laid_known = false,
                    }
                    canvas_clear = false;
                    self.flush_when_full(canvas);
                    continue;
                }
                if !drew {
                    // (Nothing of it shows: the picture to draw in is still clear.)
                    dirty &= !std::mem::take(&mut self.unseen);
                    if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                        self.flush_sheets(canvas);
                        self.draw_back_solid(canvas, w, &pieces, lighting.as_deref().filter(|_| lights::can_take_light(l)), pass_frame, center);
                        laid_known = false;
                        canvas_clear = false;
                    }
                    continue;
                }
                // Where it drew, when its drawing knows.
                let mut hint = self.hint.take().filter(|_| self.trust_boxes);
                if let Some(cast) = cast.as_ref() {
                    let world3 = repeater_copy_world(&frames, l, i, frame, copy);
                    projection::cast_onto(layer, &painter, &world3, cast);
                    hint = None;
                }
                let part = |hint: Option<[u32; 4]>, layer: &Pixmap| match hint {
                    Some(b) => Some(on_canvas(b)).filter(|b| b[2] > b[0] && b[3] > b[1]),
                    None => lay::drawn_box(layer),
                };
                // Lit as the card lays it: what was drawn (its masks' clip taken
                // in first) noted, and the light with it.
                if lit_there.is_some() {
                    let own = in_the_light(laid_opacity).zip(part(hint, layer)).and_then(|(dress, b)| {
                        lay::fade_box(layer, b, 1.0, clip.as_ref());
                        Some(places::Place { dress: Some(dress), ..places::Place::part(lay::cut_box(layer, b)?, (b[0], b[1])) })
                    });
                    if let Some(place) = own {
                        self.note_canvas(canvas, &mut laid, &mut laid_known);
                        self.notes.push(place);
                        // (All that was drawn is in it.)
                        dirty = false;
                    }
                    if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                        self.flush_sheets(canvas);
                        self.draw_back_solid(canvas, w, &pieces, lit.map(|lighting| &**lighting), pass_frame, center);
                        laid_known = false;
                        canvas_clear = false;
                    }
                    continue;
                }
                // Lit where it lies, as lightLayerImage lights its face.
                if let Some(lighting) = lighting.as_deref().filter(|_| lights::can_take_light(l)) {
                    let shine = (frames.value(i, slot::SURFACE_SHINE as i32, t).clamp(0.0, 100.0) / 100.0) as f32;
                    let gloss = (frames.value(i, slot::SURFACE_GLOSS as i32, t).clamp(0.0, 100.0) / 100.0) as f32;
                    let world3 = repeater_copy_world(&frames, l, i, frame, copy);
                    let at = part(hint, layer);
                    hint = Some(at.unwrap_or([0; 4]));
                    if let Some(at) = at {
                        lights::light_picture(layer, at, &painter, &world3, lighting, shine, gloss, i as i32, shows);
                    }
                }
                // In the camera's Depth Fog, after the light.
                if fogged {
                    let world3 = repeater_copy_world(&frames, l, i, frame, copy);
                    fog::fog_picture(layer, &painter, &world3, &fog, hint.map(|b| b.map(|v| v as i32)));
                }
                let waits = self.sheets.as_ref().is_some_and(|g| mode == blend::NORMAL && g.wait()) && {
                    // (Its box, looked for here once.)
                    let b = part(hint, layer);
                    hint = Some(b.unwrap_or([0; 4]));
                    b.is_none_or(|b| self.sheets.as_ref().is_some_and(|g| g.wait_for_part(b)))
                };
                if waits {
                    // Laid with the sheets: the part it drew in cut out (its
                    // masks' clip taken in first) and gathered with the rest.
                    if let Some(b) = part(hint, layer) {
                        // Its masks' clip and its opacity taken in together, as
                        // laying it here always did; without a clip the opacity
                        // goes with the sheet (in floats on the card).
                        let opacity = if clip.is_some() {
                            lay::fade_box(layer, b, laid_opacity as f32, clip.as_ref());
                            1.0
                        } else {
                            laid_opacity as f32
                        };
                        if let Some(own) = lay::cut_box(layer, b) {
                            self.gather(canvas, sheets::Pending { pixels: sheets::Pixels::Own(own), way: sheets::Way::Put(b[0] as i32, b[1] as i32), opacity });
                        }
                        laid = Some(lay::union(laid, b));
                        canvas_clear = false;
                    }
                    dirty = false;
                    if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                        self.flush_sheets(canvas);
                        self.draw_back_solid(canvas, w, &pieces, lighting.as_deref().filter(|_| lights::can_take_light(l)), pass_frame, center);
                        laid_known = false;
                    }
                    continue;
                }
                // Laid here: whatever waits goes first.
                self.flush_sheets(canvas);
                if staging && mode != blend::NORMAL {
                    let b = part(hint, layer);
                    if let (Some(b), Some(_)) = (b, clip.as_ref()) {
                        lay::fade_box(layer, b, 1.0, clip.as_ref());
                    }
                    self.stage_canvas(canvas, &mut laid, &mut laid_known);
                    self.stage_part(layer, Some(b.unwrap_or([0; 4])), laid_opacity as f32, mode);
                } else if canvas_clear {
                    // Onto a clear canvas any blend lays the layer as it is:
                    // faded, its picture becomes the canvas, and the canvas
                    // (clear) the picture for the next.
                    if let Some(b) = part(hint, layer) {
                        // A blurred layer's sample takes its opacity as it is
                        // summed, when its caller asks (one pass, not two).
                        if self.defer_fade && clip.is_none() {
                            self.defer_fade = false;
                            self.deferred_fade = Some(lay::opacity_byte(laid_opacity as f32));
                        } else {
                            lay::fade_box(layer, b, laid_opacity as f32, clip.as_ref());
                        }
                        std::mem::swap(canvas, layer);
                        laid = Some(lay::union(laid, b));
                        canvas_clear = false;
                    }
                } else if let Some(b) = blend::lay_within(canvas, layer, hint, laid_opacity as f32, mode, clip.as_ref()) {
                    // Laid where it drew, and left clear for the next.
                    laid = Some(lay::union(laid, b));
                }
                dirty = false;
                if let Some(w) = walls.as_ref().filter(|w| w.back_cap) {
                    self.draw_back_solid(canvas, w, &pieces, lighting.as_deref().filter(|_| lights::can_take_light(l)), pass_frame, center);
                    laid_known = false;
                    canvas_clear = false;
                }
            }
        }
        self.flush_sheets(canvas);
        if staging {
            self.stage_canvas(canvas, &mut laid, &mut laid_known);
            if let Some(walk) = walk.as_mut() {
                self.end_stretch(walk, canvas, &mut laid, &mut laid_known);
            }
            if !self.gave_up {
                if hold && self.stays() {
                    self.held = self.stage.as_mut().and_then(|acts| staged::hold(acts, (width, height)));
                }
                if self.held.is_none() {
                    laid = self.realise(canvas);
                }
            }
        } else if noting && !self.notes.is_empty() {
            self.note_canvas(canvas, &mut laid, &mut laid_known);
        }
        if staging {
            self.notes = outer_notes;
        }
        self.stage = outer_stage;
        self.sheets = outer_sheets;
        self.told_ahead = outer_told;
        self.sheet_target = outer_target;
        note(&mut self.layer_costs, &mut timing);
        self.volume_window = outer_window;
        self.looks_found.truncate(looks_found);
        self.last_laid = (laid_known && self.trust_boxes).then(|| on_canvas(laid.unwrap_or([0; 4])));
        dirty
    }

    /// sliceParticleVolumes: a 3D particle layer with depth cut into slices
    /// at the depths of the other 3D layers that draw now, each slice where
    /// its depth puts it among them, keeping the layer's own place in the
    /// stack wherever its depth allows. The order, and each entry's slice.
    fn slice_volumes(&mut self, s: &Scene, frames: &Frames, frame: f64, order: Vec<usize>) -> (Vec<usize>, Vec<(f64, f64)>) {
        let whole = (-1e300, 1e300);
        if !order.iter().any(|&i| particles::volume(&s.layers[i])) {
            let n = order.len();
            return (order, vec![whole; n]);
        }
        let mut base = Vec::new();
        let mut volumes = Vec::new();
        for &i in &order {
            if particles::volume(&s.layers[i]) {
                volumes.push((i, base.len()));
            } else {
                base.push(i);
            }
        }
        let depth_of = |i: usize| {
            let (view, _) = frames.camera_view(frame);
            f64::from(view.mul(&frames.world_matrix(i, frame)).map([0.0, 0.0, 0.0])[2])
        };
        // Every 3D layer that draws now, far to near.
        let mut walls: Vec<(f64, usize)> = Vec::new();
        for (k, &i) in base.iter().enumerate() {
            let o = &s.layers[i];
            if o.three_d && o.visible && frame >= o.start && frame < o.start + o.duration {
                walls.push((depth_of(i), k));
            }
        }
        walls.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut before_nearer = vec![base.len(); walls.len() + 1];
        for w in (0..walls.len()).rev() {
            before_nearer[w] = before_nearer[w + 1].min(walls[w].1);
        }
        struct Piece {
            before: usize,
            far: f64,
            layer: usize,
            window: (f64, f64),
        }
        let mut pieces: Vec<Piece> = Vec::new();
        for (layer, own) in volumes {
            let l = &s.layers[layer];
            let t = frame - l.start;
            let area = if particles::setting(l, "emitter") as i32 == 5 { self.layer_own_bounds(l, s, frames, layer, t) } else { Rect::NULL };
            let states = particles::states(l, s, frames, layer, t, area);
            let Some((nearest, farthest)) = particles::volume_depths(frames, layer, frame, &states) else {
                pieces.push(Piece { before: own, far: 1e300, layer, window: whole });
                continue;
            };
            let mut farther = 1e300;
            let mut after_farther = 0;
            for w in 0..=walls.len() {
                let nearer = if w < walls.len() { walls[w].0 } else { -1e300 };
                if farthest >= nearer && nearest < farther {
                    let lowest = after_farther;
                    let highest = lowest.max(before_nearer[w]);
                    pieces.push(Piece { before: own.clamp(lowest, highest), far: farther, layer, window: (nearer, farther) });
                }
                if w == walls.len() {
                    break;
                }
                farther = walls[w].0;
                after_farther = after_farther.max(walls[w].1 + 1);
            }
        }
        pieces.sort_by(|a, b| a.before.cmp(&b.before).then(b.far.partial_cmp(&a.far).unwrap_or(std::cmp::Ordering::Equal)));
        let (mut cut, mut cut_windows) = (Vec::new(), Vec::new());
        let mut next = 0;
        for k in 0..=base.len() {
            while next < pieces.len() && pieces[next].before == k {
                cut.push(pieces[next].layer);
                cut_windows.push(pieces[next].window);
                next += 1;
            }
            if k == base.len() {
                break;
            }
            cut.push(base[k]);
            cut_windows.push(whole);
        }
        (cut, cut_windows)
    }

    /// paintComposition's group branch: a group's layers drawn as a Main of
    /// their own and laid down whole. One fitted to its pixels is drawn over
    /// its box, the room its effects ask round it, and its own transform then
    /// lays it down; one not fitted is the size of the frame and stays where
    /// it stands. Its effects run on that picture either way. The box of the
    /// canvas that may have changed.
    #[allow(clippy::too_many_arguments)]
    fn draw_group(&mut self, canvas: &mut Pixmap, s: &Scene, frames: &Frames, l: &Layer, i: usize, (t, look, focus): (f64, f64, f64), pass_frame: f64, center: f64, view: Sk, view_t: &Transform, opacity: f64, mode: blend::Mode) -> Option<[u32; 4]> {
        let kept = self.kept_within.take();
        let sub = group_scene_seen(s, i);
        if sub.layers.is_empty() {
            return None;
        }
        let (width, height) = (canvas.width(), canvas.height());
        let fitted = group_is_fitted(l);
        // Where it goes while the shutter is open: its own picture, drawn once,
        // laid at each moment. (What moves in it blurs in it.)
        let samples = if self.motion_blur && s.motion_blur && fitted && shutter::group_blurs(l, &sub) { self.group_moments(l, s, frames, i, center, canvas.width(), canvas.height()) } else { 0 };
        // Where the group stands at the moment drawn: its own blur switch and
        // its Posterize Time hold its effects, not where it is (as the C++).
        let placed = frames.world_transform(i, pass_frame);
        let [bx, by, bw, bh] = l.group_box;
        let boxed = Rect::new(bx, by, bw, bh);
        // The picture's place in the frame's pixels: a fitted group's box
        // grown by what its effects reach, whatever of that the frame shows.
        let area = if fitted {
            let reach = self.packs.reach(l, frames, i, boxed);
            let room = (reach + (l.blur + l.glow + l.shadow) * 3.0 + 8.0 + effects::shadow_beyond(l)).ceil();
            let area = raster::map_rect(view_t, boxed.adjusted(-room, -room, room, room)).aligned();
            if area.is_empty() || area.w > 16384.0 || area.h > 16384.0 {
                return None;
            }
            area
        } else {
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height))
        };
        let mut inner = self.clear_picture(area.w as u32, area.h as u32);
        let outer = (self.sub_view, self.boxed_in);
        if fitted {
            self.sub_view = Some((view_t.m11(), view_t.m22(), view_t.dx() - area.x, view_t.dy() - area.y));
            self.boxed_in = true;
        }
        self.last_laid = None;
        // (Its layers have places of their own.)
        let looks = std::mem::take(&mut self.looks);
        let moments = self.moments.take();
        self.moments = moments.as_ref().map(|_| Arc::default());
        // Put together on the card, for a frame that is: it stays there.
        self.hold = self.stage.is_some();
        self.kept = kept.map(|kept| kept.within(&l.id));
        self.paint(&mut inner, &sub, pass_frame, None, center);
        self.hold = false;
        let mut held = self.held.take();
        (self.looks, self.moments) = (looks, moments);
        (self.sub_view, self.boxed_in) = outer;
        let mut within = self.last_laid.take();
        if group_has_effects(l) {
            // A fitted group's effects work on its box, their sizes in the
            // Main's pixels; an unfitted one's on the frame, in its pixels.
            let (effect_box, scale) = if fitted {
                let r = raster::map_rect(view_t, boxed);
                (Rect::new(r.x - area.x, r.y - area.y, r.w, r.h), view_t.m11().hypot(view_t.m12()))
            } else {
                (area, 1.0)
            };
            let hosts = host::host_effects();
            let chain = effects::Chain { packs: &self.packs, host: hosts.as_deref(), frames, li: i, t: look, fps: s.fps, linear_light: s.linear_light, source_at: None, other_layer: None, follow: None, read: self.input_depth > 0, boxed: &[], soft: None };
            if let Some(picture) = held.as_mut() {
                if let Some(effected) = effects::apply_over(picture, (0, 0), (picture.width(), picture.height()), l, effect_box, scale, &chain) {
                    *picture = effected;
                }
            } else if let Some(effected) = effects::apply(&mut inner, l, effect_box, scale, &chain) {
                inner = effected;
                // They may draw past what the layers did.
                within = None;
            }
        }
        if focus > 0.0 {
            let chain = effects::Chain { packs: &self.packs, host: None, frames, li: i, t: look, fps: s.fps, linear_light: s.linear_light, source_at: None, other_layer: None, follow: None, read: self.input_depth > 0, boxed: &[], soft: None };
            let across = view_t.m11().hypot(view_t.m12());
            if let Some(picture) = held.as_mut() {
                if let Some(blurred) = effects::apply_over(picture, (0, 0), (picture.width(), picture.height()), &lens(focus), area, across, &chain) {
                    *picture = blurred;
                }
            } else if let Some(blurred) = effects::apply(&mut inner, &lens(focus), area, across, &chain) {
                inner = blurred;
                within = None;
            }
        }
        let clip = self.hard_mask(l, s, frames, i, t, &placed, view, width, height);
        let staging = self.stage.is_some();
        // Where its pixels are read here after all.
        let read = |held: &mut Option<Arc<Still>>, inner: &mut Pixmap| {
            if let Some(picture) = held.take() {
                *inner = Arc::try_unwrap(picture).map_or_else(|kept| kept.pixels().clone(), Still::into_pixels);
            }
        };
        if staging && !fitted && !l.three_d && !l.repeater_enabled {
            if clip.is_some() {
                read(&mut held, &mut inner);
                lay::fade_box(&mut inner, [0, 0, width, height], 1.0, clip.as_ref());
            }
            let place = places::Place::whole(held.unwrap_or_else(|| Arc::new(inner.into())));
            self.stage_act(staged::Act::one(places::Place { dress: Some(lay::Dress::new(None, opacity as f32)), ..place }, mode));
            return None;
        }
        if !fitted && !l.three_d && !l.repeater_enabled {
            let laid = blend::lay_within(canvas, &mut inner, within, opacity as f32, mode, clip.as_ref());
            self.give_back(inner, within.is_none());
            return laid;
        }
        // The picture's pixels to the Main as the group stood unmoved, then
        // where its own transform -- or, in 3D, the camera -- puts that.
        let mut laid = None;
        let back = raster::inverted(view_t);
        if let Some(back) = back.as_ref().filter(|_| samples > 0) {
            let to_main = Transform::from_translate(area.x, area.y).then(back);
            let moments: Vec<f64> = (0..samples).map(|k| s.shutter_moment(center, k, samples)).collect();
            // One picture put elsewhere by each: laid at all of them at once.
            if self.places && clip.is_none() && !l.repeater_enabled && (staging || once::leaves(mode)) {
                let (picture, fade) = (held.unwrap_or_else(|| Arc::new(Still::from(inner))), lay::opacity_byte(opacity as f32));
                let size = (picture.width(), picture.height());
                let whole = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
                let mut noted = places::Noted::default();
                for &at in &moments {
                    let way = raster::Way::of(size, whole, &to_main.then(&frames.world_transform(i, at)).then(view_t));
                    let thing = places::Thing::Picture { picture: picture.clone(), way, quality: tiny_skia::FilterQuality::Bilinear };
                    noted.push(vec![places::Place { thing, dress: None, fade }]);
                }
                if staging {
                    self.stage_act(staged::Act::new(noted.taken(), samples, mode));
                    return None;
                }
                let laid = noted.lay_mean(canvas, samples, mode);
                drop(noted);
                if let Ok(inner) = Arc::try_unwrap(picture) {
                    self.give_back(inner.into_pixels(), true);
                }
                return laid;
            }
            read(&mut held, &mut inner);
            let whole = Rect::new(0.0, 0.0, f64::from(inner.width()), f64::from(inner.height()));
            // (Blended here, it needs what lies beneath.)
            let beneath = if mode == blend::NORMAL { None } else { self.realise(canvas) };
            // Laid at every moment: what is clear in it looked for once.
            let filled = filled::Filled::of(&inner).map(Arc::new);
            let mut masked = |me: &mut Renderer, at: f64| me.hard_mask(l, s, frames, i, t, &frames.world_transform(i, at), view, width, height);
            let mut place = |me: &mut Renderer, at: f64, copy: usize| {
                let repeat = if l.repeater_enabled { repeater_transform(l, repeater_range(l).start + copy) } else { Transform::identity() };
                let place = to_main.then(&frames.world_transform(i, at).then(&repeat)).then(view_t);
                let mut moved = me.clear_picture(width, height);
                let drawn = raster::draw_picture_over(&mut moved, &inner, whole, &place, tiny_skia::FilterQuality::Bilinear, &|| filled.clone(), None).filter(|_| me.trust_boxes);
                (moved, drawn)
            };
            laid = self.average_places(canvas, &moments, repeater_copies(l), opacity as f32, mode, &mut masked, &mut place);
            self.give_back(inner, true);
            return laid.map(|b| lay::union(beneath, b)).or(beneath);
        }
        let local = if l.three_d { placed.inverted() } else { None };
        // On the stage, one picture put where each copy goes.
        if clip.is_some() {
            read(&mut held, &mut inner);
        }
        let whole_picture = (staging && clip.is_none()).then(|| held.take().unwrap_or_else(|| Arc::new(Still::from(std::mem::replace(&mut inner, Pixmap::new(1, 1).expect("a pixel"))))));
        if staging && clip.is_some() && mode != blend::NORMAL {
            laid = self.realise(canvas);
        }
        if let Some(back) = back.filter(|_| !l.three_d || local.is_some()) {
            let to_main = Transform::from_translate(area.x, area.y).then(&back);
            let size = whole_picture.as_ref().map_or((inner.width(), inner.height()), |p| (p.width(), p.height()));
            let whole = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
            for copy in repeater_range(l) {
                let through = match &local {
                    Some(local) => {
                        let to = if l.repeater_enabled { project_repeater_copy(s, frames, l, i, pass_frame, copy) } else { placed.clone() };
                        local.then(&to)
                    }
                    None => {
                        let repeat = if l.repeater_enabled { repeater_transform(l, copy) } else { Transform::identity() };
                        if fitted {
                            placed.then(&repeat)
                        } else {
                            repeat
                        }
                    }
                };
                let place = to_main.then(&through).then(view_t);
                // Behind the camera, or beyond the frame. (One that passes the
                // camera is cut at it as it is drawn.)
                if l.three_d && raster::shown_in(&place, whole, Rect::new(0.0, 0.0, f64::from(width), f64::from(height))).is_none() {
                    continue;
                }
                if let Some(picture) = &whole_picture {
                    let way = raster::Way::of(size, whole, &place);
                    let thing = places::Thing::Picture { picture: picture.clone(), way, quality: tiny_skia::FilterQuality::Bilinear };
                    self.stage_act(staged::Act::one(places::Place { thing, dress: Some(lay::Dress::new(None, opacity as f32)), fade: 255 }, mode));
                    continue;
                }
                let mut moved = self.clear_picture(width, height);
                let drawn = raster::draw_picture(&mut moved, &inner, whole, &place);
                let drawn = drawn.filter(|_| self.trust_boxes);
                if let Some(b) = blend::lay_within(canvas, &mut moved, drawn, opacity as f32, mode, clip.as_ref()) {
                    laid = Some(lay::union(laid, b));
                }
                self.give_back(moved, false);
            }
        }
        if whole_picture.is_none() {
            self.give_back(inner, true);
        }
        laid
    }

    /// drawLayer: the layer's own picture onto `onto`, `world` taking its
    /// own space to the Main's and `view` the Main's to the frame's pixels.
    /// Whether anything was drawn.
    #[allow(clippy::too_many_arguments)]
    fn draw_layer(&mut self, onto: &mut Pixmap, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, world: &Transform, view: Sk) -> bool {
        let place = Placed { world, view };
        let drew = self.draw_own(onto, l, s, frames, li, t, &place);
        // The particles it gives off, over it.
        if l.particles_on && l.kind != "particles" {
            self.hint = None;
            let area = if particles::setting(l, "emitter") as i32 == 5 { self.layer_own_bounds(l, s, frames, li, t) } else { Rect::NULL };
            let states = particles::states(l, s, frames, li, t, area);
            let shape = particles::shape_of(l);
            let sprite = if states.is_empty() { None } else { self.particle_sprite(l, s, frames, li, l.begins() + t) };
            let worn = sprite.as_deref().map(|p| (p.pixels(), particles::sprite_tinted(l)));
            particles::draw_states(onto, &states, shape, particles::setting(l, "blend") >= 0.5, &place, worn);
            return drew || !states.is_empty();
        }
        drew
    }

    /// The picture each particle of `l` wears when its Particle Shape is
    /// Layer: the layer chosen, alone (unmoved, its effects on it), at Main
    /// frame `frame`, drawn by the renderer set aside -- none for the layer
    /// itself or one gone.
    fn particle_sprite(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, frame: f64) -> Option<Arc<Still>> {
        let id = particles::sprite_layer(l)?;
        let si = s.layers.iter().position(|o| o.id == id).filter(|&si| si != li)?;
        self.alone_aside(s, frames, si, frame)
    }

    /// The layer's own drawing, without the particles it gives off. Leaves
    /// in `hint` the box it drew in, where that is known.
    #[allow(clippy::too_many_arguments)]
    fn draw_own(&mut self, onto: &mut Pixmap, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, place: &Placed) -> bool {
        let place = Placed { world: place.world, view: place.view };
        self.hint = None;
        match l.kind.as_bytes() {
            b"particles" => {
                let area = if particles::setting(l, "emitter") as i32 == 5 { self.layer_own_bounds(l, s, frames, li, t) } else { Rect::NULL };
                let states = particles::states(l, s, frames, li, t, area);
                if states.is_empty() {
                    return false;
                }
                let sprite = self.particle_sprite(l, s, frames, li, l.begins() + t);
                let worn = sprite.as_deref().map(|p| (p.pixels(), particles::sprite_tinted(l)));
                if particles::volume(l) {
                    particles::draw_volume(onto, l, s, frames, li, l.start + t, &states, place.view, self.volume_window, worn);
                } else {
                    particles::draw_states(onto, &states, particles::shape_of(l), particles::setting(l, "blend") >= 0.5, &place, worn);
                }
                true
            }
            b"fill" => {
                let (w, h) = (f64::from(s.width), f64::from(s.height));
                let mut pb = PathBuilder::new();
                place.move_to(&mut pb, -w / 2.0, -h / 2.0);
                place.line_to(&mut pb, w / 2.0, -h / 2.0);
                place.line_to(&mut pb, w / 2.0, h / 2.0);
                place.line_to(&mut pb, -w / 2.0, h / 2.0);
                pb.close();
                let Some(path) = pb.finish() else { return false };
                let mut paint = surface::drawing_paint(l, Rect::new(-w / 2.0, -h / 2.0, w, h));
                let transform = place.affine();
                // Where it lands, drawn in strips on the workers (bands.rs).
                paint.shader.transform(transform);
                if let Some(lines) = crossings::lines_of(&path, transform) {
                    let rows = bands::rows_in(lines.reach(), 2.0, onto.height());
                    bands::strips(onto, rows, &|strip: &mut tiny_skia::PixmapMut, top: f32| {
                        lines.fill(strip, &paint, FillRule::Winding, (0.0, top), None);
                    });
                }
                // Where its rectangle lands, a pixel round for its edges.
                self.hint = path.transform(place.affine()).map(|p| p.bounds()).map(|b| {
                    let (mw, mh) = (onto.width() as f32, onto.height() as f32);
                    [
                        (b.left() - 1.0).floor().clamp(0.0, mw) as u32,
                        (b.top() - 1.0).floor().clamp(0.0, mh) as u32,
                        (b.right() + 1.0).ceil().clamp(0.0, mw) as u32,
                        (b.bottom() + 1.0).ceil().clamp(0.0, mh) as u32,
                    ]
                });
                true
            }
            b"shape" | b"rect" | b"circle" | b"polygon" | b"star" => {
                // Where the shape drew, when it knows it.
                let (drew, area) = shapes::draw(onto, l, frames, li, t, &place);
                self.hint = area;
                drew
            }
            b"video" => match self.footage.get(&l.id) {
                Some(f) => {
                    let (picture, way) = (f.picture.clone(), place.way_of(&f.picture, f.width, f.height));
                    self.lay_or_note(onto, picture, way, read_of(l), false);
                    true
                }
                None => false,
            },
            b"image" => match self.picture(l) {
                Some(picture) => {
                    let way = place.way_of(&picture, f64::from(picture.width()), f64::from(picture.height()));
                    self.lay_or_note(onto, picture, way, read_of(l), true);
                    true
                }
                None => false,
            },
            b"text" => {
                // Where the letters drew, when they know it.
                let along = self.along_path(l, frames, li, t);
                let dress = self.dress(l, s, frames, li, t);
                let (drew, area) = self.letters.draw(onto, l, &place, frames, li, t, s.fps, along.as_ref(), dress.as_ref());
                self.hint = area;
                drew
            }
            _ => false,
        }
    }

    /// Whether the picture or video `li` at its time `t` is drawn in every pixel
    /// of the canvas and lets nothing through anywhere: laid as `draw_layer`
    /// lays it.
    #[allow(clippy::too_many_arguments)]
    fn filled_by(&mut self, l: &Layer, frames: &Frames, li: usize, t: f64, view: Sk, canvas: (u32, u32)) -> bool {
        let (picture, w, h) = match self.footage.get(&l.id).filter(|_| l.kind == "video") {
            Some(f) => (f.picture.clone(), f.width, f.height),
            None if l.kind == "video" => return false,
            None => {
                let Some(picture) = self.picture(l) else { return false };
                let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
                (picture, w, h)
            }
        };
        let world = main_transform(l).then(&frames.world_transform(li, l.start + t));
        let way = Placed { world: &world, view }.way_of(&picture, w, h);
        way.fills(canvas, (picture.width(), picture.height()), read_of(l)) && picture.opaque()
    }

    /// A layer's picture laid, in what dress waits for it -- or, in one of a
    /// shutter's moments, only noted where it goes (places.rs). `kept`: the
    /// same picture is there for the next frame. Leaves in `hint` the box it
    /// drew in, where that is known.
    fn lay_or_note(&mut self, onto: &mut Pixmap, picture: Arc<Still>, way: raster::Way, quality: tiny_skia::FilterQuality, kept: bool) {
        if std::mem::take(&mut self.note_here) && way.lies((onto.width(), onto.height()), (picture.width(), picture.height()), quality).is_some() {
            let dress = self.dress.take();
            self.notes.push(places::Place { thing: places::Thing::Picture { picture, way, quality }, dress, fade: 255 });
            return;
        }
        let dress = self.dress.take();
        let filled = || if kept { filled::of_kept(&picture) } else { None };
        self.hint = way.lay(onto, &picture, quality, &filled, dress.as_ref());
    }

    /// What a pass that notes has drawn on its canvas so far noted as a picture
    /// of its own, and the canvas left clear for what comes over it.
    fn note_canvas(&mut self, canvas: &mut Pixmap, laid: &mut Option<[u32; 4]>, laid_known: &mut bool) {
        self.flush_sheets(canvas);
        let held = laid.take();
        let known = std::mem::replace(laid_known, true) && self.trust_boxes;
        let b = if known { held } else { lay::drawn_box(canvas) };
        if let Some((b, own)) = b.and_then(|b| Some((b, lay::cut_box(canvas, b)?))) {
            self.notes_cut += own.data().len();
            self.notes.push(places::Place::part(own, (b[0], b[1])));
        }
    }

    /// Of a pass the card puts together: all noted so far, and what was drawn
    /// on the canvas over it, made one more act, and the canvas left clear.
    /// Nothing for any other pass.
    fn stage_canvas(&mut self, canvas: &mut Pixmap, laid: &mut Option<[u32; 4]>, laid_known: &mut bool) {
        if self.stage.is_none() {
            return;
        }
        self.note_canvas(canvas, laid, laid_known);
        let places = std::mem::take(&mut self.notes);
        if !places.is_empty() {
            self.stage_act(staged::Act::new(vec![places], 1, blend::NORMAL));
        }
    }

    fn stage_act(&mut self, act: staged::Act) {
        if let Some(acts) = self.stage.as_mut() {
            acts.push(act);
        }
    }

    /// What `picture` (the canvas's size) holds, `opacity` of it, put onto the
    /// stage in `mode`, and the picture left clear. `within`: the box it drew
    /// in, when that is known.
    fn stage_part(&mut self, picture: &mut Pixmap, within: Option<[u32; 4]>, opacity: f32, mode: blend::Mode) {
        let b = match within {
            Some(b) => Some(b),
            None => lay::drawn_box(picture),
        };
        let place = b.and_then(|b| Some(places::Place::part(lay::cut_box(picture, b)?, (b[0], b[1]))));
        let places = place.map(|p| places::Place { dress: Some(lay::Dress::new(None, opacity)), ..p }).into_iter().collect();
        self.stage_act(staged::Act::new(vec![places], 1, mode));
    }

    /// The acts so far done, and the canvas (clear until then) the frame as it
    /// is: for what must see what lies beneath it, or draws on that itself. The
    /// box that may have been drawn in.
    fn realise(&mut self, canvas: &mut Pixmap) -> Option<[u32; 4]> {
        let acts = std::mem::take(self.stage.as_mut()?);
        self.realised += 1;
        // (For an effect that asked for another layer: what waits is here.)
        staged::perform(canvas, acts, self.input_depth > 0)
    }

    /// Layer `i` drawn on its own as `paint` draws it, what it lays noted, the
    /// lowest first.
    fn noted_alone(&mut self, s: &Scene, frame: f64, i: usize, center: f64, (width, height): (u32, u32)) -> Vec<places::Place> {
        let mut picture = self.clear_picture(width, height);
        let outer = std::mem::take(&mut self.notes);
        self.last_laid = None;
        // (A group is put together by itself, and stays there.)
        (self.noting, self.hold) = (true, s.layers[i].kind == "group");
        self.paint(&mut picture, s, frame, Some(i), center);
        (self.noting, self.hold) = (false, false);
        let mut places = std::mem::replace(&mut self.notes, outer);
        let within = self.last_laid.take();
        if let Some(held) = self.held.take() {
            places.push(places::Place::whole(held));
        } else if places.is_empty() {
            // Drawn on its canvas after all.
            let b = within.map_or_else(|| lay::drawn_box(&picture), Some);
            if let Some((b, own)) = b.and_then(|b| Some((b, lay::cut_box(&mut picture, b)?))) {
                self.notes_cut += own.data().len();
                places.push(places::Place::part(own, (b[0], b[1])));
            }
        }
        self.give_back(picture, false);
        places
    }

    /// The sheets the frame has gathered laid on it now (sheets.rs), before
    /// anything is done to the frame here.
    fn flush_sheets(&mut self, canvas: &mut Pixmap) {
        if let Some(gathered) = self.sheets.as_mut() {
            sheets::flush(canvas, gathered);
        }
    }

    /// One more sheet gathered for the frame, and all of them laid when they
    /// hold as much as they may.
    fn gather(&mut self, canvas: &mut Pixmap, sheet: sheets::Pending) {
        if let Some(gathered) = self.sheets.as_mut() {
            gathered.push(sheet);
        }
        self.flush_when_full(canvas);
    }

    fn flush_when_full(&mut self, canvas: &mut Pixmap) {
        if self.sheets.as_ref().is_some_and(sheets::Gathered::full) {
            self.flush_sheets(canvas);
        }
    }

    /// A layer drawn straight over its halo, which is noted: noted too, as its
    /// outline or as the part of the frame it drew. `onto` is clear, and left so.
    fn note_over_halo(&mut self, onto: &mut Pixmap, j: &Job) {
        let dress = self.dress.take();
        if matches!(j.l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon") {
            let Some(shape) = outlines::Shape::of(j.l, j.frames, j.li, j.t) else { return };
            match shape.put(None, &Placed { world: j.world, view: j.view }, (onto.width(), onto.height())) {
                outlines::Put::There(laid, b) => return self.notes.push(places::Place { thing: places::Thing::Laid(laid, b), dress, fade: 255 }),
                outlines::Put::Nothing => return,
                outlines::Put::Not => {}
            }
        }
        if self.draw_layer(onto, j.l, j.s, j.frames, j.li, j.t, j.world, j.view) {
            if let Some((b, own)) = lay::drawn_box(onto).and_then(|b| Some((b, lay::cut_box(onto, b)?))) {
                self.notes_cut += own.data().len();
                self.notes.push(places::Place { dress, ..places::Place::part(own, (b[0], b[1])) });
            }
        }
    }

    /// A layer through a picture of its own (engine.cpp's needsRaster
    /// branch): drawn into it, its effects run, the picture put back where
    /// the layer is; or its one halo worked out alone and the layer drawn
    /// straight over it.
    fn draw_through_picture(&mut self, onto: &mut Pixmap, j: &Job) -> bool {
        // (Its own: nothing drawn for it on the way there wears it.)
        let dress = self.dress.take();
        let making = self.making;
        let note = std::mem::take(&mut self.note_here);
        let bounds = self.layer_bounds(j.l, j.s, j.frames, j.li, j.t);
        // Room for where what it draws goes while the shutter is open.
        let smear_reach = j.smear.iter().fold(0.0, |far: f64, &at| {
            let b = self.layer_bounds(j.l, j.s, j.frames, j.li, at);
            far.max(bounds.x - b.x).max(bounds.y - b.y).max(b.right() - bounds.right()).max(b.bottom() - bounds.bottom())
        });
        let stroke_pass = surface::stroke_pass_on(j.l);
        let stroke_reach = if stroke_pass || surface::vector_stroke(j.l) { surface::stroke_outward_reach(j.l) } else { 0.0 };
        let carried = self.packs.carried(j.l);
        let boxed = if raster::has_main_transform(j.l) { raster::map_rect(j.main, bounds) } else { bounds };
        let pack_reach = if carried { self.packs.reach(j.l, j.frames, j.li, boxed) } else { 0.0 };
        // What the program's own effects (OpenFX) draw beyond the layer.
        let hosts = host::host_effects();
        let hosted = hosts.as_deref().is_some_and(|h| host::hosted(h, j.l).next().is_some());
        let host_reach = match hosts.as_deref() {
            Some(h) if hosted => host::reach(h, j.l, j.frames, j.li, j.look, j.s.fps, (bounds.w, bounds.h)),
            _ => 0.0,
        };
        // How much of the layer round what shows they are made from.
        // (It is drawn past its box where its outline is, and where the shutter
        // finds it at another moment.)
        let drawn = smear_reach + if j.l.kind == "text" { 0.0 } else { j.l.stroke_width };
        let needs = std::cell::OnceCell::new();
        let packs = &self.packs;
        let needs = || *needs.get_or_init(|| if carried || hosted { needs::of(j.l, packs, hosts.as_deref(), j.frames, j.li, (j.look, j.s.fps), boxed, drawn) } else { needs::Needs::default() });
        let stroke = if stroke_pass {
            let st = surface::kept(j.l, "Stroke");
            let width = st.map_or(4.0, |st| st.double_or("width", 4.0)).clamp(0.0, 200.0);
            Some((width, surface::int_of(st.and_then(|st| st.get("mode")), 1)))
        } else {
            None
        };
        // A stroked text's box holds its Miter corners, and its strokes reach
        // in from past what shows.
        let stroked = text::stroked(j.l);
        let (bounds, letter_reach) = if stroked { self.letters.stroke_room(j.l, bounds) } else { (bounds, 0.0) };
        let dragged = self.being_dragged(j.l, j.s);
        let changing = self.changing.contains(&j.l.id);
        let shelf = self.rasters.shelf().clone();
        let room = |which: u8, wanted: f64| shelf.memory(|m| m.room(&j.l.id, which, wanted, changing));
        let over = std::cell::OnceCell::new();
        let size = (onto.width(), onto.height());
        let over = || over.get_or_init(|| if dragged { None } else { self.over(j, size) }).clone();
        let ask = raster::Ask {
            l: j.l,
            bounds,
            main: j.main,
            transform: j.painter,
            seen: j.seen,
            frame: j.whole,
            animated: j.animated || dragged,
            scale_animated: raster::layer_scale_animated(j.l, j.s) || self.hangs_from(j.l, j.s, &self.sized),
            dragged: dragged.then(|| self.dragged_whole()),
            room: self.interactive.then_some(&room as &dyn Fn(u8, f64) -> f64),
            opacity: j.opacity,
            tested: self.looking.as_ref().map(|looking| looking.smaller),
            effect_pad: stroke_reach + pack_reach + host_reach + smear_reach,
            stroke,
            more_than_halos: surface::colour_pass(j.l) || stroke_pass || carried || hosted || masks::has_feathered(j.l) || stroked || j.focus > 0.0 || !j.smear.is_empty() || self.alone.is_some(),
            needs: &needs,
            stroke_reach: letter_reach,
            focus: j.focus,
            softens: !carried && !hosted,
            ends: self.ends_in_a_blur(j, hosted, changing),
            // Drawing a part of the frame, a picture never kept -- footage,
            // particles, one an effect asks the host for -- is made of the part
            // only.
            keep_whole: self.region.is_none() || !(self.packs.asks_host(j.l) || j.l.kind == "video" || j.l.kind == "particles" || particles::emits(j.l) || dress::uses_texture(j.l)),
            over: &over,
        };
        let Some(mut plan) = raster::plan(&ask) else {
            self.unseen = true;
            return false;
        };
        // (Looked at for whether they move, its pictures are held against one another.)
        if carried && !hosted && plan.one_halo.is_none() && self.looking.is_none() && !self.packs.asks_host(j.l) {
            self.no_more_than_lies(&mut plan, j);
        }
        #[cfg(test)]
        raster::MADE.with(|n| n.set(n.get().max((plan.logical.area() * plan.raster_scale * plan.raster_scale).round() as i64)));
        // Its picture as kept from a frame that made the same one, where what
        // it depends on can be told: not particles, nor a layer wearing
        // another's picture (dress.rs); footage only while the preview stands
        // at a frame, each frame's being its own.
        let own_id = if j.l.kind == "particles" || particles::emits(j.l) || dress::uses_texture(j.l) {
            None
        } else if j.l.kind == "video" {
            self.footage.get(&j.l.id).filter(|_| self.interactive).map(|f| {
                keys::mixed(names::of_picture(&f.picture), keys::mixed(f.width.to_bits(), f.height.to_bits()))
            })
        } else {
            self.picture_identity(j.l)
        };
        let still_id = own_id;
        // Smeared, it is what it draws at each of the moments.
        let own_id = own_id.map(|id| {
            let anywhere = keys::Framing { part: 0, logical: Rect::NULL, bounds: Rect::NULL, scale: 1.0, radius: 0.0 };
            j.smear.iter().fold(id, |id, &at| keys::mixed(id, keys::drawn_key(j.l, j.s, j.frames, j.li, at, self.made_for - j.l.start, &self.packs, 0, &anywhere)))
        });
        let asks = self.packs.asks_host(j.l);
        let hosted_id = match hosts.as_deref() {
            Some(h) if hosted => host::identity(h, j.l, j.look),
            _ => Some(0),
        };
        // An effect reading other layers, other moments or the sound, or a
        // hosted one (an OpenFX plug-in) its settings alone do not tell: kept
        // by what it was shown when it ran (follow.rs).
        let followed = asks || hosted_id.is_none();
        let picture_id = own_id.zip(hosted_id).filter(|_| !followed).map(|(id, by_host)| if hosted { keys::mixed(id, by_host) } else { id });
        let key = |me: &Renderer, part: u8, logical: Rect, scale: f64, radius: f64| {
            picture_id.map(|id| {
                let framing = keys::Framing { part, logical, bounds: plan.bounds, scale, radius };
                keys::raster_key(j.l, j.s, j.frames, j.li, j.t, j.look, me.made_for - j.l.start, &me.packs, keys::mixed(id, me.files), &framing)
            })
        };
        if let Some(h) = &plan.one_halo {
            let halo_key = key(self, 1, h.logical, h.scale, h.radius);
            let mut halo = halo_key.and_then(|k| self.rasters.get(k));
            let mut laid = (h.logical, h.scale);
            if self.stopped() {
                return true;
            }
            if halo.is_none() && self.too_slow(j.l, h.logical.w * h.scale * h.logical.h * h.scale) {
                let Some(last) = self.last_picture(j.l, 1) else { return true };
                laid = (last.logical, last.scale);
                halo = Some(last.picture);
            }
            let (kept, _making) = self.waited_for(halo, halo_key);
            halo = kept;
            if halo.is_none() && (self.stopped() || (self.scouts.is_some() && _making.is_none())) {
                return true;
            }
            if halo.is_none() {
                let began = std::time::Instant::now();
                if let Some(mut small) = picture_of((h.logical.w * h.scale).ceil(), (h.logical.h * h.scale).ceil()) {
                    let into = raster::into_picture(j.main, &h.logical, h.scale);
                    self.draw_layer(&mut small, j.l, j.s, j.frames, j.li, j.t, &into, Sk::identity());
                    // (Where it drew there, not on `onto`.)
                    self.hint = None;
                    let made = effects::halo_only(Floats::from_pixmap(&small), h.radius * h.scale, h.tint, j.s.linear_light);
                    halo = made.to_pixmap().map(|p| Arc::new(Still::from(p)));
                    if let (Some(k), Some(p)) = (halo_key, &halo) {
                        self.keep_picture(k, p.clone());
                    }
                }
                self.making += began.elapsed().as_secs_f64() * 1000.0;
            }
            self.note_making(j.l, making, h.logical.area() * h.scale * h.scale);
            if self.scouts.is_some() {
                return true;
            }
            let mut touched = None;
            // Only told where they go, the halo and the layer over it: faded, the
            // two are one picture first.
            let told = note && staged::on() && (h.only || j.opacity >= 1.0);
            let mut told_halo = None;
            if let Some(halo) = halo {
                let (logical, scale) = laid;
                self.remember_picture(j.l, 1, &follow::Last { picture: halo.clone(), logical, scale }, false, halo_key.is_some());
                let target = Rect::new(logical.x + h.offset.0, logical.y + h.offset.1, f64::from(halo.width()) / scale, f64::from(halo.height()) / scale);
                let (size, quality) = ((halo.width(), halo.height()), tiny_skia::FilterQuality::Bilinear);
                let way = raster::Way::of(size, target, j.painter);
                if told && way.lies((onto.width(), onto.height()), size, quality).is_some() {
                    told_halo = Some(places::Place { thing: places::Thing::Picture { picture: halo, way, quality }, dress: dress.clone(), fade: 255 });
                } else {
                    touched = way.lay(onto, &halo, quality, &|| None, None);
                }
            }
            // (Drawn here after all, it is dressed as it is noted.)
            self.dress = dress.filter(|_| note);
            if let Some(place) = told_halo {
                self.notes.push(place);
                if !h.only {
                    self.note_over_halo(onto, j);
                }
                return true;
            }
            if h.only {
                // Shadow Only: the shadow, and not the layer over it.
                self.hint = touched;
                return true;
            }
            self.draw_layer(onto, j.l, j.s, j.frames, j.li, j.t, j.world, j.view);
            // The halo's box and the layer's own, where both are known.
            self.hint = match (touched, self.hint) {
                (Some(a), Some(b)) => Some(lay::union(Some(a), b)),
                _ => None,
            };
            return true;
        }
        let mut rs = plan.raster_scale;
        let mut logical = plan.logical;
        let mut clipped = plan.clipped;
        // What the picture is made of, effect by effect: for one kept by what
        // it was shown, and for the preview's changes of an effect.
        let framing = keys::Framing { part: 0, logical, bounds: plan.bounds, scale: rs, radius: plan.soft.unwrap_or(0.0) };
        let mut chain = Vec::new();
        let (packs, footage, stop) = (self.packs.clone(), self.footage.clone(), self.stop.clone());
        // (While it plays on the processor, what the first of its effects make is kept
        // where only those after them move.)
        let plays = !self.interactive && self.trying.is_none() && self.looking.is_none() && !self.stays() && recipe::awake(j.l, j.frames, j.li) > 1;
        let follower = (followed || self.interactive || plays).then(|| {
            let mut f = follow::Follower::new(shelf.clone(), j.s, j.l, j.li, (j.t, j.look), self.made_for - j.l.start, j.frames.drawn, &packs, hosts.as_deref(), &footage, framing);
            f.files = self.files;
            f.picture = own_id;
            f.still = still_id.filter(|_| j.l.kind != "video");
            f.interactive = self.interactive;
            f.plays = plays;
            f.stop = stop.as_deref();
            f.placed = placed_key(j);
            f
        });
        // By its effects' own say, or by what they were shown.
        let mut picture_key = key(self, 0, logical, rs, plan.soft.unwrap_or(0.0));
        if let Some(f) = follower.as_ref().filter(|_| followed) {
            chain = f.chain();
            picture_key = chain.last().copied().flatten().map(|k| keys::mixed(k, FOLLOWED));
        }
        let tested = |me: &Renderer, key: Option<u64>| me.looking.as_ref().zip(key).and_then(|(looking, k)| looking.made.get(&k).cloned());
        // (What a Repeater's copies are laid from is kept in a way of its own: field.rs.)
        let faces = self.alone.is_some() && self.looking.is_none();
        let mut found = tested(self, picture_key).or_else(|| picture_key.filter(|_| !faces).and_then(|k| self.rasters.get(k)));
        let mut face_making = None;
        if faces {
            match self.face_or_making(picture_key.filter(|_| !followed)) {
                Ok(Some(face)) => (found, logical, picture_key) = (Some(face.picture), face.logical, face.key),
                Ok(None) => return true,
                Err(making) => face_making = making,
            }
        }
        // Another at every frame, it is made of what shows of it.
        let plain = !faces && !followed && !hosted && !masks::has_feathered(j.l);
        let mut wanted = None;
        // (By itself, where the card makes it.)
        let mut boxed = None;
        let there = note && self.stays();
        let b = plan.bounds;
        let effect_box = Rect::new(exact((b.x - plan.logical.x) * rs), exact((b.y - plan.logical.y) * rs), exact(b.w * rs), exact(b.h * rs));
        let in_part = || {
            let chain = effects::Chain { packs: &packs, host: None, frames: j.frames, li: j.li, t: j.look, fps: j.s.fps, linear_light: j.s.linear_light, source_at: None, other_layer: None, follow: None, read: false, boxed: &[], soft: plan.soft };
            effects::ends_in_part(j.l, &chain, (effect_box, rs), ((logical.w * rs).ceil() as i32, (logical.h * rs).ceil() as i32), there)
        };
        if let Some(whole) = picture_key.filter(|_| found.is_none() && plain && in_part()) {
            // (The camera's lens blurs it from further round, some grains of its at a time.)
            let grain = if j.focus > 0.0 && plan.soft.is_none() { lens::grain(j.focus * rs).of } else { 1 };
            let lens = if j.focus > 0.0 && plan.soft.is_none() { f64::from(3 * effects::box_radius(j.focus * rs) + 14 * grain) } else { 0.0 };
            if let Some((shown, squares)) = self.what_shows(j, (&logical, rs), (0, whole), ROUND_SHOWN + lens, there.then_some(grain)) {
                let key = keys::mixed(whole, squares);
                boxed = card::usable().map(|_| shown.bounds(((logical.w * rs).ceil() as i32, (logical.h * rs).ceil() as i32)));
                (found, picture_key, wanted) = (self.rasters.get(key), Some(key), Some(shown));
            }
        }
        if self.stopped() {
            return true;
        }
        let mut focus = if plan.soft.is_some() { 0.0 } else { j.focus };
        if found.is_none() && self.too_slow(j.l, logical.w * rs * logical.h * rs) {
            let Some(last) = self.last_picture(j.l, 0) else { return true };
            // Laid as it is, remembered as it was (blurred by the camera's
            // lens already, where it is).
            (logical, rs, clipped) = (last.logical, last.scale, true);
            picture_key = None;
            focus = 0.0;
            found = Some(last.picture);
        }
        // (One kept by what its effects ask for may wait for itself.)
        let (found, _making) = if faces { (found, face_making) } else { self.waited_for(found, picture_key.filter(|_| !followed && self.trying.is_none())) };
        if found.is_none() && (self.stopped() || (self.scouts.is_some() && _making.is_none())) {
            return true;
        }
        let picture = match found {
            Some(kept) => kept,
            None => {
                let began = std::time::Instant::now();
                // What its effects hear is heard when they are read.
                let _heard = (j.look != j.t).then(|| sound::SoundMomentScope::new(j.s, j.l.begins() + j.look));
                let Some(mut input) = picture_of((plan.logical.w * rs).ceil(), (plan.logical.h * rs).ceil()) else {
                    if self.scouts.is_some() {
                        return true;
                    }
                    // Too large to be made: the layer drawn sharp (drawSharpFallback).
                    let Some(dress) = dress else {
                        return self.draw_layer(onto, j.l, j.s, j.frames, j.li, j.t, j.world, j.view);
                    };
                    let mut sharp = self.clear_picture(onto.width(), onto.height());
                    let drew = self.draw_layer(&mut sharp, j.l, j.s, j.frames, j.li, j.t, j.world, j.view);
                    lay::put_dressed(onto, &sharp, 0, 0, &dress);
                    self.give_back(sharp, true);
                    return drew;
                };
                if let Some(f) = follower.as_ref().filter(|_| !followed) {
                    chain = f.chain();
                }
                let into = raster::into_picture(j.main, &plan.logical, rs);
                // From the picture kept as it reached the effect being
                // changed, or from the layer's own drawing.
                let alone = effects::Chain { packs: &packs, host: hosts.as_deref(), frames: j.frames, li: j.li, t: j.look, fps: j.s.fps, linear_light: j.s.linear_light, source_at: None, other_layer: None, follow: follower.as_ref(), read: self.input_depth > 0, boxed: &[], soft: plan.soft };
                let stage = effects::kept_stage(j.l, &alone, &chain);
                // (Tested for its look, it is drawn once for all the moments its
                // effects are read at.)
                let own_key = self.looking.as_ref().and(own_id).map(|id| {
                    keys::drawn_key(j.l, j.s, j.frames, j.li, j.t, self.made_for - j.l.start, &packs, keys::mixed(id, self.files), &framing)
                });
                // Only its effects being changed, what it draws before them is kept
                // for the next step: on the card, where that runs them.
                let kept_key = follower.as_ref().filter(|_| own_key.is_none() && stage.is_none()).and_then(|f| f.drawing(&chain)).or_else(|| {
                    // Nor is it drawn, and sent to the card, at every frame only
                    // because its effects move: kept from the second time on.
                    let id = own_id.filter(|_| own_key.is_none() && stage.is_none() && note && self.trying.is_none() && self.stays())?;
                    let drawn = keys::drawn_key(j.l, j.s, j.frames, j.li, j.t, self.made_for - j.l.start, &packs, keys::mixed(id, self.files), &framing);
                    let drawn = keys::mixed(drawn, follow::DRAWN);
                    shelf.memory(|m| m.drawn_before(drawn)).then_some(drawn)
                });
                let mut own = own_key.and_then(|k| self.looking.as_ref()?.own.get(&k).cloned()).or_else(|| self.rasters.get(kept_key?));
                if own.is_none() && stage.is_none() {
                    let drew = match j.smear {
                        [] => self.draw_layer(&mut input, j.l, j.s, j.frames, j.li, j.t, &into, Sk::identity()),
                        moments => self.draw_smeared(&mut input, j, moments, &into),
                    };
                    // (Where it drew there says nothing of `onto`, which may be the
                    // smaller: given up before it is laid, nobody is to go by it.)
                    self.hint = None;
                    if !drew {
                        return false;
                    }
                    if own_key.or(kept_key).is_some() {
                        let drawn = Arc::new(Still::from(std::mem::replace(&mut input, Pixmap::new(1, 1).expect("a pixel"))));
                        match (own_key, self.looking.as_mut()) {
                            (Some(k), Some(looking)) => {
                                looking.own.insert(k, drawn.clone());
                            }
                            _ => {
                                if let Some(k) = kept_key {
                                    self.rasters.put(k, drawn.clone());
                                }
                            }
                        }
                        own = Some(drawn);
                    }
                }
                let size = own.as_ref().map_or((input.width(), input.height()), |own| (own.width(), own.height()));
                let from = match (stage.as_deref(), &own) {
                    (Some(stage), _) => effects::Begin::Kept(stage),
                    (None, Some(own)) => effects::Begin::Still(own),
                    (None, None) => effects::Begin::Taken(&mut input),
                };
                // Only told where it goes, for the card to lay: what the card
                // makes of it stays there.
                let feathered = masks::has_feathered(j.l);
                let stays = note && !feathered && self.stays();
                let effected = if hosted || asks {
                    self.effects_with_host(from, size, j, &framing, effect_box, hosts.as_deref(), follower.as_ref(), &mut chain, stays)
                } else if let Some(wanted) = &wanted {
                    effects::apply_wanted(from, j.l, effect_box, rs, &alone, &mut chain, stays, wanted)
                } else {
                    effects::apply_followed(from, j.l, effect_box, rs, &alone, &mut chain, stays)
                };
                if self.stopped() {
                    return true;
                }
                if followed {
                    // Now what they asked for is known.
                    picture_key = chain.last().copied().flatten().map(|k| keys::mixed(k, FOLLOWED));
                }
                let mut effected = effected.unwrap_or_else(|| own.map_or_else(|| effects::Made::Here(input), effects::Made::There));
                if feathered {
                    let mut picture = effected.pixels();
                    masks::feather(&mut picture, j.l, j.frames, j.li, self.made_for - j.l.start, plan.logical, rs);
                    effected = effects::Made::Here(picture);
                }
                let picture = if faces {
                    let Some(picture) = self.keep_face(&mut picture_key, effected, &mut logical, rs) else { return true };
                    picture
                } else {
                    effected.still()
                };
                match (picture_key.filter(|_| !faces), self.looking.as_mut()) {
                    (Some(k), Some(looking)) => {
                        looking.made.insert(k, picture.clone());
                    }
                    (Some(k), None) if self.trying.is_none() => self.keep_picture(k, picture.clone()),
                    _ => {}
                }
                self.making += began.elapsed().as_secs_f64() * 1000.0;
                picture
            }
        };
        if let Some(part) = boxed.filter(|part| part.size == (picture.width() as i32, picture.height() as i32)) {
            // No more of it was made than that: it lies there.
            let long = |pixels: i32| f64::from(pixels) / rs;
            logical = Rect::new(logical.x + long(part.at.0), logical.y + long(part.at.1), long(part.size.0), long(part.size.1));
            clipped = true;
        }
        if let Some(looking) = self.looking.as_mut().filter(|looking| looking.bare) {
            // What its effects make of it is all that was asked for.
            picture.fetch();
            looking.came.push(shutter::Came { picture, logical, scale: rs, key: picture_key });
            self.unseen = true;
            return false;
        }
        let (picture, scale) = if focus > 0.0 { self.out_of_focus(j, &mut picture_key, picture, (&mut logical, &mut clipped), (rs, plan.softer), plan.shared.as_deref(), note) } else { (picture, rs) };
        self.note_making(j.l, making, plan.logical.area() * plan.raster_scale * plan.raster_scale);
        if self.scouts.is_some() {
            return true;
        }
        if let Some(alone) = self.alone.as_mut() {
            alone.push(shutter::Came { picture, logical, scale, key: picture_key });
            return true;
        }
        if !self.lacked || picture_key.is_some() {
            self.remember_picture(j.l, 0, &follow::Last { picture: picture.clone(), logical, scale }, clipped, picture_key.is_some());
        }
        let target = Rect::new(logical.x, logical.y, f64::from(picture.width()) / scale, f64::from(picture.height()) / scale);
        // Gathered: the picture and where it goes.
        if self.sheet_target == onto as *const Pixmap as usize && self.sheets.is_some() {
            if let Some((way, reach)) = raster::picture_way(&picture, target, j.painter, read_of(j.l), onto.width(), onto.height()) {
                let opacity = self.sheet_opacity;
                if let Some(pending) = self.sheets.as_mut() {
                    pending.push(sheets::Pending { pixels: sheets::Pixels::Kept(picture.clone()), way, opacity });
                }
                self.sheeted = true;
                self.hint = reach;
                return true;
            }
        }
        // Pixel Art: the raster laid down with hard edges as well, for when it is
        // shown larger than it was built.
        (self.dress, self.note_here) = (dress, note);
        let way = raster::Way::of((picture.width(), picture.height()), target, j.painter);
        self.lay_or_note(onto, picture, way, read_of(j.l), true);
        true
    }

    /// How a layer lies at the moments of the shutter that is open, for them to share a
    /// picture of it (over.rs), in a frame of this size: not where it is another at each.
    fn over(&self, j: &Job, size: (u32, u32)) -> Option<Arc<over::Over>> {
        let l = j.l;
        let moments = self.moments.as_ref().filter(|_| l.motion_blur && j.animated && !self.looks.contains(&j.li))?;
        let alone = l.repeater_enabled || l.repeater_only.is_some() || self.alone.is_some() || self.looking.is_some();
        // (Nor where no picture of it is kept from one moment to the next.)
        if alone || matches!(l.kind.as_bytes(), b"video" | b"particles") || particles::emits(l) || dress::uses_texture(l) {
            return None;
        }
        let view = self.sight(j.s, size).0;
        moments.over(j.li, over::key(view.m.as_flattened()), |at| {
            let times: Vec<f64> = at.iter().map(|at| posterized(&self.packs, l, j.s, j.frames, j.li, (at - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)))).collect();
            let anywhere = keys::Framing { part: 0, logical: Rect::NULL, bounds: Rect::NULL, scale: 1.0, radius: 0.0 };
            let drawn = |k: usize| keys::drawn_key(l, j.s, j.frames, j.li, times[k], self.made_for - l.start, &self.packs, 0, &anywhere);
            let (first, last) = (drawn(0), times.len() - 1);
            if drawn(last / 2) != first || drawn(last) != first {
                return None;
            }
            Some(over::Over::new(times.iter().map(|t| j.frames.world_transform(j.li, l.start + t).then(&view)).collect()))
        })
    }

    /// Which squares of the picture of `logical`, `rs` pixels to a unit, are looked at at any
    /// of the moments it is made for, so many pixels `round` what the frame shows of it, and
    /// what tells them apart: where that is well less than all of a large one that is another
    /// at every frame as the film goes on. One that stands still is made once, all of it, and
    /// so is the first; one that is worked on is made whole to be kept for the next change,
    /// and one the card makes is unless it may stay `there`: that is then no larger than the
    /// box of them, which begins at whole ones of so many pixels. (`part`: a picture of the
    /// layer's own, 0, or one made of that, 2.)
    fn what_shows(&self, j: &Job, (logical, rs): (&Rect, f64), (part, picture): (u8, u64), round: f64, there: Option<i32>) -> Option<(Arc<Wanted>, u64)> {
        /// Pixels from which on it is looked for, and how much of them may show.
        const LARGE: f64 = 250_000.0;
        const MOST: f64 = 0.8;
        let size = [logical.w, logical.h].map(|v| (v * rs).ceil());
        let by_card = card::usable().is_some();
        if size[0] * size[1] < LARGE || size[0].max(size[1]) > 32768.0 || by_card && there.is_none() {
            return None;
        }
        if self.interactive || self.quick || self.region.is_some() || self.looking.is_some() || self.trying.is_some() {
            return None;
        }
        // (The copies of a Repeater are one picture laid in many places.)
        if j.l.repeater_enabled || j.l.repeater_only.is_some() {
            return None;
        }
        if !self.rasters.shelf().memory(|m| m.is_another(&j.l.id, part, picture, self.made_for)) {
            return None;
        }
        let size = (size[0] as i32, size[1] as i32);
        let mark = |lies: &Transform, on: &mut Wanted| {
            if let Some((corners, _)) = raster::shape_in(lies, *logical, j.whole) {
                let corners: Vec<_> = corners.iter().map(|p| ((p.0 - logical.x) * rs, (p.1 - logical.y) * rs)).collect();
                on.mark_shape(&corners, round);
            }
        };
        let mut here = Wanted::none(size);
        mark(j.painter, &mut here);
        // Its effects read at the frame, it is one picture for all the moments of the shutter.
        let (shown, key) = match &self.moments {
            Some(moments) if j.l.motion_blur && !self.looks.contains(&j.li) => {
                let (l, view) = (j.l, Transform::affine(f64::from(j.view.sx), f64::from(j.view.ky), f64::from(j.view.kx), f64::from(j.view.sy), f64::from(j.view.tx), f64::from(j.view.ty)));
                let told = {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    let numbers = [logical.x, logical.y, logical.w, logical.h, rs, round, view.m11(), view.m12(), view.m21(), view.m22(), view.dx(), view.dy(), j.whole.w, j.whole.h];
                    (j.li, numbers.map(f64::to_bits)).hash(&mut h);
                    h.finish()
                };
                moments.shown(told, size, |at, on| {
                    let t = posterized(&self.packs, l, j.s, j.frames, j.li, (at - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
                    mark(&j.frames.world_transform(j.li, l.start + t).then(&view), on);
                })?
            }
            _ => {
                let key = here.key();
                (Arc::new(here.clone()), key)
            }
        };
        let (shown, key) = match there.filter(|_| by_card) {
            Some(grain) => (shown.in_grains_of(grain), keys::mixed(key, grain as u64)),
            None => (shown, key),
        };
        let share = if by_card { shown.drawn(size) } else { shown.share() };
        // (Shown from elsewhere than the frame sees it, as a light does, it is made whole.)
        let in_part = share <= MOST && shown.holds(&here);
        #[cfg(test)]
        let in_part = in_part && self.rasters.shelf().memory(|m| {
            m.in_parts += usize::from(!m.never_in_parts);
            !m.never_in_parts
        });
        in_part.then_some((shown, key))
    }

    /// The blur of its own that the effects of a layer end in, where its picture may be
    /// drawn no finer than that leaves it (softer.rs).
    fn ends_in_a_blur(&self, j: &Job, hosted: bool, changing: bool) -> Option<softer::Blur> {
        let l = j.l;
        // Not one that is shown pixel by pixel or made for another effect to read, nor one
        // whose masks are softened on its picture, nor what is drawn of pictures as small
        // as it is itself.
        let otherwise = hosted || self.input_depth > 0 || self.alone.is_some() || read_of(l) == tiny_skia::FilterQuality::Nearest;
        let small = || l.kind == "particles" || particles::emits(l) || dress::uses_texture(l);
        if !(l.blur > 0.0) || otherwise || self.packs.asks_host(l) || masks::has_feathered(l) || small() {
            return None;
        }
        let chain = effects::Chain { packs: &self.packs, host: None, frames: j.frames, li: j.li, t: j.look, fps: j.s.fps, linear_light: j.s.linear_light, source_at: None, other_layer: None, follow: None, read: false, boxed: &[], soft: None };
        // (While a drag changes how wide it is, the processor keeps what reaches it: at a
        // size of its own for each width that would be made anew every time.)
        let held = |blur: &softer::Blur| self.interactive && card::usable().is_none() && self.rasters.shelf().memory(|m| m.blur_changing(&l.id, blur.radius, changing));
        effects::last_blur(l, &chain).filter(|blur| !held(blur))
    }

    /// The picture planned made no larger than all lies in that its effects leave of the
    /// layer, where they tell that (`effects::lies`): the same pixels of it, and none of
    /// the clear ones round them. A bird on a layer as large as the frame, or in room
    /// enough for all the ways its wings beat, is then a picture as large as the bird.
    fn no_more_than_lies(&self, plan: &mut raster::Plan, j: &Job) {
        let (rs, all, b) = (plan.raster_scale, plan.logical, plan.bounds);
        let size = [all.w, all.h].map(|v| (v * rs).ceil().clamp(0.0, 1e9) as u32);
        let on = Rect::new(exact((b.x - all.x) * rs), exact((b.y - all.y) * rs), exact(b.w * rs), exact(b.h * rs));
        let chain = effects::Chain { packs: &self.packs, host: None, frames: j.frames, li: j.li, t: j.look, fps: j.s.fps, linear_light: j.s.linear_light, source_at: None, other_layer: None, follow: None, read: false, boxed: &[], soft: None };
        let Some([x0, y0, x1, y1]) = effects::lies(j.l, on, rs, (size[0], size[1]), &chain) else { return };
        if [x0, y0, x1, y1] != [0, 0, size[0], size[1]] {
            let long = |pixels: u32| f64::from(pixels) / rs;
            plan.logical = Rect::new(all.x + long(x0), all.y + long(y0), long(x1 - x0), long(y1 - y0));
        }
    }

    /// What a layer draws at each of `moments` (its own time), averaged: its
    /// letters, its outline, its particles as they go while the shutter is
    /// open, for its effects to be run over once.
    fn draw_smeared(&mut self, onto: &mut Pixmap, j: &Job, moments: &[f64], into: &Transform) -> bool {
        let mut sums = vec![0u16; onto.data().len()];
        let mut reach: Option<[u32; 4]> = None;
        for &at in moments {
            let _heard = sound::SoundMomentScope::new(j.s, j.l.begins() + at);
            self.hint = None;
            if self.draw_layer(onto, j.l, j.s, j.frames, j.li, at, into, Sk::identity()) {
                let known = self.hint.take().filter(|_| self.trust_boxes);
                if let Some(b) = known.or_else(|| lay::drawn_box(onto)).filter(|b| b[2] > b[0] && b[3] > b[1]) {
                    lay::add_and_clear_box(&mut sums, onto, b);
                    reach = Some(lay::union(reach, b));
                }
            }
        }
        if let Some(b) = reach {
            lay::average_and_clear_box(&mut sums, moments.len() as u64, onto, b);
        }
        reach.is_some()
    }

    /// A layer's picture as the camera's lens sees it: blurred by its Depth of
    /// Field, with the room round it (`logical`) that takes, and kept by its
    /// own key made of the picture's. The effects under it are not run again
    /// as the camera moves. Of a picture far larger than the frame -- a layer
    /// the camera flies past -- only what the frame shows is blurred: it is
    /// blurred anew at every step of the camera. (`note`: it is only told where it
    /// goes, for the card to lay.) And of a wide blur no more is made than it
    /// leaves (lens.rs): how large it comes out, to the layer's own space, is
    /// told with it. (`shared`: those moments of the shutter whose picture it is.)
    #[allow(clippy::too_many_arguments)]
    fn out_of_focus(&mut self, j: &Job, key: &mut Option<u64>, sharp: Arc<Still>, (logical, clipped): (&mut Rect, &mut bool), (rs, softer): (f64, f64), shared: Option<&over::Shared>, note: bool) -> (Arc<Still>, f64) {
        // (One read by its nearest pixels would show the grains.)
        let grain = Some(lens::grain(j.focus * rs)).filter(|g| g.of > 1 && read_of(j.l) != tiny_skia::FilterQuality::Nearest);
        let of = grain.map_or(1.0, |g| f64::from(g.of));
        let whole_grains = |v: f64| (v / of).ceil() * of;
        let room = whole_grains((j.focus * rs * 1.5).ceil().max(0.0) + 2.0);
        let (width, height) = (whole_grains(f64::from(sharp.width()) + room * 2.0), whole_grains(f64::from(sharp.height()) + room * 2.0));
        let mut grown = Rect::new(logical.x - room / rs, logical.y - room / rs, width / rs, height / rs);
        let mut blurred_key = key.map(|k| keys::mixed(keys::mixed(k, FOCUS), j.focus.to_bits()));
        let (whole, mut corner) = ((width, height), (0, 0));
        let (mut width, mut height) = whole;
        let smaller = grain.map_or_else(|| effects::blur_reduction(j.focus * rs, width as i32, height as i32), |g| g.of);
        if let Some(part) = self.lens_part(j, &grown, whole, (rs, softer), (room, smaller), shared) {
            corner = (part[0], part[1]);
            (width, height) = (f64::from(part[2] - part[0]), f64::from(part[3] - part[1]));
            grown = Rect::new(grown.x + f64::from(part[0]) / rs, grown.y + f64::from(part[1]) / rs, width / rs, height / rs);
            blurred_key = blurred_key.map(|k| part.iter().fold(k, |k, &v| keys::mixed(k, v as u64)));
            *clipped = true;
        }
        let mut found = blurred_key.and_then(|k| self.rasters.get(k));
        let mut wanted = None;
        if let Some(whole) = blurred_key.filter(|_| found.is_none() && grain.is_none() && smaller <= 1 && self.alone.is_none()) {
            if let Some((shown, squares)) = self.what_shows(j, (&grown, rs), (2, whole), ROUND_SHOWN, None) {
                let key = keys::mixed(whole, squares);
                (found, blurred_key, wanted) = (self.rasters.get(key), Some(key), Some(shown));
            }
        }
        let (found, _making) = self.waited_for(found, blurred_key);
        let blurred = match found {
            Some(kept) => kept,
            None if self.scouts.is_some() && _making.is_none() => return (sharp, rs),
            None => {
                let began = std::time::Instant::now();
                let alone = effects::Chain { packs: &self.packs, host: None, frames: j.frames, li: j.li, t: j.look, fps: j.s.fps, linear_light: j.s.linear_light, source_at: None, other_layer: None, follow: None, read: self.input_depth > 0, boxed: &[], soft: None };
                let (at, all) = ((room as i32 - corner.0, room as i32 - corner.1), Rect::new(0.0, 0.0, width, height));
                let there = match grain {
                    Some(grain) => lens::blurred(&sharp, at, (width as i32, height as i32), grain, note && self.stays()),
                    None if note && self.stays() => effects::apply_over(&sharp, at, (width as u32, height as u32), &lens(j.focus), all, rs, &alone),
                    None => None,
                };
                let picture = match there {
                    Some(blurred) => blurred,
                    None => {
                        let Some(mut picture) = picture_of(width, height) else { return (sharp, rs) };
                        lay::put(&mut picture, &sharp, at.0, at.1);
                        let lens = lens(j.focus);
                        let blurred = match &wanted {
                            Some(wanted) => effects::apply_wanted(effects::Begin::Taken(&mut picture), &lens, all, rs, &alone, &mut Vec::new(), false, wanted).map(effects::Made::pixels),
                            None => effects::apply(&mut picture, &lens, all, rs, &alone),
                        };
                        if let Some(blurred) = blurred {
                            picture = blurred;
                        }
                        Arc::new(Still::from(picture))
                    }
                };
                if let Some(k) = blurred_key.filter(|_| self.trying.is_none()) {
                    self.keep_picture(k, picture.clone());
                }
                self.making += began.elapsed().as_secs_f64() * 1000.0;
                picture
            }
        };
        *logical = grown;
        *key = blurred_key;
        (blurred, rs / of)
    }

    /// What of a layer's picture the frame shows, with the room round it that
    /// blurring it takes (`reach`), whole grains of a blur worked out so many
    /// times `smaller`: its corners in the picture's pixels, where that is well
    /// under all of it. The picture lies at `grown` in the layer's
    /// space, `rs` of its pixels to one there, drawn `softer` times smaller than
    /// it shows. Where moments of the shutter share it, what shows of it at any of them.
    fn lens_part(&self, j: &Job, grown: &Rect, (w, h): (f64, f64), (rs, softer): (f64, f64), (reach, smaller): (f64, i32), shared: Option<&over::Shared>) -> Option<[i32; 4]> {
        #[cfg(test)]
        if self.whole_lens {
            return None;
        }
        let shown = |by: &Transform| {
            let part = raster::shown_in(by, *grown, j.whole)?.part;
            Some([(part.x - grown.x) * rs, (part.y - grown.y) * rs, (part.right() - grown.x) * rs, (part.bottom() - grown.y) * rs])
        };
        // A wide blur is worked out on a smaller copy: cut at its pixels, the
        // part is blurred as the whole would be.
        let spare = (64.0 / softer).max(8.0);
        let step = f64::from(smaller * (spare as i32 / smaller).max(1));
        let widened = |b: [f64; 4], by: f64| [((b[0] - by) / step).floor() * step, ((b[1] - by) / step).floor() * step, ((b[2] + by) / step).ceil() * step, ((b[3] + by) / step).ceil() * step];
        let union = |a: [f64; 4], b: [f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        // The same part for all the moments of a shutter, unless the layer goes
        // further than that meanwhile.
        let now = shown(j.painter)?;
        let at_any = shared.and_then(|one| one.shows(over::key(&[grown.x, grown.y, grown.w, grown.h, rs]), &shown));
        let now = at_any.map_or(now, |all| union(all, now));
        let part = match shown(j.seen) {
            Some(seen) => {
                let part = widened(seen, spare);
                if union(part, now) == part { part } else { union(part, widened(now, spare)) }
            }
            None => widened(now, spare),
        };
        // (What is blurred on a smaller copy reaches a few of its pixels more.)
        let p = widened(part, reach + 2.0 * f64::from(smaller));
        let p = [p[0].max(0.0), p[1].max(0.0), p[2].min(w.ceil()), p[3].min(h.ceil())];
        ((p[2] - p[0]) * (p[3] - p[1]) * 1.5 < w * h && p[2] > p[0] && p[3] > p[1]).then(|| p.map(|v| v as i32))
    }

    /// What names a layer's picture in a kept picture's key: a picture
    /// layer's picture's fingerprint, 0 for any other layer; None where it
    /// cannot be named (a deep picture).
    fn picture_identity(&mut self, l: &Layer) -> Option<u64> {
        if l.kind != "image" {
            return Some(0);
        }
        match &l.picture {
            Picture::Data(data) => Some(self.data_key(&l.id, data.as_bytes())),
            Picture::Floats(_) => None,
            Picture::None => Some(fingerprint(l.path.as_bytes())),
        }
    }

    /// The layer's raster through its effects when the program's own effects
    /// are among them, which may ask for the layer at other times and for
    /// other layers as their inputs -- each drawn by the renderer set aside
    /// for it, this one's pictures being in use; the layer's pictures at
    /// other times kept as its rasters are, so playing on finds the frames
    /// before this one already made. `logical` is the raster's box in the
    /// layer's space, `bounds` the layer's, `effect_box` that in the
    /// raster's pixels.
    #[allow(clippy::too_many_arguments)]
    fn effects_with_host(&mut self, from: effects::Begin, size: (u32, u32), j: &Job, framing: &keys::Framing, effect_box: Rect, hosts: Option<&dyn host::HostEffects>, follow: Option<&follow::Follower>, chain: &mut Vec<Option<u64>>, stays: bool) -> Option<effects::Made> {
        struct Work {
            renderer: Box<Renderer>,
            /// The layer's space to the raster's pixels.
            into: Transform,
            /// The frame's pixels to the raster's.
            back: Option<Transform>,
            /// The Main's space to the frame's pixels.
            view: Transform,
        }
        let mut aside = self.aside.take().unwrap_or_else(|| Box::new(Renderer::aside()));
        if !Arc::ptr_eq(&aside.packs, &self.packs) {
            aside.packs = self.packs.clone();
        }
        aside.decoded = self.decoded.clone();
        aside.files = self.files;
        aside.footage.clone_from(&self.footage);
        aside.input_depth = self.input_depth + 1;
        let input_depth = self.input_depth;
        let video = j.l.kind == "video";
        let (width, height) = size;
        let (logical, rs) = (framing.logical, framing.scale);
        let (scene, l, li, drawn) = (j.s, j.l, j.li, j.frames.drawn);
        let frame = l.begins() + j.look;
        let v = j.view;
        let back = j.seen.inverted().map(|p| p.then(&Transform::from_translate(-logical.x, -logical.y)).then(&Transform::from_scale(rs, rs)));
        let work = std::sync::Mutex::new(Work {
            renderer: aside,
            into: raster::into_picture(j.main, &logical, rs),
            back,
            view: Transform::affine(f64::from(v.sx), f64::from(v.ky), f64::from(v.kx), f64::from(v.sy), f64::from(v.tx), f64::from(v.ty)),
        });
        let packs = &self.packs;
        let shelf = self.rasters.shelf();
        // The layer at another of its frames, drawn as its raster was -- kept
        // with the layers' pictures, by what it is made of: footage too, by the
        // file and the moment read.
        // (No longer wanted, an effect is given nothing more, and is done the
        // sooner.)
        let stop = self.stop.clone();
        let stopped = || stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        let source_at = |at: f64| -> Option<Arc<Still>> {
            if stopped() {
                return None;
            }
            let at = at.clamp(0.0, (l.duration - 1e-6).max(0.0));
            let mut frames = Frames::new(scene);
            frames.drawn = drawn;
            let mut w = work.lock().ok()?;
            let key = follow.and_then(|f| f.own_at(at));
            if let Some(kept) = key.and_then(|k| shelf.get(k)) {
                return Some(kept);
            }
            // A video layer's footage read at that time.
            let footage = if video { Some(footage_at(l, &frames, li, at, scene.fps)?) } else { None };
            let mut picture = Pixmap::new(width, height)?;
            let into = w.into.clone();
            let was = footage.map(|f| w.renderer.footage.insert(l.id.clone(), f));
            // Its keyed settings as they are then.
            let then = wavy_core::project::settings::shown_at(l, &frames, li, at);
            w.renderer.draw_layer(&mut picture, &then, scene, &frames, li, at, &into, Sk::identity());
            // This frame's footage back, for whatever the renderer draws next.
            match was {
                Some(Some(now)) => {
                    w.renderer.footage.insert(l.id.clone(), now);
                }
                Some(None) => {
                    w.renderer.footage.remove(&l.id);
                }
                None => {}
            }
            let picture = Arc::new(Still::from(picture));
            if let Some(k) = key {
                shelf.put(k, picture.clone());
            }
            Some(picture)
        };
        // Another layer, as an input: drawn into this raster where it is in
        // the frame -- the painter's own way there undone back to this
        // layer's pixels -- or its own picture over this layer's box.
        let other_layer = |id: &str, stretched: bool| -> Option<Pixmap> {
            if input_depth >= 2 || id.is_empty() || l.id.to_str() == id || stopped() {
                return None;
            }
            let oi = Roster::of(&scene.layers).place_of(&Wtf8::from(id))?;
            let mut w = work.lock().ok()?;
            let mut out = Pixmap::new(width, height)?;
            if stretched {
                let own = w.renderer.alone_kept(&shelf, scene, oi, frame, &stopped)?;
                raster::draw_picture(&mut out, own.pixels(), effect_box, &Transform::identity());
                return Some(out);
            }
            let to_raster = w.back.clone()?;
            // Drawn as finely as the frame is.
            let k = w.view.m11().hypot(w.view.m12()).max(1e-6);
            let (sw, sh) = ((f64::from(scene.width) * k).round().max(1.0), (f64::from(scene.height) * k).round().max(1.0));
            let to = Transform::from_scale(f64::from(scene.width) / sw, f64::from(scene.height) / sh).then(&w.view).then(&to_raster);
            // That layer alone, as the frame shows it: the rest hidden, and it
            // shown even when its eye is off, as a matte is.
            let drawn = |w: &mut Work| {
                let mut alone = scene.clone();
                alone.motion_blur = false;
                for (k, o) in alone.layers.iter_mut().enumerate() {
                    let keep = o.kind == "camera" || o.kind == "light";
                    let visible = if k == oi { true } else { keep && o.visible };
                    *o = names::taken(o, if visible { names::Taken::Shown } else { names::Taken::Hidden });
                }
                w.renderer.render(&alone, frame, sw as u32, sh as u32)
            };
            // One that hangs on itself alone is drawn once for all who ask.
            let key = same::named_alone(scene, oi, frame, true, packs, hosts, w.renderer.files);
            let seen = kept_or_made(&shelf, key.map(|k| keys::mixed(keys::mixed(k, sw.to_bits()), sh.to_bits())), &stopped, || Some(drawn(&mut w)))?;
            raster::draw_picture(&mut out, seen.pixels(), Rect::new(0.0, 0.0, sw, sh), &to);
            Some(out)
        };
        let whole = effects::Chain {
            packs,
            host: hosts,
            frames: j.frames,
            li,
            t: j.look,
            fps: scene.fps,
            linear_light: scene.linear_light,
            // Footage at other times is read where there are readers.
            source_at: if video && !cfg!(any(windows, target_vendor = "apple", target_os = "android")) { None } else { Some(&source_at) },
            other_layer: Some(&other_layer),
            boxed: &[],
            soft: None,
            follow,
            read: input_depth > 0,
        };
        let effected = effects::apply_followed(from, l, effect_box, rs, &whole, chain, stays);
        if let Ok(w) = work.into_inner() {
            self.aside = Some(w.renderer);
        }
        effected
    }

    /// environmentOfLayer, for every Environment light on at `frame`: its
    /// chosen layer's own picture made into an environment.
    fn environment_pictures(&mut self, s: &Scene, frames: &Frames, frame: f64) -> Vec<(usize, Arc<wavy_core::lights::EnvironmentMap>)> {
        let mut out = Vec::new();
        for (li, l) in s.layers.iter().enumerate() {
            if l.kind != "light" || l.light_kind != wavy_core::lights::ENVIRONMENT || !l.visible || frame < l.start || frame >= l.start + l.duration {
                continue;
            }
            let chosen = l.light_picture();
            if chosen.is_empty() || chosen == l.id {
                continue;
            }
            let Some(si) = s.layers.iter().position(|o| o.id == chosen) else { continue };
            if matches!(s.layers[si].kind.as_bytes(), b"light" | b"camera" | b"audio" | b"empty") {
                continue;
            }
            let Some(picture) = self.alone_aside(s, frames, si, frame) else { continue };
            out.extend(lights::all_round(&picture).map(|map| (li, map)));
        }
        out
    }

    /// Layer `si` on its own as it is at Main frame `frame` (layer_alone),
    /// drawn by the renderer set aside: a render is under way on this one.
    fn alone_aside(&mut self, s: &Scene, frames: &Frames, si: usize, frame: f64) -> Option<Arc<Still>> {
        if self.input_depth >= 2 {
            return None;
        }
        let source = &s.layers[si];
        let mut aside = self.aside.take().unwrap_or_else(|| Box::new(Renderer::aside()));
        if !Arc::ptr_eq(&aside.packs, &self.packs) {
            aside.packs = self.packs.clone();
        }
        aside.decoded = self.decoded.clone();
        aside.files = self.files;
        aside.footage.clone_from(&self.footage);
        aside.input_depth = self.input_depth + 1;
        if source.kind == "video" {
            if let Some(f) = footage_at(source, frames, si, frame - source.start, s.fps) {
                aside.footage.insert(source.id.clone(), f);
            }
        }
        let stop = self.stop.clone();
        let stopped = || stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        let picture = aside.alone_kept(&self.rasters.shelf().clone(), s, si, frame, &stopped);
        self.aside = Some(aside);
        picture
    }

    /// `layer_alone`, drawn once for all who ask for the same (same.rs), by
    /// whichever renderer does first, and kept with the layers' pictures.
    fn alone_kept(&mut self, shelf: &keys::Shelf, s: &Scene, li: usize, frame: f64, given_up: &dyn Fn() -> bool) -> Option<Arc<Still>> {
        let key = s.layers.get(li).and_then(|_| same::named_alone(s, li, frame, false, &self.packs, host::host_effects().as_deref(), self.files));
        kept_or_made(shelf, key, given_up, || self.layer_alone(s, li, frame))
    }

    /// layerPictureProjection: what `l` needs to show its cast picture at
    /// Main frame `frame`; None when it casts none: the picture's layer or
    /// the camera gone, or no plane.
    fn picture_cast(&mut self, s: &Scene, frames: &Frames, l: &Layer, frame: f64) -> Option<projection::Cast> {
        let p = l.projection();
        if p.picture == l.id {
            return None;
        }
        let si = s.layers.iter().position(|o| o.id == p.picture)?;
        let source = &s.layers[si];
        if !projection::can_be_projected(source) {
            return None;
        }
        let camera = if p.camera.is_empty() { None } else { Some(s.layers.iter().position(|o| o.id == p.camera && o.kind == "camera")?) };
        let then = if p.held { p.frame } else { frame };
        if !then.is_finite() {
            return None;
        }
        // The camera as it stood then: the one chosen, or the Main's own --
        // even while a viewer looks from another side.
        let (view, zoom) = match camera {
            Some(ci) => {
                let c = &s.layers[ci];
                (frames.world_matrix(ci, then).inverted()?, c.p[slot::CAMERA_ZOOM].keyed_at(then - c.start).max(1.0))
            }
            None => frames.scene_camera_view(then),
        };
        // The picture as the Main showed it then: its layer's own picture,
        // where that layer lay in the frame.
        let bounds = self.content_bounds(s, si, then);
        if !(bounds.w > 0.0 && bounds.h > 0.0 && bounds.w.is_finite() && bounds.h.is_finite()) {
            return None;
        }
        let from_frame = frames.world_transform(si, then).inverted()?;
        let picture = self.alone_aside(s, frames, si, then)?;
        let (wide, tall) = (bounds.w.ceil().max(1.0), bounds.h.ceil().max(1.0));
        let frame_to_picture = from_frame
            .then(&Transform::from_translate(-bounds.x, -bounds.y))
            .then(&Transform::from_scale(f64::from(picture.width()) / wide, f64::from(picture.height()) / tall));
        Some(projection::Cast {
            picture,
            frame_to_picture,
            view,
            zoom,
            centre: (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0),
            opacity: source.p[slot::OPACITY].keyed_at(then - source.start).clamp(0.0, 1.0) as f32,
            keep_own: p.keep_own,
        })
    }

    /// A renderer set aside for what a host effect asks of a render under
    /// way (effects_with_host): keeping fewer pictures of its own.
    fn aside() -> Renderer {
        Renderer { rasters: keys::Rasters::new(64 << 20), ..Renderer::new() }
    }

    /// layerTexturePicture: layer `li` of `s` alone, unmoved -- a pixel to
    /// each of its units, its box's corner at the picture's, made smaller to
    /// be at most 2048 pixels across -- at Main frame `frame`, on nothing.
    pub fn layer_alone(&mut self, s: &Scene, li: usize, frame: f64) -> Option<Pixmap> {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let shown = with_shown(s, frame);
        let s = shown.as_ref().unwrap_or(s);
        let source = s.layers.get(li)?;
        let frames = Frames::new(s);
        let mut b = self.layer_own_bounds(source, s, &frames, li, frame - source.start);
        if raster::has_main_transform(source) {
            b = raster::map_rect(&main_transform(source), b);
        }
        if !(b.w > 0.0 && b.h > 0.0 && b.w.is_finite() && b.h.is_finite()) {
            return None;
        }
        let full = (b.w.ceil().max(1.0), b.h.ceil().max(1.0));
        let shrink = (2048.0 / full.0.max(full.1)).min(1.0);
        let size = ((full.0 * shrink).round().max(1.0) as u32, (full.1 * shrink).round().max(1.0) as u32);
        let mut target = (**source).clone();
        target.visible = true;
        target.isolated = false;
        target.group_id = Wtf8::new();
        target.parent_id = Wtf8::new();
        target.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        target.track_matte_id = Wtf8::new();
        target.three_d = false;
        target.motion_blur = false;
        target.repeater_enabled = false;
        target.blend_mode = Wtf8::from("normal");
        for (at, value) in [
            (slot::POSITION_X, -source.main_x - b.x),
            (slot::POSITION_Y, -source.main_y - b.y),
            (slot::SCALE_X, 1.0),
            (slot::SCALE_Y, 1.0),
            (slot::ROTATION, 0.0),
            (slot::OPACITY, 1.0),
            (slot::ANCHOR_X, 0.0),
            (slot::ANCHOR_Y, 0.0),
        ] {
            target.p[at] = wavy_core::project::Property::default();
            target.p[at].base = value;
        }
        let only = Scene { width: full.0 as i32, height: full.1 as i32, fps: s.fps, frames: s.frames, layers: vec![Arc::new(target)], ..Scene::default() };
        Some(self.render(&only, frame, size.0, size.1))
    }

    /// Where an Effect Layer acts on a frame so large; None where it does not.
    fn acts_on(&mut self, under: &Under, (width, height): (u32, u32), scale: f64, hosts: Option<&dyn host::HostEffects>) -> Option<Acts> {
        let &Under { l, s, frames, li, t, placed, view_t, view, opacity } = under;
        let to_device = placed.then(view_t);
        // Its box as placed, cut to its masks.
        let mut b = self.layer_bounds(l, s, frames, li, t);
        let main = main_transform(l);
        let boxed = raster::has_main_transform(l);
        let place = Placed { world: placed, view };
        let corners = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())].map(|(x, y)| if boxed { main.map(x, y) } else { (x, y) });
        let clip = masks::hard_mask(l, frames, li, self.made_for - l.start, placed, view, b, width, height);
        if clip.is_none() && opacity >= 1.0 && to_device.is_affine() && covers(&corners.map(|(x, y)| to_device.map(x, y)), width, height) {
            return Some(Acts::Whole);
        }
        let mut area = tiny_skia::Mask::new(width, height)?;
        {
            let mut pb = PathBuilder::new();
            for (k, (x, y)) in corners.into_iter().enumerate() {
                if k == 0 {
                    place.move_to(&mut pb, x, y);
                } else {
                    place.line_to(&mut pb, x, y);
                }
            }
            pb.close();
            if let Some(path) = pb.finish() {
                area.fill_path(&path, FillRule::Winding, true, place.affine());
            }
        }
        if let Some(clip) = clip {
            for (a, m) in area.data_mut().iter_mut().zip(clip.data()) {
                *a = ((u32::from(*a) * u32::from(*m) + 127) / 255) as u8;
            }
        }
        // The pixels it acts on: each row's first and last, rows side by side.
        let wu = width as usize;
        let spans: Vec<Option<(usize, usize)>> = area.data().par_chunks(wu).with_min_len(share::ROWS).map(|r| Some((r.iter().position(|&a| a != 0)?, r.iter().rposition(|&a| a != 0)?))).collect();
        let (mut x0, mut y0, mut x1, mut y1) = (width as i64, height as i64, -1i64, -1i64);
        for (y, span) in spans.iter().enumerate() {
            if let Some((first, last)) = *span {
                x0 = x0.min(first as i64);
                x1 = x1.max(last as i64);
                y0 = y0.min(y as i64);
                y1 = y1.max(y as i64);
            }
        }
        if x1 < x0 {
            return None;
        }
        if boxed {
            b = raster::map_rect(&main, b);
        }
        let host_reach = hosts.map_or(0.0, |h| host::reach(h, l, frames, li, t, s.fps, (b.w, b.h)));
        let draws = (l.blur + l.glow + l.shadow) * 3.0 + self.packs.reach(l, frames, li, b) + host_reach;
        // The part it acts on is the box its effects are told. They make what lies
        // there out of as much round it as they read (needs.rs), and are given that.
        let of = Rect::new(x0 as f64 / scale, y0 as f64 / scale, (x1 - x0 + 1) as f64 / scale, (y1 - y0 + 1) as f64 / scale);
        let given = needs::beneath(l, &self.packs, hosts, frames, li, (t, s.fps), (b, of), scale, draws, i64::from(width.max(height)));
        // The part of the frame with so much round it: from where on, and how large.
        let part = |round: i64, step: i64| {
            let of = |ends: (i64, i64), all: u32| needs::with_so_many_round(ends, round, step, i64::from(all));
            let ((x, w), (y, h)) = (of((x0, x1), width), of((y0, y1), height));
            wavy_gpu::Part { at: (x as i32, y as i32), size: (w as i32, h as i32) }
        };
        let all = part(given.round, given.step);
        let content = Rect::new((x0 - i64::from(all.at.0)) as f64, (y0 - i64::from(all.at.1)) as f64, (x1 - x0 + 1) as f64, (y1 - y0 + 1) as f64);
        let boxed = given.boxed.iter().map(|&(of, round)| (of, part(round, 1))).filter(|(_, boxed)| *boxed != all);
        let boxed = boxed.map(|(of, boxed)| (of, wavy_gpu::Part { at: (boxed.at.0 - all.at.0, boxed.at.1 - all.at.1), ..boxed })).collect();
        let size = (all.size.0 as u32, all.size.1 as u32);
        #[cfg(test)]
        raster::BENEATH.with(|b| b.set(size));
        Some(Acts::Part { area, at: (all.at.0 as usize, all.at.1 as usize), size, content, boxed })
    }

    /// applyEffectLayer: the picture beneath an Effect Layer, where its box
    /// lies cut to its masks, through the layer's effects and put back in
    /// place of what was there, at the layer's opacity.
    fn apply_effect_layer(&mut self, canvas: &mut Pixmap, under: &Under) {
        if !effect_layer_does_something(under.l) {
            return;
        }
        let (width, height) = (canvas.width(), canvas.height());
        let hosts = host::host_effects();
        let scale = under.scale();
        let Some(acts) = self.acts_on(under, (width, height), scale, hosts.as_deref()) else { return };
        let chain = under.chain(&self.packs, hosts.as_deref(), self.input_depth > 0);
        let (area, (sx0, sy0), (sw, sh), content, boxed) = match acts {
            // Over the whole of the picture, all of it: worked on where it lies.
            Acts::Whole => {
                let whole = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
                if let Some(effected) = effects::apply(canvas, under.l, whole, scale, &chain) {
                    *canvas = effected;
                }
                return;
            }
            Acts::Part { area, at, size, content, boxed } => (area, at, size, content, boxed),
        };
        let Some(mut beneath) = Pixmap::new(sw, sh) else { return };
        let (wu, row) = (width as usize, width as usize * 4);
        // The pixels beneath, rows side by side.
        let below = canvas.data();
        share::rows(beneath.data_mut(), sw as usize * 4, sw as usize, |first, part| {
            for (k, r) in part.chunks_exact_mut(sw as usize * 4).enumerate() {
                let from = (sy0 + first + k) * row + sx0 * 4;
                r.copy_from_slice(&below[from..from + sw as usize * 4]);
            }
        });
        let Some(effected) = effects::apply(&mut beneath, under.l, content, scale, &effects::Chain { boxed: &boxed, ..chain }) else { return };
        // Put back in place of what was there, as far as the area covers and
        // the opacity says (Source composition with an opacity), rows side
        // by side.
        let src = effected.data();
        let (cover_of, sw, opacity) = (area.data(), sw as usize, under.opacity);
        share::rows(&mut canvas.data_mut()[sy0 * row..(sy0 + sh as usize) * row], row, sw, |first, part| {
            for (n, dst) in part.chunks_exact_mut(row).enumerate() {
                let y = first + n;
                let fy = sy0 + y;
                for x in 0..sw {
                    let fx = sx0 + x;
                    let cover = f64::from(cover_of[fy * wu + fx]) / 255.0 * opacity;
                    if cover <= 0.0 {
                        continue;
                    }
                    let (d, s4) = (fx * 4, (y * sw + x) * 4);
                    if cover >= 1.0 {
                        dst[d..d + 4].copy_from_slice(&src[s4..s4 + 4]);
                        continue;
                    }
                    for k in 0..4 {
                        let (a, b) = (f64::from(dst[d + k]), f64::from(src[s4 + k]));
                        dst[d + k] = (a + (b - a) * cover).round() as u8;
                    }
                }
            }
        });
    }

    /// The same for a frame put together on the card, `size` large: what lies
    /// beneath stays there, the layer's effects are run over it there where they
    /// are the card's, and what they make goes on being put together there. False
    /// where nothing was done, and the frame is to be had here.
    fn effect_layer_staged(&mut self, under: &Under, size: (u32, u32)) -> bool {
        if self.stage.is_none() || !self.stays() {
            return false;
        }
        if !effect_layer_does_something(under.l) {
            return true;
        }
        let hosts = host::host_effects();
        let scale = under.scale();
        let Some(acts) = self.acts_on(under, size, scale, hosts.as_deref()) else { return true };
        let Some(beneath) = self.stage.as_mut().and_then(|stage| staged::hold(stage, size)) else {
            // (Nothing beneath to work on is worked on as any picture is.)
            return false;
        };
        let put = |picture: &Arc<Still>, at: (i32, i32), opacity: f64| {
            let thing = places::Thing::Picture { picture: picture.clone(), way: raster::Way::Put(at.0, at.1), quality: tiny_skia::FilterQuality::Nearest };
            places::Place { thing, dress: Some(lay::Dress::new(None, opacity as f32)), fade: 255 }
        };
        let act = staged::Act::one;
        let chain = under.chain(&self.packs, hosts.as_deref(), self.input_depth > 0);
        let made = match acts {
            Acts::Whole => {
                let whole = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
                let effected = effects::apply_over(&beneath, (0, 0), size, under.l, whole, scale, &chain);
                vec![act(put(effected.as_ref().unwrap_or(&beneath), (0, 0), 1.0), blend::NORMAL)]
            }
            Acts::Part { area, at, size: part, content, boxed } => {
                let at = (at.0 as i32, at.1 as i32);
                let mut acts = vec![act(put(&beneath, (0, 0), 1.0), blend::NORMAL)];
                if let Some(effected) = effects::apply_over(&beneath, (-at.0, -at.1), part, under.l, content, scale, &effects::Chain { boxed: &boxed, ..chain }) {
                    // In place of what was there as far as the area covers: that
                    // much of it cut out, and as much of what was made added.
                    let mut cover = Pixmap::new(size.0, size.1).expect("the frame's size");
                    share::rows(cover.data_mut(), size.0 as usize * 4, size.0 as usize, |first, rows| {
                        for (p, &a) in rows.chunks_exact_mut(4).zip(&area.data()[first * size.0 as usize..]) {
                            p.fill(a);
                        }
                    });
                    let cover = Arc::new(Still::from(cover));
                    let mut within = vec![act(put(&effected, at, 1.0), blend::NORMAL), act(put(&cover, (0, 0), 1.0), blend::Mode::Qt(BlendMode::DestinationIn))];
                    if let Some(within) = staged::hold(&mut within, size) {
                        acts.push(act(put(&cover, (0, 0), under.opacity), blend::Mode::Qt(BlendMode::DestinationOut)));
                        acts.push(act(put(&within, (0, 0), under.opacity), blend::Mode::Qt(BlendMode::Plus)));
                    }
                }
                acts
            }
        };
        self.stage = Some(made);
        self.realised += 1;
        true
    }

    /// layerBlurSampleCount for a render: how many times a layer is drawn
    /// across the shutter, or 0 where it moves too little to need it.
    #[allow(clippy::too_many_arguments)]
    fn blur_samples(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, center: f64, width: u32, height: u32) -> usize {
        match self.shutter_moments(l, s, frames, li, t, center, width, height) {
            (samples, false) => samples,
            _ => 0,
        }
    }

    /// The moments, in the layer's own time, that what it draws is averaged
    /// over ahead of its effects, for a layer that stands still itself
    /// (draw_smeared); none for one drawn as it is at `t`.
    #[allow(clippy::too_many_arguments)]
    fn smeared_at(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, center: f64, width: u32, height: u32) -> Vec<f64> {
        if !(self.motion_blur && s.motion_blur && l.motion_blur) {
            return Vec::new();
        }
        match self.shutter_moments(l, s, frames, li, t, center, width, height) {
            (samples, true) => (0..samples).map(|k| posterized(&self.packs, l, s, frames, li, (s.shutter_moment(center, k, samples) - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)))).collect(),
            _ => Vec::new(),
        }
    }

    /// How many moments of the shutter layer `l` is drawn at, 0 where nothing
    /// of it goes; and whether they are of what it draws only, standing still
    /// itself with a picture its effects are run over: those are run once then,
    /// over the mean, as After Effects blurs letters and outlines ahead of a
    /// layer's effects.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shutter_moments(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, center: f64, width: u32, height: u32) -> (usize, bool) {
        self.moments_seen(l, s, frames, li, t, center, width, height).unwrap_or((0, false))
    }

    /// The Main's space to the pixels being painted, and what of these can be seen.
    /// (Of a frame made in part all of it: a part of it is as in the whole.)
    fn sight(&self, s: &Scene, size: (u32, u32)) -> (Transform, Rect) {
        let (vx, vy, dx, dy) = self.view_of(s, size);
        let mut view = Transform::identity();
        if dx != 0.0 || dy != 0.0 {
            view.translate(dx, dy);
        }
        view.scale(vx, vy);
        let shows = if self.boxed_in { Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1)) } else { Rect::new(dx, dy, vx * f64::from(s.width), vy * f64::from(s.height)) };
        (view, shows)
    }

    /// The same; None for one that goes where nothing of it shows all the while the
    /// shutter is open. How many they are goes by what shows of it: of a floor that
    /// runs from under the camera to far off, its corners go by out of sight at many
    /// times the pace of anything seen of it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn moments_seen(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, center: f64, width: u32, height: u32) -> Option<(usize, bool)> {
        if repeat::makes_a_field(l) || self.told_alone(s, li, center, (width, height)) {
            return Some(self.field(s, li, center, (width, height)).moments());
        }
        // layerBlurTravel: how far the layer's corners and middle go across
        // the shutter, in the frame's pixels.
        let (sx, sy) = match self.sub_view {
            Some((sx, sy, ..)) => (sx, sy),
            None => (f64::from(width) / f64::from(s.width.max(1)), f64::from(height) / f64::from(s.height.max(1))),
        };
        let last_on = l.start + l.duration - 1e-6;
        let first_time = (center + s.shutter_opens()).max(l.start).min(last_on);
        let last_time = (center + s.shutter_closes()).max(l.start).min(last_on);
        let own = self.layer_bounds(l, s, frames, li, t);
        let copies = repeater_range(l);
        let first_copy = raster::map_rect(&repeater_transform(l, copies.start), own);
        let mut b = if l.repeater_only.is_some() { first_copy } else { own };
        for copy in copies.skip(1) {
            b = b.united(&raster::map_rect(&repeater_transform(l, copy), own));
        }
        if l.repeater_enabled {
            b = first_copy.united(&b);
        }
        let main = main_transform(l);
        let (first, last) = (frames.world_transform(li, first_time), frames.world_transform(li, last_time));
        let boxed = raster::has_main_transform(l);
        let mut layer_travel: f64 = 0.0;
        for (x, y) in [(b.x, b.y), (b.right(), b.y), (b.x, b.bottom()), (b.right(), b.bottom()), b.center()] {
            let (ax, ay) = first.map(x, y);
            let (bx, by) = last.map(x, y);
            let ((ax, ay), (bx, by)) = if boxed { (main.map(ax, ay), main.map(bx, by)) } else { ((ax, ay), (bx, by)) };
            layer_travel = layer_travel.max(((bx - ax) * sx).hypot((by - ay) * sy));
        }
        let enough::Goes::So(layer_travel, enough) = self.what_goes(l, s, frames, li, (t, center), (first_time, last_time), (own, layer_travel), (width, height)) else {
            return None;
        };
        let own_time = |me: &Renderer, at: f64| posterized(&me.packs, l, s, frames, li, at - l.start);
        let span = (own_time(self, first_time), own_time(self, last_time));
        let carried = |by: &Transform, p: (f64, f64)| {
            let (x, y) = by.map(p.0, p.1);
            let (x, y) = if boxed { main.map(x, y) } else { (x, y) };
            (x * sx, y * sy)
        };
        Some(self.moments_over(l, s, frames, li, t, (layer_travel, enough), own, span, (&|p| carried(&first, p), &|p| carried(&last, p)), sx, !l.three_d && first.is_affine()))
    }

    /// The same of a layer whose place goes so far (`goes`, and as many moments as are
    /// `enough` for that: enough.rs) between its own frames `span`, where `first` and `last`
    /// put its points; `own` is its box, `flat` whether it is seen without perspective.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn moments_over(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, (goes, enough): (f64, usize), own: Rect, span: (f64, f64), (first, last): (repeat::Puts, repeat::Puts), sx: f64, flat: bool) -> (usize, bool) {
        let mut layer_travel = goes;
        // Letters coming in or out, or on a path whose numbers move.
        let animated = shutter::letters_move_about(l, frames, li, t);
        // And how far what it draws goes by itself: its outline, the
        // particles it gives off, letters going along a path (travel.rs).
        let carries = layer_travel >= 0.5;
        if span.0 != span.1 {
            layer_travel = layer_travel.max(travel::of_outline(l, frames, li, span, first, last));
            if particles::emits(l) {
                let area = if particles::setting(l, "emitter") as i32 == 5 { own } else { Rect::NULL };
                let states = particles::states(l, s, frames, li, t, area);
                // Half as quick again, the quickest (particles.rs).
                let spin = frames.value(li, slot::PARTICLE_SPIN as i32, t) * 1.5;
                layer_travel = layer_travel.max(travel::of_particles(l, &states, spin, (span.1 - span.0) / f64::from(s.fps.max(1)), last));
            }
        }
        let mut travel = layer_travel;
        let mut letters_travel: f64 = 0.0;
        let along = l.kind == "text" && textpath::applied(l) && span.0 != span.1;
        if animated || along {
            let pixel = sx * frames.value(li, slot::SCALE_X as i32, t).abs().max(frames.value(li, slot::SCALE_Y as i32, t).abs());
            if animated {
                letters_travel = text::letters_travel(l, frames, li, t, s.fps, (s.shutter_opens(), s.shutter_closes())) * pixel;
            }
            if along {
                if let (Some(from), Some(to)) = (self.along_path(l, frames, li, span.0), self.along_path(l, frames, li, span.1)) {
                    letters_travel = letters_travel.max(from.travel(&to) * pixel);
                }
            }
            travel = travel.max(letters_travel);
        }
        // A model's own points moving across the shutter -- its animation,
        // Motion, springs -- which its transform does not show.
        let mut model_travel = 0.0;
        if l.kind == "model" {
            let span = (l.duration - 1e-6).max(0.0);
            let (from, to) = ((t + s.shutter_opens()).clamp(0.0, span), (t + s.shutter_closes()).clamp(0.0, span));
            model_travel = model::place::points_travel(frames, li, from, to) * sx;
            travel = travel.max(model_travel);
        }
        if layer_travel < 0.5 && letters_travel < 2.5 && model_travel < 0.5 {
            return (0, false);
        }
        let within = !carries
            && l.kind != "model"
            && raster::needs_raster(l, flat, &self.packs)
            && !self.halo_alone(l)
            && extrude::depth(l, frames, li, t) <= 0.0
            && time_trails(&self.packs, l, frames, li, t).is_none();
        let cap = self.blur_cap;
        // Playing, not under two pixels either: its two samples would stand
        // under a pixel apart, a smear nobody sees at speed.
        if cap > 0 && layer_travel < 2.0 && letters_travel < 2.5 && model_travel < 2.0 {
            return (0, false);
        }
        // (No more of them than are enough, where nothing goes but the layer itself, as it is.)
        let enough = if enough < enough::MOST && travel <= goes && !animated && !within && self.enough_will_do(l) { enough } else { enough::MOST };
        if cap == 0 {
            return (enough::along(travel).clamp(if animated { 3 } else { enough::LEAST }, enough::MOST).min(enough), within);
        }
        // Playing, a layer is sampled by how far it actually goes, a sample
        // for every four pixels and two at least; letters on the move take
        // half the samples again (each is a raster of its own).
        let samples = enough::along(travel).min(enough).max(2).min(cap);
        (if animated { samples.min((cap / 2).max(2)) } else { samples }, within)
    }

    /// Whether all its effects add to the layer is one halo, its own drawing
    /// over that being laid straight onto the frame, just where it is
    /// (raster::plan's one_halo) -- not at the nearest whole pixel, as a
    /// picture of it would be.
    fn halo_alone(&self, l: &Layer) -> bool {
        let hosts = host::host_effects();
        l.blur == 0.0
            && (l.glow != 0.0) != (l.shadow != 0.0)
            && !(surface::colour_pass(l) || surface::stroke_pass_on(l) || self.packs.carried(l) || masks::has_feathered(l) || text::stroked(l))
            && !hosts.as_deref().is_some_and(|h| host::hosted(h, l).next().is_some())
    }

    /// layerExtrudePieces: the outline 3D Extrude gives depth to, after the
    /// layer's main transform: a shape's filled outline, a text's letters
    /// where they are posed, the box of anything else.
    fn extrude_pieces(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64) -> Vec<extrude::Piece> {
        let main = main_transform(l);
        let boxed = raster::has_main_transform(l);
        let mut pieces: Vec<(tiny_skia::Path, f64)> = Vec::new();
        if l.kind == "shape" || shapes::parametric(l) {
            if let Some(path) = shapes::wall_outline(l, frames, li, t) {
                pieces.push((path, 1.0));
            }
        } else if l.kind == "text" {
            let along = self.along_path(l, frames, li, t);
            pieces = self.letters.extrude_letters(l, frames, li, t, s.fps, along.as_ref());
        } else if matches!(l.kind.as_bytes(), b"fill" | b"effect" | b"camera" | b"light" | b"empty" | b"audio" | b"group" | b"particles") || l.is_structure() {
            return Vec::new();
        } else {
            let b = self.layer_bounds(l, s, frames, li, t);
            if let Some(rect) = tiny_skia::Rect::from_xywh(b.x as f32, b.y as f32, b.w as f32, b.h as f32) {
                pieces.push((PathBuilder::from_rect(rect), 1.0));
            }
        }
        pieces
            .into_iter()
            .filter_map(|(path, opacity)| {
                let path = if boxed { path.transform(affine(&main))? } else { path };
                Some(extrude::Piece { path, opacity })
            })
            .collect()
    }

    /// layerSilhouette, drawn where it is not known from before: it lies in the
    /// layer's own space, so wherever the layer, the lamp and the camera go it is
    /// the same for as long as what the layer draws is, and it is the same map
    /// that the card is told of.
    fn silhouette(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64, softness: f64) -> Option<lights::Silhouette> {
        let l = &s.layers[li];
        let told = !(l.kind == "particles" || l.kind == "video" || particles::emits(l) || dress::uses_texture(l));
        let key = self.picture_identity(l).filter(|_| told).map(|id| {
            keys::silhouette_key(l, s, frames, li, t, self.made_for - l.start, &self.packs, keys::mixed(id, self.files), softness)
        });
        if let Some(known) = key.and_then(|key| self.rasters.shelf().memory(|m| m.silhouette(key))) {
            return known;
        }
        let made = self.cut_silhouette(s, frames, li, t, softness);
        // (Given up, it may be of half the layer.)
        if let Some(key) = key.filter(|_| !self.stopped()) {
            self.rasters.shelf().memory(|m| m.cut_out(key, &made));
        }
        made
    }

    /// A layer's coverage drawn small -- a few hundred pixels across at most --
    /// inside its masks, softened by `softness`.
    fn cut_silhouette(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64, softness: f64) -> Option<lights::Silhouette> {
        #[cfg(test)]
        light_tests::CUT.with(|n| n.set(n.get() + 1));
        let l = &s.layers[li];
        let mut b = self.layer_bounds(l, s, frames, li, t);
        let main = main_transform(l);
        if raster::has_main_transform(l) {
            b = raster::map_rect(&main, b);
        }
        let softness = softness.clamp(0.0, 2000.0);
        let grow = softness * 1.5 + 2.0;
        let b = b.adjusted(-grow, -grow, grow, grow);
        if b.is_empty() {
            return None;
        }
        let scale = (512.0 / b.w.max(b.h)).clamp(0.02, 1.0);
        let (w, h) = (((b.w * scale).ceil() as u32).max(1), ((b.h * scale).ceil() as u32).max(1));
        let mut drawn = Pixmap::new(w, h)?;
        let to_picture = Transform::from_translate(-b.x, -b.y).then(&Transform::from_scale(scale, scale));
        let world = main.then(&to_picture);
        self.draw_layer(&mut drawn, l, s, frames, li, t, &world, Sk::identity());
        self.hint = None;
        if let Some(clip) = self.hard_mask(l, s, frames, li, t, &to_picture, Sk::identity(), w, h) {
            for (p, m) in drawn.pixels_mut().iter_mut().zip(clip.data()) {
                let k = u32::from(*m);
                let c = |v: u8| ((u32::from(v) * k + 127) / 255) as u8;
                *p = tiny_skia::PremultipliedColorU8::from_rgba(c(p.red()), c(p.green()), c(p.blue()), c(p.alpha())).unwrap_or(*p);
            }
        }
        let drawn = if softness > 0.0 { effects::full_resolution_blur(&drawn, softness * scale)? } else { drawn };
        let map: Vec<u8> = drawn.pixels().iter().map(|p| p.alpha()).collect();
        if map.iter().all(|&a| a == 0) {
            return None;
        }
        Some(lights::Silhouette { map: Arc::new(map), width: w as i32, height: h as i32, bounds: b, resolution: scale, soft: Arc::default() })
    }

    /// What names the shape of the shadow a layer throws at its frame `t`, where that
    /// is what its effects make of it: the same name, the same shape. None where it
    /// hangs on more than the layer and the time.
    fn thrown_name(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64) -> Option<u64> {
        let l = &s.layers[li];
        let hosted = host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some());
        if hosted || self.packs.asks_host(l) || matches!(l.kind.as_bytes(), b"particles" | b"video") || particles::emits(l) || dress::uses_texture(l) {
            return None;
        }
        let id = self.picture_identity(l)?;
        Some(keys::thrown_key(l, s, frames, li, t, self.made_for - l.start, &self.packs, keys::mixed(id, self.files)))
    }

    /// The planes that shadows may fall on in a pass at `frame`, a moment of the
    /// shutter about `center`, and how the picture shows them.
    fn grounds(&mut self, s: &Scene, frames: &Frames, (frame, center): (f64, f64), size: (u32, u32)) -> (shade::View, Vec<shade::Ground>) {
        let (camera, zoom) = frames.camera_view(frame);
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        let (sx, sy, dx, dy) = self.sub_view.unwrap_or_else(|| (width / f64::from(s.width.max(1)), height / f64::from(s.height.max(1)), 0.0, 0.0));
        let view = shade::View { camera, zoom, middle: (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0), scale: (sx, sy), aside: (dx, dy), size: (width, height) };
        let mut grounds = Vec::new();
        for (i, l) in s.layers.iter().enumerate() {
            if !l.visible || l.casts_only() || !l.group_id.is_empty() || !lights::can_take_light(l) || center < l.start || center >= l.start + l.duration {
                continue;
            }
            let at = (if l.motion_blur { frame } else { center }) - l.start;
            let t = posterized(&self.packs, l, s, frames, i, at.clamp(0.0, (l.duration - 1e-6).max(0.0)));
            let place = |copy: usize| repeater_copy_world(frames, l, i, l.start + t, copy);
            if l.kind == "model" {
                grounds.extend(shade::Ground::facing(i, &place(0), &view));
                continue;
            }
            // (Many copies: the planes of some, all of each.)
            let copies = repeater_copies(l);
            let holds = (copies == 1).then(|| {
                let b = self.layer_bounds(l, s, frames, i, t);
                if raster::has_main_transform(l) { raster::map_rect(&main_transform(l), b) } else { b }
            });
            let mut each = vec![0, copies / 2, copies - 1];
            each.dedup();
            grounds.extend(each.into_iter().map(|copy| shade::Ground::new(i, &place(copy), holds)));
        }
        (view, grounds)
    }

    /// The shadow a layer throws, of the shape its effects give it (shade.rs) and
    /// blurred as it moves, as finely as it is seen on what it falls on: kept for all
    /// of that.
    fn thrown(&mut self, s: &Scene, frames: &Frames, by: &lights::Cast, on: &(shade::View, Vec<shade::Ground>)) -> Option<lights::Silhouette> {
        // (Drawn while another layer is: what that one is about to be laid in, and
        // how it was drawn, are its own.)
        let aside = (self.dress.take(), std::mem::take(&mut self.note_here), self.hint.take(), self.unseen, std::mem::take(&mut self.lacked), self.made_for);
        // (Of a copy that runs late, its masks are those of then too: repeat.rs.)
        if s.layers[by.layer].repeater_runs_late() {
            self.made_for = by.frame;
        }
        let made = self.thrown_by(s, frames, by, on);
        (self.dress, self.note_here, self.hint, self.unseen, self.made_for) = (aside.0, aside.1, aside.2, aside.3, aside.5);
        self.lacked |= aside.4;
        made
    }

    fn thrown_by(&mut self, s: &Scene, frames: &Frames, by: &lights::Cast, (view, grounds): &(shade::View, Vec<shade::Ground>)) -> Option<lights::Silhouette> {
        // How far its edges go at the least where its shape itself changes, for the
        // count of its moments.
        const RESHAPED: f64 = 8.0;
        let li = by.layer;
        let l = &s.layers[li];
        let own = |me: &Renderer, at: f64| posterized(&me.packs, l, s, frames, li, (at - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
        let placed = |t: f64| repeater_copy_world(frames, l, li, l.start + t, 0);
        let t = by.frame - l.start;
        let mut b = self.thrown_box(s, frames, li, t)?;
        let now = placed(t);
        let ends = [s.shutter_opens(), s.shutter_closes()].map(|past| own(self, by.frame + past));
        let blurs = self.motion_blur && s.motion_blur && l.motion_blur && !l.repeater_enabled && ends[0] != ends[1];
        let sides = if blurs { ends.map(placed) } else { [now.clone(), now.clone()] };
        let shown = shade::shown(grounds, view, by, (&sides[0], &sides[1]), b);
        // As it stands at each moment, thrown onto where it lies at the frame.
        let mut moments = vec![(t, Transform::identity())];
        if blurs && shown.any {
            let names = [ends[0], t, ends[1]].map(|t| self.thrown_name(s, frames, li, t));
            let reshaped = names[0] != names[1] || names[2] != names[1];
            let samples = self.samples_over(if reshaped { shown.travel.max(RESHAPED) } else { shown.travel });
            let onto = |t: f64| shade::thrown_onto(by, &placed(t), &now);
            let mut all = b;
            if reshaped {
                // What it is between the two: no farther out than it goes from the one
                // to the other, and a little.
                for end in ends {
                    if let (Some(there), Some(onto)) = (self.thrown_box(s, frames, li, end), onto(end)) {
                        all = all.united(&raster::map_rect(&onto, there));
                    }
                }
                let room = (b.x - all.x).max(b.y - all.y).max(all.right() - b.right()).max(all.bottom() - b.bottom()) * 0.5 + 0.01 * b.w.max(b.h);
                all = all.adjusted(-room, -room, room, room);
            }
            let each: Option<Vec<(f64, Transform)>> = (0..samples)
                .map(|k| {
                    let at = own(self, s.shutter_moment(by.frame, k, samples));
                    Some((if reshaped { at } else { t }, onto(at)?))
                })
                .collect();
            if let Some(each) = each.filter(|each| !each.is_empty()) {
                all = each.iter().fold(all, |all, (_, onto)| all.united(&raster::map_rect(onto, b)));
                // (Thrown from all but edge on, it may go anywhere.)
                if all.w.max(all.h) < 4.0 * b.w.max(b.h) {
                    (moments, b) = (each, all);
                }
            }
        }
        let fine = shade::fineness(b.w.max(b.h), by.softness, shown.pixels);
        // (From a whole sample on: the same ones as it moves.)
        let from = ((b.x * fine).floor() / fine, (b.y * fine).floor() / fine);
        let b = Rect::new(from.0, from.1, b.right() - from.0, b.bottom() - from.1);
        let key = (|| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let mut last = None;
            for (t, onto) in &moments {
                let name = match last {
                    Some((at, name)) if at == *t => name,
                    _ => self.thrown_name(s, frames, li, *t)?,
                };
                last = Some((*t, name));
                name.hash(&mut h);
                [onto.m11(), onto.m12(), onto.m13(), onto.m21(), onto.m22(), onto.m23(), onto.dx(), onto.dy(), onto.m33()].map(f64::to_bits).hash(&mut h);
            }
            [by.softness, fine, b.x, b.y, b.w, b.h].map(f64::to_bits).hash(&mut h);
            Some(h.finish())
        })();
        if let Some(known) = key.and_then(|key| self.rasters.shelf().memory(|m| m.thrown(key))) {
            return known;
        }
        #[cfg(test)]
        light_tests::CUT.with(|n| n.set(n.get() + 1));
        let (drawn, wide) = match self.covered(s, frames, li, &moments, b, fine) {
            Some(made) => made,
            None => {
                let mut sums: Vec<u16> = Vec::new();
                let (mut drawn, mut wide) = (Vec::new(), 0);
                for (t, onto) in &moments {
                    (drawn, wide) = self.coverage(s, frames, li, *t, onto, b, fine)?;
                    if moments.len() > 1 {
                        sums.resize(drawn.len(), 0);
                        share::rows_read(&mut sums, wide, &drawn, wide, wide, |_, sums, drawn| sums.iter_mut().zip(drawn).for_each(|(sum, &a)| *sum += u16::from(a)));
                    }
                }
                if moments.len() > 1 {
                    let of = moments.len() as u16;
                    share::rows_read(&mut drawn, wide, &sums, wide, wide, |_, drawn, sums| drawn.iter_mut().zip(sums).for_each(|(a, &sum)| *a = ((sum + of / 2) / of) as u8));
                }
                (drawn, wide)
            }
        };
        let made = shade::thrown(&drawn, wide, from, fine, by.softness);
        if let Some(key) = key.filter(|_| !self.lacked && !self.stopped()) {
            self.rasters.shelf().memory(|m| m.put_thrown(key, &made));
        }
        made
    }

    /// The box of the layer's space there is something of it in at its frame `t`,
    /// drawn with its effects; none where there is nothing.
    fn thrown_box(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64) -> Option<Rect> {
        let name = self.thrown_name(s, frames, li, t);
        if let Some(known) = name.and_then(|name| self.rasters.shelf().memory(|m| m.thrown_box(name))) {
            return known;
        }
        let bare = without_hidden(&s.layers[li]);
        let l: &Layer = bare.as_ref().unwrap_or(&s.layers[li]);
        let mut b = self.layer_bounds(l, s, frames, li, t);
        if raster::has_main_transform(l) {
            b = raster::map_rect(&main_transform(l), b);
        }
        let through = self.thrown_through(l);
        // As far past its own as its effects draw.
        let mut room = l.stroke_width.max(0.0) + 4.0;
        if through {
            room += (l.blur + l.glow + l.shadow) * 1.5 + effects::shadow_beyond(l);
            if self.packs.carried(l) {
                room += self.packs.reach(l, frames, li, b);
            }
            if surface::stroke_pass_on(l) || surface::vector_stroke(l) {
                room += surface::stroke_outward_reach(l);
            }
            if let Some(h) = host::host_effects().filter(|h| host::hosted(h.as_ref(), l).next().is_some()) {
                room += host::reach(h.as_ref(), l, frames, li, t, s.fps, (b.w, b.h));
            }
        }
        let room = room.min(8192.0);
        b = b.adjusted(-room, -room, room, room);
        if !(b.w > 0.0 && b.h > 0.0 && b.w.is_finite() && b.h.is_finite()) {
            return None;
        }
        // (Effects may make little of a large layer: where there is anything of it is
        // looked for, drawn small.)
        let mut found = Some(b);
        if through {
            let k = (256.0 / b.w.max(b.h)).min(1.0);
            let as_it_lies = [(t, Transform::identity())];
            let (small, wide) = match self.covered(s, frames, li, &as_it_lies, b, k) {
                Some(made) => made,
                None => self.coverage(s, frames, li, t, &as_it_lies[0].1, b, k)?,
            };
            found = shade::filled(&small, wide).map(|[x0, y0, x1, y1]| {
                let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(|v| v as f64);
                Rect::new(b.x + (x0 - 1.5) / k, b.y + (y0 - 1.5) / k, (x1 - x0 + 3.0) / k, (y1 - y0 + 3.0) / k).intersected(&b)
            });
        }
        if let Some(name) = name.filter(|_| !self.lacked && !self.stopped()) {
            self.rasters.shelf().memory(|m| m.put_thrown_box(name, found));
        }
        found
    }

    /// How much of the box `b` of its space a layer covers on the mean of its `moments`
    /// (when, and where it is thrown to there), `k` samples to a unit, by rows of so
    /// many: where one of its effects draws all of it by itself, that is told how much
    /// and nothing more (`Effect::covers`), a few rows of all the moments at a time, and
    /// no picture is made of it. None where it takes one.
    fn covered(&mut self, s: &Scene, frames: &Frames, li: usize, moments: &[(f64, Transform)], b: Rect, k: f64) -> Option<(Vec<u8>, usize)> {
        let bare = without_hidden(&s.layers[li]);
        let l: &Layer = bare.as_ref().unwrap_or(&s.layers[li]);
        if masks::any(l) || raster::has_main_transform(l) {
            return None;
        }
        let (packs, hosts) = (self.packs.clone(), host::host_effects());
        let (w, h) = (((b.w * k).ceil() as usize).max(1), ((b.h * k).ceil() as usize).max(1));
        let mut each = Vec::with_capacity(moments.len());
        for (t, onto) in moments {
            // Larger or smaller, and elsewhere: it draws itself so. Turned or leaning, it
            // is laid so as a picture.
            let by = onto.m11() / onto.m33();
            let seen = |v: f64| (v / onto.m33()).abs() * b.w.max(b.h) * k > 0.01;
            if !(by > 0.0 && by.is_finite()) || [onto.m22() - onto.m11(), onto.m12(), onto.m21()].map(seen).contains(&true) || onto.m13() != 0.0 || onto.m23() != 0.0 {
                return None;
            }
            let chain = effects::Chain {
                packs: &packs,
                host: hosts.as_deref(),
                frames,
                li,
                t: *t,
                fps: s.fps,
                linear_light: s.linear_light,
                source_at: None,
                other_layer: None,
                follow: None,
                read: false,
                boxed: &[],
                soft: None,
            };
            let (e, values) = effects::made_by_one(l, &chain, |e| e.covers.is_some())?;
            let own = self.layer_bounds(l, s, frames, li, *t);
            let to = |v: f64, by_way: f64, from: f64| (v * by + by_way / onto.m33() - from) * k;
            let placed = Rect::new(to(own.x, onto.dx(), b.x), to(own.y, onto.dy(), b.y), own.w * by * k, own.h * by * k);
            let when = packs::When { b: placed, scale: by * k, seconds: t / f64::from(s.fps.max(1)), frame: *t };
            each.push(packs::Covering::new(l, e, &values, when, (w as i32, h as i32))?);
        }
        packs::covered(&each, w, h).map(|drawn| (drawn, w))
    }

    /// Whether what throws the layer's shadow is a picture its effects make.
    fn thrown_through(&self, l: &Layer) -> bool {
        raster::needs_raster(l, true, &self.packs) || masks::has_feathered(l) || host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some())
    }

    /// How much of a layer is there in the box `b` of its space, `k` pixels to a
    /// unit, with its effects and inside its masks, by rows of so many; `onto`:
    /// where it is thrown to there.
    #[allow(clippy::too_many_arguments)]
    fn coverage(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64, onto: &Transform, b: Rect, k: f64) -> Option<(Vec<u8>, usize)> {
        let bare = without_hidden(&s.layers[li]);
        let l: &Layer = bare.as_ref().unwrap_or(&s.layers[li]);
        let main = main_transform(l);
        let (w, h) = (((b.w * k).ceil() as u32).max(1), ((b.h * k).ceil() as u32).max(1));
        let mut drawn = Pixmap::new(w, h)?;
        let to_picture = onto.then(&Transform::from_translate(-b.x, -b.y)).then(&Transform::from_scale(k, k));
        let world = main.then(&to_picture);
        if self.thrown_through(l) {
            let whole = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
            let job = Job { l, s, frames, li, t, look: t, main: &main, world: &world, painter: &to_picture, seen: &to_picture, focus: 0.0, smear: &[], view: Sk::identity(), animated: false, opacity: 1.0, whole };
            self.draw_through_picture(&mut drawn, &job);
        } else {
            self.draw_layer(&mut drawn, l, s, frames, li, t, &world, Sk::identity());
        }
        let mut map: Vec<u8> = drawn.pixels().iter().map(|p| p.alpha()).collect();
        // (Feathered ones cut its picture already.)
        if !masks::has_feathered(l) {
            if let Some(clip) = self.hard_mask(l, s, frames, li, t, &to_picture, Sk::identity(), w, h) {
                map.iter_mut().zip(clip.data()).for_each(|(a, &m)| *a = ((u32::from(*a) * u32::from(m) + 127) / 255) as u8);
            }
        }
        Some((map, w as usize))
    }

    /// A text's letter backgrounds and textures at its frame `t`, the layers
    /// whose pictures it wears drawn alone.
    fn dress(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64) -> Option<dress::Dress> {
        dress::settings(l)?;
        let doc = self.letters.doc(l)?;
        let frame = l.start + t;
        dress::dress(l, &doc, frames, li, t, &mut |id| {
            let si = s.layers.iter().position(|o| o.id == *id)?;
            self.alone_aside(s, frames, si, frame)
        })
    }

    /// Where Text Along Path stands a text's letters at its frame `t`.
    fn along_path(&mut self, l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<textpath::AlongPath> {
        if !textpath::applied(l) {
            return None;
        }
        let doc = self.letters.doc(l)?;
        let origin = (-doc.width / 2.0, -doc.height / 2.0 + doc.leading_offset);
        textpath::at(&self.packs, l, frames, li, t, origin)
    }

    /// The layer's masks as the painter's clip, in the frame's pixels.
    #[allow(clippy::too_many_arguments)]
    fn hard_mask(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, placed: &Transform, view: Sk, width: u32, height: u32) -> Option<tiny_skia::Mask> {
        if !masks::any(l) {
            return None;
        }
        let bounds = self.layer_bounds(l, s, frames, li, t);
        masks::hard_mask(l, frames, li, self.made_for - l.start, placed, view, bounds, width, height)
    }

    /// layerBounds: the layer's box in its own space, about its middle,
    /// before its main transform.
    fn layer_bounds(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64) -> Rect {
        if !particles::emits(l) {
            return self.layer_own_bounds(l, s, frames, li, t);
        }
        // Where the particles are now, and the emitter.
        let own = self.layer_own_bounds(l, s, frames, li, t);
        let area = if particles::setting(l, "emitter") as i32 == 5 { own } else { Rect::NULL };
        let flown = particles::bounds(l, &particles::states(l, s, frames, li, t, area));
        if l.kind == "particles" {
            flown
        } else {
            own.united(&flown)
        }
    }

    /// layerOwnBounds: the layer's own drawing's box, without its particles.
    fn layer_own_bounds(&mut self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64) -> Rect {
        if l.is_structure() {
            return Rect::NULL;
        }
        if l.kind == "group" && l.group_fitted && l.group_box[2] > 0.0 && l.group_box[3] > 0.0 {
            let [x, y, w, h] = l.group_box;
            return Rect::new(x, y, w, h);
        }
        if l.kind == "shape" || shapes::parametric(l) {
            return shapes::bounds(l, frames, li, t).unwrap_or(Rect::NULL);
        }
        if l.kind == "fill" || l.kind == "effect" {
            let (w, h) = (f64::from(s.width), f64::from(s.height));
            return Rect::new(-w / 2.0, -h / 2.0, w, h);
        }
        let mut ink = None;
        let (w, h) = match l.kind.as_bytes() {
            b"text" => match self.letters.measure(l) {
                Some((w, h, i)) => {
                    ink = i;
                    // Vertical: the document stands turned a quarter.
                    if text::vertical(l) {
                        (h, w)
                    } else {
                        (w, h)
                    }
                }
                None => (0.0, 0.0),
            },
            b"empty" | b"camera" | b"light" | b"audio" => (80.0, 80.0),
            // Its model's box, side to side and top to bottom.
            b"model" => model::layer_size(l),
            b"rect" => (200.0, 120.0),
            b"circle" => (160.0, 160.0),
            // Footage at its own size, whatever size its picture was made at.
            b"video" => match self.footage.get(&l.id) {
                Some(f) if f.width > 0.0 && f.height > 0.0 => (f.width, f.height),
                _ => (200.0, 120.0),
            },
            _ => match self.picture(l) {
                Some(p) => (f64::from(p.width()), f64::from(p.height())),
                None => (200.0, 120.0),
            },
        };
        let bounds = Rect::new(-w / 2.0, -h / 2.0, w, h);
        if l.kind != "text" {
            return bounds;
        }
        // The letters wherever they stand, and their strokes.
        let overflow = ink.map_or(0.0, |i: Rect| {
            0f64.max(bounds.x - i.x).max(i.right() - bounds.right()).max(bounds.y - i.y).max(i.bottom() - bounds.bottom())
        });
        // textStrokeOutwardReach: the old single stroke too, where there is
        // no other.
        let pad = text::stroke_reach(l) + overflow;
        // As far as its animation or its path can ever carry a letter.
        let along = if textpath::applied(l) { textpath::reach(&self.packs, l, frames, li, (w, h)) } else { 0.0 };
        let pad = pad + along + text::animation_reach(l) + dress::reach(l, (w, h));
        bounds.adjusted(-pad, -pad, pad, pad)
    }

    /// layerBounds at a frame of the Main: the layer's box in its own space,
    /// about its middle, before its main transform (scripts' layerBounds).
    pub fn bounds(&mut self, s: &Scene, li: usize, frame: f64) -> Rect {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let Some(l) = s.layers.get(li) else { return Rect::NULL };
        let shown = shown_layer(s, li, frame);
        let l = shown.as_ref().unwrap_or(l);
        let frames = Frames::new(s);
        self.layer_bounds(l, s, &frames, li, frame - l.start)
    }

    // ---- Picking, for the viewer (viewer_pick.cpp) ---------------------------------

    /// layerSelectionContentBounds: the box the viewer draws and drags -- a
    /// particle layer's emitter, a text's line box moved onto its letters --
    /// carried by the layer's main transform.
    pub fn selection_bounds(&mut self, s: &Scene, li: usize, frame: f64) -> Rect {
        let expanded = instances::expand(s);
        self.boxed_bounds(&expanded, li, frame, true)
    }

    /// layerOwnBounds at `frame`: the layer's own drawing's box, in its own space.
    pub fn own_bounds(&mut self, s: &Scene, li: usize, frame: f64) -> Rect {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let Some(l) = s.layers.get(li) else { return Rect::NULL };
        let shown = shown_layer(s, li, frame);
        let l = shown.as_ref().unwrap_or(l);
        let frames = Frames::new(s);
        self.layer_own_bounds(l, s, &frames, li, frame - l.start)
    }

    /// layerContentBounds: the layer's own box (a particle layer's emitter)
    /// carried by its main transform -- what Center Anchor and Fit to Main
    /// measure, a text's line box as it is.
    pub fn content_bounds(&mut self, s: &Scene, li: usize, frame: f64) -> Rect {
        let expanded = instances::expand(s);
        self.boxed_bounds(&expanded, li, frame, false)
    }

    /// threeDViewBox: what a side view frames -- the Main's own frame at depth
    /// 0, and the 3D layers' corners, the cameras and the lights over the
    /// frames given.
    pub fn three_d_view_box(&mut self, s: &Scene, moments: &[f64]) -> wavy_core::view3d::ViewBox {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let mut framed = wavy_core::view3d::ViewBox::of_main(s);
        let frames = Frames::new(s);
        for (li, l) in s.layers.iter().enumerate() {
            if !l.three_d || !l.visible || l.kind == "audio" || l.is_structure() {
                continue;
            }
            for &frame in moments {
                if frame < l.start || frame >= l.start + l.duration {
                    continue;
                }
                let t = frame - l.start;
                let world = frames.world_matrix(li, frame);
                if l.kind == "camera" {
                    framed.take(s, world.map([0.0; 3]));
                } else if l.kind == "light" {
                    let at = |slot: usize| frames.value(li, slot as i32, t) as f32;
                    framed.take(s, world.map([at(slot::ANCHOR_X), at(slot::ANCHOR_Y), at(slot::ANCHOR_Z)]));
                } else {
                    let r = self.content_bounds(s, li, frame);
                    for (x, y) in [(r.x, r.y), (r.x + r.w, r.y), (r.x + r.w, r.y + r.h), (r.x, r.y + r.h)] {
                        framed.take(s, world.map([x as f32, y as f32, 0.0]));
                    }
                }
            }
        }
        framed
    }

    /// How wide and tall a text layer's block is set (measuredTextSize);
    /// None when it has no letters to set.
    /// textPiecesOf: a text's lines (`per` 0), words (1) or letters (2): the
    /// words each holds, as typed, and its ink about the layer's middle.
    pub fn text_pieces(&mut self, l: &Layer, per: i32) -> Vec<(String, Rect)> {
        let Some(doc) = self.letters.doc(l) else { return Vec::new() };
        let raw = l.text.to_str().into_owned();
        let cased = match l.capitals {
            1 | 2 => raw.to_uppercase(),
            3 => raw.to_lowercase(),
            _ => raw.clone(),
        };
        let paragraphs: Vec<(&str, &str)> =
            raw.split('\n').zip(cased.split('\n')).map(|(r, c)| (r.strip_suffix('\r').unwrap_or(r), c.strip_suffix('\r').unwrap_or(c))).collect();
        // The text as typed for a byte range of the capitalised paragraph.
        let typed = |p: usize, from: usize, to: usize| -> String {
            let Some(&(r, c)) = paragraphs.get(p) else { return String::new() };
            let first = c.get(..from).map_or(0, |s| s.chars().count());
            let count = c.get(from..to).map_or(0, |s| s.chars().count());
            r.chars().skip(first).take(count).collect()
        };
        let place = doc.placement(text::vertical(l));
        let mut pieces: Vec<(usize, usize, usize, usize, Rect)> = Vec::new();
        for (i, g) in doc.glyphs.iter().enumerate() {
            let key = match per {
                0 => g.line,
                1 => g.word,
                _ => i,
            };
            let ink = raster::map_rect(&place, g.bounds);
            match pieces.last_mut() {
                Some(last) if last.0 == key && last.1 == g.paragraph => {
                    last.3 = g.bytes.1.max(last.3);
                    last.4 = last.4.united(&ink);
                }
                _ => pieces.push((key, g.paragraph, g.bytes.0, g.bytes.1, ink)),
            }
        }
        pieces.into_iter().map(|(_, p, from, to, ink)| (typed(p, from, to), ink)).filter(|(t, _)| !t.trim().is_empty()).collect()
    }

    /// textPiecesOf with where each piece stands in the text: its lines (`per` 0),
    /// words (1) or letters (2) -- those with something written in them -- as
    /// UTF-16 offsets into the text as typed and their ink about the layer's
    /// middle.
    pub fn text_ranges(&mut self, l: &Layer, per: i32) -> Vec<TextRange> {
        let Some(doc) = self.letters.doc(l) else { return Vec::new() };
        let raw = l.text.to_str().into_owned();
        let cased = match l.capitals {
            1 | 2 => raw.to_uppercase(),
            3 => raw.to_lowercase(),
            _ => raw.clone(),
        };
        // Where each paragraph starts in the text as typed, in UTF-16 units.
        let mut starts = Vec::new();
        let mut at = 0usize;
        for p in raw.split('\n') {
            starts.push(at);
            at += p.encode_utf16().count() + 1;
        }
        let paragraphs: Vec<(&str, &str)> = raw.split('\n').zip(cased.split('\n')).collect();
        // A byte range of the capitalised paragraph as offsets in the typed text, and the text there.
        let typed = |p: usize, from: usize, to: usize| -> Option<(usize, usize, bool)> {
            let &(r, c) = paragraphs.get(p)?;
            let first = c.get(..from).map_or(0, |s| s.chars().count());
            let count = c.get(from..to).map_or(0, |s| s.chars().count());
            let before: usize = r.chars().take(first).map(char::len_utf16).sum();
            let inside: usize = r.chars().skip(first).take(count).map(char::len_utf16).sum();
            let blank = r.chars().skip(first).take(count).collect::<String>().trim().is_empty();
            Some((starts[p] + before, starts[p] + before + inside, blank))
        };
        let place = doc.placement(text::vertical(l));
        let mut pieces: Vec<(usize, usize, usize, usize, Rect)> = Vec::new();
        for (i, g) in doc.glyphs.iter().enumerate() {
            let key = match per {
                0 => g.line,
                1 => g.word,
                _ => i,
            };
            let ink = raster::map_rect(&place, g.bounds);
            match pieces.last_mut() {
                Some(last) if last.0 == key && last.1 == g.paragraph => {
                    last.3 = g.bytes.1.max(last.3);
                    last.4 = last.4.united(&ink);
                }
                _ => pieces.push((key, g.paragraph, g.bytes.0, g.bytes.1, ink)),
            }
        }
        pieces
            .into_iter()
            .filter_map(|(_, p, from, to, ink)| {
                let (from, to, blank) = typed(p, from, to)?;
                (!blank).then_some(TextRange { from, to, ink })
            })
            .collect()
    }

    /// textLettersBox: where a text's ink lies about the layer's middle.
    pub fn letters_box(&mut self, l: &Layer) -> Option<Rect> {
        self.letters.measure(l)?.2
    }

    pub fn text_size(&mut self, l: &Layer) -> Option<(f64, f64)> {
        self.letters.measure(l).map(|(w, h, _)| (w, h))
    }

    /// A text layer's letters as one outline in the layer's own space, where
    /// they are drawn (Create Shapes from Text); None with no letters.
    pub fn text_outline(&mut self, l: &Layer) -> Option<tiny_skia::Path> {
        let doc = self.letters.doc(l)?;
        let mut all = PathBuilder::new();
        for g in &doc.glyphs {
            all.push_path(&g.path);
        }
        all.finish()?.transform(affine(&doc.placement(text::vertical(l))))
    }

    fn boxed_bounds(&mut self, s: &Scene, li: usize, frame: f64, onto_ink: bool) -> Rect {
        let Some(l) = s.layers.get(li) else { return Rect::NULL };
        let shown = shown_layer(s, li, frame);
        let l = shown.as_ref().unwrap_or(l);
        let frames = Frames::new(s);
        let t = frame - l.start;
        let mut bounds = if l.kind == "particles" {
            // Never smaller than a null layer's handle (particleEmitterBounds).
            let grab: f64 = 80.0;
            let w = grab.max(particles::setting(l, "emitterWidth"));
            let h = grab.max(particles::setting(l, "emitterHeight"));
            match particles::setting(l, "emitter").clamp(0.0, 4.0) as i32 {
                0 => Rect::new(-grab / 2.0, -grab / 2.0, grab, grab),
                1 => Rect::new(-w / 2.0, -grab / 4.0, w, grab / 2.0),
                _ => Rect::new(-w / 2.0, -h / 2.0, w, h),
            }
        } else {
            self.layer_own_bounds(l, s, &frames, li, t)
        };
        if onto_ink && l.kind == "text" {
            if let Some((_, _, Some(ink))) = self.letters.measure(l) {
                let ((cx, cy), (bx, by)) = (ink.center(), bounds.center());
                bounds = Rect::new(bounds.x + cx - bx, bounds.y + cy - by, bounds.w, bounds.h);
            }
        }
        if raster::has_main_transform(l) {
            bounds = raster::map_rect(&main_transform(l), bounds);
        }
        bounds
    }

    /// layerOutlineInMain: the outline the viewer draws round a layer, in
    /// the Main -- for a group not fitted to its pixels, the box round its
    /// layers.
    pub fn outline_in_main(&mut self, s: &Scene, li: usize, frame: f64) -> Vec<(f64, f64)> {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let Some(l) = s.layers.get(li) else { return Vec::new() };
        if l.kind == "group" && !(l.group_fitted && l.group_box[2] > 0.0 && l.group_box[3] > 0.0) {
            let mut around: Option<Rect> = None;
            for (i, c) in s.layers.iter().enumerate() {
                if c.group_id != l.id || !draws_at(c, frame) {
                    continue;
                }
                let part = self.outline_in_main(s, i, frame);
                if let Some(r) = bounds_of(&part) {
                    around = Some(around.map_or(r, |a| a.united(&r)));
                }
            }
            return around.map_or_else(Vec::new, |r| vec![(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())]);
        }
        // A 3D model by the box round it as the camera sees it: its plane
        // alone is a line once it is turned side on.
        if l.kind == "model" {
            let outline = model::place::outline_in_main(&Frames::new(s), li, frame);
            if !outline.is_empty() {
                return outline.into_iter().map(|p| (p[0], p[1])).collect();
            }
        }
        let b = self.selection_bounds(s, li, frame);
        let world = Frames::new(s).world_transform(li, frame);
        [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())].into_iter().map(|(x, y)| world.map(x, y)).collect()
    }

    /// A text layer's carets in the Main at `frame`: before each character
    /// and after the last, each its top and foot and its line; and the four
    /// corners of the text's box. Nothing for a text set along a path, which
    /// places its letters itself.
    pub fn text_carets(&mut self, s: &Scene, li: usize, frame: f64) -> Option<([(f64, f64); 4], Vec<([(f64, f64); 2], usize)>)> {
        let l = s.layers.get(li).filter(|l| l.kind == "text" && !textpath::applied(l))?;
        let doc = self.letters.doc(l)?;
        let world = Frames::new(s).world_transform(li, frame);
        let place = doc.placement(text::vertical(l));
        let main = |x: f64, y: f64| {
            let (x, y) = place.map(x, y);
            world.map(x, y)
        };
        let corners = [main(0.0, 0.0), main(doc.width, 0.0), main(doc.width, doc.height), main(0.0, doc.height)];
        let carets = doc.carets(&l.text.to_str()).into_iter().map(|c| ([main(c.x, c.top), main(c.x, c.foot)], c.line)).collect();
        Some((corners, carets))
    }

    /// layerShowsAt: whether the layer shows something at a point of the
    /// Main, within `reach` of its pixels -- a picture by its pixels, a group
    /// by its layers, anything else by its box.
    pub fn shows_at(&mut self, s: &Scene, li: usize, frame: f64, at: (f64, f64), reach: f64, depth: u32) -> bool {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let Some(l) = s.layers.get(li) else { return false };
        if depth > 16 {
            return false;
        }
        let world = Frames::new(s).world_transform(li, frame);
        let Some(back) = world.inverted() else { return false };
        let local = back.map(at.0, at.1);
        if l.kind == "group" {
            let mut inside = at;
            if l.group_fitted && l.group_box[2] > 0.0 && l.group_box[3] > 0.0 && !l.three_d {
                let [x, y, w, h] = l.group_box;
                if !Rect::new(x, y, w, h).adjusted(-reach, -reach, reach, reach).contains(local.0, local.1) {
                    return false;
                }
                inside = local;
            }
            let children: Vec<usize> = (0..s.layers.len()).filter(|&i| s.layers[i].group_id == l.id && draws_at(&s.layers[i], frame)).collect();
            return children.into_iter().any(|i| self.shows_at(s, i, frame, inside, reach, depth + 1));
        }
        if l.kind == "image" {
            if let Some(picture) = self.picture(l) {
                let mut content = local;
                if raster::has_main_transform(l) {
                    let Some(m) = raster::inverted(&main_transform(l)) else { return false };
                    content = m.map(local.0, local.1);
                }
                let (w, h) = (f64::from(picture.width()), f64::from(picture.height()));
                let pixel = (content.0 + w / 2.0, content.1 + h / 2.0);
                let per_pixel = world.m11().hypot(world.m12()).max(1e-6);
                return picture_at(&picture, pixel, reach / per_pixel);
            }
        }
        if l.kind == "model" {
            let outline = model::place::outline_in_main(&Frames::new(s), li, frame);
            if !outline.is_empty() {
                return inside_outline(&outline, at);
            }
        }
        self.selection_bounds(s, li, frame).adjusted(-5.0, -5.0, 5.0, 5.0).contains(local.0, local.1)
    }

    /// layerPaintOrder: the layers as they are drawn, the bottom first.
    pub fn draw_order(&self, s: &Scene, frame: f64) -> Vec<usize> {
        paint_order(s, &Frames::new(s), frame)
    }

    /// packEffectInput: the picture going into effect `effect` of layer
    /// `index` at Main frame `frame` -- the layer alone and unmoved, without
    /// that effect and the ones after it, its content box one pixel to a
    /// pixel; for an Effect Layer what lies beneath it in the Main, where it
    /// acts -- no longer than 2560 pixels along its longest edge, as
    /// straight float RGBA, rows top down, with its width and height; and
    /// what it is, or why there is none.
    #[allow(clippy::type_complexity)]
    pub fn effect_input(&mut self, s: &Scene, index: usize, effect: &str, frame: f64) -> (Option<(Vec<f32>, usize, usize)>, String) {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let shown = with_shown(s, frame);
        let s = shown.as_ref().unwrap_or(s);
        let Some(l) = s.layers.get(index) else { return (None, "no frame (the layer is gone)".into()) };
        let at = frame - l.start;
        if at < 0.0 || at >= l.duration {
            return (None, "no frame (the layer isn't on at the playhead)".into());
        }
        // Longest edge handed over, as After Effects' capture keeps it.
        const MOST: f64 = 2560.0;
        let held = |w: u32, h: u32| {
            let longest = f64::from(w.max(h));
            if longest <= MOST {
                (w, h)
            } else {
                ((f64::from(w) * MOST / longest).round().max(1.0) as u32, (f64::from(h) * MOST / longest).round().max(1.0) as u32)
            }
        };
        // Hidden rather than removed: what is parented to them or reads them
        // in an expression still finds them, and a camera still looks.
        let kept = |o: &Layer| matches!(o.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio");
        let mut only = s.clone();
        only.exposure = 0.0;
        only.motion_blur = false;
        // This effect and the ones after it are what the picture goes into.
        let order = effects::effect_order(l);
        let from = order.iter().position(|n| n == effect).unwrap_or(0);
        {
            let target = Arc::make_mut(&mut only.layers[index]);
            for name in &order[from..] {
                target.hidden_effects.insert(name, wavy_core::project::Json::Bool(true));
            }
        }
        let (pixmap, note) = if l.kind == "effect" {
            // Everything beneath it, as it lies in the Main, where the layer acts.
            for i in 0..index {
                if !kept(&only.layers[i]) && only.layers[i].visible {
                    Arc::make_mut(&mut only.layers[i]).visible = false;
                }
            }
            Arc::make_mut(&mut only.layers[index]).visible = true;
            let (fw, fh) = (s.width.max(1) as u32, s.height.max(1) as u32);
            let (w, h) = held(fw, fh);
            let frames = Frames::new(s);
            let mut b = self.layer_bounds(l, s, &frames, index, at);
            if raster::has_main_transform(l) {
                b = raster::map_rect(&main_transform(l), b);
            }
            let to_device = frames.world_transform(index, frame).then(&Transform::from_scale(f64::from(w) / f64::from(fw), f64::from(h) / f64::from(fh)));
            let a = raster::map_rect(&to_device, b);
            let (x0, y0) = (a.x.floor().max(0.0) as u32, a.y.floor().max(0.0) as u32);
            let (x1, y1) = ((a.right().ceil().max(0.0) as u32).min(w), (a.bottom().ceil().max(0.0) as u32).min(h));
            if x1 <= x0 || y1 <= y0 {
                return (None, "no frame (the Effect Layer covers nothing in the Main)".into());
            }
            let whole = self.render(&only, frame, w, h);
            let mut cut = Pixmap::new(x1 - x0, y1 - y0).expect("a size");
            let row = (x1 - x0) as usize * 4;
            for y in y0..y1 {
                let from = (y as usize * w as usize + x0 as usize) * 4;
                let to = (y - y0) as usize * row;
                cut.data_mut()[to..to + row].copy_from_slice(&whole.data()[from..from + row]);
            }
            let reduced = if (w, h) == (fw, fh) { ", full resolution".to_string() } else { format!(", reduced from the Main's {fw}x{fh}") };
            let note = format!("Wavy-Flo frame: what lies beneath the Effect Layer, {}x{}{reduced}", cut.width(), cut.height());
            (cut, note)
        } else {
            let b = self.content_bounds(s, index, frame);
            let (fw, fh) = ((b.w - 1e-6).ceil().max(1.0), (b.h - 1e-6).ceil().max(1.0));
            if b.is_empty() || !b.w.is_finite() || !b.h.is_finite() || fw > 32768.0 || fh > 32768.0 {
                return (None, "no frame (the layer has no size)".into());
            }
            for i in 0..only.layers.len() {
                let hide = i != index && !kept(&only.layers[i]) && only.layers[i].visible;
                if hide || only.layers[i].isolated || !only.layers[i].track_matte_id.is_empty() {
                    let other = Arc::make_mut(&mut only.layers[i]);
                    // Nothing uses this layer as a matte, so it is drawn; and
                    // alone, whoever is isolated in the Main.
                    other.track_matte_id = Wtf8::new();
                    other.isolated = false;
                    if hide {
                        other.visible = false;
                    }
                }
            }
            // The layer alone, unmoved: its content box on the frame. What
            // happens after its effects -- where it is put, turned, faded,
            // blended, matted, blurred by its motion -- is not part of it.
            {
                let target = Arc::make_mut(&mut only.layers[index]);
                target.visible = true;
                target.group_id = Wtf8::new();
                target.parent_id = Wtf8::new();
                target.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                target.three_d = false;
                target.motion_blur = false;
                target.repeater_enabled = false;
                target.blend_mode = Wtf8::from("normal");
                let (px, py) = (-l.main_x - b.x, -l.main_y - b.y);
                for (k, v) in [
                    (slot::POSITION_X, px),
                    (slot::POSITION_Y, py),
                    (slot::SCALE_X, 1.0),
                    (slot::SCALE_Y, 1.0),
                    (slot::ROTATION, 0.0),
                    (slot::OPACITY, 1.0),
                    (slot::ANCHOR_X, 0.0),
                    (slot::ANCHOR_Y, 0.0),
                ] {
                    target.p[k] = wavy_core::project::Property::with_base(v);
                }
            }
            only.width = fw as i32;
            only.height = fh as i32;
            let (w, h) = held(fw as u32, fh as u32);
            let reduced = if (w, h) == (fw as u32, fh as u32) { ", full resolution".to_string() } else { format!(", reduced from {fw}x{fh}") };
            (self.render(&only, frame, w, h), format!("Wavy-Flo frame: the layer before this effect, {w}x{h}{reduced}"))
        };
        // Straight float, as the effect's buttons are handed it.
        let mut straight = Vec::with_capacity(pixmap.data().len());
        for p in pixmap.pixels() {
            let c = p.demultiply();
            straight.extend([c.red(), c.green(), c.blue(), c.alpha()].map(|v| f32::from(v) / 255.0));
        }
        (Some((straight, pixmap.width() as usize, pixmap.height() as usize)), note)
    }

    /// hostEffectContentBox: the box a layer's effects are given -- what
    /// Sway's pins and an effect's points are fractions of -- in its own
    /// space after its main transform, at Main frame `frame`.
    pub fn effect_box(&mut self, s: &Scene, li: usize, frame: f64) -> Rect {
        let expanded = instances::expand(s);
        let s: &Scene = &expanded;
        let Some(l) = s.layers.get(li) else { return Rect::NULL };
        let shown = shown_layer(s, li, frame);
        let l = shown.as_ref().unwrap_or(l);
        let frames = Frames::new(s);
        let b = self.layer_bounds(l, s, &frames, li, frame - l.start);
        if raster::has_main_transform(l) {
            raster::map_rect(&main_transform(l), b)
        } else {
            b
        }
    }

    /// compositionToEffectBoxPercent: a point of the Main as a percentage of
    /// layer `li`'s effect box at `frame` -- where an effect's point is kept,
    /// so it stays on the picture whatever the layer's size, place or turn.
    /// None where the layer has no box or cannot be undone.
    pub fn effect_box_percent(&mut self, s: &Scene, li: usize, frame: f64, at: (f64, f64)) -> Option<(f64, f64)> {
        let b = self.effect_box(s, li, frame);
        if !(b.w > 0.0 && b.h > 0.0) {
            return None;
        }
        // A 3D layer's plane, seen through the camera, undone as well.
        let back = Frames::new(s).world_transform(li, frame).inverted()?;
        let (x, y) = back.map(at.0, at.1);
        let percent = ((x - b.x) / b.w * 100.0, (y - b.y) / b.h * 100.0);
        (percent.0.is_finite() && percent.1.is_finite()).then_some(percent)
    }

    /// A picture layer's picture (premultiplied), as it is drawn: from the
    /// project, or else its file.
    pub fn layer_picture(&mut self, l: &Layer) -> Option<Arc<Still>> {
        self.picture(l)
    }

    /// A picture layer's picture: from the project, or else its file; a
    /// video layer's, the footage set for this frame.
    fn picture(&mut self, l: &Layer) -> Option<Arc<Still>> {
        if l.kind == "video" {
            return self.footage.get(&l.id).map(|f| f.picture.clone());
        }
        let key = match &l.picture {
            Picture::Data(data) => self.data_key(&l.id, data.as_bytes()),
            _ if !l.path.is_empty() => fingerprint(l.path.as_bytes()),
            _ => return None,
        };
        if let Some(known) = self.pictures.get(&(l.id.clone(), key)) {
            return known.clone();
        }
        // Read by another of the program's renderers.
        if let Some(read) = self.decoded.get((key, self.files)) {
            self.pictures.insert((l.id.clone(), key), Some(read.clone()));
            return Some(read);
        }
        let read = match &l.picture {
            Picture::Data(data) => decode_data_url(data.as_bytes()),
            _ => wavy_media::images::read_image_file(&l.path.to_string()).ok().and_then(pixmap_of_read),
        };
        let read = read.map(|p| Arc::new(Still::from(p)));
        if let Some(read) = &read {
            self.decoded.put((key, self.files), read);
        }
        self.pictures.insert((l.id.clone(), key), read.clone());
        read
    }

    /// The fingerprint of a layer's picture kept in the project: worked out
    /// once and kept while the layer holds the same bytes in the same place
    /// (a picture of some megabytes is not read through every frame).
    fn data_key(&mut self, id: &Wtf8, bytes: &[u8]) -> u64 {
        let (at, len, sample) = (bytes.as_ptr() as usize, bytes.len(), sampled(bytes));
        if let Some(&(a, n, s, key)) = self.data_keys.get(id) {
            if (a, n, s) == (at, len, sample) {
                return key;
            }
        }
        let key = fingerprint(bytes);
        self.data_keys.insert(id.clone(), (at, len, sample, key));
        key
    }
}

/// A quick fingerprint of some of a picture's bytes, spread through it.
fn sampled(bytes: &[u8]) -> u64 {
    let n = bytes.len();
    if n <= 8192 {
        return fingerprint(bytes);
    }
    let mut h = fingerprint(&bytes[..1024]) ^ fingerprint(&bytes[n - 1024..]).rotate_left(17);
    for k in 1..64 {
        let at = n / 64 * k;
        h = (h ^ fingerprint(&bytes[at..at + 64])).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    h
}

/// posterizedTime: the layer's clock held in steps by Posterize Time.
fn posterized(packs: &packs::Packs, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64) -> f64 {
    let id = "Posterize Time";
    if !l.applied_effects.bool_or(id, false) || l.hidden_effects.bool_or(id, false) {
        return t;
    }
    let mut rate = 12.0;
    if let Some(e) = packs.effect(id) {
        if let Some(&v) = packs::values(l, e, frames, li, t).first() {
            rate = f64::from(v);
        }
    }
    let rate = rate.clamp(0.1, 1000.0);
    let step = f64::from(s.fps.max(1)) / rate;
    if step <= 1.0 + 1e-9 {
        return t;
    }
    (t / step + 1e-6).floor() * step
}

/// The copies Time Trails lays under a layer (layerTimeTrails): how far apart
/// in frames, how many, the newest one's strength, how much each fades, and
/// how they are laid (0 in the layer's own blend, 1 added, 2 screened).
struct Trails {
    spacing: f64,
    copies: i32,
    opacity: f64,
    fade: f64,
    mode: i64,
}

fn time_trails(packs: &packs::Packs, l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<Trails> {
    let id = "Time Trails";
    if !l.applied_effects.bool_or(id, false) || l.hidden_effects.bool_or(id, false) {
        return None;
    }
    let v = packs::values(l, packs.effect(id)?, frames, li, t);
    if v.len() < 5 {
        return None;
    }
    let trails = Trails {
        spacing: f64::from(v[0]).clamp(-120.0, 120.0),
        copies: (f64::from(v[1]).round() as i32).clamp(0, 60),
        opacity: (f64::from(v[2]) / 100.0).clamp(0.0, 1.0),
        fade: (f64::from(v[3]) / 100.0).clamp(0.0, 1.0),
        mode: (f64::from(v[4]).round() as i64).clamp(0, 2),
    };
    (trails.spacing.abs() >= 1e-6 && trails.opacity > 0.0 && trails.copies > 0).then_some(trails)
}

/// repeaterCopyCount.
fn repeater_copies(l: &Layer) -> usize {
    repeater_range(l).len()
}

/// The copies of the layer's Repeater that are drawn, row after row: all there
/// are, or the one of them asked for.
fn repeater_range(l: &Layer) -> std::ops::Range<usize> {
    let (across, rows) = l.repeated();
    l.repeater_only.map_or(0..across * rows, |copy| copy as usize..copy as usize + 1)
}

/// Copy `copy`'s offset (across and in depth), its turn in degrees and its
/// scale: those of its place in the row, and the way to its row.
fn repeater_copy(l: &Layer, copy: usize) -> ((f64, f64), f64, f64, f64) {
    let (across, _) = l.repeated();
    let ((x, y), z, angle, scale) = repeater_step(l, (copy % across) as f64 + l.repeater_offset);
    match (copy / across) as f64 {
        0.0 => ((x, y), z, angle, scale),
        row => ((x + row * l.repeater_row_x, y + row * l.repeater_row_y), z + row * l.repeater_row_z, angle, scale),
    }
}

/// repeaterCopyTransform: copy `step`'s offset (across and in depth), its
/// turn in degrees and its scale; a spiral composes the step `step` times
/// over, in closed form so a fractional step moves smoothly along it.
fn repeater_step(l: &Layer, step: f64) -> ((f64, f64), f64, f64, f64) {
    let angle = step * l.repeater_rotation;
    let scale = 0.0001f64.max(l.repeater_scale / 100.0).powf(step);
    let (px, py, pz) = (l.repeater_position_x, l.repeater_position_y, l.repeater_position_z);
    if !l.repeater_spiral {
        return ((step * px, step * py), step * pz, angle, scale);
    }
    let theta = l.repeater_rotation * std::f64::consts::PI / 180.0;
    let sc = 0.0001f64.max(l.repeater_scale / 100.0);
    // The planar step as a complex number, s e^{i theta}.
    let (re, im) = (sc * theta.cos(), sc * theta.sin());
    let (dre, dim) = (re - 1.0, im);
    let series = if dre.hypot(dim) < 1e-9 {
        (step, 0.0)
    } else {
        // (z^step - 1) / (z - 1), z^step by its modulus and argument.
        let (r, a) = (re.hypot(im), im.atan2(re));
        let (pr, pa) = (r.powf(step), a * step);
        let (nre, nim) = (pr * pa.cos() - 1.0, pr * pa.sin());
        let d = dre * dre + dim * dim;
        ((nre * dre + nim * dim) / d, (nim * dre - nre * dim) / d)
    };
    let offset = (series.0 * px - series.1 * py, series.0 * py + series.1 * px);
    let series_z = if (sc - 1.0).abs() < 1e-9 { step } else { (sc.powf(step) - 1.0) / (sc - 1.0) };
    (offset, series_z * pz, angle, scale)
}

/// repeaterTransform: a 2D copy's place in the layer's own space.
fn repeater_transform(l: &Layer, copy: usize) -> Transform {
    let ((ox, oy), _, angle, scale) = repeater_copy(l, copy);
    let mut t = Transform::from_translate(ox, oy);
    t.rotate(angle);
    t.scale(scale, scale);
    t
}

/// projectRepeaterCopy: a 3D copy's plane as the camera sees it.
/// repeaterCopyWorldMatrix: a copy's plane in the scene.
pub(crate) fn repeater_copy_world(frames: &Frames, l: &Layer, li: usize, frame: f64, copy: usize) -> wavy_core::project::matrix::Matrix4 {
    let mut model = frames.world_matrix(li, frame);
    if l.repeater_enabled {
        let ((ox, oy), oz, angle, scale) = repeater_copy(l, copy);
        model.translate(ox as f32, oy as f32, oz as f32);
        model.rotate(angle as f32, 0.0, 0.0, 1.0);
        model.scale(scale as f32, scale as f32, scale as f32);
    }
    model
}

fn project_repeater_copy(s: &Scene, frames: &Frames, l: &Layer, li: usize, frame: f64, copy: usize) -> Transform {
    let ((ox, oy), oz, angle, scale) = repeater_copy(l, copy);
    let mut model = frames.world_matrix(li, frame);
    model.translate(ox as f32, oy as f32, oz as f32);
    model.rotate(angle as f32, 0.0, 0.0, 1.0);
    model.scale(scale as f32, scale as f32, scale as f32);
    let (view, zoom) = frames.camera_view(frame);
    let m = view.mul(&model);
    let (cx, cy, z) = (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0, zoom);
    let e = |r: usize, c: usize| f64::from(m.at(r, c));
    Transform::projective(
        z * e(0, 0) + cx * e(2, 0),
        z * e(1, 0) + cy * e(2, 0),
        e(2, 0),
        z * e(0, 1) + cx * e(2, 1),
        z * e(1, 1) + cy * e(2, 1),
        e(2, 1),
        z * e(0, 3) + cx * e(2, 3),
        z * e(1, 3) + cy * e(2, 3),
        e(2, 3),
    )
}

/// The active camera's Depth of Field at a frame.
struct Lens {
    focal: f64,
    f_stop: f64,
    /// How far off it is sharp.
    focus: f64,
    level: f64,
    /// The Main's pixels across.
    width: f64,
}

/// A frame of film's width.
const SENSOR: f64 = 36.0;

impl Lens {
    /// None where nothing is blurred by it.
    fn of(s: &Scene, frames: &Frames, frame: f64) -> Option<Lens> {
        // A viewer looking from another side looks through no camera's lens.
        if s.view_camera_on {
            return None;
        }
        let (ci, camera) = frames.cameras_showing(frame).map(|ci| (ci, &s.layers[ci])).next()?;
        let level = camera.dof_blur_level.max(0.0) / 100.0;
        if !camera.dof_enabled || level <= 0.0 {
            return None;
        }
        let f_stop = camera.dof_f_stop.max(0.5);
        let width = f64::from(s.width.max(1));
        let zoom = frames.value(ci, slot::CAMERA_ZOOM as i32, frame - camera.start).max(1.0);
        let focal = zoom * SENSOR / width;
        let focus = frames.focus_distance(ci, frame);
        (focus > focal).then_some(Lens { focal, f_stop, focus, level, width })
    }

    /// layerDepthOfFieldBlur: how much it blurs what lies so deep -- the thin
    /// lens's circle of confusion there, in the Main's pixels, as a radius, held
    /// to 100.
    fn blur(&self, subject: f64) -> f64 {
        if subject <= 0.0 {
            return 0.0;
        }
        let coc = (self.focal * self.focal / self.f_stop) * (subject - self.focus).abs() / (subject * (self.focus - self.focal));
        (coc * self.width / SENSOR * 0.5 * self.level).clamp(0.0, 100.0)
    }
}

/// How much the active camera's Depth of Field blurs a 3D layer.
fn depth_of_field_blur(l: &Layer, s: &Scene, frames: &Frames, li: usize, frame: f64) -> f64 {
    if !l.three_d || matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty") {
        return 0.0;
    }
    let Some(lens) = Lens::of(s, frames, frame) else { return 0.0 };
    let (view, _) = frames.camera_view(frame);
    // (A copy drawn apart is seen where it is.)
    let world = l.repeater_only.map_or_else(|| frames.world_matrix(li, frame), |copy| repeater_copy_world(frames, l, li, frame, copy as usize));
    lens.blur(f64::from(view.mul(&world).map([0.0, 0.0, 0.0])[2]))
}

/// A length in a picture's pixels without the last digits working it out leaves
/// in it, where it is a whole number of them or some 64ths more: an effect that
/// counts from the pixel an edge of the layer lies in then finds the same one
/// however the picture is cut.
fn exact(v: f64) -> f64 {
    let near = (v * 64.0).round() / 64.0;
    if (v - near).abs() < 1e-6 { near } else { v }
}

/// Whether four corners, one after another round, have a picture `width` by
/// `height` wholly between them (to a thousandth of a pixel).
fn covers(corners: &[(f64, f64); 4], width: u32, height: u32) -> bool {
    let (w, h) = (f64::from(width), f64::from(height));
    let side = |k: usize| (corners[k], corners[(k + 1) % 4]);
    let way = (0..4).map(|k| side(k)).map(|((ax, ay), (bx, by))| ax * by - bx * ay).sum::<f64>().signum();
    (0..4).all(|k| {
        let ((ax, ay), (bx, by)) = side(k);
        let long = (bx - ax).hypot(by - ay);
        let within = |x: f64, y: f64| ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) * way >= -1e-3 * long;
        long > 0.0 && within(0.0, 0.0) && within(w, 0.0) && within(w, h) && within(0.0, h)
    })
}

/// Frames made with nothing left on the card after it could not make a picture
/// it was asked for, before it is trusted again.
const WARY: u32 = 120;

/// An Effect Layer over what lies beneath it.
struct Under<'a> {
    l: &'a Layer,
    s: &'a Scene,
    frames: &'a Frames<'a>,
    li: usize,
    /// Its own frame.
    t: f64,
    placed: &'a Transform,
    view_t: &'a Transform,
    view: Sk,
    opacity: f64,
}

impl Under<'_> {
    /// The frame's pixels to one of the layer's.
    fn scale(&self) -> f64 {
        let to_device = self.placed.then(self.view_t);
        0.0001f64.max(to_device.m11().hypot(to_device.m12())).max(to_device.m21().hypot(to_device.m22()))
    }

    fn chain<'c>(&'c self, packs: &'c packs::Packs, host: Option<&'c dyn host::HostEffects>, read: bool) -> effects::Chain<'c> {
        effects::Chain { packs, host, frames: self.frames, li: self.li, t: self.t, fps: self.s.fps, linear_light: self.s.linear_light, source_at: None, other_layer: None, follow: None, read, boxed: &[], soft: None }
    }
}

/// Where an Effect Layer acts.
enum Acts {
    /// On the whole of the frame, all of it.
    Whole,
    /// As far as `area` covers it: its effects are run over the part of the
    /// frame at `at`, `size` large, of which `content` is the box they are to
    /// fill -- and those that go by that box over what `boxed` has of it for each.
    Part { area: tiny_skia::Mask, at: (usize, usize), size: (u32, u32), content: Rect, boxed: Vec<(u64, wavy_gpu::Part)> },
}

/// effectLayerDoesSomething: an Effect Layer with an effect on.
fn effect_layer_does_something(l: &Layer) -> bool {
    let hidden = |n: &str| l.hidden_effects.bool_or(n, false);
    if (l.blur != 0.0 && !hidden("Gaussian Blur")) || (l.glow != 0.0 && !hidden("Glow")) || (l.shadow != 0.0 && !hidden("Drop Shadow")) {
        return true;
    }
    l.applied_effects.members().iter().any(|m| m.value.to_bool(false) && !hidden(&m.key.to_str()))
}

/// A layer being drawn and where: what drawLayer and its picture need.
struct Job<'a> {
    l: &'a Layer,
    s: &'a Scene,
    frames: &'a Frames<'a>,
    li: usize,
    /// The layer's frame it is drawn at, and the one its effects are read at.
    t: f64,
    look: f64,
    /// The layer's main transform.
    main: &'a Transform,
    /// The layer's own space to the Main's, its main transform in it.
    world: &'a Transform,
    /// The painter's: the layer's space (after its main transform) to the
    /// frame's pixels.
    painter: &'a Transform,
    /// The same at the moment its effects are read at.
    seen: &'a Transform,
    /// How much the camera's Depth of Field blurs it.
    focus: f64,
    /// The moments what it draws is averaged over ahead of its effects; none:
    /// as it is at `t`.
    smear: &'a [f64],
    /// The Main's space to the frame's pixels.
    view: Sk,
    animated: bool,
    opacity: f64,
    /// The frame, in pixels.
    whole: Rect,
}

/// So many of a picture's pixels round what the frame shows of it are read as it is laid.
const ROUND_SHOWN: f64 = 3.0;

/// Where a layer lies in its frame, and the frame in its Main: what a picture
/// of another layer as seen from it depends on besides both.
fn placed_key(j: &Job) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?} {:?} {:?} {:?}", j.seen, j.main, j.view, j.whole).hash(&mut h);
    h.finish()
}

/// What a camera's lens does: a layer's effects with nothing but its blur.
fn lens(focus: f64) -> Layer {
    let mut l = Layer::new();
    l.id = Wtf8::default();
    l.blur = focus;
    l
}

/// Told apart from a picture kept by its layer's settings alone.
const FOLLOWED: u64 = 0x666f_6c6c_6f77;
/// Told apart from the same picture sharp (out_of_focus).
const FOCUS: u64 = 0x0066_6f63_7573;
/// The clear pictures a renderer keeps for the next: a pass's, a pass's inside
/// it, and those its lanes draw on.
const SPARES: usize = 12;
/// How long after it was last asked for something a thread that draws is still at work: a
/// hand that comes back to what it dragged finds all as it was.
const AT_WORK: std::time::Duration = std::time::Duration::from_secs(5);

/// Pixels up to which a dragged layer's picture is of all of it, and what its
/// effects may take to be run while a drag waits.
const DRAG_WHOLE: f64 = 16_777_216.0;
const QUICK_TAKES: f64 = 8.0;
/// The same for all the pictures of a frame together.
const QUICK_FRAME: f64 = 12.0;

/// The `w` x `h` pixels of `whole` from (`x`, `y`).
fn cut_from(whole: &Pixmap, x: u32, y: u32, w: u32, h: u32) -> Pixmap {
    let mut part = Pixmap::new(w, h).expect("a size");
    let (from_row, to_row) = (whole.width() as usize * 4, w as usize * 4);
    for row in 0..h as usize {
        let from = (y as usize + row) * from_row + x as usize * 4;
        part.data_mut()[row * to_row..][..to_row].copy_from_slice(&whole.data()[from..from + to_row]);
    }
    part
}

/// The most pixels a layer picture made on the window's thread during a drag
/// may have (set_quick): one of 512 x 512 with its effects takes a few
/// milliseconds; past it, tens.
const QUICK_MAKES: f64 = 262_144.0;

/// A clear picture `w` x `h`, unless that is no picture or one too large.
fn picture_of(w: f64, h: f64) -> Option<Pixmap> {
    if !(w >= 1.0 && h >= 1.0) || w * h > 268_435_456.0 {
        return None;
    }
    Pixmap::new(w as u32, h as u32)
}

/// A quick fingerprint of bytes, to know a picture read before.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// A picture file as read, premultiplied as tiny-skia holds one -- straight
/// RGBA premultiplied as Qt premultiplies it (qPremultiply) when the
/// picture is drawn.
fn pixmap_of_read(read: wavy_media::images::Read) -> Option<Pixmap> {
    let mut data = read.rgba;
    if !read.premultiplied {
        for px in data.chunks_exact_mut(4) {
            pixels::premultiply8(px);
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(read.width, read.height)?)
}

/// "data:image/png;base64,...": the picture it holds.
fn decode_data_url(url: &[u8]) -> Option<Pixmap> {
    let comma = url.iter().position(|&b| b == b',')?;
    let bytes = base64(&url[comma + 1..]);
    // As QImage::loadFromData reads it, then brought into sRGB.
    wavy_media::images::read_image_bytes(&bytes, false).ok().and_then(pixmap_of_read)
}

/// Base64 read as QByteArray::fromBase64 reads it: what is not of the
/// alphabet skipped.
pub fn base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in text {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// A video layer's picture for the frame, and the footage's own size it
/// stands for (a picture made smaller for a viewer is drawn that big).
#[derive(Clone)]
pub struct Footage {
    pub picture: Arc<Still>,
    pub width: f64,
    pub height: f64,
}

impl Footage {
    /// A picture at the footage's own size.
    pub fn whole(picture: Pixmap) -> Footage {
        let (width, height) = (f64::from(picture.width()), f64::from(picture.height()));
        Footage { picture: Arc::new(picture.into()), width, height }
    }

    /// A picture as it was decoded, of footage `own` large or as large as it is.
    pub fn read(picture: &wavy_media::Picture, own: Option<(u32, u32)>) -> Option<Footage> {
        let size = tiny_skia::IntSize::from_wh(picture.width, picture.height)?;
        let still = Still::from(Pixmap::from_vec(picture.to_rgba(), size)?);
        // (One with alpha is looked at, should anyone ask.)
        let still = if picture.alpha { still } else { still.known_opaque(true) };
        let (w, h) = own.unwrap_or((picture.width, picture.height));
        Some(Footage { picture: Arc::new(still), width: f64::from(w), height: f64::from(h) })
    }
}

/// footageSource: the file a video layer's pictures are read from -- a
/// numbered run of pictures named with its rate after a bar.
pub fn footage_source(l: &Layer) -> String {
    let path = l.path.to_string();
    if l.kind != "video" || !wavy_media::sequence::is_image_sequence_name(&path) {
        return path;
    }
    let fps = l.extra.get("footageFps").map_or(0.0, |v| v.to_double(0.0));
    format!("{path}|{}", if fps > 0.0 { fps.min(1000.0) } else { 30.0 })
}

/// footageAt: a video layer's footage at its frame `t`, for an effect that
/// reads the frames around the one drawn -- decoded by a reader this thread
/// keeps for the layer, which reads on from one frame to the next rather
/// than seeking for each (at most eight kept).
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn footage_at(l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32) -> Option<Footage> {
    use std::cell::RefCell;
    use wavy_media::footage::{footage_read, layer_footage_time};
    thread_local! {
        static READERS: RefCell<HashMap<Wtf8, wavy_media::native::Media>> = RefCell::new(HashMap::new());
    }
    let read = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        if !readers.contains_key(&l.id) {
            if readers.len() >= 8 {
                readers.clear();
            }
            readers.insert(l.id.clone(), wavy_media::native::Media::new().ok()?);
        }
        let media = readers.get_mut(&l.id)?;
        let time = layer_footage_time(l, frames, li, t, fps);
        match footage_read(media, &footage_source(l), time, l.frame_blend) {
            Ok((read, _, _)) => film::Film::new(read),
            Err(_) => {
                readers.remove(&l.id);
                None
            }
        }
    });
    read?.made()
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
fn footage_at(_: &Layer, _: &Frames, _: usize, _: f64, _: i32) -> Option<Footage> {
    None
}

/// A video layer's footage at its frame `t` (premultiplied), for what reads
/// a picture of it -- the Subject Brush -- by the reader this thread keeps.
pub fn footage_picture(l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32) -> Option<Arc<Still>> {
    footage_at(l, frames, li, t, fps).map(|f| f.picture)
}

/// Where a layer's own space goes: through its world transform (which may
/// be a 3D layer's projective one) and then to the frame's pixels.
pub struct Placed<'a> {
    pub world: &'a Transform,
    pub view: Sk,
}

impl Placed<'_> {
    /// All of it at once, rows of a 3 x 3: a point of the layer first through
    /// the world, then the view.
    pub(crate) fn rows(&self) -> [f64; 9] {
        let (w, v) = (self.world, self.view);
        let row = |x: f64, y: f64, d: f64, kx: f32, ky: f32, k: f32| x * f64::from(kx) + y * f64::from(ky) + d * f64::from(k);
        let line = |kx: f32, ky: f32, k: f32| [row(w.m11(), w.m12(), w.m13(), kx, ky, k), row(w.m21(), w.m22(), w.m23(), kx, ky, k), row(w.dx(), w.dy(), w.m33(), kx, ky, k)];
        let ([a, b, c], [d, e, f], [g, h, i]) = (line(v.sx, v.kx, v.tx), line(v.ky, v.sy, v.ty), line(0.0, 0.0, 1.0));
        [a, b, c, d, e, f, g, h, i]
    }

    /// Whether the transform is affine: tiny-skia takes it whole; otherwise
    /// every point is put through it as it is added.
    pub fn is_affine(&self) -> bool {
        self.world.is_affine()
    }

    /// The transform tiny-skia draws a path with: the whole one when it is
    /// affine, just the view when the points were placed already.
    pub fn affine(&self) -> Sk {
        if self.is_affine() {
            affine(self.world).post_concat(self.view)
        } else {
            self.view
        }
    }

    fn point(&self, x: f64, y: f64) -> (f32, f32) {
        if self.is_affine() {
            (x as f32, y as f32)
        } else {
            let (px, py) = self.world.map(x, y);
            (px as f32, py as f32)
        }
    }

    pub fn move_to(&self, pb: &mut PathBuilder, x: f64, y: f64) {
        let (x, y) = self.point(x, y);
        pb.move_to(x, y);
    }

    pub fn line_to(&self, pb: &mut PathBuilder, x: f64, y: f64) {
        let (x, y) = self.point(x, y);
        pb.line_to(x, y);
    }

    /// (A curve by its points alone: where the layer is seen in space, perspective.rs knows
    /// whether that is where it goes.)
    pub(crate) fn quad_to(&self, pb: &mut PathBuilder, x1: f64, y1: f64, x: f64, y: f64) {
        let (x1, y1) = self.point(x1, y1);
        let (x, y) = self.point(x, y);
        pb.quad_to(x1, y1, x, y);
    }

    pub(crate) fn cubic_to(&self, pb: &mut PathBuilder, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        let (x1, y1) = self.point(x1, y1);
        let (x2, y2) = self.point(x2, y2);
        let (x, y) = self.point(x, y);
        pb.cubic_to(x1, y1, x2, y2, x, y);
    }

    /// The way of a picture made `w` x `h` about the layer's middle -- footage
    /// whose picture was made smaller than it is -- or at its own size.
    fn way_of(&self, picture: &Pixmap, w: f64, h: f64) -> raster::Way {
        let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
        let v = self.view;
        let view = Transform::affine(f64::from(v.sx), f64::from(v.ky), f64::from(v.kx), f64::from(v.sy), f64::from(v.tx), f64::from(v.ty));
        if (w, h) != (pw, ph) && w > 0.0 && h > 0.0 {
            let place = Transform::affine(w / pw, 0.0, 0.0, h / ph, -w / 2.0, -h / 2.0).then(self.world).then(&view);
            return if place.is_affine() { raster::Way::Read(affine(&place)) } else { raster::Way::Through(place) };
        }
        let (w, h) = (pw as f32, ph as f32);
        if self.is_affine() {
            return raster::Way::Read(Sk::from_translate(-w / 2.0, -h / 2.0).post_concat(self.affine()));
        }
        // Seen in 3D: read point by point through the projection.
        raster::Way::Through(Transform::from_translate(f64::from(-w / 2.0), f64::from(-h / 2.0)).then(self.world).then(&view))
    }
}

/// A picture drawn through an affine transform, read between its pixels,
/// SourceOver at `opacity` (draw_pixmap with Bilinear), on the workers. The
/// box it may have drawn in, when known.
pub fn draw_smooth(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32) -> Option<[u32; 4]> {
    draw_read(onto, picture, transform, opacity, tiny_skia::FilterQuality::Bilinear)
}

/// How a picture or video layer is read between its pixels: smooth, or each
/// pixel a hard square (Layer > Sampling > Pixel Art).
fn read_of(l: &Layer) -> tiny_skia::FilterQuality {
    if (l.kind == "image" || l.kind == "video") && l.extra.get("sampling").is_some_and(|v| v.to_double(0.0) >= 1.0) {
        tiny_skia::FilterQuality::Nearest
    } else {
        tiny_skia::FilterQuality::Bilinear
    }
}

/// draw_smooth, read as `quality` says.
pub fn draw_read(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32, quality: tiny_skia::FilterQuality) -> Option<[u32; 4]> {
    draw_read_over(onto, picture, transform, opacity, quality, lay::With::default())
}

/// The same, told where the picture is clear, and dressed.
fn draw_read_over(onto: &mut Pixmap, picture: &Pixmap, transform: Sk, opacity: f32, quality: tiny_skia::FilterQuality, with: lay::With) -> Option<[u32; 4]> {
    let drawn = lay::draw_image_over(onto, picture, transform, opacity, quality, with);
    if drawn.is_none() {
        let paint = PixmapPaint { opacity, quality, ..PixmapPaint::default() };
        if let Some(dress) = with.dress {
            // Read as it can be, and dressed after.
            let mut apart = Pixmap::new(onto.width(), onto.height())?;
            apart.draw_pixmap(0, 0, picture.as_ref(), &paint, transform, None);
            return Some(lay::put_dressed(onto, &apart, 0, 0, dress));
        }
        onto.draw_pixmap(0, 0, picture.as_ref(), &paint, transform, None);
    }
    drawn
}

/// Whether a point is inside an outline, by the odd-even rule.
fn inside_outline(points: &[[f64; 2]], at: (f64, f64)) -> bool {
    let mut inside = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a[1] > at.1) != (b[1] > at.1) && at.0 < (b[0] - a[0]) * (at.1 - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// The layer without the blur, glow and shadow that are hidden; none where none of
/// them is.
fn without_hidden(l: &Layer) -> Option<Layer> {
    let hidden = |n: &str| l.hidden_effects.bool_or(n, false);
    let (blur, glow, shadow) = (l.blur != 0.0 && hidden("Gaussian Blur"), l.glow != 0.0 && hidden("Glow"), l.shadow != 0.0 && hidden("Drop Shadow"));
    if !(blur || glow || shadow) {
        return None;
    }
    let mut bare = l.clone();
    if blur {
        bare.blur = 0.0;
    }
    if glow {
        bare.glow = 0.0;
    }
    if shadow {
        bare.shadow = 0.0;
    }
    Some(bare)
}

/// Whether a layer draws at the frame, as the viewer picks it (drawsAt).
fn draws_at(l: &Layer, frame: f64) -> bool {
    let t = frame - l.start;
    l.visible && !l.casts_only() && t >= 0.0 && t < l.duration && l.kind != "camera" && l.kind != "light" && l.kind != "audio"
}

/// The box round points.
fn bounds_of(points: &[(f64, f64)]) -> Option<Rect> {
    let first = points.first()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.0, first.1, first.0, first.1);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// pictureAt: whether a picture is not clear within `reach` of a pixel.
fn picture_at(picture: &Pixmap, pixel: (f64, f64), reach: f64) -> bool {
    let r = (reach.ceil() as i32).clamp(0, 6);
    let (cx, cy) = (pixel.0.floor() as i32, pixel.1.floor() as i32);
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy > r * r + 1 {
                continue;
            }
            let (x, y) = (cx + dx, cy + dy);
            if x < 0 || y < 0 || x >= picture.width() as i32 || y >= picture.height() as i32 {
                continue;
            }
            if picture.pixel(x as u32, y as u32).is_some_and(|p| p.alpha() > 16) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod picking_tests {
    use super::*;

    /// Handwriting and Extrude together (scene3d_checks): the pen gives the
    /// letters their depth as it reaches them -- the end of the line has no
    /// sides yet while its start already stands, and depth still shows on
    /// what is written. Counted as ink, so it holds whatever face there is.
    #[test]
    fn the_back_of_a_solid_shows_its_picture() {
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.color = wavy_core::project::Color::rgba8(255, 0, 0, 255);
        l.duration = 10.0;
        l.three_d = true;
        l.p[slot::POSITION_X].base = 200.0;
        l.p[slot::POSITION_Y].base = 150.0;
        l.p[slot::SHAPE_WIDTH].base = 200.0;
        l.p[slot::SHAPE_HEIGHT].base = 120.0;
        l.p[slot::EXTRUDE_DEPTH].base = 40.0;
        l.p[slot::ROTATION_Y].base = 180.0;
        let s = Scene { width: 400, height: 300, frames: 10, layers: vec![Arc::new(l)], ..Scene::default() };
        let picture = Renderer::new().render(&s, 0.0, 400, 300);
        let middle = picture.pixel(200, 150).expect("a pixel");
        // The face's own red, not the side colour shaded on a flat cap.
        assert!(middle.red() >= 250 && middle.green() < 5, "{middle:?}");
    }

    #[test]
    fn extrude_follows_the_pen() {
        let mut text = Layer::new();
        text.kind = "text".into();
        text.text = "Wavy Flo Wavy".into();
        text.font_size = 72.0;
        text.duration = 10.0;
        text.three_d = true;
        text.p[slot::POSITION_X].base = 450.0;
        text.p[slot::POSITION_Y].base = 130.0;
        text.p[slot::EXTRUDE_DEPTH].base = 40.0;
        text.p[slot::ROTATION_Y].base = 25.0;
        text.p[slot::ROTATION_X].base = -10.0;
        let mut animation = wavy_core::project::Object::new();
        for (k, v) in [("enabled", wavy_core::project::Json::Bool(true)), ("write", wavy_core::project::Json::Bool(true))] {
            animation.insert(k, v);
        }
        for (k, v) in [("writeNib", 115.0), ("x", 0.0), ("y", 0.0), ("opacity", 100.0), ("scale", 100.0)] {
            animation.insert(k, wavy_core::project::Json::Double(v));
        }
        text.character_animation = animation;
        let scene_with = |progress: f64, depth: f64| {
            let mut l = text.clone();
            l.p[slot::STRENGTH_IN].base = progress * 100.0;
            l.p[slot::EXTRUDE_DEPTH].base = depth;
            Scene { width: 900, height: 260, frames: 10, layers: vec![Arc::new(l)], ..Scene::default() }
        };
        let ink = |picture: &Pixmap, from: u32, to: u32| {
            (0..picture.height()).map(|y| (from..to.min(picture.width())).filter(|&x| picture.pixel(x, y).is_some_and(|p| p.alpha() > 40)).count()).sum::<usize>()
        };
        let mut r = Renderer::new();
        let whole = r.render(&scene_with(1.0, 40.0), 0.0, 900, 260);
        let whole_right = ink(&whole, 560, 900);
        if whole_right == 0 {
            return; // no face to draw letters with here
        }
        let part = r.render(&scene_with(0.3, 40.0), 0.0, 900, 260);
        assert!(ink(&part, 560, 900) < whole_right / 4, "the end of the line has depth before the pen reaches it");
        assert!(ink(&part, 0, 300) > 0, "what has been written stands in depth");
        let flat = r.render(&scene_with(0.3, 0.0), 0.0, 900, 260);
        assert!(flat.data() != part.data(), "depth still shows on what is written");
    }

    #[test]
    fn points_picked_in_the_effect_box() {
        let mut s = Scene { width: 640, height: 360, fps: 30, frames: 30, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.duration = 30.0;
        l.p[slot::POSITION_X].base = 320.0;
        l.p[slot::POSITION_Y].base = 180.0;
        l.p[slot::SHAPE_WIDTH].base = 200.0;
        l.p[slot::SHAPE_HEIGHT].base = 100.0;
        s.layers.push(Arc::new(l));
        let mut r = Renderer::new();
        let b = r.effect_box(&s, 0, 0.0);
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // The box's corner and middle, in the Main.
        let corner = r.effect_box_percent(&s, 0, 0.0, (320.0 + b.x, 180.0 + b.y)).expect("a box");
        assert!(near(corner, (0.0, 0.0)), "{corner:?}");
        let middle = r.effect_box_percent(&s, 0, 0.0, (320.0 + b.x + b.w / 2.0, 180.0 + b.y + b.h / 2.0)).expect("a box");
        assert!(near(middle, (50.0, 50.0)), "{middle:?}");
        // Turned a quarter: the box's right edge points down.
        Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION].base = 90.0;
        let below = r.effect_box_percent(&s, 0, 0.0, (320.0, 180.0 + b.w / 2.0)).expect("a box");
        assert!(near(below, (100.0, 50.0)), "{below:?}");
        // A 3D layer tilted back, its plane seen through the camera: the
        // box's corner where it is drawn picked as the corner.
        let l = Arc::make_mut(&mut s.layers[0]);
        l.p[slot::ROTATION].base = 0.0;
        l.three_d = true;
        l.p[slot::ROTATION_X].base = 40.0;
        let world = Frames::new(&s).world_transform(0, 0.0);
        assert!(!world.is_affine());
        let corner = world.map(b.x, b.y);
        let picked = r.effect_box_percent(&s, 0, 0.0, corner).expect("a box");
        assert!((picked.0).abs() < 1e-6 && (picked.1).abs() < 1e-6, "{picked:?}");
    }
}

#[cfg(test)]
mod isolate_tests {
    use super::*;
    use wavy_core::project::Color as Paint;

    /// A 20 x 20 square of `color` with its middle at (`x`, 50).
    fn square(id: &str, x: f64, color: Paint) -> Layer {
        let mut l = Layer::new();
        l.kind = "rect".into();
        l.id = id.into();
        l.duration = 10.0;
        l.color = color;
        l.p[slot::SHAPE_WIDTH].base = 20.0;
        l.p[slot::SHAPE_HEIGHT].base = 20.0;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = 50.0;
        l
    }

    fn alphas(layers: Vec<Layer>) -> [u8; 3] {
        let s = Scene { width: 200, height: 100, fps: 30, frames: 10, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() };
        let picture = Renderer::new().render(&s, 0.0, 200, 100);
        [40, 100, 160].map(|x| picture.pixel(x, 50).map_or(0, |p| p.alpha()))
    }

    /// While a layer is isolated only the isolated ones are drawn; a hidden
    /// matte still cuts, and a solo inside a group says nothing of the Main.
    #[test]
    fn only_the_isolated_layers_are_drawn() {
        let (red, blue) = (Paint::rgba8(255, 0, 0, 255), Paint::rgba8(0, 0, 255, 255));
        let three = || vec![square("a", 40.0, red), square("b", 100.0, blue), square("c", 160.0, red)];
        assert_eq!(alphas(three()), [255, 255, 255]);
        let mut layers = three();
        layers[1].isolated = true;
        assert_eq!(alphas(layers), [0, 255, 0]);
        let mut layers = three();
        layers[0].isolated = true;
        layers[2].isolated = true;
        assert_eq!(alphas(layers), [255, 0, 255]);
        // Its matte, though not isolated: without it nothing would be cut.
        let mut layers = vec![square("a", 40.0, red), square("b", 100.0, blue)];
        layers[1].isolated = true;
        layers[1].track_matte_id = "a".into();
        assert_eq!(alphas(layers), [0, 0, 0]);
        let mut layers = three();
        layers[1].isolated = true;
        layers[1].group_id = "g".into();
        assert_eq!(alphas(layers)[0], 255);
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use wavy_core::project::{Color as Paint, Json, Object};

    /// A 20 x 20 red square at (40, 50) in a group, on a 200 x 100 Main.
    fn scene(group: impl FnOnce(&mut Layer)) -> Scene {
        let mut g = Layer::new();
        g.kind = "group".into();
        g.id = "group".into();
        g.duration = 10.0;
        group(&mut g);
        let mut square = Layer::new();
        square.kind = "rect".into();
        square.id = "square".into();
        square.group_id = "group".into();
        square.duration = 10.0;
        square.color = Paint::rgba8(255, 0, 0, 255);
        square.p[slot::SHAPE_WIDTH].base = 20.0;
        square.p[slot::SHAPE_HEIGHT].base = 20.0;
        square.p[slot::POSITION_X].base = 40.0;
        square.p[slot::POSITION_Y].base = 50.0;
        Scene { width: 200, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(g), Arc::new(square)], ..Scene::default() }
    }

    fn colour(picture: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        picture.pixel(x, y).map_or([0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()])
    }

    /// A group's effects run on its layers; one fitted to its pixels is
    /// moved and scaled by its own transform, one not fitted stays where it
    /// stands.
    #[test]
    fn groups_take_their_effects_and_their_transform() {
        let (red, green, clear) = ([255, 0, 0, 255], [0, 255, 0, 255], [0; 4]);
        let twice_as_large_at_140 = |g: &mut Layer| {
            g.p[slot::POSITION_X].base = 140.0;
            g.p[slot::POSITION_Y].base = 50.0;
            g.p[slot::ANCHOR_X].base = 40.0;
            g.p[slot::ANCHOR_Y].base = 50.0;
            g.p[slot::SCALE_X].base = 2.0;
            g.p[slot::SCALE_Y].base = 2.0;
        };
        let mut r = Renderer::new();
        let loose = r.render(&scene(twice_as_large_at_140), 0.0, 200, 100);
        assert_eq!((colour(&loose, 40, 50), colour(&loose, 140, 50)), (red, clear), "a group not fitted stays put");
        let fitted = r.render(
            &scene(|g| {
                twice_as_large_at_140(g);
                g.group_fitted = true;
                g.group_box = [30.0, 40.0, 20.0, 20.0];
            }),
            0.0,
            200,
            100,
        );
        assert_eq!((colour(&fitted, 40, 50), colour(&fitted, 140, 50), colour(&fitted, 124, 34)), (clear, red, red), "a fitted group is moved and doubled");
        assert_eq!(colour(&fitted, 115, 50), clear);
        // Its picture is drawn at the frame's size, whatever that is.
        let half = r.render(
            &scene(|g| {
                twice_as_large_at_140(g);
                g.group_fitted = true;
                g.group_box = [30.0, 40.0, 20.0, 20.0];
            }),
            0.0,
            100,
            50,
        );
        assert_eq!((colour(&half, 70, 25), colour(&half, 20, 25)), (red, clear));
        let filled = r.render(
            &scene(|g| {
                let mut fill = Object::new();
                fill.insert("color", Json::String("#00ff00".into()));
                g.surface_effects.insert("Fill", Json::Object(fill));
                g.applied_effects.insert("Fill", Json::Bool(true));
            }),
            0.0,
            200,
            100,
        );
        assert_eq!(colour(&filled, 40, 50), green, "the group's effect runs on its layers");
        // In 3D its picture is taken back through the projection that lays it
        // down (which is no flat transform), so it stays where it is.
        let in_space = r.render(
            &scene(|g| {
                g.three_d = true;
                g.p[slot::ROTATION_Y].base = 35.0;
            }),
            0.0,
            200,
            100,
        );
        assert_eq!(colour(&in_space, 40, 50), red, "a 3D group is drawn");
    }
}

#[cfg(test)]
mod region_tests {
    use super::*;
    use wavy_core::project::Color;

    fn shape(kind: &str, x: f64, y: f64, w: f64, h: f64, colour: Color) -> Layer {
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = kind.into();
        l.duration = 30.0;
        l.color = colour;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = y;
        l.p[slot::SHAPE_WIDTH].base = w;
        l.p[slot::SHAPE_HEIGHT].base = h;
        l
    }

    /// A Main of the sorts of layer a frame holds: a large glowing title, a
    /// turned blurred square, a shadowed circle, a group of two, a layer cut
    /// by a matte.
    fn main() -> Scene {
        let mut title = Layer::new();
        title.kind = "text".into();
        title.text = "WAVY".into();
        title.font = "Arial".into();
        title.font_size = 150.0;
        title.duration = 30.0;
        title.glow = 25.0;
        title.p[slot::POSITION_X].base = 300.0;
        title.p[slot::POSITION_Y].base = 170.0;
        title.p[slot::SCALE_X].base = 1.3;
        title.p[slot::SCALE_Y].base = 1.3;
        let mut square = shape("rect", 420.0, 260.0, 180.0, 120.0, Color::rgba8(40, 160, 220, 255));
        square.blur = 6.0;
        square.p[slot::ROTATION].base = 23.0;
        let mut circle = shape("ellipse", 120.0, 250.0, 150.0, 150.0, Color::rgba8(230, 90, 60, 255));
        circle.shadow = 12.0;
        let mut group = Layer::new();
        group.id = "g".into();
        group.kind = "group".into();
        group.duration = 30.0;
        group.p[slot::POSITION_X].base = 200.0;
        group.p[slot::POSITION_Y].base = 80.0;
        let mut member = shape("rect", 0.0, 0.0, 90.0, 60.0, Color::rgba8(250, 220, 80, 255));
        member.group_id = "g".into();
        member.p[slot::ROTATION].base = -12.0;
        let mut matte = shape("ellipse", 520.0, 90.0, 120.0, 120.0, Color::WHITE);
        matte.id = "m".into();
        let mut cut = shape("rect", 520.0, 90.0, 200.0, 60.0, Color::rgba8(120, 230, 140, 255));
        cut.track_matte_id = "m".into();
        // Top first.
        let layers = vec![cut, matte, member, group, title, circle, square];
        Scene { width: 640, height: 360, fps: 30, frames: 30, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
    }

    /// A part of the frame drawn alone is that part of the whole frame: to the
    /// byte, but for a value here and there -- a turned layer's picture laid
    /// with the transform moved by the part's corner, sampled a hair
    /// differently; an edge pixel's coverage one sixteenth apart, where a
    /// point of an outline rounds the other way.
    #[test]
    fn a_part_drawn_alone_is_that_part_of_the_whole() {
        let s = main();
        for (w, h) in [(640, 360), (1280, 720), (321, 181)] {
            let whole = Renderer::new().render(&s, 3.0, w, h);
            let parts = [[0, 0, w, h], [37, 21, w / 3, h / 4], [w / 2, h / 2, w / 2, h / 2], [w - 9, 0, 9, h], [w / 5, h / 3, 1, 1], [5, h - 40, w - 10, 40]];
            for part in parts {
                let mut r = Renderer::new();
                let drawn = r.render_region(&s, 3.0, w, h, part);
                let expect = cut_from(&whole, part[0], part[1], part[2], part[3]);
                assert_eq!((drawn.width(), drawn.height()), (expect.width(), expect.height()), "{w}x{h} {part:?}");
                let worst = drawn.data().iter().zip(expect.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                let off = drawn.data().iter().zip(expect.data()).filter(|(a, b)| a != b).count();
                assert!(worst <= 16 && off * 1000 <= drawn.data().len(), "{w}x{h} {part:?}: {off} values differ, by {worst} at most");
            }
        }
    }
}
