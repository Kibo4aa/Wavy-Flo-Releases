//! A Main written as a project file: engine.cpp's Scene::fileText, term for
//! term -- every member, each a number, a whole number, a switch or a text as
//! the C++ made it -- in the bytes QJsonDocument writes, indented for a
//! .wavyflo and compact for the tools.

use crate::json::{self, Doc};
use crate::orientation;

use super::model::*;
use super::text::Wtf8;
use super::value::{make_text, write_array_text, write_object_text, Json, Object};

/// The members of an object being made, keyed by Latin-1 literals as the
/// C++'s JObject was.
struct Members<'d> {
    doc: &'d mut Doc,
    entries: Vec<(u32, u32)>,
    compact: bool,
}

impl<'d> Members<'d> {
    fn new(doc: &'d mut Doc, compact: bool) -> Members<'d> {
        Members { doc, entries: Vec::with_capacity(16), compact }
    }

    fn put(&mut self, key: &str, value: u32) {
        let k = self.doc.make_string_latin1(key.as_bytes());
        self.entries.push((k, value));
    }

    /// A double (QJsonValue(double): whole within 2^53 kept as an integer).
    fn number(&mut self, key: &str, v: f64) {
        let v = self.doc.make_number(v);
        self.put(key, v);
    }

    /// An int.
    fn whole(&mut self, key: &str, v: i32) {
        let v = self.doc.make_integer(i64::from(v));
        self.put(key, v);
    }

    fn switch(&mut self, key: &str, v: bool) {
        let v = self.doc.make_bool(v);
        self.put(key, v);
    }

    fn text(&mut self, key: &str, v: &Wtf8) {
        let v = make_text(self.doc, v);
        self.put(key, v);
    }

    fn literal(&mut self, key: &str, v: &str) {
        let v = self.doc.make_string_latin1(v.as_bytes());
        self.put(key, v);
    }

    /// A part kept as Qt's JSON: the text Qt writes for it alone, taken in
    /// as engine.cpp's JsonOut takes a QJsonObject member.
    fn object(&mut self, key: &str, v: &Object) {
        let compact = self.compact;
        let v = self.doc.make_raw_with(|out| write_object_text(v, compact, out));
        self.put(key, v);
    }

    fn array(&mut self, key: &str, v: &[Json]) {
        let compact = self.compact;
        let v = self.doc.make_raw_with(|out| write_array_text(v, compact, out));
        self.put(key, v);
    }

    /// Members this version did not read, put back as they were.
    fn keep(&mut self, kept: &Object) {
        for member in kept.members() {
            let value = member.value.make(self.doc);
            let key = self.doc.make_string_kept(member.key.as_bytes(), member.kept);
            self.entries.push((key, value));
        }
    }

    /// The object made (its members put in Qt's order).
    fn made(self) -> u32 {
        self.doc.make_object(&self.entries)
    }
}

/// How many of the properties are written in "properties": all before the Orientation. That is
/// a member of its own, and only of a layer that has been turned by it: one that has not is
/// saved as it always was, and a Wavy-Flo from before it keeps the member as it came, where
/// it would have dropped one out of "properties".
const TOGETHER: usize = slot::ORIENTATION_X;

/// The keys every property's object has, made once for the document: an
/// object takes its key nodes by value, so one node serves them all.
struct PropertyKeys {
    value: u32,
    keyframes: u32,
    expression: u32,
    expression_on: u32,
    names: [u32; TOGETHER],
}

impl PropertyKeys {
    fn new(doc: &mut Doc) -> PropertyKeys {
        let mut names = [0u32; TOGETHER];
        for (n, key) in names.iter_mut().zip(PROPERTY_KEYS) {
            *n = doc.make_string_latin1(key.as_bytes());
        }
        PropertyKeys {
            value: doc.make_string_latin1(b"value"),
            keyframes: doc.make_string_latin1(b"keyframes"),
            expression: doc.make_string_latin1(b"expression"),
            expression_on: doc.make_string_latin1(b"expressionOn"),
            names,
        }
    }
}

/// A property as "value", "keyframes" and its expression -- with its
/// switch when off -- (curveJson and writeExpression).
fn property(doc: &mut Doc, p: &Property, keys: &PropertyKeys) -> u32 {
    let keyframes = json::make_keys(doc, p.keys.keys());
    let value = doc.make_number(p.base);
    let mut entries = [(keys.value, value), (keys.keyframes, keyframes), (0, 0), (0, 0)];
    let mut n = 2;
    if !p.expression.is_empty() {
        let text = Wtf8::from_utf16(p.expression.text());
        entries[n] = (keys.expression, make_text(doc, &text));
        n += 1;
        if !p.expression_on {
            entries[n] = (keys.expression_on, doc.make_bool(false));
            n += 1;
        }
    }
    doc.make_object(&entries[..n])
}

/// Whether an angle of an Orientation is as a new layer has it.
fn at_rest(p: &Property) -> bool {
    p.base == 0.0 && p.keys.is_empty() && p.expression.is_empty()
}

fn layer(doc: &mut Doc, l: &Layer, compact: bool, keys: &PropertyKeys) -> u32 {
    let mut properties = [(0u32, 0u32); TOGETHER];
    for (i, p) in l.p.iter().enumerate().take(TOGETHER) {
        properties[i] = (keys.names[i], property(doc, p, keys));
    }
    let properties = doc.make_object(&properties);
    let turned = orientation::SLOTS.iter().any(|&p| !at_rest(&l.p[p]));
    let orientation = turned.then(|| {
        let angles = orientation::SLOTS.map(|p| property(doc, &l.p[p], keys));
        let mut m = Members::new(doc, compact);
        for (name, angle) in ["x", "y", "z"].into_iter().zip(angles) {
            m.put(name, angle);
        }
        m.made()
    });
    let binding_3d: Vec<u32> = l.parent_bind_3d.iter().map(|&v| doc.make_number(f64::from(v))).collect();
    let binding_3d = doc.make_array(&binding_3d);
    let binding: Vec<u32> = l.parent_bind.iter().map(|&v| doc.make_number(v)).collect();
    let binding = doc.make_array(&binding);
    let mut strokes = Vec::with_capacity(l.text_strokes.len());
    for s in &l.text_strokes {
        let mut m = Members::new(doc, compact);
        m.number("width", s.width);
        m.literal("color", &s.color.name_argb());
        m.whole("mode", s.mode);
        m.literal("join", if s.join == 1 { "round" } else { "miter" });
        strokes.push(m.made());
    }
    let strokes = doc.make_array(&strokes);
    let main = {
        let mut m = Members::new(doc, compact);
        m.number("anchorX", l.main_anchor_x);
        m.number("anchorY", l.main_anchor_y);
        m.number("x", l.main_x);
        m.number("y", l.main_y);
        m.number("z", l.main_z);
        m.number("scaleX", l.main_scale_x);
        m.number("scaleY", l.main_scale_y);
        m.number("rotation", l.main_rotation);
        m.switch("scaleLocked", l.main_scale_locked);
        m.made()
    };
    let plain = Layer::without_id();
    let repeater = {
        let mut m = Members::new(doc, compact);
        m.switch("enabled", l.repeater_enabled);
        m.whole("copies", l.repeater_copies);
        m.number("offset", l.repeater_offset);
        m.number("positionX", l.repeater_position_x);
        m.number("positionY", l.repeater_position_y);
        m.number("positionZ", l.repeater_position_z);
        m.number("scale", l.repeater_scale);
        m.number("rotation", l.repeater_rotation);
        m.switch("spiral", l.repeater_spiral);
        // Its rows and how late they run, written once one of them is set, so a
        // layer that never used them is saved as it was.
        let beside = |l: &Layer| (l.repeater_rows, [l.repeater_row_x, l.repeater_row_y, l.repeater_row_z, l.repeater_time_offset, l.repeater_row_time_offset, l.repeater_time_loop]);
        if beside(l) != beside(&plain) {
            m.whole("rows", l.repeater_rows);
            m.number("rowX", l.repeater_row_x);
            m.number("rowY", l.repeater_row_y);
            m.number("rowZ", l.repeater_row_z);
            m.number("timeOffset", l.repeater_time_offset);
            m.number("rowTimeOffset", l.repeater_row_time_offset);
            m.number("timeLoop", l.repeater_time_loop);
        }
        m.made()
    };
    let lens = {
        let mut m = Members::new(doc, compact);
        m.number("focalLength", l.lens_focal_length);
        m.switch("dofEnabled", l.dof_enabled);
        m.number("focusDistance", l.dof_focus_distance);
        m.number("fStop", l.dof_f_stop);
        m.number("blurLevel", l.dof_blur_level);
        // Follow Focus, written only when set.
        if !l.dof_follow_id.is_empty() {
            m.text("followFocus", &l.dof_follow_id);
        }
        // Depth Fog, written once it is on or set, so a camera that never used it
        // is saved as it was.
        if l.fog_enabled || l.fog_start != plain.fog_start || l.fog_end != plain.fog_end || l.fog_amount != plain.fog_amount || l.fog_color != plain.fog_color {
            let mut fog = Object::new();
            fog.insert("amount", Json::Double(l.fog_amount));
            fog.insert("color", Json::String(Wtf8::from(l.fog_color.name())));
            fog.insert("enabled", Json::Bool(l.fog_enabled));
            fog.insert("end", Json::Double(l.fog_end));
            fog.insert("start", Json::Double(l.fog_start));
            m.object("fog", &fog);
        }
        m.made()
    };
    let folded: Vec<u32> = l.folded_text_animations.iter().map(|t| make_text(doc, t)).collect();
    let folded = doc.make_array(&folded);
    let extras = if l.extra_curves.is_empty() {
        None
    } else {
        let mut items = Vec::with_capacity(l.extra_curves.len());
        for (n, curve) in l.extra_curves.iter().enumerate() {
            // (A stacked transform's Orientation, as the layer's own.)
            if at_rest(curve) && orientation::is_angle(l, PROPERTY_COUNT + n) {
                continue;
            }
            let made = property(doc, curve, keys);
            let mut m = Members::new(doc, compact);
            m.text("id", l.extra_curve_ids.get(n).unwrap_or(&Wtf8::new()));
            m.put("curve", made);
            items.push(m.made());
        }
        Some(doc.make_array(&items))
    };
    let transforms = if l.additional_transforms.is_empty() {
        None
    } else {
        let mut items = Vec::with_capacity(l.additional_transforms.len());
        for at in &l.additional_transforms {
            let mut m = Members::new(doc, compact);
            m.text("id", &at.id);
            m.text("name", &at.name);
            m.switch("expanded", at.expanded);
            m.switch("separatePosition", at.separate_position);
            m.switch("separateScale", at.separate_scale);
            m.switch("separateRotation", at.separate_rotation);
            m.switch("separateAnchor", at.separate_anchor);
            m.switch("lockScale", at.lock_scale);
            items.push(m.made());
        }
        Some(doc.make_array(&items))
    };
    let group_box = if l.group_fitted {
        let b: Vec<u32> = l.group_box.iter().map(|&v| doc.make_number(v)).collect();
        Some(doc.make_array(&b))
    } else {
        None
    };

    let mut m = Members::new(doc, compact);
    m.text("id", &l.id);
    m.text("parentId", &l.parent_id);
    m.text("groupId", &l.group_id);
    m.switch("groupExpanded", l.group_expanded);
    m.switch("threeD", l.three_d);
    m.put("parentBind3D", binding_3d);
    m.put("parentBind", binding);
    m.text("name", &l.name);
    m.text("type", &l.kind);
    m.text("blendMode", &l.blend_mode);
    m.literal("labelColor", &if l.label_color.is_valid() { l.label_color.name() } else { String::new() });
    m.text("trackMatteId", &l.track_matte_id);
    m.switch("trackMatteInverted", l.track_matte_inverted);
    m.text("shapeKind", &l.shape_kind);
    m.text("text", &l.text);
    m.text("fontFamily", &l.font);
    m.number("fontSize", l.font_size);
    m.text("richHtml", &l.rich_html);
    m.object("characterAnimation", &l.character_animation);
    m.switch("bold", l.bold);
    m.text("fontStyle", &l.font_style);
    m.switch("fauxBold", l.faux_bold);
    m.switch("fauxItalic", l.faux_italic);
    m.whole("capitals", l.capitals);
    m.number("leading", l.leading);
    m.number("strokeWidth", l.stroke_width);
    m.whole("strokeMode", l.stroke_mode);
    m.whole("shapeStrokeCap", l.shape_stroke_cap);
    m.put("textStrokes", strokes);
    m.object("surfaceEffects", &l.surface_effects);
    m.literal("strokeColor", &l.stroke_color.name());
    m.number("blur", l.blur);
    m.object("appliedEffects", &l.applied_effects);
    m.object("hiddenEffects", &l.hidden_effects);
    m.array("effectOrder", &l.effect_order);
    m.put("mainTransform", main);
    m.array("shapePoints", &l.shape_points);
    m.array("masks", &l.masks);
    m.switch("shapeClosed", l.shape_closed);
    m.switch("shapeFill", l.shape_fill);
    m.put("repeater", repeater);
    m.switch("contentsExpanded", l.contents_expanded);
    m.switch("pathExpanded", l.path_expanded);
    m.switch("extrudeExpanded", l.extrude_expanded);
    m.object("particles", &l.particles);
    m.switch("particlesExpanded", l.particles_expanded);
    m.switch("particlesOn", l.particles_on);
    m.array("tracks", &l.tracks);
    m.switch("timeRemapOn", l.time_remap);
    m.whole("frameBlend", l.frame_blend);
    m.whole("lightKind", l.light_kind);
    m.whole("lightFalloff", l.light_falloff);
    m.switch("lightExpanded", l.light_expanded);
    m.switch("acceptsLights", l.accepts_lights);
    m.switch("surfaceExpanded", l.surface_expanded);
    m.switch("lightShadows", l.light_shadows);
    m.switch("castsShadows", l.casts_shadows);
    m.switch("sharesMainView", l.shares_main_view);
    m.number("glow", l.glow);
    m.number("shadow", l.shadow);
    m.switch("expanded", l.expanded);
    m.switch("transformExpanded", l.transform_expanded);
    m.switch("effectsExpanded", l.effects_expanded);
    m.switch("masksExpanded", l.masks_expanded);
    m.switch("textAnimationExpanded", l.text_animation_expanded);
    m.put("foldedTextAnimations", folded);
    m.switch("separatePosition", l.separate_position);
    m.switch("separateScale", l.separate_scale);
    m.switch("separateAnchor", l.separate_anchor);
    m.switch("separateRotation", l.separate_rotation);
    m.switch("lockScale", l.lock_scale);
    m.number("scaleRatio", l.scale_ratio);
    m.switch("motionBlur", l.motion_blur);
    m.number("tracking", l.tracking);
    m.whole("align", l.align);
    m.number("paragraphWidth", l.paragraph_width);
    let colour = l.color.name_argb();
    m.literal("fillColor", &colour);
    m.literal("textColor", &colour);
    m.text("path", &l.path);
    m.number("startFrame", l.start);
    m.number("duration", l.duration);
    m.number("sourceDurationMs", l.source_duration_ms);
    m.number("sourceOffsetMs", l.source_offset_ms);
    m.switch("pendingVideoDuration", l.pending_video_duration);
    m.switch("visible", l.visible);
    m.switch("audioEnabled", l.audio_enabled);
    m.switch("namedByHand", l.named_by_hand);
    m.put("lens", lens);
    m.put("properties", properties);
    if let Some(orientation) = orientation {
        m.put("orientation", orientation);
    }
    // Written only when on, so a project that never used them is unchanged.
    if l.text_stroke_only {
        m.switch("textStrokeOnly", true);
    }
    if l.isolated {
        m.switch("isolated", true);
    }
    if l.locked {
        m.switch("locked", true);
    }
    if !l.structure_id.is_empty() {
        m.text("structureId", &l.structure_id);
    }
    if let Some(extras) = extras {
        m.put("extraCurves", extras);
    }
    if let Some(transforms) = transforms {
        m.put("additionalTransforms", transforms);
    }
    if let Some(group_box) = group_box {
        m.switch("groupFitted", true);
        m.put("groupBox", group_box);
    }
    if l.kind == "image" {
        match &l.picture {
            Picture::Floats(o) => m.object("floatImage", o),
            Picture::Data(data) => m.text("imageData", data),
            Picture::None => {}
        }
    }
    m.keep(&l.extra);
    m.made()
}

fn markers(doc: &mut Doc, markers: &[Marker], compact: bool) -> u32 {
    let mut items = Vec::with_capacity(markers.len());
    for marker in markers {
        let mut m = Members::new(doc, compact);
        m.number("frame", marker.frame);
        if !marker.label.is_empty() {
            m.text("label", &marker.label);
        }
        if marker.beat {
            m.switch("beat", true);
        }
        if marker.number >= 0 {
            m.whole("number", marker.number);
        }
        if marker.duration > 0.0 {
            m.number("duration", marker.duration);
        }
        if marker.color > 0 {
            m.whole("color", marker.color);
        }
        items.push(m.made());
    }
    doc.make_array(&items)
}

/// One layer as the project file has it, its picture left out (that is told
/// apart by itself, not written out).
pub fn layer_json(l: &Layer) -> Json {
    let mut plain = l.clone();
    plain.picture = Picture::None;
    let mut doc = Doc::new();
    let keys = PropertyKeys::new(&mut doc);
    let at = layer(&mut doc, &plain, true, &keys);
    Json::read(&doc, at)
}

/// The Main as its project file: indented, or compact.
pub fn write_project(s: &Scene, compact: bool) -> Vec<u8> {
    let mut doc = Doc::new();
    let keys = PropertyKeys::new(&mut doc);
    let layers: Vec<u32> = s.layers.iter().map(|l| layer(&mut doc, l, compact, &keys)).collect();
    let layers = doc.make_array(&layers);
    let composition = {
        let mut m = Members::new(&mut doc, compact);
        m.whole("width", s.width);
        m.whole("height", s.height);
        m.whole("processingDepth", s.processing_depth);
        m.whole("fps", s.fps);
        m.whole("duration", s.frames);
        m.keep(&s.composition_extra);
        m.made()
    };
    let marks = markers(&mut doc, &s.markers, compact);
    let range = if s.has_play_range() {
        let a = doc.make_integer(i64::from(s.play_start));
        let b = doc.make_integer(i64::from(s.play_end));
        Some(doc.make_array(&[a, b]))
    } else {
        None
    };
    let mut m = Members::new(&mut doc, compact);
    m.literal("format", "wavy-flo");
    m.whole("version", 1);
    m.put("composition", composition);
    m.put("layers", layers);
    m.array("assets", &s.assets);
    m.object("pluginSettings", &s.plugin_settings);
    m.literal("background", &s.background.name());
    m.number("frame", s.frame);
    m.whole("selected", s.selected);
    m.switch("motionBlur", s.motion_blur);
    m.number("exposure", s.exposure);
    m.put("markers", marks);
    m.keep(&s.extra);
    if !s.render_queue.is_empty() {
        m.array("renderQueue", &s.render_queue);
    }
    if s.linear_light {
        m.switch("linearLight", true);
    }
    if let Some(range) = range {
        m.put("playRange", range);
    }
    let root = m.made();
    doc.written(root, compact)
}
