//! Animation > Animation Presets (main.cpp). A preset holds a layer's
//! animation -- the keyframes and expressions of its properties -- and its
//! effects, in a file of its own (.wfpreset) that can be passed around, the
//! same file the Qt program writes and reads. Given to the selected layers,
//! its first key lands on the playhead (or where a layer begins, when that is
//! later), in step with the Main's frame rate.

use crate::modal::ShowModal as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::keys::{Ease, Key, KIND_EASE_IN, KIND_EASE_IN_OUT, KIND_EASE_OUT, KIND_HOLD, KIND_LINEAR};
use wavy_core::json;
use wavy_core::project::{new_id, read_project, slot, write_project, Json, KeyList, Layer, Object, Property, Scene, Wtf8, PROPERTY_COUNT};
use wavy_script::V;

use crate::app::State;

#[derive(Clone)]
pub struct Preset {
    pub name: String,
    pub group: &'static str,
    /// Empty for Wavy-Flo's own.
    pub file: Option<PathBuf>,
    pub fps: f64,
    pub start: f64,
    pub end: f64,
    /// "end", "start" or "absolute".
    pub position: String,
    pub properties: Vec<usize>,
    pub carrier: Layer,
}

/// Somewhere else when asked (the self-tests, a folder shared by a team).
fn folder() -> PathBuf {
    if let Some(elsewhere) = std::env::var_os("WAVY_PRESETS_FOLDER").filter(|v| !v.is_empty()) {
        return PathBuf::from(elsewhere);
    }
    PathBuf::from(wavy_script::paths::documents()).join("Wavy-Flo").join("Animation Presets")
}

/// The file a preset of that name is kept in.
fn file_of(name: &str) -> PathBuf {
    let mut base: String = name.trim().chars().map(|c| if "<>:\"/\\|?*".contains(c) || u32::from(c) < 32 { '-' } else { c }).collect();
    while base.ends_with('.') || base.ends_with(' ') {
        base.pop();
    }
    if base.is_empty() {
        base = "Preset".into();
    }
    folder().join(format!("{base}.wfpreset"))
}

/// How a transform follows the layer it is given to: 1 moved by as much
/// (Position, Rotation, Orientation), 2 grown in proportion (Scale, Opacity), 0 as kept.
fn follows(p: usize) -> i32 {
    if [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::ROTATION, slot::ROTATION_X, slot::ROTATION_Y].contains(&p) || wavy_core::orientation::SLOTS.contains(&p) {
        1
    } else if [slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z, slot::OPACITY].contains(&p) {
        2
    } else {
        0
    }
}

fn span(p: &Property, start: &mut f64, end: &mut f64) {
    for k in p.keys.keys() {
        *start = start.min(k.frame);
        *end = end.max(k.frame);
    }
}

// ---- Wavy-Flo's own -----------------------------------------------------------------------

type K = (f64, f64, &'static str);
type Track = (usize, &'static [K], &'static str);
type Made = (&'static str, &'static str, &'static str, &'static [Track]);

const BEAT: &[K] = &[(0.0, 1.0, "easeOut"), (4.0, 1.12, "easeIn"), (8.0, 1.0, "easeOut"), (11.0, 1.07, "easeIn"), (16.0, 1.0, "linear")];
const RISE: &[K] = &[(0.0, 0.96, "easeOut"), (24.0, 1.0, "linear")];
const SINK: &[K] = &[(0.0, 1.0, "easeIn"), (24.0, 0.96, "linear")];
const GROW: &[K] = &[(0.0, 0.4, "easeOut"), (12.0, 1.0, "linear")];
const SHRINK: &[K] = &[(0.0, 1.0, "easeIn"), (12.0, 0.4, "linear")];
const SLAM: &[K] = &[(0.0, 2.6, "easeIn"), (7.0, 1.0, "easeOut"), (9.0, 0.94, "easeInOut"), (13.0, 1.0, "linear")];
const THROUGH: &[K] = &[(0.0, 1.0, "easeIn"), (10.0, 3.0, "linear")];
const SPIN_AWAY: &[K] = &[(0.0, 1.0, "easeIn"), (15.0, 0.0, "linear")];
const BREATHE: &[K] = &[(0.0, 1.0, "easeInOut"), (30.0, 1.04, "easeInOut"), (60.0, 1.0, "linear")];
const PULSE: &[K] = &[(0.0, 1.0, "easeOut"), (6.0, 1.08, "easeInOut"), (30.0, 1.0, "linear")];
const PUNCH: &[K] = &[(0.0, 1.0, "easeOut"), (2.0, 1.2, "easeInOut"), (7.0, 0.97, "easeInOut"), (11.0, 1.0, "linear")];

const X: usize = slot::POSITION_X;
const Y: usize = slot::POSITION_Y;
const SX: usize = slot::SCALE_X;
const SY: usize = slot::SCALE_Y;
const R: usize = slot::ROTATION;
const O: usize = slot::OPACITY;

const MADE: &[Made] = &[
    // ---- Entrances: each layer ends as it stands ----
    ("Entrances", "Fade In", "end", &[(O, &[(0.0, 0.0, "easeOut"), (12.0, 1.0, "linear")], "")]),
    ("Entrances", "Pop In", "end", &[(SX, &[(0.0, 0.0, "backOut"), (12.0, 1.0, "linear")], ""), (SY, &[(0.0, 0.0, "backOut"), (12.0, 1.0, "linear")], ""), (O, &[(0.0, 0.0, "linear"), (4.0, 1.0, "linear")], "")]),
    ("Entrances", "Slide Up In", "end", &[(Y, &[(0.0, 60.0, "easeOut"), (14.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "easeOut"), (8.0, 1.0, "linear")], "")]),
    ("Entrances", "Slide Down In", "end", &[(Y, &[(0.0, -60.0, "easeOut"), (14.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "easeOut"), (8.0, 1.0, "linear")], "")]),
    ("Entrances", "Slide In From Left", "end", &[(X, &[(0.0, -300.0, "easeOut"), (15.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "easeOut"), (6.0, 1.0, "linear")], "")]),
    ("Entrances", "Slide In From Right", "end", &[(X, &[(0.0, 300.0, "easeOut"), (15.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "easeOut"), (6.0, 1.0, "linear")], "")]),
    ("Entrances", "Rise In", "end", &[(Y, &[(0.0, 24.0, "easeOut"), (24.0, 0.0, "linear")], ""), (SX, RISE, ""), (SY, RISE, ""), (O, &[(0.0, 0.0, "easeOut"), (18.0, 1.0, "linear")], "")]),
    ("Entrances", "Grow In", "end", &[(SX, GROW, ""), (SY, GROW, ""), (O, &[(0.0, 0.0, "easeOut"), (8.0, 1.0, "linear")], "")]),
    ("Entrances", "Slam In", "end", &[(SX, SLAM, ""), (SY, SLAM, ""), (O, &[(0.0, 0.0, "linear"), (3.0, 1.0, "linear")], "")]),
    ("Entrances", "Spin In", "end", &[(R, &[(0.0, -180.0, "easeOut"), (15.0, 0.0, "linear")], ""), (SX, &[(0.0, 0.0, "easeOut"), (15.0, 1.0, "linear")], ""), (SY, &[(0.0, 0.0, "easeOut"), (15.0, 1.0, "linear")], "")]),
    ("Entrances", "Swing In", "end", &[(R, &[(0.0, -90.0, "backOut"), (16.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "linear"), (5.0, 1.0, "linear")], "")]),
    ("Entrances", "Bounce In", "end", &[(Y, &[(0.0, -220.0, "easeIn"), (9.0, 0.0, "easeOut"), (14.0, -36.0, "easeIn"), (19.0, 0.0, "easeOut"), (22.0, -8.0, "easeIn"), (25.0, 0.0, "linear")], ""), (O, &[(0.0, 0.0, "linear"), (3.0, 1.0, "linear")], "")]),
    (
        "Entrances",
        "Squash In",
        "end",
        &[
            (SX, &[(0.0, 0.0, "easeOut"), (6.0, 0.8, "easeInOut"), (10.0, 1.1, "easeInOut"), (14.0, 0.97, "easeInOut"), (18.0, 1.0, "linear")], ""),
            (SY, &[(0.0, 0.0, "easeOut"), (6.0, 1.25, "easeInOut"), (10.0, 0.9, "easeInOut"), (14.0, 1.03, "easeInOut"), (18.0, 1.0, "linear")], ""),
        ],
    ),
    // A line drawn across, then opened top and bottom, as an old screen does.
    ("Entrances", "Switch On", "end", &[(SX, &[(0.0, 0.0, "easeOut"), (4.0, 1.0, "linear")], ""), (SY, &[(4.0, 0.02, "easeOut"), (11.0, 1.0, "linear")], ""), (O, &[(0.0, 0.0, "linear"), (1.0, 1.0, "linear")], "")]),
    ("Entrances", "Flicker In", "end", &[(O, &[(0.0, 0.0, "hold"), (2.0, 0.8, "hold"), (4.0, 0.0, "hold"), (6.0, 1.0, "hold"), (8.0, 0.3, "hold"), (9.0, 1.0, "hold"), (12.0, 0.0, "hold"), (13.0, 1.0, "linear")], "")]),
    // ---- Exits: each layer starts as it stands ----
    ("Exits", "Fade Out", "start", &[(O, &[(0.0, 1.0, "easeIn"), (12.0, 0.0, "linear")], "")]),
    ("Exits", "Pop Out", "start", &[(SX, &[(0.0, 1.0, "backIn"), (10.0, 0.0, "linear")], ""), (SY, &[(0.0, 1.0, "backIn"), (10.0, 0.0, "linear")], ""), (O, &[(6.0, 1.0, "linear"), (10.0, 0.0, "linear")], "")]),
    ("Exits", "Slide Down Out", "start", &[(Y, &[(0.0, 0.0, "easeIn"), (12.0, 80.0, "linear")], ""), (O, &[(4.0, 1.0, "easeIn"), (12.0, 0.0, "linear")], "")]),
    ("Exits", "Slide Up Out", "start", &[(Y, &[(0.0, 0.0, "easeIn"), (12.0, -80.0, "linear")], ""), (O, &[(4.0, 1.0, "easeIn"), (12.0, 0.0, "linear")], "")]),
    ("Exits", "Slide Out To Left", "start", &[(X, &[(0.0, 0.0, "easeIn"), (15.0, -300.0, "linear")], ""), (O, &[(9.0, 1.0, "easeIn"), (15.0, 0.0, "linear")], "")]),
    ("Exits", "Slide Out To Right", "start", &[(X, &[(0.0, 0.0, "easeIn"), (15.0, 300.0, "linear")], ""), (O, &[(9.0, 1.0, "easeIn"), (15.0, 0.0, "linear")], "")]),
    ("Exits", "Sink Out", "start", &[(Y, &[(0.0, 0.0, "easeIn"), (24.0, 24.0, "linear")], ""), (SX, SINK, ""), (SY, SINK, ""), (O, &[(6.0, 1.0, "easeIn"), (24.0, 0.0, "linear")], "")]),
    ("Exits", "Shrink Out", "start", &[(SX, SHRINK, ""), (SY, SHRINK, ""), (O, &[(4.0, 1.0, "easeIn"), (12.0, 0.0, "linear")], "")]),
    // Grows past the viewer as it goes, as if the camera ran through it.
    ("Exits", "Grow Out", "start", &[(SX, THROUGH, ""), (SY, THROUGH, ""), (O, &[(2.0, 1.0, "easeIn"), (10.0, 0.0, "linear")], "")]),
    ("Exits", "Spin Out", "start", &[(R, &[(0.0, 0.0, "easeIn"), (15.0, 180.0, "linear")], ""), (SX, SPIN_AWAY, ""), (SY, SPIN_AWAY, "")]),
    ("Exits", "Swing Out", "start", &[(R, &[(0.0, 0.0, "backIn"), (16.0, 90.0, "linear")], ""), (O, &[(11.0, 1.0, "linear"), (16.0, 0.0, "linear")], "")]),
    // A hop up, then down and off, tipping as it falls.
    ("Exits", "Fall Out", "start", &[(Y, &[(0.0, 0.0, "easeOut"), (6.0, -30.0, "easeIn"), (22.0, 500.0, "linear")], ""), (R, &[(0.0, 0.0, "easeIn"), (22.0, 30.0, "linear")], ""), (O, &[(14.0, 1.0, "easeIn"), (22.0, 0.0, "linear")], "")]),
    ("Exits", "Squash Out", "start", &[(SX, &[(0.0, 1.0, "easeInOut"), (4.0, 1.1, "easeInOut"), (8.0, 0.8, "easeIn"), (14.0, 0.0, "linear")], ""), (SY, &[(0.0, 1.0, "easeInOut"), (4.0, 0.9, "easeInOut"), (8.0, 1.25, "easeIn"), (14.0, 0.0, "linear")], "")]),
    // Shut to a line top and bottom, then to nothing across.
    ("Exits", "Switch Off", "start", &[(SY, &[(0.0, 1.0, "easeIn"), (7.0, 0.02, "linear")], ""), (SX, &[(7.0, 1.0, "easeIn"), (11.0, 0.0, "linear")], ""), (O, &[(10.0, 1.0, "linear"), (11.0, 0.0, "linear")], "")]),
    ("Exits", "Flicker Out", "start", &[(O, &[(0.0, 1.0, "hold"), (3.0, 0.2, "hold"), (4.0, 1.0, "hold"), (7.0, 0.0, "hold"), (8.0, 0.7, "hold"), (10.0, 0.0, "hold"), (11.0, 0.4, "hold"), (12.0, 0.0, "linear")], "")]),
    // ---- Loops: keyed once, carried on by loopOut() ----
    ("Loops", "Float", "start", &[(Y, &[(0.0, 0.0, "easeInOut"), (30.0, -12.0, "easeInOut"), (60.0, 0.0, "linear")], "loopOut()")]),
    ("Loops", "Breathe", "start", &[(SX, BREATHE, "loopOut()"), (SY, BREATHE, "loopOut()")]),
    ("Loops", "Pulse", "start", &[(SX, PULSE, "loopOut()"), (SY, PULSE, "loopOut()")]),
    // Little hops on the spot, stretched as it leaves the ground and squashed as it lands.
    (
        "Loops",
        "Hop",
        "start",
        &[
            (Y, &[(0.0, 0.0, "easeOut"), (8.0, -24.0, "easeIn"), (16.0, 0.0, "linear"), (18.0, 0.0, "linear")], "loopOut()"),
            (SX, &[(0.0, 1.0, "easeOut"), (3.0, 0.96, "easeInOut"), (13.0, 1.0, "easeIn"), (16.0, 1.08, "easeOut"), (18.0, 1.0, "linear")], "loopOut()"),
            (SY, &[(0.0, 1.0, "easeOut"), (3.0, 1.05, "easeInOut"), (13.0, 1.0, "easeIn"), (16.0, 0.9, "easeOut"), (18.0, 1.0, "linear")], "loopOut()"),
        ],
    ),
    ("Loops", "Rock", "start", &[(R, &[(0.0, 0.0, "easeOut"), (10.0, 6.0, "easeInOut"), (30.0, -6.0, "easeIn"), (40.0, 0.0, "linear")], "loopOut()")]),
    ("Loops", "Spin", "start", &[(R, &[(0.0, 0.0, "linear"), (60.0, 360.0, "linear")], "loopOut('offset')")]),
    ("Loops", "Wiggle", "start", &[(X, &[], "wiggle(3, 12)"), (Y, &[], "wiggle(3, 12)")]),
    ("Loops", "Glitch Jitter", "start", &[(X, &[(0.0, 0.0, "hold"), (3.0, 10.0, "hold"), (4.0, -7.0, "hold"), (6.0, 0.0, "hold"), (15.0, -12.0, "hold"), (16.0, 5.0, "hold"), (18.0, 0.0, "hold"), (30.0, 0.0, "linear")], "loopOut()")]),
    ("Loops", "Neon Flicker", "start", &[(O, &[(0.0, 1.0, "hold"), (37.0, 0.3, "hold"), (38.0, 1.0, "hold"), (41.0, 0.5, "hold"), (42.0, 1.0, "hold"), (60.0, 1.0, "linear")], "loopOut()")]),
    // ---- Accents: a moment's stress, on a beat or a word ----
    ("Accents", "Punch", "start", &[(SX, PUNCH, ""), (SY, PUNCH, "")]),
    ("Accents", "Heartbeat", "start", &[(SX, BEAT, ""), (SY, BEAT, "")]),
    (
        "Accents",
        "Jelly",
        "start",
        &[
            (SX, &[(0.0, 1.0, "easeOut"), (4.0, 1.2, "easeInOut"), (8.0, 0.9, "easeInOut"), (12.0, 1.05, "easeInOut"), (16.0, 0.98, "easeInOut"), (20.0, 1.0, "linear")], ""),
            (SY, &[(0.0, 1.0, "easeOut"), (4.0, 0.82, "easeInOut"), (8.0, 1.1, "easeInOut"), (12.0, 0.96, "easeInOut"), (16.0, 1.01, "easeInOut"), (20.0, 1.0, "linear")], ""),
        ],
    ),
    // A crouch, a leap and a landing.
    (
        "Accents",
        "Jump",
        "start",
        &[
            (Y, &[(0.0, 0.0, "linear"), (4.0, 0.0, "easeOut"), (12.0, -48.0, "easeIn"), (20.0, 0.0, "linear")], ""),
            (SX, &[(0.0, 1.0, "easeInOut"), (3.0, 1.08, "easeOut"), (6.0, 0.96, "easeInOut"), (15.0, 1.0, "easeIn"), (20.0, 1.07, "easeOut"), (25.0, 1.0, "linear")], ""),
            (SY, &[(0.0, 1.0, "easeInOut"), (3.0, 0.88, "easeOut"), (6.0, 1.06, "easeInOut"), (15.0, 1.0, "easeIn"), (20.0, 0.9, "easeOut"), (25.0, 1.0, "linear")], ""),
        ],
    ),
    ("Accents", "Shake", "start", &[(X, &[(0.0, 0.0, "linear"), (2.0, -14.0, "linear"), (4.0, 12.0, "linear"), (6.0, -9.0, "linear"), (8.0, 6.0, "linear"), (10.0, -3.0, "linear"), (12.0, 0.0, "linear")], "")]),
    ("Accents", "Wobble", "start", &[(R, &[(0.0, 0.0, "easeOut"), (3.0, 12.0, "easeInOut"), (7.0, -9.0, "easeInOut"), (11.0, 6.0, "easeInOut"), (15.0, -3.0, "easeInOut"), (19.0, 0.0, "linear")], "")]),
    ("Accents", "Tilt", "start", &[(R, &[(0.0, 0.0, "easeOut"), (5.0, 10.0, "easeInOut"), (12.0, -4.0, "easeInOut"), (18.0, 0.0, "linear")], "")]),
    ("Accents", "Blink", "start", &[(O, &[(0.0, 1.0, "hold"), (3.0, 0.0, "hold"), (6.0, 1.0, "hold"), (9.0, 0.0, "hold"), (12.0, 1.0, "linear")], "")]),
];

/// A key of the table: a "backOut" one overshoots and settles, a "backIn" one
/// pulls back before it goes.
fn made_key(&(frame, value, ease): &K) -> Key {
    let mut key = Key { frame, value, ..Key::default() };
    let kind = match ease {
        "linear" => KIND_LINEAR,
        "hold" => KIND_HOLD,
        "easeIn" => KIND_EASE_IN,
        "easeOut" => KIND_EASE_OUT,
        _ => KIND_EASE_IN_OUT,
    };
    key.ease = Ease { kind, name: 0 };
    if ease == "backOut" || ease == "backIn" {
        key.custom = true;
        key.curve = if ease == "backOut" { [0.34, 1.56, 0.64, 1.0] } else { [0.36, 0.0, 0.66, -0.56] };
    }
    key
}

pub fn own_presets() -> Vec<Preset> {
    MADE.iter()
        .map(|&(group, name, position, tracks)| {
            let mut carrier = Layer::default();
            carrier.kind = Wtf8::from("empty");
            let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
            let mut properties = Vec::new();
            for &(p, keys, expression) in tracks {
                let made: Vec<Key> = keys.iter().map(made_key).collect();
                carrier.p[p].keys = KeyList::from_keys(&made);
                if !expression.is_empty() {
                    edit::set_expression_text(&mut carrier.p[p], expression);
                }
                span(&carrier.p[p], &mut start, &mut end);
                properties.push(p);
            }
            Preset {
                name: name.into(),
                group,
                file: None,
                fps: 30.0,
                start: if start.is_finite() { start } else { 0.0 },
                end: if end.is_finite() { end } else { 0.0 },
                position: position.into(),
                properties,
                carrier,
            }
        })
        .collect()
}

// ---- Files --------------------------------------------------------------------------------

fn object_of(bytes: &[u8]) -> Option<Object> {
    let doc = json::parse(bytes);
    if doc.error().0 != json::NO_ERROR {
        return None;
    }
    match Json::read(&doc, doc.root()) {
        Json::Object(o) => Some(o),
        _ => None,
    }
}

/// readAnimationPresetFile: the preset, or why it cannot be used.
pub fn read_file(path: &Path) -> Result<Preset, String> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 16 * 1024 * 1024) {
        return Err("it is too large to be a preset".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "it cannot be read".to_string())?;
    let j = object_of(&bytes).unwrap_or_default();
    if j.double_or("wavyFloAnimationPreset", 0.0) != 1.0 {
        return Err("it is not a Wavy-Flo animation preset".into());
    }
    let mut scene_text = Vec::new();
    let held = j.get("scene").and_then(Json::as_object).cloned().unwrap_or_default();
    wavy_core::project::write_object_text(&held, false, &mut scene_text);
    let holder = read_project(&scene_text)?;
    if holder.layers.len() != 1 {
        return Err("it holds no layer".into());
    }
    let mut name: String = j.text("name").to_string().trim().chars().take(120).collect();
    if name.is_empty() {
        name = path.file_stem().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    }
    let fps = j.double_or("fps", 30.0).clamp(1.0, 240.0);
    let start = j.double_or("start", 0.0).max(0.0);
    let end = j.double_or("end", 0.0).max(start);
    let mut position = j.get("position").map_or_else(|| "end".to_string(), |v| v.to_text().to_string());
    if position != "start" && position != "absolute" {
        position = "end".into();
    }
    let properties = j
        .get("properties")
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|v| v.to_double(-1.0))
        .filter(|&p| p >= 0.0 && (p as usize) < PROPERTY_COUNT && p as usize != slot::TIME_REMAP)
        .map(|p| p as usize)
        .collect();
    Ok(Preset { name, group: "", file: Some(path.to_path_buf()), fps, start, end, position, properties, carrier: (*holder.layers[0]).clone() })
}

/// Wavy-Flo's own, then those kept in the presets folder.
pub fn all_presets() -> Vec<Preset> {
    let mut out = own_presets();
    let Ok(entries) = std::fs::read_dir(folder()) else { return out };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wfpreset"))).collect();
    files.sort_by_key(|p| p.file_name().map_or_else(String::new, |n| n.to_string_lossy().to_lowercase()));
    out.extend(files.iter().filter_map(|p| read_kept(p)));
    out
}

/// A preset of the folder, read again only where its file was written since: a
/// menu asks for all of them at every frame it is open.
fn read_kept(path: &Path) -> Option<Preset> {
    type Kept = std::collections::HashMap<PathBuf, (std::time::SystemTime, u64, Option<Preset>)>;
    static KEPT: std::sync::LazyLock<std::sync::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
    let of = std::fs::metadata(path).ok()?;
    let (written, long) = (of.modified().ok()?, of.len());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, preset)) = kept.get(path).filter(|(then, was, _)| *then == written && *was == long) {
        return preset.clone();
    }
    let preset = read_file(path).ok();
    kept.insert(path.to_path_buf(), (written, long, preset.clone()));
    preset
}

// ---- Giving one ------------------------------------------------------------------------------

/// The layers a preset goes to.
pub(crate) fn timing_targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| !s.scene.layers[i].is_structure()).collect()
}

/// applyAnimationPreset: how many layers it was given to.
pub fn apply(s: &mut State, preset: &Preset) -> usize {
    let ratio = f64::from(s.scene.fps.max(1)) / preset.fps.max(1.0);
    let rest = if preset.position == "start" { preset.start } else { preset.end };
    let order = wavy_render::effects::effect_order(&preset.carrier);
    let effects = edit::copy_effects(&preset.carrier, &[], &order);
    let mut given: Vec<(usize, Layer)> = Vec::new();
    let mut skipped = 0;
    for index in timing_targets(s) {
        let mut l = (*s.scene.layers[index]).clone();
        // The playhead on the layer's own clock; where the layer begins, when later.
        let from = (s.scene.frame.round() - l.start).max(0.0);
        let placed = |p: &Property| {
            let mut keys = p.keys.keys().to_vec();
            for k in &mut keys {
                let moved = from + (k.frame - preset.start) * ratio;
                k.frame = if (ratio - 1.0).abs() < 1e-9 { moved } else { moved.round() };
            }
            keys.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
            // Two keys on one frame: the later one stays.
            let mut kept: Vec<Key> = Vec::new();
            for k in keys {
                match kept.last_mut() {
                    Some(last) if (last.frame - k.frame).abs() < 1e-6 => *last = k,
                    _ => kept.push(k),
                }
            }
            let mut out = p.clone();
            out.keys = KeyList::from_keys(&kept);
            out
        };
        let mut changed = false;
        // Where the layer is, before any of it is changed.
        let stands: Vec<f64> = preset.properties.iter().map(|&p| l.keyed_at(p, from)).collect();
        for (&p, now) in preset.properties.iter().zip(stands) {
            let source = &preset.carrier.p[p];
            let target = &mut l.p[p];
            let made = placed(source);
            let how = if preset.position == "absolute" { 0 } else { follows(p) };
            let mut keys = made.keys.keys().to_vec();
            if how != 0 && !keys.is_empty() {
                let was = preset.carrier.keyed_at(p, rest);
                if how == 1 {
                    for k in &mut keys {
                        k.value += now - was;
                    }
                } else if was.abs() > 1e-9 {
                    let times = now / was;
                    for k in &mut keys {
                        k.value *= times;
                        if k.custom && k.absolute {
                            k.curve[1] *= times;
                            k.curve[3] *= times;
                        }
                    }
                }
            }
            if !keys.is_empty() {
                target.keys = KeyList::from_keys(&keys);
            }
            if !source.expression.is_empty() {
                target.expression = source.expression.clone();
                target.expression_on = source.expression_on;
            }
            changed = true;
        }
        let mut copies = effects.clone();
        for c in &mut copies {
            for curve in &mut c.curves {
                curve.1 = placed(&curve.1);
            }
            for fixed in &mut c.fixed {
                fixed.1 = placed(&fixed.1);
            }
        }
        let put = crate::effects::paste_copies(&mut l, &copies);
        skipped += copies.len() - put;
        changed |= put > 0;
        if changed {
            given.push((index, l));
        }
    }
    if given.is_empty() {
        s.status = if skipped > 0 { format!("{} goes onto text layers only.", preset.name) } else { format!("Select the layers to give {} to.", preset.name) };
        return 0;
    }
    let n = given.len();
    s.change(|scene| {
        for (index, l) in given {
            scene.layers[index] = Arc::new(l);
        }
    });
    s.keys.clear();
    s.status = format!("{} given to {n} layer{} from frame {}. Undo takes it off.", preset.name, if n == 1 { "" } else { "s" }, s.scene.frame.round());
    remember(preset);
    n
}

// ---- Keeping one -------------------------------------------------------------------------------

/// saveAnimationPreset: the chosen layer's animation and effects kept as a
/// preset called `name`. The file written; None when there was nothing to keep
/// or it could not be written.
pub fn save(s: &mut State, name: &str, position: &str, animation: bool, effects: bool) -> Option<PathBuf> {
    let title: String = name.trim().chars().take(120).collect();
    let Some(source) = s.chosen.and_then(|i| s.scene.layers.get(i)).cloned().filter(|_| !title.is_empty()) else {
        s.status = "Select the layer whose animation to keep as a preset.".into();
        return None;
    };
    let order = wavy_render::effects::effect_order(&source);
    let copies = edit::copy_effects(&source, &[], &order);
    // The fixed properties effects keep (a wipe's Completion, say) go with them.
    let owned: Vec<usize> = copies.iter().flat_map(|c| c.fixed.iter().map(|f| f.0)).collect();
    let mut carrier = Layer::default();
    carrier.kind = source.kind.clone();
    let mut properties = Vec::new();
    let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
    if animation {
        for p in 0..PROPERTY_COUNT {
            let property = &source.p[p];
            if p == 6 || p == 7 || p == slot::TIME_REMAP || owned.contains(&p) || (property.keys.is_empty() && property.expression.is_empty()) {
                continue;
            }
            carrier.p[p] = property.clone();
            properties.push(Json::Integer(p as i64));
            span(property, &mut start, &mut end);
        }
    }
    let mut kept = 0;
    if effects {
        for c in &copies {
            for curve in &c.curves {
                span(&curve.1, &mut start, &mut end);
            }
            for fixed in &c.fixed {
                span(&fixed.1, &mut start, &mut end);
            }
        }
        kept = crate::effects::paste_copies(&mut carrier, &copies);
    }
    if properties.is_empty() && kept == 0 {
        s.status = format!("{} has no keyframes, expressions or effects to keep.", source.name);
        return None;
    }
    if !start.is_finite() {
        start = 0.0;
        end = 0.0;
    }
    let mut holder = Scene::default();
    holder.width = s.scene.width.clamp(16, 7680);
    holder.height = s.scene.height.clamp(16, 7680);
    holder.fps = s.scene.fps.clamp(1, 120);
    holder.frames = (end.ceil() as i32 + 2).clamp(2, 36000);
    carrier.id = new_id();
    carrier.name = Wtf8::from(title.as_str());
    carrier.start = 0.0;
    carrier.duration = f64::from(holder.frames);
    holder.layers = vec![Arc::new(carrier)];
    let scene = object_of(&write_project(&holder, false))?;
    let mut file = Object::new();
    file.insert("wavyFloAnimationPreset", Json::Integer(1));
    file.insert("name", Json::String(Wtf8::from(title.as_str())));
    file.insert("fps", Json::Integer(i64::from(holder.fps)));
    file.insert("start", Json::Double(start));
    file.insert("end", Json::Double(end));
    file.insert("position", Json::String(Wtf8::from(position)));
    file.insert("layerType", Json::String(source.kind.clone()));
    file.insert("properties", Json::Array(properties));
    file.insert("scene", Json::Object(scene));
    let mut bytes = Vec::new();
    wavy_core::project::write_object_text(&file, false, &mut bytes);
    let path = file_of(&title);
    let part = path.with_extension("wfpreset.part");
    let written = path.parent().is_none_or(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, &bytes).is_ok() && std::fs::rename(&part, &path).is_ok();
    if !written {
        let _ = std::fs::remove_file(&part);
        s.status = format!("The preset could not be written to {}", path.display());
        return None;
    }
    s.status = format!("Preset \"{title}\" kept: Animation > Apply Animation Preset gives it to other layers.");
    Some(path)
}

/// Save Animation Preset's dialog as it is open.
#[derive(Clone)]
pub struct Saving {
    name: String,
    animation: bool,
    effects: bool,
    position: &'static str,
    /// A preset of that name is there already: asked about.
    replacing: bool,
}

pub fn save_dialog(s: &mut State) {
    let Some(source) = s.chosen.and_then(|i| s.scene.layers.get(i)) else {
        s.status = "Select the layer whose animation to keep as a preset.".into();
        return;
    };
    s.dialogs.preset = Some(Saving { name: format!("{} Animation", source.name), animation: true, effects: true, position: "end", replacing: false });
}

const POSITIONS: [(&str, &str); 3] = [("end", "Each layer ends as it stands"), ("start", "Each layer starts as it stands"), ("absolute", "The preset's own places and sizes")];

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.preset.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Save Animation Preset").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(440.0);
        if d.replacing {
            ui.label(format!("There is a preset called \"{}\" already. Put this one in its place?", d.name.trim()));
        } else {
            egui::Grid::new("save preset").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                let name = ui.text_edit_singleline(&mut d.name);
                crate::modal::first_text(ui, &name, &d.name);
                ui.end_row();
                ui.label("Keep");
                ui.checkbox(&mut d.animation, "Keyframes and expressions");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut d.effects, "Effects");
                ui.end_row();
                ui.label("Transforms");
                let shown = POSITIONS.iter().find(|p| p.0 == d.position).map_or("", |p| p.1);
                egui::ComboBox::from_id_salt("preset position").selected_text(shown).show_ui(ui, |ui| {
                    for (value, name) in POSITIONS {
                        ui.selectable_value(&mut d.position, value, name);
                    }
                })
                .response
                .on_hover_text("Position and Rotation move by as much as in the preset, and Scale and Opacity grow and shrink in the same proportion: each layer given the preset ends -- or starts -- as it stands then.");
                ui.end_row();
            });
            ui.label(format!("Kept in {}", crate::filetools::native(&folder())));
        }
        answer = match d.replacing {
            true => crate::modal::pair(ui, "Yes", "No"),
            false => crate::modal::ok_cancel_plain(ui, "Save"),
        };
    });
    match answer {
        Some(true) if !d.name.trim().is_empty() => {
            if !d.replacing && file_of(&d.name).exists() {
                d.replacing = true;
                s.dialogs.preset = Some(d);
            } else {
                save(s, &d.name, d.position, d.animation, d.effects);
            }
        }
        None if open => s.dialogs.preset = Some(d),
        _ => {}
    }
}

// ---- Menus -------------------------------------------------------------------------------------

/// Animation > Apply Animation Preset, filled as it opens.
pub fn apply_menu(ui: &mut egui::Ui, s: &mut State) {
    let chosen = !timing_targets(s).is_empty();
    let presets = all_presets();
    for title in ["Entrances", "Exits", "Loops", "Accents"] {
        ui.menu_button(title, |ui| {
            for preset in presets.iter().filter(|p| p.file.is_none() && p.group == title) {
                if ui.add_enabled(chosen, egui::Button::new(preset.name.as_str())).clicked() {
                    apply(s, preset);
                    ui.close();
                }
            }
        });
    }
    let mut own = false;
    for preset in presets.iter().filter(|p| p.file.is_some()) {
        if !own {
            ui.separator();
            own = true;
        }
        let tip = preset.file.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        if ui.add_enabled(chosen, egui::Button::new(preset.name.as_str())).on_hover_text(tip).clicked() {
            apply(s, preset);
            ui.close();
        }
    }
    ui.separator();
    if ui.add_enabled(chosen, egui::Button::new("Preset From a File\u{2026}")).clicked() {
        ui.close();
        let picked = rfd::FileDialog::new().add_filter("Animation presets", &["wfpreset"]).set_title("Apply Animation Preset").set_directory(folder()).pick_file();
        if let Some(path) = picked {
            match read_file(&path) {
                Ok(preset) => {
                    apply(s, &preset);
                }
                Err(why) => s.dialogs.told = Some(("Apply Animation Preset".into(), format!("{} cannot be used: {why}.", path.display()))),
            }
        }
    }
    if ui.button("Open Presets Folder").clicked() {
        let folder = folder();
        let _ = std::fs::create_dir_all(&folder);
        wavy_script::places::open(&folder);
        ui.close();
    }
}

// Recent Animation Presets: the presets last given, newest first, eight at
// most -- Wavy-Flo's own by name, the rest by their file.
const RECENT: usize = 8;

fn recent() -> Vec<String> {
    match wavy_script::settings::app_get("recent", "animationPresets") {
        V::List(items) => items.iter().map(V::string).filter(|p| !p.is_empty()).collect(),
        V::Str(t) => vec![t.to_string()].into_iter().filter(|p| !p.is_empty() && !p.starts_with("@Invalid")).collect(),
        _ => Vec::new(),
    }
}

fn keep_recent(mut list: Vec<String>) {
    list.truncate(RECENT);
    wavy_script::settings::app_set("recent", "animationPresets", &V::List(list.into_iter().map(V::from).collect()));
}

fn recent_title(key: &str) -> String {
    match key.strip_prefix("own:") {
        Some(name) => name.to_string(),
        None => Path::new(key).file_stem().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
    }
}

/// What a preset is known by: "own:" and its name where it is one of Wavy-Flo's
/// own, else its file.
pub(crate) fn key_of(preset: &Preset) -> String {
    match &preset.file {
        None => format!("own:{}", preset.name),
        Some(path) => std::path::absolute(path).unwrap_or_else(|_| path.clone()).to_string_lossy().replace('\\', "/"),
    }
}

fn remember(preset: &Preset) {
    // A test run leaves the person's list alone.
    if cfg!(test) {
        return;
    }
    let key = key_of(preset);
    crate::quickeffects::used(&format!("{}{key}", crate::keymap::PRESET));
    let mut list = recent();
    // Windows does not tell D:/a.wfpreset from d:\A.wfpreset: one entry for both.
    list.retain(|k| k.to_lowercase() != key.to_lowercase());
    list.insert(0, key);
    keep_recent(list);
}

/// The preset known by `key`, or why there is none.
fn of_key(key: &str) -> Result<Preset, String> {
    match key.strip_prefix("own:") {
        Some(name) => own_presets().into_iter().find(|p| p.name == name).ok_or_else(|| "it is no longer among Wavy-Flo's own".to_string()),
        None => read_file(Path::new(key)),
    }
}

/// The preset known by `key` given to the selected layers (its shortcut).
pub fn apply_kept(s: &mut State, key: &str) {
    match of_key(key) {
        Ok(preset) => {
            apply(s, &preset);
        }
        Err(why) => s.status = format!("{} cannot be given: {why}.", recent_title(key)),
    }
}

/// A preset from the list given to the selected layers; one that is gone is
/// taken off the list.
pub fn apply_recent(s: &mut State, key: &str) {
    match of_key(key) {
        Ok(preset) => {
            apply(s, &preset);
        }
        Err(why) => {
            let mut list = recent();
            list.retain(|k| k != key);
            keep_recent(list);
            s.status = format!("{} cannot be given: {why}. It is off the list now.", recent_title(key));
        }
    }
}

pub fn recent_menu(ui: &mut egui::Ui, s: &mut State) {
    let list = recent();
    let chosen = !timing_targets(s).is_empty();
    for (n, key) in list.iter().enumerate() {
        let tip = if key.starts_with("own:") { "One of Wavy-Flo's own".to_string() } else { key.replace('/', std::path::MAIN_SEPARATOR_STR) };
        if ui.add_enabled(chosen, egui::Button::new(format!("{} {}", n + 1, recent_title(key)))).on_hover_text(tip).clicked() {
            apply_recent(s, key);
            ui.close();
        }
    }
    if list.is_empty() {
        ui.add_enabled(false, egui::Button::new("No Presets Given Yet"));
    }
    ui.separator();
    if ui.add_enabled(!list.is_empty(), egui::Button::new("Clear Recent Animation Presets")).clicked() {
        keep_recent(Vec::new());
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of Animation Presets (main.cpp), with its
    //! scenes and keys.
    use super::*;

    fn picture(name: &str) -> Layer {
        let mut l = Layer::default();
        l.kind = Wtf8::from("image");
        l.name = Wtf8::from(name);
        l.id = Wtf8::from(format!("layer-{name}"));
        l.duration = 120.0;
        l.p[0].base = 320.0;
        l.p[1].base = 180.0;
        l
    }

    fn fresh(layers: Vec<Layer>) -> State {
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 10.0;
        s.scene.layers = layers.into_iter().map(Arc::new).collect();
        s
    }

    fn pick(s: &mut State, i: usize) {
        s.chosen = Some(i);
        s.picked.clear();
        s.scene.selected = i as i32;
    }

    fn keys_of(p: &Property) -> String {
        p.keys.keys().iter().map(|k| format!("{}:{}", k.frame, (k.value * 1e6).round() / 1e6)).collect::<Vec<_>>().join(" ")
    }

    fn named(name: &str) -> Preset {
        all_presets().into_iter().find(|p| p.name == name).expect(name)
    }

    #[test]
    fn presets_as_the_cpp_checks_them() {
        let folder = std::env::temp_dir().join(format!("wavy-presets-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        // SAFETY: only this test reads the variable.
        unsafe { std::env::set_var("WAVY_PRESETS_FOLDER", &folder) };

        let mut a = picture("A");
        a.p[5].base = 0.5;
        let mut b = picture("B");
        b.start = 30.0;
        let mut s = fresh(vec![a, b]);
        pick(&mut s, 0);
        s.picked = [0, 1].into();
        assert_eq!(apply(&mut s, &named("Fade In")), 2);
        assert_eq!(s.history.steps().0, 1);
        assert_eq!(keys_of(&s.scene.layers[0].p[5]), "10:0 22:0.5");
        assert_eq!(keys_of(&s.scene.layers[1].p[5]), "0:0 12:1");
        s.undo();
        assert!(s.scene.layers[0].p[5].keys.is_empty() && s.scene.layers[1].p[5].keys.is_empty());
        s.scene.fps = 60;
        pick(&mut s, 0);
        assert_eq!(apply(&mut s, &named("Slide Up In")), 1);
        assert_eq!(keys_of(&s.scene.layers[0].p[1]), "10:240 38:180");

        // Kept: Rotation and Position X keys and a Glow.
        let key = |frame: f64, value: f64| Key { frame, value, ..Key::default() };
        let mut source = picture("Source");
        source.p[4].keys = KeyList::from_keys(&[key(0.0, 0.0), key(20.0, 90.0)]);
        source.p[0].keys = KeyList::from_keys(&[key(5.0, 100.0), key(25.0, 300.0)]);
        source.applied_effects.insert("Glow", Json::Bool(true));
        source.glow = 20.0;
        let mut target = picture("Target");
        target.p[0].base = 50.0;
        let mut s = fresh(vec![source, target, picture("Plain")]);
        pick(&mut s, 0);
        let kept = save(&mut s, "My Move", "start", true, true).expect("written");
        assert_eq!(kept.file_name().and_then(|n| n.to_str()), Some("My Move.wfpreset"));
        let mine = named("My Move");
        assert_eq!(mine.file.as_deref(), Some(kept.as_path()));
        assert_eq!((mine.properties.clone(), mine.start, mine.end, mine.position.as_str()), (vec![0, 4], 0.0, 25.0, "start"));
        s.scene.frame = 40.0;
        pick(&mut s, 1);
        assert_eq!(apply(&mut s, &mine), 1);
        assert_eq!(keys_of(&s.scene.layers[1].p[0]), "45:50 65:250");
        assert_eq!(keys_of(&s.scene.layers[1].p[4]), "40:0 60:90");
        assert!(edit::effect_present(&s.scene.layers[1], "Glow"));

        // An Orientation goes on from how the layer is turned already, and the shorter way.
        let mut turning = picture("Turning");
        turning.three_d = true;
        for p in wavy_core::orientation::SLOTS {
            turning.p[p].keys = KeyList::from_keys(&[key(0.0, 0.0), key(20.0, 0.0)]);
        }
        turning.p[slot::ORIENTATION_Y].keys = KeyList::from_keys(&[key(0.0, 350.0), key(20.0, 10.0)]);
        let mut turned = picture("Turned");
        (turned.three_d, turned.p[slot::ORIENTATION_Y].base) = (true, 100.0);
        let mut t = fresh(vec![turning, turned]);
        pick(&mut t, 0);
        save(&mut t, "My Turn", "start", true, false).expect("written");
        pick(&mut t, 1);
        assert_eq!(apply(&mut t, &named("My Turn")), 1);
        assert_eq!(keys_of(&t.scene.layers[1].p[slot::ORIENTATION_Y]), "10:100 30:120");
        pick(&mut s, 2);
        assert_eq!(apply(&mut s, &named("Wiggle")), 1);
        let l = &s.scene.layers[2];
        assert!(l.p[0].has_expression() && l.p[0].keys.is_empty() && l.p[1].has_expression());
        s.undo();
        pick(&mut s, 2);
        assert!(save(&mut s, "Nothing", "end", true, true).is_none() && !folder.join("Nothing.wfpreset").exists());

        // Every one of Wavy-Flo's own leaves the layer resting as it stood.
        let mut still = picture("Still");
        still.p[2].base = 1.5;
        still.p[3].base = 0.5;
        still.p[4].base = 30.0;
        still.p[5].base = 0.8;
        let own = own_presets();
        assert!(own.len() >= 40, "{}", own.len());
        let mut wrong = Vec::new();
        for preset in &own {
            let mut s = fresh(vec![still.clone()]);
            pick(&mut s, 0);
            if apply(&mut s, preset) != 1 || s.history.steps().0 != 1 {
                wrong.push(format!("{} (not given)", preset.name));
                continue;
            }
            let rest = 10.0 + if preset.position == "start" { 0.0 } else { preset.end - preset.start };
            for &p in &preset.properties {
                let property = &s.scene.layers[0].p[p];
                if property.keys.is_empty() && !property.has_expression() {
                    wrong.push(format!("{} (nothing on property {p})", preset.name));
                } else if !property.keys.is_empty() && (property.keyed_at(rest) - still.p[p].base).abs() > 1e-6 {
                    wrong.push(format!("{} (property {p} rests at {}, not {})", preset.name, property.keyed_at(rest), still.p[p].base));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
