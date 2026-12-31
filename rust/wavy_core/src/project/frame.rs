//! A frame's values (ALL-RUST.md, stage 2): a property's value with its
//! expression (engine.cpp's Property::at and expressions.cpp's host, the
//! expression itself walked by eval.rs as for the Qt program), and where a
//! layer is -- its 2D transform with its parents (engine.cpp's
//! worldTransform), its place in the scene (scene3d.cpp's world), the camera
//! that frames the scene, and the plane a 3D layer is drawn on
//! (projectLayer). Term for term, and `--precision-self-test` holds every
//! value to the C++'s bit for bit.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::eval::{self, Facts, Host, Str, Value};
use crate::keys;
use crate::motion_path;
use crate::orientation;

mod answers;

use super::matrix::Matrix4;
use super::parts::{self, Parts};
use super::model::*;
use super::qtext;
use super::roster::Roster;
use super::text::Wtf8;
use super::transform::Transform;

/// percentProperty: the fixed properties kept as fractions and shown in percent.
fn percent(slot: i32) -> bool {
    matches!(slot, 2 | 3 | 5 | 14)
}

/// What an expression works in: Scale and Opacity in percent.
fn shown(slot: i32, v: f64) -> f64 {
    if slot >= 0 && percent(slot) {
        v * 100.0
    } else {
        v
    }
}

fn stored(slot: i32, v: f64) -> f64 {
    if slot >= 0 && percent(slot) {
        v / 100.0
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

fn words(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn same(units: &[u16], ascii: &str) -> bool {
    units.len() == ascii.len() && ascii.bytes().zip(units).all(|(b, &u)| u == u16::from(b))
}

/// std::lround to a 32-bit long as the Windows C library has it.
fn lround(v: f64) -> i32 {
    let r = v.round();
    if r.is_nan() || r < -2147483648.0 || r > 2147483647.0 {
        0
    } else {
        r as i32
    }
}

/// A text layer's Source Text expression as written, when it has one that is on.
pub fn text_expression(l: &Layer) -> Option<Wtf8> {
    if l.kind != "text" || l.extra.is_empty() || !l.extra.get("textExpressionOn").map_or(true, |v| v.to_bool(true)) {
        return None;
    }
    let text = l.extra.text("textExpression");
    (!text.to_str().trim().is_empty()).then_some(text)
}

pub fn has_text_expressions(s: &Scene) -> bool {
    s.layers.iter().any(|l| text_expression(l).is_some())
}

/// The scene as drawn at a Main frame (sceneWithShownText): each Source Text
/// worked out, in the layer's own style -- rich text styles the letters of what
/// was typed -- and each keyed setting of an effect drawn here (settings.rs).
/// None when no layer has either, and the scene is drawn as it is.
pub fn with_shown(s: &Scene, frame: f64) -> Option<Scene> {
    let asks = |l: &Layer| text_expression(l).is_some() || super::settings::keyed(l);
    if !s.layers.iter().any(|l| asks(l)) {
        return None;
    }
    let frames = Frames::new(s);
    let mut shown: Option<Scene> = None;
    for (i, source) in s.layers.iter().enumerate() {
        // (Drawn at several moments of its own at once, it is worked out at each.)
        if !asks(source) || runs_late(s, i) {
            continue;
        }
        let shown = shown.get_or_insert_with(|| s.clone());
        if let std::borrow::Cow::Owned(l) = super::settings::shown_at(source, &frames, i, frame - source.start) {
            shown.layers[i] = std::sync::Arc::new(l);
        }
        if text_expression(source).is_none() {
            continue;
        }
        let l = std::sync::Arc::make_mut(&mut shown.layers[i]);
        l.text = frames.shown_text(i, frame - source.start);
        l.rich_html = Wtf8::new();
        l.extra.remove("textExpression");
    }
    shown
}

/// Whether layer `i` is one the copies of a Repeater show at moments of their
/// own: its own Repeater, or that of a group it stands in.
pub fn runs_late(s: &Scene, i: usize) -> bool {
    if !s.layers.iter().any(|l| l.repeater_runs_late()) {
        return false;
    }
    let mut l = &s.layers[i];
    // (A group inside itself, in a damaged project, ends somewhere too.)
    for _ in 0..64 {
        if l.repeater_runs_late() {
            return true;
        }
        match s.layers.iter().find(|g| !l.group_id.is_empty() && g.id == l.group_id) {
            Some(group) => l = group,
            None => return false,
        }
    }
    false
}

/// Layer `li` as it shows at a Main frame (shownTextLayer): what is boxed,
/// aligned and grabbed is what shows. None for a layer with no Source Text
/// expression and no keyed setting to work out.
pub fn shown_layer(s: &Scene, li: usize, frame: f64) -> Option<Layer> {
    let source = s.layers.get(li)?;
    let frames = Frames::new(s);
    let shown = super::settings::shown_at(source, &frames, li, frame - source.start);
    if text_expression(source).is_none() {
        return match shown {
            std::borrow::Cow::Owned(l) => Some(l),
            std::borrow::Cow::Borrowed(_) => None,
        };
    }
    let mut shown = shown.into_owned();
    shown.text = frames.shown_text(li, frame - source.start);
    shown.rich_html = Wtf8::new();
    shown.extra.remove("textExpression");
    Some(shown)
}

/// A program read once and kept, for text that is not a property's own
/// (keptExpression): Source Text and a Range Amount.
pub fn kept_expression(text: &Wtf8) -> std::sync::Arc<crate::WavyExpression> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static KEPT: OnceLock<Mutex<HashMap<Wtf8, Arc<crate::WavyExpression>>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = kept.get(text) {
        return found.clone();
    }
    // Typed and typed again, the texts asked for pile up: a few hundred at most.
    if kept.len() >= 256 {
        kept.clear();
    }
    let made = Arc::new(crate::read_expression(&text.utf16()));
    kept.insert(text.clone(), made.clone());
    made
}

/// Why `text` does not read as an expression; none when it does.
pub fn expression_problem(text: &Wtf8) -> Option<String> {
    let read = kept_expression(text);
    (!read.error().is_empty()).then(|| String::from_utf16_lossy(read.error()))
}

/// A run's text value.
fn text_value(units: &[u16]) -> Value {
    Value { kind: eval::TEXT, text: Str::Owned(Rc::from(units)), ..Value::default() }
}

/// An Expression Control (expression_controls.h).
struct Control {
    uid: Wtf8,
    name: Wtf8,
    kind: Wtf8,
    layer: Wtf8,
}

fn controls(l: &Layer) -> Vec<Control> {
    let list = l
        .surface_effects
        .get("Expression Controls")
        .and_then(|v| v.as_object())
        .and_then(|o| o.get("controls"))
        .and_then(|v| v.as_array());
    list.map_or_else(Vec::new, |items| {
        items
            .iter()
            .map(|v| {
                let o = v.as_object();
                let text = |key: &str| o.map_or_else(Wtf8::new, |o| o.text(key));
                Control { uid: text("uid"), name: text("name"), kind: text("kind"), layer: text("layer") }
            })
            .collect()
    })
}

fn control_label(kind: &Wtf8) -> &'static str {
    match kind.as_bytes() {
        b"slider" => "Slider Control",
        b"angle" => "Angle Control",
        b"checkbox" => "Checkbox Control",
        b"point" => "Point Control",
        b"point3d" => "3D Point Control",
        b"color" => "Color Control",
        b"layer" => "Layer Control",
        b"menu" => "Dropdown Menu Control",
        _ => "",
    }
}

fn control_value_name(kind: &Wtf8) -> &'static str {
    match kind.as_bytes() {
        b"slider" => "Slider",
        b"angle" => "Angle",
        b"checkbox" => "Checkbox",
        b"point" => "Point",
        b"point3d" => "3D Point",
        b"color" => "Color",
        b"layer" => "Layer",
        b"menu" => "Menu",
        _ => "",
    }
}

fn control_parts(kind: &Wtf8) -> Vec<&'static str> {
    match kind.as_bytes() {
        b"point" => vec!["X", "Y"],
        b"point3d" => vec!["X", "Y", "Z"],
        b"color" => vec!["R", "G", "B", "A"],
        b"layer" => vec![],
        _ => vec![control_value_name(kind)],
    }
}

fn joined(parts: &[&[u8]]) -> Wtf8 {
    Wtf8::from_wtf8(&parts.concat())
}

/// The property named on a layer, as the parts it reads (propertySlots).
fn property_slots(name: &[u16]) -> Option<([i32; 4], i32)> {
    use slot::*;
    let s = |a: usize| a as i32;
    if same(name, "position") {
        return Some(([0, 1, s(POSITION_Z), -1], 2));
    }
    if same(name, "scale") {
        return Some(([2, 3, s(SCALE_Z), -1], 2));
    }
    if same(name, "anchorPoint") {
        return Some(([s(ANCHOR_X), s(ANCHOR_Y), s(ANCHOR_Z), -1], 2));
    }
    if same(name, "rotation") || same(name, "zRotation") {
        return Some(([4, -1, -1, -1], 1));
    }
    if same(name, "orientation") {
        return Some(([s(ORIENTATION_X), s(ORIENTATION_Y), s(ORIENTATION_Z), -1], 3));
    }
    if same(name, "xRotation") {
        return Some(([s(ROTATION_X), -1, -1, -1], 1));
    }
    if same(name, "yRotation") {
        return Some(([s(ROTATION_Y), -1, -1, -1], 1));
    }
    if same(name, "opacity") {
        return Some(([5, -1, -1, -1], 1));
    }
    PROPERTY_KEYS.iter().position(|k| same(name, k)).map(|i| ([i as i32, -1, -1, -1], 1))
}

/// The three properties that make one value: their group and which part
/// this is (groupOf).
fn group_of(slot: i32) -> ([i32; 3], i32) {
    use slot::*;
    let groups = [
        [0, 1, POSITION_Z as i32],
        [2, 3, SCALE_Z as i32],
        [ANCHOR_X as i32, ANCHOR_Y as i32, ANCHOR_Z as i32],
        orientation::SLOTS.map(|p| p as i32),
    ];
    for g in groups {
        for (d, &s) in g.iter().enumerate() {
            if s == slot {
                return (g, d as i32);
            }
        }
    }
    ([slot, -1, -1], -1)
}

/// A frame's values of one Main.
pub struct Frames<'s> {
    pub scene: &'s Scene,
    /// The layer being drawn (expressions.cpp's expressionLayer): whose an
    /// extra curve's expression takes itself to be.
    pub drawn: Option<usize>,
    /// What is being worked out now, the outermost first: a layer and its
    /// property's place there, or one of the two below.
    asked: RefCell<Vec<Asked>>,
    /// How often something being worked out was asked for again, and how often
    /// that was when the outermost of them began.
    rounds: Cell<u64>,
    rounds_before: Cell<u64>,
    /// What expressions have given: whose the expression took itself to be,
    /// the layer, the property's place there, and the moment.
    known: RefCell<HashMap<(u32, u32, u32, u64), f64>>,
    roster: OnceCell<Rc<Roster>>,
    /// The frame the shutter is open about, of one that is asked for its moments.
    about: Option<f64>,
}

/// The layers a place is being worked out through, from the one asked for up:
/// one that comes back to itself hangs from nothing there.
struct Above<'a> {
    id: &'a Wtf8,
    below: Option<&'a Above<'a>>,
}

impl Above<'_> {
    fn has(this: Option<&Above>, id: &Wtf8) -> bool {
        let mut at = this;
        while let Some(a) = at {
            if a.id == id {
                return true;
            }
            at = a.below;
        }
        false
    }
}

/// A layer and a property's place there.
type Asked = (usize, usize);
/// In place of a property: a layer's Source Text, and its Range Amounts.
const SOURCE_TEXT: usize = usize::MAX;
const RANGE_AMOUNT: usize = usize::MAX - 1;

/// How often one value may come back to something being worked out: layers that
/// all read one another have more ways round than there is time for. Past
/// this, everything asked for is what its keys make it.
const MOST_ROUNDS: u64 = 2000;

/// How many answers are kept at most (a sound's levels are asked for at every
/// moment of a Main).
const MOST_KNOWN: usize = 1 << 16;

/// After how many expressions asking one another they go on, on a stack of
/// their own: a row of hundreds of layers, each following the one before,
/// takes more of one than a thread has.
const LEVELS: usize = 16;
const LEVELS_STACK: usize = 8 << 20;

/// `work` on another thread, for its stack: this one waits for it.
fn on_a_fresh_stack<R>(work: impl FnOnce() -> R) -> Option<R> {
    struct Handed<T>(T);
    // SAFETY: what is handed over is used by one thread at a time: this one
    // does nothing until the other has ended.
    unsafe impl<T> Send for Handed<T> {}
    let work = Handed(work);
    std::thread::scope(|scope| {
        let run = move || {
            let whole = work;
            Handed((whole.0)())
        };
        let started = std::thread::Builder::new().name("expressions".into()).stack_size(LEVELS_STACK).spawn_scoped(scope, run);
        started.ok()?.join().ok().map(|done| done.0)
    })
}

/// One run's project side (expressions.cpp's Context).
struct Run<'f, 's> {
    f: &'f Frames<'s>,
    program: &'f crate::expr::Program,
    /// The property the expression is on; none for Source Text and a Range Amount.
    property: Option<&'f Property>,
    /// The layer that has it, and where there.
    place: Option<(usize, usize)>,
    slot: i32,
    owner: Option<usize>,
    frame: f64,
    comp_frame: f64,
    fps: f64,
    dimension: i32,
    group: [i32; 3],
    group_size: i32,
    /// An added curve that is a part of a value (parts.rs), and the layer it is
    /// on: `value` is then the whole of it.
    parts: Option<(usize, Parts)>,
}

impl<'s> Frames<'s> {
    pub fn new(scene: &'s Scene) -> Frames<'s> {
        Frames { scene, drawn: None, asked: RefCell::default(), rounds: Cell::new(0), rounds_before: Cell::new(0), known: RefCell::default(), roster: OnceCell::new(), about: None }
    }

    /// The layers as the moments of the shutter have them that is open about the frame
    /// `center`: the camera, its lens, its fog and the lights are the ones that show at
    /// that frame, be a moment of it before they start or after they end.
    pub fn about(scene: &'s Scene, center: f64) -> Frames<'s> {
        Frames { about: Some(center), ..Frames::new(scene) }
    }

    /// The frame that says what shows at `frame`: that, or the one `about` was given.
    pub fn shows_at(&self, frame: f64) -> f64 {
        self.about.unwrap_or(frame)
    }

    /// The cameras showing at the Main's `frame`, the uppermost first.
    pub fn cameras_showing(&self, frame: f64) -> impl Iterator<Item = usize> + '_ {
        let shows = self.shows_at(frame);
        self.roster().cameras().filter(move |&i| {
            let l = self.layer(i);
            let start = self.starts(l);
            l.visible && shows >= start && shows < start + l.duration
        })
    }

    /// What is known of its layers as a whole.
    pub fn roster(&self) -> &Rc<Roster> {
        self.roster.get_or_init(|| Roster::of(&self.scene.layers))
    }

    /// `work` as `what` being worked out; none where it already is: an
    /// expression that reads itself, by whatever way round.
    fn within<R>(&self, what: Asked, work: impl FnOnce() -> R) -> Option<R> {
        let level = {
            let mut asked = self.asked.borrow_mut();
            if asked.is_empty() {
                self.rounds_before.set(self.rounds.get());
            }
            if asked.contains(&what) || self.rounds.get() - self.rounds_before.get() > MOST_ROUNDS {
                self.rounds.set(self.rounds.get() + 1);
                return None;
            }
            asked.push(what);
            asked.len()
        };
        let result = if level % LEVELS == 0 { on_a_fresh_stack(work) } else { Some(work()) };
        self.asked.borrow_mut().truncate(level - 1);
        result
    }

    /// Whether an expression is being worked out.
    fn asks(&self) -> bool {
        !self.asked.borrow().is_empty()
    }

    /// The frame layer `l` starts at: where it is drawn from, or, for an
    /// expression, where it lies on the timeline.
    fn starts(&self, l: &Layer) -> f64 {
        if l.late != 0.0 && self.asks() {
            l.begins()
        } else {
            l.start
        }
    }

    /// The facts of a run that is not a property's: Source Text, a Range Amount.
    fn layer_facts(&self, li: usize, t: f64) -> Facts {
        let l = self.layer(li);
        Facts {
            frame: t,
            comp_frame: t + l.begins(),
            fps: f64::from(self.scene.fps.max(1)),
            owner_start: l.begins(),
            owner_duration: l.duration,
            dimension: -1,
            group0: -1,
            owner_index: li as i32,
            self_slot: 977,
            reserved: 0,
            has_owner: 1,
        }
    }

    fn layer_run<'f>(&'f self, li: usize, facts: &Facts, program: &'f crate::expr::Program) -> Run<'f, 's> {
        Run {
            f: self,
            program,
            property: None,
            place: None,
            slot: -1,
            owner: Some(li),
            frame: facts.frame,
            comp_frame: facts.comp_frame,
            fps: facts.fps,
            dimension: -1,
            group: [-1; 3],
            group_size: 0,
            parts: None,
        }
    }

    /// The text layer `li` shows at its own frame `t` (layerShownText): what its
    /// Source Text expression makes of it, else the text as typed -- and why
    /// the expression failed, when it did.
    pub fn shown_text_and_why(&self, li: usize, t: f64) -> (Wtf8, Option<String>) {
        let l = self.layer(li);
        match text_expression(l) {
            Some(text) => self.text_by(li, t, &text),
            None => (l.text.clone(), None),
        }
    }

    /// What layer `li` would show at its own frame `t` were `expression` its
    /// Source Text's, and why it fails, when it does (evaluateTextExpression).
    pub fn text_by(&self, li: usize, t: f64, expression: &Wtf8) -> (Wtf8, Option<String>) {
        let l = self.layer(li);
        let read = kept_expression(expression);
        let why = |e: &[u16]| Some(String::from_utf16_lossy(e));
        if !read.error().is_empty() {
            return (l.text.clone(), why(read.error()));
        }
        // Text that reads itself, or two that read each other, would never
        // finish: within its own expression it is the text as typed.
        let result = self.within((li, SOURCE_TEXT), || {
            let facts = self.layer_facts(li, t);
            let mut run = self.layer_run(li, &facts, read.program());
            eval::run_text(read.program(), facts, &l.text.utf16(), &mut run)
        });
        match result {
            Some(Ok(units)) => (Wtf8::from_utf16(&units), None),
            Some(Err(e)) => (l.text.clone(), why(&e)),
            None => (l.text.clone(), Some("this expression reads itself, through other layers or directly".to_string())),
        }
    }

    pub fn shown_text(&self, li: usize, t: f64) -> Wtf8 {
        self.shown_text_and_why(li, t).0
    }

    /// A Text Animation's Range Amount for one letter, word or line of layer
    /// `li` (from 1), of how many, the Range giving it `value`; the Range's own
    /// answer where the expression fails (evaluateTextSelector).
    pub fn selector_amount(&self, li: usize, amount: &Wtf8, t: f64, index: i32, total: i32, value: f64) -> Result<f64, String> {
        let read = kept_expression(amount);
        if !read.error().is_empty() {
            return Err(String::from_utf16_lossy(read.error()));
        }
        let result = self.within((li, RANGE_AMOUNT), || {
            let facts = self.layer_facts(li, t);
            let mut run = self.layer_run(li, &facts, read.program());
            eval::run_selector(read.program(), facts, f64::from(index), f64::from(total), value, &mut run)
        });
        match result {
            Some(result) => result.map_err(|e| String::from_utf16_lossy(&e)),
            None => Err("this expression reads itself, through other layers or directly".to_string()),
        }
    }

    fn layer(&self, i: usize) -> &'s Layer {
        &self.scene.layers[i]
    }

    /// `Layer::at(index).at(t)`: a fixed property or an extra curve of
    /// layer `li` at its own frame `t`, expression and all; 0 for an index
    /// that names nothing.
    pub fn value(&self, li: usize, index: i32, t: f64) -> f64 {
        let l = self.layer(li);
        if index >= 0 && (index as usize) < PROPERTY_COUNT {
            self.property_at(&l.p[index as usize], index, Some(li), None, t)
        } else if index >= PROPERTY_COUNT as i32 && ((index as usize) - PROPERTY_COUNT) < l.extra_curves.len() {
            self.property_at(&l.extra_curves[index as usize - PROPERTY_COUNT], -1, self.drawn, Some((li, index as usize)), t)
        } else {
            0.0
        }
    }

    /// `Property::at`: the keyed value, or what the expression makes of it.
    /// `slot` is its place among the fixed properties (-1 for any other
    /// curve) and `owner` the layer it is on; `added` an added curve's layer
    /// and place there.
    fn property_at(&self, p: &Property, slot: i32, owner: Option<usize>, added: Option<(usize, usize)>, t: f64) -> f64 {
        let place = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
        let what = added.or(owner.map(|o| (o, slot.max(0) as usize)));
        let keyed = || what.map_or_else(|| p.keyed_at(t), |(li, index)| self.layer(li).keyed_at(index, t));
        if !p.has_expression() {
            return keyed();
        }
        let Some(what) = what else { return self.try_evaluate(p, slot, owner, added, t).unwrap_or_else(|_| keyed()) };
        let key = (owner.map_or(u32::MAX, place), place(what.0), place(what.1), t.to_bits());
        if let Some(&known) = self.known.borrow().get(&key) {
            return known;
        }
        // A property that reads itself, or two that read each other: within its
        // own expression a property is what its keys make it, as After Effects
        // has it.
        let rounds = self.rounds.get();
        let Some(v) = self.within(what, || self.try_evaluate(p, slot, owner, added, t).unwrap_or_else(|_| keyed())) else {
            return keyed();
        };
        // Kept, unless it hung on what else was being worked out.
        if self.rounds.get() == rounds {
            let mut known = self.known.borrow_mut();
            if known.len() >= MOST_KNOWN {
                known.clear();
            }
            known.insert(key, v);
        }
        v
    }

    /// What the expression of property `index` (a fixed property or an extra
    /// curve) of layer `li` says went wrong at the layer's own frame `t`: none
    /// when it works or the property has no expression that is on. An
    /// expression whose text does not read fails everywhere.
    pub fn expression_failure(&self, li: usize, index: usize, t: f64) -> Option<String> {
        let l = self.layer(li);
        let p = l.at(index)?;
        if p.expression.is_empty() || !p.expression_on {
            return None;
        }
        if p.expression.program().is_none() {
            let why = String::from_utf16_lossy(p.expression.error());
            return Some(if why.is_empty() { "the expression cannot be read".to_string() } else { why });
        }
        let slot = if index < PROPERTY_COUNT { index as i32 } else { -1 };
        let result = self.within((li, index), || self.try_evaluate(p, slot, Some(li), Some((li, index)), t))?;
        result.err().map(|e| String::from_utf16_lossy(&e))
    }

    fn try_evaluate(&self, p: &Property, slot: i32, owner: Option<usize>, added: Option<(usize, usize)>, t: f64) -> Result<f64, Vec<u16>> {
        let Some(read) = p.expression.program() else { return Err(Vec::new()) };
        let fps = f64::from(self.scene.fps.max(1));
        let (group, mut dimension) = group_of(slot);
        let group_size = if dimension < 0 {
            1
        } else if owner.is_some_and(|o| self.layer(o).three_d) || group == orientation::SLOTS.map(|p| p as i32) {
            3
        } else {
            2
        };
        if owner.is_none() {
            dimension = -1;
        }
        let parts = added.and_then(|(li, index)| parts::of(self.layer(li), index).map(|parts| (li, parts)));
        if let Some((_, parts)) = &parts {
            dimension = parts.at as i32;
        }
        let owner_layer = owner.map(|o| self.layer(o));
        let facts = Facts {
            frame: t,
            comp_frame: t + owner_layer.map_or(0.0, Layer::begins),
            fps,
            owner_start: owner_layer.map_or(0.0, Layer::begins),
            owner_duration: owner_layer.map_or(0.0, |l| l.duration),
            dimension,
            group0: group[0],
            owner_index: owner.map_or(-1, |o| o as i32),
            self_slot: slot,
            reserved: 0,
            has_owner: u32::from(owner.is_some()),
        };
        let comp_frame = facts.comp_frame;
        let place = added.or(owner.filter(|_| slot >= 0).map(|o| (o, slot as usize)));
        let mut run = Run { f: self, program: read.program(), property: Some(p), place, slot, owner, frame: t, comp_frame, fps, dimension, group, group_size, parts };
        eval::run(read.program(), facts, &mut run).map(|v| stored(slot, v))
    }

    /// layerLocalPosition: where the layer stands along its motion path at
    /// its own frame `t`.
    pub fn local_position(&self, li: usize, t: f64) -> (f64, f64) {
        let l = self.layer(li);
        if l.separate_position || l.p[0].has_expression() || l.p[1].has_expression() {
            return (self.value(li, 0, t), self.value(li, 1, t));
        }
        // Even Speed: one speed along the path.
        if switched(l, "evenSpeed") {
            if let Some(p) = motion_path::even_position(l.p[0].keys.keys(), l.p[1].keys.keys(), t) {
                return p;
            }
        }
        motion_path::position(l.p[0].keys.keys(), l.p[0].base, l.p[1].keys.keys(), l.p[1].base, t)
    }

    /// Auto-Orient Along Path: the way a 2D layer heads at `t`, in degrees
    /// (layerPathAngle); 0 where it is off.
    pub(super) fn heading(&self, li: usize, t: f64) -> f64 {
        let l = self.layer(li);
        if l.three_d || !switched(l, "autoOrient") {
            return 0.0;
        }
        let way = |at: f64| -> Option<f64> {
            let (ax, ay) = self.local_position(li, at - 0.01);
            let (bx, by) = self.local_position(li, at + 0.01);
            let (dx, dy) = (bx - ax, by - ay);
            (dx.hypot(dy) > 1e-7).then(|| dy.atan2(dx).to_degrees())
        };
        if let Some(d) = way(t) {
            return d;
        }
        // Standing still: the nearest way it was or will be going.
        let reach = l.duration.max(1.0);
        let mut step = 0.25;
        while step <= 2.0 * reach {
            if let Some(d) = way(t - step).or_else(|| way(t + step)) {
                return d;
            }
            step *= 2.0;
        }
        0.0
    }

    /// layerAimPoint: where the layer it keeps aimed at stands -- that
    /// layer's Anchor Point in the scene -- or none when it keeps aimed at
    /// nothing, or at something that is not there.
    pub fn aim_point(&self, li: usize, frame: f64) -> Option<[f32; 3]> {
        let l = self.layer(li);
        let id = l.aim_at_id();
        if id.is_empty() || id == l.id {
            return None;
        }
        let ti = self.scene.layers.iter().position(|t| t.id == id)?;
        let target = self.layer(ti);
        let t = frame - self.starts(target);
        let anchor = [
            self.value(ti, slot::ANCHOR_X as i32, t) as f32,
            self.value(ti, slot::ANCHOR_Y as i32, t) as f32,
            if target.three_d { self.value(ti, slot::ANCHOR_Z as i32, t) as f32 } else { 0.0 },
        ];
        let at = self.world_matrix(ti, frame).map(anchor);
        at.iter().all(|c| c.is_finite()).then_some(at)
    }

    /// aimingTurn (Keep Aimed): the turn that points a camera standing at
    /// `place`, in what it hangs from (`above`), at the layer it keeps aimed
    /// at -- its own +Z, the way it looks, run at that layer's Anchor Point,
    /// its down kept as near the down of what it hangs from as that allows.
    /// Given in what the camera hangs from, so its own turns go on top.
    fn aiming(&self, li: usize, above: &Matrix4, place: [f32; 3], frame: f64) -> Matrix4 {
        use std::cell::RefCell;
        thread_local!(static AIMING: RefCell<HashSet<Wtf8>> = RefCell::new(HashSet::new()));
        // A camera aimed at a layer that, in the end, stands on the camera
        // would ask for itself: in there it is not turned.
        let id = self.layer(li).id.clone();
        if AIMING.with(|a| a.borrow().contains(&id)) {
            return Matrix4::identity();
        }
        AIMING.with(|a| a.borrow_mut().insert(id.clone()));
        let target = self.aim_point(li, frame);
        AIMING.with(|a| a.borrow_mut().remove(&id));
        let Some(target) = target else { return Matrix4::identity() };
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |a: [f32; 3]| {
            let n = dot(a, a).sqrt();
            [a[0] / n, a[1] / n, a[2] / n]
        };
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let away = sub(target, above.map(place));
        if !(dot(away, away) > 1e-6) {
            return Matrix4::identity();
        }
        let away = unit(away);
        let mut down = above.map_vector([0.0, 1.0, 0.0]);
        if dot(down, down) > 1e-12 {
            down = unit(down);
        }
        let square_to = |v: [f32; 3]| {
            let k = dot(v, away);
            [v[0] - k * away[0], v[1] - k * away[1], v[2] - k * away[2]]
        };
        let mut square = square_to(down);
        if !(dot(square, square) > 1e-6) {
            // Straight up or down: forward stands in for down, as it would on
            // a camera tipped that far -- looking down, its down runs back
            // toward it.
            let mut ahead = above.map_vector([0.0, 0.0, 1.0]);
            if dot(ahead, ahead) > 1e-12 {
                ahead = unit(ahead);
            }
            if dot(away, down) > 0.0 {
                ahead = [-ahead[0], -ahead[1], -ahead[2]];
            }
            square = square_to(ahead);
        }
        if !(dot(square, square) > 1e-8) {
            return Matrix4::identity();
        }
        let square = unit(square);
        let across = cross(square, away);
        // From the Main into what the camera hangs from: its turn alone.
        let mut hang = [[0.0f32; 3]; 3];
        for j in 0..3 {
            let mut axis = [above.at(0, j), above.at(1, j), above.at(2, j)];
            axis = if dot(axis, axis) > 1e-12 { unit(axis) } else { [f32::from(u8::from(j == 0)), f32::from(u8::from(j == 1)), f32::from(u8::from(j == 2))] };
            for i in 0..3 {
                hang[i][j] = axis[i];
            }
        }
        let columns = [across, square, away];
        let mut rows = [0.0f32; 16];
        rows[15] = 1.0;
        for r in 0..3 {
            for c in 0..3 {
                rows[r * 4 + c] = (0..3).map(|k| hang[k][r] * columns[c][k]).sum();
            }
        }
        Matrix4::from_rows(&rows)
    }

    /// cameraFocusDistance: how far ahead the camera is focused at the frame
    /// -- kept on the layer it follows (measured as Focus on Selected Layer
    /// measures it) while that is ahead of it, else the distance keyed on its
    /// Focus Distance curve, else the one it is set to.
    pub fn focus_distance(&self, li: usize, frame: f64) -> f64 {
        let camera = self.layer(li);
        if !camera.dof_follow_id.is_empty() && camera.dof_follow_id != camera.id {
            if let Some(fi) = self.roster().place_of(&camera.dof_follow_id) {
                if let Some(view) = self.world_matrix(li, frame).inverted() {
                    let depth = f64::from(view.mul(&self.world_matrix(fi, frame)).map([0.0; 3])[2]);
                    if depth.is_finite() && depth >= 1.0 {
                        return depth;
                    }
                }
            }
        }
        if let Some(at) = camera.find_extra(&Wtf8::from("Lens/Focus Distance")) {
            let keyed = self.value(li, at as i32, frame - self.starts(camera));
            if keyed.is_finite() {
                return max_f(1.0, keyed);
            }
        }
        camera.dof_focus_distance
    }

    /// facingTurn: the turn that faces a 3D layer standing at `place` (in
    /// what it hangs from, `above`) towards the camera.
    fn facing(&self, above: &Matrix4, place: [f32; 3], frame: f64) -> Matrix4 {
        thread_local!(static FACING: Cell<bool> = const { Cell::new(false) });
        // A camera hanging from a layer that faces it would ask for itself.
        if FACING.with(|f| f.replace(true)) {
            return Matrix4::identity();
        }
        let (view, _) = self.scene_camera_view(frame);
        FACING.with(|f| f.set(false));
        let Some(eye) = view.inverted() else { return Matrix4::identity() };
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |a: [f32; 3]| {
            let n = dot(a, a).sqrt();
            [a[0] / n, a[1] / n, a[2] / n]
        };
        let origin = eye.map([0.0; 3]);
        let away = sub(above.map(place), origin);
        if !(dot(away, away) > 1e-6) {
            return Matrix4::identity();
        }
        let away = unit(away);
        // The camera's down kept square to that; looking straight along it,
        // its forward instead.
        let mut down = [0.0f32; 3];
        for axis in [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let along = sub(eye.map(axis), origin);
            let k = dot(along, away);
            down = [along[0] - k * away[0], along[1] - k * away[1], along[2] - k * away[2]];
            if dot(down, down) > 1e-8 {
                break;
            }
        }
        if !(dot(down, down) > 1e-8) {
            return Matrix4::identity();
        }
        let down = unit(down);
        let across = [down[1] * away[2] - down[2] * away[1], down[2] * away[0] - down[0] * away[2], down[0] * away[1] - down[1] * away[0]];
        // From the Main into what the layer hangs from: its turn alone.
        let mut hang = [[0.0f32; 3]; 3];
        for j in 0..3 {
            let mut axis = [above.at(0, j), above.at(1, j), above.at(2, j)];
            axis = if dot(axis, axis) > 1e-12 { unit(axis) } else { [f32::from(u8::from(j == 0)), f32::from(u8::from(j == 1)), f32::from(u8::from(j == 2))] };
            for i in 0..3 {
                hang[i][j] = axis[i];
            }
        }
        let columns = [across, down, away];
        let mut rows = [0.0f32; 16];
        rows[15] = 1.0;
        for r in 0..3 {
            for c in 0..3 {
                // hang transposed, times the turn.
                rows[r * 4 + c] = (0..3).map(|k| hang[k][r] * columns[c][k]).sum();
            }
        }
        Matrix4::from_rows(&rows)
    }

    /// The value of an additional transform's curve "Xform/<id>/<name>"
    /// (resolveProps), or `none` when the layer has no such curve.
    pub(super) fn transform_value(&self, li: usize, id: &Wtf8, name: &str, t: f64, none: f64) -> f64 {
        match self.layer(li).find_extra(&transform_curve(id, name)) {
            Some(at) => self.value(li, at as i32, t),
            None => none,
        }
    }

    fn worlds_2d(&self, li: usize, frame: f64, late: f64, below: Option<&Above>) -> Transform {
        let l = self.layer(li);
        if Above::has(below, &l.id) {
            return Transform::identity();
        }
        let t = frame - (self.starts(l) + late);
        let mut local = Transform::identity();
        let (x, y) = self.local_position(li, t);
        local.translate(x + l.main_x + l.aside[0], y + l.main_y + l.aside[1]);
        local.rotate(self.value(li, 4, t) + self.heading(li, t));
        local.scale(self.value(li, 2, t), self.value(li, 3, t));
        for at in l.additional_transforms.iter().rev() {
            let ax = self.transform_value(li, &at.id, "AnchorX", t, 0.0);
            let ay = self.transform_value(li, &at.id, "AnchorY", t, 0.0);
            let px = self.transform_value(li, &at.id, "PositionX", t, 0.0);
            let py = self.transform_value(li, &at.id, "PositionY", t, 0.0);
            let sx = self.transform_value(li, &at.id, "ScaleX", t, 1.0);
            let sy = self.transform_value(li, &at.id, "ScaleY", t, 1.0);
            let rot = self.transform_value(li, &at.id, "Rotation", t, 0.0);
            local.translate(ax + px, ay + py);
            local.rotate(rot);
            local.scale(sx, sy);
            local.translate(-ax, -ay);
        }
        local.translate(-self.value(li, slot::ANCHOR_X as i32, t), -self.value(li, slot::ANCHOR_Y as i32, t));
        let b = &l.parent_bind;
        let bind = Transform::affine(b[0], b[1], b[2], b[3], b[4], b[5]);
        if !l.parent_id.is_empty() {
            if let Some(pi) = self.roster().place_of(&l.parent_id) {
                let parent = self.worlds_2d(pi, frame, 0.0, Some(&Above { id: &l.id, below }));
                return local.then(&bind).then(&parent);
            }
        }
        local.then(&bind)
    }

    /// layerWorldTransform: where the layer's own plane lands in the frame.
    /// A 3D layer (but a camera) is the plane the camera sees.
    pub fn world_transform(&self, li: usize, frame: f64) -> Transform {
        let l = self.layer(li);
        if l.three_d && l.kind != "camera" {
            return self.project_layer(li, frame);
        }
        self.worlds_2d(li, frame, 0.0, None)
    }

    /// The same of the layer as it was `late` frames before: what it hangs from
    /// and the camera are where they are at `frame`.
    pub fn world_transform_late(&self, li: usize, frame: f64, late: f64) -> Transform {
        let l = self.layer(li);
        if l.three_d && l.kind != "camera" {
            return self.as_seen(&self.camera_view(frame), &self.world_matrix_late(li, frame, late));
        }
        self.worlds_2d(li, frame, late, None)
    }

    /// worldTransform: the layer's place in the frame through its parents,
    /// as a 2D layer has it -- never seen through the camera (what
    /// setLayerParent binds a child to).
    pub fn world_transform_2d(&self, li: usize, frame: f64) -> Transform {
        self.worlds_2d(li, frame, 0.0, None)
    }

    /// layerParentTransform: what the layer hangs from.
    pub fn parent_transform(&self, li: usize, frame: f64) -> Transform {
        let l = self.layer(li);
        let b = &l.parent_bind;
        let bind = Transform::affine(b[0], b[1], b[2], b[3], b[4], b[5]);
        if l.parent_id.is_empty() {
            return bind;
        }
        match self.roster().place_of(&l.parent_id) {
            Some(pi) => bind.then(&self.worlds_2d(pi, frame, 0.0, None)),
            None => bind,
        }
    }

    fn world_3d(&self, li: usize, frame: f64, late: f64, below: Option<&Above>) -> Matrix4 {
        use slot::*;
        let l = self.layer(li);
        if Above::has(below, &l.id) {
            return Matrix4::identity();
        }
        let t = frame - (self.starts(l) + late);
        let v = |index: usize| self.value(li, index as i32, t);
        let mut local = Matrix4::identity();
        let (x, y) = self.local_position(li, t);
        let (x, y, z) = (x + l.main_x + l.aside[0], y + l.main_y + l.aside[1], if l.three_d { v(POSITION_Z) + l.main_z + l.aside[2] } else { 0.0 });
        local.translate(x as f32, y as f32, z as f32);
        // Orient Towards Camera: what the layer hangs from is needed first,
        // to know where in the Main it stands.
        let faces = l.three_d && l.kind != "camera" && l.kind != "light" && switched(l, "faceCamera");
        let aims = l.three_d && l.kind == "camera" && !l.aim_at_id().is_empty();
        let mut above = Matrix4::identity();
        if faces || aims {
            let binding = if l.parent_bind_3d_general { Matrix4::from_rows(&l.parent_bind_3d) } else { Matrix4::identity() };
            above = binding.clone();
            if !l.parent_id.is_empty() {
                if let Some(pi) = self.roster().place_of(&l.parent_id) {
                    above = self.world_3d(pi, frame, 0.0, Some(&Above { id: &l.id, below })).mul(&binding);
                }
            }
            let standing = [x as f32, y as f32, z as f32];
            local = local.mul(&if faces { self.facing(&above, standing, frame) } else { self.aiming(li, &above, standing, frame) });
        }
        if l.three_d {
            orientation::turn(&mut local, orientation::SLOTS.map(v));
        }
        local.rotate((v(ROTATION) + self.heading(li, t)) as f32, 0.0, 0.0, 1.0);
        if l.three_d {
            local.rotate(v(ROTATION_Y) as f32, 0.0, 1.0, 0.0);
            local.rotate(v(ROTATION_X) as f32, 1.0, 0.0, 0.0);
        }
        local.scale(v(SCALE_X) as f32, v(SCALE_Y) as f32, (if l.three_d { v(SCALE_Z) } else { 1.0 }) as f32);
        for at in l.additional_transforms.iter().rev() {
            let get = |name: &str, none: f64, flat_too: bool| {
                if flat_too || l.three_d {
                    self.transform_value(li, &at.id, name, t, none)
                } else {
                    none
                }
            };
            let px = get("PositionX", 0.0, true);
            let py = get("PositionY", 0.0, true);
            let pz = get("PositionZ", 0.0, false);
            let rot = get("Rotation", 0.0, true);
            let rx = get("RotationX", 0.0, false);
            let ry = get("RotationY", 0.0, false);
            let sx = get("ScaleX", 1.0, true);
            let sy = get("ScaleY", 1.0, true);
            let sz = get("ScaleZ", 1.0, false);
            let ax = get("AnchorX", 0.0, true);
            let ay = get("AnchorY", 0.0, true);
            let az = get("AnchorZ", 0.0, false);
            local.translate((ax + px) as f32, (ay + py) as f32, (az + pz) as f32);
            orientation::turn(&mut local, ["OrientationX", "OrientationY", "OrientationZ"].map(|angle| get(angle, 0.0, false)));
            local.rotate(rot as f32, 0.0, 0.0, 1.0);
            if l.three_d {
                local.rotate(ry as f32, 0.0, 1.0, 0.0);
                local.rotate(rx as f32, 1.0, 0.0, 0.0);
            }
            local.scale(sx as f32, sy as f32, sz as f32);
            local.translate((-ax) as f32, (-ay) as f32, (-az) as f32);
        }
        local.translate((-v(ANCHOR_X)) as f32, (-v(ANCHOR_Y)) as f32, if l.three_d { (-v(ANCHOR_Z)) as f32 } else { 0.0 });
        if faces || aims {
            return above.mul(&local);
        }
        let binding = if l.three_d {
            if l.parent_bind_3d_general {
                Matrix4::from_rows(&l.parent_bind_3d)
            } else {
                Matrix4::identity()
            }
        } else {
            let b = &l.parent_bind;
            Matrix4::from_transform(&Transform::affine(b[0], b[1], b[2], b[3], b[4], b[5]))
        };
        if !l.parent_id.is_empty() {
            if let Some(pi) = self.roster().place_of(&l.parent_id) {
                let parent = self.world_3d(pi, frame, 0.0, Some(&Above { id: &l.id, below }));
                return parent.mul(&binding).mul(&local);
            }
        }
        binding.mul(&local)
    }

    /// layerWorldMatrix: the layer's place in the scene.
    pub fn world_matrix(&self, li: usize, frame: f64) -> Matrix4 {
        self.world_3d(li, frame, 0.0, None)
    }

    /// The same of the layer as it was `late` frames before (`world_transform_late`).
    pub fn world_matrix_late(&self, li: usize, frame: f64, late: f64) -> Matrix4 {
        self.world_3d(li, frame, late, None)
    }

    /// What layer `li` hangs from in the scene: a step of a copy that runs late is
    /// one of this space (`Layer::steps_at_rest`).
    pub fn parent_matrix(&self, li: usize, frame: f64) -> Matrix4 {
        let l = self.layer(li);
        if !l.three_d {
            return Matrix4::from_transform(&self.parent_transform(li, frame));
        }
        let binding = if l.parent_bind_3d_general { Matrix4::from_rows(&l.parent_bind_3d) } else { Matrix4::identity() };
        match self.roster().place_of(&l.parent_id).filter(|_| !l.parent_id.is_empty()) {
            Some(pi) => self.world_3d(pi, frame, 0.0, Some(&Above { id: &l.id, below: None })).mul(&binding),
            None => binding,
        }
    }

    /// cameraView: the scene as the camera sees it, and its zoom -- the
    /// first camera showing at the frame that can be seen through, else the
    /// Main's own view.
    pub fn camera_view(&self, frame: f64) -> (Matrix4, f64) {
        if self.scene.view_camera_on {
            return (self.scene.view_camera.clone(), max_f(1.0, self.scene.view_camera_zoom));
        }
        self.scene_camera_view(frame)
    }

    /// sceneCameraView: the Main's own camera, even while a viewer looks from
    /// another side.
    pub fn scene_camera_view(&self, frame: f64) -> (Matrix4, f64) {
        // (Of one drawn late, an expression means another moment by the frame.)
        if self.asks() && self.roster().cameras().any(|i| self.layer(i).late != 0.0) {
            return self.camera_view_now(frame);
        }
        self.roster().view(self.scene, (frame, self.shows_at(frame)), || self.camera_view_now(frame))
    }

    fn camera_view_now(&self, frame: f64) -> (Matrix4, f64) {
        for i in self.cameras_showing(frame) {
            if let Some(view) = self.world_matrix(i, frame).inverted() {
                return (view, max_f(1.0, self.value(i, slot::CAMERA_ZOOM as i32, frame - self.starts(self.layer(i)))));
            }
        }
        let zoom = f64::from(self.scene.width) * 1.2;
        let mut view = Matrix4::identity();
        view.translate((-f64::from(self.scene.width) / 2.0) as f32, (-f64::from(self.scene.height) / 2.0) as f32, zoom as f32);
        (view, zoom)
    }

    /// projectLayer: the homography of a layer's z = 0 plane in the frame.
    pub fn project_layer(&self, li: usize, frame: f64) -> Transform {
        let view = self.camera_view(frame);
        self.as_seen(&view, &self.world_matrix(li, frame))
    }

    /// The homography of the z = 0 plane of `world` in the frame, seen by a camera
    /// (`camera_view`).
    pub fn as_seen(&self, eye: &(Matrix4, f64), world: &Matrix4) -> Transform {
        let [x, y, _, at] = self.axes_seen(eye, world);
        Transform::projective(x[0], x[1], x[2], y[0], y[1], y[2], at[0], at[1], at[2])
    }

    /// Where a camera sees a step along each of the three axes of `world`, and its
    /// origin: across and down, both still to be divided by the depth, and that.
    pub fn axes_seen(&self, (view, zoom): &(Matrix4, f64), world: &Matrix4) -> [[f64; 3]; 4] {
        let m = view.mul(world);
        let cx = f64::from(self.scene.width) / 2.0;
        let cy = f64::from(self.scene.height) / 2.0;
        let z = *zoom;
        let e = |r: usize, c: usize| f64::from(m.at(r, c));
        [0, 1, 2, 3].map(|c| [z * e(0, c) + cx * e(2, c), z * e(1, c) + cy * e(2, c), e(2, c)])
    }
}

impl Run<'_, '_> {
    fn layer_for(&self, reference: i32) -> Option<usize> {
        if reference == -2 {
            return self.owner;
        }
        if reference < 0 || reference as usize >= self.f.scene.layers.len() {
            return None;
        }
        Some(reference as usize)
    }

    /// The property it is on, by its keys.
    fn keyed<'p>(&'p self, property: &'p Property) -> Keyed<'p> {
        Keyed { property, place: self.place.map(|(li, index)| (self.f.layer(li), index)) }
    }

    /// A property of a layer, read at a composition frame (readProperty).
    fn read(&self, reference: &Value, comp_frame: f64) -> Value {
        let Some(li) = self.layer_for(reference.layer) else { return Value::default() };
        let local = comp_frame - self.f.layer(li).begins();
        if reference.slot_count <= 1 {
            let at = reference.parts[0];
            return Value::number(shown(at, self.f.value(li, at, local)));
        }
        let size = reference.slot_count.min(4);
        let mut v = Value { kind: eval::ARRAY, size, ..Value::default() };
        for d in 0..size as usize {
            let at = reference.parts[d];
            v.a[d] = shown(at, self.f.value(li, at, local));
        }
        v
    }

    fn prop_ref(&self, layer: i32, parts: [i32; 4], count: i32, l: Option<&Layer>) -> Value {
        let slot_count = if count == 2 && l.is_some_and(|l| l.three_d) { 3 } else { count };
        Value { kind: eval::PROP_REF, layer, parts, slot_count, ..Value::default() }
    }

    /// `effect("Name")("Parameter")` (effectParameter).
    fn effect(&self, effect: &Value, args: &[Value]) -> Result<Value, Vec<u16>> {
        let Some(li) = self.layer_for(effect.layer) else { return Err(words("that layer is no longer there")) };
        let l = self.f.layer(li);
        let which = args.first().cloned().unwrap_or_else(|| Value::number(1.0));
        let effect_name = effect.text(self.program).to_vec();
        let which_text = which.text(self.program).to_vec();
        let all = controls(l);
        if let Some(c) = all.iter().find(|c| qtext::equal_ignoring_case(&c.name.utf16(), &effect_name)) {
            let value_name = control_value_name(&c.kind);
            let number = match which.kind {
                eval::NUMBER => Some(which.n),
                eval::ARRAY if which.size > 0 => Some(which.a[0]),
                _ => None,
            };
            if number.is_some_and(|n| lround(n) != 1) || (which.kind == eval::TEXT && !qtext::equal_ignoring_case(&which_text, &words(value_name))) {
                let mut why = words("\"");
                why.extend(c.name.utf16());
                why.extend(words(&format!("\" ({}) has only \"{}\"", control_label(&c.kind), value_name)));
                return Err(why);
            }
            if c.kind == "layer" {
                return match self.f.scene.layers.iter().position(|x| x.id == c.layer) {
                    Some(i) => Ok(Value { kind: eval::LAYER_REF, layer: i as i32, ..Value::default() }),
                    None => {
                        let mut why = words("the Layer control \"");
                        why.extend(c.name.utf16());
                        why.extend(words("\" has no layer"));
                        Err(why)
                    }
                };
            }
            let parts = control_parts(&c.kind);
            let mut reference = Value { kind: eval::PROP_REF, layer: effect.layer, slot_count: parts.len() as i32, ..Value::default() };
            for (i, part) in parts.iter().enumerate().take(4) {
                let curve = joined(&[b"Control/", c.uid.as_bytes(), b"/", part.as_bytes()]);
                match l.find_extra(&curve) {
                    Some(at) => reference.parts[i] = at as i32,
                    None => {
                        let mut why = words("the control \"");
                        why.extend(c.name.utf16());
                        why.extend(words("\" has lost its values"));
                        return Err(why);
                    }
                }
            }
            return Ok(reference);
        }
        // Any other effect's setting, by its name.
        if which.kind != eval::TEXT {
            let mut why = words("effect(\"");
            why.extend(&effect_name);
            why.extend(words("\") is not an Expression Control: ask for a setting by its name"));
            return Err(why);
        }
        let mut name = Wtf8::from_utf16(&effect_name);
        if let Some(kept) = super::settings::meant(l, &name.to_str()) {
            name = Wtf8::from(kept);
        }
        let setting = Wtf8::from_utf16(&which_text);
        if let Some(at) = l.find_extra(&joined(&[name.as_bytes(), b"/", setting.as_bytes()])) {
            let mut parts = [-1; 4];
            parts[0] = at as i32;
            return Ok(Value { kind: eval::PROP_REF, layer: effect.layer, slot_count: 1, parts, ..Value::default() });
        }
        // A keyed point's axes, a keyed colour's channels.
        for of in [&["x", "y", "z"][..], &super::settings::CHANNELS[..]] {
            let mut parts = [-1; 4];
            let mut count = 0;
            for part in of {
                let Some(at) = l.find_extra(&joined(&[name.as_bytes(), b"/", setting.as_bytes(), b".", part.as_bytes()])) else { break };
                parts[count] = at as i32;
                count += 1;
            }
            if count > 0 {
                return Ok(Value { kind: eval::PROP_REF, layer: effect.layer, slot_count: count as i32, parts, ..Value::default() });
            }
        }
        let stored = l.surface_effects.get_text(&name).and_then(|v| v.as_object()).and_then(|o| o.get_text(&setting));
        match stored {
            Some(super::value::Json::Integer(_)) | Some(super::value::Json::Double(_)) => return Ok(Value::number(stored.map_or(0.0, |v| v.to_double(0.0)))),
            Some(super::value::Json::Bool(b)) => return Ok(Value::number(if *b { 1.0 } else { 0.0 })),
            Some(super::value::Json::Array(items)) => {
                let mut r = Value { kind: eval::ARRAY, size: 0, ..Value::default() };
                for item in items {
                    if r.size < 4 {
                        r.a[r.size as usize] = item.to_double(0.0);
                        r.size += 1;
                    }
                }
                return Ok(r);
            }
            // A colour, its channels from nought to one.
            Some(super::value::Json::String(t)) => {
                let c = super::Color::from_name(&t.utf16());
                if c.valid {
                    let mut r = Value { kind: eval::ARRAY, size: 4, ..Value::default() };
                    for (k, v) in c.rgba_f().into_iter().enumerate() {
                        r.a[k] = f64::from(v);
                    }
                    return Ok(r);
                }
            }
            _ => {}
        }
        // One the layer has never kept is as it starts.
        // (The strength of the layer's first is a number of the layer's own.)
        let first = super::settings::another(&name.to_str()).is_none();
        let known = super::settings::find(super::settings::kind_of(&name.to_str()), &setting.to_str())
            .filter(|s| !matches!(s.kind, super::settings::Kind::Colour) && !(first && matches!(s.kind, super::settings::Kind::Strength(_))));
        if let Some(s) = known {
            return Ok(Value::number(s.start.number()));
        }
        if name == "Gaussian Blur" {
            return Ok(Value::number(l.blur));
        }
        if name == "Glow" {
            return Ok(Value::number(l.glow));
        }
        if name == "Drop Shadow" {
            return Ok(Value::number(l.shadow));
        }
        let mut why = words("the layer has no effect or control \"");
        why.extend(&effect_name);
        why.extend(words("\" with \""));
        why.extend(&which_text);
        why.extend(words("\""));
        Err(why)
    }
}

impl Host for Run<'_, '_> {
    fn reach_turn(&mut self, comp_frame: f64) -> Option<f64> {
        self.f.reach_chain_turn(self.owner?, comp_frame)
    }

    fn own_value(&mut self, frame: f64) -> Value {
        let Some(property) = self.property else { return Value::default() };
        if let Some((li, parts)) = &self.parts {
            let l = self.f.layer(*li);
            let mut v = Value { kind: eval::ARRAY, size: parts.curves().len() as i32, ..Value::default() };
            for (d, &curve) in parts.curves().iter().enumerate() {
                v.a[d] = if d == parts.at { property.keyed_at(frame) } else { l.keyed_at(curve, frame) };
            }
            return v;
        }
        if self.dimension < 0 || self.owner.is_none() {
            return Value::number(shown(self.slot, self.keyed(property).at(frame)));
        }
        let owner = self.f.layer(self.owner.unwrap_or(0));
        let mut v = Value { kind: eval::ARRAY, size: self.group_size, ..Value::default() };
        for d in 0..self.group_size as usize {
            let s = self.group[d];
            let keyed = if s == self.slot { self.keyed(property).at(frame) } else { owner.keyed_at(s as usize, frame) };
            v.a[d] = shown(s, keyed);
        }
        v
    }

    fn read_property(&mut self, reference: &Value, comp_frame: f64) -> Value {
        self.read(reference, comp_frame)
    }

    fn member(&mut self, object: &Value, name: &[u16]) -> Result<Option<Value>, Vec<u16>> {
        let sc = self.f.scene;
        match object.kind {
            eval::COMP => {
                if same(name, "width") {
                    return Ok(Some(Value::number(f64::from(sc.width))));
                }
                if same(name, "height") {
                    return Ok(Some(Value::number(f64::from(sc.height))));
                }
                if same(name, "duration") {
                    return Ok(Some(Value::number(f64::from(sc.frames) / self.fps)));
                }
                if same(name, "frameDuration") {
                    return Ok(Some(Value::number(1.0 / self.fps)));
                }
                if same(name, "numLayers") {
                    return Ok(Some(Value::number(sc.layers.len() as f64)));
                }
                self.project_member(object, name)
            }
            eval::LAYER_REF | eval::TRANSFORM_REF => {
                let Some(li) = self.layer_for(object.layer) else { return Err(words("that layer is no longer there")) };
                let l = self.f.layer(li);
                if let Some((parts, count)) = property_slots(name) {
                    return Ok(Some(self.prop_ref(object.layer, parts, count, Some(l))));
                }
                if object.kind == eval::LAYER_REF {
                    return self.layer_member(object, li, name);
                }
                let mut why = words("a layer has no \"");
                why.extend_from_slice(name);
                why.extend(words("\""));
                Err(why)
            }
            _ => self.project_member(object, name),
        }
    }

    fn method(&mut self, object: &Value, name: &[u16], args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        self.project_method(object, name, args)
    }

    fn function(&mut self, g: i32, args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        self.project_function(g, args)
    }

    fn index(&mut self, object: &Value, which: &Value) -> Option<Result<Value, Vec<u16>>> {
        self.project_index(object, which)
    }

    fn data_text(&mut self, value: &Value) -> Option<Vec<u16>> {
        self.project_data_text(value)
    }

    fn key_count(&mut self, reference: &Value) -> usize {
        self.key_frames(reference).len()
    }

    fn moved_to(&mut self, frame: f64, comp_frame: f64) {
        self.frame = frame;
        self.comp_frame = comp_frame;
    }

    fn comp_layer(&mut self, args: &[Value]) -> Result<Value, Vec<u16>> {
        let Some(first) = args.first() else { return Err(words("layer() needs a name or a number")) };
        if first.kind == eval::TEXT {
            let wanted = first.text(self.program).to_vec();
            for (i, l) in self.f.scene.layers.iter().enumerate() {
                if l.name.is_utf16(&wanted) {
                    return Ok(Value { kind: eval::LAYER_REF, layer: i as i32, ..Value::default() });
                }
            }
            let mut why = words("there is no layer named \"");
            why.extend(wanted);
            why.extend(words("\""));
            return Err(why);
        }
        let number = match first.kind {
            eval::NUMBER => first.n,
            eval::ARRAY if first.size > 0 => first.a[0],
            _ => return Err(words("layer() needs a name or a number")),
        };
        let i = lround(number).wrapping_sub(1);
        if i < 0 || i as usize >= self.f.scene.layers.len() {
            return Err(words(&format!("there is no layer {}", i.wrapping_add(1))));
        }
        Ok(Value { kind: eval::LAYER_REF, layer: i, ..Value::default() })
    }

    fn effect_parameter(&mut self, effect: &Value, args: &[Value]) -> Result<Value, Vec<u16>> {
        self.effect(effect, args)
    }

    fn loop_value(&mut self, kind: &[u16], count: i32, out: bool) -> f64 {
        let Some(property) = self.property else { return 0.0 };
        shown(self.slot, loop_value(self.keyed(property), self.frame, kind, count, out))
    }

    fn loop_value_over(&mut self, kind: &[u16], frames: f64, out: bool) -> f64 {
        let Some(property) = self.property else { return 0.0 };
        // Where the owning layer ends, in its own frames (it begins at nought).
        let length = self.owner.map_or(0.0, |o| self.f.layer(o).duration);
        shown(self.slot, loop_value_over(self.keyed(property), self.frame, kind, frames, length, out))
    }

    fn loop_reference(&mut self, reference: &Value, kind: &[u16], count: i32, over: Option<f64>, out: bool) -> Option<Value> {
        let l = self.f.layer(self.layer_for(reference.layer)?);
        let frame = self.comp_frame - l.begins();
        let part = |at: i32| {
            let index = at.max(0) as usize;
            let Some(p) = l.at(index) else { return 0.0 };
            let p = Keyed { property: p, place: Some((l, index)) };
            let looped = match over {
                Some(frames) => loop_value_over(p, frame, kind, frames, l.duration, out),
                None => loop_value(p, frame, kind, count, out),
            };
            shown(at, looped)
        };
        if reference.slot_count <= 1 {
            return Some(Value::number(part(reference.parts[0])));
        }
        let mut v = Value { kind: eval::ARRAY, size: reference.slot_count.min(4), ..Value::default() };
        for d in 0..v.size as usize {
            v.a[d] = part(reference.parts[d]);
        }
        Some(v)
    }

    fn owner_seed(&mut self) -> u32 {
        self.owner.map_or(0, |o| qtext::qhash(&self.f.layer(o).id.utf16()) as u32)
    }
}

/// A property by its keys alone, and the layer that has it, with where it is there: an
/// Orientation's angles are what they are together.
#[derive(Clone, Copy)]
struct Keyed<'a> {
    property: &'a Property,
    place: Option<(&'a Layer, usize)>,
}

impl Keyed<'_> {
    fn at(&self, frame: f64) -> f64 {
        self.place.map_or_else(|| self.property.keyed_at(frame), |(l, index)| l.keyed_at(index, frame))
    }

    /// How far it goes from the one frame to the other: an Orientation the shorter way.
    fn gone(&self, from: f64, to: f64) -> f64 {
        let (from, to) = (self.at(from), self.at(to));
        if self.place.is_some_and(|(l, index)| orientation::is_angle(l, index)) {
            orientation::shortest(from, to)
        } else {
            to - from
        }
    }
}

/// loopOut / loopIn over a property's keys (expressions.cpp's loopValue).
fn loop_value(p: Keyed, frame: f64, kind: &[u16], count: i32, out: bool) -> f64 {
    let mut times: Vec<f64> = p.property.keys.keys().iter().map(|k| k.frame).collect();
    keys::msvc_sort(&mut times, &|a: &f64, b: &f64| a < b);
    if times.len() < 2 {
        return p.at(frame);
    }
    let mut first = times[0];
    let mut last = times[times.len() - 1];
    if count > 0 && (count as usize) < times.len() {
        if out {
            first = times[times.len() - 1 - count as usize];
        } else {
            last = times[count as usize];
        }
    }
    loop_within(p, frame, kind, first, last, out)
}

/// loopOutDuration / loopInDuration (After Effects'; the Qt program has
/// none): `frames` back from the last key, or on from the first; with none,
/// from where the layer begins, or to where it ends (`length`, its own frames).
fn loop_value_over(p: Keyed, frame: f64, kind: &[u16], frames: f64, length: f64, out: bool) -> f64 {
    let mut times: Vec<f64> = p.property.keys.keys().iter().map(|k| k.frame).collect();
    keys::msvc_sort(&mut times, &|a: &f64, b: &f64| a < b);
    if times.len() < 2 {
        return p.at(frame);
    }
    let (first_key, last_key) = (times[0], times[times.len() - 1]);
    let (first, last) = if out {
        (if frames > 0.0 { last_key - frames } else { 0.0 }, last_key)
    } else {
        (first_key, if frames > 0.0 { first_key + frames } else { length })
    };
    loop_within(p, frame, kind, first, last, out)
}

/// The keys between `first` and `last` repeated past them: after `last`
/// for loopOut, before `first` for loopIn.
fn loop_within(p: Keyed, frame: f64, kind: &[u16], first: f64, last: f64, out: bool) -> f64 {
    let span = last - first;
    if span <= 1e-9 {
        return p.at(frame);
    }
    if (out && frame <= last) || (!out && frame >= first) {
        return p.at(frame);
    }
    if same(kind, "continue") {
        if out {
            return p.at(last) + (frame - last) * p.gone(last - 1.0, last);
        }
        return p.at(first) - (first - frame) * p.gone(first, first + 1.0);
    }
    let cycles = ((frame - first) / span).floor();
    let mut within = (frame - first) % span;
    if within < 0.0 {
        within += span;
    }
    if same(kind, "pingpong") {
        let forward = cycles.abs() % 2.0 < 0.5;
        return if forward { p.at(first + within) } else { p.at(last - within) };
    }
    let mut value = p.at(first + within);
    if same(kind, "offset") {
        value += cycles * p.gone(first, last);
    }
    value
}

/// A layer's switch kept with its other settings ("autoOrient", "faceCamera").
fn switched(l: &Layer, key: &str) -> bool {
    !l.extra.is_empty() && l.extra.get(key).is_some_and(|v| v.to_bool(false))
}

#[cfg(test)]
mod tests;
