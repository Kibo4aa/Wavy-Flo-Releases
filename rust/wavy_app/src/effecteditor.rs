//! Writing an effect inside Wavy-Flo (effect_editor.cpp). An effect written
//! as text (`.wfxs`) opens in a window of its own: checked as it is typed,
//! drawn in the preview as it is typed (Live), saved where Wavy-Flo reads
//! it, and checked and timed (Check). New Effect writes one from a starting
//! point into the person's own folder, Documents/Wavy-Flo/Effects, which is
//! watched: an effect changed there by another program is read again. An
//! effect that came with Wavy-Flo opens to be read, and is changed in a copy
//! of one's own.
//!
//! Effect has the rest, as the Qt program has it: Remove All
//! Effects, Apply Last Effect, New Effect, Edit Effect, Read Effects Again,
//! Effects That Did Not Load and Open My Effects Folder.

use crate::modal::ShowModal as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, RichText};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use wavy_render::packs::{self, PackEffect};
use wavy_script::V;
use wavy_sdk::*;

use crate::app::State;
use crate::theme;

/// The editor's windows, and what it keeps between frames.
#[derive(Default)]
pub struct Editors {
    windows: Vec<Window>,
    /// What the packs hold for each file, as this side last put it there:
    /// a file saved here and then seen changed on disk is not read in twice.
    installed: HashMap<PathBuf, Vec<u8>>,
    new_effect: Option<NewEffect>,
    problems: bool,
    watch: Watch,
    reports: Vec<Report>,
    serial: u64,
}

/// The person's folder as last looked at.
#[derive(Default)]
struct Watch {
    /// The effects in it, and when each last changed and how long it was.
    known: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    /// Files seen to change, read in once they have been still a moment.
    pending: Vec<PathBuf>,
    settle: Option<Instant>,
    looked: Option<Instant>,
    started: bool,
}

/// The New Effect dialog's answers so far.
struct NewEffect {
    name: String,
    category: String,
    starter: usize,
    apply: bool,
    category_hint: String,
}

/// A Check's report.
struct Report {
    serial: u64,
    title: String,
    text: String,
    picture: Option<(Vec<u8>, usize, usize)>,
    texture: Option<egui::TextureHandle>,
    open: bool,
}

type Checked = (String, bool, Option<(Vec<u8>, usize, usize)>);

/// One effect's window.
struct Window {
    serial: u64,
    path: PathBuf,
    mine: bool,
    text: String,
    saved: Vec<u8>,
    open: bool,
    /// When the text last changed: it is checked after a pause in the typing.
    typed: Option<Instant>,
    /// 0: all is well; 1: something to know; 2: it does not compile. The
    /// words, and the line they name.
    state: (u8, String, usize),
    /// The effect's own parameters the guide shows: id, kind, label.
    params: Vec<(String, String, String)>,
    cost: String,
    cost_for: Vec<u8>,
    cost_job: Option<mpsc::Receiver<(Vec<u8>, f64)>>,
    check_job: Option<mpsc::Receiver<Checked>>,
    go_to: Option<usize>,
    insert: Option<String>,
    asking: bool,
    /// Where the cursor is: line and column, from 1.
    place: (usize, usize),
    highlighted: Option<(u64, LayoutJob)>,
    /// What the card said of the text last saved (its first line), when it
    /// refuses it: the effect is then drawn on the processor.
    card_problem: String,
}

// ---- Settings --------------------------------------------------------------------

fn kept_bool(key: &str, default: bool) -> bool {
    match wavy_script::settings::app_get("effectEditor", key) {
        V::Bool(b) => b,
        V::Str(t) => t.to_string() == "true",
        V::Int(i) => i != 0,
        V::Num(n) => n != 0.0,
        _ => default,
    }
}

fn kept_text(key: &str) -> Option<String> {
    match wavy_script::settings::app_get("effectEditor", key) {
        V::Str(t) => Some(t.to_string()),
        _ => None,
    }
}

fn kept_int(key: &str) -> Option<i64> {
    match wavy_script::settings::app_get("effectEditor", key) {
        V::Int(i) => Some(i64::from(i)),
        V::Num(n) => Some(n as i64),
        V::Str(t) => t.to_string().trim().parse().ok(),
        _ => None,
    }
}

fn keep(key: &str, value: V) {
    wavy_script::settings::app_set("effectEditor", key, &value);
}

// ---- The host: what changed, an effect put on, the status bar ---------------------------

/// These effects changed in the packs -- added, read again, taken away: what
/// shows them follows (the preview is drawn again; the lists read the packs).
fn tell(s: &mut State, ids: &[String]) {
    if !ids.is_empty() {
        s.changes += 1;
    }
}

/// Puts the effect on the chosen layer; why not, when it cannot.
fn apply_to_selected(s: &mut State, id: &str) -> Option<String> {
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else { return Some("Select a layer to put the effect on.".into()) };
    if packs::program_packs(None).effect(id).is_none() {
        return Some("It is not in the effect list yet.".into());
    }
    crate::effects::apply_named(s, li, id);
    None
}

// ---- Files ---------------------------------------------------------------------------

/// The person's own folder of effects.
fn folder() -> PathBuf {
    crate::effects::user_effects_folder()
}

/// isUsersOwn: whether a file is in the person's own folder.
pub fn is_users_own(file: &Path) -> bool {
    let own = packs::full_name(&folder());
    let file = packs::full_name(file);
    let (own, file) = (own.to_string_lossy().to_lowercase(), file.to_string_lossy().to_lowercase());
    file.starts_with(&format!("{}\\", own.trim_end_matches('\\'))) || file.starts_with(&format!("{}/", own.trim_end_matches('/')))
}

fn file_bytes(file: &Path) -> Vec<u8> {
    std::fs::read(file).unwrap_or_default()
}

/// A file written whole or not at all (QSaveFile): to a file beside it, then
/// put in its place.
fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let beside = file.with_extension("wfxs-saving");
    std::fs::write(&beside, bytes)?;
    std::fs::rename(&beside, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&beside);
    })
}

/// A text as a JSON string, quotes and all.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A name a file can carry.
fn file_name_for(id: &str) -> String {
    let name: String = id.trim().chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 { '-' } else { c }).collect();
    if name.is_empty() {
        "Effect".into()
    } else {
        name
    }
}

/// An id no effect has yet, and no file in the folder is named after.
fn free_id(wanted: &str) -> String {
    let base = if wanted.trim().is_empty() { "My Effect".to_string() } else { wanted.trim().to_string() };
    let all = packs::program_packs(None);
    let own = folder();
    let mut id = base.clone();
    let mut n = 2;
    while all.effect(&id).is_some() || own.join(format!("{}.wfxs", file_name_for(&id))).exists() {
        id = format!("{base} {n}");
        n += 1;
    }
    id
}

// ---- The text ------------------------------------------------------------------------

/// Where the leading comment -- the description -- starts, and where it
/// ends ("*/").
fn description_end(text: &str) -> Option<(usize, usize)> {
    let start = text.len() - text.trim_start().len();
    if !text[start..].starts_with("/*") {
        return None;
    }
    text[start + 2..].find("*/").map(|c| (start, c + start + 2))
}

/// The end of the JSON string starting at `at` (its opening quote): the
/// index of its closing quote, or `end`.
fn string_end(b: &[u8], at: usize, end: usize) -> usize {
    let mut close = at + 1;
    while close < end && b[close] != b'"' {
        close += if b[close] == b'\\' { 2 } else { 1 };
    }
    close.min(end)
}

/// The span of a string value of the description's own (not a parameter's),
/// quotes included.
fn top_level_string(text: &str, key: &str) -> Option<(usize, usize)> {
    let (start, end) = description_end(text)?;
    let b = text.as_bytes();
    let mut depth = 0;
    let mut i = text[start..].find('{')? + start;
    while i < end {
        match b[i] {
            b'"' => {
                // A string: a key of the description itself when it is at
                // depth 1 and a colon follows it.
                let close = string_end(b, i, end);
                if depth == 1 && &text[i + 1..close] == key {
                    let mut colon = close + 1;
                    while colon < end && b[colon].is_ascii_whitespace() {
                        colon += 1;
                    }
                    if colon < end && b[colon] == b':' {
                        let mut value = colon + 1;
                        while value < end && b[value].is_ascii_whitespace() {
                            value += 1;
                        }
                        if value < end && b[value] == b'"' {
                            let value_end = string_end(b, value, end);
                            return Some((value, value_end - value + 1));
                        }
                    }
                }
                i = close;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// The text of one of the description's own string values.
fn top_level_value(text: &str, key: &str) -> String {
    let Some((at, length)) = top_level_string(text, key) else { return String::new() };
    let doc = wavy_core::json::parse(format!("[{}]", &text[at..at + length]).as_bytes());
    match wavy_core::project::Json::read(&doc, doc.root()) {
        wavy_core::project::Json::Array(a) => a.first().map(|v| v.to_text().to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The starting points New Effect offers: a name, and the text.
const STARTERS: [(&str, &str); 5] = [
    (
        "Colour: change each pixel",
        r##"/* Wavy-Flo effect
{
  "id": {{ID}},
  "name": {{NAME}},
  "category": {{CATEGORY}},
  "perPixel": true,
  "parameters": [
    {"id": "tint", "kind": "color", "label": "Tint", "default": "#ff9d5c",
     "help": "The colour laid over the light parts of the picture."},
    {"id": "contrast", "label": "Contrast", "min": 0, "max": 200, "default": 120, "unit": " %"},
    {"id": "amount", "label": "Amount", "min": 0, "max": 100, "default": 100, "unit": " %"}
  ],
  "inert": "param_amount <= 0.0"
}
*/
// Runs for every pixel of the layer: `colour` is the pixel (straight alpha,
// 0 to 1), `coord` where it is in the raster, `size` the raster's size.
// Return its new colour. Wavy-Flo runs this on the graphics card, and on
// every core of the processor where there is none.
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  vec3 c = (colour.rgb - 0.5) * (param_contrast / 100.0) + 0.5;
  c = mix(c, c * param_tint.rgb * 1.5, 0.5 * wavyLuma(c));
  return vec4(mix(colour.rgb, clamp(c, 0.0, 1.0), param_amount / 100.0), colour.a);
}
"##,
    ),
    (
        "Distort: move pixels with a wave",
        r##"/* Wavy-Flo effect
{
  "id": {{ID}},
  "name": {{NAME}},
  "category": {{CATEGORY}},
  "movesAlone": true,
  "parameters": [
    {"id": "height", "label": "Wave Height", "min": 0, "max": 400, "default": 24, "unit": " px",
     "help": "How far the pixels are pushed."},
    {"id": "length", "label": "Wave Length", "min": 4, "max": 2000, "default": 160, "unit": " px"},
    {"id": "direction", "kind": "angle", "label": "Direction", "default": 0},
    {"id": "speed", "label": "Speed", "min": -10, "max": 10, "default": 1, "step": 0.1,
     "help": "Waves a second; 0 holds it still."}
  ],
  "inert": "param_height <= 0.0",
  "varies": "param_speed != 0.0",
  "reach": "param_height",
  "reads": "param_height"
}
*/
// Moves pixels: each takes its colour from a little way off, across the
// direction the wave travels. Sizes are in layer pixels; wavyScale turns them
// into the raster's (a half-size preview draws at half). "reach" tells
// Wavy-Flo how much room to leave around the layer; "reads", how far off a
// pixel's colour may come from: of a layer far larger than the frame only what
// shows is made, and that much round it. The wave is laid from the layer's box
// (wavyBox), so it stays on the layer however much of it is made.
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  float a = radians(param_direction);
  vec2 along = vec2(cos(a), sin(a));
  vec2 across = vec2(-along.y, along.x);
  float phase = dot((coord - wavyBox.xy) / wavyScale, along) / param_length - wavySeconds * param_speed;
  vec2 offset = across * sin(phase * 6.2831853) * param_height * wavyScale;
  return wavySample(coord + offset);
}
"##,
    ),
    (
        "Blur: two passes, across then down",
        r##"/* Wavy-Flo effect
{
  "id": {{ID}},
  "name": {{NAME}},
  "category": {{CATEGORY}},
  "parameters": [
    {"id": "radius", "label": "Radius", "min": 0, "max": 200, "default": 10, "unit": " px",
     "help": "How far each pixel spreads."},
    {"id": "direction", "kind": "choice", "label": "Direction",
     "choices": ["Both", "Across", "Down"], "default": 0}
  ],
  "passes": "2",
  "reach": "param_radius",
  "reads": "param_radius",
  "inert": "param_radius <= 0.0"
}
*/
// A gaussian blur in two passes, across and then down: 2 x 25 samples a
// pixel instead of 25 x 25. What the first pass returns is what the second
// reads; in between, the colour is kept premultiplied so that clear pixels
// lend no colour. The last pass returns straight alpha again.
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  bool first = wavyPass == 0;
  if ((first && param_direction == 2) || (!first && param_direction == 1))
    return first ? wavyPremultiply(colour) : wavyUnpremultiply(colour);
  float sigma = max(param_radius * wavyScale / 3.0, 0.3);
  int taps = int(ceil(sigma * 3.0));
  ivec2 here = ivec2(coord);
  ivec2 way = first ? ivec2(1, 0) : ivec2(0, 1);
  vec4 sum = vec4(0.0);
  float total = 0.0;
  for (int i = -taps; i <= taps; ++i) {
    float w = exp(-float(i * i) / (2.0 * sigma * sigma));
    vec4 c = wavyPixel(here + way * i);
    sum += (first ? wavyPremultiply(c) : c) * w;
    total += w;
  }
  vec4 blurred = sum / total;
  return first ? blurred : wavyUnpremultiply(blurred);
}
"##,
    ),
    (
        "Generate: draw a moving pattern",
        r##"/* Wavy-Flo effect
{
  "id": {{ID}},
  "name": {{NAME}},
  "category": {{CATEGORY}},
  "perPixel": true,
  "movesAlone": true,
  "parameters": [
    {"id": "first", "kind": "color", "label": "Colour A", "default": "#1d2bff"},
    {"id": "second", "kind": "color", "label": "Colour B", "default": "#ff3d9a"},
    {"id": "size", "label": "Size", "min": 2, "max": 2000, "default": 120, "unit": " px"},
    {"id": "speed", "label": "Speed", "min": 0, "max": 10, "default": 0.5, "step": 0.1},
    {"id": "opacity", "label": "Opacity", "min": 0, "max": 100, "default": 100, "unit": " %"},
    {"id": "inside", "kind": "bool", "label": "Inside the Layer Only", "default": true,
     "help": "Off, the pattern fills the layer's whole box, its clear parts too."}
  ],
  "inert": "param_opacity <= 0.0",
  "varies": "param_speed != 0.0"
}
*/
// Draws over the layer: smooth noise between two colours, drifting with time.
// wavyNoise gives the same numbers on the card and on the processor, so the
// pattern is the same wherever it is drawn; laid from the layer's box (wavyBox),
// it stays on the layer however much of it is made.
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  vec2 p = (coord - wavyBox.xy) / wavyScale / param_size;
  float n = smoothstep(0.2, 0.8, wavyNoise(p + vec2(wavySeconds * param_speed, 0.0), 7.0));
  vec4 pattern = mix(param_first, param_second, n);
  float k = param_opacity / 100.0 * pattern.a;
  float alpha = param_inside ? colour.a : 1.0;
  return vec4(mix(colour.rgb, pattern.rgb, k), mix(colour.a, alpha, k));
}
"##,
    ),
    (
        "Blank: the least an effect needs",
        r##"/* Wavy-Flo effect
{
  "id": {{ID}},
  "name": {{NAME}},
  "category": {{CATEGORY}},
  "perPixel": true,
  "parameters": [
    {"id": "amount", "label": "Amount", "min": 0, "max": 100, "default": 100, "unit": " %"}
  ],
  "inert": "param_amount <= 0.0"
}
*/
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  vec4 result = colour;
  // Change result here.
  return mix(colour, result, param_amount / 100.0);
}
"##,
    ),
];

/// starterText: a starting point with its id, name and category filled in.
pub fn starter_text(index: usize, id: &str, name: &str, category: &str) -> String {
    STARTERS[index.min(STARTERS.len() - 1)].1.replace("{{ID}}", &json_string(id)).replace("{{NAME}}", &json_string(name)).replace("{{CATEGORY}}", &json_string(category))
}

/// The ids the description names (`"id": "..."`).
fn ids_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let b = text.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find("\"id\"").map(|i| i + from) {
        from = at + 4;
        let mut i = from;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b':' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'"' {
            continue;
        }
        if let Some(close) = text[i + 1..].find('"') {
            found.push(text[i + 1..i + 1 + close].to_string());
        }
    }
    found
}

/// withParameter: `text` with one more parameter of `kind` (float, angle,
/// bool, choice, color, curve, point, group) in its description, named so
/// no other is; and its id. None when the description cannot be found.
pub fn with_parameter(text: &str, kind: &str) -> Option<(String, String)> {
    let (start, close) = description_end(text)?;
    let open = text[start..].find('{').map(|i| i + start).filter(|&o| o <= close)?;
    let used = ids_in(&text[..close]);
    const TABLE: [(&str, &str, &str, &str); 8] = [
        ("float", "amount", "Amount", r#"{"id": "%1", "label": "%2", "min": 0, "max": 100, "default": 50}"#),
        ("angle", "angle", "Angle", r#"{"id": "%1", "kind": "angle", "label": "%2", "default": 0}"#),
        ("bool", "enabled", "Enabled", r#"{"id": "%1", "kind": "bool", "label": "%2", "default": true}"#),
        ("choice", "mode", "Mode", r#"{"id": "%1", "kind": "choice", "label": "%2", "choices": ["Soft", "Hard"], "default": 0}"#),
        ("color", "colour", "Colour", r##"{"id": "%1", "kind": "color", "label": "%2", "default": "#ffffff"}"##),
        ("curve", "response", "Response", r#"{"id": "%1", "kind": "curve", "label": "%2"}"#),
        ("point", "centre", "Centre", r#"{"id": "%1", "kind": "point", "label": "%2", "default": [0, 0]}"#),
        ("group", "", "Group", r#"{"kind": "group", "label": "%2"}, {"kind": "end"}"#),
    ];
    let chosen = TABLE.iter().find(|k| k.0 == kind).unwrap_or(&TABLE[0]);
    let (mut id, mut label) = (chosen.1.to_string(), chosen.2.to_string());
    if !id.is_empty() {
        let mut n = 2;
        while used.contains(&id) {
            id = format!("{}{n}", chosen.1);
            label = format!("{} {n}", chosen.2);
            n += 1;
        }
    }
    let entry = chosen.3.replace("%1", &id).replace("%2", &label);
    // `"parameters": [` after the description's opening brace.
    let b = text.as_bytes();
    let mut key = None;
    let mut from = open;
    while let Some(at) = text[from..close].find("\"parameters\"").map(|i| i + from) {
        let mut i = at + "\"parameters\"".len();
        while i < close && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < close && b[i] == b':' {
            i += 1;
            while i < close && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < close && b[i] == b'[' {
                key = Some((at, i + 1));
                break;
            }
        }
        from = at + 1;
    }
    let Some((key_start, key_end)) = key else {
        return Some((format!("{}\n  \"parameters\": [\n    {entry}\n  ],{}", &text[..open + 1], &text[open + 1..]), id));
    };
    // The ] that closes the list: brackets inside strings do not count.
    let mut depth = 0;
    let mut end = None;
    let mut i = key_end - 1;
    while i < close && end.is_none() {
        match b[i] {
            b'"' => i = string_end(b, i, close),
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    let end = end?;
    let mut last = end;
    while last > key_end && b[last - 1].is_ascii_whitespace() {
        last -= 1;
    }
    let line_start = text[..key_start].rfind('\n').map_or(0, |n| n + 1);
    let indent: String = text[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    if last == key_end {
        return Some((format!("{}\n{indent}  {entry}\n{indent}{}", &text[..key_end], &text[end..]), id));
    }
    Some((format!("{},\n{indent}  {entry}{}", &text[..last], &text[last..]), id))
}

/// problemLine: the line of the file a problem names ("line 12: ..."), or
/// where a parameter it names is described; 0 for none.
pub fn problem_line(text: &str, problem: &str) -> usize {
    if let Some(at) = problem.find("line ") {
        let before_ok = at == 0 || !problem.as_bytes()[at - 1].is_ascii_alphanumeric();
        let digits: String = problem[at + 5..].chars().take_while(char::is_ascii_digit).collect();
        if before_ok && !digits.is_empty() {
            return digits.parse().unwrap_or(0);
        }
    }
    // A parameter named in it: the line its id is on.
    let words = problem.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_'));
    for name in words {
        let b = text.as_bytes();
        let mut from = 0;
        while let Some(at) = text[from..].find("\"id\"").map(|i| i + from) {
            from = at + 4;
            let mut i = from;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= b.len() || b[i] != b':' {
                continue;
            }
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if text[i..].starts_with(&format!("\"{name}\"")) {
                return text[..at].matches('\n').count() + 1;
            }
        }
    }
    0
}

// ---- Highlighting: GLSL, and the description before it as JSON -----------------------------

const KEYWORDS: [&str; 24] = [
    "if", "else", "for", "while", "do", "return", "break", "continue", "discard", "const", "in", "out", "inout", "uniform", "true", "false", "struct", "switch", "case",
    "default", "precision", "highp", "mediump", "lowp",
];
const TYPES: [&str; 24] = [
    "void", "bool", "int", "uint", "float", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "uvec2", "uvec3", "uvec4", "bvec2", "bvec3", "bvec4", "mat2", "mat3", "mat4",
    "mat2x2", "mat3x3", "mat4x4", "sampler2D",
];
const BUILTINS: [&str; 64] = [
    "abs", "acos", "asin", "atan", "ceil", "clamp", "cos", "cosh", "cross", "degrees", "distance", "dot", "exp", "exp2", "floor", "fract", "inversesqrt", "length", "log",
    "log2", "max", "min", "mix", "mod", "normalize", "pow", "radians", "reflect", "refract", "round", "roundEven", "sign", "sin", "sinh", "smoothstep", "sqrt", "step",
    "tan", "tanh", "trunc", "texelFetch", "texture", "textureSize", "isnan", "isinf", "floatBitsToInt", "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "any",
    "all", "not", "lessThan", "greaterThan", "lessThanEqual", "greaterThanEqual", "equal", "notEqual", "transpose", "determinant", "inverse", "outerProduct",
    "matrixCompMult", "modf",
];
const HOST: [&str; 33] = [
    "wavyEffect", "wavyPixel", "wavyFour", "wavySample", "wavySampleEdge", "wavyOriginal", "wavyRandom", "wavyNoise", "wavyHash", "wavyLuma", "wavyCurve", "wavyPremultiply",
    "wavyUnpremultiply", "wavySeconds", "wavyFrame", "wavyScale", "wavyBox", "wavyPass", "wavyPasses", "sourceSize", "processingDepth", "WAVY_SHOWN", "WAVY_DIMMED",
    "WAVY_HIDDEN", "wavyHash3", "wavyLattice", "wavyNoise3", "wavyFractal", "wavyBlend", "wavyBlendRgb", "wavyRgbToHsl", "wavyHslToRgb", "wavyRotate",
];

/// One run of the text in one colour.
type Run = (usize, usize, u32, bool);

/// The description's JSON from `from` to `to` of a line.
fn json_runs(line: &str, from: usize, to: usize, runs: &mut Vec<Run>) {
    let b = line.as_bytes();
    let mut i = from;
    while i < to {
        let c = b[i];
        if c == b'"' {
            let close = string_end(b, i, to).min(to.saturating_sub(1));
            let mut after = close + 1;
            while after < to && b[after].is_ascii_whitespace() {
                after += 1;
            }
            let key = after < to && b[after] == b':';
            runs.push((i, close + 1, if key { 0x9CDCFE } else { 0xCE9178 }, false));
            i = close + 1;
        } else if c.is_ascii_digit() || (c == b'-' && i + 1 < to && b[i + 1].is_ascii_digit()) {
            let mut end = i + 1;
            while end < to && (b[end].is_ascii_digit() || b[end] == b'.' || b[end] == b'e' || b[end] == b'E' || ((b[end] == b'-' || b[end] == b'+') && matches!(b[end - 1], b'e' | b'E'))) {
                end += 1;
            }
            runs.push((i, end, 0xB5CEA8, false));
            i = end;
        } else if c.is_ascii_alphabetic() {
            let mut end = i;
            while end < to && b[end].is_ascii_alphabetic() {
                end += 1;
            }
            let word = &line[i..end];
            if matches!(word, "true" | "false" | "null") {
                runs.push((i, end, 0x569CD6, false));
            } else if word == "Wavy" {
                runs.push((i, (i + 15).min(to), 0xE2B86B, false));
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

/// The colours of a whole text, line by line, as the Qt editor's highlighter
/// gives them.
fn highlight(text: &str, font: &egui::FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    // 0: code; 1: the description; 2: a comment.
    let mut state = 0;
    let mut top = true;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let n = line.trim_end_matches(['\n', '\r']).len();
        let b = line.as_bytes();
        let mut runs: Vec<Run> = Vec::new();
        let mut i = 0;
        while i < n {
            if state != 0 {
                let close = line[i..n].find("*/").map(|c| c + i);
                let to = close.unwrap_or(n);
                if state == 1 {
                    json_runs(line, i, to, &mut runs);
                } else {
                    runs.push((i, to, 0x6A9955, true));
                }
                let Some(close) = close else {
                    break;
                };
                runs.push((close, close + 2, 0x6A9955, false));
                i = close + 2;
                state = 0;
                continue;
            }
            let c = b[i];
            if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
                runs.push((i, n, 0x6A9955, true));
                break;
            }
            if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
                state = if top && line[..i].trim().is_empty() { 1 } else { 2 };
                runs.push((i, i + 2, 0x6A9955, false));
                i += 2;
                continue;
            }
            if c == b'#' && line[..i].trim().is_empty() {
                runs.push((i, n, 0xC586C0, false));
                break;
            }
            if c.is_ascii_alphabetic() || c == b'_' {
                let mut end = i;
                while end < n && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                    end += 1;
                }
                let word = &line[i..end];
                let colour = if KEYWORDS.contains(&word) {
                    Some(0xC586C0)
                } else if TYPES.contains(&word) {
                    Some(0x4EC9B0)
                } else if word.starts_with("param_") {
                    Some(0x9CDCFE)
                } else if HOST.contains(&word) {
                    Some(0x6CB6FF)
                } else if BUILTINS.contains(&word) {
                    Some(0xDCDCAA)
                } else {
                    None
                };
                if let Some(colour) = colour {
                    runs.push((i, end, colour, false));
                }
                i = end;
                continue;
            }
            if c.is_ascii_digit() || (c == b'.' && i + 1 < n && b[i + 1].is_ascii_digit()) {
                let mut end = i;
                while end < n && (b[end].is_ascii_alphanumeric() || b[end] == b'.' || ((b[end] == b'-' || b[end] == b'+') && end > i && matches!(b[end - 1], b'e' | b'E'))) {
                    end += 1;
                }
                runs.push((i, end, 0xB5CEA8, false));
                i = end;
                continue;
            }
            i += 1;
        }
        if !line.trim().is_empty() {
            top = false;
        }
        // The line in its runs, the rest plain.
        runs.sort_by_key(|r| r.0);
        let mut at = 0;
        let put = |job: &mut LayoutJob, from: usize, to: usize, colour: u32, italic: bool| {
            if from < to {
                job.append(&line[from..to], 0.0, TextFormat { font_id: font.clone(), color: theme::hex(colour), italics: italic, ..Default::default() });
            }
        };
        for (from, to, colour, italic) in runs {
            let (from, to) = (from.max(at).min(line.len()), to.min(line.len()));
            if from >= to || !line.is_char_boundary(from) || !line.is_char_boundary(to) {
                continue;
            }
            put(&mut job, at, from, 0xD4D4D8, false);
            put(&mut job, from, to, colour, italic);
            at = to;
        }
        put(&mut job, at, line.len(), 0xD4D4D8, false);
        offset += line.len();
    }
    let _ = offset;
    job
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// The character index where line `line` (from 1) ends.
fn line_end_char(text: &str, line: usize) -> usize {
    let mut chars = 0;
    for (n, l) in text.split('\n').enumerate() {
        let length = l.trim_end_matches('\r').chars().count();
        if n + 1 == line {
            return chars + length;
        }
        chars += l.chars().count() + 1;
    }
    text.chars().count()
}

/// The byte offset of a character index.
fn byte_at(text: &str, char_index: usize) -> usize {
    text.char_indices().nth(char_index).map_or(text.len(), |(b, _)| b)
}

// ---- The window ----------------------------------------------------------------------

impl Editors {
    /// Whether any window has changes not saved.
    pub fn unsaved(&self) -> bool {
        self.windows.iter().any(Window::dirty)
    }

    /// Effects That Did Not Load shown.
    pub fn problems_shown(&mut self) {
        self.problems = true;
    }
}

impl Window {
    fn new(serial: u64, path: PathBuf) -> Window {
        let saved = file_bytes(&path);
        let mine = is_users_own(&path);
        Window {
            serial,
            mine,
            text: String::from_utf8_lossy(&saved).into_owned(),
            saved,
            path,
            open: true,
            typed: Some(Instant::now() - Duration::from_secs(1)),
            state: (0, String::new(), 0),
            params: Vec::new(),
            cost: String::new(),
            cost_for: Vec::new(),
            cost_job: None,
            check_job: None,
            go_to: None,
            insert: None,
            asking: false,
            place: (1, 1),
            highlighted: None,
            card_problem: String::new(),
        }
    }

    /// cardCheck: the card compiles what was saved too, where there is one:
    /// a shader it refuses is still drawn, on the processor, but the author
    /// should know.
    fn card_check(&mut self) {
        self.card_problem.clear();
        let Ok(parsed) = wavy_render::wfxs::read_text_effect(&self.saved, &self.path) else { return };
        if let Some(card) = wavy_gpu::card() {
            if let Some(why) = parsed.card.as_ref().and_then(|on| card.problem(on.shader())) {
                self.card_problem = why.trim().lines().next().unwrap_or("").to_string();
            }
        }
    }

    fn text_id(&self) -> egui::Id {
        egui::Id::unique(("effect editor text", self.serial))
    }

    fn dirty(&self) -> bool {
        self.mine && self.text.as_bytes() != self.saved.as_slice()
    }

    fn title(&self) -> String {
        let all = packs::program_packs(None);
        let name = all.text_effect_id(&self.path).map(str::to_string).unwrap_or_else(|| self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        format!("{}{name}", if self.dirty() { "* " } else { "" })
    }

    fn show_state(&mut self, level: u8, text: impl Into<String>, line: usize) {
        self.state = (level.min(2), text.into(), line);
    }

    /// After a pause in the typing: does it compile, and -- Live -- on with it.
    fn check(&mut self, s: &mut State) {
        let bytes = self.text.as_bytes().to_vec();
        let parsed = match wavy_render::wfxs::read_text_effect(&bytes, &self.path) {
            Ok(e) => e,
            Err(problem) => {
                let line = problem_line(&self.text, &problem);
                self.show_state(2, problem, line);
                return;
            }
        };
        self.params = packs::parameters(&parsed.api)
            .iter()
            .filter(|p| !p.id.is_null())
            .map(|p| {
                let kind = match p.kind {
                    WFX_BOOL => "bool",
                    WFX_CHOICE => "int",
                    WFX_COLOR => "vec4",
                    WFX_CURVE => "float(float)",
                    WFX_POINT => "vec2",
                    WFX_POINT_3D => "vec3",
                    wavy_sdk::WFX_GRADIENT => "vec4(float)",
                    _ => "float",
                };
                let id = c_text(p.id);
                let label = if p.label.is_null() { id.clone() } else { c_text(p.label) };
                (id, kind.to_string(), label)
            })
            .collect();
        let now = parsed.id.clone();
        self.measure(parsed, &bytes);
        let live = kept_bool("live", true);
        if self.mine && live && s.effect_editor.installed.get(&self.path) != Some(&bytes) && self.path.exists() {
            match packs::reload_text_effect(&self.path, Some(&bytes)) {
                Ok(ids) => {
                    s.effect_editor.installed.insert(self.path.clone(), bytes.clone());
                    tell(s, &ids);
                }
                Err(why) => {
                    let line = problem_line(&self.text, &why);
                    self.show_state(2, why, line);
                    return;
                }
            }
        }
        let before = top_level_value(&String::from_utf8_lossy(&self.saved), "id");
        let saved = bytes == self.saved;
        if !self.card_problem.is_empty() && saved {
            let problem = self.card_problem.clone();
            let line = card_log_line(&problem);
            self.show_state(1, format!("Drawn on the processor: the graphics card refuses this shader -- {problem}"), line);
        } else if !before.is_empty() && before != now {
            self.show_state(1, format!("Its id is now \"{now}\": layers that use \"{before}\" no longer find it. Projects keep the id."), 0);
        } else if !self.mine {
            self.show_state(0, "Compiles.", 0);
        } else if live {
            self.show_state(0, if saved { "Compiles. Saved." } else { "Compiles. In the preview as you type; Save keeps it." }, 0);
        } else {
            self.show_state(0, if saved { "Compiles. Saved." } else { "Compiles. Save to see it in the preview." }, 0);
        }
    }

    /// What it costs on the processor, worked out beside the interface: the
    /// effect at its defaults over a test picture a quarter of 1080p, timed
    /// twice (the first run warms), scaled to the whole frame.
    fn measure(&mut self, parsed: PackEffect, bytes: &[u8]) {
        if bytes == self.cost_for.as_slice() {
            return;
        }
        self.cost_for = bytes.to_vec();
        self.cost = "measuring...".into();
        let (send, receive) = mpsc::channel();
        self.cost_job = Some(receive);
        let effect = Arc::new(parsed);
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let (w, h) = (960usize, 540usize);
            let mut picture = vec![0f32; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let p = &mut picture[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    p[0] = x as f32 / 959.0;
                    p[1] = y as f32 / 539.0;
                    p[2] = ((x / 32 + y / 32) % 2) as f32;
                    p[3] = if x > 40 && x < 920 { 1.0 } else { 0.5 };
                }
            }
            let values = packs::default_values(&effect);
            let none = wavy_core::project::Layer::default();
            let when = packs::When { b: wavy_render::raster::Rect::new(40.0, 20.0, 880.0, 500.0), scale: 1.0, seconds: 0.5, frame: 15.0 };
            let mut best = f64::INFINITY;
            for _ in 0..2 {
                let mut working = wavy_render::pixels::Image { width: w as i32, height: h as i32, format: wavy_render::pixels::Format::F32, store: wavy_render::pixels::Store::Floats(picture.clone()) };
                let clock = Instant::now();
                packs::run_in_place(&mut working, &none, &effect, &values, when);
                best = best.min(clock.elapsed().as_secs_f64() * 1000.0);
            }
            let _ = send.send((bytes, best * 4.0));
        });
    }

    /// The packs back to what the file holds (Live off, or changes discarded).
    fn put_back_saved(&mut self, s: &mut State) {
        if !self.mine || s.effect_editor.installed.get(&self.path) == Some(&self.saved) || !self.path.exists() {
            return;
        }
        if let Ok(ids) = packs::reload_text_effect(&self.path, None) {
            s.effect_editor.installed.insert(self.path.clone(), self.saved.clone());
            tell(s, &ids);
        }
    }

    fn save(&mut self, s: &mut State) -> bool {
        if !self.mine {
            return false;
        }
        let bytes = self.text.as_bytes().to_vec();
        if let Err(e) = write_whole(&self.path, &bytes) {
            self.show_state(2, format!("Could not save: {e}"), 0);
            return false;
        }
        self.saved = bytes.clone();
        if s.effect_editor.installed.get(&self.path) != Some(&bytes) {
            if let Ok(ids) = packs::reload_text_effect(&self.path, None) {
                s.effect_editor.installed.insert(self.path.clone(), bytes);
                tell(s, &ids);
            }
        }
        s.status = format!("Saved {}", self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        self.card_check();
        self.check(s);
        true
    }

    /// The file was changed by another program.
    fn changed_on_disk(&mut self, bytes: &[u8]) {
        if bytes == self.saved.as_slice() {
            return;
        }
        if self.dirty() {
            self.show_state(1, "The file was changed by another program. Saving here keeps what is in this window.", 0);
            return;
        }
        self.saved = bytes.to_vec();
        self.text = String::from_utf8_lossy(bytes).into_owned();
        self.typed = Some(Instant::now());
    }

    fn add_parameter(&mut self, s: &mut State, kind: &str) {
        let Some((text, id)) = with_parameter(&self.text, kind) else {
            self.show_state(2, "The description could not be found: the file must start with /* Wavy-Flo effect { ... } */", 0);
            return;
        };
        self.text = text;
        self.typed = Some(Instant::now());
        if !id.is_empty() {
            let line = problem_line(&self.text, &format!("\"{id}\""));
            if line > 0 {
                self.go_to = Some(line);
            }
            s.status = format!("Added {id}: param_{id} in the shader");
        }
    }

    fn apply_to_layer(&mut self, s: &mut State) {
        let all = packs::program_packs(None);
        let Some(id) = all.text_effect_id(&self.path).map(str::to_string) else {
            let why = all.text_effect_problem(&self.path).unwrap_or("").to_string();
            self.show_state(2, format!("It has not loaded yet: {why}"), 0);
            return;
        };
        if let Some(why) = apply_to_selected(s, &id) {
            self.show_state(1, why, 0);
        }
    }

    /// The --check-effect report, run on a copy so nothing is left beside the file.
    fn run_check(&mut self, s: &mut State) {
        if self.mine && self.dirty() && !self.save(s) {
            return;
        }
        let folder = std::env::temp_dir().join(format!("wavy-flo-check-{}-{}", std::process::id(), self.serial));
        let _ = std::fs::remove_dir_all(&folder);
        if std::fs::create_dir_all(&folder).is_err() {
            self.show_state(2, "No room for a check: the temporary folder cannot be used.", 0);
            return;
        }
        let copy = folder.join(self.path.file_name().unwrap_or_default());
        if std::fs::copy(&self.path, &copy).is_err() {
            self.show_state(2, "No room for a check: the temporary folder cannot be used.", 0);
            return;
        }
        self.show_state(0, "Checking: the processor draws it at its defaults and with every slider at either end...", 0);
        let (send, receive) = mpsc::channel();
        self.check_job = Some(receive);
        let original = self.path.clone();
        std::thread::spawn(move || {
            let (mut report, ok) = wavy_render::wfxs::check_effect(&copy);
            report = report.replace(&copy.display().to_string(), &original.display().to_string());
            let mut picture = None;
            if let Ok(entries) = std::fs::read_dir(&folder) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().ends_with(".check.png") {
                        if let Ok(img) = image_rgba(&entry.path()) {
                            picture = Some(img);
                        }
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&folder);
            let _ = send.send((report, ok, picture));
        });
    }
}

/// cardLogLine: the line a card's compiler names in its log -- "0(12) :
/// error" (NVIDIA), "ERROR: 0:12:" (AMD, Intel) -- or 0.
fn card_log_line(log: &str) -> usize {
    let b = log.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        // NVIDIA: digits, then "(" digits ")".
        if c == b'(' && i > 0 && b[i - 1].is_ascii_digit() {
            let digits: String = log[i + 1..].chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() && log[i + 1 + digits.len()..].starts_with(')') {
                return digits.parse().unwrap_or(0);
            }
        }
    }
    // Others: digits ":" digits ":".
    for (i, _) in log.match_indices(':') {
        if i > 0 && b[i - 1].is_ascii_digit() {
            let digits: String = log[i + 1..].chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() && log[i + 1 + digits.len()..].starts_with(':') {
                return digits.parse().unwrap_or(0);
            }
        }
    }
    0
}

/// A PNG's pixels, RGBA, with its size.
fn image_rgba(path: &Path) -> Result<(Vec<u8>, usize, usize), ()> {
    let file = std::fs::File::open(path).map_err(|_| ())?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().map_err(|_| ())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or(())?];
    let info = reader.next_frame(&mut buffer).map_err(|_| ())?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(());
    }
    buffer.truncate(info.buffer_size());
    Ok((buffer, info.width as usize, info.height as usize))
}

fn c_text(p: *const std::os::raw::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a description's string, NUL-ended.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

// ---- Opening and making ------------------------------------------------------------------

/// open: the window for the effect written as text in `file`, or the one
/// already open brought to the front.
pub fn open(s: &mut State, file: &Path) {
    let path = packs::full_name(file);
    if let Some(w) = s.effect_editor.windows.iter_mut().find(|w| w.path == path) {
        w.open = true;
        s.effect_editor.serial += 1;
        return;
    }
    s.effect_editor.serial += 1;
    let serial = s.effect_editor.serial;
    let mut window = Window::new(serial, path);
    window.card_check();
    s.effect_editor.windows.push(window);
}

/// New Effect...: the dialog that asks for a name, a category and a
/// starting point.
pub fn create_new(s: &mut State, category: &str) {
    let remembered = kept_text("category").unwrap_or_else(|| "Stylize".into());
    s.effect_editor.new_effect = Some(NewEffect {
        name: free_id("My Effect"),
        category: if category.is_empty() { remembered } else { category.to_string() },
        starter: kept_int("starter").unwrap_or(0).clamp(0, STARTERS.len() as i64 - 1) as usize,
        apply: true,
        category_hint: String::new(),
    });
}

/// The effect file written into the person's folder, read in, watched and
/// opened. Its full name and the ids that changed, or why not.
fn write_own(s: &mut State, id: &str, text: &str) -> Result<(PathBuf, Vec<String>), String> {
    let own = folder();
    let _ = std::fs::create_dir_all(&own);
    let file = own.join(format!("{}.wfxs", file_name_for(id)));
    write_whole(&file, text.as_bytes()).map_err(|e| format!("Could not write {}: {e}", file.display()))?;
    let path = packs::full_name(&file);
    let ids = packs::reload_text_effect(&path, None).unwrap_or_default();
    s.effect_editor.installed.insert(path.clone(), text.as_bytes().to_vec());
    let seen = std::fs::metadata(&path).ok().map(|m| (m.modified().ok(), m.len()));
    if let Some(seen) = seen {
        s.effect_editor.watch.known.insert(path.clone(), seen);
    }
    tell(s, &ids);
    open(s, &path);
    Ok((path, ids))
}

/// duplicate: an effect that is not the person's own copied into their
/// folder under a name and id of its own, and opened.
pub fn duplicate(s: &mut State, file: &Path) {
    let mut text = String::from_utf8_lossy(&file_bytes(file)).into_owned();
    let Some(id_span) = top_level_string(&text, "id") else {
        s.status = "Duplicate Effect: its description has no id to give the copy a new one.".into();
        return;
    };
    let old = top_level_value(&text, "id");
    let id = free_id(&format!("{old} Copy"));
    // From the end, so the first span stays where it was found.
    let name_span = top_level_string(&text, "name");
    if let Some((at, length)) = name_span.filter(|n| n.0 > id_span.0) {
        text.replace_range(at..at + length, &json_string(&id));
    }
    text.replace_range(id_span.0..id_span.0 + id_span.1, &json_string(&id));
    if let Some((at, length)) = name_span.filter(|n| n.0 < id_span.0) {
        text.replace_range(at..at + length, &json_string(&id));
    }
    match write_own(s, &id, &text) {
        Ok(_) => s.status = format!("Copied as \"{id}\" into your effects"),
        Err(why) => s.status = format!("Duplicate Effect: {why}"),
    }
}

/// readAgain: every effect written as text read again -- those that came
/// with Wavy-Flo and the person's own -- and any new in their folder. A
/// window with changes not saved keeps its own.
pub fn read_again(s: &mut State) -> Vec<String> {
    let mut files = packs::program_packs(None).text_files();
    for f in packs::text_files_in(&folder()) {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    let (mut ids, mut problems) = (Vec::new(), Vec::new());
    for file in files {
        if s.effect_editor.windows.iter().any(|w| w.path == file && w.dirty()) {
            continue;
        }
        let bytes = file_bytes(&file);
        match packs::reload_text_effect(&file, None) {
            Ok(changed) => {
                if !changed.is_empty() {
                    s.effect_editor.installed.insert(file.clone(), bytes);
                    ids.extend(changed);
                }
            }
            Err(why) => problems.push(format!("{}: {why}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
        }
    }
    ids.dedup();
    tell(s, &ids);
    s.status = if problems.is_empty() { format!("{} effect(s) read again", ids.len()) } else { format!("Effect not loaded: {}", problems.join("; ")) };
    ids
}

/// The person's folder shown (Explorer, Finder), made if missing.
pub fn open_folder(s: &mut State) {
    let own = folder();
    let _ = std::fs::create_dir_all(&own);
    if !wavy_script::places::open(&own) {
        s.status = format!("The folder is {}", own.display());
    }
}

/// The button that does [`reveal`].
pub const SHOW: &str = if cfg!(target_os = "macos") { "Show in Finder" } else if cfg!(any(target_os = "ios", target_os = "android")) { "Show in Files" } else { "Show in Folder" };

/// A file shown in its folder.
pub fn reveal(file: &Path) {
    wavy_script::places::reveal(file);
}

/// Asks every window with changes not saved what becomes of them: true when
/// none has any.
pub fn settled(s: &mut State) -> bool {
    let mut all = true;
    for w in &mut s.effect_editor.windows {
        if w.dirty() {
            w.open = true;
            w.asking = true;
            all = false;
        }
    }
    all
}

// ---- Effect ---------------------------------------------------------------------

/// Remove All Effects (Ctrl+Shift+E), as After Effects has it: every effect
/// off the selected layers, as one step to undo. A Text Animation and the
/// expression controls are not passes over the picture, and stay.
pub fn remove_all_effects(s: &mut State) {
    let targets = s.targets();
    let removable = |key: &str| key != "Text-Animation" && key != "Expression Controls";
    let count: usize = targets.iter().filter(|&&i| i < s.scene.layers.len()).map(|&i| s.scene.layers[i].applied_effects.members().iter().filter(|m| removable(&m.key.to_str())).count()).sum();
    if count == 0 {
        s.status = "The selected layers have no effects to remove.".into();
        return;
    }
    s.change(|scene| {
        for &i in &targets {
            if i >= scene.layers.len() {
                continue;
            }
            let l = Arc::make_mut(&mut scene.layers[i]);
            let keys: Vec<String> = l.applied_effects.members().iter().map(|m| m.key.to_str().into_owned()).filter(|k| removable(k)).collect();
            for key in keys {
                wavy_core::edit::remove_effect(l, &key);
            }
        }
    });
    s.status = format!("Removed {count} effect{}.", if count == 1 { "" } else { "s" });
}

/// Apply Last Effect (Ctrl+Alt+Shift+E): the last effect put on, put on every
/// layer picked.
pub fn apply_last_effect(s: &mut State) {
    let Some(name) = s.last_effect.clone() else { return };
    let known = crate::effects::effect_names().contains(&name);
    match s.chosen.filter(|&i| i < s.scene.layers.len()) {
        Some(_) if known => crate::effects::apply_to_picked(s, &name),
        Some(_) => s.status = format!("{name} is no longer in the Effects list."),
        None => s.status = "Select a layer to put the effect on.".into(),
    }
}

/// Effect.
pub fn edit_menu(ui: &mut egui::Ui, s: &mut State) {
    // One's own first; then those that came with Wavy-Flo, to read or copy.
    let all = packs::program_packs(None);
    let text: Vec<&PackEffect> = all.effects.iter().map(|e| &**e).filter(|e| e.text.is_some()).collect();
    let (own, shipped): (Vec<&PackEffect>, Vec<&PackEffect>) = text.into_iter().partition(|e| is_users_own(&e.file));
    for e in &own {
        if ui.button(&e.name).clicked() {
            open(s, &e.file);
        }
    }
    if !own.is_empty() && !shipped.is_empty() {
        ui.separator();
    }
    for e in &shipped {
        if ui.button(format!("{} (came with Wavy-Flo)", e.name)).clicked() {
            open(s, &e.file);
        }
    }
    if own.is_empty() && shipped.is_empty() {
        ui.add_enabled(false, egui::Button::new("No effects written as text yet"));
    }
}

/// The editor's own keys while its text has the keyboard: Ctrl+S saves the
/// effect, not the project, and the program's other keys wait. Whether an
/// editor has it.
pub fn keys(ctx: &egui::Context, s: &mut State) -> bool {
    let focused = ctx.memory(|m| m.focused());
    let Some(at) = s.effect_editor.windows.iter().position(|w| focused == Some(w.text_id())) else { return false };
    if ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S))) {
        let mut w = s.effect_editor.windows.remove(at);
        w.save(s);
        s.effect_editor.windows.insert(at, w);
    }
    true
}

// ---- Each frame ----------------------------------------------------------------------

/// The person's folder looked at about once a second: an effect added,
/// changed or taken away there by another program is read again (after a
/// moment's quiet, so a program still writing it is not read half-way).
fn watch(s: &mut State) {
    let now = Instant::now();
    if s.effect_editor.watch.looked.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) && s.effect_editor.watch.settle.is_none() {
        return;
    }
    let own = folder();
    if !own.is_dir() {
        s.effect_editor.watch.looked = Some(now);
        return;
    }
    let first = !s.effect_editor.watch.started;
    if s.effect_editor.watch.looked.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1)) {
        s.effect_editor.watch.looked = Some(now);
        s.effect_editor.watch.started = true;
        let files = packs::text_files_in(&own);
        let mut seen = HashMap::new();
        for f in &files {
            if let Ok(m) = std::fs::metadata(f) {
                seen.insert(f.clone(), (m.modified().ok(), m.len()));
            }
        }
        if first {
            // What the packs read at the start is what is there now.
            for f in &files {
                s.effect_editor.installed.entry(f.clone()).or_insert_with(|| file_bytes(f));
            }
            s.effect_editor.watch.known = seen;
            return;
        }
        let mut changed = false;
        for (f, when) in &seen {
            if s.effect_editor.watch.known.get(f) != Some(when) {
                s.effect_editor.watch.pending.push(f.clone());
                changed = true;
            }
        }
        let gone: Vec<PathBuf> = s.effect_editor.watch.known.keys().filter(|f| !seen.contains_key(*f)).cloned().collect();
        if !gone.is_empty() {
            s.effect_editor.watch.pending.extend(gone);
            changed = true;
        }
        s.effect_editor.watch.known = seen;
        if changed {
            s.effect_editor.watch.settle = Some(now);
        }
    }
    let Some(settle) = s.effect_editor.watch.settle else { return };
    if now.duration_since(settle) < Duration::from_millis(300) {
        return;
    }
    s.effect_editor.watch.settle = None;
    let pending = std::mem::take(&mut s.effect_editor.watch.pending);
    let (mut ids, mut problems) = (Vec::new(), Vec::new());
    for file in pending {
        if !file.exists() {
            s.effect_editor.installed.remove(&file);
            if let Ok(gone) = packs::reload_text_effect(&file, None) {
                ids.extend(gone);
            }
            continue;
        }
        let bytes = file_bytes(&file);
        if s.effect_editor.installed.get(&file) == Some(&bytes) {
            continue;
        }
        if let Some(w) = s.effect_editor.windows.iter_mut().find(|w| w.path == file) {
            w.changed_on_disk(&bytes);
            if w.dirty() {
                continue;
            }
        }
        match packs::reload_text_effect(&file, None) {
            Ok(changed) => {
                s.effect_editor.installed.insert(file.clone(), bytes);
                ids.extend(changed);
            }
            Err(why) => problems.push(format!("{}: {why}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
        }
    }
    ids.dedup();
    tell(s, &ids);
    if !problems.is_empty() {
        s.status = format!("Effect not loaded: {}", problems.join("; "));
    } else if !ids.is_empty() {
        s.status = format!("Effects read again: {}", ids.join(", "));
    }
}

/// The editor's windows and dialogs, each frame.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    // `--edit-effect <file>`: that effect open in the editor from the start.
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(|| {
        let args: Vec<std::ffi::OsString> = wavy_core::place::words().collect();
        if let Some(file) = args.iter().position(|a| a == "--edit-effect").and_then(|at| args.get(at + 1)) {
            open(s, Path::new(file));
        }
    });
    watch(s);
    let mut windows = std::mem::take(&mut s.effect_editor.windows);
    for w in &mut windows {
        show_window(ctx, s, w);
    }
    windows.retain(|w| w.open);
    windows.append(&mut s.effect_editor.windows);
    s.effect_editor.windows = windows;
    new_effect_dialog(ctx, s);
    problems_dialog(ctx, s);
    reports(ctx, s);
    let busy = s.effect_editor.windows.iter().any(|w| w.typed.is_some() || w.cost_job.is_some() || w.check_job.is_some()) || s.effect_editor.watch.settle.is_some();
    if busy {
        ctx.request_repaint_after(Duration::from_millis(100));
    } else if s.effect_editor.watch.started || !s.effect_editor.windows.is_empty() {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn show_window(ctx: &egui::Context, s: &mut State, w: &mut Window) {
    // What the work beside the interface found.
    if let Some(job) = &w.cost_job {
        if let Ok((bytes, ms)) = job.try_recv() {
            w.cost_job = None;
            if bytes == w.cost_for {
                w.cost = if ms < 1.0 { "< 1 ms a 1080p frame".into() } else { format!("about {} ms a 1080p frame", if ms < 10.0 { format!("{ms:.1}") } else { format!("{ms:.0}") }) };
            }
        }
    }
    if let Some(job) = &w.check_job {
        if let Ok((report, ok, picture)) = job.try_recv() {
            w.check_job = None;
            s.effect_editor.serial += 1;
            let name = w.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            s.effect_editor.reports.push(Report {
                serial: s.effect_editor.serial,
                title: format!("{name} - {}", if ok { "holds" } else { "needs looking at" }),
                text: report,
                picture,
                texture: None,
                open: true,
            });
            w.show_state(if ok { 0 } else { 1 }, if ok { "Check: everything holds." } else { "Check: something needs looking at -- see the report." }, 0);
        }
    }
    // A pause in the typing: checked.
    if w.typed.is_some_and(|t| t.elapsed() >= Duration::from_millis(350)) {
        w.typed = None;
        w.check(s);
    }
    let mut open = w.open;
    let title = w.title();
    let screen = ctx.content_rect();
    egui::Window::new(format!("{title} - Effect Editor"))
        .id(egui::Id::unique(("effect editor", w.serial)))
        .open(&mut open)
        .default_size([1180.0f32.min(screen.width() - 40.0), 760.0f32.min(screen.height() - 60.0)])
        .max_size([screen.width() - 20.0, screen.height() - 40.0])
        .collapsible(false)
        .resizable(true)
        .show_centered(ctx, |ui| window_body(ui, s, w));
    if !open {
        if w.dirty() {
            w.asking = true;
        } else {
            w.open = false;
        }
    }
    if w.asking {
        let name = w.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut answer = None;
        egui::Modal::new(egui::Id::unique(("effect editor settle", w.serial))).show(ctx, |ui| {
            ui.heading("Effect not saved");
            ui.label(format!("Save the changes to {name}?"));
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    answer = Some(0);
                }
                if ui.button("Discard").clicked() {
                    answer = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(2);
                }
            });
        });
        match answer {
            Some(0) => {
                w.asking = false;
                if w.save(s) {
                    w.open = false;
                }
            }
            Some(1) => {
                w.asking = false;
                w.text = String::from_utf8_lossy(&w.saved).into_owned();
                w.put_back_saved(s);
                w.open = false;
            }
            Some(_) => w.asking = false,
            None => {}
        }
    }
}

fn window_body(ui: &mut egui::Ui, s: &mut State, w: &mut Window) {
    // Panels that share the window between them exactly: a body that asked
    // for a few pixels more than the window has would grow it every frame.
    // The window keeps the size it was given or dragged to.
    ui.set_min_size(ui.available_size());
    egui::Panel::top(("effect editor bar", w.serial)).frame(egui::Frame::NONE).show(ui, |ui| top_bar(ui, s, w));
    egui::Panel::bottom(("effect editor foot", w.serial)).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4))).show(ui, |ui| foot(ui, w));
    if kept_bool("guide", true) {
        egui::Panel::right(("effect editor guide", w.serial)).frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 8, ..Default::default() })).resizable(true).default_size(320.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(("effect guide", w.serial)).auto_shrink([false, false]).show(ui, |ui| guide(ui, w));
        });
    }
    egui::CentralPanel::no_frame().show(ui, |ui| {
        let height = ui.available_height();
        code(ui, w, height);
    });
}

/// Along the top: what this is, then what can be done with it; the banner
/// for an effect that came with Wavy-Flo.
fn top_bar(ui: &mut egui::Ui, s: &mut State, w: &mut Window) {
    ui.horizontal(|ui| {
        // The name and the file at the left, cut short where the buttons begin.
        let room = (ui.available_width() - 470.0).max(120.0);
        ui.allocate_ui_with_layout(egui::vec2(room, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(RichText::new(w.title()).strong());
            if ui.small_button(SHOW).clicked() {
                reveal(&w.path);
            }
            ui.add(egui::Label::new(RichText::new(w.path.display().to_string()).color(theme::hex(0x7E8496))).truncate());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut guide = kept_bool("guide", true);
            if ui.toggle_value(&mut guide, "Guide").on_hover_text("What a shader can use, the effect's own parameters, and the description's keys. Click a name to put it where the cursor is.").changed() {
                keep("guide", V::from(guide));
            }
            if ui.add_enabled(w.mine, egui::Button::new("Save")).on_hover_text("Save (Ctrl+S). Wavy-Flo reads the effect again at once.").clicked() {
                w.save(s);
            }
            let checking = w.check_job.is_some();
            if ui
                .add_enabled(!checking, egui::Button::new(if checking { "Checking..." } else { "Check" }))
                .on_hover_text("Saves, then checks the effect as its author would before handing it out: runs it at its defaults and with every slider at either end, and times it at 1920x1080.")
                .clicked()
            {
                w.run_check(s);
            }
            if ui.button("Apply to Layer").on_hover_text("Put this effect on the selected layer.").clicked() {
                w.apply_to_layer(s);
            }
            let mut live = kept_bool("live", true);
            if ui
                .add_enabled(w.mine, egui::Checkbox::new(&mut live, "Live"))
                .on_hover_text("Draw the effect in the preview as it is typed, before it is saved. Closing without saving puts back what the file holds.")
                .changed()
            {
                keep("live", V::from(live));
                if live {
                    w.check(s);
                } else {
                    w.put_back_saved(s);
                }
            }
            ui.add_enabled_ui(w.mine, |ui| {
                ui.menu_button("+ Parameter", |ui| {
                    for (label, kind) in [
                        ("Slider", "float"),
                        ("Angle", "angle"),
                        ("Checkbox", "bool"),
                        ("Choice", "choice"),
                        ("Colour", "color"),
                        ("Curve", "curve"),
                        ("Point", "point"),
                        ("Group (a twirl around controls)", "group"),
                    ] {
                        if ui.button(label).clicked() {
                            w.add_parameter(s, kind);
                        }
                    }
                })
                .response
                .on_hover_text("Adds a control to the effect's description, named so no other is: use it in the shader as param_<id>.");
            });
        });
    });
    // A banner for an effect that came with Wavy-Flo: it is read here, and
    // changed in a copy of the person's own.
    if !w.mine {
        egui::Frame::new().fill(theme::hex(0x2E2A1E)).inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("This effect came with Wavy-Flo, so it is shown here to read. To change it, make a copy of your own.").color(theme::hex(0xE6C77A)));
                if ui.button("Duplicate to My Effects").clicked() {
                    let path = w.path.clone();
                    duplicate(s, &path);
                    w.open = false;
                }
            });
        });
    }
    ui.add_space(2.0);
}

/// Along the bottom: whether it compiles, and where the cursor is.
fn foot(ui: &mut egui::Ui, w: &mut Window) {
    ui.horizontal(|ui| {
        let room = (ui.available_width() - 330.0).max(120.0);
        ui.allocate_ui_with_layout(egui::vec2(room, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let colour = [0x40FFD0, 0xFFB454, 0xFF6B81][usize::from(w.state.0.min(2))];
            ui.label(RichText::new("\u{25CF}").color(theme::hex(colour)));
            let (text, line) = (w.state.1.clone(), w.state.2);
            if line > 0 {
                let marked = format!("line {line}");
                let (before, after) = match text.find(&marked) {
                    Some(at) => (text[..at].to_string(), text[at + marked.len()..].to_string()),
                    None => (format!("{text} ("), ")".to_string()),
                };
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(before);
                if ui.link(marked).clicked() {
                    w.go_to = Some(line);
                }
                ui.add(egui::Label::new(after).truncate());
            } else {
                ui.add(egui::Label::new(text).truncate());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("Line {}, Column {}", w.place.0, w.place.1)).color(theme::hex(0x7E8496)));
            ui.label(RichText::new(&w.cost).color(theme::hex(0x7E8496)))
                .on_hover_text("What it takes on the processor, all cores, for a 1920x1080 frame at its defaults -- measured on a test picture as you type.");
        });
    });
}

/// The text, with the line numbers beside it and the line a problem is on marked.
fn code(ui: &mut egui::Ui, w: &mut Window, height: f32) {
    let id = w.text_id();
    let font = egui::FontId::monospace(13.0);
    let ctx = ui.ctx().clone();
    // A name from the guide put where the cursor is; a line gone to.
    if let Some(insert) = w.insert.take().filter(|_| w.mine) {
        let mut state = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
        let at = state.cursor.char_range().map_or(w.text.chars().count(), |r| r.as_sorted_char_range().start.0);
        let end = state.cursor.char_range().map_or(at, |r| r.as_sorted_char_range().end.0);
        let (from, to) = (byte_at(&w.text, at), byte_at(&w.text, end));
        w.text.replace_range(from..to, &insert);
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at + insert.chars().count()))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        w.typed = Some(Instant::now());
    }
    let jump = w.go_to.take();
    if let Some(line) = jump {
        let mut state = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(line_end_char(&w.text, line)))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
    }
    // Ctrl+/ turns the lines into comments and back.
    let focused = ctx.memory(|m| m.has_focus(id));
    if focused && w.mine && ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Slash))) {
        if let Some(range) = egui::text_edit::TextEditState::load(&ctx, id).and_then(|st| st.cursor.char_range()) {
            let sorted = range.as_sorted_char_range();
            toggle_comment(&mut w.text, sorted.start.0, sorted.end.0);
            w.typed = Some(Instant::now());
        }
    }
    // Tab over several lines indents them, Shift+Tab takes a step back --
    // before the field would put a tab where the selection was.
    if focused && w.mine {
        let back = ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
        let over_lines = egui::text_edit::TextEditState::load(&ctx, id).and_then(|st| st.cursor.char_range()).is_some_and(|r| {
            let r = r.as_sorted_char_range();
            w.text.chars().skip(r.start.0).take(r.end.0 - r.start.0).any(|c| c == '\n')
        });
        if back || (over_lines && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))) {
            indent_lines(&ctx, id, &mut w.text, if back { -1 } else { 1 });
            w.typed = Some(Instant::now());
        }
    }
    let lines = w.text.matches('\n').count() + 1;
    let digits = lines.to_string().len().max(3);
    let char_width = ctx.fonts_mut(|f| f.glyph_width(&font, '9'));
    let gutter = 18.0 + char_width * digits as f32;
    let error = if w.state.0 == 2 { w.state.2 } else { 0 };
    let before = w.text.clone();
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), height)), 0.0, theme::hex(0x17171A));
    egui::ScrollArea::both().id_salt(("effect code", w.serial)).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.add_space(gutter);
            // Room behind the text for the mark on the line a problem is on.
            let behind = ui.painter().add(egui::Shape::Noop);
            let key = hash(&w.text);
            let highlighted = &mut w.highlighted;
            let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                let t = text.as_str();
                let h = hash(t);
                let job = match highlighted {
                    Some((k, job)) if *k == h => job.clone(),
                    _ => {
                        let job = highlight(t, &font);
                        *highlighted = Some((h, job.clone()));
                        job
                    }
                };
                ui.ctx().fonts_mut(|f| f.layout_job(job))
            };
            let _ = key;
            let mut read_only: &str = &before;
            let mut edit = if w.mine {
                egui::TextEdit::multiline(&mut w.text)
            } else {
                egui::TextEdit::multiline(&mut read_only)
            };
            edit = edit.id(id).code_editor().lock_focus(true).desired_width(f32::INFINITY).desired_rows(((height - 8.0) / 16.0).max(4.0) as usize).frame(egui::Frame::NONE).layouter(&mut layouter);
            let out = edit.show(ui);
            crate::touch::several_lines(&out.response.response);
            // Where the cursor is.
            if let Some(range) = out.cursor_range {
                let at = range.primary.index.0;
                let upto: String = w.text.chars().take(at).collect();
                let line = upto.matches('\n').count() + 1;
                let column = upto.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
                w.place = (line, column);
            }
            // The numbers beside the rows, the line a problem is on marked.
            let painter = ui.painter();
            let current = w.place.0;
            let mut number = 1;
            for row in out.galley.rows.iter() {
                let r = row.rect().translate(out.galley_pos.to_vec2());
                if number == error {
                    let full = egui::Rect::from_min_max(egui::pos2(r.left(), r.top()), egui::pos2(r.left() + out.response.response.rect.width().max(r.width()), r.bottom()));
                    painter.set(behind, egui::Shape::rect_filled(full, 0.0, theme::hex(0x3A1D24)));
                    painter.circle_filled(egui::pos2(out.galley_pos.x - gutter + 6.0, r.center().y), 3.0, theme::hex(0xFF6B81));
                }
                let colour = if number == error {
                    theme::hex(0xFF6B81)
                } else if number == current {
                    theme::hex(0xC8CCD4)
                } else {
                    theme::hex(0x5A5E6B)
                };
                painter.text(egui::pos2(out.galley_pos.x - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, number.to_string(), font.clone(), colour);
                if row.ends_with_newline {
                    number += 1;
                }
            }
            if jump.is_some() {
                if let Some(range) = out.cursor_range {
                    let at = out.galley.pos_from_cursor(range.primary).translate(out.galley_pos.to_vec2());
                    ui.scroll_to_rect(at.expand(40.0), Some(egui::Align::Center));
                }
            }
        });
    });
    if w.mine && w.text != before {
        tidy_typing(&ctx, id, &before, &mut w.text);
        w.typed = Some(Instant::now());
    }
}

/// indentLines: the lines the selection touches (the cursor's, without one)
/// moved two spaces in, or a step back.
fn indent_lines(ctx: &egui::Context, id: egui::Id, text: &mut String, way: i32) {
    let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) else { return };
    let Some(range) = state.cursor.char_range() else { return };
    let sorted = range.as_sorted_char_range();
    let (start, end) = (sorted.start.0, sorted.end.0);
    let (new_start, new_end) = indented(text, start, end, way);
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(new_start), egui::text::CCursor::new(new_end))));
    state.store(ctx, id);
}

/// `text` with its lines from the one at char `start` to the one the selection
/// ends on indented (`way` 1) or not (-1); where the selection is then.
fn indented(text: &mut String, start: usize, end: usize, way: i32) -> (usize, usize) {
    let last = if end > start { end - 1 } else { start };
    let mut out = String::with_capacity(text.len() + 64);
    let (mut a, mut b) = (start, end);
    let mut at = 0; // chars of the old text before this line
    for line in text.split_inclusive('\n') {
        let length = line.chars().count();
        let ends = at + length;
        // The last line, without its break, holds a cursor at its end too.
        let touched = at <= last && (ends > start || (ends == start && !line.ends_with('\n')));
        if touched && way > 0 {
            out.push_str("  ");
            out.push_str(line);
            if start >= at {
                a += 2;
            }
            if end >= at {
                b += 2;
            }
        } else if touched {
            let cut = if line.starts_with("  ") { 2 } else if line.starts_with(' ') || line.starts_with('\t') { 1 } else { 0 };
            out.push_str(&line[cut..]);
            if start > at {
                a -= cut.min(start - at);
            }
            if end > at {
                b -= cut.min(end - at);
            }
        } else {
            out.push_str(line);
        }
        at = ends;
    }
    *text = out;
    (a, b)
}

/// What a person writing code expects of the keys, after the fact: a tab is
/// two spaces, Enter keeps the line's indent (a step more after an opening
/// brace, the closing one on a line of its own), a closing brace at the
/// start of a line goes back a step.
fn tidy_typing(ctx: &egui::Context, id: egui::Id, before: &str, text: &mut String) {
    let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) else { return };
    let Some(range) = state.cursor.char_range() else { return };
    let mut at = range.primary.index.0;
    let grown = text.chars().count() as isize - before.chars().count() as isize;
    let mut changed = false;
    if text.contains('\t') {
        let tabs_before = text.chars().take(at).filter(|c| *c == '\t').count();
        *text = text.replace('\t', "  ");
        at += tabs_before;
        changed = true;
    }
    if grown == 1 && at >= 1 {
        let typed = text.chars().nth(at - 1);
        if typed == Some('\n') {
            let start = byte_at(text, at - 1);
            let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            let line = &text[line_start..start];
            let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let trimmed = line.trim();
            let mut more = indent.clone();
            if trimmed.ends_with('{') || trimmed.ends_with('(') || trimmed.ends_with('[') {
                more.push_str("  ");
            }
            let after = byte_at(text, at);
            let rest_of_line = text[after..].split('\n').next().unwrap_or("");
            let mut put = more.clone();
            let mut back = 0;
            if trimmed.ends_with('{') && rest_of_line.trim_start().starts_with('}') {
                put.push('\n');
                put.push_str(&indent);
                back = 1 + indent.chars().count();
            }
            if !put.is_empty() {
                text.insert_str(after, &put);
                at += put.chars().count() - back;
                changed = true;
            }
        } else if typed == Some('}') {
            let end = byte_at(text, at - 1);
            let line_start = text[..end].rfind('\n').map_or(0, |n| n + 1);
            let lead = &text[line_start..end];
            if !lead.is_empty() && lead.chars().all(|c| c == ' ' || c == '\t') {
                let back = lead.chars().count().min(2);
                let from = byte_at(text, at - 1 - back);
                text.replace_range(from..end, "");
                at -= back;
                changed = true;
            }
        }
    }
    if changed {
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
        state.store(ctx, id);
    }
}

/// The lines from character `from` to `to` turned into comments, or back
/// when every one already is.
fn toggle_comment(text: &mut String, from: usize, to: usize) {
    let (from, to) = (byte_at(text, from), byte_at(text, to.max(from)));
    let first = text[..from].rfind('\n').map_or(0, |n| n + 1);
    let last_end = if to > from && text[..to].ends_with('\n') { to - 1 } else { to };
    let last = text[last_end..].find('\n').map_or(text.len(), |n| n + last_end);
    let block = text[first..last].to_string();
    let all = block.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with("//"));
    let changed: Vec<String> = block
        .split('\n')
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            if all {
                let rest = &l[indent..];
                if let Some(r) = rest.strip_prefix("// ").or_else(|| rest.strip_prefix("//")) {
                    format!("{}{r}", &l[..indent])
                } else {
                    l.to_string()
                }
            } else if l.trim().is_empty() {
                l.to_string()
            } else {
                format!("{}// {}", &l[..indent], &l[indent..])
            }
        })
        .collect();
    text.replace_range(first..last, &changed.join("\n"));
}

/// The guide: what a shader can use, with the effect's own parameters first.
/// A name clicked goes where the cursor is.
fn guide(ui: &mut egui::Ui, w: &mut Window) {
    let quiet = theme::hex(0x8E93A3);
    let mut link = |ui: &mut egui::Ui, shown: &str, inserted: &str| {
        if ui.link(RichText::new(shown).monospace().color(theme::hex(0x6CB6FF))).clicked() {
            w.insert = Some(inserted.to_string());
        }
    };
    ui.label(RichText::new("This effect's parameters").strong());
    if w.params.is_empty() {
        ui.add(egui::Label::new(RichText::new("None yet: + Parameter adds one.").color(quiet)).wrap());
    }
    for (id, kind, label) in w.params.clone() {
        ui.horizontal_wrapped(|ui| {
            let name = format!("param_{id}");
            link(ui, &name, &if kind == "float(float)" { format!("{name}(") } else { name.clone() });
            ui.add(egui::Label::new(RichText::new(format!("{kind}  {label}")).color(quiet)).wrap());
        });
    }
    ui.add_space(8.0);
    ui.label(RichText::new("The shader").strong());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Define exactly").color(quiet));
        link(ui, "vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size)", "vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {\n  return colour;\n}\n");
        ui.add(
            egui::Label::new(
                RichText::new(". colour is the pixel, straight alpha; coord its centre in the raster (the top row first); size the raster's size. Return the pixel's new colour, straight alpha.")
                    .color(quiet),
            )
            .wrap(),
        );
    });
    ui.add_space(8.0);
    ui.label(RichText::new("What it can use").strong());
    const HELPERS: [(&str, &str, &str); 21] = [
        ("wavyPixel(ivec2 p)", "wavyPixel(ivec2(coord))", "any pixel of the picture coming in; clear beyond it"),
        ("wavySample(vec2 p)", "wavySample(coord)", "the picture between pixels (p in raster pixels); clear beyond it"),
        ("wavySampleEdge(vec2 p)", "wavySampleEdge(coord)", "the same, the edge held instead"),
        (
            "wavyFour(ivec2 p, out vec4 a, out vec4 b, out vec4 c, out vec4 d)",
            "vec4 a, b, c, d;\n  wavyFour(ivec2(coord), a, b, c, d);",
            "pixel p, the one right of it, the one below it and the one right of that, in one go: quicker than wavyPixel four times",
        ),
        ("wavyOriginal(ivec2 p)", "wavyOriginal(ivec2(coord))", "in a later pass, the picture as the first pass had it"),
        ("wavyRandom(vec2 p, float seed)", "wavyRandom(coord, 1.0)", "0..1, the same for the same pixel and seed, on the card and here"),
        ("wavyNoise(vec2 p, float seed)", "wavyNoise(coord / 64.0, 1.0)", "smooth noise, 0..1"),
        (
            "wavyNoise3(vec3 p, float seed, int kind, int zPeriod)",
            "wavyNoise3(vec3(coord / 64.0, wavySeconds), 1.0, 3, 0)",
            "noise in space, -1..1; kind 0 Block, 1 Linear, 2 Soft Linear, 3 Spline; z repeats every zPeriod whole units (0: never), so it loops",
        ),
        (
            "wavyFractal(vec3 p, float seed, int kind, int fractal, float octaves, float influence, float scale, float rotation, vec2 offset, int zPeriod)",
            "wavyFractal(vec3(coord / 128.0, wavySeconds), 1.0, 3, 0, 6.0, 0.7, 0.56, 0.0, vec2(0.0), 0)",
            "fractal noise, 0..1; fractal 0 Basic, 1 Turbulent Basic, 2 Turbulent Smooth, 3 Turbulent Sharp, 4 Dynamic, 5 Max, 6 Smoky, 7 Rocky",
        ),
        (
            "wavyBlend(vec4 base, vec4 top, int mode, float opacity)",
            "wavyBlend(colour, vec4(1.0, 0.5, 0.0, 1.0), 3, 1.0)",
            "top over base by a blend mode: 0 Normal, 1 Add, 2 Multiply, 3 Screen, 4 Overlay, 5 Soft Light, 6 Hard Light, 7 Color Dodge, 8 Color Burn, 9 Darken, 10 Lighten, 11 Difference, 12 Exclusion, 13 Subtract, 14 Divide, 15 Linear Burn, 16 Linear Light",
        ),
        ("wavyRgbToHsl(vec3 c), wavyHslToRgb(vec3 c)", "wavyHslToRgb(wavyRgbToHsl(colour.rgb))", "hue, saturation, lightness, each 0..1"),
        ("wavyRotate(vec2 p, float degrees)", "wavyRotate(coord - size / 2.0, 45.0) + size / 2.0", "turned about the origin"),
        ("wavyLuma(vec3 c)", "wavyLuma(colour.rgb)", "brightness"),
        ("wavyHash(uint x)", "wavyHash(uint(coord.x))", "a well-mixed number"),
        ("wavyPremultiply(vec4 c)", "wavyPremultiply(colour)", ""),
        ("wavyUnpremultiply(vec4 c)", "wavyUnpremultiply(colour)", ""),
        ("wavySeconds", "wavySeconds", "the layer's own time"),
        ("wavyFrame", "wavyFrame", ""),
        ("wavyScale", "wavyScale", "raster pixels per layer pixel: multiply sizes given in layer pixels by it"),
        ("wavyBox", "wavyBox", "the layer's content in the raster: x, y, width, height"),
        ("wavyPass, wavyPasses", "wavyPass", "which run this is, of how many (\"passes\")"),
    ];
    for (shown, inserted, note) in HELPERS {
        ui.horizontal_wrapped(|ui| {
            link(ui, shown, inserted);
            if !note.is_empty() {
                ui.add(egui::Label::new(RichText::new(note).color(quiet)).wrap());
            }
        });
    }
    ui.add_space(8.0);
    ui.label(RichText::new("The description").strong());
    const KEYS: [(&str, &str, &str); 14] = [
        ("\"perPixel\": true", "\"perPixel\": true,", "each pixel depends only on itself, where it is and the values (found by itself when the shader reads no other pixel)"),
        ("\"movesAlone\": true", "\"movesAlone\": true,", "it changes with time while no value does"),
        ("\"wholeLayer\": true", "\"wholeLayer\": true,", "any pixel may come from anywhere in the layer"),
        ("\"halves\": true", "\"halves\": true,", "it only moves, mixes or blurs colours: the graphics card takes about a third less for it"),
        ("\"inert\"", "\"inert\": \"param_amount <= 0.0\",", "when it changes nothing (skipped)"),
        ("\"varies\"", "\"varies\": \"param_speed != 0.0\",", "with movesAlone: when it moves"),
        ("\"reach\"", "\"reach\": \"param_radius\",", "how far, in layer pixels, it carries a pixel"),
        ("\"reads\"", "\"reads\": \"param_radius\",", "how far off, in layer pixels, it takes a pixel from (WAVY_ALL: anywhere); without it a large layer is always made whole, right but slower"),
        ("\"readsBeneath\"", "\"readsBeneath\": \"param_amount\",", "with wholeLayer, on an Effect Layer over a part of the frame: how far past the picture it is to make it takes pixels from (WAVY_ALL: anywhere); without it it is given that part alone"),
        ("\"alongEdges\": true", "\"alongEdges\": true,", "with wholeLayer, on an Effect Layer over a part of the frame: it draws along its layer's edges, within them, and these are that part's whatever else the layer wears; without it, beside a blur, its edges may lie out of sight"),
        ("\"clearBeyond\": true", "\"clearBeyond\": true,", "past the picture's edges all is clear to it, wherever they are: with a far reach a large layer is made much sooner"),
        ("\"anySize\": true", "\"anySize\": true,", "it looks the same however large the picture is, nothing in it going by the picture's own pixels: before a blur it is drawn no finer than that leaves it, much sooner"),
        ("\"passes\"", "\"passes\": \"2\",", "how many times the shader runs in a row"),
        ("\"controls\"", "\"controls\": {\"amount\": \"param_on ? WAVY_SHOWN : WAVY_DIMMED\"},", "which controls are shown, dimmed or hidden"),
    ];
    for (shown, inserted, note) in KEYS {
        ui.horizontal_wrapped(|ui| {
            link(ui, shown, inserted);
            ui.add(egui::Label::new(RichText::new(note).color(quiet)).wrap());
        });
    }
    ui.label(
        RichText::new("Every parameter can have help, section and still (no keyframe icon). Kinds: float, angle, bool, choice, color, curve, point, point3d, gradient (param_<id>(t) gives its colour at t, 0..1; default a list of colours), group / end.").color(quiet),
    );
    ui.add_space(8.0);
    ui.label(RichText::new("The same picture everywhere").strong());
    ui.label(
        RichText::new(
            "Use wavyRandom, wavyNoise, wavyNoise3 and wavyFractal rather than fract(sin(...) * 43758.5): the card's sin is not the processor's. The processor does not take structs, switch, dFdx / dFdy / fwidth, or texture functions besides texelFetch, texture and textureSize.",
        )
        .color(quiet),
    );
    ui.add_space(8.0);
    ui.label(RichText::new("Fast by itself").strong());
    ui.label(
        RichText::new(
            "Wavy-Flo runs it on the graphics card or on every core of the processor, whichever it times as quicker; keeps its picture from frame to frame unless something it depends on changes (say movesAlone and varies when it moves by itself); draws it smaller while you drag or play (multiply sizes by wavyScale); skips it when inert; and runs pixel-by-pixel effects together, a strip at a time. Right-click an effect's heading in Effect Controls and choose Show Render Time to see what it costs.",
        )
        .color(quiet),
    );
}

// ---- The dialogs ---------------------------------------------------------------------

/// New Effect: a name, a category and a starting point.
fn new_effect_dialog(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.effect_editor.new_effect.take() else { return };
    let mut keep_open = true;
    let mut create = false;
    let mut cancel = false;
    egui::Window::new("New Effect").collapsible(false).resizable(false).default_width(520.0).open(&mut keep_open).show_modal(ctx, |ui| {
        ui.set_max_width(520.0);
        ui.label(
            RichText::new(
                "An effect is one text file: a description of its controls, then a shader. Wavy-Flo runs the shader on the graphics card, and the same text on every core of the processor where there is none -- nothing to build, nothing to make fast.",
            )
            .color(theme::hex(0xA9AEBC)),
        );
        egui::Grid::new("new effect").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Name");
            let name = ui.text_edit_singleline(&mut d.name);
            crate::modal::first_text(ui, &name, &d.name);
            ui.end_row();
            ui.label("Category");
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut d.category);
                let mut categories: Vec<String> = ["Color Correction", "Stylize", "Blur & Sharpen", "Noise & Distort", "Generate", "Transition"].iter().map(|c| c.to_string()).collect();
                for e in &packs::program_packs(None).effects {
                    if !categories.contains(&e.category) {
                        categories.push(e.category.clone());
                    }
                }
                ui.menu_button("\u{25BE}", |ui| {
                    for c in categories {
                        if ui.button(&c).clicked() {
                            d.category = c;
                        }
                    }
                });
            });
            ui.end_row();
            ui.label("Start from");
            egui::ComboBox::from_id_salt("new effect starter").selected_text(STARTERS[d.starter].0).width(300.0).show_ui(ui, |ui| {
                for (k, (name, _)) in STARTERS.iter().enumerate() {
                    ui.selectable_value(&mut d.starter, k, *name);
                }
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.apply, "Put it on the selected layer");
            ui.end_row();
        });
        ui.label(RichText::new(format!("Saved in {}", crate::filetools::native(&folder()))).color(theme::hex(0x7E8496)));
        if !d.category_hint.is_empty() {
            ui.label(RichText::new(&d.category_hint).color(theme::hex(0xFF6B81)));
        }
        match crate::modal::ok_cancel_plain(ui, "Create") {
            Some(true) => create = true,
            Some(false) => cancel = true,
            None => {}
        }
    });
    if cancel {
        keep_open = false;
    }
    if create {
        keep("category", V::from(d.category.as_str()));
        keep("starter", V::Int(d.starter as i32));
        let id = free_id(&d.name);
        let category = if d.category.trim().is_empty() { "Plugins".to_string() } else { d.category.trim().to_string() };
        let text = starter_text(d.starter, &id, &id, &category);
        match write_own(s, &id, &text) {
            Ok((_, ids)) => {
                if d.apply {
                    if let Some(first) = ids.first().cloned() {
                        if let Some(why) = apply_to_selected(s, &first) {
                            s.status = why;
                        }
                    }
                }
                return;
            }
            Err(why) => d.category_hint = why,
        }
    }
    if keep_open {
        s.effect_editor.new_effect = Some(d);
    }
}

/// Effects That Did Not Load: the packs and the files found but not loaded,
/// and why. An effect written as text opens with a double-click.
fn problems_dialog(ctx: &egui::Context, s: &mut State) {
    if !s.effect_editor.problems {
        return;
    }
    let all = packs::program_packs(None);
    let mut items: Vec<(String, Option<PathBuf>)> = all.problems.iter().map(|p| (p.clone(), None)).collect();
    for (file, why) in &all.text_problems {
        items.push((format!("{}: {why}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), Some(file.clone())));
    }
    let mut shown = true;
    let mut again = false;
    let mut opened = None;
    let mut close = false;
    egui::Window::new("Effects That Did Not Load").default_size([760.0, 380.0]).collapsible(false).open(&mut shown).show_centered(ctx, |ui| {
        ui.label(if items.is_empty() {
            "Every effect found loaded."
        } else {
            "These were found but not loaded. An effect written as text opens with a double-click, at the line that is wrong."
        });
        egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
            for (problem, file) in &items {
                let r = ui.add(egui::Label::new(problem.as_str()).sense(egui::Sense::click()));
                let r = if file.is_some() { r.on_hover_text("Double-click to open it.") } else { r };
                if r.double_clicked() {
                    opened = file.clone();
                }
            }
        });
        // A button box on Windows: Read Effects Again, then Close.
        crate::modal::right_aligned(ui, |ui| {
            if crate::modal::button(ui, "Close").clicked() {
                close = true;
            }
            if crate::modal::button(ui, "Read Effects Again").clicked() {
                again = true;
            }
        });
    });
    if !shown || close {
        s.effect_editor.problems = false;
    }
    if let Some(file) = opened {
        open(s, &file);
        s.effect_editor.problems = false;
    }
    if again {
        read_again(s);
        let all = packs::program_packs(None);
        s.effect_editor.problems = !all.problems.is_empty() || !all.text_problems.is_empty();
    }
}

/// The Check reports: the report, and the effect's picture at its defaults.
fn reports(ctx: &egui::Context, s: &mut State) {
    for r in &mut s.effect_editor.reports {
        if r.texture.is_none() {
            if let Some((pixels, w, h)) = &r.picture {
                let image = egui::ColorImage::from_rgba_unmultiplied([*w, *h], pixels);
                r.texture = Some(ctx.load_texture(format!("effect check {}", r.serial), image, egui::TextureOptions::LINEAR));
            }
        }
        let mut open = r.open;
        egui::Window::new(&r.title).id(egui::Id::unique(("effect check", r.serial))).default_size([900.0, 620.0]).collapsible(false).open(&mut open).show_centered(ctx, |ui| {
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - if r.texture.is_some() { 340.0 } else { 0.0 };
                ui.allocate_ui(egui::vec2(width.max(300.0), 560.0), |ui| {
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&r.text).monospace()).wrap_mode(egui::TextWrapMode::Extend));
                    });
                });
                if let Some(t) = &r.texture {
                    let size = t.size_vec2();
                    let scale = (320.0 / size.x).min(320.0 / size.y).min(1.0);
                    ui.image((t.id(), size * scale)).on_hover_text("The effect at its defaults, on the check's test picture.");
                }
            });
        });
        r.open = open;
    }
    s.effect_editor.reports.retain(|r| r.open);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tab and Shift+Tab over lines, the selection kept on the same text.
    #[test]
    fn lines_indented_and_taken_back() {
        let mut t = "a\nbb\nccc".to_string();
        let (a, b) = indented(&mut t, 1, 5, 1);
        assert_eq!(t, "  a\n  bb\nccc");
        assert_eq!(&t[a..b], "\n  bb\n");
        let (a, b) = indented(&mut t, a, b, -1);
        assert_eq!((t.as_str(), a, b), ("a\nbb\nccc", 1, 5));
        // The cursor alone, at the end of the text.
        let mut t = "x\n  y".to_string();
        assert_eq!(indented(&mut t, 5, 5, -1), (3, 3));
        assert_eq!(t, "x\ny");
    }

    /// Every starting point holds to all the program asks of an effect: what is
    /// built on it starts out right on a layer of any size.
    #[test]
    fn the_starting_points_pass_their_own_check() {
        let folder = std::env::temp_dir().join(format!("wavy-flo-starters-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        for (i, (name, _)) in STARTERS.iter().enumerate() {
            let file = folder.join(format!("starter-{i}.wfxs"));
            std::fs::write(&file, starter_text(i, &format!("Starter {i}"), name, "Plugins")).expect("written");
            let (report, ok) = wavy_render::wfxs::check_effect(&file);
            assert!(ok, "{name}: {report}");
            let slow = report.contains("right, but slower");
            assert!(!slow, "{name}: {report}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The text helpers as the Qt editor has them: a parameter added where
    /// the list is, named so no other is; a problem's line; the description's
    /// own strings; a starter's text read as an effect.
    #[test]
    fn the_editors_text_helpers() {
        let text = starter_text(4, "My \"Glow\"", "My \"Glow\"", "Stylize");
        assert!(text.contains("\"id\": \"My \\\"Glow\\\"\","), "{text}");
        let e = wavy_render::wfxs::read_text_effect(text.as_bytes(), Path::new("x.wfxs")).expect("a starter reads");
        assert_eq!((e.id.as_str(), e.category.as_str()), ("My \"Glow\"", "Stylize"));
        assert_eq!(top_level_value(&text, "id"), "My \"Glow\"");
        let (more, id) = with_parameter(&text, "float").expect("added");
        assert_eq!(id, "amount2");
        assert!(more.contains("{\"id\": \"amount\", \"label\": \"Amount\", \"min\": 0, \"max\": 100, \"default\": 100, \"unit\": \" %\"},\n    {\"id\": \"amount2\", \"label\": \"Amount 2\", \"min\": 0, \"max\": 100, \"default\": 50}\n  ],"), "{more}");
        assert!(wavy_render::wfxs::read_text_effect(more.as_bytes(), Path::new("x.wfxs")).is_ok());
        assert_eq!(problem_line(&more, "\"amount2\""), 9);
        assert_eq!(problem_line(&more, "its shader does not compile: line 17: wrong"), 17);
        // An empty list, and none at all.
        let empty = text.replace(
            "\"parameters\": [\n    {\"id\": \"amount\", \"label\": \"Amount\", \"min\": 0, \"max\": 100, \"default\": 100, \"unit\": \" %\"}\n  ],",
            "\"parameters\": [],",
        );
        let (made, id) = with_parameter(&empty, "group").expect("added");
        assert_eq!(id, "");
        assert!(made.contains("\"parameters\": [\n    {\"kind\": \"group\", \"label\": \"Group\"}, {\"kind\": \"end\"}\n  ],"), "{made}");
        let none = text.replace("  \"parameters\": [\n    {\"id\": \"amount\", \"label\": \"Amount\", \"min\": 0, \"max\": 100, \"default\": 100, \"unit\": \" %\"}\n  ],\n", "");
        let (made, _) = with_parameter(&none, "bool").expect("added");
        assert!(made.starts_with("/* Wavy-Flo effect\n{\n  \"parameters\": [\n    {\"id\": \"enabled\""), "{made}");
        // Highlighting covers every character once.
        let job = highlight(&text, &egui::FontId::monospace(13.0));
        assert_eq!(job.text, text);
        // Comments in and out.
        let mut code = "a\n  b\n".to_string();
        toggle_comment(&mut code, 0, 3);
        assert_eq!(code, "// a\n  // b\n");
        toggle_comment(&mut code, 0, 8);
        assert_eq!(code, "a\n  b\n");
        assert_eq!(file_name_for(" a/b:c "), "a-b-c");
    }
}
