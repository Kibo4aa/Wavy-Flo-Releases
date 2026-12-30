//! The objects a plug-in is handed -- parameters, clips, effects, the
//! pictures of a render under way -- and the suites it works on them with
//! (ofx_host.cpp: "Parameters, clips and effects", "The image effect suite",
//! "The parameter suite", "Memory, threads, messages, progress and the
//! timeline", "The host").
//!
//! Every handle a plug-in holds is the address of one of these objects, so
//! each lives where it was made (in a Box or an Arc) for as long as the
//! plug-in may hold it. What a plug-in changes from its threads is behind a
//! lock or atomic. A callback never panics: a bad handle or argument is
//! answered with an error status, as the standard has it.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, OnceLock};

use crate::ffi::*;
use crate::fmt;
use crate::local::Plugin;
use crate::lock;
use crate::pixels::{flip_into, Buffer, Depth, Raster};
use crate::props::{self, c_text, note_gap, text_of, Kind, PropertySet};
use crate::OtherTimes;

// --- Parameters -------------------------------------------------------------------

/// How many doubles a parameter of `kind` holds.
pub(crate) fn double_count(kind: &str) -> usize {
    match kind {
        k if k == kOfxParamTypeDouble => 1,
        k if k == kOfxParamTypeDouble2D => 2,
        k if k == kOfxParamTypeDouble3D || k == kOfxParamTypeRGB => 3,
        k if k == kOfxParamTypeRGBA => 4,
        _ => 0,
    }
}

/// How many whole numbers a parameter of `kind` holds.
pub(crate) fn int_count(kind: &str) -> usize {
    match kind {
        k if k == kOfxParamTypeInteger || k == kOfxParamTypeBoolean || k == kOfxParamTypeChoice => 1,
        k if k == kOfxParamTypeInteger2D => 2,
        k if k == kOfxParamTypeInteger3D => 3,
        _ => 0,
    }
}

pub(crate) fn is_text(kind: &str) -> bool {
    kind == kOfxParamTypeString || kind == kOfxParamTypeCustom || kind == kOfxParamTypeStrChoice
}

/// A parameter that holds something a project keeps: a number or more, or
/// text.
pub(crate) fn holds_value(kind: &str) -> bool {
    double_count(kind) > 0 || int_count(kind) > 0 || is_text(kind)
}

/// What a parameter holds at the moment.
#[derive(Clone, Default)]
pub(crate) struct ParamValue {
    pub d: [f64; 4],
    pub i: [i32; 4],
    pub s: CString,
}

pub(crate) struct Param {
    /// Its type (kOfxParamType...).
    pub kind: String,
    pub name: String,
    pub props: PropertySet,
    /// An instance's: the copy of the effect it is in. Null for one
    /// described, and for a copy at another time.
    pub owner: *const Effect,
    pub value: Mutex<ParamValue>,
    /// A curve parameter: per curve, its control points (position, value)
    /// in order of position.
    pub curves: Mutex<Vec<Vec<(f64, f64)>>>,
}

// SAFETY: the owner outlives its parameters; everything else is locked.
unsafe impl Send for Param {}
unsafe impl Sync for Param {}

impl Param {
    pub(crate) fn new(kind: &str, name: &str, owner: *const Effect) -> Param {
        Param {
            kind: kind.to_string(),
            name: name.to_string(),
            props: PropertySet::new(),
            owner,
            value: Mutex::new(ParamValue::default()),
            curves: Mutex::new(Vec::new()),
        }
    }
    pub(crate) fn handle(&self) -> OfxParamHandle {
        self as *const Param as OfxParamHandle
    }
    /// # Safety
    /// `h` is null or a parameter's handle.
    pub(crate) unsafe fn from_handle<'a>(h: OfxParamHandle) -> Option<&'a Param> {
        (h as *const Param).as_ref()
    }
    /// Its value set to the default the plug-in described.
    pub(crate) fn load_default(&self) {
        let mut v = lock(&self.value);
        for k in 0..double_count(&self.kind) {
            v.d[k] = self.props.get_double(kOfxParamPropDefault, k, v.d[k]);
        }
        for k in 0..int_count(&self.kind) {
            v.i[k] = self.props.get_int(kOfxParamPropDefault, k, v.i[k]);
        }
        if is_text(&self.kind) {
            v.s = c_text(&self.props.get_string(kOfxParamPropDefault, 0, ""));
        }
    }
    /// A copy of what it holds, for its value at another time.
    pub(crate) fn snapshot(&self) -> Param {
        let copy = Param::new(&self.kind, &self.name, std::ptr::null());
        *lock(&copy.value) = lock(&self.value).clone();
        copy
    }
    /// One of its numbers, as a double.
    fn component(&self, k: usize) -> f64 {
        let v = lock(&self.value);
        if double_count(&self.kind) > 0 {
            v.d[k]
        } else {
            f64::from(v.i[k])
        }
    }
}

/// A parameter as text: what the host keeps of one it shows no control for
/// -- a plug-in's own data in a Custom parameter (a look made in the
/// plug-in's window, a tracked path) or one it keeps secret. Text as it is;
/// numbers as numbers, one after another (valueText).
pub(crate) fn value_text(p: &Param) -> String {
    let v = lock(&p.value);
    if is_text(&p.kind) {
        return v.s.to_string_lossy().into_owned();
    }
    let mut words: Vec<String> = Vec::new();
    for k in 0..double_count(&p.kind) {
        words.push(fmt::format_g(v.d[k], 17));
    }
    for k in 0..int_count(&p.kind) {
        words.push(v.i[k].to_string());
    }
    words.join(" ")
}

/// The parameter set from text; true when that changed it (setValueText).
pub(crate) fn set_value_text(p: &Param, text: &str) -> bool {
    let mut v = lock(&p.value);
    if is_text(&p.kind) {
        let made = c_text(text);
        if v.s == made {
            return false;
        }
        v.s = made;
        return true;
    }
    let mut words = text.split_whitespace();
    let mut changed = false;
    for k in 0..double_count(&p.kind) {
        let Some(n) = words.next().and_then(|w| w.parse::<f64>().ok()) else { return changed };
        changed = changed || n != v.d[k];
        v.d[k] = n;
    }
    for k in 0..int_count(&p.kind) {
        let Some(n) = words.next().and_then(|w| w.parse::<i32>().ok()) else { return changed };
        changed = changed || n != v.i[k];
        v.i[k] = n;
    }
    changed
}

/// A parameter's default, as text, from what the plug-in described
/// (defaultText).
pub(crate) fn default_text(props: &PropertySet, kind: &str) -> String {
    if is_text(kind) {
        return props.get_string(kOfxParamPropDefault, 0, "");
    }
    let mut words: Vec<String> = Vec::new();
    for k in 0..double_count(kind) {
        words.push(fmt::format_g(props.get_double(kOfxParamPropDefault, k, 0.0), 17));
    }
    for k in 0..int_count(kind) {
        words.push(props.get_int(kOfxParamPropDefault, k, 0).to_string());
    }
    words.join(" ")
}

/// A parameter's properties before the plug-in sets any, as the standard
/// has them for each type (and as the Support library's validation checks
/// them) (defineParamProperties).
pub(crate) fn define_param_properties(p: &PropertySet, kind: &str, name: &str) {
    p.set_string(kOfxPropType, &[kOfxTypeParameter]);
    p.set_string(kOfxPropName, &[name]);
    p.set_string(kOfxPropLabel, &[name]);
    p.set_string(kOfxPropShortLabel, &[name]);
    p.set_string(kOfxPropLongLabel, &[name]);
    p.set_string(kOfxParamPropType, &[kind]);
    p.set_int(kOfxParamPropSecret, &[0]);
    p.set_string(kOfxParamPropHint, &[""]);
    p.set_string(kOfxParamPropScriptName, &[name]);
    p.set_string(kOfxParamPropParent, &[""]);
    p.set_int(kOfxParamPropEnabled, &[1]);
    p.set_pointer(kOfxParamPropDataPtr, std::ptr::null());
    p.set_string(kOfxPropIcon, &["", ""]);
    let doubles = double_count(kind);
    let ints = int_count(kind);
    let colour = kind == kOfxParamTypeRGB || kind == kOfxParamTypeRGBA;
    let parametric = kind == kOfxParamTypeParametric;
    let valued = doubles > 0 || ints > 0 || is_text(kind) || parametric;
    // Every parameter but a group or a page can have its control drawn by
    // the plug-in instead (none is, here).
    if kind != kOfxParamTypeGroup && kind != kOfxParamTypePage {
        p.set_pointer(kOfxParamPropInteractV1, std::ptr::null());
        p.set_double(kOfxParamPropInteractSize, &[0.0, 0.0]);
        p.set_double(kOfxParamPropInteractSizeAspect, &[1.0]);
        p.set_double(kOfxParamPropInteractMinimumSize, &[10.0, 10.0]);
        p.set_int(kOfxParamPropInteractPreferedSize, &[10, 10]);
    }
    if valued {
        // Animated by default only where this host animates the type at all.
        let steps = is_text(kind) || kind == kOfxParamTypeBoolean || kind == kOfxParamTypeChoice;
        p.set_int(kOfxParamPropAnimates, &[if steps { 0 } else { 1 }]);
        p.set_int(kOfxParamPropIsAnimating, &[0]);
        p.set_int(kOfxParamPropIsAutoKeying, &[0]);
        p.set_int(kOfxParamPropPersistant, &[1]);
        p.set_int(kOfxParamPropEvaluateOnChange, &[1]);
        p.set_int(kOfxParamPropPluginMayWrite, &[0]);
        p.set_string(kOfxParamPropCacheInvalidation, &[kOfxParamInvalidateValueChange]);
        p.set_int(kOfxParamPropCanUndo, &[1]);
    }
    if doubles > 0 {
        let mut default = vec![0.0; doubles];
        if kind == kOfxParamTypeRGBA {
            default[3] = 1.0;
        }
        p.set_double(kOfxParamPropDefault, &default);
        // A colour runs from 0 to 1 unless the plug-in says otherwise.
        let (low, high) = if colour { (0.0, 1.0) } else { (-f64::MAX, f64::MAX) };
        p.set_double(kOfxParamPropMin, &vec![low; doubles]);
        p.set_double(kOfxParamPropMax, &vec![high; doubles]);
        p.set_double(kOfxParamPropDisplayMin, &vec![low; doubles]);
        p.set_double(kOfxParamPropDisplayMax, &vec![high; doubles]);
        if !colour {
            p.set_double(kOfxParamPropIncrement, &[1.0]);
            p.set_int(kOfxParamPropDigits, &[2]);
            p.set_string(kOfxParamPropDoubleType, &[kOfxParamDoubleTypePlain]);
            p.set_string(kOfxParamPropDefaultCoordinateSystem, &[kOfxParamCoordinatesCanonical]);
        }
        if kind == kOfxParamTypeDouble {
            p.set_int(kOfxParamPropShowTimeMarker, &[0]);
        }
        if kind == kOfxParamTypeRGB {
            p.set_string(kOfxParamPropDimensionLabel, &["r", "g", "b"]);
        }
        if kind == kOfxParamTypeRGBA {
            p.set_string(kOfxParamPropDimensionLabel, &["r", "g", "b", "a"]);
        }
        if kind == kOfxParamTypeDouble2D {
            p.set_string(kOfxParamPropDimensionLabel, &["x", "y"]);
        }
        if kind == kOfxParamTypeDouble3D {
            p.set_string(kOfxParamPropDimensionLabel, &["x", "y", "z"]);
        }
    }
    if ints > 0 {
        p.set_int(kOfxParamPropDefault, &vec![0; ints]);
        if kind != kOfxParamTypeBoolean {
            p.set_int(kOfxParamPropMin, &vec![i32::MIN; ints]);
            p.set_int(kOfxParamPropMax, &vec![i32::MAX; ints]);
            p.set_int(kOfxParamPropDisplayMin, &vec![i32::MIN; ints]);
            p.set_int(kOfxParamPropDisplayMax, &vec![i32::MAX; ints]);
        }
        if kind == kOfxParamTypeInteger2D {
            p.set_string(kOfxParamPropDimensionLabel, &["x", "y"]);
        }
        if kind == kOfxParamTypeInteger3D {
            p.set_string(kOfxParamPropDimensionLabel, &["x", "y", "z"]);
        }
    }
    if kind == kOfxParamTypeChoice || kind == kOfxParamTypeStrChoice {
        p.empty(kOfxParamPropChoiceOption, Kind::String);
    }
    if kind == kOfxParamTypeStrChoice {
        p.empty(kOfxParamPropChoiceEnum, Kind::String);
    }
    if is_text(kind) {
        p.set_string(kOfxParamPropDefault, &[""]);
    }
    // A string choice is a string as well to the Support library, which
    // asks it for these.
    if kind == kOfxParamTypeString || kind == kOfxParamTypeStrChoice {
        p.set_string(kOfxParamPropStringMode, &[kOfxParamStringIsSingleLine]);
        p.set_int(kOfxParamPropStringFilePathExists, &[1]);
    }
    if kind == kOfxParamTypeCustom {
        p.set_pointer(kOfxParamPropCustomInterpCallbackV1, std::ptr::null());
    }
    if kind == kOfxParamTypeGroup {
        p.set_int(kOfxParamPropGroupOpen, &[1]);
    }
    if kind == kOfxParamTypePage {
        p.empty(kOfxParamPropPageChild, Kind::String);
    }
    if parametric {
        p.set_int(kOfxParamPropParametricDimension, &[1]);
        p.set_double(kOfxParamPropParametricRange, &[0.0, 1.0]);
        p.empty(kOfxParamPropParametricUIColour, Kind::Double);
        p.set_pointer(kOfxParamPropParametricInteractBackground, std::ptr::null());
    }
}

/// An effect's parameters, in the order they were made.
#[derive(Default)]
pub(crate) struct ParamSet {
    pub props: PropertySet,
    pub params: Mutex<Vec<Box<Param>>>,
}

impl ParamSet {
    pub(crate) fn handle(&self) -> OfxParamSetHandle {
        self as *const ParamSet as OfxParamSetHandle
    }
    /// # Safety
    /// `h` is null or a parameter set's handle.
    pub(crate) unsafe fn from_handle<'a>(h: OfxParamSetHandle) -> Option<&'a ParamSet> {
        (h as *const ParamSet).as_ref()
    }
    pub(crate) fn find(&self, name: &str) -> Option<&Param> {
        let params = lock(&self.params);
        let found: *const Param = &**params.iter().find(|p| p.name == name)?;
        // SAFETY: a parameter, once made, stays in its box until the set goes.
        Some(unsafe { &*found })
    }
    pub(crate) fn all(&self) -> Vec<&Param> {
        let params = lock(&self.params);
        // SAFETY: as find.
        params.iter().map(|p| unsafe { &*(&**p as *const Param) }).collect()
    }
}

// --- Clips and effects ------------------------------------------------------------

pub(crate) struct Clip {
    pub name: String,
    pub props: PropertySet,
    pub owner: *const Effect,
}

impl Clip {
    pub(crate) fn handle(&self) -> OfxImageClipHandle {
        self as *const Clip as OfxImageClipHandle
    }
    /// # Safety
    /// `h` is null or a clip's handle.
    pub(crate) unsafe fn from_handle<'a>(h: OfxImageClipHandle) -> Option<&'a Clip> {
        (h as *const Clip).as_ref()
    }
}

/// A clip's properties before the plug-in sets any (defineClipProperties).
pub(crate) fn define_clip_properties(p: &PropertySet, name: &str) {
    p.set_string(kOfxPropType, &[kOfxTypeClip]);
    p.set_string(kOfxPropName, &[name]);
    p.set_string(kOfxPropLabel, &[name]);
    p.set_string(kOfxPropShortLabel, &[name]);
    p.set_string(kOfxPropLongLabel, &[name]);
    p.empty(kOfxImageEffectPropSupportedComponents, Kind::String);
    p.set_int(kOfxImageEffectPropTemporalClipAccess, &[0]);
    p.set_int(kOfxImageClipPropOptional, &[0]);
    p.set_int(kOfxImageClipPropIsMask, &[0]);
    p.set_string(kOfxImageClipPropFieldExtraction, &[kOfxImageFieldDoubled]);
    p.set_int(kOfxImageEffectPropSupportsTiles, &[1]);
}

/// What a plug-in has said of one copy of its effect.
#[derive(Default)]
pub(crate) struct Said {
    /// The last thing it said, for a render that fails.
    pub message: String,
    /// Kept up until the plug-in clears it (ofxEffectMessage).
    pub persistent: String,
    /// Said in passing, for ofxTakeNotices.
    pub notices: Vec<String>,
}

/// Who hears an effect's progress while a button is answered, and the label
/// it last gave. The listener lives on the stack of the press it was given
/// to, and is taken away before that press returns.
pub(crate) struct Progress {
    pub hear: Option<*const (dyn Fn(&str, f64) -> bool + Sync)>,
    pub label: String,
}

/// An effect: a plug-in's description of itself, of itself in a context, or
/// the copy of it one layer keeps (an instance).
pub(crate) struct Effect {
    pub plugin: *const Plugin,
    pub props: PropertySet,
    pub params: ParamSet,
    pub clips: Mutex<Vec<Box<Clip>>>,
    /// An instance's own: held while it draws.
    pub render: Mutex<()>,
    /// The pixel depth its pictures are at (depthFor).
    pub depth: Depth,
    /// The render, button or region question under way, if any.
    pub binding: AtomicPtr<Binding>,
    /// The controls as it was last told them (packed as ofxRender's values).
    pub applied: Mutex<Vec<f32>>,
    pub usable: AtomicBool,
    pub output_premultiplied: AtomicBool,
    pub said: Mutex<Said>,
    pub progress: Mutex<Progress>,
}

// SAFETY: the plug-in a description points to lives for the program; what
// changes is locked or atomic.
unsafe impl Send for Effect {}
unsafe impl Sync for Effect {}

impl Effect {
    pub(crate) fn new(plugin: *const Plugin, depth: Depth) -> Effect {
        Effect {
            plugin,
            props: PropertySet::new(),
            params: ParamSet::default(),
            clips: Mutex::new(Vec::new()),
            render: Mutex::new(()),
            depth,
            binding: AtomicPtr::new(std::ptr::null_mut()),
            applied: Mutex::new(Vec::new()),
            usable: AtomicBool::new(false),
            output_premultiplied: AtomicBool::new(true),
            said: Mutex::new(Said::default()),
            progress: Mutex::new(Progress { hear: None, label: String::new() }),
        }
    }
    pub(crate) fn handle(&self) -> OfxImageEffectHandle {
        self as *const Effect as OfxImageEffectHandle
    }
    /// # Safety
    /// `h` is null or an effect's handle.
    pub(crate) unsafe fn from_handle<'a>(h: OfxImageEffectHandle) -> Option<&'a Effect> {
        (h as *const Effect).as_ref()
    }
    pub(crate) fn plugin(&self) -> Option<&Plugin> {
        // SAFETY: plug-ins are never let go of.
        unsafe { self.plugin.as_ref() }
    }
    pub(crate) fn binding(&self) -> Option<&Binding> {
        // SAFETY: a binding is set for the length of the call it belongs to.
        unsafe { self.binding.load(Ordering::Acquire).as_ref() }
    }
    pub(crate) fn clip(&self, name: &str) -> Option<&Clip> {
        let clips = lock(&self.clips);
        let found: *const Clip = &**clips.iter().find(|c| c.name == name)?;
        // SAFETY: a clip, once made, stays in its box until the effect goes.
        Some(unsafe { &*found })
    }
    pub(crate) fn all_clips(&self) -> Vec<&Clip> {
        let clips = lock(&self.clips);
        // SAFETY: as clip.
        clips.iter().map(|c| unsafe { &*(&**c as *const Clip) }).collect()
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        lock(&KNOWN).remove(&(self as *const Effect as usize));
    }
}

// Messages arrive with a handle that may be an effect or anything else; only
// the effects made here are taken as effects.
static KNOWN: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);

pub(crate) fn know(e: &Effect) {
    lock(&KNOWN).insert(e as *const Effect as usize);
}

pub(crate) fn known_effect<'a>(handle: *const c_void) -> Option<&'a Effect> {
    if lock(&KNOWN).contains(&(handle as usize)) {
        // SAFETY: a known effect is still there (it is forgotten as it goes).
        unsafe { (handle as *const Effect).as_ref() }
    } else {
        None
    }
}

// --- How a control sets its parameter -----------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum How {
    Double,
    Int,
    Bool,
    Choice,
    StrChoice,
    Colour,
    /// A transition's, set by this host: 0 the layer leaves, 1 it arrives.
    Direction,
    /// A retimer's: the frames its source time is from the layer's own.
    Offset,
}

/// One how-to per control that holds values: which parameter it sets, and
/// how.
#[derive(Clone, Debug)]
pub(crate) struct Slot {
    pub how: How,
    pub param: String,
    pub component: usize,
    pub floats: usize,
    /// 1 or 2: the person sets a fraction of the frame's width or height,
    /// and the plug-in reads it in the frame's own coordinates.
    pub normalise: u8,
    pub alpha: bool,
    pub enums: Vec<String>,
}

impl Slot {
    pub(crate) fn new(how: How, param: &str) -> Slot {
        Slot { how, param: param.to_string(), component: 0, floats: 1, normalise: 0, alpha: false, enums: Vec::new() }
    }
}

/// One control's value, `v` (as many floats as the slot takes), into the
/// parameter it sets (setSlot).
pub(crate) fn set_slot(s: &Slot, p: &Param, v: &[f32], canonical_w: f64, canonical_h: f64, time: f64) {
    if v.len() < s.floats {
        return;
    }
    let mut value = lock(&p.value);
    let first = f64::from(v[0]);
    match s.how {
        How::Double => {
            value.d[s.component] = match s.normalise {
                1 => first * canonical_w,
                2 => first * canonical_h,
                _ => first,
            }
        }
        How::Int => value.i[s.component] = first.round() as i32,
        How::Bool => value.i[0] = i32::from(v[0] >= 0.5),
        How::Choice => value.i[0] = first.round() as i32,
        How::StrChoice => {
            if !s.enums.is_empty() {
                let at = (first.round() as i64).clamp(0, s.enums.len() as i64 - 1) as usize;
                value.s = c_text(&s.enums[at]);
            }
        }
        How::Colour => {
            for k in 0..if s.alpha { 4 } else { 3 } {
                value.d[k] = f64::from(v[k]);
            }
        }
        How::Direction => {}
        How::Offset => value.d[0] = time + first,
    }
}

// --- The pictures of a render under way ---------------------------------------------

/// What a render, a button or a region question has bound to its instance:
/// its pictures, which clip is the layer, and the layer at other times.
pub(crate) struct Binding {
    pub source: *mut u8,
    pub output: *mut u8,
    pub row_bytes: i32,
    pub width: i32,
    pub height: i32,
    /// The image's lower left corner in pixels, which is below and left of
    /// 0 when it reaches past the layer's own picture -- that is 0 to
    /// content_w and content_h -- to leave room for a plug-in drawing beyond
    /// it.
    pub x1: i32,
    pub y1: i32,
    pub content_w: i32,
    pub content_h: i32,
    pub depth: Depth,
    pub scale: f64,
    pub time: f64,
    /// The clip that is the layer -- Source, or one side of a transition;
    /// none for a generator.
    pub layer_clip: String,
    /// A transition's other side: nothing.
    pub blank: *mut u8,
    /// The other pictures the effect takes, by clip, bottom row first in the
    /// plug-in's format.
    pub inputs: HashMap<String, Buffer>,
    /// The layer at other times, for the length of the render.
    pub frames: *const OtherTimes<'static>,
    pub fetched: Mutex<Fetched>,
    /// The size of the frame, for the controls set as fractions of it.
    pub canonical_w: f64,
    pub canonical_h: f64,
}

// SAFETY: the memory a binding points to outlives it; what changes is locked.
unsafe impl Send for Binding {}
unsafe impl Sync for Binding {}

/// What was fetched of other times in one render: the source at each time
/// asked for (a plug-in asks for the same frame for every strip it draws),
/// and the parameters at each time.
#[derive(Default)]
pub(crate) struct Fetched {
    pub frames: Vec<(f64, Option<Buffer>)>,
    pub snapshots: Vec<(f64, Vec<Box<Param>>)>,
}

impl Default for Binding {
    fn default() -> Binding {
        Binding {
            source: std::ptr::null_mut(),
            output: std::ptr::null_mut(),
            row_bytes: 0,
            width: 0,
            height: 0,
            x1: 0,
            y1: 0,
            content_w: 0,
            content_h: 0,
            depth: Depth::Byte,
            scale: 1.0,
            time: 0.0,
            layer_clip: String::new(),
            blank: std::ptr::null_mut(),
            inputs: HashMap::new(),
            frames: std::ptr::null(),
            fetched: Mutex::new(Fetched::default()),
            canonical_w: 0.0,
            canonical_h: 0.0,
        }
    }
}

impl Binding {
    pub(crate) fn frames(&self) -> Option<&OtherTimes<'static>> {
        // SAFETY: the times given to a render outlive it.
        unsafe { self.frames.as_ref() }
    }

    /// The picture at `when` as the plug-in reads it, bottom row first;
    /// none when there is none to be had (otherFrame).
    fn other_frame(&self, when: f64) -> Option<*mut u8> {
        let frames = self.frames()?;
        let at = frames.at?;
        let when = if frames.last >= frames.first { when.clamp(frames.first, frames.last) } else { when };
        let mut fetched = lock(&self.fetched);
        if let Some((_, known)) = fetched.frames.iter().find(|(t, _)| *t == when) {
            return known.as_ref().map(Buffer::ptr);
        }
        let made = at(when);
        let (w, h) = (self.width.max(0) as usize, self.height.max(0) as usize);
        let ready = match made {
            Some(picture) if picture.width == w && picture.height == h && picture.fits() => {
                Buffer::for_picture(w, h, self.depth).map(|(buffer, raster)| {
                    // SAFETY: a picture of the size it says, into memory of the same size.
                    unsafe { flip_into(&Raster::of_ref(&picture), &raster, false) };
                    buffer
                })
            }
            _ => None,
        };
        let pointer = ready.as_ref().map(Buffer::ptr);
        fetched.frames.push((when, ready));
        pointer
    }
}

// --- Parameters at other times ------------------------------------------------------
// In a render the host was told the layer's controls at any time it asks for
// (OtherTimes::values) and where their keyframes are. Outside a render, or
// without them, a parameter has the one value it was given for the frame
// being drawn, and no keyframes.

/// The parameter's keyframes: those of every control it is made of, in
/// order (keysOf).
pub(crate) fn keys_of(p: &Param) -> Vec<f64> {
    // SAFETY: an owner outlives its parameters.
    let Some(e) = (unsafe { p.owner.as_ref() }) else { return Vec::new() };
    let (Some(b), Some(plugin)) = (e.binding(), e.plugin()) else { return Vec::new() };
    let Some(frames) = b.frames() else { return Vec::new() };
    let mut keys: Vec<f64> = Vec::new();
    for (k, s) in plugin.slots().iter().enumerate() {
        if s.param == p.name {
            if let Some(times) = frames.keys.get(k) {
                keys.extend_from_slice(times);
            }
        }
    }
    keys.sort_by(f64::total_cmp);
    keys.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    keys
}

/// The parameter as it is at each of `when`: itself at the time being
/// drawn, and wherever nothing else is known. The times not asked for before
/// are asked for together -- through the plug-in host, one question
/// (paramsAt).
pub(crate) fn params_at<'a>(p: &'a Param, when: &[f64]) -> Vec<&'a Param> {
    let mut found: Vec<&'a Param> = vec![p; when.len()];
    // SAFETY: an owner outlives its parameters.
    let Some(e) = (unsafe { p.owner.as_ref() }) else { return found };
    let (Some(b), Some(plugin)) = (e.binding(), e.plugin()) else { return found };
    let Some(values) = b.frames().and_then(|f| f.values) else { return found };
    if !plugin.slots().iter().any(|s| s.param == p.name) {
        return found;
    }
    let other = |t: f64| (t - b.time).abs() > 1e-9;
    let mut fetched = lock(&b.fetched);
    let mut missing: Vec<f64> = Vec::new();
    for &t in when {
        if other(t) && !fetched.snapshots.iter().any(|(s, _)| *s == t) && !missing.contains(&t) {
            missing.push(t);
        }
    }
    if !missing.is_empty() {
        let got = values(&missing);
        for (n, &t) in missing.iter().enumerate() {
            let mut snapshot: Vec<Box<Param>> = Vec::new();
            if let Some(v) = got.get(n) {
                let mut at = 0usize;
                for s in plugin.slots() {
                    if at + s.floats > v.len() {
                        break;
                    }
                    let value = &v[at..at + s.floats];
                    at += s.floats;
                    if s.how == How::Direction {
                        continue;
                    }
                    let Some(now) = e.params.find(&s.param) else { continue };
                    let index = match snapshot.iter().position(|q| q.name == s.param) {
                        Some(i) => i,
                        None => {
                            snapshot.push(Box::new(now.snapshot()));
                            snapshot.len() - 1
                        }
                    };
                    set_slot(s, &snapshot[index], value, b.canonical_w, b.canonical_h, t);
                }
            }
            fetched.snapshots.push((t, snapshot));
        }
    }
    for (n, &t) in when.iter().enumerate() {
        if !other(t) {
            continue;
        }
        let Some((_, snapshot)) = fetched.snapshots.iter().find(|(s, _)| *s == t) else { continue };
        if let Some(q) = snapshot.iter().find(|q| q.name == p.name) {
            // SAFETY: a snapshot stays in its box until the render ends,
            // after the plug-in has stopped asking.
            found[n] = unsafe { &*(&**q as *const Param) };
        }
    }
    found
}

// --- The image effect suite ----------------------------------------------------------

/// A picture handed to a plug-in (clipGetImage): its properties first, so
/// their address is the picture's.
#[repr(C)]
struct Image {
    props: PropertySet,
    binding: *const Binding,
}

static LIVE_IMAGES: LazyLock<Mutex<HashMap<usize, Box<Image>>>> = LazyLock::new(Default::default);
static IMAGE_SERIAL: AtomicI32 = AtomicI32::new(0);

// SAFETY: an image's binding is only compared, never followed, once handed out.
unsafe impl Send for Image {}

/// The pictures handed out for a render and not given back, let go with it.
pub(crate) fn release_images_of(b: *const Binding) {
    lock(&LIVE_IMAGES).retain(|_, image| image.binding != b);
}

/// What every render-time action's arguments say about the card: not used.
pub(crate) fn no_gpu(args: &PropertySet) {
    args.set_int(kOfxImageEffectPropOpenGLEnabled, &[0]);
    args.set_int(kOfxImageEffectPropCudaEnabled, &[0]);
    args.set_pointer(kOfxImageEffectPropCudaStream, std::ptr::null());
    args.set_int(kOfxImageEffectPropMetalEnabled, &[0]);
    args.set_pointer(kOfxImageEffectPropMetalCommandQueue, std::ptr::null());
    args.set_int(kOfxImageEffectPropOpenCLEnabled, &[0]);
    args.set_pointer(kOfxImageEffectPropOpenCLCommandQueue, std::ptr::null());
}

unsafe fn name_of<'a>(name: *const c_char) -> Option<&'a str> {
    if name.is_null() {
        None
    } else {
        CStr::from_ptr(name).to_str().ok()
    }
}

unsafe extern "C" fn get_property_set(e: OfxImageEffectHandle, props: *mut OfxPropertySetHandle) -> OfxStatus {
    let Some(effect) = Effect::from_handle(e) else { return kOfxStatErrBadHandle };
    if props.is_null() {
        return kOfxStatErrBadHandle;
    }
    *props = effect.props.handle();
    kOfxStatOK
}

unsafe extern "C" fn get_param_set(e: OfxImageEffectHandle, params: *mut OfxParamSetHandle) -> OfxStatus {
    let Some(effect) = Effect::from_handle(e) else { return kOfxStatErrBadHandle };
    if params.is_null() {
        return kOfxStatErrBadHandle;
    }
    *params = effect.params.handle();
    kOfxStatOK
}

unsafe extern "C" fn clip_define(e: OfxImageEffectHandle, name: *const c_char, props: *mut OfxPropertySetHandle) -> OfxStatus {
    let (Some(effect), Some(name)) = (Effect::from_handle(e), name_of(name)) else { return kOfxStatErrBadHandle };
    let clip = match effect.clip(name) {
        Some(c) => c,
        None => {
            let made = Box::new(Clip { name: name.to_string(), props: PropertySet::new(), owner: effect });
            define_clip_properties(&made.props, name);
            let at: *const Clip = &*made;
            lock(&effect.clips).push(made);
            &*at
        }
    };
    if !props.is_null() {
        *props = clip.props.handle();
    }
    kOfxStatOK
}

unsafe extern "C" fn clip_get_handle(
    e: OfxImageEffectHandle,
    name: *const c_char,
    clip: *mut OfxImageClipHandle,
    props: *mut OfxPropertySetHandle,
) -> OfxStatus {
    let (Some(effect), Some(name)) = (Effect::from_handle(e), name_of(name)) else { return kOfxStatErrBadHandle };
    if clip.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(found) = effect.clip(name) else { return kOfxStatErrUnknown };
    *clip = found.handle();
    if !props.is_null() {
        *props = found.props.handle();
    }
    kOfxStatOK
}

unsafe extern "C" fn clip_get_property_set(clip: OfxImageClipHandle, props: *mut OfxPropertySetHandle) -> OfxStatus {
    let Some(clip) = Clip::from_handle(clip) else { return kOfxStatErrBadHandle };
    if props.is_null() {
        return kOfxStatErrBadHandle;
    }
    *props = clip.props.handle();
    kOfxStatOK
}

unsafe extern "C" fn clip_get_image(
    h: OfxImageClipHandle,
    time: OfxTime,
    _region: *const OfxRectD,
    image_handle: *mut OfxPropertySetHandle,
) -> OfxStatus {
    let Some(clip) = Clip::from_handle(h) else { return kOfxStatErrBadHandle };
    if image_handle.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(owner) = clip.owner.as_ref() else { return kOfxStatFailed };
    let Some(b) = owner.binding() else { return kOfxStatFailed };
    if clip.props.get_int(kOfxImageClipPropConnected, 0, 0) == 0 {
        return kOfxStatFailed;
    }
    let name = clip.name.as_str();
    let other_side = name == kOfxImageEffectTransitionSourceFromClipName || name == kOfxImageEffectTransitionSourceToClipName;
    let mut data: *mut u8 = if name == kOfxImageEffectOutputClipName {
        b.output
    } else if name == b.layer_clip {
        b.source
    } else if other_side {
        b.blank
    } else if let Some(input) = b.inputs.get(name) {
        input.ptr()
    } else {
        std::ptr::null_mut()
    };
    if data.is_null() {
        return kOfxStatFailed;
    }
    // Another frame of the source. Where there is none to be had -- no
    // frames given, or the layer could not be drawn then -- the one being
    // drawn stands in for it: a trail of echoes of the same picture rather
    // than a failed render.
    if data == b.source && (time - b.time).abs() > 1e-6 {
        if let Some(other) = b.other_frame(time) {
            data = other;
        }
    }
    let image = Box::new(Image { props: PropertySet::new(), binding: b });
    let p = &image.props;
    let bounds = [b.x1, b.y1, b.x1 + b.width, b.y1 + b.height];
    p.set_string(kOfxPropType, &[kOfxTypeImage]);
    p.set_pointer(kOfxImagePropData, data as *const c_void);
    p.set_pointer(kOfxImageEffectPropOpenCLImage, std::ptr::null());
    p.set_int(kOfxImagePropBounds, &bounds);
    // A picture given is defined over the layer's own; the output over all
    // of it.
    if name == kOfxImageEffectOutputClipName {
        p.set_int(kOfxImagePropRegionOfDefinition, &bounds);
    } else {
        p.set_int(kOfxImagePropRegionOfDefinition, &[0, 0, b.content_w, b.content_h]);
    }
    p.set_int(kOfxImagePropRowBytes, &[b.row_bytes]);
    p.set_string(kOfxImageEffectPropComponents, &[kOfxImageComponentRGBA]);
    p.set_string(kOfxImageEffectPropPixelDepth, &[b.depth.ofx()]);
    let straight = name == kOfxImageEffectOutputClipName && !owner.output_premultiplied.load(Ordering::Relaxed);
    p.set_string(kOfxImageEffectPropPreMultiplication, &[if straight { kOfxImageUnPreMultiplied } else { kOfxImagePreMultiplied }]);
    p.set_double(kOfxImageEffectPropRenderScale, &[b.scale, b.scale]);
    p.set_double(kOfxImagePropPixelAspectRatio, &[1.0]);
    p.set_string(kOfxImagePropField, &[kOfxImageFieldNone]);
    let serial = IMAGE_SERIAL.fetch_add(1, Ordering::Relaxed);
    p.set_string(kOfxImagePropUniqueIdentifier, &[&format!("{name}{serial}")]);
    p.set_double(kOfxPropTime, &[time]);
    *image_handle = image.props.handle();
    let key = &*image as *const Image as usize;
    lock(&LIVE_IMAGES).insert(key, image);
    kOfxStatOK
}

unsafe extern "C" fn clip_release_image(h: OfxPropertySetHandle) -> OfxStatus {
    if h.is_null() {
        return kOfxStatErrBadHandle;
    }
    // The property set is the first member, so its address is the image's.
    let removed = lock(&LIVE_IMAGES).remove(&(h as usize));
    if removed.is_some() {
        kOfxStatOK
    } else {
        kOfxStatErrBadHandle
    }
}

unsafe extern "C" fn clip_get_region_of_definition(h: OfxImageClipHandle, _time: OfxTime, bounds: *mut OfxRectD) -> OfxStatus {
    let Some(clip) = Clip::from_handle(h) else { return kOfxStatErrBadHandle };
    if bounds.is_null() {
        return kOfxStatErrBadHandle;
    }
    let owner = clip.owner.as_ref();
    // The pictures given are the layer's, its own size; the output reaches
    // as far as the image does.
    if let Some(b) = owner.and_then(Effect::binding) {
        *bounds = if clip.name == kOfxImageEffectOutputClipName {
            OfxRectD {
                x1: f64::from(b.x1) / b.scale,
                y1: f64::from(b.y1) / b.scale,
                x2: f64::from(b.x1 + b.width) / b.scale,
                y2: f64::from(b.y1 + b.height) / b.scale,
            }
        } else {
            OfxRectD { x1: 0.0, y1: 0.0, x2: f64::from(b.content_w) / b.scale, y2: f64::from(b.content_h) / b.scale }
        };
        return kOfxStatOK;
    }
    let (w, h) = match owner {
        Some(e) => (
            e.props.get_double(kOfxImageEffectPropProjectSize, 0, 1920.0),
            e.props.get_double(kOfxImageEffectPropProjectSize, 1, 1080.0),
        ),
        None => (0.0, 0.0),
    };
    *bounds = OfxRectD { x1: 0.0, y1: 0.0, x2: w, y2: h };
    kOfxStatOK
}

unsafe extern "C" fn abort_render(_: OfxImageEffectHandle) -> c_int {
    0
}

// Memory a plug-in asks for, aligned for any pixel: its size kept just before
// it, so it can be let go of by its address alone.
const MEMORY_ALIGN: usize = 64;

unsafe fn aligned_alloc(bytes: usize) -> *mut c_void {
    let Some(total) = bytes.max(1).checked_add(MEMORY_ALIGN) else { return std::ptr::null_mut() };
    let Ok(layout) = std::alloc::Layout::from_size_align(total, MEMORY_ALIGN) else { return std::ptr::null_mut() };
    let base = std::alloc::alloc(layout);
    if base.is_null() {
        return std::ptr::null_mut();
    }
    *(base as *mut usize) = total;
    base.add(MEMORY_ALIGN) as *mut c_void
}

unsafe fn aligned_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let base = (data as *mut u8).sub(MEMORY_ALIGN);
    let total = *(base as *const usize);
    std::alloc::dealloc(base, std::alloc::Layout::from_size_align_unchecked(total, MEMORY_ALIGN));
}

unsafe extern "C" fn image_memory_alloc(_: OfxImageEffectHandle, bytes: usize, memory: *mut OfxImageMemoryHandle) -> OfxStatus {
    if memory.is_null() {
        return kOfxStatErrBadHandle;
    }
    let data = aligned_alloc(bytes);
    if data.is_null() {
        return kOfxStatErrMemory;
    }
    // The handle holds the memory's address.
    *memory = Box::into_raw(Box::new(data as usize)) as OfxImageMemoryHandle;
    kOfxStatOK
}

unsafe extern "C" fn image_memory_free(memory: OfxImageMemoryHandle) -> OfxStatus {
    if memory.is_null() {
        return kOfxStatErrBadHandle;
    }
    let held = Box::from_raw(memory as *mut usize);
    aligned_free(*held as *mut c_void);
    kOfxStatOK
}

unsafe extern "C" fn image_memory_lock(memory: OfxImageMemoryHandle, pointer: *mut *mut c_void) -> OfxStatus {
    if memory.is_null() || pointer.is_null() {
        return kOfxStatErrBadHandle;
    }
    *pointer = *(memory as *const usize) as *mut c_void;
    kOfxStatOK
}

unsafe extern "C" fn image_memory_unlock(memory: OfxImageMemoryHandle) -> OfxStatus {
    if memory.is_null() {
        kOfxStatErrBadHandle
    } else {
        kOfxStatOK
    }
}

pub(crate) static IMAGE_EFFECT_SUITE: OfxImageEffectSuiteV1 = OfxImageEffectSuiteV1 {
    getPropertySet: get_property_set,
    getParamSet: get_param_set,
    clipDefine: clip_define,
    clipGetHandle: clip_get_handle,
    clipGetPropertySet: clip_get_property_set,
    clipGetImage: clip_get_image,
    clipReleaseImage: clip_release_image,
    clipGetRegionOfDefinition: clip_get_region_of_definition,
    abort: abort_render,
    imageMemoryAlloc: image_memory_alloc,
    imageMemoryFree: image_memory_free,
    imageMemoryLock: image_memory_lock,
    imageMemoryUnlock: image_memory_unlock,
};

// The OpenGL render suite. This host draws nothing on the card and says so
// (kOfxImageEffectPropOpenGLRenderSupported is "false"), as the C++ host did
// on a machine that gave it no OpenGL; a plug-in that fetches the suite all
// the same has it, and is never given a texture.
unsafe extern "C" fn clip_load_texture(
    _: OfxImageClipHandle,
    _: OfxTime,
    _: *const c_char,
    _: *const OfxRectD,
    _: *mut OfxPropertySetHandle,
) -> OfxStatus {
    kOfxStatErrUnsupported
}
unsafe extern "C" fn clip_free_texture(_: OfxPropertySetHandle) -> OfxStatus {
    kOfxStatErrBadHandle
}
unsafe extern "C" fn flush_resources() -> OfxStatus {
    kOfxStatOK
}

static OPENGL_SUITE: OfxImageEffectOpenGLRenderSuiteV1 =
    OfxImageEffectOpenGLRenderSuiteV1 { clipLoadTexture: clip_load_texture, clipFreeTexture: clip_free_texture, flushResources: flush_resources };

// --- The parameter suite ---------------------------------------------------------------
// Values are read and written through C varargs, in the kinds the parameter's
// type calls for: here four 64-bit slots after the fixed arguments
// (ffi::OfxParameterSuiteV1). Only as many are read as the type takes.

unsafe extern "C" fn param_define(
    set: OfxParamSetHandle,
    kind: *const c_char,
    name: *const c_char,
    props: *mut OfxPropertySetHandle,
) -> OfxStatus {
    let (Some(params), Some(kind), Some(name)) = (ParamSet::from_handle(set), name_of(kind), name_of(name)) else {
        return kOfxStatErrBadHandle;
    };
    if params.find(name).is_some() {
        return kOfxStatErrExists;
    }
    let param = Box::new(Param::new(kind, name, std::ptr::null()));
    define_param_properties(&param.props, kind, name);
    if !props.is_null() {
        *props = param.props.handle();
    }
    lock(&params.params).push(param);
    kOfxStatOK
}

unsafe extern "C" fn param_get_handle(
    set: OfxParamSetHandle,
    name: *const c_char,
    param: *mut OfxParamHandle,
    props: *mut OfxPropertySetHandle,
) -> OfxStatus {
    let (Some(params), Some(name)) = (ParamSet::from_handle(set), name_of(name)) else { return kOfxStatErrBadHandle };
    if param.is_null() {
        return kOfxStatErrBadHandle;
    }
    let Some(found) = params.find(name) else { return kOfxStatErrUnknown };
    *param = found.handle();
    if !props.is_null() {
        *props = found.props.handle();
    }
    kOfxStatOK
}

unsafe extern "C" fn param_set_get_property_set(set: OfxParamSetHandle, props: *mut OfxPropertySetHandle) -> OfxStatus {
    let Some(params) = ParamSet::from_handle(set) else { return kOfxStatErrBadHandle };
    if props.is_null() {
        return kOfxStatErrBadHandle;
    }
    *props = params.props.handle();
    kOfxStatOK
}

unsafe extern "C" fn param_get_property_set(param: OfxParamHandle, props: *mut OfxPropertySetHandle) -> OfxStatus {
    let Some(param) = Param::from_handle(param) else { return kOfxStatErrBadHandle };
    if props.is_null() {
        return kOfxStatErrBadHandle;
    }
    *props = param.props.handle();
    kOfxStatOK
}

/// The value out through the caller's pointers, times `factor` (readValue).
#[inline(never)]
unsafe fn read_value(p: Option<&Param>, slots: &[u64; 4], factor: f64) -> OfxStatus {
    let Some(p) = p else { return kOfxStatErrBadHandle };
    let doubles = double_count(&p.kind);
    let ints = int_count(&p.kind);
    let v = lock(&p.value);
    if doubles > 0 {
        for (k, &slot) in slots.iter().enumerate().take(doubles) {
            let out = slot as *mut f64;
            if !out.is_null() {
                *out = v.d[k] * factor;
            }
        }
    } else if ints > 0 {
        for (k, &slot) in slots.iter().enumerate().take(ints) {
            let out = slot as *mut c_int;
            if !out.is_null() {
                *out = (f64::from(v.i[k]) * factor) as c_int;
            }
        }
    } else if is_text(&p.kind) {
        let out = slots[0] as *mut *const c_char;
        if !out.is_null() {
            *out = v.s.as_ptr();
        }
    } else {
        return kOfxStatErrBadHandle;
    }
    kOfxStatOK
}

/// The value from the caller's arguments: doubles, ints, or a string
/// (writeValue).
#[inline(never)]
unsafe fn write_value(p: Option<&Param>, slots: &[u64; 4]) -> OfxStatus {
    let Some(p) = p else { return kOfxStatErrBadHandle };
    let doubles = double_count(&p.kind);
    let ints = int_count(&p.kind);
    let mut v = lock(&p.value);
    if doubles > 0 {
        for (k, &slot) in slots.iter().enumerate().take(doubles) {
            v.d[k] = f64::from_bits(slot);
        }
    } else if ints > 0 {
        for (k, &slot) in slots.iter().enumerate().take(ints) {
            v.i[k] = slot as u32 as i32;
        }
    } else if is_text(&p.kind) {
        let text = slots[0] as *const c_char;
        v.s = if text.is_null() { CString::default() } else { CStr::from_ptr(text).to_owned() };
    } else {
        return kOfxStatErrBadHandle;
    }
    kOfxStatOK
}

/// `values`, one per component, out through the caller's pointers
/// (writeNumbers).
#[inline(never)]
unsafe fn write_numbers(p: &Param, slots: &[u64; 4], values: &[f64; 4]) -> OfxStatus {
    let doubles = double_count(&p.kind);
    let ints = int_count(&p.kind);
    if doubles > 0 {
        for (k, &slot) in slots.iter().enumerate().take(doubles) {
            let out = slot as *mut f64;
            if !out.is_null() {
                *out = values[k];
            }
        }
    } else if ints > 0 {
        for (k, &slot) in slots.iter().enumerate().take(ints) {
            let out = slot as *mut c_int;
            if !out.is_null() {
                *out = values[k].round() as c_int;
            }
        }
    } else {
        return kOfxStatErrBadHandle;
    }
    kOfxStatOK
}

unsafe extern "C" fn param_get_value(h: OfxParamHandle, a: u64, b: u64, c: u64, d: u64) -> OfxStatus {
    let slots = [a, b, c, d];
    read_value(Param::from_handle(h), &slots, 1.0)
}

unsafe extern "C" fn param_get_value_at_time(h: OfxParamHandle, time: OfxTime, a: u64, b: u64, c: u64, d: u64) -> OfxStatus {
    let slots = [a, b, c, d];
    get_value_at_time(Param::from_handle(h), time, &slots)
}

#[inline(never)]
unsafe fn get_value_at_time(p: Option<&Param>, time: f64, slots: &[u64; 4]) -> OfxStatus {
    let Some(p) = p else { return kOfxStatErrBadHandle };
    let at = params_at(p, &[time]);
    read_value(at.first().copied(), slots, 1.0)
}

/// How fast it changes at `time`, per frame: nothing unless it is
/// animated, and then from the values half a frame to either side.
unsafe extern "C" fn param_get_derivative(h: OfxParamHandle, time: OfxTime, a: u64, b: u64, c: u64, d: u64) -> OfxStatus {
    let slots = [a, b, c, d];
    derivative(Param::from_handle(h), time, &slots)
}

#[inline(never)]
unsafe fn derivative(p: Option<&Param>, time: f64, slots: &[u64; 4]) -> OfxStatus {
    let Some(p) = p else { return kOfxStatErrBadHandle };
    if keys_of(p).is_empty() {
        return read_value(Some(p), slots, 0.0);
    }
    const HALF: f64 = 0.5;
    let around = params_at(p, &[time - HALF, time + HALF]);
    let mut rate = [0.0; 4];
    for (k, r) in rate.iter_mut().enumerate().take(double_count(&p.kind).max(int_count(&p.kind))) {
        *r = (around[1].component(k) - around[0].component(k)) / (2.0 * HALF);
    }
    write_numbers(p, slots, &rate)
}

/// Its sum from `time1` to `time2`: the value times the span unless it is
/// animated, and then by the trapezium rule over every frame and keyframe in
/// between (exact where it changes in straight lines from key to key).
unsafe extern "C" fn param_get_integral(
    h: OfxParamHandle,
    time1: OfxTime,
    time2: OfxTime,
    a: u64,
    b: u64,
    c: u64,
    d: u64,
) -> OfxStatus {
    let slots = [a, b, c, d];
    let span = [time1, time2];
    integral(Param::from_handle(h), &span, &slots)
}

#[inline(never)]
unsafe fn integral(p: Option<&Param>, span: &[f64; 2], slots: &[u64; 4]) -> OfxStatus {
    let Some(p) = p else { return kOfxStatErrBadHandle };
    let (time1, time2) = (span[0], span[1]);
    let keys = keys_of(p);
    if keys.is_empty() || time1 == time2 {
        return read_value(Some(p), slots, time2 - time1);
    }
    let (from, to) = (time1.min(time2), time1.max(time2));
    // A frame at a time, or coarser over a very long span.
    let step = ((to - from) / 20000.0).max(1.0);
    let mut at = vec![from, to];
    let mut t = (from / step).floor() * step + step;
    while t < to {
        at.push(t);
        t += step;
    }
    at.extend(keys.iter().copied().filter(|&k| k > from && k < to));
    at.sort_by(f64::total_cmp);
    at.dedup();
    let values = params_at(p, &at);
    let mut sum = [0.0; 4];
    let count = double_count(&p.kind).max(int_count(&p.kind));
    for n in 0..at.len().saturating_sub(1) {
        for (k, s) in sum.iter_mut().enumerate().take(count) {
            *s += (values[n].component(k) + values[n + 1].component(k)) * 0.5 * (at[n + 1] - at[n]);
        }
    }
    if time2 < time1 {
        for s in &mut sum {
            *s = -*s;
        }
    }
    write_numbers(p, slots, &sum)
}

unsafe extern "C" fn param_set_value(h: OfxParamHandle, a: u64, b: u64, c: u64, d: u64) -> OfxStatus {
    let slots = [a, b, c, d];
    write_value(Param::from_handle(h), &slots)
}

unsafe extern "C" fn param_set_value_at_time(h: OfxParamHandle, _time: OfxTime, a: u64, b: u64, c: u64, d: u64) -> OfxStatus {
    let slots = [a, b, c, d];
    write_value(Param::from_handle(h), &slots)
}

unsafe extern "C" fn param_get_num_keys(h: OfxParamHandle, count: *mut c_uint) -> OfxStatus {
    let Some(p) = Param::from_handle(h) else { return kOfxStatErrBadHandle };
    if count.is_null() {
        return kOfxStatErrBadHandle;
    }
    *count = keys_of(p).len() as c_uint;
    kOfxStatOK
}

unsafe extern "C" fn param_get_key_time(h: OfxParamHandle, nth: c_uint, time: *mut OfxTime) -> OfxStatus {
    let Some(p) = Param::from_handle(h) else { return kOfxStatErrBadHandle };
    if time.is_null() {
        return kOfxStatErrBadHandle;
    }
    match keys_of(p).get(nth as usize) {
        Some(&t) => {
            *time = t;
            kOfxStatOK
        }
        None => kOfxStatErrBadIndex,
    }
}

/// The key at `time` (direction 0), the last one before it (-1), or the
/// first one after it (1).
unsafe extern "C" fn param_get_key_index(h: OfxParamHandle, time: OfxTime, direction: c_int, index: *mut c_int) -> OfxStatus {
    let Some(p) = Param::from_handle(h) else { return kOfxStatErrBadHandle };
    if index.is_null() {
        return kOfxStatErrBadHandle;
    }
    let keys = keys_of(p);
    let mut found: i64 = -1;
    for (k, &t) in keys.iter().enumerate() {
        if direction == 0 && (t - time).abs() < 1e-6 {
            found = k as i64;
        }
        if direction < 0 && t < time - 1e-6 {
            found = k as i64;
        }
        if direction > 0 && t > time + 1e-6 && found < 0 {
            found = k as i64;
        }
    }
    if found < 0 {
        return kOfxStatFailed;
    }
    *index = found as c_int;
    kOfxStatOK
}

unsafe extern "C" fn param_delete_key(h: OfxParamHandle, _: OfxTime) -> OfxStatus {
    if h.is_null() {
        kOfxStatErrBadHandle
    } else {
        kOfxStatOK
    }
}

unsafe extern "C" fn param_delete_all_keys(h: OfxParamHandle) -> OfxStatus {
    if h.is_null() {
        kOfxStatErrBadHandle
    } else {
        kOfxStatOK
    }
}

unsafe extern "C" fn param_copy(to: OfxParamHandle, from: OfxParamHandle, _: OfxTime, _: *const OfxRangeD) -> OfxStatus {
    let (Some(a), Some(b)) = (Param::from_handle(to), Param::from_handle(from)) else { return kOfxStatErrBadHandle };
    if a.kind != b.kind {
        return kOfxStatErrValue;
    }
    if !std::ptr::eq(a, b) {
        let value = lock(&b.value).clone();
        *lock(&a.value) = value;
    }
    kOfxStatOK
}

unsafe extern "C" fn param_edit_begin(set: OfxParamSetHandle, _: *const c_char) -> OfxStatus {
    if set.is_null() {
        kOfxStatErrBadHandle
    } else {
        kOfxStatOK
    }
}

unsafe extern "C" fn param_edit_end(set: OfxParamSetHandle) -> OfxStatus {
    if set.is_null() {
        kOfxStatErrBadHandle
    } else {
        kOfxStatOK
    }
}

pub(crate) static PARAMETER_SUITE: OfxParameterSuiteV1 = OfxParameterSuiteV1 {
    paramDefine: param_define,
    paramGetHandle: param_get_handle,
    paramSetGetPropertySet: param_set_get_property_set,
    paramGetPropertySet: param_get_property_set,
    paramGetValue: param_get_value,
    paramGetValueAtTime: param_get_value_at_time,
    paramGetDerivative: param_get_derivative,
    paramGetIntegral: param_get_integral,
    paramSetValue: param_set_value,
    paramSetValueAtTime: param_set_value_at_time,
    paramGetNumKeys: param_get_num_keys,
    paramGetKeyTime: param_get_key_time,
    paramGetKeyIndex: param_get_key_index,
    paramDeleteKey: param_delete_key,
    paramDeleteAllKeys: param_delete_all_keys,
    paramCopy: param_copy,
    paramEditBegin: param_edit_begin,
    paramEditEnd: param_edit_end,
};

// --- Memory --------------------------------------------------------------------------

unsafe extern "C" fn memory_alloc(_: *mut c_void, bytes: usize, data: *mut *mut c_void) -> OfxStatus {
    if data.is_null() {
        return kOfxStatErrBadHandle;
    }
    *data = aligned_alloc(bytes);
    if (*data).is_null() {
        kOfxStatErrMemory
    } else {
        kOfxStatOK
    }
}

unsafe extern "C" fn memory_free(data: *mut c_void) -> OfxStatus {
    aligned_free(data);
    kOfxStatOK
}

static MEMORY_SUITE: OfxMemorySuiteV1 = OfxMemorySuiteV1 { memoryAlloc: memory_alloc, memoryFree: memory_free };

// --- Threads -----------------------------------------------------------------------

thread_local! {
    static THREAD_INDEX: std::cell::Cell<c_uint> = const { std::cell::Cell::new(0) };
    static SPAWNED_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct SendPointer(*mut c_void);
// SAFETY: the plug-in's argument is the plug-in's to share among its threads.
unsafe impl Send for SendPointer {}
unsafe impl Sync for SendPointer {}

fn cpus() -> c_uint {
    std::thread::available_parallelism().map_or(1, |n| n.get() as c_uint).max(1)
}

/// A plug-in's own threads, spawned for it: the calling thread takes the
/// first share and new ones the rest (multiThread).
unsafe extern "C" fn multi_thread(func: Option<OfxThreadFunctionV1>, count: c_uint, argument: *mut c_void) -> OfxStatus {
    let Some(func) = func else { return kOfxStatErrBadHandle };
    let count = if count == 0 { cpus() } else { count };
    let argument = SendPointer(argument);
    let argument = &argument;
    std::thread::scope(|s| {
        let mut inline = Vec::new();
        for index in 1..count {
            let spawned = std::thread::Builder::new().spawn_scoped(s, move || {
                THREAD_INDEX.with(|i| i.set(index));
                SPAWNED_THREAD.with(|t| t.set(true));
                // SAFETY: the plug-in's own function, with its own argument.
                unsafe { func(index, count, argument.0) };
            });
            if spawned.is_err() {
                inline.push(index);
            }
        }
        let before = THREAD_INDEX.with(|i| i.replace(0));
        func(0, count, argument.0);
        for index in inline {
            THREAD_INDEX.with(|i| i.set(index));
            func(index, count, argument.0);
        }
        THREAD_INDEX.with(|i| i.set(before));
    });
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_num_cpus(count: *mut c_uint) -> OfxStatus {
    if count.is_null() {
        return kOfxStatErrBadHandle;
    }
    *count = cpus();
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_index(index: *mut c_uint) -> OfxStatus {
    if index.is_null() {
        return kOfxStatErrBadHandle;
    }
    *index = THREAD_INDEX.with(|i| i.get());
    kOfxStatOK
}

unsafe extern "C" fn multi_thread_is_spawned_thread() -> c_int {
    c_int::from(SPAWNED_THREAD.with(|t| t.get()))
}

/// A mutex a plug-in made: one thread may lock it again and again, and
/// unlocks it as often.
struct RecursiveMutex {
    state: Mutex<(u64, u32)>,
    freed: Condvar,
}

/// A number for the calling thread, never 0.
fn thread_token() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    thread_local! {
        static TOKEN: u64 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    TOKEN.with(|t| *t)
}

impl RecursiveMutex {
    fn lock(&self) {
        let me = thread_token();
        let mut state = lock(&self.state);
        while state.1 > 0 && state.0 != me {
            state = self.freed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.0 = me;
        state.1 += 1;
    }
    fn try_lock(&self) -> bool {
        let me = thread_token();
        let mut state = lock(&self.state);
        if state.1 > 0 && state.0 != me {
            return false;
        }
        state.0 = me;
        state.1 += 1;
        true
    }
    fn unlock(&self) -> bool {
        let me = thread_token();
        let mut state = lock(&self.state);
        if state.1 == 0 || state.0 != me {
            return false;
        }
        state.1 -= 1;
        if state.1 == 0 {
            state.0 = 0;
            self.freed.notify_one();
        }
        true
    }
}

unsafe extern "C" fn mutex_create(mutex: *mut OfxMutexHandle, lock_count: c_int) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    let made = Box::new(RecursiveMutex { state: Mutex::new((0, 0)), freed: Condvar::new() });
    for _ in 0..lock_count.max(0) {
        made.lock();
    }
    *mutex = Box::into_raw(made) as OfxMutexHandle;
    kOfxStatOK
}

unsafe extern "C" fn mutex_destroy(mutex: OfxMutexHandle) -> OfxStatus {
    if mutex.is_null() {
        return kOfxStatErrBadHandle;
    }
    drop(Box::from_raw(mutex as *mut RecursiveMutex));
    kOfxStatOK
}

unsafe extern "C" fn mutex_lock(mutex: OfxMutexHandle) -> OfxStatus {
    let Some(m) = (mutex as *const RecursiveMutex).as_ref() else { return kOfxStatErrBadHandle };
    m.lock();
    kOfxStatOK
}

unsafe extern "C" fn mutex_unlock(mutex: OfxMutexHandle) -> OfxStatus {
    let Some(m) = (mutex as *const RecursiveMutex).as_ref() else { return kOfxStatErrBadHandle };
    if m.unlock() {
        kOfxStatOK
    } else {
        kOfxStatFailed
    }
}

unsafe extern "C" fn mutex_try_lock(mutex: OfxMutexHandle) -> OfxStatus {
    let Some(m) = (mutex as *const RecursiveMutex).as_ref() else { return kOfxStatErrBadHandle };
    if m.try_lock() {
        kOfxStatOK
    } else {
        kOfxStatFailed
    }
}

static MULTI_THREAD_SUITE: OfxMultiThreadSuiteV1 = OfxMultiThreadSuiteV1 {
    multiThread: multi_thread,
    multiThreadNumCPUs: multi_thread_num_cpus,
    multiThreadIndex: multi_thread_index,
    multiThreadIsSpawnedThread: multi_thread_is_spawned_thread,
    mutexCreate: mutex_create,
    mutexDestroy: mutex_destroy,
    mutexLock: mutex_lock,
    mutexUnLock: mutex_unlock,
    mutexTryLock: mutex_try_lock,
};

// --- Messages ----------------------------------------------------------------------

/// What kind a message is, as Wavy-Flo shows it.
fn message_kind(kind: Option<&str>) -> &'static str {
    match kind {
        Some(k) if k == kOfxMessageError => "error",
        Some(k) if k == kOfxMessageWarning => "warning",
        _ => "message",
    }
}

/// A message (message, setPersistentMessage), its varargs in eight slots.
struct Message<'a> {
    handle: *mut c_void,
    kind: *const c_char,
    format: *const c_char,
    slots: &'a [u64; 8],
    persistent: bool,
}

/// A message: kept as the last thing said (what a failed render shows), and
/// -- an error, a warning or a note, not a log line -- shown in passing, or
/// kept up beside the effect when persistent (note).
#[inline(never)]
unsafe fn note(m: &Message) -> OfxStatus {
    let mut text = if m.format.is_null() { String::new() } else { fmt::printf(CStr::from_ptr(m.format).to_bytes(), m.slots) };
    if text.len() > 2047 {
        let mut end = 2047;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    let kind = name_of(m.kind);
    let log = kind == Some(kOfxMessageLog);
    if let Some(e) = known_effect(m.handle) {
        let mut said = lock(&e.said);
        said.message = text.clone();
        if m.persistent {
            said.persistent = format!("{}: {}", message_kind(kind), text);
        } else if !log && !text.is_empty() && said.notices.len() < 16 {
            said.notices.push(text);
        }
    }
    // Nobody is there to answer a question in the middle of a render.
    if kind == Some(kOfxMessageQuestion) {
        kOfxStatReplyDefault
    } else {
        kOfxStatOK
    }
}

unsafe extern "C" fn message(
    handle: *mut c_void,
    kind: *const c_char,
    _id: *const c_char,
    format: *const c_char,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
    a7: u64,
) -> OfxStatus {
    let slots = [a0, a1, a2, a3, a4, a5, a6, a7];
    note(&Message { handle, kind, format, slots: &slots, persistent: false })
}

unsafe extern "C" fn set_persistent_message(
    handle: *mut c_void,
    kind: *const c_char,
    _id: *const c_char,
    format: *const c_char,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
    a7: u64,
) -> OfxStatus {
    let slots = [a0, a1, a2, a3, a4, a5, a6, a7];
    note(&Message { handle, kind, format, slots: &slots, persistent: true })
}

unsafe extern "C" fn clear_persistent_message(handle: *mut c_void) -> OfxStatus {
    if let Some(e) = known_effect(handle) {
        lock(&e.said).persistent.clear();
    }
    kOfxStatOK
}

static MESSAGE_SUITE_V1: OfxMessageSuiteV1 = OfxMessageSuiteV1 { message };
static MESSAGE_SUITE_V2: OfxMessageSuiteV2 =
    OfxMessageSuiteV2 { message, setPersistentMessage: set_persistent_message, clearPersistentMessage: clear_persistent_message };

// --- Progress ----------------------------------------------------------------------
// Heard by whoever is waiting on the effect (a button pressed), and stopped
// when they say so; at any other time, nobody.

/// The listener told `fraction` under the label last given: false when it
/// says to stop.
fn tell_progress(e: &Effect, label: Option<String>, fraction: f64) -> bool {
    let mut progress = lock(&e.progress);
    if let Some(label) = label {
        progress.label = label;
    }
    let Some(hear) = progress.hear else { return true };
    // SAFETY: the listener is there for as long as it is set (Progress).
    unsafe { (*hear)(&progress.label, fraction) }
}

unsafe extern "C" fn progress_start(handle: *mut c_void, label: *const c_char) -> OfxStatus {
    if let Some(e) = known_effect(handle) {
        if !tell_progress(e, Some(text_of(label).unwrap_or_default()), 0.0) {
            return kOfxStatReplyNo;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn progress_update(handle: *mut c_void, fraction: f64) -> OfxStatus {
    if let Some(e) = known_effect(handle) {
        if !tell_progress(e, None, fraction.clamp(0.0, 1.0)) {
            return kOfxStatReplyNo;
        }
    }
    kOfxStatOK
}

unsafe extern "C" fn progress_end(handle: *mut c_void) -> OfxStatus {
    if let Some(e) = known_effect(handle) {
        tell_progress(e, None, 1.0);
    }
    kOfxStatOK
}

unsafe extern "C" fn progress_start_v2(handle: *mut c_void, label: *const c_char, _id: *const c_char) -> OfxStatus {
    progress_start(handle, label)
}

static PROGRESS_SUITE_V1: OfxProgressSuiteV1 =
    OfxProgressSuiteV1 { progressStart: progress_start, progressUpdate: progress_update, progressEnd: progress_end };
static PROGRESS_SUITE_V2: OfxProgressSuiteV2 =
    OfxProgressSuiteV2 { progressStart: progress_start_v2, progressUpdate: progress_update, progressEnd: progress_end };

// --- Interacts ----------------------------------------------------------------------
// No overlays are drawn in the viewer, so no interact is ever made: a plug-in
// that fetches the suite has it, and never has a handle to use it with.

unsafe extern "C" fn interact_swap_buffers(_: OfxInteractHandle) -> OfxStatus {
    kOfxStatErrBadHandle
}
unsafe extern "C" fn interact_redraw(_: OfxInteractHandle) -> OfxStatus {
    kOfxStatErrBadHandle
}
unsafe extern "C" fn interact_get_property_set(_: OfxInteractHandle, _: *mut OfxPropertySetHandle) -> OfxStatus {
    kOfxStatErrBadHandle
}

static INTERACT_SUITE: OfxInteractSuiteV1 = OfxInteractSuiteV1 {
    interactSwapBuffers: interact_swap_buffers,
    interactRedraw: interact_redraw,
    interactGetPropertySet: interact_get_property_set,
};

// --- Curves ------------------------------------------------------------------------
// Straight lines between the control points, held flat past the ends.

/// Curve `index` of a curve parameter, for `work` (curveOf).
unsafe fn with_curve<R>(h: OfxParamHandle, index: c_int, work: impl FnOnce(&mut Vec<(f64, f64)>) -> R) -> Option<R> {
    let p = Param::from_handle(h)?;
    if p.kind != kOfxParamTypeParametric || index < 0 {
        return None;
    }
    let dimension = p.props.get_int(kOfxParamPropParametricDimension, 0, 1).max(1) as usize;
    let index = index as usize;
    if index >= dimension {
        return None;
    }
    let mut curves = lock(&p.curves);
    if curves.len() < dimension {
        curves.resize(dimension, Vec::new());
    }
    Some(work(&mut curves[index]))
}

fn sort_curve(curve: &mut [(f64, f64)]) {
    curve.sort_by(|a, b| a.0.total_cmp(&b.0));
}

unsafe extern "C" fn curve_value(h: OfxParamHandle, index: c_int, _: OfxTime, at: f64, value: *mut f64) -> OfxStatus {
    if value.is_null() {
        return kOfxStatErrBadHandle;
    }
    let found = with_curve(h, index, |curve| {
        let (Some(&first), Some(&last)) = (curve.first(), curve.last()) else { return 0.0 };
        if at <= first.0 {
            return first.1;
        }
        if at >= last.0 {
            return last.1;
        }
        for pair in curve.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if at <= b.0 {
                let span = b.0 - a.0;
                return if span > 0.0 { a.1 + (b.1 - a.1) * (at - a.0) / span } else { b.1 };
            }
        }
        last.1
    });
    match found {
        Some(v) => {
            *value = v;
            kOfxStatOK
        }
        None => kOfxStatErrBadIndex,
    }
}

unsafe extern "C" fn curve_points(h: OfxParamHandle, index: c_int, _: f64, count: *mut c_int) -> OfxStatus {
    if count.is_null() {
        return kOfxStatErrBadHandle;
    }
    match with_curve(h, index, |curve| curve.len()) {
        Some(n) => {
            *count = n as c_int;
            kOfxStatOK
        }
        None => kOfxStatErrBadIndex,
    }
}

unsafe extern "C" fn curve_point(h: OfxParamHandle, index: c_int, _: f64, nth: c_int, key: *mut f64, value: *mut f64) -> OfxStatus {
    let found = with_curve(h, index, |curve| usize::try_from(nth).ok().and_then(|n| curve.get(n).copied())).flatten();
    match found {
        Some((k, v)) => {
            if !key.is_null() {
                *key = k;
            }
            if !value.is_null() {
                *value = v;
            }
            kOfxStatOK
        }
        None => kOfxStatErrBadIndex,
    }
}

unsafe extern "C" fn curve_set_point(h: OfxParamHandle, index: c_int, _: f64, nth: c_int, key: f64, value: f64, _: bool) -> OfxStatus {
    let done = with_curve(h, index, |curve| {
        let Some(point) = usize::try_from(nth).ok().and_then(|n| curve.get_mut(n)) else { return false };
        *point = (key, value);
        sort_curve(curve);
        true
    });
    if done == Some(true) {
        kOfxStatOK
    } else {
        kOfxStatErrBadIndex
    }
}

unsafe extern "C" fn curve_add_point(h: OfxParamHandle, index: c_int, _: f64, key: f64, value: f64, _: bool) -> OfxStatus {
    let done = with_curve(h, index, |curve| {
        curve.push((key, value));
        sort_curve(curve);
    });
    if done.is_some() {
        kOfxStatOK
    } else {
        kOfxStatErrBadIndex
    }
}

unsafe extern "C" fn curve_delete_point(h: OfxParamHandle, index: c_int, nth: c_int) -> OfxStatus {
    let done = with_curve(h, index, |curve| match usize::try_from(nth) {
        Ok(n) if n < curve.len() => {
            curve.remove(n);
            true
        }
        _ => false,
    });
    if done == Some(true) {
        kOfxStatOK
    } else {
        kOfxStatErrBadIndex
    }
}

unsafe extern "C" fn curve_delete_all(h: OfxParamHandle, index: c_int) -> OfxStatus {
    if with_curve(h, index, |curve| curve.clear()).is_some() {
        kOfxStatOK
    } else {
        kOfxStatErrBadIndex
    }
}

static PARAMETRIC_SUITE: OfxParametricParameterSuiteV1 = OfxParametricParameterSuiteV1 {
    parametricParamGetValue: curve_value,
    parametricParamGetNControlPoints: curve_points,
    parametricParamGetNthControlPoint: curve_point,
    parametricParamSetNthControlPoint: curve_set_point,
    parametricParamAddControlPoint: curve_add_point,
    parametricParamDeleteControlPoint: curve_delete_point,
    parametricParamDeleteAllControlPoints: curve_delete_all,
};

// --- The timeline ---------------------------------------------------------------------

unsafe extern "C" fn get_time(instance: *mut c_void, time: *mut f64) -> OfxStatus {
    if time.is_null() {
        return kOfxStatErrBadHandle;
    }
    *time = known_effect(instance).and_then(Effect::binding).map_or(0.0, |b| b.time);
    kOfxStatOK
}
unsafe extern "C" fn goto_time(_: *mut c_void, _: f64) -> OfxStatus {
    kOfxStatOK
}
unsafe extern "C" fn get_time_bounds(_: *mut c_void, first: *mut f64, last: *mut f64) -> OfxStatus {
    if !first.is_null() {
        *first = 0.0;
    }
    if !last.is_null() {
        *last = 100000.0;
    }
    kOfxStatOK
}

static TIMELINE_SUITE: OfxTimeLineSuiteV1 =
    OfxTimeLineSuiteV1 { getTime: get_time, gotoTime: goto_time, getTimeBounds: get_time_bounds };

// --- The host ----------------------------------------------------------------------------

/// What the host can do (hostProperties).
fn host_properties() -> &'static PropertySet {
    static HOST: OnceLock<PropertySet> = OnceLock::new();
    HOST.get_or_init(|| {
        let p = PropertySet::new();
        let version: [i32; 3] = [
            env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap_or(0),
            env!("CARGO_PKG_VERSION_MINOR").parse().unwrap_or(0),
            env!("CARGO_PKG_VERSION_PATCH").parse().unwrap_or(0),
        ];
        p.set_string(kOfxPropType, &[kOfxTypeImageEffectHost]);
        p.set_string(kOfxPropName, &["com.wavyflo.WavyFlo"]);
        p.set_string(kOfxPropLabel, &["Wavy-Flo"]);
        p.set_int(kOfxPropAPIVersion, &[1, 4]);
        p.set_int(kOfxPropVersion, &version);
        p.set_string(kOfxPropVersionLabel, &[env!("CARGO_PKG_VERSION")]);
        p.set_int(kOfxImageEffectHostPropIsBackground, &[0]);
        p.set_int(kOfxImageEffectPropSupportsOverlays, &[0]);
        p.set_int(kOfxImageEffectPropSupportsMultiResolution, &[1]);
        p.set_int(kOfxImageEffectPropSupportsTiles, &[0]);
        p.set_int(kOfxImageEffectPropTemporalClipAccess, &[1]);
        p.set_string(kOfxImageEffectPropSupportedComponents, &[kOfxImageComponentRGBA]);
        p.set_string(
            kOfxImageEffectPropSupportedContexts,
            &[kOfxImageEffectContextFilter, kOfxImageEffectContextGeneral, kOfxImageEffectContextTransition, kOfxImageEffectContextGenerator],
        );
        p.set_string(kOfxImageEffectPropSupportedPixelDepths, &[kOfxBitDepthByte, kOfxBitDepthShort, kOfxBitDepthFloat]);
        p.set_int(kOfxImageEffectPropSupportsMultipleClipDepths, &[0]);
        p.set_int(kOfxImageEffectPropSupportsMultipleClipPARs, &[0]);
        p.set_int(kOfxImageEffectPropSetableFrameRate, &[0]);
        p.set_int(kOfxImageEffectPropSetableFielding, &[0]);
        p.set_int(kOfxParamHostPropSupportsCustomInteract, &[0]);
        p.set_int(kOfxParamHostPropSupportsStringAnimation, &[0]);
        p.set_int(kOfxParamHostPropSupportsChoiceAnimation, &[0]);
        p.set_int(kOfxParamHostPropSupportsBooleanAnimation, &[0]);
        p.set_int(kOfxParamHostPropSupportsCustomAnimation, &[0]);
        p.set_int(kOfxParamHostPropSupportsStrChoice, &[1]);
        p.set_int(kOfxParamHostPropSupportsStrChoiceAnimation, &[0]);
        p.set_int(kOfxParamHostPropSupportsParametricAnimation, &[0]);
        p.set_int(kOfxParamHostPropMaxParameters, &[-1]);
        p.set_int(kOfxParamHostPropMaxPages, &[0]);
        p.set_int(kOfxParamHostPropPageRowColumnCount, &[0, 0]);
        p.set_pointer(kOfxPropHostOSHandle, std::ptr::null());
        p.set_int(kOfxImageEffectInstancePropSequentialRender, &[0]);
        // Nothing is drawn on the card here: a plug-in that can also draw on
        // the processor is drawn there, one that cannot is told why.
        p.set_string(kOfxImageEffectPropOpenGLRenderSupported, &["false"]);
        p.set_string(kOfxImageEffectPropCudaRenderSupported, &["false"]);
        p.set_string(kOfxImageEffectPropMetalRenderSupported, &["false"]);
        p.set_string(kOfxImageEffectPropOpenCLRenderSupported, &["false"]);
        p.set_string(kOfxImageEffectPropCudaStreamSupported, &["false"]);
        // Asks for draft renders while a preview plays.
        p.set_int(kOfxImageEffectPropRenderQualityDraft, &[1]);
        p.set_string(kOfxImageEffectHostPropNativeOrigin, &[kOfxHostNativeOriginBottomLeft]);
        p
    })
}

unsafe extern "C" fn fetch_suite(_: OfxPropertySetHandle, name: *const c_char, version: c_int) -> *const c_void {
    let Some(name) = name_of(name) else { return std::ptr::null() };
    fn at<T>(suite: &'static T) -> *const c_void {
        suite as *const T as *const c_void
    }
    match (name, version) {
        (n, 1) if n == kOfxPropertySuite => at(&props::PROPERTY_SUITE),
        (n, 1) if n == kOfxOpenGLRenderSuite => at(&OPENGL_SUITE),
        (n, 1) if n == kOfxImageEffectSuite => at(&IMAGE_EFFECT_SUITE),
        (n, 1) if n == kOfxParameterSuite => at(&PARAMETER_SUITE),
        (n, 1) if n == kOfxMemorySuite => at(&MEMORY_SUITE),
        (n, 1) if n == kOfxMultiThreadSuite => at(&MULTI_THREAD_SUITE),
        (n, 1) if n == kOfxMessageSuite => at(&MESSAGE_SUITE_V1),
        (n, 2) if n == kOfxMessageSuite => at(&MESSAGE_SUITE_V2),
        (n, 1) if n == kOfxProgressSuite => at(&PROGRESS_SUITE_V1),
        (n, 2) if n == kOfxProgressSuite => at(&PROGRESS_SUITE_V2),
        (n, 1) if n == kOfxInteractSuite => at(&INTERACT_SUITE),
        (n, 1) if n == kOfxParametricParameterSuite => at(&PARAMETRIC_SUITE),
        (n, 1) if n == kOfxTimeLineSuite => at(&TIMELINE_SUITE),
        _ => {
            note_gap(format!("suite {name} v{version}"));
            std::ptr::null()
        }
    }
}

/// The host handed to every plug-in (host()).
pub(crate) fn host() -> *mut OfxHost {
    struct Shared(OfxHost);
    // SAFETY: the host's property set is locked inside; the struct itself is
    // never changed.
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}
    static HOST: OnceLock<Shared> = OnceLock::new();
    let shared = HOST.get_or_init(|| Shared(OfxHost { host: host_properties().handle(), fetchSuite: fetch_suite }));
    &shared.0 as *const OfxHost as *mut OfxHost
}
