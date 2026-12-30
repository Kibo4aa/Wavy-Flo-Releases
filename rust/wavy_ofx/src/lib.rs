//! OpenFX: image effect plug-ins made for other hosts -- DaVinci Resolve,
//! Nuke, Vegas, Natron -- installed as .ofx bundles, run as effects on a
//! layer (ofx_host.h, ofx_host.cpp, ofx_worker.cpp). Wavy-Flo is the host:
//! it loads a bundle, asks each plug-in in it what it is and what can be set
//! on it, shows those settings as a plug-in's controls, and hands it the
//! layer's picture to work on.
//!
//! A plug-in works on one layer, in whichever of its contexts fits that
//! best: a filter (the layer's picture in, a picture out); a transition,
//! between the layer and nothing -- the layer leaving or arriving as
//! Transition goes from 0 to 1, both of which this host sets as controls; a
//! generator, whose picture takes the layer's place; or a retimer, which
//! shows the layer at another time -- the layer's own time moved by Time
//! Offset, a control this host sets. Overlays drawn in the viewer, more than
//! one input clip besides those offered as inputs, and the graphics card are
//! not offered: every plug-in is told so and is expected to manage without.
//! The layer's picture at other times is offered (an echo, a frame blend,
//! noise reduction read the frames around the one they draw).
//!
//! Where plug-ins run: with the worker on (`use_worker`), every plug-in runs
//! in a process of its own -- this same program started with `--ofx-worker`,
//! whose `main` hands its arguments to `worker_main` first thing -- so one
//! that crashes, ends its process or never returns takes only that process
//! down: the plug-in is switched off, and the worker is started again with
//! everything it had loaded. Off, plug-ins run in this process, where Rust
//! has no structured exception handling to catch a plug-in's crash: that is
//! for the tests and for debugging.
//!
//! The graphics card: this host draws nothing there. Plug-ins are told it
//! has no OpenGL (nor CUDA, Metal or OpenCL), as the C++ host was on a
//! machine that gave it none; one that can draw on the processor is drawn
//! there, one that draws only on the card fails with a word saying so.
//!
//! Every function here may be called from any thread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32};
use std::sync::{Arc, Mutex, MutexGuard};

mod ffi;
mod fmt;
mod pixels;
mod props;
mod wire;

#[cfg(all(windows, target_arch = "x86_64"))]
mod local;
#[cfg(all(windows, target_arch = "x86_64"))]
mod suites;
#[cfg(all(windows, target_arch = "x86_64"))]
mod worker;
#[cfg(all(windows, target_arch = "x86_64"))]
use worker as imp;

#[cfg(not(all(windows, target_arch = "x86_64")))]
mod stub;
#[cfg(not(all(windows, target_arch = "x86_64")))]
use stub as imp;

pub use pixels::{Depth, Picture, Pixels};

/// The flag Wavy-Flo starts its plug-in host with: a program that finds it
/// among its arguments hands them to `worker_main`.
pub const WORKER_FLAG: &str = "--ofx-worker";

/// A lock taken whatever a panic elsewhere left it as.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What kind of control a plug-in's setting shows as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ControlKind {
    #[default]
    Number,
    Toggle,
    Choice,
    /// Four values: red, green, blue, alpha.
    Colour,
    /// A string of its own, by id, in `RenderOptions::texts`.
    Text,
    /// Holds nothing; pressed (`press_button`).
    Button,
    /// Folds the controls up to its GroupEnd; groups nest.
    GroupBegin,
    GroupEnd,
    /// Another picture the effect takes besides the layer's (a matte, a
    /// map): its id is the plug-in's name for it, and the picture goes in
    /// `RenderOptions::inputs`.
    Input,
}

/// What a Text control holds: one line, several, a file's path, a folder's,
/// or words to read only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextMode {
    #[default]
    SingleLine,
    MultiLine,
    FilePath,
    FolderPath,
    Label,
}

/// One control as Wavy-Flo shows it (OfxControl). A point is two Numbers, a
/// colour one control of four. Numbers, toggles, choices and colours hold
/// values, packed in their order for `render`; text is a string of its own
/// (by id, in `RenderOptions::texts`); a button holds nothing and is pressed
/// (`press_button`); a group folds the controls up to its GroupEnd, and
/// groups nest, as the plug-in arranged them.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub kind: ControlKind,
    /// Saved with the project: the parameter's own name, "/x" and "/y" after
    /// it for a point's two numbers.
    pub id: String,
    /// What the person reads.
    pub label: String,
    pub minimum: f64,
    pub maximum: f64,
    pub initial: f64,
    pub step: f64,
    pub choices: Vec<String>,
    /// Colour: what it starts at.
    pub colour: [f64; 4],
    /// Text: what it starts as.
    pub text: String,
    pub text_mode: TextMode,
    /// GroupBegin: open until the person folds it.
    pub open: bool,
    /// Input: the effect works without it.
    pub optional: bool,
    /// Input: it is a mask (its alpha is what counts).
    pub mask: bool,
    /// A Number that is one coordinate of a point in the picture -- a
    /// flare's centre -- shown as a handle the person can drag on the
    /// preview: the point's own name, the axis (0 x, 1 y), and whether the
    /// value is a fraction of the layer's picture rather than its units. The
    /// point is in the plug-in's own way round: from the picture's lower
    /// left, y up.
    pub point: String,
    pub axis: i32,
    pub normalised: bool,
}

impl Default for Control {
    fn default() -> Control {
        Control {
            kind: ControlKind::Number,
            id: String::new(),
            label: String::new(),
            minimum: 0.0,
            maximum: 1.0,
            initial: 0.0,
            step: 0.01,
            choices: Vec::new(),
            colour: [1.0; 4],
            text: String::new(),
            text_mode: TextMode::SingleLine,
            open: true,
            optional: true,
            mask: false,
            point: String::new(),
            axis: -1,
            normalised: false,
        }
    }
}

impl Control {
    /// Whether the control holds values (packed for `render`) rather than
    /// text, a button, a group or an input (ofxControlHasValues).
    pub fn has_values(&self) -> bool {
        matches!(self.kind, ControlKind::Number | ControlKind::Toggle | ControlKind::Choice | ControlKind::Colour)
    }

    /// How many floats it takes in the packed values: four for a colour,
    /// one for any other that holds values, none for the rest.
    pub fn value_count(&self) -> usize {
        match self.kind {
            ControlKind::Colour => 4,
            _ if self.has_values() => 1,
            _ => 0,
        }
    }
}

/// How an effect works on its layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EffectKind {
    /// The layer's picture in, a picture out (OpenFX's filter and general
    /// contexts).
    #[default]
    Filter,
    /// Between the layer and nothing, as Transition goes from 0 to 1.
    Transition,
    /// Its picture takes the layer's place.
    Generator,
    /// The layer at another time.
    Retimer,
}

impl EffectKind {
    /// "filter", "transition", "generator" or "retimer", as the C++ host
    /// named them.
    pub fn as_str(self) -> &'static str {
        match self {
            EffectKind::Filter => "filter",
            EffectKind::Transition => "transition",
            EffectKind::Generator => "generator",
            EffectKind::Retimer => "retimer",
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
type LocalPlugin = &'static local::Plugin;
#[cfg(not(all(windows, target_arch = "x86_64")))]
type LocalPlugin = std::convert::Infallible;

/// A plug-in as the rest of Wavy-Flo holds it (OfxPluginEffect): loaded in
/// this process, or in the plug-in host process, where it is number
/// `remote` in the list the worker keeps. The handle outlives a restart of
/// the worker: `key` finds the same plug-in in the new one.
pub(crate) struct PluginHandle {
    pub(crate) local: Option<LocalPlugin>,
    pub(crate) remote: AtomicI32,
    /// Its identifier, then the binary it came from.
    pub(crate) key: String,
    // Remote only: what is known of it here.
    pub(crate) varies: AtomicI32,
    /// It stopped or hung the worker, or crashed in it.
    pub(crate) broken: AtomicBool,
    /// The instance names asked for, for drop_instances.
    pub(crate) instances: Mutex<std::collections::HashSet<String>>,
    /// effect_message by instance, as the plug-in host last said.
    pub(crate) messages: Mutex<std::collections::HashMap<String, String>>,
}

impl PluginHandle {
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn local(plugin: LocalPlugin, key: String) -> PluginHandle {
        PluginHandle { local: Some(plugin), ..PluginHandle::remote(key) }
    }
    pub(crate) fn remote(key: String) -> PluginHandle {
        PluginHandle {
            local: None,
            remote: AtomicI32::new(-1),
            key,
            varies: AtomicI32::new(-1),
            broken: AtomicBool::new(false),
            instances: Mutex::new(Default::default()),
            messages: Mutex::new(Default::default()),
        }
    }
}

/// One plug-in, as `load_effects` found it (OfxEffectEntry).
#[derive(Clone, Default)]
pub struct EffectEntry {
    /// The plug-in's own label.
    pub name: String,
    /// Where it files itself ("Blur/Lens"); may be empty.
    pub group: String,
    /// Reverse domain name, e.g. "uk.co.thefoundry.OfxInvertExample".
    pub identifier: String,
    /// The .ofx file it came from.
    pub binary: String,
    /// Reads the layer's picture at times other than the one it draws.
    pub other_frames: bool,
    /// Draws on the graphics card: 0 not, 1 it can, 2 only there (and so
    /// not at all in this host).
    pub card: i32,
    pub kind: EffectKind,
    pub controls: Vec<Control>,
    /// What the plug-in keeps that has no control: its Custom parameters and
    /// the ones it keeps secret -- a look made in its own window, say -- by
    /// name, each with its default, as text. They travel with the text
    /// controls (`RenderOptions::texts`, `press_button`), are kept with the
    /// layer and are handed back at every render.
    pub hidden: BTreeMap<String, String>,
    pub(crate) plugin: Option<Arc<PluginHandle>>,
}

impl std::fmt::Debug for EffectEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectEntry")
            .field("name", &self.name)
            .field("group", &self.group)
            .field("identifier", &self.identifier)
            .field("binary", &self.binary)
            .field("other_frames", &self.other_frames)
            .field("card", &self.card)
            .field("kind", &self.kind)
            .field("controls", &self.controls)
            .field("hidden", &self.hidden)
            .field("loaded", &self.is_loaded())
            .finish()
    }
}

impl EffectEntry {
    /// Whether it names a plug-in that was loaded (one made by hand does
    /// not, and every call with it fails).
    pub fn is_loaded(&self) -> bool {
        self.plugin.is_some()
    }
    /// Whether two entries are the same plug-in, as loaded.
    pub fn same_plugin(&self, other: &EffectEntry) -> bool {
        match (&self.plugin, &other.plugin) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    /// Whether it runs in the plug-in host process.
    pub fn in_worker(&self) -> bool {
        self.plugin.as_ref().is_some_and(|h| h.local.is_none())
    }
    /// How many floats its controls take, packed for `render`.
    pub fn value_count(&self) -> usize {
        self.controls.iter().map(Control::value_count).sum()
    }
    /// Its controls at what they start at, packed for `render`.
    pub fn initial_values(&self) -> Vec<f32> {
        let mut values = Vec::with_capacity(self.value_count());
        for c in &self.controls {
            match c.kind {
                ControlKind::Colour => values.extend(c.colour.iter().map(|&v| v as f32)),
                _ if c.has_values() => values.push(c.initial as f32),
                _ => {}
            }
        }
        values
    }
}

/// A rectangle in pixels from a picture's top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
    /// What it has in common with `other`.
    pub fn intersected(&self, other: &Rect) -> Rect {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        Rect { x: left, y: top, width: (right - left).max(0), height: (bottom - top).max(0) }
    }
}

/// The layer at times other than the one being drawn, all in frames into
/// the layer (OfxOtherTimes). `at` makes its picture as it reaches the
/// effect -- the size of the picture being drawn, at any depth -- or gives
/// none when it cannot. `values` gives the effect's controls at each of the
/// times asked for, packed as `render`'s values are. `keys` holds, for each
/// control that holds values, in their order, the times of its keyframes
/// (none for one that is not animated). `first` and `last` are the layer's
/// own frames; a picture asked for outside them is held at the nearer one.
///
/// Both may be called from the plug-in's own threads while a render runs
/// (in this process), or from the thread that called `render` (with the
/// worker).
#[derive(Default)]
pub struct OtherTimes<'a> {
    pub at: Option<&'a (dyn Fn(f64) -> Option<Picture> + Sync)>,
    pub values: Option<&'a (dyn Fn(&[f64]) -> Vec<Vec<f32>> + Sync)>,
    pub keys: Vec<Vec<f64>>,
    pub first: f64,
    pub last: f64,
}

/// What a render may be told beyond the picture and the controls
/// (OfxRenderOptions).
#[derive(Default)]
pub struct RenderOptions<'a> {
    /// The layer at other times -- its pictures, and the controls as they
    /// are animated -- without which a plug-in asking for another time is
    /// given this one.
    pub times: Option<&'a OtherTimes<'a>>,
    /// A preview that is playing, where a plug-in may draw a quicker,
    /// rougher picture.
    pub draft: bool,
    /// Where the layer's own picture lies in the image, in pixels from its
    /// top left: what the plug-in takes as its frame. The rest of the image
    /// is room for it to draw beyond that (`region_reach`). None or empty:
    /// the whole image.
    pub content: Option<Rect>,
    /// The text controls, by id, and what has no control
    /// (`EffectEntry::hidden`), by name; one not given keeps what it was.
    pub texts: BTreeMap<String, String>,
    /// The inputs' pictures, by id, each the size of the image (any depth).
    /// One not given is not connected.
    pub inputs: BTreeMap<String, &'a Picture>,
}

/// The folders OpenFX plug-ins are installed in, in the order they are read
/// (ofxPluginFolders): "effects" beside Wavy-Flo (as After Effects' Plug-ins
/// folder, makers' folders inside it too), "ofx" beside it, those in
/// OFX_PLUGIN_PATH, and the one every host reads (Common Files\OFX\Plugins).
pub fn plugin_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    // A tablet's or a phone's programs load nothing but what came with them.
    if cfg!(any(target_os = "ios", target_os = "android")) {
        return folders;
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        folders.push(dir.join("effects"));
        folders.push(dir.join("ofx"));
    }
    if cfg!(windows) {
        if let Ok(paths) = std::env::var("OFX_PLUGIN_PATH") {
            folders.extend(paths.split(';').filter(|p| !p.is_empty()).map(PathBuf::from));
        }
        if let Ok(common) = std::env::var("CommonProgramFiles") {
            if !common.is_empty() {
                folders.push(Path::new(&common).join("OFX").join("Plugins"));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    folders.retain(|f| seen.insert(f.to_string_lossy().to_lowercase()));
    folders
}

/// Every image effect plug-in in the bundles under `folders`, at any depth,
/// that can work on a layer (ofxLoadEffects). Bundles stay loaded for the
/// life of the program, and a folder asked for again is not loaded twice; a
/// bundle found twice among folders read together is loaded from the first
/// folder that has it. Why the others were left out is added to `problems`.
pub fn load_effects<P: AsRef<Path>>(folders: &[P], problems: &mut Vec<String>) -> Vec<EffectEntry> {
    let folders: Vec<PathBuf> = folders.iter().map(|f| f.as_ref().to_path_buf()).collect();
    imp::load_effects(&folders, problems)
}

/// Where plug-ins turned away for what this host cannot do are written
/// down, so later loads skip them without loading them (a bundle with
/// nothing usable is not loaded at all) (ofxRememberRefusals). None: nothing
/// is remembered. `ask_again` forgets what was written and asks every
/// plug-in afresh. Set before `load_effects`.
pub fn remember_refusals(file: Option<&Path>, ask_again: bool) {
    imp::remember_refusals(file, ask_again)
}

/// The effect run on `picture`, which comes back at the depth it went in
/// (ofxRender). `instance` names the copy of the effect one layer keeps
/// (plug-ins keep state between frames), `time` is in frames into the layer,
/// `values` the controls packed in their order (a colour taking four),
/// `render_scale` how many pixels of the picture a pixel of the layer is.
/// An error says why the plug-in could not run; the picture is then as it
/// was.
#[allow(clippy::too_many_arguments)]
pub fn render(
    entry: &EffectEntry,
    instance: &str,
    picture: &mut Picture,
    time: f64,
    fps: f64,
    values: &[f32],
    render_scale: f64,
    options: &RenderOptions,
) -> Result<(), String> {
    imp::render(entry, instance, picture, time, fps, values, render_scale, options)
}

/// How far the effect draws beyond a layer's picture `content` (width,
/// height) big, in the layer's own units, at these settings: what the
/// plug-in says of its region of definition, as the widest of its four
/// sides (ofxRegionReach). 0 when it keeps within the picture or does not
/// say; infinity when it covers everything. A generator, whose picture is
/// the layer's, is 0.
pub fn region_reach(entry: &EffectEntry, instance: &str, content: (f64, f64), time: f64, fps: f64, values: &[f32]) -> f64 {
    if entry.kind == EffectKind::Generator {
        return 0.0;
    }
    imp::region_reach(entry, instance, content, time, fps, values)
}

/// One of the effect's buttons pressed, at `time`, with the controls as
/// `values` and `texts` have them and `picture` -- the layer as it reaches
/// the effect, at any depth, or none -- for a plug-in that looks at it (an
/// "Analyze") (ofxPressButton). What the plug-in set its controls to in
/// answer comes back in `values` and `texts` -- those given in `texts`, the
/// hidden ones among them (a look made in the plug-in's window). An error
/// says why it could not be told. `progress`, when given, hears how far the
/// plug-in says it has gone (a label, a fraction from 0 to 1) while it
/// answers; returning false asks it to stop.
#[allow(clippy::too_many_arguments)]
pub fn press_button(
    entry: &EffectEntry,
    instance: &str,
    button: &str,
    time: f64,
    fps: f64,
    values: &mut Vec<f32>,
    texts: &mut BTreeMap<String, String>,
    picture: Option<&Picture>,
    progress: Option<&(dyn Fn(&str, f64) -> bool + Sync)>,
) -> Result<(), String> {
    imp::press_button(entry, instance, button, time, fps, values, texts, picture, progress)
}

/// What the plug-in keeps saying about this copy of the effect -- an error
/// or a warning it wants seen beside it until it takes it back ("Licence
/// expired", "Choose a matte") -- as "error: ...", "warning: ..." or
/// "message: ..." (ofxEffectMessage). Empty when it says nothing.
pub fn effect_message(entry: &EffectEntry, instance: &str) -> String {
    imp::effect_message(entry, instance)
}

/// What plug-ins said in passing since this was last asked (a warning, an
/// error, a note), each "Effect: what it said", oldest first
/// (ofxTakeNotices).
pub fn take_notices() -> Vec<String> {
    imp::take_notices()
}

/// The copies of effects layers keep, let go of unless `keep` says
/// otherwise (by their instance name): each is destroyed once any render
/// still using it is done (ofxDropInstances). One asked for again later is
/// simply made again.
pub fn drop_instances(keep: impl Fn(&str) -> bool) {
    imp::drop_instances(&keep)
}

/// How many copies of effects are kept, here and in the plug-in host
/// (ofxInstanceCount).
pub fn instance_count() -> usize {
    imp::instance_count()
}

/// Every loaded plug-in told to let go -- its instances destroyed, then the
/// Unload action -- after which none of them draws (ofxUnloadAll). For the
/// program to call as it closes (the C++ host had Qt call it); safe to call
/// twice.
pub fn unload_all() {
    imp::unload_all()
}

/// What plug-ins asked the host for that it does not have (a suite, a
/// property), for working out why one would not load (ofxHostGaps).
pub fn host_gaps() -> Vec<String> {
    imp::host_gaps()
}

/// Whether the effect draws something different at every frame even with
/// its settings held still (grain, flicker, a shake) (ofxVariesWithTime).
/// True until a copy of it has been made and has said otherwise, so a
/// picture is never kept too long.
pub fn varies_with_time(entry: &EffectEntry) -> bool {
    imp::varies_with_time(entry)
}

/// Where plug-ins run (ofxUseWorker). With the worker on, every plug-in
/// runs in a process of its own -- `program`, this executable by default,
/// started with --ofx-worker -- so one that crashes, ends its process or
/// never returns takes only that process down. Off, they run in this
/// process. Set before `load_effects`.
pub fn use_worker(on: bool, program: Option<&Path>) {
    imp::use_worker(on, program)
}

pub fn worker_in_use() -> bool {
    imp::worker_in_use()
}

/// How long one render, or loading the plug-ins, may take in the worker
/// before it is taken to be hung and ended: 30 s and 60 s unless set
/// (ofxSetWorkerTimeouts). Neither is less than 100 ms.
pub fn set_worker_timeouts(render_ms: u32, load_ms: u32) {
    imp::set_worker_timeouts(render_ms, load_ms)
}

/// What happened to the worker: each start, and each time it stopped and
/// why (ofxWorkerLog).
pub fn worker_log() -> Vec<String> {
    imp::worker_log()
}

/// A button may open a window of the plug-in's own (a look suite's Edit
/// Look). Called by Wavy-Flo while it is the program in front: this lets
/// the plug-in host (and programs it starts) come in front
/// (ofxLetPluginWindowsForward).
pub fn let_plugin_windows_forward() {
    imp::let_plugin_windows_forward()
}

/// The first window the plug-in host (or a program it started) shows, put
/// in front; true once there is one (ofxRaisePluginWindow).
pub fn raise_plugin_window() -> bool {
    imp::raise_plugin_window()
}

/// Whether a program was started as the plug-in host: `WORKER_FLAG` among
/// its arguments.
pub fn is_worker_command(args: &[String]) -> bool {
    args.iter().any(|a| a == WORKER_FLAG)
}

/// The plug-in host process's own main (ofxWorkerMain): a program started
/// with --ofx-worker calls this first thing, with all its arguments
/// (`std::env::args().collect()`), and exits with what it returns -- which
/// it does only when it cannot serve (2); otherwise the process ends when
/// Wavy-Flo unloads the plug-ins or goes away.
pub fn worker_main(args: &[String]) -> i32 {
    imp::worker_main(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared<T: Send + Sync>() {}

    /// What the rest of Wavy-Flo holds and hands over may go from thread to
    /// thread, as its render workers need.
    #[test]
    fn what_threads_share() {
        shared::<EffectEntry>();
        shared::<Picture>();
        shared::<RenderOptions>();
        shared::<OtherTimes>();
        shared::<Control>();
    }

    #[test]
    fn values_packed_as_the_controls_hold_them() {
        let mut e = EffectEntry::default();
        e.controls = vec![
            Control { kind: ControlKind::Number, initial: 0.5, ..Control::default() },
            Control { kind: ControlKind::Text, ..Control::default() },
            Control { kind: ControlKind::Colour, colour: [0.1, 0.2, 0.3, 0.4], ..Control::default() },
            Control { kind: ControlKind::GroupBegin, ..Control::default() },
            Control { kind: ControlKind::Toggle, initial: 1.0, ..Control::default() },
        ];
        assert_eq!(e.value_count(), 6);
        assert_eq!(e.initial_values(), vec![0.5, 0.1, 0.2, 0.3, 0.4, 1.0]);
        assert!(!e.is_loaded() && !e.in_worker());
        let r = Rect { x: 15, y: 12, width: 20, height: 10 }.intersected(&Rect { x: 0, y: 0, width: 30, height: 20 });
        assert_eq!(r, Rect { x: 15, y: 12, width: 15, height: 8 });
    }
}
