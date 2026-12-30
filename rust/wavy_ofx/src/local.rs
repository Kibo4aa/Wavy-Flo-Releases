//! The plug-ins run in this process (ofx_host.cpp's ofx_local namespace and
//! what it rests on): bundles loaded, each plug-in asked what it is and what
//! can be set on it, the copies of effects layers keep, and their renders,
//! region questions and buttons. The public functions in lib.rs choose
//! between this and the plug-in host process (worker.rs), which runs this
//! same code in a process of its own.
//!
//! Rust has no structured exception handling: a plug-in that faults here
//! takes this process with it. In Wavy-Flo plug-ins run in the plug-in host
//! process; this process runs them itself for the tests and for debugging.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{c_void, CStr};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use windows::core::{s, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};

use crate::ffi::*;
use crate::pixels::{flip_into, Buffer, Depth, Raster};
use crate::props::{text_of, PropertySet};
use crate::suites::{
    default_text, holds_value, keys_of, know, no_gpu, release_images_of, set_slot, set_value_text, value_text, Binding, Clip,
    Effect, How, Param, Slot,
};
use crate::{lock, Control, ControlKind, EffectEntry, EffectKind, Picture, PluginHandle, Rect, RenderOptions, TextMode};

// --- Bundles and plug-ins ---------------------------------------------------------------

/// A bundle's library, loaded.
pub(crate) struct Bundle {
    pub path: String,
    /// The library (an HMODULE), until everything is unloaded.
    module: Mutex<usize>,
}

/// A plug-in as loaded: its entry points, what it described, and the copies
/// of it layers keep. Never let go of: handles to it are kept everywhere.
pub(crate) struct Plugin {
    pub ofx: *const OfxPlugin,
    /// It crashed (in this process that is never seen: the process went with
    /// it), and is not called again.
    pub broken: AtomicBool,
    /// Told to unload as the application closes: nothing more is drawn with it.
    pub unloaded: AtomicBool,
    /// Whether its output changes from frame to frame on its own: -1 until an
    /// instance has been asked.
    pub varies: AtomicI32,
    /// Held while a plug-in that is not safe to run twice at once draws.
    pub unsafe_lock: Mutex<()>,
    pub instances: Mutex<HashMap<String, Arc<Effect>>>,
    pub descriptor: OnceLock<Box<Effect>>,
    /// Descriptions in contexts that did not fit: kept, since the plug-in may
    /// hold on to their handles.
    pub tried_contexts: Mutex<Vec<Box<Effect>>>,
    pub described: OnceLock<Described>,
}

// SAFETY: the plug-in's own struct lives as long as its library; everything
// that changes is locked or atomic.
unsafe impl Send for Plugin {}
unsafe impl Sync for Plugin {}

/// What a plug-in said of itself, once it has been described and taken.
pub(crate) struct Described {
    /// Its description in the context it works in here.
    pub context_descriptor: Box<Effect>,
    pub context: String,
    /// The best depth it takes, for an instance with no frame yet to go by,
    /// and all it takes.
    pub depth: Depth,
    pub depths: Vec<Depth>,
    pub thread_safety: String,
    /// Draws on the card: 0 not, 1 it can, 2 only there; and whether it can
    /// draw on the processor at all.
    pub card: i32,
    pub processor: bool,
    pub multi_resolution: bool,
    /// One per control holding values, and those values to start with.
    pub slots: Vec<Slot>,
    pub initial: Vec<f32>,
    /// Its own name, for what it says.
    pub label: String,
}

impl Plugin {
    fn new(ofx: *const OfxPlugin) -> Plugin {
        Plugin {
            ofx,
            broken: AtomicBool::new(false),
            unloaded: AtomicBool::new(false),
            varies: AtomicI32::new(-1),
            unsafe_lock: Mutex::new(()),
            instances: Mutex::new(HashMap::new()),
            descriptor: OnceLock::new(),
            tried_contexts: Mutex::new(Vec::new()),
            described: OnceLock::new(),
        }
    }
    pub(crate) fn described(&self) -> Option<&Described> {
        self.described.get()
    }
    pub(crate) fn slots(&self) -> &[Slot] {
        self.described().map_or(&[], |d| &d.slots)
    }
    fn gone(&self) -> bool {
        self.broken.load(Ordering::Acquire) || self.unloaded.load(Ordering::Acquire)
    }
}

/// An action, handed to the plug-in's main entry (call).
pub(crate) fn call(
    plugin: &Plugin,
    action: &CStr,
    handle: *const c_void,
    in_args: Option<&PropertySet>,
    out_args: Option<&PropertySet>,
) -> OfxStatus {
    if plugin.broken.load(Ordering::Acquire) {
        return kOfxStatErrFatal;
    }
    // SAFETY: the plug-in's struct lives as long as its library.
    let Some(main) = (unsafe { plugin.ofx.as_ref() }).and_then(|o| o.mainEntry) else { return kOfxStatErrFatal };
    let handle_of = |p: Option<&PropertySet>| p.map_or(std::ptr::null_mut(), PropertySet::handle);
    // SAFETY: the plug-in's own entry point, with handles of this host's.
    unsafe { main(action.as_ptr(), handle, handle_of(in_args), handle_of(out_args)) }
}

/// The plug-in a handle names, when it is loaded in this process.
pub(crate) fn local_of(entry: &EffectEntry) -> Option<&'static Plugin> {
    entry.plugin.as_ref().and_then(|h| h.local)
}

// --- What has been loaded ----------------------------------------------------------------

struct Registry {
    bundles: Vec<&'static Bundle>,
    loaded: Vec<&'static Plugin>,
    /// Loaded, then turned away (a feature this host lacks): kept until the
    /// application closes and unloaded with the rest.
    turned_away: Vec<&'static Plugin>,
    /// What each folder gave, by its absolute path in lower case.
    folders: HashMap<String, Vec<EffectEntry>>,
    refusals: Refusals,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        bundles: Vec::new(),
        loaded: Vec::new(),
        turned_away: Vec::new(),
        folders: HashMap::new(),
        refusals: Refusals::default(),
    })
});

// Plug-ins turned away for what this host cannot do -- a feature it lacks --
// written down so the next start does not load them again to hear the same
// answer (one commercial suite alone is a hundred of them, seconds at every
// start). Kept per binary, by its name, size and date, so a changed plug-in
// is asked again; and asked again anyway after two weeks, or when this host
// learns more (REFUSALS_HOST). Not remembered: a plug-in that refused to load
// (licensing is decided there, and a licence can be bought) or that could not
// be loaded at all.
const REFUSALS_HOST: i64 = 3; // 2: other frames are offered; 3: transitions and generators
const REFUSALS_DAYS: f64 = 14.0;

#[derive(Default)]
struct Refusals {
    file: Option<PathBuf>,
    bundles: Map<String, Value>,
    changed: bool,
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

/// A binary as it is now: its name, size and date (bundleStamp).
fn bundle_stamp(binary: &Path) -> String {
    let name = binary.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (size, date) = match std::fs::metadata(binary) {
        Ok(m) => {
            let date = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            (m.len(), date)
        }
        Err(_) => (0, 0),
    };
    format!("{name}|{size}|{date}")
}

/// Whether a refusal is for something that lasts (lasting).
fn lasting(problem: &str) -> bool {
    !problem.starts_with("refused to load") && !problem.starts_with("could not be loaded") && !problem.starts_with("crashed while loading")
}

fn read_json(file: &Path) -> Map<String, Value> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// The refusals file as written by this host, or nothing.
fn saved_bundles(file: &Path) -> Map<String, Value> {
    let saved = read_json(file);
    if saved.get("host").and_then(Value::as_f64) == Some(REFUSALS_HOST as f64) {
        saved.get("bundles").and_then(Value::as_object).cloned().unwrap_or_default()
    } else {
        Map::new()
    }
}

/// Written whole or not at all (QSaveFile).
fn write_refusals(file: &Path, bundles: &Map<String, Value>) -> bool {
    let mut document = Map::new();
    document.insert("bundles".into(), Value::Object(bundles.clone()));
    document.insert("host".into(), Value::from(REFUSALS_HOST));
    let Ok(text) = serde_json::to_string_pretty(&Value::Object(document)) else { return false };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".writing");
    let temporary = PathBuf::from(temporary);
    if std::fs::write(&temporary, text).is_err() {
        return false;
    }
    if std::fs::rename(&temporary, file).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return false;
    }
    true
}

fn save_refusals(refusals: &mut Refusals) {
    let Some(file) = refusals.file.clone() else { return };
    if refusals.changed && write_refusals(&file, &refusals.bundles) {
        refusals.changed = false;
    }
}

/// Where refusals are kept, read afresh (rememberRefusals).
pub(crate) fn remember_refusals(file: Option<&Path>, ask_again: bool) {
    let mut registry = lock(&REGISTRY);
    let refusals = &mut registry.refusals;
    refusals.file = file.map(Path::to_path_buf);
    refusals.bundles = Map::new();
    refusals.changed = false;
    let Some(file) = file else { return };
    if ask_again {
        refusals.changed = true;
    } else {
        refusals.bundles = saved_bundles(file);
    }
}

/// A bundle written down as turned away as a whole: the plug-in host cannot
/// write it itself when it is the bundle that stopped it
/// (rememberBundleRefused). What is in memory here is read again from the
/// file before the next load.
pub(crate) fn remember_bundle_refused(file: &Path, binary: &str, why: &str) {
    let _registry = lock(&REGISTRY);
    let mut bundles = saved_bundles(file);
    let mut plugins = Map::new();
    plugins.insert("*".into(), Value::from(why));
    let mut entry = Map::new();
    entry.insert("checked".into(), Value::from(now_ms()));
    entry.insert("plugins".into(), Value::Object(plugins));
    entry.insert("whole".into(), Value::from(why));
    bundles.insert(bundle_stamp(Path::new(binary)), Value::Object(entry));
    write_refusals(file, &bundles);
}

/// This time's refusals of a bundle, written down when they last
/// (remember): unchanged since written, an entry keeps its date, so it is
/// still asked again when that is two weeks old.
fn remember(refusals: &mut Refusals, stamp: &str, turned: &Map<String, Value>, whole: &str) {
    if refusals.file.is_none() {
        return;
    }
    if turned.is_empty() && whole.is_empty() {
        if refusals.bundles.remove(stamp).is_some() {
            refusals.changed = true;
        }
        return;
    }
    let empty = Map::new();
    let before = refusals.bundles.get(stamp);
    let before_plugins = before.and_then(|b| b.get("plugins")).and_then(Value::as_object).unwrap_or(&empty);
    let before_whole = before.and_then(|b| b.get("whole")).and_then(Value::as_str).unwrap_or("");
    if before_plugins == turned && before_whole == whole {
        return;
    }
    let mut entry = Map::new();
    entry.insert("checked".into(), Value::from(now_ms()));
    entry.insert("plugins".into(), Value::Object(turned.clone()));
    if !whole.is_empty() {
        entry.insert("whole".into(), Value::from(whole));
    }
    refusals.bundles.insert(stamp.to_string(), Value::Object(entry));
    refusals.changed = true;
}

// --- Describing a plug-in ------------------------------------------------------------

/// An effect's properties before the plug-in describes itself
/// (defineEffectProperties).
fn define_effect_properties(p: &PropertySet, binary: &str) {
    p.set_string(kOfxPropType, &[kOfxTypeImageEffect]);
    p.set_string(kOfxPropLabel, &[""]);
    p.set_string(kOfxPropShortLabel, &[""]);
    p.set_string(kOfxPropLongLabel, &[""]);
    p.empty(kOfxPropVersion, crate::props::Kind::Int);
    p.set_string(kOfxPropVersionLabel, &[""]);
    p.set_string(kOfxPropPluginDescription, &[""]);
    p.empty(kOfxImageEffectPropSupportedContexts, crate::props::Kind::String);
    p.set_string(kOfxImageEffectPluginPropGrouping, &[""]);
    p.set_int(kOfxImageEffectPluginPropSingleInstance, &[0]);
    p.set_string(kOfxImageEffectPluginRenderThreadSafety, &[kOfxImageEffectRenderInstanceSafe]);
    p.set_int(kOfxImageEffectPluginPropHostFrameThreading, &[0]);
    p.set_pointer(kOfxImageEffectPluginPropOverlayInteractV1, std::ptr::null());
    p.set_int(kOfxImageEffectPropSupportsMultiResolution, &[1]);
    p.set_int(kOfxImageEffectPropSupportsTiles, &[1]);
    p.set_int(kOfxImageEffectPropTemporalClipAccess, &[0]);
    p.empty(kOfxImageEffectPropSupportedPixelDepths, crate::props::Kind::String);
    p.set_int(kOfxImageEffectPluginPropFieldRenderTwiceAlways, &[1]);
    p.set_int(kOfxImageEffectPropSupportsMultipleClipDepths, &[0]);
    p.set_int(kOfxImageEffectPropSupportsMultipleClipPARs, &[0]);
    p.empty(kOfxImageEffectPropClipPreferencesSlaveParam, crate::props::Kind::String);
    p.set_string(kOfxPluginPropFilePath, &[binary]);
    p.set_string(kOfxImageEffectPropOpenGLRenderSupported, &["false"]);
    p.set_string(kOfxImageEffectPropCudaRenderSupported, &["false"]);
    p.set_string(kOfxImageEffectPropMetalRenderSupported, &["false"]);
    p.set_string(kOfxImageEffectPropOpenCLRenderSupported, &["false"]);
}

/// What a person reads for an object: its label, long label or short one.
fn label(p: &PropertySet, fallback: &str) -> String {
    for key in [kOfxPropLabel, kOfxPropLongLabel, kOfxPropShortLabel] {
        let text = p.get_string(key, 0, "");
        if !text.is_empty() {
            return text;
        }
    }
    fallback.to_string()
}

fn finite(v: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn bounded(v: f64) -> f64 {
    finite(v, 0.0).clamp(-1e6, 1e6)
}

/// The controls being made from a plug-in's parameters (describeControls).
struct Describing<'a> {
    params: Vec<&'a Param>,
    groups: HashSet<String>,
    transition: bool,
    retimer: bool,
    controls: Vec<Control>,
    slots: Vec<Slot>,
    initial: Vec<f32>,
}

impl<'a> Describing<'a> {
    /// The group a parameter sits in: none for one at the top, or one whose
    /// group is not there.
    fn parent_of(&self, q: &Param) -> String {
        let parent = q.props.get_string(kOfxParamPropParent, 0, "");
        if self.groups.contains(&parent) && parent != q.name {
            parent
        } else {
            String::new()
        }
    }

    /// The parameters in `group` (the top when empty), in the order made.
    fn emit_in(&mut self, group: &str, depth: usize) {
        let params = self.params.clone();
        for p in params {
            if self.parent_of(p) == group {
                self.describe_param(p, depth);
            }
        }
    }

    fn number(&mut self, p: &PropertySet, param: &str, component: usize, id: String, text: String, whole: bool, normalise: u8) {
        let mut c = Control { kind: ControlKind::Number, id, label: text, ..Control::default() };
        let get = |key: &str, int_fallback: i32, double_fallback: f64| -> f64 {
            if whole {
                f64::from(p.get_int(key, component, int_fallback))
            } else {
                p.get_double(key, component, double_fallback)
            }
        };
        let low = get(kOfxParamPropMin, i32::MIN, -f64::MAX);
        let high = get(kOfxParamPropMax, i32::MAX, f64::MAX);
        let show_low = get(kOfxParamPropDisplayMin, i32::MIN, -f64::MAX);
        let show_high = get(kOfxParamPropDisplayMax, i32::MAX, f64::MAX);
        c.initial = get(kOfxParamPropDefault, 0, 0.0);
        if normalise != 0 {
            // A fraction of the frame, whatever size the layer is drawn at.
            c.minimum = finite(low, -10.0).max(-10.0);
            c.maximum = finite(high, 10.0).min(10.0);
            c.step = 0.001;
        } else {
            c.minimum = bounded(low);
            c.maximum = bounded(high);
            if c.minimum > c.maximum {
                std::mem::swap(&mut c.minimum, &mut c.maximum);
            }
            let increment = if whole { 1.0 } else { p.get_double(kOfxParamPropIncrement, 0, 0.0) };
            let span = bounded(show_high) - bounded(show_low);
            c.step = if increment > 0.0 {
                increment
            } else if span > 0.0 && span < 2e6 {
                span / 100.0
            } else {
                0.1
            };
        }
        c.initial = finite(c.initial, 0.0).clamp(c.minimum.min(c.maximum), c.maximum.max(c.minimum));
        let mut s = Slot::new(if whole { How::Int } else { How::Double }, param);
        s.component = component;
        s.normalise = normalise;
        self.initial.push(c.initial as f32);
        self.controls.push(c);
        self.slots.push(s);
    }

    fn describe_param(&mut self, param: &Param, depth: usize) {
        let p = &param.props;
        if self.transition && param.name == kOfxImageEffectTransitionParamName {
            return;
        }
        if self.retimer && param.name == kOfxImageEffectRetimerParamName {
            return;
        }
        if p.get_int(kOfxParamPropSecret, 0, 0) != 0 {
            return;
        }
        let name = param.name.clone();
        let shown = label(p, &param.name);
        let kind = param.kind.as_str();
        let double_type = p.get_string(kOfxParamPropDoubleType, 0, kOfxParamDoubleTypePlain);
        let normalised_default = p.get_string(kOfxParamPropDefaultCoordinateSystem, 0, "") == kOfxParamCoordinatesNormalised;
        if kind == kOfxParamTypeDouble {
            let mut normalise = 0;
            if normalised_default && (double_type == kOfxParamDoubleTypeX || double_type == kOfxParamDoubleTypeXAbsolute) {
                normalise = 1;
            }
            if normalised_default && (double_type == kOfxParamDoubleTypeY || double_type == kOfxParamDoubleTypeYAbsolute) {
                normalise = 2;
            }
            self.number(p, &param.name, 0, name, shown, false, normalise);
        } else if kind == kOfxParamTypeInteger {
            self.number(p, &param.name, 0, name, shown, true, 0);
        } else if kind == kOfxParamTypeDouble2D
            || kind == kOfxParamTypeInteger2D
            || kind == kOfxParamTypeDouble3D
            || kind == kOfxParamTypeInteger3D
        {
            let whole = kind == kOfxParamTypeInteger2D || kind == kOfxParamTypeInteger3D;
            let point = normalised_default && (double_type == kOfxParamDoubleTypeXY || double_type == kOfxParamDoubleTypeXYAbsolute);
            let count = if kind == kOfxParamTypeDouble3D || kind == kOfxParamTypeInteger3D { 3 } else { 2 };
            const AXES: [&str; 3] = ["x", "y", "z"];
            // A position in the picture gets a handle on the preview: an
            // absolute point, or a point the plug-in gives as a fraction of
            // the frame.
            let handle = kind == kOfxParamTypeDouble2D
                && (double_type == kOfxParamDoubleTypeXYAbsolute || (point && double_type == kOfxParamDoubleTypeXY));
            for (k, axis_name) in AXES.iter().enumerate().take(count) {
                let axis = p.get_string(kOfxParamPropDimensionLabel, k, axis_name);
                let normalise = if point && k < 2 { k as u8 + 1 } else { 0 };
                self.number(
                    p,
                    &param.name,
                    k,
                    format!("{name}/{axis_name}"),
                    format!("{shown} {}", axis.to_uppercase()),
                    whole,
                    normalise,
                );
                if handle {
                    if let Some(c) = self.controls.last_mut() {
                        c.point = name.clone();
                        c.axis = k as i32;
                        c.normalised = point;
                    }
                }
            }
        } else if kind == kOfxParamTypeBoolean {
            let c = Control {
                kind: ControlKind::Toggle,
                id: name,
                label: shown,
                initial: if p.get_int(kOfxParamPropDefault, 0, 0) != 0 { 1.0 } else { 0.0 },
                ..Control::default()
            };
            self.initial.push(c.initial as f32);
            self.controls.push(c);
            self.slots.push(Slot::new(How::Bool, &param.name));
        } else if kind == kOfxParamTypeChoice || kind == kOfxParamTypeStrChoice {
            let options = p.strings(kOfxParamPropChoiceOption);
            if options.is_empty() {
                return;
            }
            let mut c = Control {
                kind: ControlKind::Choice,
                id: name,
                label: shown,
                choices: options.clone(),
                minimum: 0.0,
                maximum: (options.len() - 1) as f64,
                ..Control::default()
            };
            let mut s = Slot::new(How::Choice, &param.name);
            if kind == kOfxParamTypeStrChoice {
                s.how = How::StrChoice;
                s.enums = p.strings(kOfxParamPropChoiceEnum);
                s.enums.resize(options.len(), String::new());
                let chosen = p.get_string(kOfxParamPropDefault, 0, "");
                c.initial = s.enums.iter().position(|e| *e == chosen).map_or(0.0, |at| at as f64);
            } else {
                c.initial = f64::from(p.get_int(kOfxParamPropDefault, 0, 0).clamp(0, options.len() as i32 - 1));
            }
            self.initial.push(c.initial as f32);
            self.controls.push(c);
            self.slots.push(s);
        } else if kind == kOfxParamTypeRGB || kind == kOfxParamTypeRGBA {
            let alpha = kind == kOfxParamTypeRGBA;
            let mut c = Control { kind: ControlKind::Colour, id: name, label: shown, ..Control::default() };
            for k in 0..4 {
                c.colour[k] = if k < 3 || alpha { p.get_double(kOfxParamPropDefault, k, 1.0).clamp(0.0, 1.0) } else { 1.0 };
            }
            let mut s = Slot::new(How::Colour, &param.name);
            s.floats = 4;
            s.alpha = alpha;
            self.initial.extend(c.colour.iter().map(|&v| v as f32));
            self.controls.push(c);
            self.slots.push(s);
        } else if kind == kOfxParamTypeGroup {
            // A group: its parameters fold under it -- and nothing is shown
            // for one with nothing in it to show.
            if depth > 16 {
                return;
            }
            let begin = Control {
                kind: ControlKind::GroupBegin,
                id: name.clone(),
                label: shown,
                open: p.get_int(kOfxParamPropGroupOpen, 0, 1) != 0,
                ..Control::default()
            };
            let before = self.controls.len();
            self.controls.push(begin);
            self.emit_in(&param.name, depth + 1);
            if self.controls.len() == before + 1 {
                self.controls.pop();
            } else {
                self.controls.push(Control { kind: ControlKind::GroupEnd, id: name, ..Control::default() });
            }
        } else if kind == kOfxParamTypeString {
            let mode = p.get_string(kOfxParamPropStringMode, 0, kOfxParamStringIsSingleLine);
            let text_mode = match mode.as_str() {
                m if m == kOfxParamStringIsMultiLine => TextMode::MultiLine,
                m if m == kOfxParamStringIsFilePath => TextMode::FilePath,
                m if m == kOfxParamStringIsDirectoryPath => TextMode::FolderPath,
                m if m == kOfxParamStringIsLabel => TextMode::Label,
                _ => TextMode::SingleLine,
            };
            self.controls.push(Control {
                kind: ControlKind::Text,
                id: name,
                label: shown,
                text: p.get_string(kOfxParamPropDefault, 0, ""),
                text_mode,
                ..Control::default()
            });
        } else if kind == kOfxParamTypePushButton {
            self.controls.push(Control { kind: ControlKind::Button, id: name, label: shown, ..Control::default() });
        }
        // Custom data, pages and curves have no control here. (A page only
        // says where its parameters go on a panel of the plug-in's own
        // design; they are shown in the order made.)
    }
}

/// What each parameter shows as, and how its value goes back: in the order
/// the plug-in defined them, its secret and valueless ones left out
/// (describeControls).
fn describe_controls(context: &str, descriptor: &Effect, entry: &mut EffectEntry) -> (Vec<Slot>, Vec<f32>) {
    let transition = context == kOfxImageEffectContextTransition;
    let retimer = context == kOfxImageEffectContextRetimer;
    let params = descriptor.params.all();
    let groups: HashSet<String> = params.iter().filter(|p| p.kind == kOfxParamTypeGroup).map(|p| p.name.clone()).collect();
    let mut d = Describing { params: params.clone(), groups, transition, retimer, controls: Vec::new(), slots: Vec::new(), initial: Vec::new() };
    // A transition's progress is the host's to set, and the plug-in may hide
    // its parameter: here it is a control of its own, 0 to 1, with which way
    // the layer goes.
    if transition {
        d.controls.push(Control {
            kind: ControlKind::Number,
            id: kOfxImageEffectTransitionParamName.to_string(),
            label: "Transition".to_string(),
            minimum: 0.0,
            maximum: 1.0,
            step: 0.01,
            initial: 0.0,
            ..Control::default()
        });
        d.slots.push(Slot::new(How::Double, kOfxImageEffectTransitionParamName));
        d.initial.push(0.0);
        d.controls.push(Control {
            kind: ControlKind::Choice,
            id: "WavyFlo.TransitionDirection".to_string(),
            label: "Layer".to_string(),
            choices: vec!["Leaves (from the layer to nothing)".to_string(), "Arrives (from nothing to the layer)".to_string()],
            minimum: 0.0,
            maximum: 1.0,
            initial: 0.0,
            ..Control::default()
        });
        d.slots.push(Slot::new(How::Direction, ""));
        d.initial.push(0.0);
    }
    // A retimer's source time is the host's to set: here the layer's own
    // time, moved by an offset in frames that can be animated -- held,
    // slowed, run backwards by its keys.
    if retimer {
        d.controls.push(Control {
            kind: ControlKind::Number,
            id: "WavyFlo.TimeOffset".to_string(),
            label: "Time Offset".to_string(),
            minimum: -100000.0,
            maximum: 100000.0,
            step: 1.0,
            initial: 0.0,
            ..Control::default()
        });
        d.slots.push(Slot::new(How::Offset, kOfxImageEffectRetimerParamName));
        d.initial.push(0.0);
    }
    // The other pictures it takes, first: each is a layer to choose.
    for clip in descriptor.all_clips() {
        let n = clip.name.as_str();
        if n == kOfxImageEffectOutputClipName
            || n == kOfxImageEffectSimpleSourceClipName
            || (transition && (n == kOfxImageEffectTransitionSourceFromClipName || n == kOfxImageEffectTransitionSourceToClipName))
        {
            continue;
        }
        d.controls.push(Control {
            kind: ControlKind::Input,
            id: n.to_string(),
            label: label(&clip.props, n),
            optional: clip.props.get_int(kOfxImageClipPropOptional, 0, 0) != 0,
            mask: clip.props.get_int(kOfxImageClipPropIsMask, 0, 0) != 0,
            ..Control::default()
        });
    }
    d.emit_in("", 0);
    // What it keeps that has no control: its Custom parameters and the ones
    // it keeps secret -- where a plug-in with a window of its own puts what
    // was made there (a look suite, its look). Kept with the layer as text,
    // handed back at every render and part of the picture's identity, so a
    // look applied in that window is drawn at once and is still there when
    // the project is opened again.
    let mut shown: HashSet<String> = d.slots.iter().map(|s| s.param.clone()).collect();
    shown.extend(d.controls.iter().filter(|c| c.kind == ControlKind::Text).map(|c| c.id.clone()));
    for holder in &params {
        if !holds_value(&holder.kind) || shown.contains(&holder.name) {
            continue;
        }
        if holder.name == kOfxImageEffectTransitionParamName || holder.name == kOfxImageEffectRetimerParamName {
            continue;
        }
        if holder.props.get_int(kOfxParamPropPersistant, 0, 1) == 0 {
            continue;
        }
        entry.hidden.insert(holder.name.clone(), default_text(&holder.props, &holder.kind));
    }
    entry.controls = d.controls;
    (d.slots, d.initial)
}

/// One plug-in, described (describe): the plug-in, or why it cannot work on
/// a layer.
fn describe(bundle: &'static Bundle, ofx: *const OfxPlugin, entry: &mut EffectEntry, turned_away: &mut Vec<&'static Plugin>) -> Result<&'static Plugin, String> {
    // SAFETY: checked by the caller to be a plug-in's struct.
    let ofx_ref = unsafe { &*ofx };
    let id = unsafe { text_of(ofx_ref.pluginIdentifier) }.unwrap_or_default();
    let plugin: &'static Plugin = Box::leak(Box::new(Plugin::new(ofx)));
    if let Some(set_host) = ofx_ref.setHost {
        // SAFETY: the plug-in's own function, given this host.
        unsafe { set_host(crate::suites::host()) };
    }
    let status = call(plugin, kOfxActionLoad, std::ptr::null(), None, None);
    if status != kOfxStatOK && status != kOfxStatReplyDefault {
        // Nothing of this host's holds it yet.
        // SAFETY: made just above and handed to nobody.
        unsafe { drop(Box::from_raw(plugin as *const Plugin as *mut Plugin)) };
        return Err(format!("refused to load ({status})"));
    }
    // Loaded: from here on, one that is turned away is still unloaded when
    // everything is (unload_all).
    let mut reject = |why: String| {
        turned_away.push(plugin);
        Err(why)
    };
    let made = Box::new(Effect::new(plugin, Depth::Byte));
    define_effect_properties(&made.props, &bundle.path);
    know(&made);
    let descriptor: &Effect = plugin.descriptor.get_or_init(|| made);
    let status = call(plugin, kOfxActionDescribe, descriptor.handle(), None, None);
    if status != kOfxStatOK && status != kOfxStatReplyDefault {
        return reject(format!("could not describe itself ({status})"));
    }
    let described = &descriptor.props;
    let contexts = described.strings(kOfxImageEffectPropSupportedContexts);
    // The contexts it has, best first for an effect on a layer; each
    // described in turn until one fits: a general effect may want two
    // pictures (a transition that is also a general effect), and then is
    // better as the transition.
    let mut why = String::new();
    let mut chosen: Option<(&str, Box<Effect>, bool)> = None;
    for wanted in [
        kOfxImageEffectContextFilter,
        kOfxImageEffectContextGeneral,
        kOfxImageEffectContextTransition,
        kOfxImageEffectContextGenerator,
        kOfxImageEffectContextRetimer,
    ] {
        if !contexts.iter().any(|c| c == wanted) {
            continue;
        }
        let tried = Box::new(Effect::new(plugin, Depth::Byte));
        tried.props.assign(described);
        tried.props.set_string(kOfxImageEffectPropContext, &[wanted]);
        know(&tried);
        let in_args = PropertySet::new();
        in_args.set_string(kOfxImageEffectPropContext, &[wanted]);
        let status = call(plugin, kOfxImageEffectActionDescribeInContext, tried.handle(), Some(&in_args), None);
        let transition = wanted == kOfxImageEffectContextTransition;
        let generator = wanted == kOfxImageEffectContextGenerator;
        // The clips it reads the layer from, and the one other side of a
        // transition.
        let given: &[&str] = if transition {
            &[kOfxImageEffectTransitionSourceFromClipName, kOfxImageEffectTransitionSourceToClipName]
        } else if generator {
            &[]
        } else {
            &[kOfxImageEffectSimpleSourceClipName]
        };
        let first = given.first().and_then(|n| tried.clip(n));
        let mut problem = String::new();
        if plugin.broken.load(Ordering::Acquire) {
            problem = "crashed while describing itself".into();
        } else if status != kOfxStatOK && status != kOfxStatReplyDefault {
            problem = format!("could not describe itself as an effect ({status})");
        } else if tried.clip(kOfxImageEffectOutputClipName).is_none() {
            problem = "has no picture to draw into".into();
        } else if given.iter().any(|n| tried.clip(n).is_none()) {
            // Any other picture it takes is an input, chosen from the other
            // layers (ControlKind::Input) -- needed or not.
            problem = "has no picture to work on".into();
        }
        if problem.is_empty() {
            if let Some(first) = first {
                let components = first.props.strings(kOfxImageEffectPropSupportedComponents);
                if !components.is_empty() && !components.iter().any(|c| c == kOfxImageComponentRGBA) {
                    problem = "does not work on colour pictures".into();
                }
            }
        }
        if !problem.is_empty() {
            if why.is_empty() {
                why = problem;
            }
            lock(&plugin.tried_contexts).push(tried);
            if plugin.broken.load(Ordering::Acquire) {
                break;
            }
            continue;
        }
        let layer_reads_others = first.is_some_and(|c| c.props.get_int(kOfxImageEffectPropTemporalClipAccess, 0, 0) != 0);
        entry.kind = if transition {
            EffectKind::Transition
        } else if generator {
            EffectKind::Generator
        } else if wanted == kOfxImageEffectContextRetimer {
            EffectKind::Retimer
        } else {
            EffectKind::Filter
        };
        chosen = Some((wanted, tried, layer_reads_others));
        break;
    }
    let Some((context, context_descriptor, layer_reads_others)) = chosen else {
        return reject(if why.is_empty() { "is not an effect on a layer (a paint effect or the like)".into() } else { why });
    };
    let named = described.strings(kOfxImageEffectPropSupportedPixelDepths);
    let mut depths: Vec<Depth> =
        [Depth::Float, Depth::Short, Depth::Byte].into_iter().filter(|d| named.iter().any(|n| n == d.ofx())).collect();
    if depths.is_empty() {
        depths.push(Depth::Byte);
    }
    let thread_safety = described.get_string(kOfxImageEffectPluginRenderThreadSafety, 0, kOfxImageEffectRenderInstanceSafe);
    // Whether it draws on the card ("true"), only there ("needed"), and
    // whether it can draw on the processor at all.
    let on_card = context_descriptor.props.get_string(kOfxImageEffectPropOpenGLRenderSupported, 0, "false");
    let card = match on_card.as_str() {
        "needed" => 2,
        "true" => 1,
        _ => 0,
    };
    let processor = context_descriptor.props.get_string(kOfxImageEffectPropCPURenderSupported, 0, "true") != "false";
    entry.card = card;
    entry.name = label(described, &id);
    entry.other_frames = described.get_int(kOfxImageEffectPropTemporalClipAccess, 0, 0) != 0 || layer_reads_others;
    entry.group = described.get_string(kOfxImageEffectPluginPropGrouping, 0, "");
    entry.identifier = id;
    entry.binary = bundle.path.clone();
    let (slots, initial) = describe_controls(context, &context_descriptor, entry);
    let _ = plugin.described.set(Described {
        context_descriptor,
        context: context.to_string(),
        depth: depths[0],
        depths,
        thread_safety,
        card,
        processor,
        multi_resolution: described.get_int(kOfxImageEffectPropSupportsMultiResolution, 0, 1) != 0,
        slots,
        initial,
        label: entry.name.clone(),
    });
    Ok(plugin)
}

// --- Loading -------------------------------------------------------------------------------

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Every plug-in in one bundle's binary, described (loadBundle).
fn load_bundle(binary: &Path, found: &mut Vec<EffectEntry>, problems: &mut Vec<String>, registry: &mut Registry) {
    let path = binary.to_string_lossy().into_owned();
    // What was remembered about it, if it is still the same file.
    let stamp = bundle_stamp(binary);
    let mut remembered = Map::new();
    if registry.refusals.file.is_some() {
        if let Some(entry) = registry.refusals.bundles.get(&stamp).and_then(Value::as_object).cloned() {
            let checked = entry.get("checked").and_then(Value::as_f64).unwrap_or(0.0);
            let age = now_ms() - checked;
            if !entry.is_empty() && age >= 0.0 && age < REFUSALS_DAYS * 24.0 * 3600.0 * 1000.0 {
                remembered = entry.get("plugins").and_then(Value::as_object).cloned().unwrap_or_default();
            } else if !entry.is_empty() {
                registry.refusals.bundles.remove(&stamp);
                registry.refusals.changed = true;
            }
        }
    }
    let remembered_whole = registry
        .refusals
        .bundles
        .get(&stamp)
        .and_then(|e| e.get("whole"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !remembered_whole.is_empty() && !remembered.is_empty() {
        problems.push(format!("{path}: {remembered_whole} (remembered)"));
        return;
    }
    // This time's refusals that last.
    let mut turned = Map::new();
    let mut any_taken = false;
    let mut any_asked_again = false;
    let mut note = |id: &str, problem: &str, problems: &mut Vec<String>, turned: &mut Map<String, Value>| {
        problems.push(format!("{id} ({path}): {problem}"));
        if lasting(problem) {
            turned.insert(id.to_string(), Value::from(problem));
        } else {
            any_asked_again = true;
        }
    };
    // The bundle's own folder first, for the libraries it brings with it.
    let name = wide(binary);
    // SAFETY: a NUL-terminated path.
    let module = match unsafe { LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH) } {
        Ok(m) => m,
        Err(_) => {
            problems.push(format!("{path}: could not be loaded"));
            return;
        }
    };
    let bundle: &'static Bundle = Box::leak(Box::new(Bundle { path: path.clone(), module: Mutex::new(module.0 as usize) }));
    registry.bundles.push(bundle);
    // SAFETY: the library's exports, as the standard names them.
    let (count, get, set_host) = unsafe {
        (
            GetProcAddress(module, s!("OfxGetNumberOfPlugins")).map(|f| std::mem::transmute::<_, GetNumberOfPlugins>(f)),
            GetProcAddress(module, s!("OfxGetPlugin")).map(|f| std::mem::transmute::<_, GetPlugin>(f)),
            GetProcAddress(module, s!("OfxSetHost")).map(|f| std::mem::transmute::<_, SetHostAll>(f)),
        )
    };
    let (Some(count), Some(get)) = (count, get) else {
        problems.push(format!("{path}: not an OpenFX plug-in"));
        turned.insert("*".into(), Value::from("not an OpenFX plug-in"));
        remember(&mut registry.refusals, &stamp, &turned, "not an OpenFX plug-in");
        return;
    };
    if let Some(set_host) = set_host {
        // SAFETY: the library's own function, given this host.
        let status = unsafe { set_host(crate::suites::host()) };
        if status != kOfxStatOK && status != kOfxStatReplyDefault {
            problems.push(format!("{path}: refused the host ({status})"));
            return;
        }
    }
    // SAFETY: the library's own function.
    let n = unsafe { count() };
    for nth in 0..n {
        // SAFETY: the library's own function.
        let ofx = unsafe { get(nth) };
        let Some(ofx_ref) = (unsafe { ofx.as_ref() }) else { continue };
        let id = unsafe { text_of(ofx_ref.pluginIdentifier) }.unwrap_or_else(|| "?".into());
        if let Some(why) = remembered.get(&id) {
            // Turned away before, for something that has not changed.
            problems.push(format!("{id} ({path}): {} (remembered)", why.as_str().unwrap_or("")));
            turned.insert(id.clone(), why.clone());
            continue;
        }
        let api = unsafe { text_of(ofx_ref.pluginApi) };
        if api.as_deref() != Some(kOfxImageEffectPluginApi)
            || ofx_ref.apiVersion != 1
            || ofx_ref.setHost.is_none()
            || ofx_ref.mainEntry.is_none()
        {
            note(&id, "not an image effect", problems, &mut turned);
            continue;
        }
        let mut entry = EffectEntry::default();
        match describe(bundle, ofx, &mut entry, &mut registry.turned_away) {
            Err(problem) => note(&id, &problem, problems, &mut turned),
            Ok(plugin) => {
                entry.plugin = Some(Arc::new(PluginHandle::local(plugin, format!("{}|{}", entry.identifier, entry.binary))));
                registry.loaded.push(plugin);
                found.push(entry);
                any_taken = true;
            }
        }
    }
    // Nothing in it this host can use, for reasons that last: next time the
    // library is not even loaded.
    let whole = if !any_taken && !any_asked_again && n > 0 { "nothing in it works here" } else { "" };
    remember(&mut registry.refusals, &stamp, &turned, whole);
}

/// The bundles under `folder`, at any depth, in the order a directory
/// listing gives them.
fn bundles_in(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 32 {
        return;
    }
    let Ok(read) = std::fs::read_dir(folder) else { return };
    let mut entries: Vec<(String, PathBuf)> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
        .collect();
    entries.sort();
    for (name, path) in entries {
        if name.ends_with(".ofx.bundle") {
            out.push(path.clone());
        }
        bundles_in(&path, depth + 1, out);
    }
}

/// The 64-bit Windows binary of a bundle: the one named as the bundle is,
/// or else the first .ofx there.
fn binary_of(bundle: &Path) -> Option<PathBuf> {
    let folder = bundle.join("Contents").join("Win64");
    if let Some(stem) = bundle.file_stem() {
        let named = folder.join(stem);
        if named.is_file() {
            return Some(named);
        }
    }
    let mut inside: Vec<PathBuf> = std::fs::read_dir(&folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ofx")))
        .collect();
    inside.sort();
    inside.into_iter().next()
}

/// Every image effect plug-in in the bundles under `folders` (loadEffects).
/// A folder asked for again is not loaded twice. A plug-in found twice among
/// folders read for the first time together is loaded from the first place
/// only: `taken` carries the bundles (by name) taken so far from one call
/// into the next, for the plug-in host, which loads the folders it is asked
/// for one at a time. `skipped` are binaries not to be loaded at all (they
/// stopped the plug-in host), and `hook` hears each binary as it is about to
/// be loaded.
pub(crate) fn load_effects(
    folders: &[PathBuf],
    problems: &mut Vec<String>,
    taken: Option<&mut HashSet<String>>,
    skipped: &[String],
    hook: Option<&dyn Fn(&str)>,
) -> Vec<EffectEntry> {
    let mut guard = lock(&REGISTRY);
    let registry = &mut *guard;
    let mut taken_here = HashSet::new();
    let taken = taken.unwrap_or(&mut taken_here);
    let mut all = Vec::new();
    for folder in folders {
        let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.clone());
        let key = absolute.to_string_lossy().to_lowercase();
        if !registry.folders.contains_key(&key) {
            let mut found = Vec::new();
            let mut bundles = Vec::new();
            bundles_in(&absolute, 0, &mut bundles);
            for bundle in bundles {
                let Some(binary) = binary_of(&bundle) else {
                    problems.push(format!("{}: has nothing for 64-bit Windows", bundle.display()));
                    continue;
                };
                let whole = std::path::absolute(&binary).unwrap_or_else(|_| binary.clone()).to_string_lossy().into_owned();
                let bundle_name = bundle.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                if taken.contains(&bundle_name) {
                    problems.push(format!("{}: a copy of a plug-in found before it, left out", bundle.display()));
                    continue;
                }
                taken.insert(bundle_name);
                if skipped.iter().any(|s| s.to_lowercase() == whole.to_lowercase()) {
                    problems.push(format!("{}: stopped the plug-in host while loading, left out", binary.display()));
                    continue;
                }
                if let Some(hook) = hook {
                    hook(&whole);
                }
                load_bundle(&binary, &mut found, problems, registry);
            }
            registry.folders.insert(key.clone(), found);
        }
        if let Some(entries) = registry.folders.get(&key) {
            all.extend(entries.iter().cloned());
        }
    }
    save_refusals(&mut registry.refusals);
    all
}

/// Every loaded plug-in told to let go -- its instances destroyed, then the
/// Unload action -- and then the libraries themselves (unloadAll).
pub(crate) fn unload_all() {
    let registry = lock(&REGISTRY);
    for plugin in &registry.loaded {
        // Nothing is drawn with it from here on.
        if plugin.unloaded.swap(true, Ordering::AcqRel) || plugin.broken.load(Ordering::Acquire) {
            continue;
        }
        let instances = lock(&plugin.instances);
        for e in instances.values() {
            let _drawing = lock(&e.render);
            if !e.usable.load(Ordering::Acquire) {
                continue;
            }
            call(plugin, kOfxActionDestroyInstance, e.handle(), None, None);
            e.usable.store(false, Ordering::Release);
        }
        drop(instances);
        call(plugin, kOfxActionUnload, std::ptr::null(), None, None);
    }
    for plugin in &registry.turned_away {
        if !plugin.unloaded.swap(true, Ordering::AcqRel) && !plugin.broken.load(Ordering::Acquire) {
            call(plugin, kOfxActionUnload, std::ptr::null(), None, None);
        }
    }
    // Then the libraries themselves, newest first.
    for bundle in registry.bundles.iter().rev() {
        let mut module = lock(&bundle.module);
        if *module != 0 {
            // SAFETY: a library this host loaded, not called again.
            let _ = unsafe { FreeLibrary(HMODULE(*module as *mut c_void)) };
            *module = 0;
        }
    }
}

/// The copies of effects layers keep, let go of unless `keep` says
/// otherwise: each destroyed once any render still using it is done
/// (dropInstances).
pub(crate) fn drop_instances(keep: &dyn Fn(&str) -> bool) {
    // The names first, and `keep` asked with nothing held, in case it asks
    // something of this host itself.
    let plugins: Vec<&'static Plugin> = lock(&REGISTRY).loaded.clone();
    let mut going: Vec<(&'static Plugin, Arc<Effect>)> = Vec::new();
    for plugin in plugins {
        let names: Vec<String> = lock(&plugin.instances).keys().cloned().collect();
        let names: Vec<String> = names.into_iter().filter(|n| !keep(n)).collect();
        let mut instances = lock(&plugin.instances);
        for name in names {
            if let Some(e) = instances.remove(&name) {
                going.push((plugin, e));
            }
        }
    }
    // Told outside the registry, each after any render still using it.
    for (plugin, e) in going {
        let _drawing = lock(&e.render);
        if !e.usable.swap(false, Ordering::AcqRel) {
            continue;
        }
        if !plugin.gone() {
            call(plugin, kOfxActionDestroyInstance, e.handle(), None, None);
        }
    }
}

pub(crate) fn instance_count() -> usize {
    let registry = lock(&REGISTRY);
    registry.loaded.iter().map(|p| lock(&p.instances).len()).sum()
}

// --- Instances ---------------------------------------------------------------------------

/// The depth of the frame last drawn (0 none yet): what a new instance asked
/// for before its first frame (its region, a button) goes by, so it is not
/// made again at that frame's depth.
static LAST_DEPTH: AtomicU8 = AtomicU8::new(0);

/// The pixel depth an instance works at for frames at `depth`: the frame's
/// own where the plug-in takes it -- an 8-bit frame turned into float and
/// back was four times the memory to go through, for the same 8-bit picture
/// at the end -- else the nearest finer one it takes, else the best it takes
/// (depthFor).
fn depth_for(plugin: &Plugin, depth: Depth) -> Depth {
    let Some(d) = plugin.described() else { return Depth::Byte };
    let order = match depth {
        Depth::Float => [Depth::Float, Depth::Short, Depth::Byte],
        Depth::Short => [Depth::Short, Depth::Float, Depth::Byte],
        Depth::Byte => [Depth::Byte, Depth::Short, Depth::Float],
    };
    order.into_iter().find(|w| d.depths.contains(w)).unwrap_or(d.depth)
}

/// The copy of the effect one layer keeps: made the first time it is drawn,
/// with the plug-in told the shape of the pictures it will be given -- at
/// `depth`, or with none given at the depth it has (a new one at the last
/// frame's). One kept at another depth is let go of and made again
/// (instanceFor).
fn instance_for(plugin: &'static Plugin, key: &str, fps: f64, depth: Option<Depth>) -> Option<Arc<Effect>> {
    let mut other = None;
    if let Some(depth) = depth {
        let mut instances = lock(&plugin.instances);
        if instances.get(key).is_some_and(|found| found.depth != depth && found.usable.load(Ordering::Acquire)) {
            other = instances.remove(key);
        }
    }
    if let Some(other) = other {
        // As drop_instances lets one go: after any render still using it.
        let _drawing = lock(&other.render);
        other.usable.store(false, Ordering::Release);
        if !plugin.gone() {
            call(plugin, kOfxActionDestroyInstance, other.handle(), None, None);
        }
    }
    let at = match depth {
        Some(d) => d,
        None => match Depth::from_code(LAST_DEPTH.load(Ordering::Relaxed)) {
            Some(last) => depth_for(plugin, last),
            None => plugin.described()?.depth,
        },
    };
    make_instance(plugin, key, fps, at)
}

fn make_instance(plugin: &'static Plugin, key: &str, fps: f64, depth: Depth) -> Option<Arc<Effect>> {
    let d = plugin.described()?;
    let mut instances = lock(&plugin.instances);
    if let Some(held) = instances.get(key) {
        return held.usable.load(Ordering::Acquire).then(|| held.clone());
    }
    let e = Arc::new(Effect::new(plugin, depth));
    instances.insert(key.to_string(), e.clone());
    let owner: *const Effect = Arc::as_ptr(&e);
    let from = &d.context_descriptor;
    let p = &e.props;
    p.assign(&from.props);
    p.set_string(kOfxPropType, &[kOfxTypeImageEffectInstance]);
    p.set_string(kOfxImageEffectPropContext, &[&d.context]);
    p.set_pointer(kOfxPropInstanceData, std::ptr::null());
    p.set_double(kOfxImageEffectPropProjectSize, &[1920.0, 1080.0]);
    p.set_double(kOfxImageEffectPropProjectOffset, &[0.0, 0.0]);
    p.set_double(kOfxImageEffectPropProjectExtent, &[1920.0, 1080.0]);
    p.set_double(kOfxImageEffectPropProjectPixelAspectRatio, &[1.0]);
    p.set_double(kOfxImageEffectInstancePropEffectDuration, &[100000.0]);
    p.set_int(kOfxImageEffectInstancePropSequentialRender, &[0]);
    p.set_double(kOfxImageEffectPropFrameRate, &[fps]);
    p.set_int(kOfxPropIsInteractive, &[0]);
    p.set_pointer(kOfxImageEffectPropPluginHandle, plugin.ofx as *const c_void);
    e.params.props.assign(&from.params.props);
    for described in from.params.all() {
        let param = Box::new(Param::new(&described.kind, &described.name, owner));
        param.props.assign(&described.props);
        param.load_default();
        *lock(&param.curves) = lock(&described.curves).clone();
        lock(&e.params.params).push(param);
    }
    let transition = d.context == kOfxImageEffectContextTransition;
    for described in from.all_clips() {
        let clip = Box::new(Clip { name: described.name.clone(), props: described.props.copy(), owner });
        let n = clip.name.as_str();
        let connected = n == kOfxImageEffectOutputClipName
            || if transition {
                n == kOfxImageEffectTransitionSourceFromClipName || n == kOfxImageEffectTransitionSourceToClipName
            } else {
                n == kOfxImageEffectSimpleSourceClipName && d.context != kOfxImageEffectContextGenerator
            };
        let c = &clip.props;
        c.set_int(kOfxImageClipPropConnected, &[i32::from(connected)]);
        c.set_string(kOfxImageEffectPropComponents, &[kOfxImageComponentRGBA]);
        c.set_string(kOfxImageEffectPropPixelDepth, &[depth.ofx()]);
        c.set_string(kOfxImageClipPropUnmappedComponents, &[kOfxImageComponentRGBA]);
        c.set_string(kOfxImageClipPropUnmappedPixelDepth, &[depth.ofx()]);
        c.set_string(kOfxImageEffectPropPreMultiplication, &[kOfxImagePreMultiplied]);
        c.set_double(kOfxImagePropPixelAspectRatio, &[1.0]);
        c.set_double(kOfxImageEffectPropFrameRate, &[fps]);
        c.set_double(kOfxImageEffectPropFrameRange, &[0.0, 100000.0]);
        c.set_double(kOfxImageEffectPropUnmappedFrameRate, &[fps]);
        c.set_double(kOfxImageEffectPropUnmappedFrameRange, &[0.0, 100000.0]);
        c.set_string(kOfxImageClipPropFieldOrder, &[kOfxImageFieldNone]);
        c.set_int(kOfxImageClipPropContinuousSamples, &[0]);
        lock(&e.clips).push(clip);
    }
    know(&e);
    let created = call(plugin, kOfxActionCreateInstance, e.handle(), None, None);
    if created != kOfxStatOK && created != kOfxStatReplyDefault {
        return None;
    }
    // What it wants its output to be. Only whether it comes back
    // premultiplied matters here: every picture goes in and out as RGBA at
    // the plug-in's depth.
    let out = PropertySet::new();
    for clip in e.all_clips() {
        out.set_string(&format!("OfxImageClipPropComponents_{}", clip.name), &[kOfxImageComponentRGBA]);
        out.set_string(&format!("OfxImageClipPropDepth_{}", clip.name), &[depth.ofx()]);
        out.set_double(&format!("OfxImageClipPropPAR_{}", clip.name), &[1.0]);
    }
    out.set_double(kOfxImageEffectPropFrameRate, &[fps]);
    out.set_string(kOfxImageClipPropFieldOrder, &[kOfxImageFieldNone]);
    out.set_string(kOfxImageEffectPropPreMultiplication, &[kOfxImagePreMultiplied]);
    out.set_int(kOfxImageClipPropContinuousSamples, &[0]);
    out.set_int(kOfxImageEffectFrameVarying, &[0]);
    call(plugin, kOfxImageEffectActionGetClipPreferences, e.handle(), None, Some(&out));
    e.output_premultiplied.store(
        out.get_string(kOfxImageEffectPropPreMultiplication, 0, kOfxImagePreMultiplied) != kOfxImageUnPreMultiplied,
        Ordering::Release,
    );
    if out.get_int(kOfxImageEffectFrameVarying, 0, 0) != 0 {
        plugin.varies.store(1, Ordering::Release);
    } else if plugin.varies.load(Ordering::Acquire) < 0 {
        plugin.varies.store(0, Ordering::Release);
    }
    *lock(&e.applied) = d.initial.clone();
    let usable = !plugin.broken.load(Ordering::Acquire);
    e.usable.store(usable, Ordering::Release);
    usable.then(|| e.clone())
}

// --- What plug-ins say --------------------------------------------------------------------

static NOTICES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What plug-ins said in passing, added to: a plug-in that says something
/// every frame is heard, not hoarded.
pub(crate) fn add_notices(said: Vec<String>) {
    let mut held = lock(&NOTICES);
    held.extend(said);
    let excess = held.len().saturating_sub(64);
    held.drain(..excess);
}

pub(crate) fn take_notices() -> Vec<String> {
    std::mem::take(&mut *lock(&NOTICES))
}

/// An effect's notices, taken from it and added to the rest under its name
/// (takeNoticesOf).
fn take_notices_of(e: &Effect) {
    let said = std::mem::take(&mut lock(&e.said).notices);
    if said.is_empty() {
        return;
    }
    let name = e.plugin().and_then(Plugin::described).map(|d| d.label.clone()).unwrap_or_default();
    add_notices(said.into_iter().map(|line| format!("{name}: {line}")).collect());
}

pub(crate) fn effect_message(entry: &EffectEntry, key: &str) -> String {
    let Some(plugin) = local_of(entry) else { return String::new() };
    let held = lock(&plugin.instances).get(key).cloned();
    held.map(|e| lock(&e.said).persistent.clone()).unwrap_or_default()
}

pub(crate) fn varies_with_time(entry: &EffectEntry) -> bool {
    local_of(entry).is_some_and(|p| p.varies.load(Ordering::Acquire) != 0)
}

/// Switched off after it crashed, or never loaded here.
pub(crate) fn is_broken(entry: &EffectEntry) -> bool {
    local_of(entry).is_none_or(|p| p.broken.load(Ordering::Acquire))
}

// --- Controls in and out ------------------------------------------------------------------

/// The controls into an instance's parameters, and the plug-in told which of
/// them changed since it last drew. True when a transition is to bring the
/// layer in rather than take it away (applyControls).
#[allow(clippy::too_many_arguments)]
fn apply_controls(
    plugin: &Plugin,
    e: &Effect,
    values: &[f32],
    canonical_w: f64,
    canonical_h: f64,
    time: f64,
    scale: f64,
    texts: Option<&BTreeMap<String, String>>,
) -> bool {
    let Some(d) = plugin.described() else { return false };
    let mut changed: Vec<String> = Vec::new();
    let mut arriving = false;
    let mut at = 0usize;
    let mut applied = lock(&e.applied).clone();
    applied.resize(d.initial.len(), 0.0);
    for s in &d.slots {
        if at + s.floats > values.len() || at + s.floats > applied.len() {
            break;
        }
        let v = &values[at..at + s.floats];
        let differs = applied[at..at + s.floats].iter().zip(v).any(|(a, b)| a != b);
        applied[at..at + s.floats].copy_from_slice(v);
        at += s.floats;
        if s.how == How::Direction {
            arriving = v[0] >= 0.5;
            continue;
        }
        let Some(p) = e.params.find(&s.param) else { continue };
        set_slot(s, p, v, canonical_w, canonical_h, time);
        if differs && changed.last() != Some(&s.param) {
            changed.push(s.param.clone());
        }
    }
    *lock(&e.applied) = applied;
    // The text controls, and what the plug-in keeps that has no control
    // (EffectEntry::hidden), each as text.
    if let Some(texts) = texts {
        for (name, value) in texts {
            let Some(p) = e.params.find(name) else { continue };
            if holds_value(&p.kind) && set_value_text(p, value) {
                changed.push(p.name.clone());
            }
        }
    }
    if !changed.is_empty() {
        let begin = PropertySet::new();
        begin.set_string(kOfxPropChangeReason, &[kOfxChangeUserEdited]);
        call(plugin, kOfxActionBeginInstanceChanged, e.handle(), Some(&begin), None);
        for name in &changed {
            let in_args = PropertySet::new();
            in_args.set_string(kOfxPropType, &[kOfxTypeParameter]);
            in_args.set_string(kOfxPropName, &[name]);
            in_args.set_string(kOfxPropChangeReason, &[kOfxChangeUserEdited]);
            in_args.set_double(kOfxPropTime, &[time]);
            in_args.set_double(kOfxImageEffectPropRenderScale, &[scale, scale]);
            call(plugin, kOfxActionInstanceChanged, e.handle(), Some(&in_args), None);
        }
        call(plugin, kOfxActionEndInstanceChanged, e.handle(), Some(&begin), None);
    }
    arriving
}

/// The parameters back into the controls: what a plug-in set them to itself
/// (readControls).
fn read_controls(
    plugin: &Plugin,
    e: &Effect,
    canonical_w: f64,
    canonical_h: f64,
    time: f64,
    values: &mut [f32],
    texts: &mut BTreeMap<String, String>,
) {
    let Some(d) = plugin.described() else { return };
    let mut at = 0usize;
    for s in &d.slots {
        if at + s.floats > values.len() {
            break;
        }
        let v = &mut values[at..at + s.floats];
        at += s.floats;
        let Some(p) = e.params.find(&s.param) else { continue };
        let value = lock(&p.value);
        match s.how {
            How::Double => {
                let x = value.d[s.component];
                v[0] = match s.normalise {
                    1 => x / canonical_w.max(1e-9),
                    2 => x / canonical_h.max(1e-9),
                    _ => x,
                } as f32;
            }
            How::Int => v[0] = value.i[s.component] as f32,
            How::Bool => v[0] = if value.i[0] != 0 { 1.0 } else { 0.0 },
            How::Choice => v[0] = value.i[0] as f32,
            How::StrChoice => {
                let chosen = value.s.to_string_lossy();
                if let Some(found) = s.enums.iter().position(|e| *e == chosen) {
                    v[0] = found as f32;
                }
            }
            How::Colour => {
                for k in 0..if s.alpha { 4 } else { 3 } {
                    v[k] = value.d[k] as f32;
                }
            }
            How::Direction => {}
            How::Offset => v[0] = (value.d[0] - time) as f32,
        }
    }
    for (name, text) in texts.iter_mut() {
        if let Some(p) = e.params.find(name) {
            if holds_value(&p.kind) {
                *text = value_text(p);
            }
        }
    }
}

/// Undoes a binding as the call it was made for ends, however it ends: the
/// effect no longer bound, its notices taken, the pictures it did not give
/// back let go of, and its progress listener gone.
struct Unbind<'a> {
    e: &'a Effect,
    b: *const Binding,
}

impl Drop for Unbind<'_> {
    fn drop(&mut self) {
        self.e.binding.store(std::ptr::null_mut(), Ordering::Release);
        lock(&self.e.progress).hear = None;
        take_notices_of(self.e);
        release_images_of(self.b);
    }
}

fn bind<'a>(e: &'a Effect, b: &Binding) -> Unbind<'a> {
    e.binding.store(b as *const Binding as *mut Binding, Ordering::Release);
    Unbind { e, b }
}

/// The plug-in's own name for its context's layer clip, and whether that
/// is one side of a transition.
fn layer_clip(context: &str, arriving: bool) -> String {
    if context == kOfxImageEffectContextTransition {
        if arriving { kOfxImageEffectTransitionSourceToClipName } else { kOfxImageEffectTransitionSourceFromClipName }.to_string()
    } else if context != kOfxImageEffectContextGenerator {
        kOfxImageEffectSimpleSourceClipName.to_string()
    } else {
        String::new()
    }
}

// --- Region, button, render ---------------------------------------------------------------

/// How far the effect draws beyond a layer's picture `content` big
/// (regionReach).
pub(crate) fn region_reach(entry: &EffectEntry, key: &str, content: (f64, f64), time: f64, fps: f64, values: &[f32]) -> f64 {
    let Some(plugin) = local_of(entry) else { return 0.0 };
    let Some(d) = plugin.described() else { return 0.0 };
    if plugin.gone() || d.context == kOfxImageEffectContextGenerator {
        return 0.0;
    }
    let (w, h) = content;
    if !(w > 0.0) || !(h > 0.0) {
        return 0.0;
    }
    let Some(held) = instance_for(plugin, key, if fps > 0.0 { fps } else { 30.0 }, None) else { return 0.0 };
    let e: &Effect = &held;
    let _unsafe = (d.thread_safety == kOfxImageEffectRenderUnsafe).then(|| lock(&plugin.unsafe_lock));
    let _drawing = lock(&e.render);
    if !e.usable.load(Ordering::Acquire) {
        return 0.0;
    }
    e.props.set_double(kOfxImageEffectPropProjectSize, &[w, h]);
    e.props.set_double(kOfxImageEffectPropProjectExtent, &[w, h]);
    e.props.set_double(kOfxImageEffectPropFrameRate, &[fps]);
    let arriving = apply_controls(plugin, e, values, w, h, time, 1.0, None);
    // Bound with no pictures: the plug-in may ask its clips' regions, not
    // for their images.
    let b = Binding {
        width: w.ceil() as i32,
        content_w: w.ceil() as i32,
        height: h.ceil() as i32,
        content_h: h.ceil() as i32,
        depth: e.depth,
        time,
        canonical_w: w,
        canonical_h: h,
        layer_clip: layer_clip(&d.context, arriving),
        ..Binding::default()
    };
    let in_args = PropertySet::new();
    let out_args = PropertySet::new();
    in_args.set_double(kOfxPropTime, &[time]);
    in_args.set_double(kOfxImageEffectPropRenderScale, &[1.0, 1.0]);
    out_args.set_double(kOfxImageEffectPropRegionOfDefinition, &[0.0, 0.0, w, h]);
    let status = {
        let _bound = bind(e, &b);
        call(plugin, kOfxImageEffectActionGetRegionOfDefinition, e.handle(), Some(&in_args), Some(&out_args))
    };
    if status != kOfxStatOK {
        return 0.0;
    }
    let rod = |k: usize, fallback: f64| out_args.get_double(kOfxImageEffectPropRegionOfDefinition, k, fallback);
    let sides = [-rod(0, 0.0), -rod(1, 0.0), rod(2, w) - w, rod(3, h) - h];
    let mut reach: f64 = 0.0;
    for side in sides {
        // Infinite, by the standard's flags or otherwise.
        if !side.is_finite() || side >= 1e9 {
            return f64::INFINITY;
        }
        reach = reach.max(side);
    }
    reach
}

/// One of the effect's buttons pressed (pressButton).
#[allow(clippy::too_many_arguments)]
pub(crate) fn press_button(
    entry: &EffectEntry,
    key: &str,
    button: &str,
    time: f64,
    fps: f64,
    values: &mut Vec<f32>,
    texts: &mut BTreeMap<String, String>,
    picture: Option<&Picture>,
    progress: Option<&(dyn Fn(&str, f64) -> bool + Sync)>,
) -> Result<(), String> {
    let fail = |why: &str| Err(format!("{}: {why}", entry.name));
    let Some(plugin) = local_of(entry) else { return fail("not loaded") };
    if plugin.broken.load(Ordering::Acquire) {
        return fail("switched off after it crashed");
    }
    if plugin.unloaded.load(Ordering::Acquire) {
        return fail("unloaded");
    }
    let Some(d) = plugin.described() else { return fail("not loaded") };
    let Some(held) = instance_for(plugin, key, if fps > 0.0 { fps } else { 30.0 }, None) else { return fail("could not be started") };
    let e: &Effect = &held;
    let _unsafe = (d.thread_safety == kOfxImageEffectRenderUnsafe).then(|| lock(&plugin.unsafe_lock));
    let _drawing = lock(&e.render);
    if !e.usable.load(Ordering::Acquire) {
        return fail("was closed");
    }
    let Some(pressed) = e.params.find(button).filter(|p| p.kind == kOfxParamTypePushButton) else {
        return fail(&format!("has no button {button}"));
    };
    let picture = picture.filter(|p| !p.is_empty() && p.fits());
    // The frame as the plug-in knows it: the picture's size when there is
    // one, the last it drew at when not.
    let (canonical_w, canonical_h) = match picture {
        Some(p) => (p.width as f64, p.height as f64),
        None => (
            e.props.get_double(kOfxImageEffectPropProjectSize, 0, 1920.0),
            e.props.get_double(kOfxImageEffectPropProjectSize, 1, 1080.0),
        ),
    };
    e.props.set_double(kOfxImageEffectPropProjectSize, &[canonical_w, canonical_h]);
    e.props.set_double(kOfxImageEffectPropProjectExtent, &[canonical_w, canonical_h]);
    let arriving = apply_controls(plugin, e, values, canonical_w, canonical_h, time, 1.0, Some(texts));
    // The picture, for a plug-in that asks its clip for it while it answers.
    let mut b = Binding {
        depth: e.depth,
        time,
        canonical_w,
        canonical_h,
        layer_clip: layer_clip(&d.context, arriving),
        ..Binding::default()
    };
    let mut buffers: Vec<Buffer> = Vec::new();
    if let Some(picture) = picture {
        let (w, h) = (picture.width, picture.height);
        let (Some((source_buffer, source)), Some((output_buffer, output))) =
            (Buffer::for_picture(w, h, e.depth), Buffer::for_picture(w, h, e.depth))
        else {
            return fail("out of memory");
        };
        // SAFETY: pictures of the same size, in memory of their own.
        unsafe {
            flip_into(&Raster::of_ref(picture), &source, false);
            output.clear();
        }
        b.source = source.data;
        b.output = output.data;
        b.row_bytes = source.row_bytes as i32;
        b.width = w as i32;
        b.height = h as i32;
        b.content_w = w as i32;
        b.content_h = h as i32;
        buffers.push(source_buffer);
        buffers.push(output_buffer);
        if d.context == kOfxImageEffectContextTransition {
            let Some((blank_buffer, blank)) = Buffer::for_picture(w, h, e.depth) else { return fail("out of memory") };
            // SAFETY: memory of its own.
            unsafe { blank.clear() };
            b.blank = blank.data;
            buffers.push(blank_buffer);
        }
    }
    let status = {
        let _bound = bind(e, &b);
        if let Some(progress) = progress {
            // SAFETY: the listener outlives the press, and is taken away
            // (Unbind) before the press returns.
            let hear: *const (dyn Fn(&str, f64) -> bool + Sync) = unsafe {
                std::mem::transmute::<*const (dyn Fn(&str, f64) -> bool + Sync + '_), *const (dyn Fn(&str, f64) -> bool + Sync)>(
                    progress as *const _,
                )
            };
            lock(&e.progress).hear = Some(hear);
        }
        lock(&e.said).message.clear();
        let begin = PropertySet::new();
        begin.set_string(kOfxPropChangeReason, &[kOfxChangeUserEdited]);
        call(plugin, kOfxActionBeginInstanceChanged, e.handle(), Some(&begin), None);
        let in_args = PropertySet::new();
        in_args.set_string(kOfxPropType, &[kOfxTypeParameter]);
        in_args.set_string(kOfxPropName, &[&pressed.name]);
        in_args.set_string(kOfxPropChangeReason, &[kOfxChangeUserEdited]);
        in_args.set_double(kOfxPropTime, &[time]);
        in_args.set_double(kOfxImageEffectPropRenderScale, &[1.0, 1.0]);
        let status = call(plugin, kOfxActionInstanceChanged, e.handle(), Some(&in_args), None);
        call(plugin, kOfxActionEndInstanceChanged, e.handle(), Some(&begin), None);
        status
    };
    drop(buffers);
    if plugin.broken.load(Ordering::Acquire) {
        return fail("crashed and is switched off");
    }
    if status != kOfxStatOK && status != kOfxStatReplyDefault {
        let said = lock(&e.said).message.clone();
        return fail(&if said.is_empty() { format!("did not take the button ({status})") } else { said });
    }
    read_controls(plugin, e, canonical_w, canonical_h, time, values, texts);
    // What it set them to is what it now has: the next render tells it of
    // no change it made itself.
    let mut applied = values.clone();
    applied.resize(d.initial.len(), 0.0);
    *lock(&e.applied) = applied;
    Ok(())
}

/// The effect run on `image`, which comes back at the depth it went in
/// (render).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    entry: &EffectEntry,
    key: &str,
    image: &Raster,
    time: f64,
    fps: f64,
    values: &[f32],
    render_scale: f64,
    options: &RenderOptions,
) -> Result<(), String> {
    let fail = |why: &str| Err(format!("{}: {why}", entry.name));
    let Some(plugin) = local_of(entry) else { return fail("not loaded") };
    if plugin.broken.load(Ordering::Acquire) {
        return fail("switched off after it crashed");
    }
    if plugin.unloaded.load(Ordering::Acquire) {
        return fail("unloaded");
    }
    let Some(d) = plugin.described() else { return fail("not loaded") };
    if image.width == 0 || image.height == 0 {
        return Ok(());
    }
    LAST_DEPTH.store(image.depth.code(), Ordering::Relaxed);
    let wanted_depth = depth_for(plugin, image.depth);
    let Some(held) = instance_for(plugin, key, if fps > 0.0 { fps } else { 30.0 }, Some(wanted_depth)) else {
        return fail("could not be started");
    };
    let e: &Effect = &held;
    let _unsafe = (d.thread_safety == kOfxImageEffectRenderUnsafe).then(|| lock(&plugin.unsafe_lock));
    let _drawing = lock(&e.render);
    // Let go of (drop_instances) while this render waited for it.
    if !e.usable.load(Ordering::Acquire) {
        return fail("was closed");
    }
    let depth = e.depth;
    let scale = if d.multi_resolution && render_scale > 0.0 && render_scale.is_finite() { render_scale } else { 1.0 };
    let (w, h) = (image.width as i32, image.height as i32);
    // The frame the plug-in sees is the layer's picture: where it lies in
    // the image (all of it unless told otherwise), the rest room to draw
    // beyond.
    let whole = Rect { x: 0, y: 0, width: w, height: h };
    let content = match options.content {
        Some(c) if !c.is_empty() => c.intersected(&whole),
        _ => whole,
    };
    if content.is_empty() {
        return Ok(());
    }
    let canonical_w = f64::from(content.width) / scale;
    let canonical_h = f64::from(content.height) / scale;
    e.props.set_double(kOfxImageEffectPropProjectSize, &[canonical_w, canonical_h]);
    e.props.set_double(kOfxImageEffectPropProjectExtent, &[canonical_w, canonical_h]);
    e.props.set_double(kOfxImageEffectPropFrameRate, &[fps]);

    // The controls into the plug-in's parameters, which it is told of first.
    let arriving = apply_controls(plugin, e, values, canonical_w, canonical_h, time, scale, Some(&options.texts));

    // The pictures, bottom row first as OpenFX has them, in memory kept from
    // the last render the size of this one; the output cleared there.
    let (w_px, h_px) = (image.width, image.height);
    let (Some((source_buffer, source)), Some((output_buffer, output))) =
        (Buffer::for_picture(w_px, h_px, depth), Buffer::for_picture(w_px, h_px, depth))
    else {
        return fail("out of memory");
    };
    // SAFETY: the image is the size it says; the buffers are its size.
    unsafe {
        flip_into(image, &source, false);
        output.clear();
    }
    // The frames the layer has, where they are known: a plug-in reading
    // others keeps inside them.
    let span = options.times.filter(|f| f.last >= f.first);
    let (first, last) = span.map_or((0.0, 100000.0), |f| (f.first, f.last));
    e.props.set_double(kOfxImageEffectInstancePropEffectDuration, &[last - first + 1.0]);
    for clip in e.all_clips() {
        clip.props.set_string(kOfxImageEffectPropPixelDepth, &[depth.ofx()]);
        clip.props.set_double(kOfxImageEffectPropFrameRate, &[fps]);
        clip.props.set_double(kOfxImageEffectPropFrameRange, &[first, last]);
        clip.props.set_double(kOfxImageEffectPropUnmappedFrameRange, &[first, last]);
    }
    let mut b = Binding {
        source: source.data,
        output: output.data,
        row_bytes: source.row_bytes as i32,
        width: w,
        height: h,
        // Bottom up, as OpenFX counts: the rows below the layer's picture first.
        x1: -content.x,
        y1: -(h - content.y - content.height),
        content_w: content.width,
        content_h: content.height,
        depth,
        scale,
        time,
        frames: options.times.map_or(std::ptr::null(), |t| (t as *const crate::OtherTimes).cast()),
        canonical_w,
        canonical_h,
        layer_clip: layer_clip(&d.context, arriving),
        ..Binding::default()
    };
    // Nothing on a transition's other side.
    let mut blank_buffer = None;
    if d.context == kOfxImageEffectContextTransition {
        let Some((buffer, blank)) = Buffer::for_picture(w_px, h_px, depth) else { return fail("out of memory") };
        // SAFETY: memory of its own.
        unsafe { blank.clear() };
        b.blank = blank.data;
        blank_buffer = Some(buffer);
    }
    // The other pictures it takes: those given are connected, the rest not.
    for clip in e.all_clips() {
        let n = clip.name.as_str();
        if n == kOfxImageEffectOutputClipName
            || n == b.layer_clip
            || (!b.blank.is_null() && (n == kOfxImageEffectTransitionSourceFromClipName || n == kOfxImageEffectTransitionSourceToClipName))
        {
            continue;
        }
        let given = options.inputs.get(n).filter(|p| p.width == w_px && p.height == h_px && p.fits());
        if let Some(given) = given {
            if let Some((buffer, raster)) = Buffer::for_picture(w_px, h_px, depth) {
                // SAFETY: a picture of this size into memory of this size.
                unsafe { flip_into(&Raster::of_ref(given), &raster, false) };
                b.inputs.insert(n.to_string(), buffer);
            }
        }
        clip.props.set_int(kOfxImageClipPropConnected, &[i32::from(b.inputs.contains_key(n))]);
    }
    let bound = bind(e, &b);
    // Which parameters are animated, for a plug-in that looks before asking.
    for param in e.params.all() {
        param.props.set_int(kOfxParamPropIsAnimating, &[i32::from(!keys_of(param).is_empty())]);
    }
    lock(&e.said).message.clear();

    // Asked first whether it would change anything at all with these
    // settings.
    let render_window = [b.x1, b.y1, b.x1 + w, b.y1 + h];
    let draft = i32::from(options.draft);
    let identity_in = PropertySet::new();
    let identity_out = PropertySet::new();
    identity_in.set_double(kOfxPropTime, &[time]);
    identity_in.set_string(kOfxImageEffectPropFieldToRender, &[kOfxImageFieldNone]);
    identity_in.set_int(kOfxImageEffectPropRenderWindow, &render_window);
    identity_in.set_double(kOfxImageEffectPropRenderScale, &[scale, scale]);
    identity_in.set_int(kOfxImageEffectPropRenderQualityDraft, &[draft]);
    identity_in.set_int(kOfxImageEffectPropInteractiveRenderStatus, &[draft]);
    no_gpu(&identity_in);
    identity_out.set_string(kOfxPropName, &[""]);
    identity_out.set_double(kOfxPropTime, &[time]);
    // The layer as it is; or, a transition at its far end, nothing.
    if call(plugin, kOfxImageEffectActionIsIdentity, e.handle(), Some(&identity_in), Some(&identity_out)) == kOfxStatOK {
        let same = identity_out.get_string(kOfxPropName, 0, "");
        if !b.layer_clip.is_empty() && same == b.layer_clip {
            return Ok(());
        }
        if !b.blank.is_null() && (same == kOfxImageEffectTransitionSourceFromClipName || same == kOfxImageEffectTransitionSourceToClipName) {
            // SAFETY: the image is the size it says.
            unsafe { image.clear() };
            return Ok(());
        }
    }
    if plugin.broken.load(Ordering::Acquire) {
        return fail("crashed and is switched off");
    }
    // Nothing is drawn on the card here: a plug-in that draws only there
    // cannot be drawn at all.
    if d.card != 0 && !d.processor {
        return fail("draws only on the graphics card, which gave it no OpenGL here");
    }
    let mut status = kOfxStatFailed;
    if d.processor && !plugin.broken.load(Ordering::Acquire) {
        let sequence = PropertySet::new();
        sequence.set_double(kOfxImageEffectPropFrameRange, &[time, time]);
        sequence.set_double(kOfxImageEffectPropFrameStep, &[1.0]);
        sequence.set_int(kOfxPropIsInteractive, &[0]);
        sequence.set_double(kOfxImageEffectPropRenderScale, &[scale, scale]);
        sequence.set_int(kOfxImageEffectPropSequentialRenderStatus, &[0]);
        // Playing, the render is interactive and may be a draft; otherwise
        // neither.
        sequence.set_int(kOfxImageEffectPropInteractiveRenderStatus, &[draft]);
        sequence.set_int(kOfxImageEffectPropRenderQualityDraft, &[draft]);
        no_gpu(&sequence);
        call(plugin, kOfxImageEffectActionBeginSequenceRender, e.handle(), Some(&sequence), None);
        let render = PropertySet::new();
        render.set_double(kOfxPropTime, &[time]);
        render.set_string(kOfxImageEffectPropFieldToRender, &[kOfxImageFieldNone]);
        render.set_int(kOfxImageEffectPropRenderWindow, &render_window);
        render.set_double(kOfxImageEffectPropRenderScale, &[scale, scale]);
        render.set_int(kOfxImageEffectPropSequentialRenderStatus, &[0]);
        render.set_int(kOfxImageEffectPropInteractiveRenderStatus, &[draft]);
        render.set_int(kOfxImageEffectPropRenderQualityDraft, &[draft]);
        no_gpu(&render);
        status = call(plugin, kOfxImageEffectActionRender, e.handle(), Some(&render), None);
        call(plugin, kOfxImageEffectActionEndSequenceRender, e.handle(), Some(&sequence), None);
    }
    if status != kOfxStatOK {
        let said = lock(&e.said).message.clone();
        return fail(&if plugin.broken.load(Ordering::Acquire) {
            "crashed and is switched off".to_string()
        } else if !said.is_empty() {
            said
        } else {
            format!("could not draw ({status})")
        });
    }
    drop(bound);
    // Back the right way up, into the frame itself at its own depth.
    // SAFETY: the output is the image's size; the image is writable.
    unsafe { flip_into(&output, image, !e.output_premultiplied.load(Ordering::Acquire)) };
    drop(blank_buffer);
    drop(source_buffer);
    drop(output_buffer);
    Ok(())
}
