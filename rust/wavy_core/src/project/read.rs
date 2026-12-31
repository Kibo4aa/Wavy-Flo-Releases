//! A project file opened: engine.cpp's Scene::loadText, term for term -- the
//! same values, the same defaults where a value is missing or of another
//! kind, the same checks in the same order and the same message when one
//! fails. Opening is all or nothing.
//!
//! Two things a file can hold are left to the program, which has what they
//! need: a picture layer's picture is kept as the file holds it (read from
//! it, or from its path, by the program), and the older effect format's
//! letter-by-letter styles, which Qt turned into rich text through a
//! QTextDocument, are left as the rich text the file gives.

use std::sync::Arc;

use crate::json::{self, Doc, NONE};
use crate::orientation;

use super::color::Color;
use super::model::*;
use super::structures::tidy_structures;
use super::text::Wtf8;
use super::value::{read_array, Json, Object};

/// A value in a document read, as engine.cpp's JsonIn reads it.
#[derive(Clone, Copy)]
struct V<'a> {
    doc: &'a Doc,
    at: u32,
}

impl<'a> V<'a> {
    fn kind(self) -> u8 {
        self.doc.kind(self.at)
    }

    /// `object[key]`: a member of an object (nothing for anything else).
    fn get(self, key: &str) -> V<'a> {
        V { doc: self.doc, at: self.doc.member(self.at, key.as_bytes()) }
    }

    fn contains(self, key: &str) -> bool {
        self.doc.member(self.at, key.as_bytes()) != NONE
    }

    /// `toArray()`'s size: the items of an array, none of anything else.
    fn count(self) -> usize {
        if self.kind() == json::ARRAY {
            self.doc.count(self.at) as usize
        } else {
            0
        }
    }

    fn item(self, i: usize) -> V<'a> {
        V { doc: self.doc, at: self.doc.item(self.at, i) }
    }

    fn items(self) -> impl Iterator<Item = V<'a>> {
        (0..self.count()).map(move |i| self.item(i))
    }

    fn is_string(self) -> bool {
        self.kind() == json::STRING
    }

    /// `toString(default)`.
    fn text_or(self, default: &str) -> Wtf8 {
        if self.is_string() {
            Wtf8::from_wtf8(self.doc.bytes(self.at))
        } else {
            default.into()
        }
    }

    fn text(self) -> Wtf8 {
        self.text_or("")
    }

    fn utf16(self) -> Vec<u16> {
        let mut out = Vec::new();
        self.doc.utf16(self.at, &mut out);
        out
    }

    fn boolean(self, default: bool) -> bool {
        self.doc.to_bool(self.at, default)
    }

    fn double(self, default: f64) -> f64 {
        self.doc.to_double(self.at, default)
    }

    fn int(self, default: i32) -> i32 {
        self.doc.to_int(self.at, default)
    }

    /// `toQJsonObject()`: the object, or an empty one.
    fn json_object(self) -> Object {
        if self.kind() == json::OBJECT {
            Object::read(self.doc, self.at)
        } else {
            Object::new()
        }
    }

    /// `toQJsonArray()`: the array's values, or none.
    fn json_array(self) -> Vec<Json> {
        if self.kind() == json::ARRAY {
            read_array(self.doc, self.at)
        } else {
            Vec::new()
        }
    }
}

/// `std::clamp` as MSVC's: `v < lo ? lo : hi < v ? hi : v`.
fn clamp_f(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

/// `std::max(a, b)` as MSVC's: `a < b ? b : a`.
fn max_f(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

fn clamp_i(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

fn color(v: V, default: &str) -> Color {
    if v.is_string() {
        Color::from_name(&v.utf16())
    } else {
        Color::from_str(default)
    }
}

/// readExpression: its text (no longer than a million units) and its switch.
fn read_expression(j: V, into: &mut Property) -> bool {
    let text = j.get("expression").utf16();
    if text.len() > 1_000_000 {
        return false;
    }
    into.expression_on = j.get("expressionOn").boolean(true);
    if !text.is_empty() {
        into.expression = Expression::read(&text);
    }
    true
}

/// A property's keys read into it: 0, or json.rs's reason they are refused.
fn read_keys(j: V, into: &mut Property) -> i32 {
    let doc = j.doc;
    let at = j.get("keyframes").at;
    into.keys.edit(|list| json::read_keys(doc, at, list))
}

/// curveFromJson: an extra curve.
fn read_curve(j: V, into: &mut Property) -> bool {
    into.base = j.get("value").double(into.base);
    if !read_expression(j, into) {
        return false;
    }
    read_keys(j, into) == 0
}

/// The keys of a layer this version reads or writes: any other is kept as
/// it came and written back, so a project from a newer Wavy-Flo loses
/// nothing by being opened and saved here.
const LAYER_KEYS: [&str; 132] = ["acceptsLights", "additionalTransforms", "align", "anchorX", "anchorY", "appliedEffects", "audioEnabled", "blendMode", "blur", "blurLevel", "bold", "capitals", "castsShadows", "characterAnimation", "color", "contentsExpanded", "copies", "curve", "dofEnabled", "duration", "effectOrder", "effects", "effectsExpanded", "enabled", "expanded", "extraCurves", "extrudeExpanded", "fStop", "fauxBold", "fauxItalic", "fillColor", "floatImage", "focalLength", "focusDistance", "foldedTextAnimations", "fontFamily", "fontSize", "fontStyle", "fontWeight", "frameBlend", "glow", "groupBox", "groupExpanded", "groupFitted", "groupId", "hiddenEffects", "id", "imageData", "isolated", "join", "labelColor", "leading", "lens", "lightExpanded", "lightFalloff", "lightKind", "lightShadows", "lineHeight", "lockScale", "locked", "mainTransform", "masks", "masksExpanded", "mode", "motionBlur", "name", "namedByHand", "offset", "orientation", "paragraphWidth", "parentBind", "parentBind3D", "parentId", "particles", "particlesExpanded", "particlesOn", "path", "pathExpanded", "pendingVideoDuration", "positionX", "positionY", "positionZ", "properties", "repeater", "richHtml", "rotation", "scale", "scaleLocked", "scaleRatio", "scaleX", "scaleY", "separateAnchor", "separatePosition", "separateRotation", "separateScale", "shadow", "shapeClosed", "shapeFill", "shapeKind", "shapePoints", "shapeStrokeCap", "sharesMainView", "sourceDurationMs", "sourceOffsetMs", "spiral", "startFrame", "strokeColor", "strokeMode", "strokeWidth", "structureId", "surfaceEffects", "surfaceExpanded", "text", "textAlign", "textAnimationExpanded", "textColor", "textStrokeOnly", "textStrokes", "threeD", "timeRemapOn", "trackMatteId", "trackMatteInverted", "tracking", "tracks", "transformExpanded", "type", "videoData", "visible", "width", "x", "y", "z"];

/// The same for the project's own, and its "composition".
const PROJECT_KEYS: [&str; 15] = ["assets", "background", "composition", "exposure", "format", "frame", "layers", "linearLight", "markers", "motionBlur", "playRange", "pluginSettings", "renderQueue", "selected", "version"];
const COMPOSITION_KEYS: [&str; 5] = ["duration", "fps", "height", "processingDepth", "width"];

/// The members of the object `v` that are none of `known` (sorted).
fn unknown(v: V, known: &[&str]) -> Object {
    let mut kept = Object::new();
    if v.kind() != json::OBJECT {
        return kept;
    }
    for i in 0..v.doc.count(v.at) as usize {
        let (k, value) = v.doc.entry(v.at, i);
        let key = v.doc.bytes(k);
        if known.binary_search_by(|known| known.as_bytes().cmp(key)).is_err() {
            if let Ok(key) = std::str::from_utf8(key) {
                kept.insert(key, Json::read(v.doc, value));
            }
        }
    }
    kept
}

/// readMarkers.
fn read_markers(array: V, frames: i32, into: &mut Vec<Marker>) -> bool {
    if array.count() > 20000 {
        return false;
    }
    for value in array.items() {
        let frame = value.get("frame").double(-1.0);
        if !frame.is_finite() || frame < 0.0 || frame >= f64::from(frames.max(1)) {
            continue;
        }
        let label = value.get("label").text().left16(200);
        let length = value.get("duration").double(0.0);
        into.push(Marker {
            frame,
            label,
            beat: value.get("beat").boolean(false),
            number: clamp_i(value.get("number").int(-1), -1, 9),
            duration: if length.is_finite() { clamp_f(length, 0.0, 1.0e7) } else { 0.0 },
            color: clamp_i(value.get("color").int(0), 0, 16),
        });
    }
    sort_markers(into);
    true
}

/// The file's text opened as a Main, or the message it was refused with.
pub fn read_project(text: &[u8]) -> Result<Scene, String> {
    let doc = json::parse(text);
    let root = if doc.error().0 == json::NO_ERROR && doc.kind(doc.root()) == json::OBJECT { doc.root() } else { NONE };
    let j = V { doc: &doc, at: root };
    let fail = |s: &str| Err(s.to_string());

    let mut format = j.get("format").text();
    // Before Wavy-Flo took its name the same formats were "anjim-native" and
    // "anjim-effect".
    if format == "anjim-native" {
        format = "wavy-flo".into();
    }
    if format == "anjim-effect" {
        format = "wavy-flo-effect".into();
    }
    if format != "wavy-flo" && format != "wavy-flo-effect" {
        return fail("Unknown project format");
    }
    let effect_format = format == "wavy-flo-effect";
    let mut next = Scene::default();
    next.assets = j.get("assets").json_array();
    next.plugin_settings = j.get("pluginSettings").json_object();
    next.background = color(j.get("background"), "#101014");
    let c = j.get("composition");
    next.width = c.get("width").int(0);
    next.processing_depth = c.get("processingDepth").int(8);
    if next.processing_depth != 8 && next.processing_depth != 16 && next.processing_depth != 32 {
        return fail("Invalid processing depth");
    }
    next.height = c.get("height").int(0);
    next.fps = c.get("fps").int(0);
    next.frames = c.get("duration").int(0);
    if next.width < 16
        || next.height < 16
        || next.width > 7680
        || next.height > 7680
        || next.width * next.height > 33000000
        || next.fps < 1
        || next.fps > 120
        || next.frames < 1
        || next.frames > 36000
    {
        return fail("Invalid Main size");
    }
    let layers = j.get("layers");
    // The limit is for adding layers: a project that came to hold more opens.
    const MOST: usize = 50 * MAX_LAYERS_PER_COMPOSITION;
    if layers.count() > MOST {
        return Err(format!("Too many layers: the limit is {MOST}"));
    }
    for a in layers.items() {
        let mut l = Layer::without_id();
        l.name = a.get("name").text_or("Layer");
        l.kind = a.get("type").text();
        let legacy_shape_type = l.kind.clone();
        l.shape_kind = a.get("shapeKind").text();
        if !LAYER_TYPES.iter().any(|&t| l.kind == t) {
            return fail("Unsupported layer type");
        }
        if a.contains("videoData") {
            return fail("Embedded web video must be re-imported from its original media file.");
        }
        let id = a.get("id");
        l.id = if id.is_string() { id.text() } else { new_id() };
        l.parent_id = a.get("parentId").text();
        l.group_id = a.get("groupId").text();
        l.structure_id = a.get("structureId").text();
        l.group_expanded = a.get("groupExpanded").boolean(true);
        l.shares_main_view = a.get("sharesMainView").boolean(false);
        if a.get("groupFitted").boolean(false) {
            let b = a.get("groupBox");
            let read = if b.count() == 4 {
                [b.item(0).double(0.0), b.item(1).double(0.0), b.item(2).double(0.0), b.item(3).double(0.0)]
            } else {
                [0.0; 4]
            };
            // A box that is no box is a group not fitted.
            if read[2] > 0.0 && read[3] > 0.0 && read.iter().all(|v| v.is_finite()) {
                l.group_fitted = true;
                l.group_box = read;
            }
        }
        l.three_d = a.get("threeD").boolean(false) || l.kind == "camera" || l.kind == "light";
        let binding_3d = a.get("parentBind3D");
        if binding_3d.count() == 16 {
            for (n, v) in l.parent_bind_3d.iter_mut().enumerate() {
                *v = binding_3d.item(n).double(0.0) as f32;
            }
            l.parent_bind_3d_general = true;
        }
        let binding = a.get("parentBind");
        if binding.count() == 6 {
            for (n, v) in l.parent_bind.iter_mut().enumerate() {
                *v = binding.item(n).double(0.0);
            }
        }
        // A project saved before blend modes, or naming one this build does
        // not know, is drawn normally rather than refused.
        l.blend_mode = a.get("blendMode").text_or("normal");
        if !BLEND_MODES.iter().any(|&(name, _)| l.blend_mode == name) {
            l.blend_mode = "normal".into();
        }
        l.track_matte_id = a.get("trackMatteId").text();
        if a.contains("labelColor") && !a.get("labelColor").text().is_empty() {
            l.label_color = Color::from_name(&a.get("labelColor").utf16());
        }
        l.track_matte_inverted = a.get("trackMatteInverted").boolean(false);
        l.text = a.get("text").text();
        l.font = a.get("fontFamily").text_or("Segoe UI");
        l.font_size = a.get("fontSize").double(80.0);
        l.rich_html = a.get("richHtml").text();
        l.character_animation = a.get("characterAnimation").json_object();
        l.bold = a.get("bold").boolean(a.get("fontWeight").text_or("700") == "700");
        l.font_style = a.get("fontStyle").text();
        l.faux_bold = a.get("fauxBold").boolean(false);
        l.faux_italic = a.get("fauxItalic").boolean(false);
        l.capitals = clamp_i(a.get("capitals").int(0), 0, 3);
        l.leading = a.get("leading").double(1.2);
        l.stroke_width = a.get("strokeWidth").double(0.0);
        // A project without the key predates alignment choices, when every
        // stroke was centred.
        l.stroke_mode = clamp_i(a.get("strokeMode").int(2), 0, 2);
        l.surface_effects = a.get("surfaceEffects").json_object();
        l.stroke_color = color(a.get("strokeColor"), "#000000");
        if l.kind == "text" {
            let saved = a.get("textStrokes");
            for n in 0..saved.count().min(32) {
                let s = saved.item(n);
                let mut stroke = TextStroke {
                    width: clamp_f(s.get("width").double(4.0), 0.0, 1000.0),
                    color: color(s.get("color"), "#ff000000"),
                    mode: clamp_i(s.get("mode").int(2), 0, 2),
                    // Projects from before the choice existed were drawn
                    // with miter joins.
                    join: if s.get("join").text_or("miter") == "round" { 1 } else { 0 },
                };
                if !stroke.color.is_valid() {
                    stroke.color = Color::BLACK;
                }
                l.text_strokes.push(stroke);
            }
            // Projects written before the stack existed retain their
            // Character stroke as the first entry.
            if l.text_strokes.is_empty() && l.stroke_width > 0.0 {
                l.text_strokes.push(TextStroke { width: l.stroke_width, color: l.stroke_color, mode: l.stroke_mode, join: 0 });
            }
            l.sync_legacy_text_stroke();
            l.text_stroke_only = a.get("textStrokeOnly").boolean(false);
        }
        l.isolated = a.get("isolated").boolean(false);
        l.locked = a.get("locked").boolean(false);
        let effects = a.get("effects");
        l.blur = a.get("blur").double(effects.get("blur").double(0.0));
        l.glow = a.get("glow").double(effects.get("glow").double(0.0));
        l.shadow = a.get("shadow").double(effects.get("shadow").double(0.0));
        l.expanded = a.get("expanded").boolean(false);
        l.transform_expanded = a.get("transformExpanded").boolean(false);
        l.effects_expanded = a.get("effectsExpanded").boolean(false);
        l.masks_expanded = a.get("masksExpanded").boolean(true);
        l.text_animation_expanded = a.get("textAnimationExpanded").boolean(true);
        l.folded_text_animations = a.get("foldedTextAnimations").items().map(V::text).collect();
        l.separate_position = a.get("separatePosition").boolean(false);
        l.separate_scale = a.get("separateScale").boolean(false);
        l.separate_anchor = a.get("separateAnchor").boolean(false);
        l.separate_rotation = a.get("separateRotation").boolean(false);
        l.applied_effects = a.get("appliedEffects").json_object();
        l.hidden_effects = a.get("hiddenEffects").json_object();
        l.effect_order = a.get("effectOrder").json_array();
        {
            let main = a.get("mainTransform");
            l.main_anchor_x = main.get("anchorX").double(0.0);
            l.main_anchor_y = main.get("anchorY").double(0.0);
            l.main_x = main.get("x").double(0.0);
            l.main_y = main.get("y").double(0.0);
            l.main_z = main.get("z").double(0.0);
            l.main_scale_x = main.get("scaleX").double(1.0);
            l.main_scale_y = main.get("scaleY").double(1.0);
            l.main_rotation = main.get("rotation").double(0.0);
            l.main_scale_locked = main.get("scaleLocked").boolean(true);
        }
        l.shape_points = a.get("shapePoints").json_array();
        l.masks = a.get("masks").json_array();
        l.shape_stroke_cap = clamp_i(a.get("shapeStrokeCap").int(0), 0, 1);
        l.shape_closed = a.get("shapeClosed").boolean(true);
        l.shape_fill = a.get("shapeFill").boolean(true);
        {
            let r = a.get("repeater");
            l.repeater_enabled = r.get("enabled").boolean(false);
            l.repeater_copies = clamp_i(r.get("copies").int(3), 1, 1000);
            l.repeater_offset = clamp_f(r.get("offset").double(0.0), -1000.0, 1000.0);
            l.repeater_position_x = clamp_f(r.get("positionX").double(100.0), -100000.0, 100000.0);
            l.repeater_position_y = clamp_f(r.get("positionY").double(0.0), -100000.0, 100000.0);
            l.repeater_position_z = clamp_f(r.get("positionZ").double(0.0), -100000.0, 100000.0);
            l.repeater_scale = clamp_f(r.get("scale").double(100.0), 0.01, 10000.0);
            l.repeater_rotation = clamp_f(r.get("rotation").double(0.0), -36000.0, 36000.0);
            l.repeater_spiral = r.get("spiral").boolean(false);
            l.repeater_rows = clamp_i(r.get("rows").int(1), 1, super::repeated_beside(l.repeater_copies));
            l.repeater_row_x = clamp_f(r.get("rowX").double(0.0), -100000.0, 100000.0);
            l.repeater_row_y = clamp_f(r.get("rowY").double(100.0), -100000.0, 100000.0);
            l.repeater_row_z = clamp_f(r.get("rowZ").double(0.0), -100000.0, 100000.0);
            l.repeater_time_offset = clamp_f(r.get("timeOffset").double(0.0), -100000.0, 100000.0);
            l.repeater_row_time_offset = clamp_f(r.get("rowTimeOffset").double(0.0), -100000.0, 100000.0);
            l.repeater_time_loop = clamp_f(r.get("timeLoop").double(0.0), 0.0, 100000.0);
        }
        l.contents_expanded = a.get("contentsExpanded").boolean(true);
        l.extrude_expanded = a.get("extrudeExpanded").boolean(true);
        l.particles = a.get("particles").json_object();
        l.particles_expanded = a.get("particlesExpanded").boolean(true);
        l.particles_on = a.get("particlesOn").boolean(false);
        l.tracks = a.get("tracks").json_array();
        l.time_remap = a.get("timeRemapOn").boolean(false);
        l.frame_blend = clamp_i(a.get("frameBlend").int(0), 0, 2);
        l.light_kind = clamp_i(a.get("lightKind").int(1), 0, 4);
        l.light_falloff = clamp_i(a.get("lightFalloff").int(0), 0, 2);
        l.light_expanded = a.get("lightExpanded").boolean(true);
        l.accepts_lights = a.get("acceptsLights").boolean(true);
        l.surface_expanded = a.get("surfaceExpanded").boolean(true);
        l.light_shadows = a.get("lightShadows").boolean(false);
        l.casts_shadows = a.get("castsShadows").boolean(false);
        l.path_expanded = a.get("pathExpanded").boolean(true);
        if l.kind == "circle" {
            l.p[slot::SHAPE_WIDTH].base = 160.0;
            l.p[slot::SHAPE_HEIGHT].base = 160.0;
        }
        if l.shape_points.len() > 1 << 20 || l.masks.len() > 1 << 16 {
            return fail("Too many vector points or masks");
        }
        l.lock_scale = a.get("lockScale").boolean(true);
        l.scale_ratio = a.get("scaleRatio").double(1.0);
        l.motion_blur = a.get("motionBlur").boolean(false);
        l.tracking = a.get("tracking").double(0.0);
        l.align = a.get("align").int(1);
        l.paragraph_width = clamp_f(a.get("paragraphWidth").double(0.0), 0.0, 30000.0);
        l.color = color(a.get(if l.kind == "text" { "textColor" } else { "fillColor" }), "#ffffff");
        if effect_format {
            let alignment = a.get("textAlign").text_or("center");
            l.align = if alignment == "left" {
                0
            } else if alignment == "right" {
                2
            } else {
                1
            };
            l.leading = a.get("lineHeight").double(l.leading);
        }
        l.path = a.get("path").text();
        l.start = a.get("startFrame").double(0.0);
        l.duration = a.get("duration").double(f64::from(next.frames));
        l.source_duration_ms = max_f(0.0, a.get("sourceDurationMs").double(0.0));
        l.source_offset_ms = max_f(0.0, a.get("sourceOffsetMs").double(0.0));
        l.pending_video_duration = a.get("pendingVideoDuration").boolean(false);
        l.visible = a.get("visible").boolean(true);
        l.audio_enabled = a.get("audioEnabled").boolean(true);
        // Older projects have no such flag. A name that differs from what the
        // layer says was chosen by somebody, so it is theirs to keep.
        let named_default = l.kind == "text" && !l.name.is_empty() && l.name.utf16() != name_from_text(&l.text);
        l.named_by_hand = a.get("namedByHand").boolean(named_default);
        // One number out of bounds is brought back into them: the project it
        // stands in must open.
        l.start = if l.start.is_finite() { l.start } else { 0.0 };
        l.duration = if l.duration.is_finite() { max_f(l.duration, 1.0) } else { f64::from(next.frames) };
        l.font_size = if l.font_size.is_finite() { clamp_f(l.font_size, 1.0, 2000.0) } else { 80.0 };
        if l.kind == "image" {
            if a.contains("floatImage") {
                l.picture = Picture::Floats(a.get("floatImage").json_object());
            } else {
                let data = a.get("imageData").text();
                if !data.is_empty() {
                    l.picture = Picture::Data(data);
                }
            }
        }
        // (The Orientation is a member of its own: write.rs.)
        let (props, turned) = (a.get("properties"), a.get("orientation"));
        for i in 0..PROPERTY_COUNT {
            let p = match orientation::SLOTS.iter().position(|&p| p == i) {
                Some(angle) => turned.get(["x", "y", "z"][angle]),
                None => props.get(PROPERTY_KEYS[i]),
            };
            l.p[i].base = p.get("value").double(l.p[i].base);
            if !read_expression(p, &mut l.p[i]) {
                return fail("An expression is too long");
            }
            match read_keys(p, &mut l.p[i]) {
                json::KEYS_TOO_MANY => return fail("Too many keyframes"),
                json::KEYS_INVALID_TIME => return fail("Invalid keyframe time"),
                _ => {}
            }
        }
        for entry in a.get("extraCurves").items() {
            let id = entry.get("id").text();
            if id.is_empty() || l.extra_curve_ids.contains(&id) {
                continue;
            }
            // Every one a layer can have: what was saved must open again.
            if l.extra_curves.len() >= 1 << 16 {
                return fail("Too many animated effect parameters");
            }
            let mut curve = Property::default();
            if !read_curve(entry.get("curve"), &mut curve) {
                return fail("Invalid animated effect parameter");
            }
            l.extra_curves.push(curve);
            l.extra_curve_ids.push(id);
        }
        // The main transform used to carry an opacity of its own: folded into
        // the Transform's, after the properties are read.
        let faded = clamp_f(a.get("mainTransform").get("opacity").double(1.0), 0.0, 1.0);
        if faded < 1.0 {
            let opacity = &mut l.p[slot::OPACITY];
            opacity.base *= faded;
            opacity.keys.edit(|list| {
                for k in list.keys_mut() {
                    k.value *= faded;
                }
            });
        }
        for entry in a.get("additionalTransforms").items() {
            let id = entry.get("id").text();
            if id.is_empty() {
                continue;
            }
            let at = AdditionalTransform {
                id,
                name: entry.get("name").text(),
                expanded: entry.get("expanded").boolean(false),
                separate_position: entry.get("separatePosition").boolean(false),
                separate_scale: entry.get("separateScale").boolean(false),
                separate_rotation: entry.get("separateRotation").boolean(false),
                separate_anchor: entry.get("separateAnchor").boolean(false),
                lock_scale: entry.get("lockScale").boolean(true),
            };
            l.remove_extra(&transform_curve(&at.id, "Opacity"));
            // One from before Orientation, or that has never been turned by it (write.rs).
            for angle in ["OrientationX", "OrientationY", "OrientationZ"] {
                l.add_extra(&transform_curve(&at.id, angle), 0.0);
            }
            l.additional_transforms.push(at);
        }
        // Projects made before Shape Layer stored every generator as a type
        // of its own: one shape type from here on.
        if ["rect", "circle", "polygon", "star"].iter().any(|&t| legacy_shape_type == t) {
            l.kind = "shape".into();
            l.shape_kind = legacy_shape_type;
        } else if l.kind == "shape" && !["path", "rect", "circle", "polygon", "star"].iter().any(|&t| l.shape_kind == t) {
            l.shape_kind = "path".into();
        }
        {
            let lens = a.get("lens");
            l.lens_focal_length = clamp_f(lens.get("focalLength").double(50.0), 1.0, 2000.0);
            l.dof_enabled = lens.get("dofEnabled").boolean(false);
            let focus = if l.kind == "camera" { max_f(1.0, l.p[slot::CAMERA_ZOOM].base) } else { 1000.0 };
            l.dof_focus_distance = lens.get("focusDistance").double(focus);
            l.dof_f_stop = clamp_f(lens.get("fStop").double(2.8), 0.5, 64.0);
            l.dof_blur_level = clamp_f(lens.get("blurLevel").double(100.0), 0.0, 200.0);
            l.dof_follow_id = lens.get("followFocus").text();
            let fogged = lens.get("fog");
            l.fog_enabled = fogged.get("enabled").boolean(false);
            l.fog_start = clamp_f(fogged.get("start").double(3000.0), 0.0, 1_000_000.0);
            l.fog_end = clamp_f(fogged.get("end").double(10000.0), 0.0, 1_000_000.0);
            l.fog_amount = clamp_f(fogged.get("amount").double(100.0), 0.0, 100.0);
            let colour = Color::from_str(&fogged.get("color").text().to_string());
            l.fog_color = if colour.is_valid() { colour } else { Color::rgba8(170, 182, 200, 255) };
        }
        // Smooth Strength, from before it went: drawn into In's and Out's keys.
        l.settle_smooth_strength();
        l.extra = unknown(a, &LAYER_KEYS);
        next.layers.push(Arc::new(l));
    }
    next.selected = if next.layers.is_empty() { -1 } else { 0 };
    next.frame = clamp_f(j.get("frame").double(0.0), 0.0, f64::from(next.frames - 1));
    next.motion_blur = j.get("motionBlur").boolean(false);
    next.exposure = j.get("exposure").double(0.0);
    if !read_markers(j.get("markers"), next.frames, &mut next.markers) {
        return fail("Too many markers");
    }
    next.render_queue = j.get("renderQueue").json_array();
    next.extra = unknown(j, &PROJECT_KEYS);
    next.composition_extra = unknown(c, &COMPOSITION_KEYS);
    next.linear_light = j.get("linearLight").boolean(false);
    let range = j.get("playRange");
    if range.count() == 2 {
        next.play_start = clamp_i(range.item(0).int(-1), -1, next.frames - 1);
        next.play_end = clamp_i(range.item(1).int(-1), -1, next.frames - 1);
        if !next.has_play_range() {
            next.play_start = -1;
            next.play_end = -1;
        }
    }
    tidy_structures(&mut next);
    Ok(next)
}
