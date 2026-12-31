//! What the editor does to the Main (main.cpp's Editor::add, dropOpening,
//! splitLayer, trimLayersToPlayhead, deleteSelectedLayers, duplicate...),
//! each a change of the Main alone; the caller takes the undo step before.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::keys;
use crate::orientation;
use crate::project::settings;
use crate::project::{name_from_text, new_id, slot, Color, Json, Layer, Object, Property, Scene, Wtf8, MAX_LAYERS_PER_COMPOSITION, PROPERTY_COUNT};

/// lightKindNames.
pub const LIGHT_KINDS: [&str; 5] = ["Point", "Spot", "Sun", "Ambient", "Environment"];

/// Every curve of a layer: the fixed properties and its extra curves.
pub fn curves_mut(l: &mut Layer) -> impl Iterator<Item = &mut Property> {
    l.p.iter_mut().chain(l.extra_curves.iter_mut())
}

/// followTextName: a text layer named after what it says, unless somebody
/// named it.
pub fn follow_text_name(l: &mut Layer) {
    if l.kind != "text" || l.named_by_hand {
        return;
    }
    let name = name_from_text(&l.text);
    if !name.is_empty() {
        l.name = Wtf8::from_utf16(&name);
    }
}

/// Editor::add: a new layer of `kind` ("text", "fill", "effect", "shape",
/// "rect", "circle", "polygon", "star", "empty", "camera", "light/Spot",
/// "particles"...), put on top (or first in the group being edited), and
/// its place. None when the Main holds as many layers as it can.
pub fn add_layer(scene: &mut Scene, kind: &str, group: &Wtf8) -> Option<usize> {
    if scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        return None;
    }
    let mut l = Layer::default();
    l.group_id = group.clone();
    let mut kind = kind.to_string();
    // "particles/Snow": a particle layer starting from that preset.
    let preset = kind.strip_prefix("particles/").map(str::to_string);
    if preset.is_some() {
        kind = "particles".into();
    }
    let mut light_kind = 1; // LightSpot
    if let Some(name) = kind.strip_prefix("light/") {
        light_kind = LIGHT_KINDS.iter().position(|k| *k == name).unwrap_or(0) as i32;
        kind = "light".into();
    }
    let vector_shape = kind == "shape";
    let generated = ["rect", "circle", "polygon", "star"].contains(&kind.as_str());
    let number = scene.layers.len() + 1;
    l.kind = Wtf8::from(if generated || vector_shape { "shape" } else { kind.as_str() });
    l.shape_kind = Wtf8::from(if generated { kind.as_str() } else { "path" });
    l.name = Wtf8::from(if generated || vector_shape { format!("Shape {number}") } else { format!("{kind} {number}") });
    if kind == "circle" {
        l.p[slot::SHAPE_WIDTH].base = 160.0;
        l.p[slot::SHAPE_HEIGHT].base = 160.0;
    }
    let (w, h) = (f64::from(scene.width), f64::from(scene.height));
    l.p[slot::POSITION_X].base = w / 2.0;
    l.p[slot::POSITION_Y].base = h / 2.0;
    l.duration = f64::from(scene.frames);
    if kind == "camera" {
        l.three_d = true;
        l.lens_focal_length = 50.0;
        // 50mm against a 36mm-wide full-frame sensor.
        l.p[slot::CAMERA_ZOOM].base = l.lens_focal_length * w / 36.0;
        l.p[slot::POSITION_Z].base = -l.p[slot::CAMERA_ZOOM].base;
        l.dof_focus_distance = l.p[slot::CAMERA_ZOOM].base;
    }
    if kind == "camera" || kind == "empty" {
        l.name = Wtf8::from(format!("{} {number}", if kind == "camera" { "Camera" } else { "Empty" }));
        l.transform_expanded = true;
    }
    if kind != "text" {
        l.color = Color::from_str("#8175ee");
    }
    if kind == "fill" {
        l.name = Wtf8::from(format!("Fill {number}"));
        l.color = Color::from_str("#808080");
    }
    if kind == "light" {
        l.three_d = true;
        l.light_kind = light_kind;
        l.color = Color::from_str("white");
        l.name = Wtf8::from(format!("{} Light {number}", LIGHT_KINDS[light_kind as usize]));
        l.p[slot::POSITION_X].base = w * 0.35;
        l.p[slot::POSITION_Y].base = h * 0.25;
        l.p[slot::POSITION_Z].base = -w * 0.45;
        l.p[slot::LIGHT_AIM_X].base = w / 2.0;
        l.p[slot::LIGHT_AIM_Y].base = h / 2.0;
        l.p[slot::LIGHT_AIM_Z].base = 0.0;
        l.p[slot::LIGHT_RADIUS].base = w * 0.3;
        l.p[slot::LIGHT_FALLOFF_DISTANCE].base = w * 0.5;
        if light_kind == 3 {
            l.p[slot::LIGHT_INTENSITY].base = 30.0;
        }
        l.light_shadows = light_kind != 3 && light_kind != 4;
        l.transform_expanded = true;
    }
    if kind == "effect" {
        l.name = Wtf8::from(format!("Effect Layer {number}"));
    }
    if kind == "particles" {
        l.name = Wtf8::from(format!("{} {number}", preset.as_deref().unwrap_or("Particles")));
        match &preset {
            Some(name) => {
                apply_particle_preset(&mut l, w, h, name);
            }
            // A plain emitter in depth too, like every preset.
            None => {
                make_particle_layer_deep(&mut l, scene.width);
            }
        }
    }
    follow_text_name(&mut l);
    let mut at = 0;
    if !group.is_empty() {
        let group_at = scene.layers.iter().position(|c| &c.id == group);
        let first_child = scene.layers.iter().position(|c| &c.group_id == group);
        at = first_child.or(group_at.map(|g| g + 1)).unwrap_or(0);
    }
    scene.layers.insert(at, Arc::new(l));
    scene.selected = at as i32;
    Some(at)
}

/// addModelLayer: a 3D model file as a 3D model layer on top of the stack, or
/// of the group being worked in, in the middle of the Main, with `settings` as
/// it starts (defaultModelSettings).
pub fn add_model_layer(scene: &mut Scene, path: &str, name: &str, settings: Object, group: &Wtf8) -> Option<usize> {
    if scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        return None;
    }
    let mut l = Layer::default();
    l.group_id = group.clone();
    l.kind = "model".into();
    l.path = path.into();
    l.name = name.into();
    l.three_d = true;
    l.extra.insert("model", Json::Object(settings));
    l.p[slot::POSITION_X].base = f64::from(scene.width) / 2.0;
    l.p[slot::POSITION_Y].base = f64::from(scene.height) / 2.0;
    l.duration = f64::from(scene.frames);
    let mut at = 0;
    if !group.is_empty() {
        let group_at = scene.layers.iter().position(|c| &c.id == group);
        let first_child = scene.layers.iter().position(|c| &c.group_id == group);
        at = first_child.or(group_at.map(|g| g + 1)).unwrap_or(0);
    }
    scene.layers.insert(at, Arc::new(l));
    scene.selected = at as i32;
    Some(at)
}

// ---- Source Text and counters (Layer > Source Text Expression, Add Counter) ----------

/// The expression a layer's text is written by, and whether it is on.
pub fn source_text(l: &Layer) -> (String, bool) {
    let on = l.extra.get("textExpressionOn").map_or(true, |v| v.to_bool(true));
    (l.extra.text("textExpression").to_str().into_owned(), on)
}

/// setSourceTextCore: what a text layer shows worked out by an expression (an
/// empty one takes it off). False when there is nothing to change: not a text
/// layer, locked, or the same.
pub fn set_source_text(l: &mut Layer, expression: &str, on: bool) -> bool {
    if l.kind != "text" || l.locked {
        return false;
    }
    let wanted = if expression.trim().is_empty() { "" } else { expression };
    let (has, was_on) = source_text(l);
    if has == wanted && (wanted.is_empty() || was_on == on) {
        return false;
    }
    if wanted.is_empty() {
        l.extra.remove("textExpression");
    } else {
        l.extra.insert("textExpression", Json::String(Wtf8::from(wanted)));
    }
    if wanted.is_empty() || on {
        l.extra.remove("textExpressionOn");
    } else {
        l.extra.insert("textExpressionOn", Json::Bool(false));
    }
    true
}

/// What Add Counter counts.
#[derive(Clone, Debug)]
pub struct Counter {
    pub from: f64,
    pub to: f64,
    /// How long it counts; 0 for the layer's length.
    pub seconds: f64,
    pub decimals: i32,
    /// 0 1,234,567.89; 1 1.234.567,89; 2 not at all.
    pub grouping: i32,
    /// 0 steady; 1 slowing into the last number; 2 easing in and out.
    pub easing: i32,
    pub prefix: String,
    pub suffix: String,
}

impl Default for Counter {
    fn default() -> Counter {
        Counter { from: 0.0, to: 1_000_000.0, seconds: 3.0, decimals: 0, grouping: 0, easing: 1, prefix: String::new(), suffix: String::new() }
    }
}

/// The Source Text expression a counter writes its number with.
pub fn counter_expression(control: &str, decimals: i32, grouping: i32, prefix: &str, suffix: &str) -> String {
    let literal = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
    let mut written = if grouping == 2 {
        format!("n.toFixed({decimals})")
    } else {
        format!("n.toLocaleString(\"{}\", {decimals})", if grouping == 1 { "id-ID" } else { "en-US" })
    };
    if !prefix.is_empty() {
        written = format!("{} + {written}", literal(prefix));
    }
    if !suffix.is_empty() {
        written = format!("{written} + {}", literal(suffix));
    }
    format!("var n = effect({})(\"Slider\");\n{written}", literal(control))
}

/// addCounterCore: a number counting from one value to another on each of
/// `layers` that is text -- a Slider control named Counter, keyed, and a Source
/// Text expression that writes it. With none of them text, a new text layer in
/// the middle of the Main counts, from the playhead on. The layers counting.
pub fn add_counter(scene: &mut Scene, layers: &[usize], counter: &Counter, group: &Wtf8) -> Vec<usize> {
    if !counter.from.is_finite() || !counter.to.is_finite() {
        return Vec::new();
    }
    let mut chosen: Vec<usize> = Vec::new();
    for &i in layers {
        if scene.layers.get(i).is_some_and(|l| l.kind == "text" && !l.locked) && !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    if chosen.is_empty() {
        if scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
            return chosen;
        }
        let mut l = Layer::default();
        l.group_id = group.clone();
        l.kind = Wtf8::from("text");
        l.name = Wtf8::from("Counter");
        l.named_by_hand = true;
        l.text = Wtf8::from("0");
        l.p[slot::POSITION_X].base = f64::from(scene.width) / 2.0;
        l.p[slot::POSITION_Y].base = f64::from(scene.height) / 2.0;
        l.start = scene.frame.round().clamp(0.0, f64::from((scene.frames - 1).max(0)));
        l.duration = (f64::from(scene.frames) - l.start).max(1.0);
        let mut at = 0;
        if !group.is_empty() {
            let group_at = scene.layers.iter().position(|c| &c.id == group);
            let first_child = scene.layers.iter().position(|c| &c.group_id == group);
            at = first_child.or(group_at.map(|g| g + 1)).unwrap_or(0);
        }
        scene.layers.insert(at, Arc::new(l));
        scene.selected = at as i32;
        chosen.push(at);
    }
    let fps = scene.fps.max(1);
    for &i in &chosen {
        let l = Arc::make_mut(&mut scene.layers[i]);
        let uid = add_expression_control(l, "slider", "Counter");
        let name = expression_controls(l).into_iter().find(|c| c.uid == uid).map_or_else(|| "Counter".to_string(), |c| c.name.to_string());
        let Some(curve) = l.find_extra(&expression_control_curve(&uid, "Slider")) else { continue };
        // Over the time asked for, the layer's whole length at most: the last
        // number is there by its last frame.
        let whole = (l.duration.ceil() - 1.0).max(1.0);
        let span = if counter.seconds > 0.0 { (counter.seconds * f64::from(fps)).min(whole) } else { whole }.round().max(1.0);
        let mut first = crate::keys::Key { frame: 0.0, value: counter.from, ..Default::default() };
        let last = crate::keys::Key { frame: span, value: counter.to, ..Default::default() };
        if counter.easing == 1 {
            // Quick off the mark, settling into the last number.
            first.custom = true;
            first.curve = [0.16, 1.0, 0.3, 1.0];
        } else if counter.easing == 2 {
            first.ease = crate::keys::Ease { kind: crate::keys::KIND_NAMED, name: crate::keys::intern(&"ease".encode_utf16().collect::<Vec<_>>()) };
        }
        if let Some(p) = l.at_mut(curve) {
            p.keys = crate::project::KeyList::from_keys(&[first, last]);
        }
        let written = counter_expression(&name, counter.decimals.clamp(0, 6), counter.grouping.clamp(0, 2), &counter.prefix, &counter.suffix);
        l.extra.insert("textExpression", Json::String(Wtf8::from(written.as_str())));
        l.extra.remove("textExpressionOn");
    }
    chosen
}

// ---- Particle layers from a preset (particles.cpp's applyParticlePreset) -------------

/// The particle looks a layer can start from (particlePresetNames).
/// The Qt program's eight, then two of the shapes Wavy-Flo RS adds.
pub const PARTICLE_PRESETS: [&str; 10] = ["Sparkle", "Snow", "Petals", "Bokeh", "Sparks", "Confetti", "Dust", "Fireflies", "Hearts", "Music Notes"];

/// particleSetting, for the settings these need.
fn particle_number(l: &Layer, key: &str, fallback: f64) -> f64 {
    match l.particles.get(key) {
        Some(Json::Bool(b)) => f64::from(u8::from(*b)),
        Some(v) => {
            let x = v.to_double(fallback);
            if x.is_finite() {
                x
            } else {
                fallback
            }
        }
        None => fallback,
    }
}

/// makeParticleLayerDeep: a particle layer of its own made in depth, its
/// particles near and far -- its emitter a quarter wider each way it has,
/// and as much more flow as that is more area, so the frame holds as many
/// as before. False when it already stands in depth.
pub fn make_particle_layer_deep(l: &mut Layer, width: i32) -> bool {
    let volume = l.three_d && (particle_number(l, "depth", 0.0) > 0.0 || particle_number(l, "speedZ", 0.0) != 0.0);
    if l.kind != "particles" || volume {
        return false;
    }
    let shape = (particle_number(l, "shape", 0.0) as i32).clamp(0, 10);
    let emitter = (particle_number(l, "emitter", 0.0) as i32).clamp(0, 5);
    l.three_d = true;
    l.particles.insert("depth", Json::Double(((if shape == 3 || shape == 7 { 0.4 } else { 0.8 }) * f64::from(width.max(1))).round()));
    const GROW: f64 = 1.25;
    let mut more = 1.0;
    if (1..=4).contains(&emitter) {
        let wide = particle_number(l, "emitterWidth", 200.0) * GROW;
        l.particles.insert("emitterWidth", Json::Double(wide));
        more *= GROW;
        if emitter >= 2 {
            let tall = particle_number(l, "emitterHeight", 200.0) * GROW;
            l.particles.insert("emitterHeight", Json::Double(tall));
            more *= GROW;
        }
    }
    if more != 1.0 {
        let rate = &mut l.p[slot::PARTICLE_RATE];
        rate.base *= more;
        rate.keys.edit(|list| {
            for k in list.keys_mut() {
                k.value *= more;
            }
        });
    }
    true
}

/// applyParticlePreset: a particle look -- its emitter placed in a Main
/// `w` by `h`, its particles' colours, sizes, life and motion. A layer of
/// its own is then made in depth. False for a name that is none of them.
pub fn apply_particle_preset(l: &mut Layer, w: f64, h: f64, name: &str) -> bool {
    use Json::{Double as D, Integer as I};
    let text = |t: &str| Json::String(Wtf8::from(t));
    let own = l.kind == "particles";
    let (keep_x, keep_y) = (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base);
    // Rate, Life, Speed, Direction, Spread, Size, Gravity, Wind, Turbulence, Spin.
    let (settings, motion, y): (Vec<(&str, Json)>, [f64; 10], f64) = match name {
        "Sparkle" => (
            vec![
                ("emitter", I(if own { 2 } else { 5 })),
                ("emitterWidth", I(400)),
                ("emitterHeight", I(200)),
                ("shape", I(5)),
                ("colorStart", text("#ffffff")),
                ("colorEnd", text("#ffd76a")),
                ("sizeVariance", I(60)),
                ("lifeVariance", I(40)),
                ("sizeEnd", I(0)),
                ("fadeIn", I(25)),
                ("fadeOut", I(40)),
                ("turbulenceFrequency", D(0.8)),
                ("seed", I(17)),
                ("blend", I(1)),
            ],
            [18.0, 1.2, 12.0, 0.0, 360.0, 18.0, 0.0, 0.0, 6.0, 120.0],
            h / 2.0,
        ),
        "Snow" => (
            vec![
                ("emitter", I(1)),
                ("emitterWidth", D(w * 1.3)),
                ("shape", I(0)),
                ("colorStart", text("#ffffff")),
                ("colorEnd", text("#dde8ff")),
                ("sizeVariance", I(60)),
                ("speedVariance", I(40)),
                ("lifeVariance", I(20)),
                ("fadeIn", I(5)),
                ("fadeOut", I(15)),
                ("opacity", I(90)),
                ("opacityVariance", I(40)),
                ("turbulenceFrequency", D(0.4)),
                ("preroll", I(8)),
                ("seed", I(7)),
            ],
            [60.0, 8.0, 90.0, 180.0, 20.0, 9.0, 4.0, 8.0, 40.0, 0.0],
            -h * 0.05,
        ),
        "Petals" => (
            vec![
                ("emitter", I(1)),
                ("emitterWidth", D(w * 1.2)),
                ("shape", I(4)),
                ("colorStart", text("#ffc4dc")),
                ("colorEnd", text("#ff9ec4")),
                ("colorVariance", I(6)),
                ("sizeVariance", I(35)),
                ("speedVariance", I(35)),
                ("fadeIn", I(5)),
                ("fadeOut", I(15)),
                ("turbulenceFrequency", D(0.6)),
                ("preroll", I(7)),
                ("seed", I(3)),
            ],
            [14.0, 9.0, 70.0, 160.0, 30.0, 22.0, 10.0, 20.0, 60.0, 90.0],
            -h * 0.06,
        ),
        "Bokeh" => (
            vec![
                ("emitter", I(2)),
                ("emitterWidth", D(w)),
                ("emitterHeight", D(h)),
                ("shape", I(6)),
                ("colorStart", text("#ffd89a")),
                ("colorEnd", text("#ff9ad0")),
                ("colorVariance", I(18)),
                ("sizeVariance", I(60)),
                ("lifeVariance", I(40)),
                ("fadeIn", I(30)),
                ("fadeOut", I(35)),
                ("opacity", I(70)),
                ("turbulenceFrequency", D(0.25)),
                ("preroll", I(6)),
                ("seed", I(11)),
                ("blend", I(1)),
            ],
            [5.0, 6.0, 12.0, 0.0, 360.0, 110.0, 0.0, 0.0, 30.0, 0.0],
            h / 2.0,
        ),
        "Sparks" => (
            vec![
                ("emitter", I(0)),
                ("shape", I(3)),
                ("colorStart", text("#fff2b0")),
                ("colorEnd", text("#ff5a1a")),
                ("sizeVariance", I(50)),
                ("speedVariance", I(45)),
                ("lifeVariance", I(40)),
                ("sizeEnd", I(30)),
                ("fadeIn", I(0)),
                ("fadeOut", I(50)),
                ("drag", D(1.2)),
                ("seed", I(5)),
                ("blend", I(1)),
            ],
            [120.0, 1.4, 520.0, 0.0, 70.0, 6.0, 600.0, 0.0, 0.0, 0.0],
            h * 0.75,
        ),
        "Confetti" => (
            vec![
                ("emitter", I(1)),
                ("emitterWidth", D(w)),
                ("shape", I(7)),
                ("colorStart", text("#ff4d6d")),
                ("colorEnd", text("#ff4d6d")),
                ("colorVariance", I(100)),
                ("sizeVariance", I(30)),
                ("speedVariance", I(50)),
                ("fadeIn", I(0)),
                ("fadeOut", I(10)),
                ("drag", D(0.8)),
                ("turbulenceFrequency", D(0.8)),
                ("burst", I(150)),
                ("seed", I(9)),
            ],
            [25.0, 5.0, 160.0, 180.0, 50.0, 16.0, 120.0, 0.0, 50.0, 240.0],
            -h * 0.05,
        ),
        "Dust" => (
            vec![
                ("emitter", I(2)),
                ("emitterWidth", D(w)),
                ("emitterHeight", D(h)),
                ("shape", I(0)),
                ("colorStart", text("#fff4e0")),
                ("colorEnd", text("#fff4e0")),
                ("sizeVariance", I(70)),
                ("lifeVariance", I(50)),
                ("fadeIn", I(40)),
                ("fadeOut", I(40)),
                ("opacity", I(55)),
                ("opacityVariance", I(50)),
                ("turbulenceFrequency", D(0.3)),
                ("preroll", I(8)),
                ("seed", I(21)),
                ("blend", I(1)),
            ],
            [30.0, 8.0, 6.0, 0.0, 360.0, 5.0, -2.0, 3.0, 25.0, 0.0],
            h / 2.0,
        ),
        "Fireflies" => (
            vec![
                ("emitter", I(2)),
                ("emitterWidth", D(w * 0.9)),
                ("emitterHeight", D(h * 0.6)),
                ("shape", I(0)),
                ("colorStart", text("#d8ff7a")),
                ("colorEnd", text("#9dff5a")),
                ("colorVariance", I(8)),
                ("sizeVariance", I(40)),
                ("lifeVariance", I(40)),
                ("fadeIn", I(35)),
                ("fadeOut", I(45)),
                ("turbulenceFrequency", D(0.5)),
                ("preroll", I(5)),
                ("seed", I(13)),
                ("blend", I(1)),
            ],
            [8.0, 5.0, 20.0, 0.0, 360.0, 18.0, -4.0, 0.0, 70.0, 0.0],
            h * 0.55,
        ),
        // Hearts rising from below the frame, upright, pink to rose.
        "Hearts" => (
            vec![
                ("emitter", I(1)),
                ("emitterWidth", D(w * 0.9)),
                ("shape", I(8)),
                ("colorStart", text("#ff8fc2")),
                ("colorEnd", text("#ff4f8b")),
                ("colorVariance", I(6)),
                ("sizeVariance", I(45)),
                ("speedVariance", I(35)),
                ("lifeVariance", I(25)),
                ("sizeEnd", I(70)),
                ("fadeIn", I(12)),
                ("fadeOut", I(35)),
                ("turbulenceFrequency", D(0.5)),
                ("randomRotation", I(0)),
                ("preroll", I(6)),
                ("seed", I(19)),
            ],
            [10.0, 5.0, 110.0, 0.0, 25.0, 28.0, -10.0, 0.0, 40.0, 0.0],
            h * 1.04,
        ),
        // Notes drifting up and away from where they are sung, upright.
        "Music Notes" => (
            vec![
                ("emitter", I(2)),
                ("emitterWidth", D(w * 0.3)),
                ("emitterHeight", I(40)),
                ("shape", I(9)),
                ("colorStart", text("#ffffff")),
                ("colorEnd", text("#8fd3ff")),
                ("colorVariance", I(30)),
                ("sizeVariance", I(30)),
                ("speedVariance", I(30)),
                ("lifeVariance", I(25)),
                ("sizeEnd", I(90)),
                ("fadeIn", I(10)),
                ("fadeOut", I(40)),
                ("turbulenceFrequency", D(0.6)),
                ("randomRotation", I(0)),
                ("preroll", I(4)),
                ("seed", I(23)),
            ],
            [6.0, 4.0, 90.0, 0.0, 50.0, 34.0, -15.0, 10.0, 50.0, 0.0],
            h * 0.8,
        ),
        _ => return false,
    };
    let slots = [
        slot::PARTICLE_RATE,
        slot::PARTICLE_LIFE,
        slot::PARTICLE_SPEED,
        slot::PARTICLE_DIRECTION,
        slot::PARTICLE_SPREAD,
        slot::PARTICLE_SIZE,
        slot::PARTICLE_GRAVITY,
        slot::PARTICLE_WIND,
        slot::PARTICLE_TURBULENCE,
        slot::PARTICLE_SPIN,
    ];
    for (k, v) in slots.into_iter().zip(motion) {
        l.p[k] = Property::with_base(v);
    }
    // A preset places a particle layer's emitter in the frame; given to a
    // title or a shape, it leaves the layer where it is.
    if own {
        l.p[slot::POSITION_X].base = w / 2.0;
        l.p[slot::POSITION_Y].base = y;
    } else {
        l.p[slot::POSITION_X].base = keep_x;
        l.p[slot::POSITION_Y].base = keep_y;
    }
    let mut o = Object::new();
    for (key, value) in settings {
        o.insert(key, value);
    }
    l.particles = o;
    if own {
        make_particle_layer_deep(l, w as i32);
    }
    true
}

/// dropOpening: the first `elapsed` frames of a layer cut away, its keys
/// and its footage moved so the rest stays where it was.
pub fn drop_opening(l: &mut Layer, elapsed: f64, fps: i32) {
    l.start += elapsed;
    l.duration -= elapsed;
    for curve in curves_mut(l) {
        if !curve.keys.is_empty() {
            curve.keys.edit(|list| {
                for k in list.keys_mut() {
                    k.frame -= elapsed;
                }
            });
        }
    }
    if l.source_duration_ms > 0.0 {
        l.source_offset_ms += elapsed * 1000.0 / f64::from(fps.max(1));
    } else if let Some(Json::Array(markers)) = l.extra.get_mut("markers") {
        // Its markers count from its start, which moved: held where they were.
        for m in markers.iter_mut() {
            if let Json::Object(o) = m {
                let frame = o.get("frame").map(|f| f.to_double(0.0));
                if let Some(frame) = frame {
                    o.insert("frame", Json::Double(frame - elapsed));
                }
            }
        }
    }
}

/// The layers at `indices` and everything inside the groups among them,
/// in the Main's order (layersWithContents).
pub fn layers_with_contents(scene: &Scene, indices: &[usize]) -> Vec<usize> {
    let mut held: HashSet<Wtf8> = indices.iter().filter_map(|&i| scene.layers.get(i)).map(|l| l.id.clone()).collect();
    loop {
        let more: Vec<Wtf8> = scene
            .layers
            .iter()
            .filter(|l| !held.contains(&l.id) && (held.contains(&l.group_id) || held.contains(&l.structure_id)))
            .map(|l| l.id.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        held.extend(more);
    }
    (0..scene.layers.len()).filter(|&i| held.contains(&scene.layers[i].id)).collect()
}

/// renewLayerIds: copies given ids of their own, and what among them
/// points at another of them (its group, parent, matte) pointed at its copy.
pub fn renew_layer_ids(parts: &mut [Layer]) -> HashMap<Wtf8, Wtf8> {
    let map: HashMap<Wtf8, Wtf8> = parts.iter().map(|l| (l.id.clone(), new_id())).collect();
    for l in parts.iter_mut() {
        l.id = map[&l.id].clone();
        for link in [&mut l.group_id, &mut l.parent_id, &mut l.track_matte_id, &mut l.structure_id, &mut l.dof_follow_id] {
            if let Some(n) = map.get(link) {
                *link = n.clone();
            }
        }
        // The links kept under the project file's own names.
        if let Some(n) = map.get(&l.aim_at_id()) {
            l.set_aim_at_id(n);
        }
        if let Some(n) = map.get(&l.extra.text("lightPicture")) {
            l.extra.insert("lightPicture", crate::project::Json::String(n.clone()));
        }
        let mut cast = l.projection();
        if map.contains_key(&cast.picture) || map.contains_key(&cast.camera) {
            cast.picture = map.get(&cast.picture).cloned().unwrap_or(cast.picture);
            cast.camera = map.get(&cast.camera).cloned().unwrap_or(cast.camera);
            l.set_projection(&cast);
        }
        // A template's controls name its own layers; an instance copied with
        // its template shows the copy.
        crate::essential::renew_links(l, &map);
    }
    map
}

/// splitLayer: the layer cut at Main frame `at`, the second part (a copy of
/// what a group holds with it) put above it. Its place, or None where `at`
/// is not inside the layer.
pub fn split_layer(scene: &mut Scene, index: usize, at: f64) -> Option<usize> {
    let fps = scene.fps;
    let head = scene.layers.get(index)?;
    let elapsed = at - head.start;
    if elapsed <= 0.0 || elapsed >= head.duration {
        return None;
    }
    if head.kind == "group" && head.source_duration_ms <= 0.0 {
        let l = Arc::make_mut(&mut scene.layers[index]);
        l.source_duration_ms = l.duration * 1000.0 / f64::from(fps.max(1));
        l.source_offset_ms = 0.0;
    }
    let head_id = scene.layers[index].id.clone();
    let mut parts: Vec<Layer> = layers_with_contents(scene, &[index]).into_iter().map(|i| (*scene.layers[i]).clone()).collect();
    let map = renew_layer_ids(&mut parts);
    let tail_id = map.get(&head_id)?.clone();
    if let Some(tail) = parts.iter_mut().find(|p| p.id == tail_id) {
        drop_opening(tail, elapsed, fps);
    }
    Arc::make_mut(&mut scene.layers[index]).duration = elapsed;
    let count = parts.len();
    for (k, part) in parts.into_iter().enumerate() {
        scene.layers.insert(index + k, Arc::new(part));
    }
    (index..index + count).find(|&i| scene.layers[i].id == tail_id)
}

/// Trim In (or Out) to Playhead on these layers; false when none has the
/// playhead inside it.
pub fn trim_to_playhead(scene: &mut Scene, targets: &[usize], in_point: bool) -> bool {
    let (frame, fps) = (scene.frame, scene.fps);
    let trimming: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|&i| {
            let l = &scene.layers[i];
            if in_point {
                frame > l.start && frame < l.start + l.duration
            } else {
                frame >= l.start && frame < l.start + l.duration - 1.0
            }
        })
        .collect();
    for &i in &trimming {
        let l = Arc::make_mut(&mut scene.layers[i]);
        if l.kind == "group" && l.source_duration_ms <= 0.0 {
            l.source_duration_ms = l.duration * 1000.0 / f64::from(fps.max(1));
            l.source_offset_ms = 0.0;
        }
        if in_point {
            drop_opening(l, frame - l.start, fps);
        } else {
            l.duration = frame - l.start + 1.0;
        }
    }
    !trimming.is_empty()
}

/// Move In (or Out) to Playhead: the layers slid so they start (or end) at
/// the playhead.
pub fn move_to_playhead(scene: &mut Scene, targets: &[usize], in_point: bool) -> bool {
    let frame = scene.frame;
    let mut moved = false;
    for &i in targets {
        let l = &scene.layers[i];
        let to = if in_point { frame } else { frame - l.duration + 1.0 };
        if (to - l.start).abs() > 1e-9 {
            Arc::make_mut(&mut scene.layers[i]).start = to;
            moved = true;
        }
    }
    moved
}

/// The layers at `targets` deleted, and what the groups among them hold.
pub fn delete_layers(scene: &mut Scene, targets: &[usize]) -> bool {
    let gone: HashSet<usize> = layers_with_contents(scene, targets).into_iter().collect();
    if gone.is_empty() {
        return false;
    }
    let mut i = 0;
    scene.layers.retain(|_| {
        let keep = !gone.contains(&i);
        i += 1;
        keep
    });
    scene.selected = -1;
    true
}

/// Duplicate: each layer (with what a group holds) copied with ids of its
/// own just above itself. The copies' places, top first.
pub fn duplicate_layers(scene: &mut Scene, targets: &[usize]) -> Vec<usize> {
    let mut sorted: Vec<usize> = targets.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut made = Vec::new();
    for index in sorted {
        if scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
            break;
        }
        let ids: Vec<usize> = layers_with_contents(scene, &[index]);
        let mut parts: Vec<Layer> = ids.iter().map(|&i| (*scene.layers[i]).clone()).collect();
        let head = scene.layers[index].id.clone();
        let map = renew_layer_ids(&mut parts);
        // The copy of the layer asked for is told apart by its name.
        if let Some(copy) = parts.iter_mut().find(|p| Some(&p.id) == map.get(&head)) {
            let mut name = copy.name.to_string();
            name.push_str(" copy");
            copy.name = Wtf8::from(name.as_str());
        }
        let first = *ids.first().unwrap_or(&index);
        let count = parts.len();
        for (k, part) in parts.into_iter().enumerate() {
            scene.layers.insert(first + k, Arc::new(part));
        }
        for m in &mut made {
            if *m >= first {
                *m += count;
            }
        }
        if let Some(at) = (first..first + count).find(|&i| Some(&scene.layers[i].id) == map.get(&head)) {
            made.push(at);
        }
    }
    made.sort_unstable();
    made
}

/// A layer moved from `from` to before `to` in the stack (Arrange): its
/// new place.
pub fn move_layer(scene: &mut Scene, from: usize, to: usize) -> usize {
    if from >= scene.layers.len() {
        return from;
    }
    let l = scene.layers.remove(from);
    let to = if to > from { to - 1 } else { to }.min(scene.layers.len());
    scene.layers.insert(to, l);
    to
}

/// The value of property `slot` of layer `li` set at the layer's own frame
/// `t`: a key there when it is animated (Property::set), else its value.
pub fn set_property(scene: &mut Scene, li: usize, index: usize, t: f64, value: f64) {
    let l = Arc::make_mut(&mut scene.layers[li]);
    // The dimensions held together with it are keyed with it (setValue).
    let linked = dimensions_with(l, index);
    let Some(p) = l.at(index) else { return };
    let value = orientation::written(l, index, t, value);
    let mut animated = !p.keys.is_empty() || linked.iter().any(|&a| l.at(a).is_some_and(|q| !q.keys.is_empty()));
    // Animation > Key Every Change: a value with no keys yet, changed, is
    // keyed here too.
    animated |= key_every_change() && (p.keyed_at(t) - value).abs() > 1e-9;
    if !animated {
        if let Some(p) = l.at_mut(index) {
            p.base = value;
        }
        return;
    }
    let others: Vec<(usize, f64)> = linked.iter().filter(|&&a| a != index && l.at(a).is_some()).map(|&a| (a, orientation::written(l, a, t, l.keyed_at(a, t)))).collect();
    for (a, v) in std::iter::once((index, value)).chain(others) {
        if let Some(p) = l.at_mut(a) {
            p.keys.edit(|list| keys::set(list, t, v));
        }
    }
    orientation::settle(&mut scene.layers[li], index);
}

/// The transform dimensions edited together with `index`, itself among them: the layer's own and
/// those of the transforms stacked on it. (Each rotation of a layer in depth is keyed by itself,
/// as After Effects has them.)
pub fn dimensions_with(l: &Layer, index: usize) -> Vec<usize> {
    l.dimensions_with(index)
}

thread_local!(static KEY_EVERY_CHANGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Animation > Key Every Change, for the edits made on this thread.
pub fn key_every_change() -> bool {
    KEY_EVERY_CHANGE.with(std::cell::Cell::get)
}

pub fn set_key_every_change(on: bool) {
    KEY_EVERY_CHANGE.with(|c| c.set(on));
}

/// The keyframe icon clicked: animated, a key at `t` with the value it has there; not,
/// its keys gone and the value it had at `t` kept.
pub fn set_animated(scene: &mut Scene, li: usize, index: usize, t: f64, now: f64, on: bool) {
    let l = Arc::make_mut(&mut scene.layers[li]);
    let now = orientation::written(l, index, t, now);
    let Some(p) = l.at_mut(index) else { return };
    if on {
        if p.keys.is_empty() {
            p.keys.edit(|list| keys::set(list, t, now));
        }
    } else {
        p.keys.edit(|list| list.clear());
        p.base = now;
    }
    orientation::settle(&mut scene.layers[li], index);
}

/// A key at `t` (with the value there) or, where there is one, gone.
pub fn toggle_key(scene: &mut Scene, li: usize, index: usize, t: f64, now: f64) {
    let l = Arc::make_mut(&mut scene.layers[li]);
    let now = orientation::written(l, index, t, now);
    let Some(p) = l.at_mut(index) else { return };
    let at = p.keys.keys().iter().position(|k| (k.frame - t).abs() < 0.001);
    match at {
        Some(i) => {
            let last = p.keys.len() == 1;
            p.keys.edit(|list| list.erase(i, i + 1));
            if last {
                p.base = now;
            }
        }
        None => p.keys.edit(|list| keys::set(list, t, now)),
    }
    orientation::settle(&mut scene.layers[li], index);
}

/// Keys of the layers moved in time by `by` frames: `(layer, property, key)`.
pub fn move_keys(scene: &mut Scene, picked: &[(usize, usize, usize)], by: f64) {
    let mut per: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for &(li, p, k) in picked {
        per.entry((li, p)).or_default().push(k);
    }
    for ((li, p), ks) in per {
        let Some(l) = scene.layers.get_mut(li) else { continue };
        let l = Arc::make_mut(l);
        let Some(curve) = l.at_mut(p) else { continue };
        curve.keys.edit(|list| {
            for &k in &ks {
                if let Some(key) = list.keys_mut().get_mut(k) {
                    key.frame += by;
                }
            }
            keys::msvc_sort(list.keys_mut(), &|a: &keys::Key, b: &keys::Key| a.frame < b.frame);
        });
        orientation::settle(&mut scene.layers[li], p);
    }
}

/// Keys deleted: `(layer, property, key)`.
pub fn delete_keys(scene: &mut Scene, picked: &[(usize, usize, usize)]) -> bool {
    let mut per: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for &(li, p, k) in picked {
        per.entry((li, p)).or_default().push(k);
    }
    let mut any = false;
    for ((li, p), mut ks) in per {
        let Some(l) = scene.layers.get_mut(li) else { continue };
        let l = Arc::make_mut(l);
        let Some(curve) = l.at_mut(p) else { continue };
        ks.sort_unstable_by(|a, b| b.cmp(a));
        let value = curve.keys.keys().first().map(|k| k.value);
        curve.keys.edit(|list| {
            for k in ks {
                if k < list.len() {
                    list.erase(k, k + 1);
                    any = true;
                }
            }
        });
        if curve.keys.is_empty() {
            if let Some(v) = value {
                curve.base = v;
            }
        }
        orientation::settle(&mut scene.layers[li], p);
    }
    any
}

/// Timeline::ease: the keys picked, and those before a picked one, leave
/// for the next key as `kind` says (linear, hold, ease in, out, in and out),
/// their own handles let go.
pub fn ease_keys(scene: &mut Scene, picked: &[(usize, usize, usize)], kind: u32) -> bool {
    let mut layers: Vec<usize> = picked.iter().map(|k| k.0).collect();
    layers.sort_unstable();
    layers.dedup();
    let mut any = false;
    for li in layers {
        let Some(l) = scene.layers.get(li) else { continue };
        let count = PROPERTY_COUNT + l.extra_curves.len();
        let touched: Vec<usize> = (0..count)
            .filter(|&p| {
                let n = l.at(p).map_or(0, |c| c.keys.len());
                (0..n.saturating_sub(1)).any(|k| picked.contains(&(li, p, k)) || picked.contains(&(li, p, k + 1)))
            })
            .collect();
        if touched.is_empty() {
            continue;
        }
        let l = Arc::make_mut(&mut scene.layers[li]);
        for p in touched {
            let Some(curve) = l.at_mut(p) else { continue };
            curve.keys.edit(|list| {
                let n = list.len();
                for k in 0..n.saturating_sub(1) {
                    if picked.contains(&(li, p, k)) || picked.contains(&(li, p, k + 1)) {
                        let key = &mut list.keys_mut()[k];
                        key.ease = keys::Ease { kind, name: 0 };
                        key.custom = false;
                        key.has_norm_curve = false;
                        key.norm_curve = [0.0, 0.0];
                        any = true;
                    }
                }
            });
        }
    }
    any
}

/// Toggle Hold: the picked keys held, or straight again when all are held.
pub fn toggle_hold(scene: &mut Scene, picked: &[(usize, usize, usize)]) -> bool {
    let all_held = picked.iter().all(|&(li, p, k)| {
        scene.layers.get(li).and_then(|l| l.at(p)).and_then(|c| c.keys.keys().get(k)).is_none_or(|key| key.ease.kind == keys::KIND_HOLD)
    });
    ease_keys(scene, picked, if all_held { keys::KIND_LINEAR } else { keys::KIND_HOLD })
}

/// addMarker: a marker at the playhead, unless one is there; false then.
pub fn add_marker(scene: &mut Scene) -> bool {
    let at = scene.frame.round().clamp(0.0, f64::from((scene.frames - 1).max(0)));
    if scene.markers.iter().any(|m| (m.frame - at).abs() < 0.5 && !m.beat) {
        return false;
    }
    scene.markers.push(crate::project::Marker { frame: at, label: Wtf8::new(), beat: false, ..Default::default() });
    scene.markers.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    true
}

/// setPlayRange: the Play Range's start (B) or end (N) at the playhead, the
/// other end kept unless it would be on the wrong side.
pub fn set_play_range(scene: &mut Scene, start: bool) {
    let at = (scene.frame.floor() as i32).clamp(0, (scene.frames - 1).max(0));
    let (first, last) = (scene.play_first(), scene.play_last());
    if start {
        scene.play_start = at;
        scene.play_end = if at < last { last } else { scene.frames - 1 };
    } else {
        scene.play_end = at;
        scene.play_start = if at > first { first } else { 0 };
    }
    if !scene.has_play_range() {
        scene.play_start = -1;
        scene.play_end = -1;
    }
}

/// An affine transform's inverse (QTransform::inverted for the affine kind).
pub fn inverse_affine(t: &crate::project::transform::Transform) -> Option<crate::project::transform::Transform> {
    let (a, b, c, d) = (t.m11(), t.m12(), t.m21(), t.m22());
    let det = a * d - b * c;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let (dx, dy) = (t.dx(), t.dy());
    Some(crate::project::transform::Transform::affine(d / det, -b / det, -c / det, a / det, (c * dy - d * dx) / det, (b * dx - a * dy) / det))
}

/// A layer turned 3D (or flat). Turned 3D with no binding in depth yet, it
/// takes its flat one there.
pub fn set_three_d(l: &mut Layer, on: bool) {
    const FLAT: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    l.three_d = on;
    if on && (!l.parent_bind_3d_general || l.parent_bind_3d == FLAT) {
        let [a, b, c, d, dx, dy] = l.parent_bind.map(|v| v as f32);
        l.parent_bind_3d = [a, c, 0.0, dx, b, d, 0.0, dy, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        l.parent_bind_3d_general = l.parent_bind_3d != FLAT;
    }
}

/// setLayerParent: the layer hung from another (or from none), bound so it
/// stays where it is in the frame, in 2D and in 3D. False where it cannot be
/// (itself, a loop, a Layer Struktur, a parent that cannot be undone).
pub fn set_layer_parent(scene: &mut Scene, child: usize, parent: Option<usize>) -> bool {
    use crate::project::frame::Frames;
    use crate::project::matrix::Matrix4;
    use crate::project::transform::Transform;
    let n = scene.layers.len();
    if child >= n || parent == Some(child) || parent.is_some_and(|p| p >= n) {
        return false;
    }
    let l = &scene.layers[child];
    if let Some(p) = parent {
        if l.is_structure() || scene.layers[p].is_structure() {
            return false;
        }
        // Never a loop: the child is not among the parent's own parents.
        let mut cursor = scene.layers[p].id.clone();
        let mut seen = HashSet::new();
        while !cursor.is_empty() {
            if cursor == l.id || !seen.insert(cursor.clone()) {
                return false;
            }
            cursor = scene.layers.iter().find(|c| c.id == cursor).map(|c| c.parent_id.clone()).unwrap_or_default();
        }
    }
    let frame = scene.frame;
    let (bind2, bind3, id) = {
        let frames = Frames::new(scene);
        let old = scene.layers.iter().position(|c| !l.parent_id.is_empty() && c.id == l.parent_id);
        let bound3 = if l.parent_bind_3d_general { Matrix4::from_rows(&l.parent_bind_3d) } else { Matrix4::identity() };
        let previous3 = match old {
            Some(o) => frames.world_matrix(o, frame).mul(&bound3),
            None => bound3,
        };
        let b = l.parent_bind;
        let mut previous2 = Transform::affine(b[0], b[1], b[2], b[3], b[4], b[5]);
        if let Some(o) = old {
            previous2 = previous2.then(&frames.world_transform_2d(o, frame));
        }
        let (target, target3) = match parent {
            Some(p) => (frames.world_transform_2d(p, frame), frames.world_matrix(p, frame)),
            None => (Transform::identity(), Matrix4::identity()),
        };
        let Some(target_inv) = inverse_affine(&target) else { return false };
        let Some(target3_inv) = target3.inverted() else { return false };
        let id = parent.map(|p| scene.layers[p].id.clone()).unwrap_or_default();
        (previous2.then(&target_inv), target3_inv.mul(&previous3), id)
    };
    let l = Arc::make_mut(&mut scene.layers[child]);
    l.parent_bind = [bind2.m11(), bind2.m12(), bind2.m21(), bind2.m22(), bind2.dx(), bind2.dy()];
    for r in 0..4 {
        for c in 0..4 {
            l.parent_bind_3d[r * 4 + c] = bind3.at(r, c);
        }
    }
    l.parent_bind_3d_general = true;
    l.parent_id = id;
    true
}

/// setTimeRemap: a video layer's time remapped, from keys that play the
/// footage straight through (straightTimeRemap), or played straight again.
pub fn set_time_remap(scene: &mut Scene, li: usize, on: bool) {
    let fps = scene.fps.max(1);
    let l = Arc::make_mut(&mut scene.layers[li]);
    let p = &mut l.p[slot::TIME_REMAP];
    p.keys.edit(|list| list.clear());
    if on {
        let last = (l.duration.ceil() - 1.0).max(1.0);
        let from = l.source_offset_ms / 1000.0;
        p.expression = crate::project::Expression::none();
        p.keys.edit(|list| {
            keys::set(list, 0.0, from);
            keys::set(list, last, from + last / f64::from(fps));
        });
    } else {
        p.base = 0.0;
    }
    l.time_remap = on;
}

/// A property's expression set (empty: none).
pub fn set_expression(scene: &mut Scene, li: usize, index: usize, text: &str) {
    let l = Arc::make_mut(&mut scene.layers[li]);
    if let Some(p) = l.at_mut(index) {
        set_expression_text(p, text);
    }
}

/// After layers are renamed (old name to new), every expression that reads one
/// by name -- `layer("Old")`, `thisComp.layer('Old')` -- reads it by its new
/// name, as long as no layer still answers to the old one; all the names in one
/// pass, so renaming "Shot 1" to "Shot 2" and "Shot 2" to "Shot 3" together
/// moves each reference once (Editor::followLayerRenames). How many
/// expressions changed.
pub fn follow_layer_renames(scene: &mut Scene, renamed: &[(Wtf8, Wtf8)]) -> usize {
    let mut follow: HashMap<Vec<u16>, Vec<u16>> = HashMap::new();
    for (was, now) in renamed {
        if !was.is_empty() && was != now && !scene.layers.iter().any(|l| l.name == *was) {
            follow.insert(was.utf16(), now.utf16());
        }
    }
    if follow.is_empty() {
        return 0;
    }
    let mut changed = 0;
    for i in 0..scene.layers.len() {
        let l = &scene.layers[i];
        let reads = l.p.iter().chain(&l.extra_curves).any(|p| renamed_references(p.expression.text(), &follow).is_some());
        if !reads {
            continue;
        }
        let l = Arc::make_mut(&mut scene.layers[i]);
        for p in l.p.iter_mut().chain(l.extra_curves.iter_mut()) {
            if let Some(text) = renamed_references(p.expression.text(), &follow) {
                p.expression = crate::project::Expression::read(&text);
                changed += 1;
            }
        }
    }
    changed
}

/// `text` with each `layer("name")` whose name is in `follow` naming the new
/// one, or `None` when it names none of them.
fn renamed_references(text: &[u16], follow: &HashMap<Vec<u16>, Vec<u16>>) -> Option<Vec<u16>> {
    let space = |u: u16| matches!(u, 9..=13 | 32);
    let opening: Vec<u16> = "layer(".encode_utf16().collect();
    let mut out = Vec::new();
    let (mut last, mut i) = (0, 0);
    while i + opening.len() <= text.len() {
        if text[i..i + opening.len()] != opening[..] {
            i += 1;
            continue;
        }
        let mut at = i + opening.len();
        while text.get(at).is_some_and(|&u| space(u)) {
            at += 1;
        }
        let Some(&quote) = text.get(at).filter(|&&u| u == u16::from(b'"') || u == u16::from(b'\'')) else {
            i += 1;
            continue;
        };
        at += 1;
        let mut name = Vec::new();
        let mut closed = false;
        while let Some(&u) = text.get(at) {
            if u == quote {
                closed = true;
                at += 1;
                break;
            }
            if u == u16::from(b'\\') {
                // A backslash takes the character after it, a line end excepted.
                let Some(&next) = text.get(at + 1).filter(|&&n| n != 10) else { break };
                name.push(next);
                at += 2;
                continue;
            }
            name.push(u);
            at += 1;
        }
        while text.get(at).is_some_and(|&u| space(u)) {
            at += 1;
        }
        if !closed || text.get(at) != Some(&u16::from(b')')) {
            i += 1;
            continue;
        }
        at += 1;
        if let Some(now) = follow.get(&name) {
            out.extend_from_slice(&text[last..i]);
            out.extend_from_slice(&opening);
            out.push(u16::from(b'"'));
            for &u in now {
                if u == u16::from(b'\\') || u == u16::from(b'"') {
                    out.push(u16::from(b'\\'));
                }
                out.push(u);
            }
            out.extend("\")".encode_utf16());
            last = at;
        }
        i = at;
    }
    if last == 0 {
        return None;
    }
    out.extend_from_slice(&text[last..]);
    Some(out)
}

/// An expression set on a property and turned on (empty text: none).
pub fn set_expression_text(p: &mut Property, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    p.expression = if text.trim().is_empty() { crate::project::Expression::none() } else { crate::project::Expression::read(&units) };
    p.expression_on = true;
}

/// The names of the fixed properties a layer's rows show, in the order the
/// Transform group lists them.
pub fn transform_slots(l: &Layer) -> Vec<(usize, &'static str)> {
    let mut rows = vec![(slot::ANCHOR_X, "Anchor Point X"), (slot::ANCHOR_Y, "Anchor Point Y")];
    if l.three_d {
        rows.push((slot::ANCHOR_Z, "Anchor Point Z"));
    }
    rows.extend([(slot::POSITION_X, "Position X"), (slot::POSITION_Y, "Position Y")]);
    if l.three_d {
        rows.push((slot::POSITION_Z, "Position Z"));
    }
    rows.extend([(slot::SCALE_X, "Scale X"), (slot::SCALE_Y, "Scale Y")]);
    if l.three_d {
        rows.push((slot::SCALE_Z, "Scale Z"));
        rows.extend([(slot::ORIENTATION_X, "Orientation X"), (slot::ORIENTATION_Y, "Orientation Y"), (slot::ORIENTATION_Z, "Orientation Z")]);
        rows.extend([(slot::ROTATION_X, "X Rotation"), (slot::ROTATION_Y, "Y Rotation")]);
    }
    rows.extend([(slot::ROTATION, "Rotation"), (slot::OPACITY, "Opacity")]);
    rows
}

/// Whether a property shows as a percentage (scale and opacity are kept as
/// fractions).
pub fn shown_as_percent(index: usize) -> bool {
    matches!(index, slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z | slot::OPACITY)
}

/// The properties with keys a layer has, fixed and extra: what its rows in
/// the timeline show when it is opened.
pub fn animated_slots(l: &Layer) -> Vec<usize> {
    (0..PROPERTY_COUNT + l.extra_curves.len()).filter(|&i| l.at(i).is_some_and(|p| !p.keys.is_empty())).collect()
}

// ---- Numbers as QJsonValue reads them ----------------------------------------------------

/// `QJsonValue::toInt(default)`: a whole number that fits, else `default`.
pub fn json_int(v: Option<&Json>, default: i32) -> i32 {
    match v {
        Some(Json::Integer(i)) if *i >= i64::from(i32::MIN) && *i <= i64::from(i32::MAX) => *i as i32,
        Some(Json::Double(d)) if d.fract() == 0.0 && *d >= f64::from(i32::MIN) && *d <= f64::from(i32::MAX) => *d as i32,
        _ => default,
    }
}

/// `QString::arg(double)`: printf's %g, six digits (Qt writes the exponent
/// with a sign and two digits at least).
pub fn qt_g(d: f64) -> String {
    if d == 0.0 {
        return "0".into();
    }
    if !d.is_finite() {
        return if d.is_nan() { "nan".into() } else if d > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let sci = format!("{d:.5e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if !(-4..6).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", trim(mantissa), sign, exponent.abs())
    } else {
        trim(&format!("{:.*}", (5 - exponent).max(0) as usize, d))
    }
}

// ---- Text Animations stacked (character_animation.h) ------------------------------------

/// The keyed Range numbers of an animator, by the name its curve has.
pub const TEXT_RANGE_CURVES: [&str; 3] = ["Range Start", "Range End", "Range Offset"];

/// textAnimatorUid: the uid of the animator in the editing places ("1" when
/// never set).
pub fn text_animator_uid(a: &Object) -> Wtf8 {
    match a.get("uid") {
        Some(Json::String(s)) => s.clone(),
        _ => Wtf8::from("1"),
    }
}

/// textAnimatorOwnSettings: an animator's settings without the stack's own.
pub fn text_animator_own_settings(a: &Object) -> Object {
    let mut o = a.clone();
    for meta in ["enabled", "stack", "stackOrder", "uid"] {
        o.remove(meta);
    }
    o
}

/// textAnimatorOrder: every animator by uid, top first.
pub fn text_animator_order(a: &Object) -> Vec<Wtf8> {
    let mut order: Vec<Wtf8> = Vec::new();
    for v in a.get("stackOrder").and_then(Json::as_array).unwrap_or(&[]) {
        let uid = v.to_text();
        if !uid.is_empty() && !order.contains(&uid) {
            order.push(uid);
        }
    }
    let here = text_animator_uid(a);
    if !order.contains(&here) {
        order.insert(0, here);
    }
    order
}

fn order_json(order: &[Wtf8]) -> Json {
    Json::Array(order.iter().map(|u| Json::String(u.clone())).collect())
}

fn stack_of(a: &Object) -> Vec<Json> {
    a.get("stack").and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default()
}

fn uid_of(v: &Json) -> Wtf8 {
    v.as_object().map(|o| o.text("uid")).unwrap_or_default()
}

fn anim_curve(uid: &Wtf8, name: &str) -> Wtf8 {
    crate::project::text_animation_curve(uid, name)
}

/// textAnimators: every animator (that is on, or `all`), top first: its uid
/// and its settings.
pub fn text_animator_list(l: &Layer, all: bool) -> Vec<(Wtf8, Object)> {
    let a = &l.character_animation;
    let here = text_animator_uid(a);
    let mut waiting: HashMap<Wtf8, Object> = HashMap::new();
    for v in stack_of(a) {
        let o = v.as_object().cloned().unwrap_or_default();
        waiting.insert(o.text("uid"), o);
    }
    let mut list = Vec::new();
    for uid in text_animator_order(a) {
        let settings = if uid == here {
            a.clone()
        } else {
            let Some(o) = waiting.get(&uid) else { continue };
            if l.find_extra(&anim_curve(&uid, "In")).is_none() || l.find_extra(&anim_curve(&uid, "Out")).is_none() {
                continue;
            }
            o.clone()
        };
        if !all && settings.bool_or("off", false) {
            continue;
        }
        list.push((uid, settings));
    }
    list
}

/// easeTextAnimatorStraight: one animator's In and Out eased where they run
/// straight, wherever it is in the stack.
pub fn ease_text_animator_straight(l: &mut Layer, uid: &Wtf8) {
    if *uid == text_animator_uid(&l.character_animation) {
        crate::project::ease_straight_stretches(&mut l.p[slot::STRENGTH_IN]);
        crate::project::ease_straight_stretches(&mut l.p[slot::STRENGTH_OUT]);
        return;
    }
    for name in ["In", "Out"] {
        if let Some(at) = l.find_extra(&anim_curve(uid, name)) {
            if let Some(curve) = l.at_mut(at) {
                crate::project::ease_straight_stretches(curve);
            }
        }
    }
}

/// clearTextAnimatorCurves.
pub fn clear_text_animator_curves(l: &mut Layer) {
    for id in l.extra_curve_ids.clone() {
        if id.as_bytes().starts_with(b"TextAnim/") {
            l.remove_extra(&id);
        }
    }
}

fn set_extra_curve(l: &mut Layer, id: &Wtf8, curve: Property) {
    let at = l.add_extra(id, 0.0);
    if let Some(slot) = l.at_mut(at) {
        *slot = curve;
    }
}

/// selectTextAnimator: animator `uid` brought into the places the panel
/// edits; the one there waits in the stack.
pub fn select_text_animator(l: &mut Layer, uid: &Wtf8) {
    let a = l.character_animation.clone();
    let here = text_animator_uid(&a);
    if *uid == here {
        return;
    }
    let mut stack = stack_of(&a);
    let Some(found) = stack.iter().rposition(|v| uid_of(v) == *uid) else { return };
    let incoming = stack.remove(found).as_object().cloned().unwrap_or_default();
    let mut parked = text_animator_own_settings(&a);
    parked.insert("uid", Json::String(here.clone()));
    stack.push(Json::Object(parked));
    let mut incoming_in = Property::with_base(100.0);
    let mut incoming_out = Property::default();
    if let Some(at) = l.find_extra(&anim_curve(uid, "In")) {
        incoming_in = l.at(at).cloned().unwrap_or_default();
    }
    if let Some(at) = l.find_extra(&anim_curve(uid, "Out")) {
        incoming_out = l.at(at).cloned().unwrap_or_default();
    }
    l.remove_extra(&anim_curve(uid, "In"));
    l.remove_extra(&anim_curve(uid, "Out"));
    let (was_in, was_out) = (l.p[slot::STRENGTH_IN].clone(), l.p[slot::STRENGTH_OUT].clone());
    set_extra_curve(l, &anim_curve(&here, "In"), was_in);
    set_extra_curve(l, &anim_curve(&here, "Out"), was_out);
    l.p[slot::STRENGTH_IN] = incoming_in;
    l.p[slot::STRENGTH_OUT] = incoming_out;
    let mut next = text_animator_own_settings(&incoming);
    next.insert("uid", Json::String(uid.clone()));
    next.insert("stack", Json::Array(stack));
    next.insert("stackOrder", order_json(&text_animator_order(&a)));
    next.insert("enabled", Json::Bool(a.bool_or("enabled", true)));
    l.character_animation = next;
}

/// addTextAnimator: a new animator at the bottom of the stack, brought in to
/// be edited; it starts all the way in (In 100). Its uid.
pub fn add_text_animator(l: &mut Layer) -> Wtf8 {
    let mut a = l.character_animation.clone();
    let mut order = text_animator_order(&a);
    let next = order.iter().map(|u| u.to_str().trim().parse::<i32>().unwrap_or(0) + 1).fold(1, i32::max);
    let uid = Wtf8::from(next.to_string());
    let mut stack = stack_of(&a);
    let mut entry = Object::new();
    entry.insert("uid", Json::String(uid.clone()));
    stack.push(Json::Object(entry));
    order.push(uid.clone());
    a.insert("stack", Json::Array(stack));
    a.insert("stackOrder", order_json(&order));
    a.insert("enabled", Json::Bool(true));
    l.character_animation = a;
    l.add_extra(&anim_curve(&uid, "In"), 100.0);
    l.add_extra(&anim_curve(&uid, "Out"), 0.0);
    select_text_animator(l, &uid);
    uid
}

/// setTextAnimatorOrder: the stack in a new order (every uid of it, top
/// first). False when it is the same, or not the same animators.
pub fn set_text_animator_order(l: &mut Layer, order: &[Wtf8]) -> bool {
    let now = text_animator_order(&l.character_animation);
    let key = |u: &Wtf8| u.utf16();
    let (mut sorted, mut wanted) = (order.to_vec(), now.clone());
    sorted.sort_by_key(key);
    wanted.sort_by_key(key);
    if order == now.as_slice() || sorted != wanted {
        return false;
    }
    l.character_animation.insert("stackOrder", order_json(order));
    true
}

/// setTextAnimatorSetting: one animator's own setting, wherever it is in the
/// stack. None (undefined), null or an empty string removes it.
pub fn set_text_animator_setting(l: &mut Layer, uid: &Wtf8, key: &str, value: Option<Json>) {
    if key == "smooth" {
        if value.as_ref().is_some_and(|v| v.to_bool(false)) {
            ease_text_animator_straight(l, uid);
        }
        return;
    }
    let apply = |o: &mut Object| match &value {
        None | Some(Json::Null) => {
            o.remove(key);
        }
        Some(Json::String(s)) if s.is_empty() => {
            o.remove(key);
        }
        Some(v) => o.insert(key, v.clone()),
    };
    let mut a = l.character_animation.clone();
    if *uid == text_animator_uid(&a) {
        apply(&mut a);
    } else {
        let mut stack = stack_of(&a);
        for entry in stack.iter_mut() {
            if uid_of(entry) != *uid {
                continue;
            }
            let mut o = entry.as_object().cloned().unwrap_or_default();
            apply(&mut o);
            *entry = Json::Object(o);
        }
        a.insert("stack", Json::Array(stack));
    }
    l.character_animation = a;
}

/// setTextAnimatorOff: one animator switched off (or on again).
pub fn set_text_animator_off(l: &mut Layer, uid: &Wtf8, off: bool) {
    let switch = |o: &mut Object| {
        if off {
            o.insert("off", Json::Bool(true));
        } else {
            o.remove("off");
        }
    };
    let mut a = l.character_animation.clone();
    if *uid == text_animator_uid(&a) {
        switch(&mut a);
    } else {
        let mut stack = stack_of(&a);
        for entry in stack.iter_mut() {
            if uid_of(entry) != *uid {
                continue;
            }
            let mut o = entry.as_object().cloned().unwrap_or_default();
            switch(&mut o);
            *entry = Json::Object(o);
        }
        a.insert("stack", Json::Array(stack));
    }
    l.character_animation = a;
}

/// duplicateTextAnimator: a copy of the edited animator right below it,
/// brought in to be edited. Its uid.
pub fn duplicate_text_animator(l: &mut Layer) -> Wtf8 {
    let before = l.character_animation.clone();
    let source = text_animator_uid(&before);
    let mut ranges = Vec::new();
    for name in TEXT_RANGE_CURVES {
        if let Some(at) = l.find_extra(&anim_curve(&source, name)) {
            ranges.push((name, l.at(at).cloned().unwrap_or_default()));
        }
    }
    let settings = text_animator_own_settings(&before);
    let (was_in, was_out) = (l.p[slot::STRENGTH_IN].clone(), l.p[slot::STRENGTH_OUT].clone());
    let uid = add_text_animator(l);
    let mut a = l.character_animation.clone();
    for m in settings.members() {
        a.insert(&m.key.to_str(), m.value.clone());
    }
    let name = settings.text("name");
    if !name.is_empty() {
        a.insert("name", Json::String(Wtf8::from(format!("{name} copy"))));
    }
    let mut order = text_animator_order(&a);
    order.retain(|u| *u != uid);
    let at = order.iter().position(|u| *u == source).map_or(0, |i| i + 1);
    order.insert(at.min(order.len()), uid.clone());
    a.insert("stackOrder", order_json(&order));
    l.character_animation = a;
    l.p[slot::STRENGTH_IN] = was_in;
    l.p[slot::STRENGTH_OUT] = was_out;
    for (name, curve) in ranges {
        set_extra_curve(l, &anim_curve(&uid, name), curve);
    }
    uid
}

/// textAnimatorSummary: what an animation does, in a few words.
pub fn text_animator_summary(a: &Object) -> String {
    let n = |key: &str, fallback: f64| a.double_or(key, fallback);
    let mut parts: Vec<String> = Vec::new();
    let (x, y) = (n("x", 0.0), n("y", 80.0));
    if x != 0.0 || y != 0.0 {
        parts.push(format!("Move {},{}", qt_g(x), qt_g(y)));
    }
    if n("scale", 100.0) != 100.0 {
        parts.push(format!("Scale {}%", qt_g(n("scale", 100.0))));
    }
    if n("rotation", 0.0) != 0.0 {
        parts.push(format!("Turn {}\u{B0}", qt_g(n("rotation", 0.0))));
    }
    if n("opacity", 0.0) < 100.0 {
        parts.push(if a.bool_or("pop", false) { "Pop" } else { "Fade" }.into());
    }
    if a.bool_or("separateOut", false) {
        parts.push("Own Out".into());
    }
    for (key, word) in [("blur", "Blur")] {
        if n(key, 0.0) > 0.0 {
            parts.push(word.into());
        }
    }
    if n("tracking", 0.0) != 0.0 {
        parts.push("Tracking".into());
    }
    if n("skew", 0.0) != 0.0 {
        parts.push("Skew".into());
    }
    if n("colorAmount", 0.0) > 0.0 {
        parts.push("Color".into());
    }
    if n("wiggleSpeed", 0.0) > 0.0 {
        parts.push("Wiggle".into());
    }
    if a.bool_or("write", false) {
        parts.push("Write".into());
    }
    match json_int(a.get("basedOn"), 0) {
        1 => parts.insert(0, "Words".into()),
        2 => parts.insert(0, "Lines".into()),
        _ => {}
    }
    if n("rangeStart", 0.0) != 0.0 || n("rangeEnd", 100.0) != 100.0 || n("rangeOffset", 0.0) != 0.0 {
        parts.push("Range".into());
    }
    if parts.is_empty() {
        "No change".into()
    } else {
        parts.join(" \u{B7} ")
    }
}

/// moveTextAnimator: the edited animator up (by -1) or down (by 1).
pub fn move_text_animator(l: &mut Layer, by: i32) -> bool {
    let mut order = text_animator_order(&l.character_animation);
    let here = text_animator_uid(&l.character_animation);
    let Some(at) = order.iter().position(|u| *u == here) else { return false };
    let to = at as i64 + i64::from(by);
    if to < 0 || to >= order.len() as i64 {
        return false;
    }
    order.swap(at, to as usize);
    l.character_animation.insert("stackOrder", order_json(&order));
    true
}

/// removeTextAnimator: the edited animator gone; the next one below it (or
/// above, at the bottom) comes in. The last one goes back to a single fresh one.
pub fn remove_text_animator(l: &mut Layer) {
    let a = l.character_animation.clone();
    let mut order = text_animator_order(&a);
    let here = text_animator_uid(&a);
    if order.len() <= 1 {
        let mut fresh = Object::new();
        fresh.insert("enabled", Json::Bool(a.bool_or("enabled", false)));
        l.character_animation = fresh;
        l.p[slot::STRENGTH_IN] = Property::with_base(100.0);
        l.p[slot::STRENGTH_OUT] = Property::default();
        clear_text_animator_curves(l);
        return;
    }
    let at = order.iter().position(|u| *u == here).map_or(-1, |i| i as i64);
    let pick = if at + 1 < order.len() as i64 { at + 1 } else { at - 1 };
    let next = if pick >= 0 { order[pick as usize].clone() } else { Wtf8::new() };
    select_text_animator(l, &next);
    let mut now = l.character_animation.clone();
    let stack: Vec<Json> = stack_of(&now).into_iter().filter(|v| uid_of(v) != here).collect();
    order.retain(|u| *u != here);
    now.insert("stack", Json::Array(stack));
    now.insert("stackOrder", order_json(&order));
    l.character_animation = now;
    l.remove_extra(&anim_curve(&here, "In"));
    l.remove_extra(&anim_curve(&here, "Out"));
    for name in TEXT_RANGE_CURVES {
        l.remove_extra(&anim_curve(&here, name));
    }
}

// ---- Expression Controls (expression_controls.h) ----------------------------------------

/// A named value a layer carries for expressions.
#[derive(Clone, Debug, PartialEq)]
pub struct ExpressionControl {
    pub uid: Wtf8,
    pub name: Wtf8,
    /// slider, angle, checkbox, point, point3d, color, layer, menu.
    pub kind: Wtf8,
    /// A Layer control's layer, by id.
    pub layer: Wtf8,
    /// A Dropdown Menu's choices, the first numbered 1.
    pub items: Vec<Wtf8>,
}

pub const EXPRESSION_CONTROL_KINDS: [&str; 8] = ["slider", "angle", "checkbox", "point", "point3d", "color", "layer", "menu"];

pub fn expression_control_label(kind: &str) -> &'static str {
    match kind {
        "slider" => "Slider Control",
        "angle" => "Angle Control",
        "checkbox" => "Checkbox Control",
        "point" => "Point Control",
        "point3d" => "3D Point Control",
        "color" => "Color Control",
        "layer" => "Layer Control",
        "menu" => "Dropdown Menu Control",
        _ => "",
    }
}

pub fn expression_control_value_name(kind: &str) -> &'static str {
    match kind {
        "slider" => "Slider",
        "angle" => "Angle",
        "checkbox" => "Checkbox",
        "point" => "Point",
        "point3d" => "3D Point",
        "color" => "Color",
        "layer" => "Layer",
        "menu" => "Menu",
        _ => "",
    }
}

pub fn expression_control_parts(kind: &str) -> Vec<&'static str> {
    match kind {
        "point" => vec!["X", "Y"],
        "point3d" => vec!["X", "Y", "Z"],
        "color" => vec!["R", "G", "B", "A"],
        "layer" => vec![],
        other => vec![expression_control_value_name(other)],
    }
}

pub fn expression_control_curve(uid: &Wtf8, part: &str) -> Wtf8 {
    Wtf8::from(format!("Control/{uid}/{part}"))
}

pub fn expression_controls(l: &Layer) -> Vec<ExpressionControl> {
    let held = l.surface_effects.get("Expression Controls").and_then(Json::as_object);
    let list = held.and_then(|o| o.get("controls")).and_then(Json::as_array).unwrap_or(&[]);
    list.iter()
        .map(|v| {
            let o = v.as_object().cloned().unwrap_or_default();
            let items = o.get("items").and_then(Json::as_array).unwrap_or(&[]).iter().map(|v| if let Json::String(s) = v { s.clone() } else { Wtf8::new() }).collect();
            ExpressionControl { uid: o.text("uid"), name: o.text("name"), kind: o.text("kind"), layer: o.text("layer"), items }
        })
        .collect()
}

pub fn set_expression_controls(l: &mut Layer, controls: &[ExpressionControl]) {
    let list: Vec<Json> = controls
        .iter()
        .map(|c| {
            let mut o = Object::new();
            o.insert("uid", Json::String(c.uid.clone()));
            o.insert("name", Json::String(c.name.clone()));
            o.insert("kind", Json::String(c.kind.clone()));
            if !c.layer.is_empty() {
                o.insert("layer", Json::String(c.layer.clone()));
            }
            if !c.items.is_empty() {
                o.insert("items", Json::Array(c.items.iter().map(|s| Json::String(s.clone())).collect()));
            }
            Json::Object(o)
        })
        .collect();
    if list.is_empty() {
        l.surface_effects.remove("Expression Controls");
        return;
    }
    let mut held = l.surface_effects.get("Expression Controls").and_then(Json::as_object).cloned().unwrap_or_default();
    held.insert("controls", Json::Array(list));
    l.surface_effects.insert("Expression Controls", Json::Object(held));
}

fn same_name(a: &Wtf8, b: &str) -> bool {
    a.to_str().to_lowercase() == b.to_lowercase()
}

/// freeExpressionControlName: `wanted`, or it with a number.
pub fn free_expression_control_name(l: &Layer, wanted: &str) -> String {
    let controls = expression_controls(l);
    let taken = |name: &str| controls.iter().any(|c| same_name(&c.name, name));
    if !taken(wanted) {
        return wanted.to_string();
    }
    (2..).map(|n| format!("{wanted} {n}")).find(|name| !taken(name)).unwrap_or_default()
}

/// addExpressionControl: a new control at the end; its uid, empty for a kind
/// there is not.
pub fn add_expression_control(l: &mut Layer, kind: &str, name: &str) -> Wtf8 {
    if !EXPRESSION_CONTROL_KINDS.contains(&kind) {
        return Wtf8::new();
    }
    let uid = Wtf8::from(new_id().to_str()[..8].to_string());
    let wanted = if name.trim().is_empty() { expression_control_label(kind).to_string() } else { name.trim().to_string() };
    let items = if kind == "menu" { expression_menu_choices(&["Item 1", "Item 2", "Item 3"]) } else { Vec::new() };
    let control = ExpressionControl { uid: uid.clone(), name: Wtf8::from(free_expression_control_name(l, &wanted)), kind: kind.into(), layer: Wtf8::new(), items };
    for (i, part) in expression_control_parts(kind).iter().enumerate() {
        let initial = match kind {
            "color" if i == 0 || i == 3 => 1.0,
            // A Dropdown Menu's first choice is numbered 1.
            "menu" => 1.0,
            _ => 0.0,
        };
        l.add_extra(&expression_control_curve(&uid, part), initial);
    }
    let mut controls = expression_controls(l);
    controls.push(control);
    set_expression_controls(l, &controls);
    uid
}

pub fn rename_expression_control(l: &mut Layer, uid: &Wtf8, name: &str) -> bool {
    let mut controls = expression_controls(l);
    let free = free_expression_control_name(l, name.trim());
    for c in controls.iter_mut() {
        if c.uid == *uid {
            if name.trim().is_empty() || c.name == name.trim() {
                return false;
            }
            c.name = Wtf8::from(free);
            set_expression_controls(l, &controls);
            return true;
        }
    }
    false
}

pub fn remove_expression_control(l: &mut Layer, uid: &Wtf8) -> bool {
    let mut controls = expression_controls(l);
    let Some(i) = controls.iter().position(|c| c.uid == *uid) else { return false };
    for part in expression_control_parts(&controls[i].kind.to_str()) {
        l.remove_extra(&expression_control_curve(uid, part));
    }
    controls.remove(i);
    set_expression_controls(l, &controls);
    true
}

/// expressionMenuChoices: a Dropdown Menu's choices as they are kept, each
/// trimmed and the blank ones left out.
pub fn expression_menu_choices<S: AsRef<str>>(items: &[S]) -> Vec<Wtf8> {
    items.iter().map(|s| s.as_ref().trim()).filter(|s| !s.is_empty()).map(Wtf8::from).collect()
}

/// expressionMenuChoice: which of `count` choices a Dropdown Menu's value
/// picks, numbered from 1.
pub fn expression_menu_choice(value: f64, count: usize) -> usize {
    (value.round() as i64).clamp(1, count.max(1) as i64) as usize
}

/// setExpressionControlItems: a Dropdown Menu's choices made `items` (at least
/// one), its value and keys kept among them. False when nothing changed.
pub fn set_expression_control_items<S: AsRef<str>>(l: &mut Layer, uid: &Wtf8, items: &[S]) -> bool {
    let kept = expression_menu_choices(items);
    let mut controls = expression_controls(l);
    let Some(c) = controls.iter_mut().find(|c| c.uid == *uid && c.kind == "menu") else { return false };
    if kept.is_empty() || c.items == kept {
        return false;
    }
    let count = kept.len();
    c.items = kept;
    set_expression_controls(l, &controls);
    let among = |v: f64| expression_menu_choice(v, count) as f64;
    if let Some(p) = l.find_extra(&expression_control_curve(uid, "Menu")).and_then(|at| l.at_mut(at)) {
        p.base = among(p.base);
        if !p.keys.keys().is_empty() {
            p.keys.edit(|list| {
                for k in list.keys_mut() {
                    k.value = among(k.value);
                }
            });
        }
    }
    true
}

pub fn set_expression_control_layer(l: &mut Layer, uid: &Wtf8, layer: &Wtf8) -> bool {
    let mut controls = expression_controls(l);
    for c in controls.iter_mut() {
        if c.uid == *uid && c.kind == "layer" {
            c.layer = layer.clone();
            set_expression_controls(l, &controls);
            return true;
        }
    }
    false
}

// ---- Transforms after the first (engine.cpp) --------------------------------------------

const TRANSFORM_PARTS: [(&str, f64); 15] = [
    ("AnchorX", 0.0),
    ("AnchorY", 0.0),
    ("AnchorZ", 0.0),
    ("PositionX", 0.0),
    ("PositionY", 0.0),
    ("PositionZ", 0.0),
    ("ScaleX", 1.0),
    ("ScaleY", 1.0),
    ("ScaleZ", 1.0),
    ("OrientationX", 0.0),
    ("OrientationY", 0.0),
    ("OrientationZ", 0.0),
    ("Rotation", 0.0),
    ("RotationX", 0.0),
    ("RotationY", 0.0),
];

/// addAdditionalTransform: "Transform 2", 3 ... with curves of its own. Its id.
pub fn add_additional_transform(l: &mut Layer, name: &str) -> Wtf8 {
    let count = l.additional_transforms.len() + 2;
    let at = crate::project::AdditionalTransform {
        name: if name.is_empty() { Wtf8::from(format!("Transform {count}")) } else { Wtf8::from(name) },
        expanded: true,
        ..Default::default()
    };
    for (part, initial) in TRANSFORM_PARTS {
        l.add_extra(&crate::project::transform_curve(&at.id, part), initial);
    }
    let id = at.id.clone();
    l.additional_transforms.push(at);
    id
}

/// Reset Transform: an Additional Transform's keys gone, its values at rest.
pub fn reset_additional_transform(l: &mut Layer, id: &Wtf8) {
    for (part, rest) in TRANSFORM_PARTS {
        if let Some(p) = l.find_extra(&crate::project::transform_curve(id, part)).and_then(|at| l.at_mut(at)) {
            p.keys = Default::default();
            p.base = rest;
        }
    }
}

pub fn remove_additional_transform(l: &mut Layer, id: &Wtf8) {
    if let Some(i) = l.additional_transforms.iter().position(|t| t.id == *id) {
        for (part, _) in TRANSFORM_PARTS {
            l.remove_extra(&crate::project::transform_curve(id, part));
        }
        l.additional_transforms.remove(i);
    }
}

// ---- Pulse on Beats, Line Up in Time (engine.cpp) -----------------------------------------

/// PulseSettings.
#[derive(Clone, Debug)]
pub struct PulseSettings {
    /// 0 scale, 1 opacity, 2 position (y), 3 rotation.
    pub move_kind: i32,
    pub strength: f64,
    pub settle: i32,
    pub every: i32,
    pub hand_markers: bool,
}

impl Default for PulseSettings {
    fn default() -> PulseSettings {
        PulseSettings { move_kind: 0, strength: 0.15, settle: 6, every: 1, hand_markers: false }
    }
}

/// pulseOnMarkers: keys that jump on the markers and settle before the next.
/// How many keys were written.
pub fn pulse_on_markers(target: &mut Layer, markers: &[crate::project::Marker], settings: &PulseSettings) -> i32 {
    let mut hits: Vec<f64> = Vec::new();
    let mut counted = 0;
    for m in markers {
        if !m.beat && !settings.hand_markers {
            continue;
        }
        let this = counted;
        counted += 1;
        if this % settings.every.max(1) != 0 {
            continue;
        }
        let at = (m.frame - target.start).round();
        if at < 0.0 || at >= target.duration {
            continue;
        }
        if hits.last().is_none_or(|&last| at > last) {
            hits.push(at);
        }
    }
    if hits.is_empty() {
        return 0;
    }
    let moved: &[usize] = match settings.move_kind {
        0 => &[slot::SCALE_X, slot::SCALE_Y],
        1 => &[slot::OPACITY],
        2 => &[slot::POSITION_Y],
        _ => &[slot::ROTATION],
    };
    let strength = settings.strength;
    let settle = f64::from(settings.settle.max(1));
    let mut written = 0;
    for &s in moved {
        let original = target.p[s].clone();
        let hit = |t: f64, index: usize| -> f64 {
            let v = original.keyed_at(t);
            match settings.move_kind {
                0 => v * (1.0 + strength),
                1 => v,
                2 => v - strength,
                _ => v + if index % 2 == 1 { -strength } else { strength },
            }
        };
        let rest = |t: f64| -> f64 {
            let v = original.keyed_at(t);
            if settings.move_kind == 1 {
                (v * (1.0 - strength)).clamp(0.0, 1.0)
            } else {
                v
            }
        };
        prop_clear(&mut target.p[s]);
        let duration = target.duration;
        let prop = &mut target.p[s];
        let mut key = |t: f64, v: f64, kind: u32| {
            prop.keys.edit(|list| {
                keys::set(list, t, v);
                for k in list.keys_mut() {
                    if (k.frame - t).abs() < 1e-9 {
                        k.ease = keys::Ease { kind, name: 0 };
                        k.custom = false;
                    }
                }
            });
            written += 1;
        };
        if hits[0] >= 1.0 {
            key(0.0, rest(0.0), keys::KIND_HOLD);
        }
        for (i, &at) in hits.iter().enumerate() {
            let next = hits.get(i + 1).copied().unwrap_or(duration);
            key(at, hit(at, i), keys::KIND_EASE_OUT);
            let settled = (at + settle).min(next - 1.0);
            if settled > at {
                key(settled, rest(settled), keys::KIND_HOLD);
            }
        }
        target.p[s].base = original.base;
    }
    written
}

fn prop_clear(p: &mut Property) {
    p.keys.edit(|list| list.clear());
}

/// LineUpSettings.
#[derive(Clone, Debug)]
pub struct LineUpSettings {
    pub from: f64,
    pub step: f64,
    pub on_markers: bool,
    /// Every so many markers: on each bar of a song whose beats are marked.
    pub every: i32,
    /// Each lasts until the next one starts: a slideshow cut to the beat.
    pub fill: bool,
}

impl Default for LineUpSettings {
    fn default() -> LineUpSettings {
        LineUpSettings { from: 0.0, step: 5.0, on_markers: false, every: 1, fill: false }
    }
}

/// lineUpInTime: the layers given start one after another, in that order.
/// How many moved.
pub fn line_up_in_time(layers: &mut [Arc<Layer>], order: &[usize], markers: &[crate::project::Marker], settings: &LineUpSettings) -> i32 {
    let mut stops: Vec<f64> = Vec::new();
    if settings.on_markers {
        stops.extend(markers.iter().filter(|m| m.frame >= settings.from - 1e-6).map(|m| m.frame));
    }
    stops.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if settings.every > 1 {
        stops = stops.into_iter().step_by(settings.every as usize).collect();
    }
    let mut at = settings.from;
    // Each one placed: where it starts, where one after it would, and whether
    // it was changed.
    let mut placed: Vec<(usize, f64, f64, bool)> = Vec::new();
    for (i, &index) in order.iter().enumerate() {
        if index >= layers.len() {
            continue;
        }
        if settings.on_markers && i < stops.len() {
            at = stops[i];
        } else if i > 0 {
            at += settings.step;
        }
        let shifted = (layers[index].start - at).abs() > 1e-9;
        if shifted {
            Arc::make_mut(&mut layers[index]).start = at;
        }
        let next = if settings.on_markers { stops.get(i + 1).copied().unwrap_or(-1.0) } else { at + settings.step };
        placed.push((index, at, next, shifted));
    }
    if settings.fill {
        for j in 0..placed.len() {
            let (index, start, next, _) = placed[j];
            // Until the next one starts; the last, until where a next one would.
            let end = placed.get(j + 1).map_or(next, |p| p.1);
            if end <= start + 1e-9 {
                continue;
            }
            let l = &layers[index];
            let footage = (l.kind == "video" || l.kind == "audio") && !l.time_remap;
            let length = if footage { l.duration.min(end - start) } else { end - start };
            if (length - l.duration).abs() > 1e-9 {
                Arc::make_mut(&mut layers[index]).duration = length;
                placed[j].3 = true;
            }
        }
    }
    placed.iter().filter(|p| p.3).count() as i32
}

// ---- Track points as the layer keeps them (tracker.cpp) ---------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackSample {
    /// A layer frame.
    pub frame: f64,
    /// Layer coordinates (the footage's pixels, from its middle).
    pub x: f64,
    pub y: f64,
    /// How well the patch matched, 0..1; 1 where placed by hand.
    pub confidence: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackPoint {
    pub name: Wtf8,
    pub feature: i32,
    pub search: i32,
    /// One per frame, sorted by frame.
    pub samples: Vec<TrackSample>,
}

impl Default for TrackPoint {
    fn default() -> TrackPoint {
        TrackPoint { name: Wtf8::from("Track Point"), feature: 40, search: 120, samples: Vec::new() }
    }
}

impl TrackPoint {
    /// Where it is at a layer frame: between samples in a straight line,
    /// held at the first or last outside what was tracked.
    pub fn at(&self, frame: f64) -> (f64, f64) {
        let (Some(first), Some(last)) = (self.samples.first(), self.samples.last()) else { return (0.0, 0.0) };
        if frame <= first.frame {
            return (first.x, first.y);
        }
        if frame >= last.frame {
            return (last.x, last.y);
        }
        let after = self.samples.partition_point(|s| s.frame < frame);
        let (b, a) = (&self.samples[after - 1], &self.samples[after]);
        let span = a.frame - b.frame;
        let t = if span > 0.0 { (frame - b.frame) / span } else { 0.0 };
        (b.x + (a.x - b.x) * t, b.y + (a.y - b.y) * t)
    }

    pub fn sample_at(&self, frame: f64) -> Option<&TrackSample> {
        let i = self.samples.partition_point(|s| s.frame < frame - 1e-6);
        self.samples.get(i).filter(|s| (s.frame - frame).abs() < 1e-6)
    }

    /// A sample put at its frame, replacing one already there.
    pub fn set(&mut self, sample: TrackSample) {
        let i = self.samples.partition_point(|s| s.frame < sample.frame - 1e-6);
        match self.samples.get_mut(i) {
            Some(s) if (s.frame - sample.frame).abs() < 1e-6 => *s = sample,
            _ => self.samples.insert(i, sample),
        }
    }
}

/// layerTracks.
pub fn layer_tracks(l: &Layer) -> Vec<TrackPoint> {
    l.tracks
        .iter()
        .map(|value| {
            let o = value.as_object().cloned().unwrap_or_default();
            let name = match o.get("name") {
                Some(Json::String(s)) => s.clone(),
                _ => Wtf8::from("Track Point"),
            };
            let feature = json_int(o.get("feature"), 40).clamp(8, 400);
            let search = json_int(o.get("search"), 120).clamp(feature + 4, 1200);
            let mut samples: Vec<TrackSample> = o
                .get("samples")
                .and_then(Json::as_array)
                .unwrap_or(&[])
                .iter()
                .filter_map(|entry| {
                    let s = entry.as_array()?;
                    if s.len() < 3 {
                        return None;
                    }
                    Some(TrackSample {
                        frame: s[0].to_double(0.0),
                        x: s[1].to_double(0.0),
                        y: s[2].to_double(0.0),
                        confidence: if s.len() > 3 { s[3].to_double(1.0) } else { 1.0 },
                    })
                })
                .collect();
            samples.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
            TrackPoint { name, feature, search, samples }
        })
        .collect()
}

/// setLayerTracks.
pub fn set_layer_tracks(l: &mut Layer, points: &[TrackPoint]) {
    let thousandths = |v: f64| Json::Double((v * 1000.0).round() / 1000.0);
    l.tracks = points
        .iter()
        .map(|p| {
            let samples = p
                .samples
                .iter()
                .map(|s| Json::Array(vec![Json::Double(s.frame), thousandths(s.x), thousandths(s.y), thousandths(s.confidence)]))
                .collect();
            let mut o = Object::new();
            o.insert("name", Json::String(p.name.clone()));
            o.insert("feature", Json::Integer(i64::from(p.feature)));
            o.insert("search", Json::Integer(i64::from(p.search)));
            o.insert("samples", Json::Array(samples));
            Json::Object(o)
        })
        .collect();
}

// ---- Text Animation presets (main.cpp) --------------------------------------------------

/// A number as QJsonValue(double) is written: whole ones as integers.
fn number(v: f64) -> Json {
    match crate::json::number_as_integer(v) {
        Some(i) => Json::Integer(i),
        None => Json::Double(v),
    }
}

/// The ready-made Text Animations (builtInTextAnimationPresets): Blank, then
/// those listed under a heading of the menu ("group"). One with "in" keys of
/// its own -- [frame, In, ease] -- goes past its place and settles back; the
/// one "held" stays at its "inBase" and has no keys.
pub fn built_in_text_animation_presets() -> Vec<Object> {
    let words = |v: &str| Json::String(Wtf8::from(v));
    let yes = || Json::Bool(true);
    let n = number;
    let preset = |group: &str, name: &str, settings: Vec<(&str, Json)>| {
        let mut s = Object::new();
        for (k, v) in settings {
            s.insert(k, v);
        }
        let mut o = Object::new();
        o.insert("name", words(name));
        o.insert("settings", Json::Object(s));
        if !group.is_empty() {
            o.insert("group", words(group));
        }
        o
    };
    let keyed = |group: &str, name: &str, settings: Vec<(&str, Json)>, keys: &[(f64, f64, &str)]| {
        let mut o = preset(group, name, settings);
        let list = keys.iter().map(|&(frame, value, ease)| Json::Array(vec![n(frame), n(value), words(ease)])).collect();
        o.insert("in", Json::Array(list));
        o
    };
    let mut all = vec![preset("", "Blank", vec![])];

    // Letters arriving from somewhere, or appearing, one after another.
    let g = "Letters In";
    all.extend([
        preset(g, "Fade Up", vec![("x", n(0.0)), ("y", n(60.0)), ("opacity", n(0.0)), ("delay", n(2.0))]),
        preset(g, "Soft Rise", vec![("x", n(0.0)), ("y", n(24.0)), ("opacity", n(0.0)), ("blur", n(8.0)), ("delay", n(1.5))]),
        preset(g, "Slide In", vec![("x", n(-160.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(2.0))]),
        preset(g, "Blur Slide", vec![("x", n(90.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("blur", n(20.0)), ("skew", n(-15.0)), ("delay", n(1.5))]),
        preset(g, "Drop Down", vec![("x", n(0.0)), ("y", n(-140.0)), ("opacity", n(0.0)), ("delay", n(2.0)), ("order", n(6.0))]),
        keyed(g, "Bounce Up", vec![("x", n(0.0)), ("y", n(70.0)), ("opacity", n(0.0)), ("delay", n(2.0))], &[(0.0, 0.0, "easeOut"), (11.0, 110.0, "easeInOut"), (18.0, 100.0, "linear")]),
        preset(g, "Roll In", vec![("x", n(-120.0)), ("y", n(0.0)), ("rotation", n(-360.0)), ("opacity", n(0.0)), ("delay", n(1.5))]),
        preset(g, "Scatter In", vec![("mode", n(1.0)), ("x", n(140.0)), ("y", n(140.0)), ("rotation", n(120.0)), ("opacity", n(0.0)), ("blur", n(4.0)), ("delay", n(1.0))]),
        preset(g, "Zigzag In", vec![("mode", n(2.0)), ("x", n(0.0)), ("y", n(50.0)), ("opacity", n(0.0)), ("delay", n(1.5))]),
        preset(g, "Edges In", vec![("x", n(0.0)), ("y", n(30.0)), ("opacity", n(0.0)), ("delay", n(2.0)), ("order", n(5.0))]),
        preset(g, "Random Fade", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(1.5)), ("order", n(6.0))]),
        preset(g, "Typewriter", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(3.0)), ("pop", yes())]),
        preset(g, "Spread In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("tracking", n(40.0)), ("delay", n(0.0))]),
        preset(g, "Color Flash", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("colorAmount", n(100.0)), ("fillColor", words("#FF4FA3")), ("delay", n(2.0))]),
    ]);

    // Letters grown, shrunk or turned into place.
    let g = "Grow and Turn";
    all.extend([
        preset(g, "Pop", vec![("x", n(0.0)), ("y", n(0.0)), ("scale", n(0.0)), ("opacity", n(0.0)), ("delay", n(2.0)), ("pop", yes())]),
        keyed(g, "Elastic Pop", vec![("x", n(0.0)), ("y", n(0.0)), ("scale", n(0.0)), ("opacity", n(0.0)), ("delay", n(2.0))], &[(0.0, 0.0, "easeOut"), (9.0, 115.0, "easeInOut"), (14.0, 95.0, "easeInOut"), (19.0, 100.0, "linear")]),
        keyed(g, "Stamp", vec![("x", n(0.0)), ("y", n(0.0)), ("scale", n(250.0)), ("opacity", n(0.0)), ("delay", n(3.0)), ("pop", yes())], &[(0.0, 0.0, "easeIn"), (7.0, 104.0, "easeOut"), (11.0, 100.0, "linear")]),
        preset(g, "Zoom Down", vec![("x", n(0.0)), ("y", n(0.0)), ("scale", n(300.0)), ("opacity", n(0.0)), ("blur", n(6.0)), ("delay", n(2.0))]),
        preset(g, "Blur In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("blur", n(18.0)), ("scale", n(115.0)), ("delay", n(2.0))]),
        preset(g, "Center Out", vec![("x", n(0.0)), ("y", n(0.0)), ("scale", n(40.0)), ("opacity", n(0.0)), ("tracking", n(-30.0)), ("delay", n(2.0)), ("order", n(4.0))]),
        preset(g, "Spin In", vec![("x", n(0.0)), ("y", n(0.0)), ("rotation", n(-180.0)), ("scale", n(30.0)), ("opacity", n(0.0)), ("delay", n(3.0)), ("order", n(4.0))]),
        preset(g, "Flip In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("flipX", n(-90.0)), ("delay", n(2.0))]),
        preset(g, "Card Turn", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("flipY", n(90.0)), ("delay", n(3.0))]),
    ]);

    // Letters coming in through depth (Position Z, After Effects' per-letter
    // 3D; the Qt program has none).
    let g = "In Depth";
    all.extend([
        preset(g, "Depth Fly In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("positionZ", n(1200.0)), ("delay", n(2.0))]),
        preset(g, "Depth Rush In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("positionZ", n(-900.0)), ("blur", n(8.0)), ("delay", n(1.5))]),
        preset(g, "Depth Scatter In", vec![("mode", n(1.0)), ("x", n(160.0)), ("y", n(120.0)), ("rotation", n(90.0)), ("opacity", n(0.0)), ("positionZ", n(1500.0)), ("delay", n(1.0))]),
        preset(g, "Depth Flip In", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("flipX", n(-90.0)), ("positionZ", n(600.0)), ("delay", n(2.0))]),
    ]);

    // A word or a line at a time, for lyrics.
    let g = "Words and Lines";
    all.extend([
        preset(g, "Word Pop", vec![("basedOn", n(1.0)), ("x", n(0.0)), ("y", n(0.0)), ("scale", n(0.0)), ("opacity", n(0.0)), ("delay", n(5.0)), ("pop", yes())]),
        preset(g, "Word Drop", vec![("basedOn", n(1.0)), ("x", n(0.0)), ("y", n(-90.0)), ("opacity", n(0.0)), ("delay", n(6.0))]),
        keyed(g, "Word Bounce", vec![("basedOn", n(1.0)), ("x", n(0.0)), ("y", n(50.0)), ("opacity", n(0.0)), ("delay", n(5.0))], &[(0.0, 0.0, "easeOut"), (11.0, 110.0, "easeInOut"), (18.0, 100.0, "linear")]),
        preset(g, "Word Zoom", vec![("basedOn", n(1.0)), ("x", n(0.0)), ("y", n(0.0)), ("scale", n(260.0)), ("opacity", n(0.0)), ("blur", n(10.0)), ("delay", n(6.0))]),
        preset(g, "Word Random", vec![("basedOn", n(1.0)), ("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("blur", n(6.0)), ("delay", n(5.0)), ("order", n(6.0))]),
        preset(g, "Line Slide", vec![("basedOn", n(2.0)), ("x", n(-220.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("skew", n(-20.0)), ("delay", n(8.0))]),
        preset(g, "Line Rise", vec![("basedOn", n(2.0)), ("x", n(0.0)), ("y", n(60.0)), ("opacity", n(0.0)), ("blur", n(12.0)), ("delay", n(10.0))]),
    ]);

    // Each letter appears as another character and lands as itself.
    let g = "Decoding";
    all.extend([
        preset(g, "Decode", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(2.0)), ("pop", yes()), ("scramble", yes())]),
        preset(g, "Random Decode", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(1.5)), ("order", n(6.0)), ("pop", yes()), ("scramble", yes()), ("scrambleSet", n(5.0)), ("scrambleRate", n(24.0))]),
        preset(g, "Binary Decode", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(0.0)), ("delay", n(1.0)), ("pop", yes()), ("scramble", yes()), ("scrambleSet", n(4.0)), ("scrambleRate", n(20.0)), ("colorAmount", n(100.0)), ("fillColor", words("#3CFF8F"))]),
        preset(g, "Glitch In", vec![("mode", n(1.0)), ("x", n(30.0)), ("y", n(12.0)), ("opacity", n(0.0)), ("delay", n(1.0)), ("pop", yes()), ("scramble", yes()), ("scrambleRate", n(30.0)), ("colorAmount", n(100.0)), ("fillColor", words("#00E5FF"))]),
        keyed(g, "Counter Roll", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(100.0)), ("delay", n(2.0)), ("roll", yes()), ("rollSteps", n(12.0))], &[(0.0, 0.0, "easeOut"), (24.0, 100.0, "linear")]),
    ]);

    // No In keys: the letters stay in place and wander.
    let g = "Loops";
    all.extend([
        preset(g, "Wiggle Float", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(100.0)), ("wiggleSpeed", n(1.5)), ("wigglePosition", n(8.0)), ("wiggleRotation", n(4.0))]),
        preset(g, "Jitter", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(100.0)), ("wiggleSpeed", n(10.0)), ("wigglePosition", n(2.5)), ("wiggleRotation", n(3.0)), ("wigglePosterize", n(12.0))]),
        preset(g, "Flicker", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(100.0)), ("wiggleSpeed", n(8.0)), ("wiggleOpacity", n(90.0)), ("wigglePosterize", n(15.0))]),
        preset(g, "Breathing", vec![("x", n(0.0)), ("y", n(0.0)), ("opacity", n(100.0)), ("wiggleSpeed", n(1.0)), ("wiggleScale", n(8.0))]),
    ]);
    // Held out of place (In 0), as far as a wave running along the line says.
    let wave = words("selectorValue * (0.5 + 0.5 * Math.sin(time * 5 - textIndex * 0.7))");
    let mut held = preset(g, "Wave Through", vec![("x", n(0.0)), ("y", n(-18.0)), ("opacity", n(100.0)), ("rangeExpression", wave)]);
    held.insert("inBase", n(0.0));
    held.insert("held", yes());
    all.push(held);
    all
}

/// textAnimationAsPreset: the edited animation as a preset -- its settings,
/// and its In and Out keys counted from the first of them. A key with
/// handles drawn in the graph keeps them.
pub fn text_animation_as_preset(l: &Layer, name: &str) -> Object {
    let mut settings = text_animator_own_settings(&l.character_animation);
    settings.remove("off");
    settings.remove("name");
    let (inn, out) = (&l.p[slot::STRENGTH_IN], &l.p[slot::STRENGTH_OUT]);
    let first = inn.keys.keys().iter().chain(out.keys.keys()).map(|k| k.frame).fold(1e18, f64::min);
    let keys_of = |curve: &Property| {
        Json::Array(
            curve
                .keys
                .keys()
                .iter()
                .map(|k| {
                    let mut kept = vec![number(k.frame - first), number(k.value), Json::String(Wtf8::from(keys::ease_name(k.ease)))];
                    if k.custom {
                        kept.extend(k.curve.iter().map(|&c| number(c)));
                        kept.push(Json::Bool(k.absolute));
                    }
                    Json::Array(kept)
                })
                .collect(),
        )
    };
    let mut preset = Object::new();
    preset.insert("name", Json::String(Wtf8::from(name)));
    preset.insert("settings", Json::Object(settings));
    if first < 1e17 {
        preset.insert("in", keys_of(inn));
        preset.insert("out", keys_of(out));
    }
    preset.insert("inBase", number(inn.base));
    preset.insert("outBase", number(out.base));
    preset
}

/// textAnimationPresetKeys: a preset's In and Out, laid from frame `from`
/// (no further than `last`). A ready-made one comes in over twenty frames,
/// unless it only wiggles.
pub fn text_animation_preset_keys(preset: &Object, from: f64, last: f64) -> (Property, Property) {
    let mut inn = Property::default();
    let mut out = Property::default();
    inn.base = preset.double_or("inBase", 100.0);
    out.base = preset.double_or("outBase", 0.0);
    if preset.contains("in") || preset.contains("out") {
        let lay = |keys_kept: Option<&Json>, curve: &mut Property| {
            let kept = keys_kept.and_then(Json::as_array).unwrap_or(&[]);
            curve.keys.edit(|list| {
                for v in kept {
                    let key = v.as_array().unwrap_or(&[]);
                    let part = |i: usize| key.get(i).map_or(0.0, |j| j.to_double(0.0));
                    let at = last.min(from + part(0));
                    keys::set(list, at, part(1));
                    let ease = match key.get(2) {
                        Some(Json::String(name)) => name.to_str().into_owned(),
                        _ => "linear".to_string(),
                    };
                    for k in list.keys_mut().iter_mut().filter(|k| (k.frame - at).abs() < 1e-9) {
                        k.ease = keys::ease_by_name(&ease);
                        if key.len() >= 8 {
                            k.custom = true;
                            k.curve = [part(3), part(4), part(5), part(6)];
                            k.absolute = key[7].to_bool(false);
                        }
                    }
                }
            });
        };
        lay(preset.get("in"), &mut inn);
        lay(preset.get("out"), &mut out);
        return (inn, out);
    }
    let settings = preset.get("settings").and_then(Json::as_object).cloned().unwrap_or_default();
    // One held at its In (inBase) has no keys either.
    if settings.contains("wiggleSpeed") || preset.get("held").is_some_and(|v| v.to_bool(false)) || preset.text("name").to_str() == "Blank" {
        return (inn, out);
    }
    let end = last.min(from + 20.0);
    if end <= from {
        return (inn, out);
    }
    inn.keys.edit(|list| {
        keys::set(list, from, 0.0);
        keys::set(list, end, 100.0);
        list.keys_mut()[0].ease = keys::Ease { kind: keys::KIND_EASE_IN_OUT, name: 0 };
    });
    (inn, out)
}

/// A new animator from a preset (the presets menu's addFrom): at the bottom
/// of the stack, brought in to be edited, its keys from Main frame `at`.
pub fn add_text_animation_from_preset(l: &mut Layer, preset: &Object, at: f64) {
    add_text_animator(l);
    if let Some(settings) = preset.get("settings").and_then(Json::as_object) {
        for m in settings.members() {
            let key = m.key.to_str();
            if key != "uid" && key != "off" {
                l.character_animation.insert(&key, m.value.clone());
            }
        }
    }
    let name = preset.text("name");
    if name.to_str() != "Blank" {
        l.character_animation.insert("name", Json::String(name));
    }
    let last = (l.duration - 1.0).max(0.0);
    let local = (at.round() - l.start).clamp(0.0, last);
    let (inn, out) = text_animation_preset_keys(preset, local, last);
    l.p[slot::STRENGTH_IN] = inn;
    l.p[slot::STRENGTH_OUT] = out;
    // A preset of the person's own, saved with Smooth Strength.
    l.settle_smooth_strength();
    l.applied_effects.insert("Text-Animation", Json::Bool(true));
    l.hidden_effects.remove("Text-Animation");
}

// ---- Picked keyframes (the timeline's reverseKeys, stretchSelectedKeys;
// nudgeSelectedKeys, copySelectedKeys, pasteSelection) ------------------------------------

/// A picked key: its layer, its property, its place among the property's keys.
pub type Pick = (usize, usize, usize);

fn picked_key<'a>(scene: &'a Scene, &(li, p, k): &Pick) -> Option<&'a keys::Key> {
    scene.layers.get(li)?.at(p)?.keys.keys().get(k)
}

/// The keys standing at these frames, picked again wherever they are now.
fn repick(scene: &Scene, at: &[(usize, usize, f64)]) -> BTreeSet<Pick> {
    let mut out = BTreeSet::new();
    for &(li, p, frame) in at {
        if let Some(curve) = scene.layers.get(li).and_then(|l| l.at(p)) {
            for (k, key) in curve.keys.keys().iter().enumerate() {
                if (key.frame - frame).abs() < 1e-6 {
                    out.insert((li, p, k));
                }
            }
        }
    }
    out
}

/// The picks of each curve: (layer, property) and its keys' places.
fn by_curve(picks: &BTreeSet<Pick>) -> BTreeMap<(usize, usize), Vec<usize>> {
    let mut out: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for &(li, p, k) in picks {
        out.entry((li, p)).or_default().push(k);
    }
    out
}

/// One curve's keys changed, then put in time order again.
fn edit_curve(scene: &mut Scene, li: usize, p: usize, f: impl FnOnce(&mut keys::List)) {
    let Some(l) = scene.layers.get_mut(li) else { return };
    let Some(curve) = Arc::make_mut(l).at_mut(p) else { return };
    curve.keys.edit(|list| {
        f(list);
        keys::msvc_sort(list.keys_mut(), &|a: &keys::Key, b: &keys::Key| a.frame < b.frame);
    });
}

/// nudgeSelectedKeys: the picked keys `frames` later (earlier, below 0) --
/// not onto a key that stays where it is. The keys picked as they stand then.
pub fn nudge_keys(scene: &mut Scene, picks: &BTreeSet<Pick>, frames: f64) -> Result<BTreeSet<Pick>, &'static str> {
    let picks: BTreeSet<Pick> = picks.iter().copied().filter(|p| picked_key(scene, p).is_some()).collect();
    if picks.is_empty() {
        return Err("Pick keyframes in the timeline first.");
    }
    for pick @ &(li, p, _) in &picks {
        let target = picked_key(scene, pick).map_or(0.0, |k| k.frame) + frames;
        let list = scene.layers[li].at(p).map(|c| c.keys.keys()).unwrap_or(&[]);
        if list.iter().enumerate().any(|(j, other)| !picks.contains(&(li, p, j)) && (other.frame - target).abs() < 1e-6) {
            return Err("Another keyframe is in the way.");
        }
    }
    let mut moved = Vec::new();
    for ((li, p), ks) in by_curve(&picks) {
        edit_curve(scene, li, p, |list| {
            for &k in &ks {
                let key = &mut list.keys_mut()[k];
                key.frame += frames;
                moved.push((li, p, key.frame));
            }
        });
    }
    Ok(repick(scene, &moved))
}

/// The earliest and latest picked key, in the Main's frames.
fn picked_span(scene: &Scene, picks: &BTreeSet<Pick>) -> Option<(f64, f64)> {
    let mut span: Option<(f64, f64)> = None;
    for pick in picks {
        if let Some(k) = picked_key(scene, pick) {
            let at = k.frame + scene.layers[pick.0].start;
            span = Some(span.map_or((at, at), |(a, b)| (a.min(at), b.max(at))));
        }
    }
    span
}

/// stretchSelectedKeys: the picked keys `factor` times as far from the first
/// of them, on whole frames, in their order. None when fewer than two are
/// picked, or one would land on a key not picked.
pub fn stretch_keys(scene: &mut Scene, picks: &BTreeSet<Pick>, factor: f64) -> Option<(usize, BTreeSet<Pick>)> {
    let picks: BTreeSet<Pick> = picks.iter().copied().filter(|p| picked_key(scene, p).is_some()).collect();
    if picks.len() < 2 || factor <= 0.0001 {
        return None;
    }
    let (first, last) = picked_span(scene, &picks)?;
    if last <= first {
        return None;
    }
    for pick @ &(li, p, _) in &picks {
        let l = &scene.layers[li];
        let target = (first + (picked_key(scene, pick)?.frame + l.start - first) * factor).round() - l.start;
        let list = l.at(p)?.keys.keys();
        if list.iter().enumerate().any(|(j, other)| !picks.contains(&(li, p, j)) && other.frame == target) {
            return None;
        }
    }
    let mut kept = Vec::new();
    for ((li, p), mut ks) in by_curve(&picks) {
        let start = scene.layers[li].start;
        let frames: Vec<f64> = scene.layers[li].at(p).map(|c| c.keys.keys().iter().map(|k| k.frame).collect()).unwrap_or_default();
        ks.sort_by(|&a, &b| frames[a].total_cmp(&frames[b]));
        let mut targets: Vec<f64> = ks.iter().map(|&k| (first + (frames[k] + start - first) * factor).round()).collect();
        for i in 1..targets.len() {
            if targets[i] <= targets[i - 1] {
                targets[i] = targets[i - 1] + 1.0;
            }
        }
        edit_curve(scene, li, p, |list| {
            for (i, &k) in ks.iter().enumerate() {
                list.keys_mut()[k].frame = targets[i] - start;
                kept.push((li, p, targets[i] - start));
            }
        });
    }
    Some((kept.len(), repick(scene, &kept)))
}

/// Timeline::reverseKeys: each curve's picked keys turned round in time
/// between the first and last picked; picks of one key on each curve are
/// mirrored about the middle of them all. How many curves (or keys) it
/// turned, and the keys picked after.
pub fn reverse_keys(scene: &mut Scene, picks: &BTreeSet<Pick>) -> Option<(usize, BTreeSet<Pick>)> {
    let picks: BTreeSet<Pick> = picks.iter().copied().filter(|p| picked_key(scene, p).is_some()).collect();
    if picks.len() < 2 {
        return None;
    }
    let spans: BTreeMap<(usize, usize), (usize, usize)> =
        by_curve(&picks).into_iter().map(|(at, ks)| (at, (*ks.iter().min().unwrap_or(&0), *ks.iter().max().unwrap_or(&0)))).collect();
    if !spans.values().any(|&(a, b)| b > a) {
        let (first, last) = picked_span(scene, &picks)?;
        if last - first <= 1e-6 {
            return None;
        }
        let mut moved = Vec::new();
        for ((li, p), ks) in by_curve(&picks) {
            let start = scene.layers[li].start;
            edit_curve(scene, li, p, |list| {
                for &k in &ks {
                    let key = &mut list.keys_mut()[k];
                    key.frame = first + last - (key.frame + start) - start;
                    moved.push((li, p, key.frame));
                }
            });
        }
        return Some((picks.len(), repick(scene, &moved)));
    }
    let mut turned = 0;
    let mut after = BTreeSet::new();
    for (&(li, p), &(a, b)) in &spans {
        let mut done = false;
        if b > a {
            if let Some(curve) = Arc::make_mut(&mut scene.layers[li]).at_mut(p) {
                done = curve.keys.edit(|list| keys::reverse(list, a as i32, b as i32));
            }
        }
        turned += usize::from(done);
        for &(pl, pp, k) in picks.iter().filter(|&&(pl, pp, _)| pl == li && pp == p) {
            after.insert((pl, pp, if done { a + b - k } else { k }));
        }
    }
    Some((turned, after))
}

// ---- Keyframe Assistant: the Wiggler and the Smoother (wiggleKeys, smoothKeys) ----

/// pickedSpans: each picked curve's first and last picked key's frame.
fn picked_spans(scene: &Scene, picks: &BTreeSet<Pick>) -> BTreeMap<(usize, usize), (f64, f64)> {
    let mut spans: BTreeMap<(usize, usize), (f64, f64)> = BTreeMap::new();
    for pick @ &(li, p, _) in picks {
        let Some(k) = picked_key(scene, pick) else { continue };
        let f = k.frame;
        spans.entry((li, p)).and_modify(|s| *s = (s.0.min(f), s.1.max(f))).or_insert((f, f));
    }
    spans
}

/// lockedScaleAxes (the layer's own scale): the axes keyed as one with
/// `p` while its scale is locked, `p` among them; none otherwise.
fn locked_scale_axes(l: &Layer, p: usize) -> Vec<usize> {
    if l.separate_scale || !l.lock_scale {
        return Vec::new();
    }
    let axes = if l.three_d { vec![slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z] } else { vec![slot::SCALE_X, slot::SCALE_Y] };
    if axes.contains(&p) {
        axes
    } else {
        Vec::new()
    }
}

/// lockedScaleRatio: how many times `dst` is `src` while a scale lock holds
/// them -- the layer's Y to X as it was locked, else as two keys at one frame
/// have it, else as their values stand, else as one: never nought.
pub fn locked_scale_ratio(l: &Layer, src: usize, dst: usize) -> f64 {
    if src == dst {
        return 1.0;
    }
    if matches!((src, dst), (slot::SCALE_X, slot::SCALE_Y) | (slot::SCALE_Y, slot::SCALE_X)) && l.scale_ratio.is_finite() && l.scale_ratio.abs() > 1e-9 {
        return if src == slot::SCALE_X { l.scale_ratio } else { 1.0 / l.scale_ratio };
    }
    let (Some(a), Some(b)) = (l.at(src), l.at(dst)) else { return 1.0 };
    for sk in a.keys.keys().iter().filter(|k| k.value.abs() > 1e-9) {
        if let Some(dk) = b.keys.keys().iter().find(|d| (d.frame - sk.frame).abs() < 1e-6 && d.value.abs() > 1e-9) {
            return dk.value / sk.value;
        }
    }
    if a.base.abs() > 1e-9 && b.base.abs() > 1e-9 {
        b.base / a.base
    } else {
        1.0
    }
}

/// Where a scale lock keeps the proportions it last saw (After Effects'
/// Lock Dimensions remembers them): each axis's to the first of its group,
/// by the axis's name, among the layer's own settings -- the layer's Y in
/// its Scale Ratio, as the Qt program keeps it.
const LOCKED_RATIOS: &str = "lockedRatios";

fn axis_name(l: &Layer, q: usize) -> Option<String> {
    if q < PROPERTY_COUNT {
        crate::project::PROPERTY_KEYS.get(q).map(|k| k.to_string())
    } else {
        l.extra_curve_ids.get(q - PROPERTY_COUNT).map(Wtf8::to_string)
    }
}

/// A proportion kept by name (`axis_name`, or one of the panels' own).
pub fn remembered_ratio(l: &Layer, name: &str) -> Option<f64> {
    let v = l.extra.get(LOCKED_RATIOS).and_then(Json::as_object)?.get(name)?.to_double(f64::NAN);
    (v.is_finite() && v.abs() > 1e-9).then_some(v)
}

/// A proportion kept by name, where it is one: never nought.
pub fn remember_ratio(l: &mut Layer, name: &str, ratio: f64) {
    if !(ratio.is_finite() && ratio.abs() > 1e-9) {
        return;
    }
    let mut kept = l.extra.get(LOCKED_RATIOS).and_then(Json::as_object).cloned().unwrap_or_default();
    kept.insert(name, Json::Double(ratio));
    l.extra.insert(LOCKED_RATIOS, Json::Object(kept));
}

/// What axis `q` of a locked group is to its first, as last seen.
fn kept_proportion(l: &Layer, first: usize, q: usize) -> f64 {
    if q == first {
        return 1.0;
    }
    if first == slot::SCALE_X && q == slot::SCALE_Y && l.scale_ratio.is_finite() && l.scale_ratio.abs() > 1e-9 {
        return l.scale_ratio;
    }
    axis_name(l, q).and_then(|name| remembered_ratio(l, &name)).unwrap_or_else(|| locked_scale_ratio(l, first, q))
}

/// A value set on axis `p` of a scale its lock holds (`axes`, the first
/// first), at layer frame `t`: what every axis becomes -- the others in the
/// proportion they stand in, as the Qt program keeps them; and where `p` or
/// one of them stands at nought, which has no proportion, in the one last
/// seen, so a scale taken through nought to its mirror image and back brings
/// the others with it (the Qt program let them stay at nought). The
/// proportions seen are kept with the layer.
pub fn locked_scale_step(l: &mut Layer, axes: &[usize], p: usize, value: f64, t: f64) -> Vec<(usize, f64)> {
    let Some(&first) = axes.first() else { return vec![(p, value)] };
    let at = |l: &Layer, q: usize| l.at(q).map_or(0.0, |c| c.keyed_at(t));
    // The proportions as they stand, where they are ones.
    let x = at(l, first);
    for &q in &axes[1..] {
        let v = at(l, q);
        if x.abs() > 1e-9 && v.abs() > 1e-9 {
            if first == slot::SCALE_X && q == slot::SCALE_Y {
                l.scale_ratio = v / x;
            } else if let Some(name) = axis_name(l, q) {
                remember_ratio(l, &name, v / x);
            }
        }
    }
    let previous = at(l, p);
    let own = kept_proportion(l, first, p);
    axes.iter()
        .map(|&q| {
            if q == p {
                return (q, value);
            }
            let now = at(l, q);
            let next = if previous.abs() > 1e-9 && now.abs() > 1e-9 {
                now * (value / previous)
            } else if own.abs() > 1e-9 {
                value * kept_proportion(l, first, q) / own
            } else {
                value
            };
            (q, if next.is_finite() { next } else { value })
        })
        .collect()
}

/// syncLockedScaleFrom: the other axes of a locked scale keyed as `src`
/// is, each in its proportion to it.
fn sync_locked_scale(l: &mut Layer, src: usize) {
    let axes = locked_scale_axes(l, src);
    if axes.len() <= 1 || l.p[src].keys.keys().is_empty() {
        return;
    }
    let keyed: Vec<keys::Key> = l.p[src].keys.keys().to_vec();
    for dst in axes.into_iter().filter(|&d| d != src) {
        let ratio = locked_scale_ratio(l, src, dst);
        l.p[dst].keys.edit(|list| {
            list.clear();
            for mut k in keyed.iter().copied() {
                k.value *= ratio;
                if k.custom && k.absolute {
                    k.curve[1] *= ratio;
                    k.curve[3] *= ratio;
                }
                list.push(k);
            }
        });
    }
}

/// A run of numbers from a seed (xorshift64*), each in [0, 1).
struct Wobble(u64);

impl Wobble {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// wiggleKeys (Animation > Keyframe Assistant > Wiggler): between the first
/// and last picked key of each curve, `frequency` keys a second, each a
/// random step of up to `magnitude` off the curve as it was -- a shake that
/// stays editable as keys, eased smoothly or straight. How many keys went in.
pub fn wiggle_keys(scene: &mut Scene, picks: &BTreeSet<Pick>, frequency: f64, magnitude: f64, smooth: bool, seed: u64) -> Result<usize, &'static str> {
    if picks.is_empty() || !(frequency > 0.0) {
        return Err("Pick two keyframes of a property (or more) for the Wiggler to fill.");
    }
    let spans: Vec<((usize, usize), (f64, f64))> = picked_spans(scene, picks).into_iter().filter(|(_, (a, b))| b - a >= 2.0).collect();
    if spans.is_empty() {
        return Err("Pick two keyframes of a property, at least two frames apart.");
    }
    let mut random = Wobble(seed | 1);
    let step = (f64::from(scene.fps.max(1)) / frequency).max(1.0);
    let ease = keys::ease_by_name(if smooth { "easeInOut" } else { "linear" });
    let mut added = 0;
    // Read off the curves before any key goes in, so each lands on them as they were.
    let mut all = Vec::new();
    for ((li, p), (first, last)) in spans {
        let Some(l) = scene.layers.get(li).filter(|l| l.at(p).is_some()) else { continue };
        let mut marks = Vec::new();
        let mut f = first + step;
        while f < last - 0.5 {
            let frame = f.round();
            if frame > first && frame < last {
                marks.push((frame, orientation::written(l, p, frame, l.keyed_at(p, frame) + (random.next() * 2.0 - 1.0) * magnitude)));
            }
            f += step;
        }
        all.push((li, p, marks));
    }
    for (li, p, marks) in all {
        let l = Arc::make_mut(&mut scene.layers[li]);
        if let Some(curve) = l.at_mut(p) {
            curve.keys.edit(|list| {
                for &(frame, value) in &marks {
                    keys::set(list, frame, value);
                    for k in list.keys_mut().iter_mut().filter(|k| (k.frame - frame).abs() < 1e-3) {
                        k.ease = ease;
                        k.custom = false;
                    }
                }
            });
            added += marks.len();
        }
        if p < PROPERTY_COUNT && locked_scale_axes(l, p).len() > 1 {
            sync_locked_scale(l, p);
        }
    }
    Ok(added)
}

/// smoothKeys (Animation > Keyframe Assistant > Smoother): the keys between
/// the first and last picked key of each curve thinned out wherever the
/// curve stays within `tolerance` of where it was -- after the Wiggler, a
/// track, or keys set by hand on every frame. How many keys went.
pub fn smooth_keys(scene: &mut Scene, picks: &BTreeSet<Pick>, tolerance: f64) -> usize {
    let mut removed = 0;
    let mut done = BTreeSet::new();
    for ((li, p), (first, last)) in picked_spans(scene, picks) {
        // The curves that keep their keys together: an Orientation's angles, else it alone.
        let turned = orientation::curves(&scene.layers[li], p);
        let group = turned.map_or_else(|| vec![p], |(curves, _)| curves.into_iter().flatten().collect::<Vec<_>>());
        if scene.layers[li].at(p).is_none() || !done.insert((li, group[0])) {
            continue;
        }
        let l = Arc::make_mut(&mut scene.layers[li]);
        let frames: Vec<f64> = (0..).map(|i| first + f64::from(i)).take_while(|f| *f <= last + 1e-9).collect();
        let was: Vec<Vec<f64>> = group.iter().map(|&q| frames.iter().map(|&f| l.keyed_at(q, f)).collect()).collect();
        let off = |was: f64, now: f64| if turned.is_some() { orientation::shortest(was, now) } else { now - was };
        let worst = |l: &Layer| group.iter().zip(&was).flat_map(|(&q, was)| frames.iter().zip(was).map(move |(&f, &w)| off(w, l.keyed_at(q, f)).abs())).fold(0.0, f64::max);
        let count = |l: &Layer| l.at(p).map_or(0, |c| c.keys.len());
        let mut any = true;
        while any {
            any = false;
            let mut i = 1;
            while i + 1 < count(l) {
                let Some(at) = l.at(p).map(|c| c.keys.keys()[i].frame) else { break };
                if at <= first + 1e-6 || at >= last - 1e-6 {
                    i += 1;
                    continue;
                }
                let kept: Vec<_> = group.iter().map(|&q| l.at(q).map(|c| c.keys.clone()).unwrap_or_default()).collect();
                for &q in &group {
                    let Some(curve) = l.at_mut(q) else { continue };
                    if let Some(k) = if q == p { Some(i) } else { curve.keys.keys().iter().position(|k| (k.frame - at).abs() < 1e-3) } {
                        curve.keys.edit(|list| list.erase(k, k + 1));
                    }
                }
                if worst(l) <= tolerance {
                    removed += group.len();
                    any = true;
                } else {
                    for (&q, keys) in group.iter().zip(kept) {
                        if let Some(curve) = l.at_mut(q) {
                            curve.keys = keys;
                        }
                    }
                    i += 1;
                }
            }
        }
    }
    removed
}

/// A key copied: how long after the first copied it was, the key, its
/// property, and which of the copied layers it was on (by rank).
#[derive(Clone, Debug)]
pub struct CopiedKey {
    pub offset: f64,
    pub key: keys::Key,
    pub property: usize,
    pub layer: usize,
    /// The outline a Path or Mask Path key stands for: its value only points
    /// at it.
    pub outline: Vec<Json>,
    /// Was it a shape's Path key?
    pub path: bool,
}

/// Keys copied (keyframeClipboard).
#[derive(Clone, Debug, Default)]
pub struct KeyClipboard {
    pub keys: Vec<CopiedKey>,
    /// Where the first of them was, in the Main's frames.
    pub first: f64,
    /// The properties they came from.
    pub properties: Vec<usize>,
}

/// copySelectedKeys: `outline` gives what a key of a Path or Mask Path curve
/// stands for (layer, curve, its layer frame), empty for any other.
pub fn copy_keys(scene: &Scene, picks: &BTreeSet<Pick>, outline: &dyn Fn(usize, usize, f64) -> Vec<Json>) -> Option<KeyClipboard> {
    let (first, _) = picked_span(scene, picks)?;
    let mut ranks: BTreeMap<usize, usize> = BTreeMap::new();
    let mut properties: Vec<usize> = Vec::new();
    for &(li, p, _) in picks {
        let next = ranks.len();
        ranks.entry(li).or_insert(next);
        if !properties.contains(&p) {
            properties.push(p);
        }
    }
    properties.sort_unstable();
    let keys = picks
        .iter()
        .filter_map(|pick| {
            let k = picked_key(scene, pick)?;
            let path = curve_name(&scene.layers[pick.0], pick.1) == "Shape/path";
            Some(CopiedKey { offset: k.frame + scene.layers[pick.0].start - first, key: *k, property: pick.1, layer: ranks[&pick.0], outline: outline(pick.0, pick.1, k.frame), path })
        })
        .collect();
    Some(KeyClipboard { keys, first, properties })
}

/// removeLayerMask: the mask and its curves gone, the curves of the masks
/// after it renamed to their new places.
pub fn remove_layer_mask(l: &mut Layer, index: usize) {
    if index >= l.masks.len() {
        return;
    }
    l.masks.remove(index);
    let mut i = 0;
    while i < l.extra_curve_ids.len() {
        let id = l.extra_curve_ids[i].to_string();
        let mut parts = id.splitn(3, '/');
        if parts.next() == Some("Mask") {
            if let Some(m) = parts.next().and_then(|m| m.parse::<usize>().ok()) {
                if m == index && i < l.extra_curves.len() {
                    l.extra_curves.remove(i);
                    l.extra_curve_ids.remove(i);
                    continue;
                }
                if m > index {
                    l.extra_curve_ids[i] = Wtf8::from(format!("Mask/{}/{}", m - 1, parts.next().unwrap_or("")));
                }
            }
        }
        i += 1;
    }
}

/// copyMaskCurves: a mask's curves -- feather, opacity, expansion, offsets,
/// Mask Path keys -- given to another mask of the layer.
pub fn copy_mask_curves(l: &mut Layer, from: usize, to: usize) {
    let prefix = format!("Mask/{from}/");
    let held: Vec<(String, usize)> = l
        .extra_curve_ids
        .iter()
        .enumerate()
        .filter_map(|(n, id)| id.to_string().strip_prefix(&prefix).map(|rest| (rest.to_string(), PROPERTY_COUNT + n)))
        .collect();
    for (rest, curve) in held {
        let Some(kept) = l.at(curve).cloned() else { continue };
        let at = l.add_extra(&Wtf8::from(format!("Mask/{to}/{rest}")), 0.0);
        if let Some(p) = l.at_mut(at) {
            *p = kept;
        }
    }
}

/// The extra curve `index`'s id ("" for a fixed property).
fn curve_name(l: &Layer, index: usize) -> String {
    index.checked_sub(PROPERTY_COUNT).and_then(|at| l.extra_curve_ids.get(at)).map_or_else(String::new, |id| id.to_string())
}

/// `outline` added to what the Path or Mask Path curve `p` keys: its place
/// there; `None` for any other curve. A curve with no keys starts afresh.
fn keep_outline(l: &mut Layer, p: usize, outline: &[Json]) -> Option<usize> {
    let id = curve_name(l, p);
    let fresh = l.at(p)?.keys.is_empty();
    let points = Json::Array(outline.to_vec());
    let added = |held: Option<&Json>| {
        let mut list = if fresh { Vec::new() } else { held.and_then(Json::as_array).unwrap_or(&[]).to_vec() };
        list.push(points.clone());
        list
    };
    if id == "Shape/path" {
        let list = added(l.extra.get("pathOutlines"));
        let place = list.len() - 1;
        l.extra.insert("pathOutlines", Json::Array(list));
        l.shape_points = outline.to_vec();
        return Some(place);
    }
    let mask: usize = id.strip_prefix("Mask/")?.strip_suffix("/path")?.parse().ok()?;
    let mut object = l.masks.get(mask)?.as_object().cloned().unwrap_or_default();
    let list = added(object.get("shapes"));
    let place = list.len() - 1;
    object.insert("shapes", Json::Array(list));
    object.insert("points", points.clone());
    l.masks[mask] = Json::Object(object);
    Some(place)
}

/// pasteSelection's keys: each copied key onto the target layer of its rank
/// (the first, when fewer are targeted), on its own property (or
/// `only_property`), from Main frame `from` on -- over a key already at its
/// frame. How many, and the keys picked after.
pub fn paste_keys(scene: &mut Scene, clip: &KeyClipboard, targets: &[usize], from: f64, only_property: Option<usize>) -> (usize, BTreeSet<Pick>) {
    paste_keys_onto(scene, clip, targets, from, only_property, &|_| None)
}

/// paste_keys, an outline key going to the curve `outline_to` names for its
/// layer (the Mask Path of the mask picked there, or the shape's Path).
pub fn paste_keys_onto(scene: &mut Scene, clip: &KeyClipboard, targets: &[usize], from: f64, only_property: Option<usize>, outline_to: &dyn Fn(usize) -> Option<Wtf8>) -> (usize, BTreeSet<Pick>) {
    let mut put = Vec::new();
    for ck in &clip.keys {
        let Some(&li) = targets.get(ck.layer).or(targets.first()) else { continue };
        let mut p = only_property.unwrap_or(ck.property);
        // A Path key finds the Path of the shape it is pasted onto.
        if ck.path && only_property.is_none() && scene.layers.get(li).is_some_and(|l| l.kind == "shape") {
            p = Arc::make_mut(&mut scene.layers[li]).add_extra(&Wtf8::from("Shape/path".to_string()), 0.0);
        }
        if let Some(curve) = (!ck.outline.is_empty()).then(|| outline_to(li)).flatten().filter(|_| li < scene.layers.len()) {
            p = Arc::make_mut(&mut scene.layers[li]).add_extra(&curve, 0.0);
        }
        let Some(l) = scene.layers.get(li) else { continue };
        if l.at(p).is_none() {
            continue;
        }
        let at = (from + ck.offset).round() - l.start;
        let mut value = ck.key.value;
        if !ck.outline.is_empty() {
            // Its outline gets a place of its own among the layer's (or the
            // mask's); one put anywhere else is not a number to paste.
            let Some(place) = keep_outline(Arc::make_mut(&mut scene.layers[li]), p, &ck.outline) else { continue };
            value = place as f64;
        }
        edit_curve(scene, li, p, |list| {
            let mut key = ck.key;
            key.value = value;
            key.frame = at;
            match list.keys().iter().position(|k| k.frame == at) {
                Some(i) => list.keys_mut()[i] = key,
                None => list.push(key),
            }
        });
        put.push((li, p, at));
    }
    (put.len(), repick(scene, &put))
}

// ---- The Main's time (main.cpp's jumpToKeyframeOrMarker, jumpToMarker, removeMarkers,
// goToTime, playRangeToSelectedLayers, liftPlayRange, trimMainTo...) --------------------

/// Where J and K stop: the keys of these layers, their own markers where they
/// fall on their bars, and the Main's markers.
pub fn key_or_marker_frames(scene: &Scene, layers: &[usize]) -> Vec<f64> {
    let mut found: Vec<f64> = scene.markers.iter().map(|m| m.frame).collect();
    for &li in layers {
        if let Some(l) = scene.layers.get(li) {
            for p in 0..PROPERTY_COUNT + l.extra_curves.len() {
                if let Some(curve) = l.at(p) {
                    found.extend(curve.keys.keys().iter().map(|k| k.frame + l.start));
                }
            }
            for m in crate::project::layer_markers(l) {
                let at = crate::project::layer_marker_frame(l, &m, scene.fps);
                if at >= l.start - 1e-6 && at <= l.start + l.duration + 1e-6 {
                    found.push(at.round());
                }
            }
        }
    }
    found
}

/// jumpToKeyframeOrMarker: the next key (or, `direction` below 0, the one
/// before) of these layers, or marker, from the playhead.
pub fn next_key_or_marker(scene: &Scene, layers: &[usize], direction: i32) -> Option<f64> {
    let found = key_or_marker_frames(scene, layers);
    let now = scene.frame;
    if direction > 0 {
        found.into_iter().filter(|&f| f > now + 0.001).min_by(f64::total_cmp)
    } else {
        found.into_iter().filter(|&f| f < now - 0.001).max_by(f64::total_cmp)
    }
}

/// jumpToMarker: the next marker (or the one before) from the playhead.
pub fn next_marker(scene: &Scene, direction: i32) -> Option<f64> {
    let mut target = None;
    for m in &scene.markers {
        if direction > 0 && m.frame > scene.frame + 0.5 {
            return Some(m.frame);
        }
        if direction < 0 && m.frame < scene.frame - 0.5 {
            target = Some(m.frame);
        }
    }
    target
}

/// removeMarkers: the beat markers (or every marker) taken away; whether any were.
pub fn remove_markers(scene: &mut Scene, beats_only: bool) -> bool {
    let before = scene.markers.len();
    scene.markers.retain(|m| beats_only && !m.beat);
    scene.markers.len() != before
}

/// typedFrame: a frame typed -- a number, a timecode (h:m:s:f, m:s:f, s:f;
/// ";" and "." part it too) -- or either with + or - for a step from `current`.
pub fn typed_frame(typed: &str, fps: i32, current: f64) -> Option<f64> {
    let mut typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let mut sign = 0.0;
    if let Some(rest) = typed.strip_prefix('+') {
        sign = 1.0;
        typed = rest.trim();
    } else if let Some(rest) = typed.strip_prefix('-') {
        sign = -1.0;
        typed = rest.trim();
    }
    let parts: Vec<&str> = typed.split([':', ';', '.']).collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let fps = f64::from(fps.max(1));
    let scale = [1.0, fps, 60.0 * fps, 3600.0 * fps];
    let mut frames = 0.0;
    for (i, part) in parts.iter().rev().enumerate() {
        let value: i64 = part.trim().parse().ok()?;
        if value < 0 {
            return None;
        }
        frames += value as f64 * scale[i];
    }
    Some(if sign == 0.0 { frames } else { current + sign * frames })
}

/// playRangeToSelectedLayers: the Play Range over these layers.
pub fn play_range_to_layers(scene: &mut Scene, layers: &[usize]) -> Result<(i32, i32), &'static str> {
    let mut span: Option<(f64, f64)> = None;
    for l in layers.iter().filter_map(|&i| scene.layers.get(i)) {
        let (a, b) = (l.start, l.start + l.duration);
        span = Some(span.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
    }
    let Some((first, last)) = span else { return Err("Select the layers to play.") };
    let top = (scene.frames - 1).max(0);
    let start = (first.floor() as i32).clamp(0, top);
    let end = (last.ceil() as i32 - 1).clamp(0, top);
    if end <= start {
        return Err("The selected layers are not inside the Main.");
    }
    scene.play_start = start;
    scene.play_end = end;
    Ok((start, end))
}

/// Every layer's id that is a group inside `id`'s, however deep.
fn groups_within(scene: &Scene, id: &Wtf8) -> HashSet<Wtf8> {
    let mut inside: HashSet<Wtf8> = HashSet::new();
    inside.insert(id.clone());
    loop {
        let more: Vec<Wtf8> = scene.layers.iter().filter(|l| l.kind == "group" && inside.contains(&l.group_id) && !inside.contains(&l.id)).map(|l| l.id.clone()).collect();
        if more.is_empty() {
            return inside;
        }
        inside.extend(more);
    }
}

/// liftPlayRange: the Play Range cut out of these layers (every layer of the
/// Main being edited when none is given). Lift leaves the gap; Extract closes
/// it, what followed moving earlier. What it did, said; or why it did nothing.
pub fn lift_play_range(scene: &mut Scene, targets: &[usize], group: &Wtf8, extract: bool) -> Result<String, String> {
    if !scene.has_play_range() {
        return Err("Set a Play Range first: B at its start, N at its end.".into());
    }
    let a = f64::from(scene.play_first());
    let b = f64::from(scene.play_last()) + 1.0;
    let gap = b - a;
    let everything = targets.is_empty();
    let targets: Vec<usize> = if everything { (0..scene.layers.len()).filter(|&i| scene.layers[i].group_id == *group && !scene.layers[i].locked).collect() } else { targets.to_vec() };
    let touched: HashSet<Wtf8> = targets
        .iter()
        .filter_map(|&i| scene.layers.get(i))
        .filter(|l| (l.start < b && l.start + l.duration > a) || (extract && l.start >= b))
        .map(|l| l.id.clone())
        .collect();
    if touched.is_empty() {
        return Err("Nothing of the selected layers is in the Play Range.".into());
    }
    let fps = scene.fps;
    let mut doomed: HashSet<Wtf8> = HashSet::new();
    let mut earlier: Vec<Wtf8> = Vec::new();
    let mut order = targets.clone();
    order.sort_unstable_by(|x, y| y.cmp(x));
    for index in order {
        let Some(l) = scene.layers.get(index) else { continue };
        if !touched.contains(&l.id) {
            continue;
        }
        let (start, end, id) = (l.start, l.start + l.duration, l.id.clone());
        if start >= b {
            earlier.push(id);
        } else if start >= a && end <= b {
            doomed.insert(id);
        } else if start < a && end > b {
            let tail = split_layer(scene, index, b);
            if let Some(head) = scene.layers.iter_mut().find(|l| l.id == id) {
                let head = Arc::make_mut(head);
                head.duration = a - head.start;
            }
            if let (Some(tail), true) = (tail, extract) {
                earlier.push(scene.layers[tail].id.clone());
            }
        } else {
            let l = Arc::make_mut(&mut scene.layers[index]);
            if l.kind == "group" && l.source_duration_ms <= 0.0 {
                l.source_duration_ms = l.duration * 1000.0 / f64::from(fps.max(1));
                l.source_offset_ms = 0.0;
            }
            if start < a {
                l.duration = a - start;
            } else {
                drop_opening(l, b - start, fps);
                if extract {
                    earlier.push(id);
                }
            }
        }
    }
    if extract {
        for id in &earlier {
            let moving = groups_within(scene, id);
            for l in scene.layers.iter_mut() {
                if l.id == *id || moving.contains(&l.group_id) {
                    Arc::make_mut(l).start -= gap;
                }
            }
        }
    }
    if !doomed.is_empty() {
        loop {
            let more: Vec<Wtf8> = scene.layers.iter().filter(|l| doomed.contains(&l.group_id) && !doomed.contains(&l.id)).map(|l| l.id.clone()).collect();
            if more.is_empty() {
                break;
            }
            doomed.extend(more);
        }
        for i in 0..scene.layers.len() {
            if doomed.contains(&scene.layers[i].parent_id) {
                set_layer_parent(scene, i, None);
            }
            if doomed.contains(&scene.layers[i].track_matte_id) {
                let l = Arc::make_mut(&mut scene.layers[i]);
                l.track_matte_id = Wtf8::new();
                l.track_matte_inverted = false;
            }
        }
        scene.layers.retain(|l| !doomed.contains(&l.id));
    }
    let whom = if everything { "from every layer" } else { "from the selected layers" };
    let tail = if extract { format!("; what followed moved {} frames earlier", gap as i64) } else { "; the gap stays".to_string() };
    Ok(format!("{} frames {} to {} {whom}{tail}.", if extract { "Extracted" } else { "Lifted" }, a as i64, b as i64 - 1))
}

/// The Main made frames `a` to `last`: every layer and marker moved with it.
fn trim_main(scene: &mut Scene, a: i32, frames: i32) {
    if a != 0 {
        for l in scene.layers.iter_mut() {
            Arc::make_mut(l).start -= f64::from(a);
        }
    }
    scene.frames = frames;
    for m in scene.markers.iter_mut() {
        m.frame -= f64::from(a);
    }
    scene.markers.retain(|m| m.frame >= 0.0 && m.frame < f64::from(frames));
    scene.play_start = -1;
    scene.play_end = -1;
    scene.frame = (scene.frame - f64::from(a)).clamp(0.0, f64::from((frames - 1).max(0)));
}

/// trimMainToPlayRange.
pub fn trim_main_to_play_range(scene: &mut Scene) -> Result<String, String> {
    if !scene.has_play_range() {
        return Err("Set a Play Range first: B at its start, N at its end.".into());
    }
    let (a, last) = (scene.play_first(), scene.play_last());
    trim_main(scene, a, last - a + 1);
    Ok(format!("The Main is now frames {a} to {last}: {} frames.", scene.frames))
}

/// trimMainToLayers: the Main as long as its layers (not its cameras,
/// lights, empties or effect layers).
pub fn trim_main_to_layers(scene: &mut Scene) -> Result<String, String> {
    let mut span: Option<(f64, f64)> = None;
    for l in &scene.layers {
        if ["camera", "light", "empty", "effect"].contains(&&*l.kind.to_str()) {
            continue;
        }
        let (x, y) = (l.start, l.start + l.duration);
        span = Some(span.map_or((x, y), |(p, q)| (p.min(x), q.max(y))));
    }
    let Some((first, last)) = span else { return Err("The Main has no layers to trim it to.".into()) };
    let a = (first.floor() as i32).max(0);
    let frames = (last.ceil() as i32 - a).max(1);
    if a == 0 && frames == scene.frames {
        return Err("The Main already runs as long as its layers.".into());
    }
    trim_main(scene, a, frames);
    Ok(format!("The Main now runs as long as its layers: {frames} frames."))
}

// ---- Layers picked, and Layer Strukturs (main.cpp's selectNeighbourLayer, hideOtherLayers,
// showAllLayers, flipLayers, wrapInStructure, takeOutOfStructure, dissolveStructures) -------

/// structureContents: every layer a Layer Struktur holds, however deep.
pub fn structure_contents(scene: &Scene, index: usize) -> Vec<usize> {
    let Some(top) = scene.layers.get(index).filter(|l| l.is_structure()) else { return Vec::new() };
    let mut owners: HashSet<Wtf8> = HashSet::new();
    owners.insert(top.id.clone());
    loop {
        let more: Vec<Wtf8> = scene.layers.iter().filter(|l| l.is_structure() && !owners.contains(&l.id) && owners.contains(&l.structure_id)).map(|l| l.id.clone()).collect();
        if more.is_empty() {
            break;
        }
        owners.extend(more);
    }
    (0..scene.layers.len()).filter(|&i| i != index && owners.contains(&scene.layers[i].structure_id)).collect()
}

/// outermostLayers: these layers less those a picked Layer Struktur holds.
pub fn outermost_layers(scene: &Scene, indices: &[usize]) -> Vec<usize> {
    let structures: HashSet<Wtf8> = indices.iter().filter_map(|&i| scene.layers.get(i)).filter(|l| l.is_structure()).map(|l| l.id.clone()).collect();
    let mut outer: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|&i| {
            let Some(l) = scene.layers.get(i) else { return false };
            let mut up = l.structure_id.clone();
            for _ in 0..=scene.layers.len() {
                if up.is_empty() {
                    break;
                }
                if structures.contains(&up) {
                    return false;
                }
                up = scene.layers.iter().find(|o| o.id == up).map(|o| o.structure_id.clone()).unwrap_or_default();
            }
            true
        })
        .collect();
    outer.sort_unstable();
    outer.dedup();
    outer
}

/// moveBlockInScene: the layer at `source`, and all a Layer Struktur there
/// holds, put before the layer at `before` (at the end when it is the
/// count), held by `structure` (none when empty). False when that is where
/// it is already, or it would go inside itself.
pub fn move_block(scene: &mut Scene, source: usize, before: usize, structure: &Wtf8) -> bool {
    let count = scene.layers.len();
    if source >= count || before > count {
        return false;
    }
    let mut block = vec![source];
    block.extend(structure_contents(scene, source));
    block.sort_unstable();
    let moving: HashSet<usize> = block.iter().copied().collect();
    let moving_id = scene.layers[source].id.clone();
    if moving.contains(&before) {
        return false;
    }
    if !structure.is_empty() && block.iter().any(|&i| scene.layers[i].id == *structure) {
        return false;
    }
    let before_id = (before < count).then(|| scene.layers[before].id.clone());
    let (taken, rest): (Vec<usize>, Vec<usize>) = (0..count).partition(|i| moving.contains(i));
    let at = before_id.as_ref().and_then(|id| rest.iter().position(|&i| scene.layers[i].id == *id)).unwrap_or(rest.len());
    let mut order: Vec<usize> = rest[..at].to_vec();
    order.extend(&taken);
    order.extend(&rest[at..]);
    let holder = |i: usize| if moving.contains(&i) && scene.layers[i].id == moving_id { structure.clone() } else { scene.layers[i].structure_id.clone() };
    let changed = (0..count).any(|k| scene.layers[order[k]].id != scene.layers[k].id || holder(order[k]) != scene.layers[k].structure_id);
    if !changed {
        return false;
    }
    let selected_id = usize::try_from(scene.selected).ok().and_then(|i| scene.layers.get(i)).map(|l| l.id.clone());
    if scene.layers[source].structure_id != *structure {
        Arc::make_mut(&mut scene.layers[source]).structure_id = structure.clone();
    }
    let layers: Vec<Arc<Layer>> = order.iter().map(|&i| scene.layers[i].clone()).collect();
    scene.layers = layers;
    if let Some(id) = selected_id {
        if let Some(i) = scene.layers.iter().position(|l| l.id == id) {
            scene.selected = i as i32;
        }
    }
    crate::project::tidy_structures(scene);
    true
}

/// wrapInStructure: a new Layer Struktur holding these layers, where the
/// topmost of them stood (or at the top of the Main being edited, holding
/// none). Its id and name.
pub fn wrap_in_structure(scene: &mut Scene, picked: &[usize], group: &Wtf8) -> Option<(Wtf8, Wtf8)> {
    let picked = outermost_layers(scene, picked);
    if scene.layers.len() + 1 > MAX_LAYERS_PER_COMPOSITION {
        return None;
    }
    let names: HashSet<String> = scene.layers.iter().filter(|l| l.is_structure()).map(|l| l.name.to_string()).collect();
    let mut number = 1;
    while names.contains(&format!("Layer Struktur {number}")) {
        number += 1;
    }
    let mut structure = Layer::new();
    structure.kind = Wtf8::from("structure");
    structure.name = Wtf8::from(format!("Layer Struktur {number}"));
    structure.named_by_hand = true;
    structure.text = Wtf8::new();
    structure.color = Color::from_str("transparent");
    structure.group_id = group.clone();
    structure.expanded = true;
    structure.start = 0.0;
    structure.duration = f64::from(scene.frames);
    let mut at = 0;
    if let Some(&first) = picked.first() {
        at = first;
        structure.structure_id = scene.layers[first].structure_id.clone();
        for &i in &picked {
            Arc::make_mut(&mut scene.layers[i]).structure_id = structure.id.clone();
        }
    } else if !group.is_empty() {
        let group_at = scene.layers.iter().position(|l| l.id == *group);
        let first_child = scene.layers.iter().position(|l| l.group_id == *group);
        at = first_child.or(group_at.map(|g| g + 1)).unwrap_or(0);
    }
    let made = (structure.id.clone(), structure.name.clone());
    scene.layers.insert(at, Arc::new(structure));
    crate::project::tidy_structures(scene);
    Some(made)
}

/// takeOutOfStructure: these layers out of the Layer Struktur each is in,
/// each put straight under it, in their order. The ids taken out.
pub fn take_out_of_structure(scene: &mut Scene, picked: &[usize]) -> Vec<Wtf8> {
    let going: Vec<Wtf8> = outermost_layers(scene, picked).into_iter().filter(|&i| !scene.layers[i].structure_id.is_empty()).map(|i| scene.layers[i].id.clone()).collect();
    for id in going.iter().rev() {
        let Some(at) = scene.layers.iter().rposition(|l| l.id == *id) else { continue };
        let Some(owner) = scene.layers.iter().rposition(|l| l.id == scene.layers[at].structure_id) else { continue };
        let inside = structure_contents(scene, owner);
        let after = inside.last().map_or(owner + 1, |&i| i + 1);
        let up = scene.layers[owner].structure_id.clone();
        move_block(scene, at, after, &up);
    }
    going
}

/// dissolveStructures: the picked Layer Strukturs gone, what they held left
/// where it is (held by what held them). How many went, and the layers kept.
pub fn dissolve_structures(scene: &mut Scene, picked: &[usize]) -> Option<(usize, Vec<Wtf8>)> {
    let structures: Vec<Wtf8> = outermost_layers(scene, picked).into_iter().filter(|&i| scene.layers[i].is_structure()).map(|i| scene.layers[i].id.clone()).collect();
    if structures.is_empty() {
        return None;
    }
    let mut kept = Vec::new();
    for id in &structures {
        let Some(at) = scene.layers.iter().position(|l| l.id == *id) else { continue };
        let up = scene.layers[at].structure_id.clone();
        for l in scene.layers.iter_mut() {
            if l.structure_id == *id {
                let l = Arc::make_mut(l);
                l.structure_id = up.clone();
                kept.push(l.id.clone());
            }
        }
        scene.layers.remove(at);
    }
    crate::project::tidy_structures(scene);
    Some((structures.len(), kept))
}

/// selectNeighbourLayer: the layer below (or above) `from` in the Main
/// being edited, top first as the timeline lists it -- passing over locked
/// ones and those folded away inside a Layer Struktur.
pub fn neighbour_layer(scene: &Scene, group: &Wtf8, from: Option<usize>, direction: i32) -> Result<usize, &'static str> {
    let mut folded: HashSet<Wtf8> = HashSet::new();
    let mut order = Vec::new();
    for (i, l) in scene.layers.iter().enumerate() {
        let hidden = folded.contains(&l.structure_id);
        if l.is_structure() && (hidden || !l.expanded) {
            folded.insert(l.id.clone());
        }
        if l.group_id == *group && !l.locked && !hidden {
            order.push(i);
        }
    }
    let (&first, &last) = (order.first().ok_or("")?, order.last().ok_or("")?);
    let Some(here) = from.and_then(|f| order.iter().position(|&i| i == f)) else { return Ok(if direction > 0 { first } else { last }) };
    let place = here as i64 + if direction > 0 { 1 } else { -1 };
    if place < 0 {
        return Err("This is the top layer.");
    }
    order.get(place as usize).copied().ok_or("This is the bottom layer.")
}

/// hideOtherLayers: every other layer of the Main being edited hidden (what
/// a kept Layer Struktur holds is kept). How many were.
pub fn hide_other_layers(scene: &mut Scene, keep: &[usize], group: &Wtf8) -> usize {
    let mut kept: HashSet<usize> = keep.iter().copied().collect();
    for &i in keep {
        kept.extend(structure_contents(scene, i));
    }
    let hiding: Vec<usize> = (0..scene.layers.len()).filter(|i| !kept.contains(i) && scene.layers[*i].group_id == *group && scene.layers[*i].visible).collect();
    for &i in &hiding {
        Arc::make_mut(&mut scene.layers[i]).visible = false;
    }
    hiding.len()
}

/// showAllLayers: every hidden layer of the Main being edited shown. How many were.
pub fn show_all_layers(scene: &mut Scene, group: &Wtf8) -> usize {
    let hidden: Vec<usize> = (0..scene.layers.len()).filter(|&i| scene.layers[i].group_id == *group && !scene.layers[i].visible).collect();
    for &i in &hidden {
        Arc::make_mut(&mut scene.layers[i]).visible = true;
    }
    hidden.len()
}

/// flipLayers: each layer turned over, its Scale X (or Y) the other way,
/// keys and all. How many were (not cameras, lights or sound).
pub fn flip_layers(scene: &mut Scene, targets: &[usize], horizontal: bool) -> usize {
    let axis = if horizontal { slot::SCALE_X } else { slot::SCALE_Y };
    let mut flipped = 0;
    for &i in targets {
        let Some(l) = scene.layers.get_mut(i) else { continue };
        if ["camera", "light", "audio"].contains(&&*l.kind.to_str()) {
            continue;
        }
        let l = Arc::make_mut(l);
        let scale = &mut l.p[axis];
        scale.base = -scale.base;
        scale.keys.edit(|list| {
            for k in list.keys_mut() {
                k.value = -k.value;
            }
        });
        // Lock Dimensions keeps Y as X times this: turned over with the axis.
        if l.lock_scale {
            l.scale_ratio = -l.scale_ratio;
        }
        flipped += 1;
    }
    flipped
}

// ---- Time Stretch and Sequence Layers (main.cpp's timeStretchLayers, sequenceLayers) -----

/// timeStretchLayers: each layer made `factor` times as long, everything in
/// it slowed or sped to fit -- its keys, and a video's own clock (through
/// Time Remap) -- held in place at its start (`hold` 0), the playhead (1) or
/// its end (2). Not sound, cameras or lights. How many were.
pub fn time_stretch_layers(scene: &mut Scene, targets: &[usize], factor: f64, hold: i32) -> usize {
    if !(factor > 0.0) || !factor.is_finite() {
        return 0;
    }
    let (fps, now) = (scene.fps, scene.frame);
    let mut stretched = 0;
    for &i in targets {
        let Some(l) = scene.layers.get_mut(i) else { continue };
        if ["audio", "camera", "light"].contains(&&*l.kind.to_str()) {
            continue;
        }
        let l = Arc::make_mut(l);
        // A video runs by its own clock until now: given one that can be stretched.
        let suffix = std::path::Path::new(&*l.path.to_str()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if l.kind == "video" && !l.time_remap && suffix != "gif" && suffix != "webp" {
            straight_time_remap(l, fps);
            l.time_remap = true;
        }
        for curve in curves_mut(l) {
            if !curve.keys.is_empty() {
                curve.keys.edit(|list| {
                    for k in list.keys_mut() {
                        k.frame = (k.frame * factor * 1000.0).round() / 1000.0;
                    }
                });
            }
        }
        let (before, after) = (l.duration, (l.duration * factor).round().max(1.0));
        if hold == 2 {
            l.start += before - after;
        } else if hold == 1 {
            l.start = now - (now - l.start) * factor;
        }
        l.start = l.start.round();
        l.duration = after;
        stretched += 1;
    }
    stretched
}

/// Where a frame of the Main goes when the Main changes from `before`
/// frames to `after`, its first `intro` and last `outro` kept (mainLengthFrame):
/// up to the intro's end it stays, from the outro's start it moves on with
/// the end, and what lies between is stretched (or squeezed) evenly to fit.
fn main_length_frame(frame: f64, before: f64, after: f64, intro: f64, outro: f64) -> f64 {
    if frame <= intro {
        frame
    } else if frame >= before - outro {
        frame + (after - before)
    } else {
        intro + (frame - intro) * (after - intro - outro) / (before - intro - outro)
    }
}

fn to_thousandth(frame: f64) -> f64 {
    (frame * 1000.0).round() / 1000.0
}

/// mainIntroOutro: the frames of the Main kept at its start and its end --
/// those the "Intro" and "Outro" markers span, else a second (a third of the
/// Main at most).
pub fn main_intro_outro(scene: &Scene) -> (i32, i32) {
    let frames = scene.frames.max(1);
    let usual = scene.fps.max(1).min(frames / 3);
    let (mut intro, mut outro) = (-1, -1);
    let named = |m: &crate::project::Marker, name: &str| m.duration > 0.0 && m.label.to_str().trim().eq_ignore_ascii_case(name);
    for m in &scene.markers {
        if intro < 0 && named(m, "intro") {
            intro = (m.frame + m.duration).round() as i32;
        }
        if outro < 0 && named(m, "outro") {
            outro = (f64::from(frames) - m.frame).round() as i32;
        }
    }
    ((if intro < 0 { usual } else { intro }).clamp(0, frames), (if outro < 0 { usual } else { outro }).clamp(0, frames))
}

/// changeMainLength: the Main made `length` frames long, its first `intro`
/// frames and its last `outro` kept as they are and what lies between
/// stretched or squeezed to fill the rest -- a title or a lower third fitted
/// to a shot. Layers, their keys and markers, the Main's markers, the Play
/// Range and the playhead follow. Sound keeps its own speed, and footage too
/// with `footage_keeps_speed`: each starts where its start goes, its keys
/// and markers with it, and runs on as far as its end goes and its source
/// lasts. Otherwise footage is stretched through Time Remap, its intro and
/// outro still at their own speed. Err with the reason when nothing would
/// change or the kept parts leave no time between them.
pub fn change_main_length(scene: &mut Scene, length: i32, intro: i32, outro: i32, footage_keeps_speed: bool) -> Result<(), String> {
    let before = scene.frames.max(1);
    if length < 1 || intro < 0 || outro < 0 {
        return Err("it needs a length of a frame or more, and an intro and an outro of no frames or more".into());
    }
    if length == before {
        return Err(format!("the Main is {before} frames long already"));
    }
    if intro + outro >= before {
        return Err(format!("the intro and the outro take all {before} frames of the Main; leave some between them to stretch"));
    }
    if intro + outro >= length {
        return Err(format!("the intro and the outro take {} frames; the new length must leave some between them", intro + outro));
    }
    let fps = scene.fps.max(1);
    let (from, to, kept, closing) = (f64::from(before), f64::from(length), f64::from(intro), f64::from(outro));
    let moved = |frame: f64| main_length_frame(frame, from, to, kept, closing);
    let source_start = |l: &Layer| l.start - l.source_offset_ms * f64::from(fps) / 1000.0;
    for arc in &mut scene.layers {
        let l = Arc::make_mut(arc);
        let (old_start, old_end, old_source) = (l.start, l.start + l.duration, source_start(l));
        let footage = l.kind == "video" && !l.time_remap;
        let animated = {
            let suffix = std::path::Path::new(&*l.path.to_str()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            suffix == "gif" || suffix == "webp"
        };
        let own_speed = l.kind == "audio" || (footage && (footage_keeps_speed || animated));
        if footage && !own_speed {
            // Stretched through Time Remap, as Time Stretch does it, and keyed
            // where the kept parts end, so that those still play at their speed.
            straight_time_remap(l, fps);
            l.time_remap = true;
            let last = (l.duration.ceil() - 1.0).max(1.0);
            let offset = l.source_offset_ms / 1000.0;
            for edge in [kept, from - closing] {
                let local = edge - old_start;
                if local > 0.0 && local < last {
                    l.p[slot::TIME_REMAP].keys.edit(|list| keys::set(list, local, offset + local / f64::from(fps)));
                }
            }
        }
        l.start = moved(old_start).round();
        let mut lasting = (moved(old_end).round() - l.start).max(1.0);
        if own_speed {
            // At its own speed: its keys and markers go with its start, and it
            // runs on as far as its end goes and its source lasts.
            if l.source_duration_ms > 0.0 {
                let source = ((l.source_duration_ms - l.source_offset_ms) * f64::from(fps) / 1000.0).floor();
                lasting = lasting.min(l.duration.max(source));
            }
            l.duration = lasting;
            continue;
        }
        let start = l.start;
        for curve in curves_mut(l) {
            if !curve.keys.is_empty() {
                curve.keys.edit(|list| {
                    for k in list.keys_mut() {
                        k.frame = to_thousandth(moved(old_start + k.frame) - start);
                    }
                });
            }
        }
        // Its own markers count from where its source begins.
        let new_source = source_start(l);
        if let Some(Json::Array(markers)) = l.extra.get_mut("markers") {
            for marker in markers.iter_mut() {
                let Json::Object(o) = marker else { continue };
                let (frame, duration) = (o.double_or("frame", 0.0), o.double_or("duration", 0.0));
                let first = old_source + frame;
                let last = first + duration.max(0.0);
                o.insert("frame", Json::Double(to_thousandth(moved(first) - new_source)));
                if duration > 0.0 {
                    o.insert("duration", Json::Double(to_thousandth(moved(last) - moved(first))));
                }
            }
        }
        l.duration = lasting;
    }
    for m in &mut scene.markers {
        let (first, last) = (m.frame, m.frame + m.duration.max(0.0));
        m.frame = to_thousandth(moved(first));
        if m.duration > 0.0 {
            m.duration = to_thousandth(moved(last) - moved(first));
        }
    }
    crate::project::sort_markers(&mut scene.markers);
    if scene.has_play_range() {
        let first = moved(f64::from(scene.play_first())).round() as i32;
        let last = moved(f64::from(scene.play_last()) + 1.0).round() as i32 - 1;
        scene.play_start = first.clamp(0, length - 1);
        scene.play_end = last.clamp(0, length - 1);
        if scene.play_end <= scene.play_start {
            scene.play_start = -1;
            scene.play_end = -1;
        }
    }
    scene.frame = moved(scene.frame).round().clamp(0.0, f64::from(length - 1));
    scene.frames = length;
    crate::project::tidy_structures(scene);
    Ok(())
}

/// How Sequence Layers lays them out.
#[derive(Clone, Copy, Debug, Default)]
pub struct SequenceOptions {
    /// Frames the next starts before this one ends.
    pub overlap: i32,
    /// 0 none, 1 the one ending fades out, 2 a cross-fade.
    pub transition: i32,
    pub bottom_first: bool,
    pub from_playhead: bool,
}

/// sequenceLayers: the picked layers one after another (a Layer Struktur as
/// one block), overlapping and fading as asked. How many were placed.
pub fn sequence_layers(scene: &mut Scene, picked: &[usize], o: &SequenceOptions) -> usize {
    let mut blocks = outermost_layers(scene, picked);
    blocks.sort_unstable();
    if o.bottom_first {
        blocks.reverse();
    }
    let span = |scene: &Scene, index: usize| -> Option<(f64, f64)> {
        let l = &scene.layers[index];
        if !l.is_structure() {
            return Some((l.start, l.start + l.duration));
        }
        let mut found: Option<(f64, f64)> = None;
        for inside in structure_contents(scene, index) {
            let m = &scene.layers[inside];
            if m.is_structure() {
                continue;
            }
            let (a, b) = (m.start, m.start + m.duration);
            found = Some(found.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
        }
        found
    };
    let placed: Vec<(usize, f64, f64)> = blocks.iter().filter_map(|&i| span(scene, i).map(|(a, b)| (i, a, b))).collect();
    if placed.len() < 2 {
        return 0;
    }
    let fades = |scene: &Scene, index: usize| {
        let l = &scene.layers[index];
        !l.is_structure() && !["camera", "light", "audio"].contains(&&*l.kind.to_str())
    };
    let opacity_key = |scene: &mut Scene, index: usize, frame: f64, value: Option<f64>| {
        let l = Arc::make_mut(&mut scene.layers[index]);
        let t = frame - l.start;
        let curve = &mut l.p[slot::OPACITY];
        let v = value.unwrap_or_else(|| curve.keyed_at(t));
        curve.keys.edit(|list| keys::set(list, t, v));
    };
    let mut at = if o.from_playhead { scene.frame.round() } else { placed[0].1 };
    let mut previous: Option<usize> = None;
    let mut previous_length: f64 = 0.0;
    for &(index, from, to) in &placed {
        let length = to - from;
        let overlap = match previous {
            None => 0.0,
            Some(_) => f64::from(o.overlap).clamp(0.0, (previous_length.min(length) - 1.0).max(0.0)).trunc(),
        };
        at -= overlap;
        let shift = at - from;
        if shift.abs() > 1e-9 {
            let mut moving = vec![index];
            if scene.layers[index].is_structure() {
                moving.extend(structure_contents(scene, index));
            }
            for each in moving {
                Arc::make_mut(&mut scene.layers[each]).start += shift;
            }
        }
        // Over the frames the two share: the one ending fades out, and with a
        // cross-fade the one starting fades in.
        if let Some(before) = previous {
            if o.transition > 0 && overlap >= 2.0 {
                let (first, last) = (at, at + overlap - 1.0);
                if fades(scene, before) {
                    opacity_key(scene, before, first, None);
                    opacity_key(scene, before, last, Some(0.0));
                }
                if o.transition == 2 && fades(scene, index) {
                    opacity_key(scene, index, last, None);
                    opacity_key(scene, index, first, Some(0.0));
                }
            }
        }
        at += length;
        previous = Some(index);
        previous_length = length;
    }
    placed.len()
}

// ---- Audio to Keyframes (main.cpp's audioToKeyframesCore) ----------------------------------

/// What the music moves, and the strength each starts at: Scale (a ratio),
/// Opacity (a share), Position Y (pixels), Rotation (degrees).
pub const AUDIO_MOVES: [(&str, f64); 4] = [("Scale (pulse)", 0.2), ("Opacity (flicker)", 0.6), ("Position Y (bounce)", 40.0), ("Rotation (sway)", 3.0)];

/// audioToKeyframesCore: the target layer moved by the loudness of the
/// audio layer's sound (`pcm`, interleaved 16-bit stereo at 48 kHz) where
/// the audio layer plays it -- the loudness of each frame, scaled so the loud
/// parts reach 1, risen fast and fallen as slowly as `smooth` says, riding
/// on what the property already does. Only keys a straight line through
/// their neighbours would miss are kept. How many keys, or -1 when there is
/// no sound to read.
pub fn audio_to_keyframes(scene: &mut Scene, audio: usize, target: usize, move_kind: usize, strength: f64, smooth: f64, pcm: &[i16]) -> i32 {
    let (Some(a), Some(t)) = (scene.layers.get(audio).cloned(), scene.layers.get(target).cloned()) else { return -1 };
    if a.kind != "audio" || a.path.is_empty() {
        return -1;
    }
    let fps = f64::from(scene.fps.max(1));
    let first = t.start.floor().max(0.0) as i64;
    let last = (f64::from(scene.frames).min((t.start + t.duration).ceil())) as i64 - 1;
    if last <= first {
        return 0;
    }
    // Loudness per frame: the RMS of the stereo pair over the frame's own span.
    let total = (pcm.len() / 2) as i64;
    let mut rms = vec![0.0f64; (last - first + 1) as usize];
    for f in first..=last {
        let seconds = (f as f64 - a.start) / fps + a.source_offset_ms / 1000.0;
        let from = ((seconds - 0.5 / fps) * 48000.0).round() as i64;
        let to = ((seconds + 0.5 / fps) * 48000.0).round() as i64;
        if to <= 0 || from >= total {
            continue;
        }
        let (from, to) = (from.max(0), to.min(total));
        if to <= from {
            continue;
        }
        let mut sum = 0.0;
        for i in from..to {
            let l = f64::from(pcm[(i * 2) as usize]) / 32768.0;
            let r = f64::from(pcm[(i * 2 + 1) as usize]) / 32768.0;
            sum += (l * l + r * r) * 0.5;
        }
        rms[(f - first) as usize] = (sum / (to - from) as f64).sqrt();
    }
    // Scaled so the loud parts reach 1 whatever the level of the file, then
    // shaped with a fast rise and a slower fall.
    let mut sorted = rms.clone();
    sorted.sort_by(f64::total_cmp);
    let reference = sorted[((sorted.len() - 1) as f64 * 0.95) as usize].max(1e-6);
    let release = (0.55 - 0.5 * smooth).clamp(0.05, 0.6);
    let attack = 0.85;
    let mut envelope = Vec::with_capacity(rms.len());
    let mut value = 0.0;
    for &x in &rms {
        let x = (x / reference).clamp(0.0, 1.2);
        value += (x - value) * if x > value { attack } else { release };
        envelope.push(value);
    }
    let slots: &[usize] = match move_kind {
        0 => &[slot::SCALE_X, slot::SCALE_Y],
        1 => &[slot::OPACITY],
        2 => &[slot::POSITION_Y],
        _ => &[slot::ROTATION],
    };
    let ride = |base: f64, e: f64| match move_kind {
        0 => base * (1.0 + strength * e),
        1 => (base * (1.0 - strength + strength * e)).clamp(0.0, 1.0),
        2 => base - strength * e,
        _ => base + strength * e,
    };
    let into = Arc::make_mut(&mut scene.layers[target]);
    let mut written = 0;
    for &index in slots {
        let original = into.p[index].clone();
        let value_at = |i: usize, e: f64| ride(original.keyed_at(first as f64 + i as f64 - into.start), e);
        // Keep a key only where the line through its neighbours would miss it.
        let tolerance = (strength * 0.01).max(1e-4);
        let mut kept: Vec<(usize, f64)> = Vec::new();
        for i in 0..envelope.len() {
            let v = value_at(i, envelope[i]);
            let mut keep = i == 0 || i + 1 == envelope.len();
            if !keep {
                if let Some(&(f_prev, v_prev)) = kept.last() {
                    let v_next = value_at(i + 1, envelope[i + 1]);
                    let t = (i - f_prev) as f64 / (i + 1 - f_prev) as f64;
                    keep = (v - (v_prev + (v_next - v_prev) * t)).abs() > tolerance;
                }
            }
            if keep {
                kept.push((i, v));
            }
        }
        let start = into.start;
        let prop = &mut into.p[index];
        prop.keys.edit(|list| {
            list.clear();
            for &(i, v) in &kept {
                keys::set(list, first as f64 + i as f64 - start, v);
            }
        });
        prop.base = original.base;
        written += kept.len() as i32;
    }
    written
}

// ---- A group as a Main of its own (render_queue.cpp, scene3d.cpp) ------------------------

/// addSharedView: the cameras and lights of `level` in the outer Main added
/// to `inner` (with what they hang from, hidden), as the group sees them.
pub fn add_shared_view(inner: &mut Scene, outer: &Scene, level: &Wtf8) {
    let mut present: HashSet<Wtf8> = inner.layers.iter().map(|l| l.id.clone()).collect();
    let find = |id: &Wtf8| outer.layers.iter().find(|l| l.id == *id);
    let mut extra: Vec<Arc<Layer>> = Vec::new();
    for l in &outer.layers {
        if (l.kind != "camera" && l.kind != "light") || l.group_id != *level || present.contains(&l.id) {
            continue;
        }
        let mut copy = (**l).clone();
        copy.group_id = Wtf8::new();
        extra.push(Arc::new(copy));
        present.insert(l.id.clone());
        let mut seen: HashSet<Wtf8> = HashSet::new();
        let mut parent = find(&l.parent_id);
        while let Some(p) = parent {
            if !seen.insert(p.id.clone()) {
                break;
            }
            if !present.contains(&p.id) {
                let mut hidden = (**p).clone();
                hidden.visible = false;
                hidden.group_id = Wtf8::new();
                extra.push(Arc::new(hidden));
                present.insert(p.id.clone());
            }
            parent = find(&p.parent_id);
        }
    }
    inner.layers.extend(extra);
}

/// compositionScene: a group as a Main of its own -- its layers and those of
/// the groups inside it, its own members at the top. Empty id: the Main.
pub fn composition_scene(scene: &Scene, group_id: &Wtf8) -> Scene {
    if group_id.is_empty() {
        return scene.clone();
    }
    let mut isolated = scene.clone();
    isolated.layers.clear();
    let mut contained: HashSet<Wtf8> = HashSet::from([group_id.clone()]);
    let mut more = true;
    while more {
        more = false;
        for c in &scene.layers {
            if c.kind == "group" && contained.contains(&c.group_id) && !contained.contains(&c.id) {
                contained.insert(c.id.clone());
                more = true;
            }
        }
    }
    for c in &scene.layers {
        if !contained.contains(&c.group_id) {
            continue;
        }
        let mut layer = c.clone();
        if layer.group_id == *group_id {
            Arc::make_mut(&mut layer).group_id = Wtf8::new();
        }
        isolated.layers.push(layer);
    }
    let mut level = group_id.clone();
    while !level.is_empty() {
        let Some(group) = scene.layers.iter().find(|l| l.id == level) else { break };
        if !group.shares_main_view || isolated.layers.is_empty() {
            break;
        }
        add_shared_view(&mut isolated, scene, &group.group_id);
        level = group.group_id.clone();
    }
    // Its instances' templates, where they stand outside it.
    crate::essential::bring_templates(&mut isolated, scene);
    isolated.selected = -1;
    isolated
}

// ---- Label colours, time, effects carried between layers (main.cpp) ---------------------

/// After Effects' label colours, as the Label menu lists them.
pub const LABEL_COLOURS: [(&str, &str); 16] = [
    ("Red", "#E04040"),
    ("Yellow", "#F5B83D"),
    ("Aqua", "#35B0D0"),
    ("Pink", "#E86595"),
    ("Lavender", "#9975D4"),
    ("Peach", "#E88562"),
    ("Seafoam", "#48B890"),
    ("Blue", "#357ED4"),
    ("Green", "#48A848"),
    ("Purple", "#7050B0"),
    ("Orange", "#E8702A"),
    ("Brown", "#8C5838"),
    ("Magenta", "#B04085"),
    ("Cyan", "#35C8C8"),
    ("Sandstone", "#B8A080"),
    ("Dark Green", "#2C6B38"),
];

/// videoSourceSeconds: the second of footage a video layer shows at its frame.
pub fn video_source_seconds(l: &Layer, layer_frame: f64, fps: i32) -> f64 {
    if l.time_remap {
        l.p[slot::TIME_REMAP].keyed_at(layer_frame)
    } else {
        l.source_offset_ms / 1000.0 + layer_frame / f64::from(fps.max(1))
    }
}

/// straightTimeRemap: keys that play the footage straight through.
pub fn straight_time_remap(l: &mut Layer, fps: i32) {
    let last = (l.duration.ceil() - 1.0).max(1.0);
    let from = l.source_offset_ms / 1000.0;
    let p = &mut l.p[slot::TIME_REMAP];
    p.expression = crate::project::Expression::none();
    p.keys.edit(|list| {
        list.clear();
        keys::set(list, 0.0, from);
        keys::set(list, last, from + last / f64::from(fps.max(1)));
    });
}

fn remap_keys(l: &mut Layer, f: impl FnOnce(&mut keys::List)) {
    l.p[slot::TIME_REMAP].keys.edit(f);
    l.time_remap = true;
    l.expanded = true;
}

/// freezeVideoAtPlayhead: the picture shown at the playhead held all along.
pub fn freeze_at(l: &mut Layer, frame: f64, fps: i32) {
    let last = (l.duration.ceil() - 1.0).max(0.0);
    let here = (frame - l.start).round().clamp(0.0, last);
    let shown = video_source_seconds(l, here, fps);
    l.p[slot::TIME_REMAP].expression = crate::project::Expression::none();
    remap_keys(l, |list| {
        list.clear();
        keys::set(list, 0.0, shown);
        keys::set(list, last.max(1.0), shown);
    });
}

/// holdVideoFromPlayhead: played up to the playhead, held from there.
pub fn hold_from(l: &mut Layer, frame: f64, fps: i32) {
    let last = (l.duration.ceil() - 1.0).max(0.0);
    let here = (frame - l.start).round().clamp(0.0, last);
    let shown = video_source_seconds(l, here, fps);
    if !l.time_remap {
        straight_time_remap(l, fps);
    }
    remap_keys(l, |list| {
        let mut i = 0;
        while i < list.len() {
            if list.keys()[i].frame > here {
                list.erase(i, i + 1);
            } else {
                i += 1;
            }
        }
        keys::set(list, here, shown);
        keys::set(list, (here + 1.0).max(last), shown);
    });
}

/// freezeVideoOnLastFrame: played to the end, the last picture held there.
pub fn freeze_on_last(l: &mut Layer, fps: i32) {
    let last = (l.duration.ceil() - 1.0).max(1.0);
    let shown = video_source_seconds(l, last, fps);
    if !l.time_remap {
        straight_time_remap(l, fps);
    }
    remap_keys(l, |list| {
        let mut i = 0;
        while i < list.len() {
            if list.keys()[i].frame >= last {
                list.erase(i, i + 1);
            } else {
                i += 1;
            }
        }
        keys::set(list, last, shown);
    });
}

/// reverseVideo: the same keys mirrored over the layer.
pub fn reverse_time(l: &mut Layer, fps: i32) {
    if !l.time_remap {
        straight_time_remap(l, fps);
    }
    let last = (l.duration.ceil() - 1.0).max(1.0);
    l.p[slot::TIME_REMAP].keys.edit(|list| {
        for k in list.keys_mut() {
            k.frame = last - k.frame;
        }
        keys::msvc_sort(list.keys_mut(), &|a: &keys::Key, b: &keys::Key| a.frame < b.frame);
    });
    l.time_remap = true;
}

/// effectPresent.
pub fn effect_present(l: &Layer, name: &str) -> bool {
    match name {
        "Gaussian Blur" => l.applied_effects.bool_or(name, false) || l.blur != 0.0,
        "Glow" => l.applied_effects.bool_or(name, false) || l.glow != 0.0,
        "Drop Shadow" => l.applied_effects.bool_or(name, false) || l.shadow != 0.0,
        "Text-Animation" | "Text Animation" => l.kind == "text",
        _ => l.applied_effects.bool_or(name, false),
    }
}

fn effect_curve_prefix(effect: &str) -> String {
    match effect {
        "Text-Animation" => "TextAnim/".into(),
        "Expression Controls" => "Control/".into(),
        other => format!("{other}/"),
    }
}

fn effect_slots(effect: &str) -> Vec<usize> {
    match effect {
        "Text-Animation" => vec![slot::STRENGTH_IN, slot::STRENGTH_OUT],
        "Linear Wipe" => vec![slot::WIPE_LINEAR_COMPLETION, slot::WIPE_LINEAR_ANGLE, slot::WIPE_LINEAR_FEATHER],
        "Radial Wipe" => vec![slot::WIPE_RADIAL_COMPLETION, slot::WIPE_RADIAL_START, slot::WIPE_RADIAL_FEATHER],
        _ => Vec::new(),
    }
}

/// The curves of `effect`'s settings taken off the layer.
pub fn remove_effect_curves(l: &mut Layer, effect: &str) {
    let prefix = effect_curve_prefix(effect);
    for id in l.extra_curve_ids.clone() {
        if id.to_str().starts_with(&prefix) {
            l.remove_extra(&id);
        }
    }
}

/// `effect` taken off the layer with all it kept there: its strength, its
/// settings, their keys and its place in the order. (A Text Animation's and the
/// Expression Controls' own values are their callers' to clear.)
pub fn remove_effect(l: &mut Layer, effect: &str) {
    settings::set_strength(l, effect, 0.0);
    remove_effect_curves(l, effect);
    if effect != "Text-Animation" {
        let fresh = Layer::new();
        for s in effect_slots(effect) {
            l.p[s] = fresh.p[s].clone();
        }
    }
    l.applied_effects.remove(effect);
    l.surface_effects.remove(effect);
    l.hidden_effects.remove(effect);
    l.effect_order.retain(|v| !matches!(v, Json::String(t) if t.to_str() == effect));
}

/// The keys and own numbers of the effects layer `src` has, moved onto `onto`
/// with the effects (group_layers), their frames counted from its start. Not a
/// Text Animation's: that is of the letters, which stay.
fn move_effect_curves(src: &mut Layer, onto: &mut Layer) {
    let mut names: Vec<String> = src.applied_effects.members().iter().chain(src.surface_effects.members()).map(|m| m.key.to_str().into_owned()).collect();
    names.extend(["Gaussian Blur", "Glow", "Drop Shadow"].map(String::from));
    names.sort_unstable();
    names.dedup();
    names.retain(|n| n != "Text-Animation");
    let later = src.start - onto.start;
    let moved = |mut p: Property| {
        if later != 0.0 {
            p.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.frame += later));
        }
        p
    };
    let fresh = Layer::new();
    for name in names {
        let prefix = effect_curve_prefix(&name);
        for id in src.extra_curve_ids.clone() {
            if !id.to_str().starts_with(&prefix) {
                continue;
            }
            let Some(curve) = src.find_extra(&id).and_then(|c| src.at(c)).cloned() else { continue };
            src.remove_extra(&id);
            let at = onto.add_extra(&id, 0.0);
            if let Some(p) = onto.at_mut(at) {
                *p = moved(curve);
            }
        }
        for s in effect_slots(&name) {
            onto.p[s] = moved(std::mem::replace(&mut src.p[s], fresh.p[s].clone()));
        }
    }
}

/// The effects a layer has but one of: what they do is done for all of the layer, by their
/// name -- its letters set down along a path, its clock held, the copies it trails -- or
/// by a tool of their own, that finds the one.
const ONE_OF_A_KIND: [&str; 8] = ["Text-Animation", "Text Animation", "Expression Controls", "Sway", "liquify", "Text Along Path", "Posterize Time", "Time Trails"];

/// Whether a layer has but one of the effect `name`.
pub fn one_of_a_kind(name: &str) -> bool {
    ONE_OF_A_KIND.contains(&settings::kind_of(name))
}

/// What another of the effect `name` is kept as on layer `l`: by the first number free,
/// or its own name where the layer has none of it. None where there can be but the one,
/// or there is no number left.
pub fn another_effect_name(l: &Layer, name: &str) -> Option<String> {
    let first = settings::kind_of(name);
    if !effect_present(l, first) {
        return Some(first.to_string());
    }
    if one_of_a_kind(first) {
        return None;
    }
    (2..=settings::MOST_OF_ONE).map(|nth| settings::kept_as(first, nth)).find(|kept| !effect_present(l, kept))
}

/// The effect `name` of a layer once more on it, the same in everything -- its settings,
/// their keys, whether it is off -- and run straight after it: what it is kept as. (`order`
/// is the one the layer's effects run in now.) None where there can be but the one.
pub fn duplicate_effect(l: &mut Layer, name: &str, order: &[String]) -> Option<String> {
    let to = another_effect_name(l, name).filter(|_| effect_present(l, name))?;
    let copy = copy_effects(l, &[name.to_string()], order).pop()?.named(&to);
    put_effect_copy(l, &copy);
    let mut order: Vec<&str> = order.iter().map(String::as_str).filter(|n| *n != to).collect();
    let after = order.iter().position(|n| *n == name).map_or(order.len(), |at| at + 1);
    order.insert(after, &to);
    l.effect_order = order.into_iter().map(|n| Json::String(Wtf8::from(n))).collect();
    Some(to)
}

/// An effect as Copy Effects keeps it (EffectCopy).
#[derive(Clone, Debug)]
pub struct EffectCopy {
    /// The layer it was copied from.
    pub from: Wtf8,
    pub name: String,
    pub hidden: bool,
    pub settings: Option<Json>,
    pub strength: f64,
    pub curves: Vec<(Wtf8, Property)>,
    pub fixed: Vec<(usize, Property)>,
    pub character_animation: Object,
}

/// copyEffects: the named effects of a layer (every one it has when none
/// are named; a Text Animation only when it is on).
pub fn copy_effects(l: &Layer, names: &[String], order: &[String]) -> Vec<EffectCopy> {
    let mut names = names.to_vec();
    if names.is_empty() {
        for name in order {
            if effect_present(l, name) && (name != "Text-Animation" || l.character_animation.bool_or("enabled", false)) {
                names.push(name.clone());
            }
        }
        if !expression_controls(l).is_empty() {
            names.push("Expression Controls".into());
        }
    }
    names
        .into_iter()
        .map(|name| {
            let prefix = effect_curve_prefix(&name);
            let curves = l
                .extra_curve_ids
                .iter()
                .zip(&l.extra_curves)
                .filter(|(id, _)| id.to_str().starts_with(&prefix))
                .map(|(id, c)| (id.clone(), c.clone()))
                .collect();
            EffectCopy {
                from: l.id.clone(),
                hidden: l.hidden_effects.bool_or(&name, false),
                settings: l.surface_effects.get(&name).cloned(),
                strength: match name.as_str() {
                    "Gaussian Blur" => l.blur,
                    "Glow" => l.glow,
                    "Drop Shadow" => l.shadow,
                    _ => 0.0,
                },
                curves,
                fixed: effect_slots(&name).into_iter().map(|s| (s, l.p[s].clone())).collect(),
                character_animation: if name == "Text-Animation" { l.character_animation.clone() } else { Object::new() },
                name,
            }
        })
        .collect()
}

impl EffectCopy {
    /// The same kept under the name `to`, one of the same effect's: its curves by that
    /// name, and what a layer's first of an effect has among the layer's own numbers and
    /// properties -- a glow's strength, a wipe's sliders -- with its settings where it is
    /// not the first.
    pub fn named(&self, to: &str) -> EffectCopy {
        let mut c = self.clone();
        if to == c.name {
            return c;
        }
        let (from, prefix) = (std::mem::replace(&mut c.name, to.to_string()), effect_curve_prefix(&self.name));
        for (id, _) in &mut c.curves {
            let own = id.to_str().strip_prefix(&prefix).map(|setting| settings::curve(to, setting));
            *id = own.unwrap_or_else(|| id.clone());
        }
        let mut kept = c.settings.as_ref().and_then(Json::as_object).cloned().unwrap_or_default();
        // The settings of its kind that the first keeps so, by where they lie.
        let kind = settings::kind_of(&from).to_string();
        for set in settings::of(&kind).iter().filter(|set| matches!(set.kind, settings::Kind::Strength(_))) {
            if from == kind {
                kept.insert(set.id, Json::Double(c.strength));
                c.strength = 0.0;
            } else if to == kind {
                c.strength = kept.get(set.id).map_or(0.0, |v| v.to_double(0.0));
                kept.remove(set.id);
            }
        }
        for (id, slot) in ["completion", "angle", "start", "feather"].into_iter().filter_map(|id| Some((id, crate::essential::legacy_slot(&kind, id)?))) {
            if from == kind {
                let Some((_, p)) = c.fixed.iter().find(|(s, _)| *s == slot) else { continue };
                if p.keys.is_empty() && p.expression.is_empty() {
                    kept.insert(id, Json::Double(p.base));
                } else {
                    c.curves.push((settings::curve(to, id), p.clone()));
                }
            } else if to == kind {
                let curve = settings::curve(to, id);
                let p = match c.curves.iter().position(|(own, _)| *own == curve) {
                    Some(at) => c.curves.remove(at).1,
                    None => kept.get(id).map_or_else(|| Layer::new().p[slot].clone(), |v| Property::with_base(v.to_double(0.0))),
                };
                kept.remove(id);
                c.fixed.push((slot, p));
            }
        }
        if from == kind {
            c.fixed.clear();
        }
        c.settings = (!kept.is_empty()).then_some(Json::Object(kept));
        c
    }
}

/// pasteEffectCopy: a copied effect put on a layer in place of its own of
/// that name -- on the layer it was copied from beside that, one more of it --;
/// Expression Controls added under names of their own. What it is kept as, none
/// where it cannot go (a Text Animation on a layer that is not text).
pub fn paste_effect_copy(l: &mut Layer, c: &EffectCopy) -> Option<String> {
    if c.name == "Text-Animation" && l.kind != "text" {
        return None;
    }
    if c.from == l.id && !l.id.is_empty() && effect_present(l, &c.name) {
        if let Some(to) = another_effect_name(l, &c.name) {
            put_effect_copy(l, &c.named(&to));
            return Some(to);
        }
    }
    put_effect_copy(l, c);
    Some(c.name.clone())
}

fn put_effect_copy(l: &mut Layer, c: &EffectCopy) {
    if c.name == "Expression Controls" {
        let list = c.settings.as_ref().and_then(Json::as_object).and_then(|o| o.get("controls")).and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default();
        for value in list {
            let copied = value.as_object().cloned().unwrap_or_default();
            let kind = copied.text("kind").to_string();
            let uid = Wtf8::from(new_id().to_str()[..8].to_string());
            let name = free_expression_control_name(l, &copied.text("name").to_str());
            for part in expression_control_parts(&kind) {
                let at = l.add_extra(&expression_control_curve(&uid, part), 0.0);
                let wanted = expression_control_curve(&copied.text("uid"), part);
                if let Some((_, curve)) = c.curves.iter().find(|(id, _)| *id == wanted) {
                    if let Some(slot) = l.at_mut(at) {
                        *slot = curve.clone();
                    }
                }
            }
            let mut controls = expression_controls(l);
            let items = copied.get("items").and_then(Json::as_array).unwrap_or(&[]).iter().map(|v| if let Json::String(s) = v { s.clone() } else { Wtf8::new() }).collect();
            controls.push(ExpressionControl { uid, name: Wtf8::from(name), kind: Wtf8::from(kind), layer: copied.text("layer"), items });
            set_expression_controls(l, &controls);
        }
        return;
    }
    remove_effect_curves(l, &c.name);
    for (id, curve) in &c.curves {
        let at = l.add_extra(id, 0.0);
        if let Some(slot) = l.at_mut(at) {
            *slot = curve.clone();
        }
    }
    for (s, curve) in &c.fixed {
        l.p[*s] = curve.clone();
    }
    match &c.settings {
        None => {
            l.surface_effects.remove(&c.name);
        }
        Some(v) => l.surface_effects.insert(&c.name, v.clone()),
    }
    match c.name.as_str() {
        "Gaussian Blur" => l.blur = c.strength,
        "Glow" => l.glow = c.strength,
        "Drop Shadow" => l.shadow = c.strength,
        "Text-Animation" => l.character_animation = c.character_animation.clone(),
        _ => {}
    }
    l.applied_effects.insert(&c.name, Json::Bool(true));
    if c.hidden {
        l.hidden_effects.insert(&c.name, Json::Bool(true));
    } else {
        l.hidden_effects.remove(&c.name);
    }
}

// ---- Pre-compose (main.cpp's groupSelectedLayers) -------------------------------------

/// "Pre-comp 1", 2 ...: the first not taken by a group.
pub fn free_group_name(scene: &Scene) -> String {
    (1..).map(|n| format!("Pre-comp {n}")).find(|name| !scene.layers.iter().any(|l| l.kind == "group" && l.name == name.as_str())).unwrap_or_default()
}

/// groupSelectedLayers: the layers `picked` (indices, of the group `active`)
/// put into a new group named `name`, which takes their place at the top of
/// them; with `leave_attributes`, their effects move onto the group. The
/// group's index.
pub fn group_layers(scene: &mut Scene, picked: &[usize], active: &Wtf8, name: &str, leave_attributes: bool) -> Option<usize> {
    let mut sel: Vec<usize> = picked.iter().copied().filter(|&i| i < scene.layers.len()).collect();
    sel.sort_unstable();
    sel.dedup();
    let first = *sel.first()?;
    let mut group = Layer::new();
    group.kind = Wtf8::from("group");
    group.name = Wtf8::from(name);
    group.named_by_hand = true;
    group.text = Wtf8::new();
    group.color = Color { valid: true, alpha: 0, red: 0, green: 0, blue: 0 };
    group.group_id = active.clone();
    group.shares_main_view = true;
    group.start = scene.layers[first].start;
    for &i in &sel {
        group.start = group.start.min(scene.layers[i].start);
    }
    group.duration = 0.0;
    for &i in &sel {
        let l = &scene.layers[i];
        group.duration = group.duration.max(l.start + l.duration - group.start);
    }
    group.source_duration_ms = group.duration * 1000.0 / f64::from(scene.fps.max(1));
    group.source_offset_ms = 0.0;
    if leave_attributes {
        for &i in &sel {
            let src = Arc::make_mut(&mut scene.layers[i]);
            if sel.len() == 1 {
                group.blur = src.blur;
                group.glow = src.glow;
                group.shadow = src.shadow;
                group.applied_effects = src.applied_effects.clone();
                group.hidden_effects = src.hidden_effects.clone();
                group.surface_effects = src.surface_effects.clone();
                group.effect_order = src.effect_order.clone();
            } else {
                if src.blur > 0.0 {
                    group.blur = src.blur;
                }
                if src.glow > 0.0 {
                    group.glow = src.glow;
                }
                if src.shadow > 0.0 {
                    group.shadow = src.shadow;
                }
                for m in src.applied_effects.members() {
                    if m.value.to_bool(false) {
                        let key = m.key.to_str().into_owned();
                        group.applied_effects.insert(&key, Json::Bool(true));
                        if !group.effect_order.iter().any(|e| e.to_text() == key.as_str()) {
                            group.effect_order.push(Json::String(m.key.clone()));
                        }
                    }
                }
                for m in src.hidden_effects.members() {
                    if m.value.to_bool(false) {
                        group.hidden_effects.insert(&m.key.to_str(), Json::Bool(true));
                    }
                }
                for m in src.surface_effects.members() {
                    group.surface_effects.insert(&m.key.to_str(), m.value.clone());
                }
            }
            move_effect_curves(src, &mut group);
            src.blur = 0.0;
            src.glow = 0.0;
            src.shadow = 0.0;
            src.applied_effects = Object::new();
            src.hidden_effects = Object::new();
            src.surface_effects = Object::new();
            src.effect_order.clear();
        }
    }
    group.structure_id = scene.layers[first].structure_id.clone();
    let id = group.id.clone();
    scene.layers.insert(first, Arc::new(group));
    for &i in &sel {
        Arc::make_mut(&mut scene.layers[i + 1]).group_id = id.clone();
    }
    scene.selected = first as i32;
    Some(first)
}

// ---- What a Python tool sends back (main.cpp's applyCommands) -----------------

/// applyCommands: the commands a Python tool gives back ({"commands": [...]})
/// put on the Main -- "add_text" (text, name, x, y), "set" and "keyframe"
/// (layer, property by its project name, value; a key's frame and easing).
/// All or none: the Main as it was when one cannot be done, and why.
pub fn apply_tool_commands(scene: &mut Scene, commands: &[Json]) -> Result<(), String> {
    if commands.len() > 1000 {
        return Err("Maximum 1000 tool commands".into());
    }
    let backup = scene.clone();
    let text_or = |o: &Object, key: &str, default: &str| match o.get(key) {
        Some(Json::String(t)) => t.clone(),
        _ => Wtf8::from(default),
    };
    let int_or = |o: &Object, key: &str, default: i64| match o.get(key) {
        Some(Json::Integer(i)) => *i,
        Some(Json::Double(d)) if d.fract() == 0.0 => *d as i64,
        _ => default,
    };
    let result = (|| {
        let nothing = Object::new();
        for entry in commands {
            let c = entry.as_object().unwrap_or(&nothing);
            match c.text("op").to_str().as_ref() {
                "add_text" => {
                    let mut l = Layer::new();
                    l.text = text_or(c, "text", "Text");
                    l.name = text_or(c, "name", "Python text");
                    l.p[slot::POSITION_X].base = c.get("x").map_or(f64::from(scene.width) / 2.0, |v| v.to_double(f64::from(scene.width) / 2.0));
                    l.p[slot::POSITION_Y].base = c.get("y").map_or(f64::from(scene.height) / 2.0, |v| v.to_double(f64::from(scene.height) / 2.0));
                    l.duration = f64::from(scene.frames);
                    scene.layers.push(Arc::new(l));
                    scene.selected = scene.layers.len() as i32 - 1;
                }
                op @ ("set" | "keyframe") => {
                    let index = int_or(c, "layer", i64::from(scene.selected));
                    let property = c.text("property");
                    let p = crate::project::PROPERTY_KEYS.iter().position(|k| property == *k);
                    let (Some(p), Ok(index)) = (p, usize::try_from(index)) else { return Err("Invalid layer/property".to_string()) };
                    if index >= scene.layers.len() {
                        return Err("Invalid layer/property".into());
                    }
                    let mut v = c.get("value").map_or(0.0, |v| v.to_double(0.0));
                    if p == slot::OPACITY {
                        v = v.clamp(0.0, 1.0);
                    }
                    let l = Arc::make_mut(&mut scene.layers[index]);
                    if op == "set" {
                        l.p[p].base = v;
                    } else {
                        let frame = c.get("frame").map_or(-1.0, |f| f.to_double(-1.0));
                        if frame < 0.0 || frame >= l.duration {
                            return Err("Invalid frame".into());
                        }
                        let ease = keys::ease_by_name(&text_or(c, "easing", "linear").to_str());
                        l.p[p].keys.edit(|list| {
                            keys::set(list, frame, v);
                            for k in list.keys_mut() {
                                if k.frame == frame {
                                    k.ease = ease;
                                }
                            }
                        });
                    }
                }
                _ => return Err("Unknown command".into()),
            }
            if scene.layers.len() > MAX_LAYERS_PER_COMPOSITION {
                return Err("Layer limit".into());
            }
        }
        Ok(())
    })();
    if result.is_err() {
        *scene = backup;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ready-made Text Animations that come in through depth put their
    /// letters there with Position Z, and are filed under In Depth.
    #[test]
    fn depth_text_animations_use_position_z() {
        let all = built_in_text_animation_presets();
        let deep: Vec<&Object> = all.iter().filter(|p| p.text("group").to_str() == "In Depth").collect();
        assert_eq!(deep.len(), 4);
        for p in deep {
            let z = p.get("settings").and_then(Json::as_object).and_then(|s| s.get("positionZ")).map_or(0.0, |v| v.to_double(0.0));
            assert!(z.abs() >= 600.0, "{} keeps its letters in depth: {z}", p.text("name"));
        }
        let names: std::collections::HashSet<String> = all.iter().map(|p| p.text("name").to_string()).collect();
        assert_eq!(names.len(), all.len(), "every name once");
    }

    /// A position's dimensions are keyed together until they are separated; the rotations of a
    /// layer in depth each for itself, also where a file says otherwise.
    #[test]
    fn a_rotation_is_keyed_by_itself_and_a_position_whole() {
        let mut scene = Scene::default();
        add_layer(&mut scene, "rect", &Wtf8::new());
        let l = Arc::make_mut(&mut scene.layers[0]);
        l.three_d = true;
        l.separate_rotation = false;
        let axes = |scene: &Scene, list: [usize; 3]| list.map(|p| scene.layers[0].p[p].keys.len());
        let (turns, places) = ([slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION], [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]);
        for p in [slot::ROTATION_Y, slot::POSITION_Y] {
            set_animated(&mut scene, 0, p, 5.0, 1.0, true);
            set_property(&mut scene, 0, p, 9.0, 2.0);
        }
        // (Y's key at 9 is one for the whole position.)
        assert_eq!((axes(&scene, turns), axes(&scene, places)), ([0, 2, 0], [1, 2, 1]));
        assert_eq!(dimensions_with(&scene.layers[0], slot::ROTATION_X), [slot::ROTATION_X]);
        assert_eq!(dimensions_with(&scene.layers[0], slot::POSITION_X), places);
        set_property(&mut scene, 0, slot::POSITION_X, 20.0, 3.0);
        set_property(&mut scene, 0, slot::ROTATION_X, 20.0, 3.0);
        assert_eq!((axes(&scene, turns), axes(&scene, places)), ([0, 2, 0], [2, 3, 2]));
    }

    /// An Orientation's angles are one value: keyed together with what they are at that frame on
    /// the shortest way, once around and no more; also a stacked transform's.
    #[test]
    fn an_orientation_is_keyed_whole_and_goes_once_around() {
        let mut scene = Scene::default();
        add_layer(&mut scene, "rect", &Wtf8::new());
        let l = Arc::make_mut(&mut scene.layers[0]);
        l.three_d = true;
        let id = add_additional_transform(l, "");
        let stacked = ["OrientationX", "OrientationY", "OrientationZ"].map(|n| l.find_extra(&crate::project::transform_curve(&id, n)).unwrap());
        for own in [orientation::SLOTS, stacked] {
            let keys = |scene: &Scene| own.map(|p| scene.layers[0].at(p).unwrap().keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>());
            set_property(&mut scene, 0, own[1], 0.0, -10.0);
            assert_eq!(scene.layers[0].at(own[1]).unwrap().base, 350.0);
            for (k, p) in own.into_iter().enumerate() {
                set_animated(&mut scene, 0, p, 0.0, [0.0, 350.0, 0.0][k], true);
            }
            // Its keys' numbers go on from one another; what it is is once around.
            set_property(&mut scene, 0, own[1], 20.0, 10.0);
            assert_eq!(keys(&scene), [vec![(0.0, 0.0), (20.0, 0.0)], vec![(0.0, 350.0), (20.0, 370.0)], vec![(0.0, 0.0), (20.0, 0.0)]]);
            let angle = |scene: &Scene, t: f64| own.map(|p| scene.layers[0].keyed_at(p, t));
            assert_eq!((angle(&scene, 0.0), angle(&scene, 20.0)), ([0.0, 350.0, 0.0], [0.0, 10.0, 0.0]));
            // In between X is set, and Y stays where it is on its way there: at nought.
            set_property(&mut scene, 0, own[0], 10.0, 30.0);
            let now = keys(&scene);
            assert_eq!((now[0][1], now[2][1]), ((10.0, 30.0), (10.0, 0.0)));
            assert!(now[1].len() == 3 && now[1][1].0 == 10.0 && (now[1][1].1 - 360.0).abs() < 1e-6, "{:?}", now[1]);
            // The first of them turned past nought, and that between them gone again.
            set_property(&mut scene, 0, own[1], 0.0, 100.0);
            let picked: Vec<_> = own.into_iter().map(|p| (0, p, 1)).collect();
            assert!(delete_keys(&mut scene, &picked));
            assert_eq!(keys(&scene)[1], [(0.0, 100.0), (20.0, 10.0)]);
            let one: Vec<_> = own.into_iter().flat_map(|p| [(0, p, 0), (0, p, 1)]).collect();
            assert!(delete_keys(&mut scene, &one));
            assert_eq!(own.map(|p| scene.layers[0].at(p).unwrap().base), [0.0, 100.0, 0.0]);
        }
    }

    /// The Wiggler and the Smoother leave an Orientation's keys together, over nought as anywhere.
    #[test]
    fn an_orientation_is_wiggled_and_smoothed_whole() {
        let mut scene = Scene { fps: 30, frames: 90, ..Scene::default() };
        add_layer(&mut scene, "rect", &Wtf8::new());
        Arc::make_mut(&mut scene.layers[0]).three_d = true;
        for (p, v) in orientation::SLOTS.into_iter().zip([0.0, 340.0, 0.0]) {
            set_animated(&mut scene, 0, p, 0.0, v, true);
        }
        set_property(&mut scene, 0, slot::ORIENTATION_Y, 40.0, 20.0);
        let picks = |scene: &Scene| orientation::SLOTS.into_iter().flat_map(|p| (0..scene.layers[0].p[p].keys.len()).map(move |k| (0, p, k))).collect::<BTreeSet<Pick>>();
        let frames = |scene: &Scene| orientation::SLOTS.map(|p| scene.layers[0].p[p].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>());
        let all = picks(&scene);
        wiggle_keys(&mut scene, &all, 6.0, 0.5, true, 7).unwrap();
        let wiggled = frames(&scene);
        assert!(wiggled[0].len() > 5 && wiggled.iter().all(|f| *f == wiggled[0]), "{wiggled:?}");
        for (t, y) in [(10.0, 350.0), (20.0, 0.0), (30.0, 10.0)] {
            let now = scene.layers[0].keyed_at(slot::ORIENTATION_Y, t);
            assert!(orientation::shortest(y, now).abs() < 1.5, "{t}: {now}");
        }
        let all = picks(&scene);
        smooth_keys(&mut scene, &all, 2.0);
        let smoothed = frames(&scene);
        assert!(smoothed[0].len() < wiggled[0].len() && smoothed.iter().all(|f| *f == smoothed[0]), "{smoothed:?}");
        for (t, y) in [(10.0, 350.0), (20.0, 0.0), (30.0, 10.0)] {
            let now = scene.layers[0].keyed_at(slot::ORIENTATION_Y, t);
            assert!(orientation::shortest(y, now).abs() < 3.5, "{t}: {now}");
        }
    }

    /// A layer with hundreds of keyed settings opens again as it was saved.
    #[test]
    fn a_layer_with_very_many_keyed_settings_opens_again() {
        let mut s = Scene { frames: 100, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "rect".into();
        for n in 0..1200 {
            let at = l.add_extra(&Wtf8::from(format!("Effect {n}/color.r")), 0.0);
            l.at_mut(at).unwrap().keys.edit(|list| crate::keys::set(list, 1.0, 0.5));
        }
        s.layers.push(Arc::new(l));
        let back = crate::project::read_project(&crate::project::write_project(&s, true)).expect("opens");
        assert_eq!(back.layers[0].extra_curves.len(), 1200);
    }

    /// The effects moved onto a group take their keys along, their frames
    /// counted from the group's start; an effect taken off leaves nothing.
    #[test]
    fn effects_moved_onto_a_group_take_their_keys_along() {
        let mut s = Scene { frames: 100, ..Scene::default() };
        for (start, strength) in [(0.0, 0.0), (20.0, 4.0)] {
            let mut l = Layer::new();
            l.kind = "rect".into();
            l.id = Wtf8::from(format!("l{start}"));
            (l.start, l.duration, l.glow) = (start, 50.0, strength);
            s.layers.push(Arc::new(l));
        }
        let l = Arc::make_mut(&mut s.layers[1]);
        let at = l.add_extra(&Wtf8::from("Glow/@opacity"), 100.0);
        l.at_mut(at).unwrap().keys.edit(|list| crate::keys::set(list, 5.0, 30.0));
        let g = group_layers(&mut s, &[0, 1], &Wtf8::new(), "Box", true).unwrap();
        let curve = |l: &Layer| l.find_extra(&Wtf8::from("Glow/@opacity")).and_then(|c| l.at(c)).map(|p| p.keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>());
        assert_eq!((s.layers[g].start, s.layers[g].glow, curve(&s.layers[g])), (0.0, 4.0, Some(vec![25.0])));
        assert!(s.layers.iter().enumerate().all(|(i, l)| i == g || curve(l).is_none()));
        let group = Arc::make_mut(&mut s.layers[g]);
        remove_effect(group, "Glow");
        assert!(!effect_present(group, "Glow") && group.extra_curve_ids.is_empty());
    }

    /// A locked scale taken through nought to its mirror image and back:
    /// every axis comes with it, in the proportion it was in -- also from
    /// axes a lock had left at nought before (the owner's 0 x -57 x 0).
    #[test]
    fn a_locked_scale_goes_through_nought_and_back() {
        let at = |l: &Layer, q: usize| l.p[q].keyed_at(0.0);
        let set = |l: &mut Layer, p: usize, v: f64| {
            let axes = locked_scale_axes(l, p);
            for (q, value) in locked_scale_step(l, &axes, p, v, 0.0) {
                l.p[q].base = value;
            }
        };
        let mut l = Layer::new();
        l.three_d = true;
        l.lock_scale = true;
        for (q, v) in [(slot::SCALE_X, 1.0), (slot::SCALE_Y, 0.5), (slot::SCALE_Z, 2.0)] {
            l.p[q].base = v;
        }
        l.scale_ratio = 0.5;
        // Y dragged down to nought, past it, and back up.
        for y in [0.25, 0.0, -0.3, 0.0, 0.4] {
            set(&mut l, slot::SCALE_Y, y);
            let want = [y * 2.0, y, y * 4.0];
            let got = [at(&l, slot::SCALE_X), at(&l, slot::SCALE_Y), at(&l, slot::SCALE_Z)];
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9), "Y at {y}: {got:?}, not {want:?}");
        }
        // X dragged the same way.
        for x in [0.0, -1.0, 0.5] {
            set(&mut l, slot::SCALE_X, x);
            let got = [at(&l, slot::SCALE_X), at(&l, slot::SCALE_Y), at(&l, slot::SCALE_Z)];
            assert!((got[1] - x * 0.5).abs() < 1e-9 && (got[2] - x * 2.0).abs() < 1e-9, "X at {x}: {got:?}");
        }
        // Left at nought by the old lock, with nothing remembered: they follow
        // again, Y in the lock's ratio and Z as one.
        let mut stuck = Layer::new();
        stuck.three_d = true;
        stuck.lock_scale = true;
        stuck.scale_ratio = 1.0;
        for (q, v) in [(slot::SCALE_X, 0.0), (slot::SCALE_Y, -0.57), (slot::SCALE_Z, 0.0)] {
            stuck.p[q].base = v;
        }
        set(&mut stuck, slot::SCALE_Y, 0.8);
        assert_eq!([at(&stuck, slot::SCALE_X), at(&stuck, slot::SCALE_Y), at(&stuck, slot::SCALE_Z)], [0.8, 0.8, 0.8]);
        // Never a nought ratio from a nought base.
        let mut keyed = Layer::new();
        keyed.three_d = true;
        keyed.lock_scale = true;
        keyed.p[slot::SCALE_X].base = 1.0;
        assert_eq!(locked_scale_ratio(&keyed, slot::SCALE_X, slot::SCALE_Z), 1.0);
        keyed.p[slot::SCALE_Z].base = 3.0;
        assert_eq!(locked_scale_ratio(&keyed, slot::SCALE_X, slot::SCALE_Z), 3.0);
    }

    /// Line Up in Time on every second marker, each lasting until the next
    /// starts, as the Qt program does it; and the shutter's moments.
    #[test]
    fn line_up_on_every_other_marker_and_the_shutter() {
        let mut layers: Vec<Arc<Layer>> = (0..3)
            .map(|_| {
                let mut l = Layer::new();
                l.duration = 100.0;
                Arc::new(l)
            })
            .collect();
        let markers: Vec<crate::project::Marker> = [0.0, 10.0, 20.0, 30.0, 40.0, 50.0].iter().map(|&frame| crate::project::Marker { frame, ..Default::default() }).collect();
        let settings = LineUpSettings { on_markers: true, every: 2, fill: true, ..Default::default() };
        assert_eq!(line_up_in_time(&mut layers, &[0, 1, 2], &markers, &settings), 3);
        assert_eq!(layers.iter().map(|l| (l.start, l.duration)).collect::<Vec<_>>(), [(0.0, 20.0), (20.0, 20.0), (40.0, 100.0)]);

        let mut scene = crate::project::Scene::default();
        assert_eq!(scene.shutter_moment(10.0, 3, 8), 10.0 + ((3.0 + 0.5) / 8.0 - 0.5) * 0.5);
        scene.set_shutter(360.0, 0.0);
        assert_eq!((scene.shutter(), scene.shutter_opens(), scene.shutter_closes()), ((360.0, 0.0), 0.0, 1.0));
        scene.set_shutter(180.0, -90.0);
        assert!(scene.extra.get("shutter").is_none());
    }

    /// layer("Old") and layer('Old') follow a rename, a chain of renames
    /// moving each once; a name some layer still answers to stays.
    #[test]
    fn expressions_follow_a_renamed_layer() {
        let named = |name: &str, expression: &str| {
            let mut l = Layer::new();
            l.name = name.into();
            if !expression.is_empty() {
                set_expression_text(&mut l.p[slot::OPACITY], expression);
            }
            Arc::new(l)
        };
        let mut scene = crate::project::Scene::default();
        scene.layers = vec![
            named("Shot 2", r#"thisComp.layer( 'Shot 1' ).x + layer("Shot 2").y + layer("Kept").x"#),
            named("Shot 3", ""),
            named("Kept", ""),
        ];
        let names = [("Shot 1".into(), "Shot 2".into()), ("Shot 2".into(), "Shot \"3\"".into()), ("Kept".into(), "Gone".into())];
        // "Shot 2" and "Kept" are still answered to, so only Shot 1 is followed.
        assert_eq!(follow_layer_renames(&mut scene, &names), 1);
        let text = String::from_utf16_lossy(scene.layers[0].p[slot::OPACITY].expression.text());
        assert_eq!(text, r#"thisComp.layer("Shot 2").x + layer("Shot 2").y + layer("Kept").x"#);
        Arc::make_mut(&mut scene.layers[0]).name = "First".into();
        let names = [("Shot 2".into(), "Shot \"3\"".into())];
        assert_eq!(follow_layer_renames(&mut scene, &names), 1);
        let text = String::from_utf16_lossy(scene.layers[0].p[slot::OPACITY].expression.text());
        assert_eq!(text, r#"thisComp.layer("Shot \"3\"").x + layer("Shot \"3\"").y + layer("Kept").x"#);
    }

    /// Cutting away a layer's opening moves its markers back with it (they
    /// count from its start); footage keeps them, its offset moving instead.
    #[test]
    fn dropping_an_opening_holds_the_markers_where_they_were() {
        let mut l = Layer::new();
        l.start = 10.0;
        l.duration = 40.0;
        let mut m = Object::new();
        m.insert("frame", Json::Integer(25));
        l.extra.insert("markers", Json::Array(vec![Json::Object(m)]));
        drop_opening(&mut l, 5.0, 30);
        assert_eq!((l.start, l.duration), (15.0, 35.0));
        let frame = l.extra.get("markers").and_then(Json::as_array).and_then(|a| a[0].as_object()).map(|o| o.double_or("frame", -1.0));
        assert_eq!(frame, Some(20.0));
        l.source_duration_ms = 5000.0;
        drop_opening(&mut l, 3.0, 30);
        assert!((l.source_offset_ms - 100.0).abs() < 1e-9);
        let frame = l.extra.get("markers").and_then(Json::as_array).and_then(|a| a[0].as_object()).map(|o| o.double_or("frame", -1.0));
        assert_eq!(frame, Some(20.0), "footage keeps its markers");
    }

    /// A Python tool's commands: a text added, a value set, a key put in --
    /// and a list with one wrong command changing nothing.
    #[test]
    fn a_tools_commands_applied() {
        let mut scene = Scene::default();
        scene.frames = 60;
        let doc = crate::json::parse(br#"[{"op": "add_text", "text": "Hi", "x": 10},
            {"op": "set", "property": "opacity", "value": 3},
            {"op": "keyframe", "property": "positionY", "frame": 12, "value": 40, "easing": "easeIn"}]"#);
        let Json::Array(commands) = Json::read(&doc, doc.root()) else { panic!("an array") };
        apply_tool_commands(&mut scene, &commands).expect("applied");
        let l = &scene.layers[0];
        assert_eq!((l.text.to_string().as_str(), l.p[slot::POSITION_X].base, l.p[slot::OPACITY].base), ("Hi", 10.0, 1.0));
        let key = l.p[slot::POSITION_Y].keys.keys()[0].clone();
        assert_eq!((key.frame, key.value, key.ease.kind), (12.0, 40.0, keys::KIND_EASE_IN));
        let doc = crate::json::parse(br#"[{"op": "add_text"}, {"op": "explode"}]"#);
        let Json::Array(wrong) = Json::read(&doc, doc.root()) else { panic!("an array") };
        assert_eq!(apply_tool_commands(&mut scene, &wrong), Err("Unknown command".to_string()));
        assert_eq!(scene.layers.len(), 1);
    }

    fn main_of(n: usize) -> Scene {
        let mut s = Scene::default();
        for _ in 0..n {
            add_layer(&mut s, "text", &Wtf8::new());
        }
        s
    }

    #[test]
    fn new_layers_on_top() {
        let mut s = Scene::default();
        assert_eq!(add_layer(&mut s, "rect", &Wtf8::new()), Some(0));
        assert_eq!(add_layer(&mut s, "camera", &Wtf8::new()), Some(0));
        assert_eq!(s.layers[0].name.to_str(), "Camera 2");
        assert_eq!(s.layers[1].kind.to_str(), "shape");
        assert_eq!(s.layers[1].shape_kind.to_str(), "rect");
        assert!(s.layers[0].three_d);
    }

    #[test]
    fn split_and_trim() {
        let mut s = main_of(1);
        s.frame = 30.0;
        let tail = split_layer(&mut s, 0, 30.0).expect("split");
        assert_eq!(s.layers.len(), 2);
        assert_eq!(tail, 0);
        assert_eq!(s.layers[0].start, 30.0);
        assert_eq!(s.layers[1].duration, 30.0);
        assert_ne!(s.layers[0].id, s.layers[1].id);
        s.frame = 50.0;
        assert!(trim_to_playhead(&mut s, &[0], false));
        assert_eq!(s.layers[0].duration, 21.0);
    }

    #[test]
    fn keys_set_toggled_and_moved() {
        let mut s = main_of(1);
        set_animated(&mut s, 0, slot::OPACITY, 10.0, 1.0, true);
        set_property(&mut s, 0, slot::OPACITY, 40.0, 0.5);
        assert_eq!(s.layers[0].p[slot::OPACITY].keys.len(), 2);
        move_keys(&mut s, &[(0, slot::OPACITY, 1)], 5.0);
        assert_eq!(s.layers[0].p[slot::OPACITY].keys.keys()[1].frame, 45.0);
        toggle_key(&mut s, 0, slot::OPACITY, 10.0, 1.0);
        assert_eq!(s.layers[0].p[slot::OPACITY].keys.len(), 1);
        assert!(delete_keys(&mut s, &[(0, slot::OPACITY, 0)]));
        assert!(s.layers[0].p[slot::OPACITY].keys.is_empty());
        assert_eq!(s.layers[0].p[slot::OPACITY].base, 0.5);
    }

    #[test]
    fn eased_held_marked_and_ranged() {
        let mut s = main_of(1);
        for (t, v) in [(0.0, 0.0), (10.0, 1.0), (20.0, 0.5)] {
            set_animated(&mut s, 0, slot::OPACITY, t, v, true);
            set_property(&mut s, 0, slot::OPACITY, t, v);
        }
        assert!(ease_keys(&mut s, &[(0, slot::OPACITY, 1)], keys::KIND_EASE_IN_OUT));
        let ks = s.layers[0].p[slot::OPACITY].keys.keys().to_vec();
        // The key picked and the one before it leave eased; the last has no segment.
        assert_eq!(ks[0].ease.kind, keys::KIND_EASE_IN_OUT);
        assert_eq!(ks[1].ease.kind, keys::KIND_EASE_IN_OUT);
        assert!(toggle_hold(&mut s, &[(0, slot::OPACITY, 0)]));
        assert_eq!(s.layers[0].p[slot::OPACITY].keys.keys()[0].ease.kind, keys::KIND_HOLD);
        assert!(toggle_hold(&mut s, &[(0, slot::OPACITY, 0)]));
        assert_eq!(s.layers[0].p[slot::OPACITY].keys.keys()[0].ease.kind, keys::KIND_LINEAR);
        s.frame = 12.4;
        assert!(add_marker(&mut s));
        assert!(!add_marker(&mut s));
        assert_eq!(s.markers[0].frame, 12.0);
        s.frame = 30.0;
        set_play_range(&mut s, true);
        s.frame = 60.0;
        set_play_range(&mut s, false);
        assert_eq!((s.play_start, s.play_end), (30, 60));
    }

    #[test]
    fn a_child_stays_where_it_is_and_follows() {
        use crate::project::frame::Frames;
        let mut s = main_of(2);
        set_property(&mut s, 0, slot::POSITION_X, 0.0, 100.0);
        set_property(&mut s, 0, slot::ROTATION, 0.0, 30.0);
        set_property(&mut s, 1, slot::POSITION_X, 0.0, 300.0);
        let before = Frames::new(&s).world_transform(1, 0.0).map(10.0, 20.0);
        assert!(set_layer_parent(&mut s, 1, Some(0)));
        assert!(!set_layer_parent(&mut s, 0, Some(1)), "no loops");
        let after = Frames::new(&s).world_transform(1, 0.0).map(10.0, 20.0);
        assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6, "{before:?} {after:?}");
        set_property(&mut s, 0, slot::ROTATION, 0.0, 0.0);
        set_property(&mut s, 0, slot::POSITION_X, 0.0, 150.0);
        let moved = Frames::new(&s).world_transform(1, 0.0).map(0.0, 0.0);
        assert!(set_layer_parent(&mut s, 1, None));
        let free = Frames::new(&s).world_transform(1, 0.0).map(0.0, 0.0);
        assert!((moved.0 - free.0).abs() < 1e-6 && (moved.1 - free.1).abs() < 1e-6, "unparented, it stays too");
    }

    #[test]
    fn duplicated_with_ids_of_their_own() {
        let mut s = main_of(2);
        let made = duplicate_layers(&mut s, &[1]);
        assert_eq!(made, vec![1]);
        assert_eq!(s.layers.len(), 3);
        assert_ne!(s.layers[1].id, s.layers[2].id);
        assert!(delete_layers(&mut s, &[0, 1]));
        assert_eq!(s.layers.len(), 1);
    }

    #[test]
    fn layers_pre_composed() {
        let mut s = Scene::default();
        for (start, duration) in [(10.0, 50.0), (0.0, 20.0), (30.0, 100.0)] {
            let mut l = Layer::new();
            l.start = start;
            l.duration = duration;
            l.glow = 4.0;
            s.layers.push(Arc::new(l));
        }
        let name = free_group_name(&s);
        assert_eq!(name, "Pre-comp 1");
        let at = group_layers(&mut s, &[2, 0], &Wtf8::new(), &name, true).unwrap();
        assert_eq!(at, 0);
        assert_eq!(s.layers.len(), 4);
        let g = &s.layers[0];
        assert_eq!((g.kind.to_string().as_str(), g.start, g.duration, g.glow), ("group", 10.0, 120.0, 4.0));
        assert_eq!(s.layers[1].group_id, g.id);
        assert_eq!(s.layers[3].group_id, g.id);
        assert!(s.layers[2].group_id.is_empty());
        assert_eq!((s.layers[1].glow, s.layers[2].glow), (0.0, 4.0));
        assert_eq!(free_group_name(&s), "Pre-comp 2");
    }

    /// The Wiggler fills picked keys' span with keys off the line; the
    /// Smoother takes out what the line does not need.
    #[test]
    fn wiggled_and_smoothed() {
        let mut s = main_of(1);
        let o = slot::OPACITY;
        Arc::make_mut(&mut s.layers[0]).p[o].keys.edit(|list| {
            keys::set(list, 0.0, 0.0);
            keys::set(list, 30.0, 1.0);
        });
        let picks: BTreeSet<Pick> = [(0, o, 0), (0, o, 1)].into();
        // Five a second at 30 fps: at 6, 12, 18 and 24, each within 0.1 of the line.
        assert_eq!(wiggle_keys(&mut s, &picks, 5.0, 0.1, false, 7), Ok(4));
        let keyed = s.layers[0].p[o].keys.keys().to_vec();
        assert_eq!(keyed.iter().map(|k| k.frame).collect::<Vec<_>>(), vec![0.0, 6.0, 12.0, 18.0, 24.0, 30.0]);
        assert!(keyed[1..5].iter().all(|k| (k.value - k.frame / 30.0).abs() <= 0.1 + 1e-9));
        assert!(keyed[1..5].iter().any(|k| (k.value - k.frame / 30.0).abs() > 1e-6), "a shake");
        assert!(wiggle_keys(&mut s, &BTreeSet::from([(0, o, 0)]), 5.0, 0.1, false, 7).is_err());
        // The Smoother with room to spare takes them out again; with none, none.
        let all: BTreeSet<Pick> = (0..6).map(|k| (0, o, k)).collect();
        let mut kept = s.clone();
        assert_eq!(smooth_keys(&mut kept, &all, 0.0), 0);
        assert_eq!(smooth_keys(&mut s, &all, 1.0), 4);
        assert_eq!(s.layers[0].p[o].keys.keys().len(), 2);
    }

    /// Picked keys moved a frame on, stretched, turned round, copied and
    /// pasted at the playhead, as the timeline and Edit menu do it.
    #[test]
    fn picked_keys_moved_stretched_turned_copied() {
        let mut s = main_of(1);
        let o = slot::OPACITY;
        {
            let l = Arc::make_mut(&mut s.layers[0]);
            l.start = 10.0;
            l.p[o].keys.edit(|list| {
                keys::set(list, 0.0, 0.0);
                keys::set(list, 10.0, 0.5);
                keys::set(list, 20.0, 1.0);
            });
        }
        let frames = |s: &Scene| s.layers[0].p[o].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>();
        let values = |s: &Scene| s.layers[0].p[o].keys.keys().iter().map(|k| k.value).collect::<Vec<_>>();
        let middle: BTreeSet<Pick> = [(0, o, 1)].into();
        assert_eq!(nudge_keys(&mut s, &middle, 1.0), Ok(middle.clone()));
        assert_eq!(frames(&s), vec![0.0, 11.0, 20.0]);
        assert!(nudge_keys(&mut s, &middle, 9.0).is_err(), "onto the key at 20");
        let all: BTreeSet<Pick> = [(0, o, 0), (0, o, 1), (0, o, 2)].into();
        // Twice as far from the first: Main frames 10, 21, 30 to 10, 32, 50.
        let (n, picked) = stretch_keys(&mut s, &all, 2.0).expect("stretched");
        assert_eq!((n, picked.len()), (3, 3));
        assert_eq!(frames(&s), vec![0.0, 22.0, 40.0]);
        let (turned, _) = reverse_keys(&mut s, &all).expect("turned");
        assert_eq!(turned, 1);
        assert_eq!(frames(&s), vec![0.0, 18.0, 40.0]);
        assert_eq!(values(&s), vec![1.0, 0.5, 0.0]);
        let two: BTreeSet<Pick> = [(0, o, 0), (0, o, 1)].into();
        let clip = copy_keys(&s, &two, &|_, _, _| Vec::new()).expect("copied");
        assert_eq!((clip.first, clip.keys.len()), (10.0, 2));
        let (n, picked) = paste_keys(&mut s, &clip, &[0], 100.0, None);
        assert_eq!(n, 2);
        assert_eq!(frames(&s), vec![0.0, 18.0, 40.0, 90.0, 108.0]);
        assert_eq!(picked, [(0, o, 3), (0, o, 4)].into());
    }

    #[test]
    fn path_keys_paste_with_their_outlines() {
        let mut s = main_of(2);
        for l in &mut s.layers {
            Arc::make_mut(l).kind = "shape".into();
        }
        let curve = Arc::make_mut(&mut s.layers[0]).add_extra(&Wtf8::from("Shape/path".to_string()), 0.0);
        if let Some(p) = Arc::make_mut(&mut s.layers[0]).at_mut(curve) {
            p.keys.edit(|list| {
                keys::set(list, 0.0, 0.0);
                keys::set(list, 10.0, 1.0);
            });
        }
        let picks: BTreeSet<Pick> = [(0, curve, 0), (0, curve, 1)].into();
        let clip = copy_keys(&s, &picks, &|_, _, t| vec![Json::Double(t)]).expect("copied");
        // The other shape has no Path curve yet: it is made.
        let from = s.layers[0].start;
        let (n, _) = paste_keys(&mut s, &clip, &[1], from, None);
        assert_eq!(n, 2);
        let l = &s.layers[1];
        let outlines = l.extra.get("pathOutlines").and_then(Json::as_array).expect("outlines");
        assert_eq!(outlines.len(), 2);
        assert_eq!(l.shape_points, vec![Json::Double(10.0)]);
        let made = l.find_extra(&Wtf8::from("Shape/path".to_string())).expect("curve");
        let values: Vec<f64> = l.at(made).expect("curve").keys.keys().iter().map(|k| k.value).collect();
        assert_eq!(values, vec![0.0, 1.0]);
    }

    /// The Main's time: frames typed, the next marker or key, markers taken
    /// away, a Play Range set from layers, lifted, extracted, trimmed to.
    #[test]
    fn main_time_commands() {
        assert_eq!(typed_frame("120", 30, 0.0), Some(120.0));
        assert_eq!(typed_frame("0:04:00", 30, 0.0), Some(120.0));
        assert_eq!(typed_frame("1:00:00:00", 30, 0.0), Some(108000.0));
        assert_eq!(typed_frame("+12", 30, 10.0), Some(22.0));
        assert_eq!(typed_frame("-1:00", 30, 100.0), Some(70.0));
        assert_eq!(typed_frame("abc", 30, 0.0), None);
        let mut s = main_of(2);
        s.markers = vec![
            crate::project::Marker { frame: 10.0, label: Wtf8::new(), beat: true, ..Default::default() },
            crate::project::Marker { frame: 50.0, label: Wtf8::new(), beat: false, ..Default::default() },
        ];
        s.frame = 20.0;
        assert_eq!((next_marker(&s, 1), next_marker(&s, -1)), (Some(50.0), Some(10.0)));
        Arc::make_mut(&mut s.layers[1]).p[slot::OPACITY].keys.edit(|list| keys::set(list, 30.0, 1.0));
        assert_eq!(next_key_or_marker(&s, &[1], 1), Some(30.0));
        assert_eq!(next_key_or_marker(&s, &[1], -1), Some(10.0));
        assert!(remove_markers(&mut s, true));
        assert_eq!(s.markers.len(), 1);
        // Layers 0 to 60 and 40 to 100: a range over the second.
        Arc::make_mut(&mut s.layers[0]).duration = 60.0;
        let l = Arc::make_mut(&mut s.layers[1]);
        l.start = 40.0;
        l.duration = 60.0;
        assert_eq!(play_range_to_layers(&mut s, &[1]), Ok((40, 99)));
        // Lifted from 40 to 59 (the range made 40..59): the first layer cut short.
        s.play_end = 59;
        let mut lifted = s.clone();
        lift_play_range(&mut lifted, &[], &Wtf8::new(), false).expect("lifted");
        assert_eq!(lifted.layers.iter().map(|l| (l.start, l.duration)).collect::<Vec<_>>(), vec![(0.0, 40.0), (60.0, 40.0)]);
        let mut extracted = s.clone();
        extract_check(&mut extracted);
        let mut trimmed = s.clone();
        trim_main_to_play_range(&mut trimmed).expect("trimmed");
        assert_eq!((trimmed.frames, trimmed.layers[1].start), (20, 0.0));
        assert!(!trimmed.has_play_range());
    }

    fn extract_check(s: &mut Scene) {
        lift_play_range(s, &[], &Wtf8::new(), true).expect("extracted");
        // What followed the range moved 20 frames earlier: the second layer's rest.
        assert_eq!(s.layers.iter().map(|l| (l.start, l.duration)).collect::<Vec<_>>(), vec![(0.0, 40.0), (40.0, 40.0)]);
    }

    /// Layers put into a Layer Struktur, the neighbours of one, one taken
    /// out, the Struktur dissolved; others hidden and shown; one flipped.
    #[test]
    fn layer_strukturs_and_neighbours() {
        let mut s = main_of(4);
        let main = Wtf8::new();
        let (id, name) = wrap_in_structure(&mut s, &[1, 2], &main).expect("wrapped");
        assert_eq!(name.to_str(), "Layer Struktur 1");
        let st = s.layers.iter().position(|l| l.id == id).expect("there");
        assert_eq!(st, 1);
        assert_eq!(structure_contents(&s, st), vec![2, 3]);
        assert_eq!(outermost_layers(&s, &[st, 2]), vec![st]);
        assert_eq!(neighbour_layer(&s, &main, Some(0), 1), Ok(1));
        assert!(neighbour_layer(&s, &main, Some(0), -1).is_err());
        let out = take_out_of_structure(&mut s, &[2]);
        assert_eq!(out.len(), 1);
        let moved = s.layers.iter().position(|l| l.id == out[0]).expect("still there");
        assert!(s.layers[moved].structure_id.is_empty());
        assert_eq!(moved, 3, "straight under what the Struktur still holds");
        let st = s.layers.iter().position(|l| l.id == id).expect("there");
        let (n, kept) = dissolve_structures(&mut s, &[st]).expect("dissolved");
        assert_eq!((n, kept.len(), s.layers.len()), (1, 1, 4));
        assert!(s.layers.iter().all(|l| l.structure_id.is_empty()));
        assert_eq!(hide_other_layers(&mut s, &[0], &main), 3);
        assert_eq!(show_all_layers(&mut s, &main), 3);
        let before = s.layers[0].p[slot::SCALE_X].base;
        assert_eq!(flip_layers(&mut s, &[0], true), 1);
        assert_eq!(s.layers[0].p[slot::SCALE_X].base, -before);
    }

    /// A layer twice as long, held at its end; three layers one after
    /// another, each overlapping the last by ten frames with a cross-fade.
    #[test]
    fn stretched_and_sequenced() {
        let mut s = main_of(3);
        for (i, l) in s.layers.iter_mut().enumerate() {
            let l = Arc::make_mut(l);
            l.start = 10.0 * i as f64;
            l.duration = 30.0;
        }
        Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION].keys.edit(|list| {
            keys::set(list, 0.0, 0.0);
            keys::set(list, 10.0, 90.0);
        });
        let mut stretched = s.clone();
        assert_eq!(time_stretch_layers(&mut stretched, &[0], 2.0, 2), 1);
        let l = &stretched.layers[0];
        assert_eq!((l.start, l.duration), (-30.0, 60.0));
        assert_eq!(l.p[slot::ROTATION].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>(), vec![0.0, 20.0]);
        let o = SequenceOptions { overlap: 10, transition: 2, ..SequenceOptions::default() };
        assert_eq!(sequence_layers(&mut s, &[0, 1, 2], &o), 3);
        assert_eq!(s.layers.iter().map(|l| l.start).collect::<Vec<_>>(), vec![0.0, 20.0, 40.0]);
        // The first fades out over the frames it shares with the second, which fades in.
        let out = s.layers[0].p[slot::OPACITY].keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>();
        assert_eq!(out, vec![(20.0, 1.0), (29.0, 0.0)]);
        let inn = s.layers[1].p[slot::OPACITY].keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>();
        assert_eq!(inn, vec![(0.0, 0.0), (9.0, 1.0), (20.0, 1.0), (29.0, 0.0)]);
        let last = s.layers[2].p[slot::OPACITY].keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>();
        assert_eq!(last, vec![(0.0, 0.0), (9.0, 1.0)]);
    }

    /// A tone loud for half a second then quiet, pulsing a layer's scale:
    /// big where it is loud, back where it is quiet, few keys where it holds.
    #[test]
    fn audio_moves_a_layer() {
        let mut s = main_of(2);
        s.fps = 30;
        s.frames = 60;
        let audio = 1;
        {
            let a = Arc::make_mut(&mut s.layers[audio]);
            a.kind = Wtf8::from("audio");
            a.path = Wtf8::from("song.wav");
            a.start = 0.0;
            a.duration = 60.0;
        }
        Arc::make_mut(&mut s.layers[0]).duration = 60.0;
        // One second at 48 kHz: loud for the first half, silent after.
        let mut pcm = vec![0i16; 48000 * 2];
        for i in 0..24000 {
            let v = if i % 2 == 0 { 12000 } else { -12000 };
            pcm[i * 2] = v;
            pcm[i * 2 + 1] = v;
        }
        let written = audio_to_keyframes(&mut s, audio, 0, 0, 0.2, 0.5, &pcm);
        assert!(written > 4, "{written}");
        let scale = &s.layers[0].p[slot::SCALE_X];
        let loud = scale.keyed_at(10.0);
        let quiet = scale.keyed_at(40.0);
        assert!(loud > 1.15 && quiet < 1.02, "loud {loud}, quiet {quiet}");
        assert_eq!(audio_to_keyframes(&mut s, 0, 1, 0, 0.2, 0.5, &pcm), -1, "not an audio layer");
    }

    fn key_frames(l: &Layer, at: usize) -> Vec<f64> {
        l.p[at].keys.keys().iter().map(|k| k.frame).collect()
    }

    #[test]
    fn changing_the_length_keeps_the_intro_and_the_outro() {
        let mut s = Scene::default();
        s.fps = 10;
        s.frames = 100;
        s.frame = 50.0;
        // The Main's markers: one in the intro, one between, one in the outro.
        for frame in [5.0, 50.0, 95.0] {
            s.markers.push(crate::project::Marker { frame, ..crate::project::Marker::default() });
        }
        let mut text = Layer::new();
        text.kind = "text".into();
        text.start = 20.0;
        text.duration = 40.0;
        text.p[slot::OPACITY].keys.edit(|list| {
            keys::set(list, 0.0, 0.0);
            keys::set(list, 20.0, 50.0);
        });
        let mut marker = Object::new();
        marker.insert("frame", Json::Double(20.0));
        marker.insert("duration", Json::Double(10.0));
        text.extra.insert("markers", Json::Array(vec![Json::Object(marker)]));
        s.layers.push(Arc::new(text));
        let mut sound = Layer::new();
        sound.kind = "audio".into();
        sound.start = 20.0;
        sound.duration = 40.0;
        sound.source_duration_ms = 10000.0;
        s.layers.push(Arc::new(sound));
        let mut footage = Layer::new();
        footage.kind = "video".into();
        footage.start = 0.0;
        footage.duration = 100.0;
        s.layers.push(Arc::new(footage));
        // Stretched kept parts: the 80 frames between become 160.
        assert_eq!(change_main_length(&mut s, 180, 10, 10, false), Ok(()));
        assert_eq!(s.frames, 180);
        assert_eq!(s.frame, 90.0, "the playhead goes where its frame does");
        let at: Vec<f64> = s.markers.iter().map(|m| m.frame).collect();
        assert_eq!(at, vec![5.0, 90.0, 175.0]);
        let text = &s.layers[0];
        assert_eq!((text.start, text.duration), (30.0, 80.0));
        assert_eq!(key_frames(text, slot::OPACITY), vec![0.0, 40.0]);
        let marks = layer_markers_of(text);
        assert_eq!(marks, vec![(40.0, 20.0)], "a layer's marker follows from where its source begins");
        // Sound keeps its speed: where its start goes, as far as its source lasts.
        let sound = &s.layers[1];
        assert_eq!((sound.start, sound.duration), (30.0, 80.0));
        // Footage that is not kept at its speed is stretched through Time Remap,
        // its intro and outro still at their own speed.
        let footage = &s.layers[2];
        assert!(footage.time_remap);
        assert_eq!((footage.start, footage.duration), (0.0, 180.0));
        assert_eq!(key_frames(footage, slot::TIME_REMAP), vec![0.0, 10.0, 170.0, 179.0]);
        let values: Vec<f64> = footage.p[slot::TIME_REMAP].keys.keys().iter().map(|k| (k.value * 1000.0).round() / 1000.0).collect();
        assert_eq!(values, vec![0.0, 1.0, 9.0, 9.9]);
        // The rest is refused, with its reason.
        assert!(change_main_length(&mut s, 180, 10, 10, false).unwrap_err().contains("180 frames long already"));
        assert!(change_main_length(&mut s, 400, 100, 90, false).unwrap_err().contains("take all 180 frames"));
        assert!(change_main_length(&mut s, 15, 10, 10, false).unwrap_err().contains("must leave some between them"));
        // Squeezed back: to the 100 it was, keys and markers where they were.
        assert_eq!(change_main_length(&mut s, 100, 10, 10, true), Ok(()));
        assert_eq!(s.frames, 100);
        assert_eq!((s.layers[0].start, s.layers[0].duration), (20.0, 40.0));
        assert_eq!(s.markers.iter().map(|m| m.frame).collect::<Vec<_>>(), vec![5.0, 50.0, 95.0]);
    }

    fn wearing(id: &str, names: &[&str]) -> Layer {
        let mut l = Layer { id: id.into(), kind: "shape".into(), ..Layer::new() };
        names.iter().for_each(|name| l.applied_effects.insert(*name, Json::Bool(true)));
        l
    }

    fn key(l: &mut Layer, curve: &Wtf8, keys: &[(f64, f64)]) {
        let at = l.add_extra(curve, keys[0].1);
        l.at_mut(at).expect("made").keys.edit(|list| keys.iter().for_each(|&(frame, v)| keys::set(list, frame, v)));
    }

    fn keys_of(l: &Layer, curve: &Wtf8) -> Vec<(f64, f64)> {
        l.find_extra(curve).and_then(|at| l.at(at)).map(|p| p.keys.keys().iter().map(|k| (k.frame, k.value)).collect()).unwrap_or_default()
    }

    fn order_of(l: &Layer) -> Vec<String> {
        l.effect_order.iter().map(|v| v.to_text().to_string()).collect()
    }

    /// Another of an effect on its layer: under the first number free, set and keyed as the
    /// one it is like, straight after it; and it is taken off by itself.
    #[test]
    fn an_effect_is_doubled_on_its_layer() {
        let mut l = wearing("a", &["Glow", "Tint", "Drop Shadow"]);
        (l.glow, l.shadow) = (9.0, 4.0);
        settings::keep(&mut l, "Glow", settings::OPACITY, Json::Double(60.0));
        l.hidden_effects.insert("Glow", Json::Bool(true));
        let radius = [(0.0, 9.0), (20.0, 40.0)];
        key(&mut l, &settings::curve("Glow", "radius"), &radius);
        let order = |l: &Layer| if l.effect_order.is_empty() { ["Glow", "Tint", "Drop Shadow"].map(String::from).to_vec() } else { order_of(l) };
        let now = order(&l);
        assert_eq!(duplicate_effect(&mut l, "Glow", &now).as_deref(), Some("Glow#2"));
        assert_eq!(order_of(&l), ["Glow", "Glow#2", "Tint", "Drop Shadow"]);
        assert_eq!((l.glow, settings::kept(&l, "Glow#2", "radius")), (9.0, Some(Json::Double(9.0))));
        assert_eq!((settings::opacity(&l, "Glow#2"), l.hidden_effects.bool_or("Glow#2", false)), (0.6, true));
        assert_eq!(keys_of(&l, &settings::curve("Glow#2", "radius")), radius);
        assert_eq!(keys_of(&l, &settings::curve("Glow", "radius")), radius, "the first keeps its own");
        // Set otherwise, it is not the first; and doubled, it is the like of it.
        settings::keep(&mut l, "Glow#2", "radius", Json::Double(33.0));
        let now = order(&l);
        assert_eq!(duplicate_effect(&mut l, "Glow#2", &now).as_deref(), Some("Glow#3"));
        assert_eq!(order_of(&l), ["Glow", "Glow#2", "Glow#3", "Tint", "Drop Shadow"]);
        assert_eq!((l.glow, settings::kept(&l, "Glow#3", "radius")), (9.0, Some(Json::Double(33.0))));
        // Taken off, all of it goes and its number is free.
        remove_effect(&mut l, "Glow#2");
        assert!(!effect_present(&l, "Glow#2") && l.find_extra(&settings::curve("Glow#2", "radius")).is_none() && !l.surface_effects.contains("Glow#2"));
        assert!(effect_present(&l, "Glow") && effect_present(&l, "Glow#3"));
        assert_eq!(another_effect_name(&l, "Glow").as_deref(), Some("Glow#2"));
        // With the first gone, the next is the first: its strength the layer's own.
        remove_effect(&mut l, "Glow");
        assert_eq!((l.glow, another_effect_name(&l, "Glow#3").as_deref()), (0.0, Some("Glow")));
        let now = order(&l);
        assert_eq!(duplicate_effect(&mut l, "Glow#3", &now).as_deref(), Some("Glow"));
        assert_eq!((l.glow, keys_of(&l, &settings::curve("Glow", "radius"))), (33.0, radius.to_vec()));
        assert!(!l.surface_effects.get("Glow").and_then(Json::as_object).is_some_and(|o| o.contains("radius")), "kept once");
        // Of these a layer has one, and what it has not is not doubled.
        for one in ["Text-Animation", "Sway", "liquify", "Posterize Time", "Time Trails", "Text Along Path"] {
            let mut l = wearing("b", &[one]);
            l.kind = "text".into();
            assert!(one_of_a_kind(one) && another_effect_name(&l, one).is_none() && duplicate_effect(&mut l, one, &[one.to_string()]).is_none(), "{one}");
        }
        assert_eq!(duplicate_effect(&mut l, "Fill", &now), None);
        // There is an end to it.
        let mut full = wearing("c", &["Tint"]);
        (2..=settings::MOST_OF_ONE).for_each(|nth| full.applied_effects.insert(&settings::kept_as("Tint", nth), Json::Bool(true)));
        assert_eq!(another_effect_name(&full, "Tint"), None);
    }

    /// The wipes, whose first keeps its sliders among the layer's own properties: another
    /// has them with its settings, and the way back gives what there was.
    #[test]
    fn a_wipe_is_doubled_with_what_the_layer_keeps_of_it() {
        for (wipe, slots) in [("Linear Wipe", [("completion", slot::WIPE_LINEAR_COMPLETION), ("angle", slot::WIPE_LINEAR_ANGLE), ("feather", slot::WIPE_LINEAR_FEATHER)]), ("Radial Wipe", [("completion", slot::WIPE_RADIAL_COMPLETION), ("start", slot::WIPE_RADIAL_START), ("feather", slot::WIPE_RADIAL_FEATHER)])] {
            let mut l = wearing("a", &[wipe]);
            let sweep = [(0.0, 0.0), (30.0, 100.0)];
            l.p[slots[0].1].keys.edit(|list| sweep.iter().for_each(|&(frame, v)| keys::set(list, frame, v)));
            l.p[slots[1].1].base = 37.0;
            l.p[slots[2].1].base = 12.5;
            settings::keep(&mut l, wipe, "wind", Json::Integer(1));
            let order = vec![wipe.to_string()];
            let made = duplicate_effect(&mut l, wipe, &order).expect("another");
            assert_eq!(keys_of(&l, &settings::curve(&made, "completion")), sweep, "{wipe}");
            let kept = |id: &str| settings::kept(&l, &made, id).map(|v| v.to_double(-1.0));
            assert_eq!((kept(slots[1].0), kept(slots[2].0), kept("wind")), (Some(37.0), Some(12.5), Some(1.0)), "{wipe}");
            assert!(l.p[slots[0].1].keys.len() == 2 && l.p[slots[1].1].base == 37.0, "the first keeps its own");
            // Back to being the first, on a layer with none.
            let back = copy_effects(&l, std::slice::from_ref(&made), &[wipe.to_string(), made.clone()]).remove(0).named(wipe);
            let first = copy_effects(&l, &order, &order).remove(0);
            assert_eq!((back.name.as_str(), back.fixed.len(), back.curves.len()), (wipe, 3, 0));
            for (slot, p) in &first.fixed {
                let same = back.fixed.iter().find(|(s, _)| s == slot).expect("each").1.clone();
                assert_eq!((same.base, same.keys.keys().len()), (p.base, p.keys.keys().len()), "{wipe} {slot}");
            }
            assert_eq!(back.settings.as_ref().and_then(Json::as_object).map(|o| o.members().len()), Some(1), "the wind alone");
        }
    }

    /// Pasted where it was copied, an effect is one more of its kind; pasted on another
    /// layer, it is that layer's in place of its own.
    #[test]
    fn an_effect_pasted_on_its_own_layer_is_another() {
        let mut l = wearing("a", &["Glow"]);
        l.glow = 21.0;
        let copy = copy_effects(&l, &[], &["Glow".to_string()]).remove(0);
        assert_eq!(paste_effect_copy(&mut l, &copy).as_deref(), Some("Glow#2"));
        assert_eq!(paste_effect_copy(&mut l, &copy).as_deref(), Some("Glow#3"));
        assert_eq!((l.glow, settings::kept(&l, "Glow#3", "radius")), (21.0, Some(Json::Double(21.0))));
        let mut other = wearing("b", &["Glow"]);
        other.glow = 5.0;
        assert_eq!(paste_effect_copy(&mut other, &copy).as_deref(), Some("Glow"));
        assert_eq!((other.glow, effect_present(&other, "Glow#2")), (21.0, false));
        // Cut from it, it goes back as it was.
        remove_effect(&mut l, "Glow");
        assert_eq!(paste_effect_copy(&mut l, &copy).as_deref(), Some("Glow"));
        assert_eq!(l.glow, 21.0);
        // Of these there is one, taken in place of the one there is.
        let mut l = wearing("c", &["Time Trails"]);
        let copy = copy_effects(&l, &[], &["Time Trails".to_string()]).remove(0);
        assert_eq!(paste_effect_copy(&mut l, &copy).as_deref(), Some("Time Trails"));
        assert_eq!(l.applied_effects.members().len(), 1);
    }

    fn layer_markers_of(l: &Layer) -> Vec<(f64, f64)> {
        let Some(Json::Array(list)) = l.extra.get("markers") else { return Vec::new() };
        list.iter().filter_map(|m| m.as_object()).map(|o| (o.double_or("frame", 0.0), o.double_or("duration", 0.0))).collect()
    }

    #[test]
    fn the_intro_and_the_outro_are_the_markers_that_span_them() {
        let mut s = Scene::default();
        s.fps = 24;
        s.frames = 300;
        assert_eq!(main_intro_outro(&s), (24, 24), "a second each, usually");
        s.markers.push(crate::project::Marker { frame: 0.0, label: "Intro".into(), duration: 40.0, ..crate::project::Marker::default() });
        s.markers.push(crate::project::Marker { frame: 270.0, label: " outro ".into(), duration: 30.0, ..crate::project::Marker::default() });
        assert_eq!(main_intro_outro(&s), (40, 30));
        s.frames = 30;
        s.markers.clear();
        assert_eq!(main_intro_outro(&s), (10, 10), "a third of the Main at most");
    }
}
