//! The program's window: its menus, its panels docked as the Qt program
//! docks them, and the Main being worked on -- with its history (every
//! change one step Undo takes back), the layers and keys picked, and what
//! is copied.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers, RichText, Stroke};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use wavy_core::project::{self, Layer, Scene, Wtf8, MAX_LAYERS_PER_COMPOSITION};

use crate::history::{unchanged, History};
use crate::touch::small::Held as _;
use crate::{dialogs, edit, preview, theme, timeline, toolbar};

/// The panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Project,
    Preview,
    Controls,
    Timeline,
    /// The Panels: drawers one under the other (drawers.rs).
    Panels,
    /// A drawer taken out of the Panels, a panel of its own: its place in
    /// `drawers::DRAWERS`.
    Drawer(u8),
    /// A panel a script fills (wavy.ui.panel, ScriptUI Panels, extensions).
    Script(u32),
    /// The Script Console.
    Console,
}

/// What the Window menu asks of the panels' arrangement, done where it is kept.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowAsk {
    /// A panel shown: brought to the front, or put back when it was closed.
    Show(Tab),
    /// A panel put in a window of its own (its title's arrow).
    Float(Tab),
    /// A floating panel put back among the others; a drawer, in the Panels.
    Dock(Tab),
    /// A panel put away (its title's cross).
    Close(Tab),
    /// The panels as Wavy-Flo starts with them.
    Reset,
    /// Window > Workspaces: the panels stacked as they start (false), or the
    /// Panels and Effect Setting as tabs of one column (true).
    Workspace(bool),
    /// A workspace the person saved: its arrangement and name (workspaces.rs).
    Saved(String, String),
    /// The panels as they are, saved as the workspace of this name.
    SaveAs(String),
    /// Window > Maximize Panel Under Pointer: the panel under the pointer
    /// fills the window, the others hidden; again puts the panels back.
    Maximize,
    /// File > Exit: closed as the window's cross closes it, what is not saved
    /// asked about first.
    Leave,
}

/// The UI scales the Window menu offers (UI Scaling), in percent.
pub const UI_SCALES: [i32; 6] = [50, 75, 100, 125, 150, 200];

/// The panels as Wavy-Flo starts with them: the Panels down the right side,
/// and left of them the Project and the Preview over the Timeline.
pub(crate) fn standard_panels() -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::Preview]);
    let surface = dock.main_surface_mut();
    let [left, panels] = surface.split_right(NodeIndex::root(), 0.746, vec![Tab::Panels]);
    let [top, _timeline] = surface.split_below(left, 0.62, vec![Tab::Timeline]);
    // On Classic Effect Setting is a tab beside the Project, as After Effects
    // has its Effect Controls; elsewhere it comes over the Panels.
    let beside = theme::pick(vec![Tab::Project, Tab::Controls], vec![Tab::Project]);
    let [_preview, _project] = surface.split_left(top, 0.235, beside);
    // The Panels have no title of their own: each drawer has its.
    surface[panels].set_tab_bar_hidden(true);
    // The Timeline's own title is its dock's.
    surface[_timeline].set_tab_bar_hidden(true);
    dock
}

/// Window > Workspaces > Standard (Tabbed Panels): the Panels and Effect
/// Setting as tabs of one column down the right side, the rest as it starts.
fn tabbed_panels() -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::Preview]);
    let surface = dock.main_surface_mut();
    let [left, _tabs] = surface.split_right(NodeIndex::root(), 0.746, vec![Tab::Panels, Tab::Controls]);
    let [top, timeline] = surface.split_below(left, 0.62, vec![Tab::Timeline]);
    let [_preview, _project] = surface.split_left(top, 0.235, vec![Tab::Project]);
    surface[timeline].set_tab_bar_hidden(true);
    dock
}

/// Everything but the panels' arrangement: what the panels show and change.
pub struct State {
    pub scene: Scene,
    /// Shown on a screen as small as a phone's, for a finger (touch/small.rs).
    pub small: bool,
    pub phone: crate::touch::phone::Phone,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// The layer chosen (Effect Controls shows it), by its place.
    pub chosen: Option<usize>,
    /// Every layer picked with it (alignSelection).
    pub picked: BTreeSet<usize>,
    /// The assets picked in the Project panel (Add Selected Items to Main).
    pub assets_picked: BTreeSet<usize>,
    /// Reload Changed Footage Automatically.
    pub watch: crate::commands::Watch,
    /// The proxies being made.
    pub proxies: crate::proxies::Queue,
    /// Find Cuts in Footage: its dialog and reading.
    pub cuts: crate::findcuts::FindCuts,
    /// Bake into Footage: its dialog and drawing.
    pub bake: crate::bake::Bake,
    /// Trace Masks: its dialog and tracing.
    pub masks_tracing: crate::tracemasks::TraceMasks,
    /// Layer > Record Motion: armed, and the drawing under way.
    pub record_motion: bool,
    pub pose_pad: crate::posepad::PosePad,
    pub depth_pass: crate::depthpass::DepthPass,
    pub variations: crate::variations::Variations,
    pub recording: Option<crate::record::Recording>,
    /// The masks chosen and dragged in the viewer.
    pub masks: crate::maskedit::MaskState,
    /// A path shape's points shown and chosen in the viewer.
    pub paths: crate::pathedit::PathEdit,
    pub projecting: Option<crate::projectcmds::Dialog>,
    pub mask_box: crate::maskbox::MaskBox,
    pub feather_tool: crate::featherpt::FeatherTool,
    /// Keys picked: layer, property, key.
    pub keys: BTreeSet<(usize, usize, usize)>,
    /// The group being edited; empty for the Main.
    pub group: Wtf8,
    /// Playing: when it began and from which frame, and how it keeps up.
    pub playing: Option<(Instant, f64)>,
    pub pace: crate::playback::Pace,
    pub timeline: timeline::View,
    pub viewer: preview::View,
    /// The viewer's layout (View > Switch View Layout) and its panes.
    pub panes: crate::panes::Panes,
    pub status: String,
    /// What draws the frame, and the frame last drawn: its picture on the
    /// card, and what it was drawn from (frame, size, the Main's change
    /// count, footage arrived).
    pub renderer: Option<wavy_render::Renderer>,
    pub picture: Option<egui::TextureHandle>,
    /// The pixels of the frame the viewer shows, and where the pointer is on
    /// it with the colour there (the Info panel).
    pub shown_frame: Option<Arc<tiny_skia::Pixmap>>,
    pub pointer_info: Option<(i32, i32, Option<[u8; 4]>)>,
    pub drawers: crate::drawers::Drawers,
    pub statusbar: crate::statusbar::Bar,
    /// What the last frame drawn cost, and the last pass over the panels.
    pub frame_ms: Option<f64>,
    /// Whether the card took any of the last frame's effects.
    pub frame_on_card: bool,
    pub ui_ms: f64,
    pub drawn: Option<(f64, [usize; 2], u64, u64)>,
    /// The frames ahead of the playhead drawn on a worker and kept.
    pub prerender: crate::prerender::PreRender,
    /// The preview's worker and what it was asked.
    pub live: crate::previewwork::Live,
    /// Space pressed and not yet let go: a tap plays or stops.
    pub space_tap: Option<Instant>,
    /// The properties Reveal Expression Errors found failing.
    pub failing_expressions: crate::timelinerows::Failing,
    /// A point being picked in the viewer (an effect's + button): what it is
    /// for, and what the press in the Main does with it (activePointPicker).
    pub picking: Option<(String, Box<dyn FnOnce(&mut State, (f64, f64))>)>,
    /// An effect's button being pressed on a thread of its own.
    pub pressing: Option<crate::effects::Pressing>,
    /// Counts every change to the Main, so the frame is drawn again.
    pub changes: u64,
    /// `changes` when Even Speed's keys were last moved.
    pub roved: u64,
    /// Draft: the viewer draws without motion blur.
    pub draft: bool,
    pub history: History,
    /// Layers copied.
    pub clipboard: Vec<Layer>,
    /// Effects copied (Copy Effect, Copy All Effects).
    pub effect_clipboard: Vec<wavy_core::edit::EffectCopy>,
    /// Masks copied from the Timeline (maskClipboard).
    pub mask_clipboard: Vec<crate::rowpicks::MaskCopy>,
    /// The system clipboard's count when something was last copied here: Paste
    /// puts down the newer of the two.
    pub copied_serial: Option<u32>,
    /// Effect Setting: the effect picked, those folded, whether it has the keys.
    pub effect_setting: crate::effectsetting::Panel,
    /// Keyframes copied (keyframeClipboard).
    pub key_clipboard: wavy_core::edit::KeyClipboard,
    /// A property's value copied (valueClipboard).
    pub value_clipboard: Option<crate::propmenu::ValueCopy>,
    pub expression_clipboard: Option<crate::expressions::Copied>,
    /// The expression dialog, while it is open.
    pub expression_edit: Option<crate::expressions::Editing>,
    /// A Dropdown Menu control's choices, while they are asked for.
    pub control_choices: Option<crate::exprcontrols::Choices>,
    /// When keyframes were last nudged: a run of nudges is one step.
    last_nudge: Option<Instant>,
    pub dialogs: dialogs::Dialogs,
    /// The last field changed and when: a run of changes to one field is
    /// one step (a drag, a colour being picked).
    last_edit: Option<(egui::Id, Instant)>,
    /// The footage and sound of the Main, decoded in the background.
    pub media: crate::footage::Media,
    /// A copy of unsaved work kept apart, every few minutes.
    pub autosave: Option<crate::autosave::Autosave>,
    /// The scripts alive: their threads, windows, panels and menu items.
    pub scripts: crate::scripts::Scripts,
    /// The Font field's list: open or not, its search and favourites.
    pub font_picker: crate::fontpick::Picker,
    /// The Text Animation stack's own state: its fold, its preset preview.
    pub text_anim: crate::textanim::Panel,
    /// What the Window menu asked of the panels this frame.
    pub window_asks: Vec<WindowAsk>,
    /// The panels the dock holds now, for the Window menu's ticks.
    pub open_tabs: Vec<Tab>,
    /// Whether the workspace is Standard (Tabbed Panels), not Essentials.
    pub tabbed_panels: bool,
    /// The panel the pointer was last over: the one Maximize Panel takes.
    pub pointer_tab: Option<Tab>,
    /// The panel last clicked in: Classic draws a gold line round it.
    pub front_tab: Tab,
    /// The panel being carried to another place by its title.
    pub carry: crate::carry::Carrying,
    /// The Render Queue: its renders, its window, the run under way.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub queue: crate::queue::Queue,
    /// Detect Beats: the sound being read, or what was found in it.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub beats: Option<crate::beats::Dialog>,
    /// Audio to Keyframes, Pulse on Beats, Line Up in Time.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub music: crate::musicops::Dialogs,
    /// The Tracker: shown or not, its active point, a run under way.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub tracker: crate::tracker::Tracker,
    pub surface: crate::surfacecmds::Surface,
    pub subject: crate::subjectcmds::Subject,
    /// The Brush, Clone Stamp and Eraser tools' settings.
    pub brush: crate::brush::Brush,
    /// The Warp Brush's settings and stroke.
    pub warp: crate::warp::Warp,
    pub camsolve: crate::camerasolve::Solve,
    /// Lyric Motion, while it is open.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub lyrics: Option<crate::lyricsui::Motion>,
    /// An OpenFX effect's button being answered.
    pub ofx_press: Option<crate::ofxhost::Pressing>,
    /// The change the OpenFX effects' copies were last tidied after, and when.
    pub ofx_seen: (u64, Instant),
    /// Whether the OpenFX plug-ins were seen loaded.
    pub ofx_ready: bool,
    /// The Pin tool's chosen pins, and the Sway panel.
    pub sway: crate::sway::Pinning,
    /// A dialog of the Layer menu: Shape Appearance, Fill Layer Color.
    pub layer_dialog: Option<crate::layermenu::Dialog>,
    pub model_dialog: Option<crate::modelcmds::Dialog>,
    pub packing: Option<crate::projtools::Packing>,
    /// The effect editor's windows and dialogs, and the folder it watches.
    pub effect_editor: crate::effecteditor::Editors,
    /// The last effect put on a layer, for Apply Last Effect.
    pub last_effect: Option<String>,
    /// The Help menu's windows: About, the licences, updates, a report.
    pub help: crate::help::Help,
    /// The person has said the program may close (an update put in place):
    /// closing asks nothing more.
    pub leaving: bool,
    /// Project Settings..., while open.
    pub project_settings: Option<crate::filetools::ProjectSettings>,
    /// Edit > Keyboard Shortcuts..., while open.
    pub keymap: Option<crate::keymap::Dialog>,
    /// Help > Find a Command, and Edit > Find and Replace Text, while open.
    pub palette: Option<crate::menus::Palette>,
    pub finder: Option<crate::menus::Finder>,
    /// Effect > Quick Effects, while open.
    pub quick: Option<crate::quickeffects::Quick>,
    /// View > Snapshot > Snapshot Gallery, while open.
    pub gallery: Option<crate::gallery::Gallery>,
    /// A keyframe assistant's dialog, and the curve Copy Curve took.
    pub keyassist: Option<crate::keyassist::Window>,
    pub copied_curve: Option<([f64; 4], bool)>,
    /// A layer command's dialog, and what Scatter and Repeat were last asked.
    pub layer_window: Option<crate::layertools::Window>,
    /// The Marker or Layer Marker dialog.
    pub marker_dialog: Option<Box<crate::markers::Dialog>>,
    /// The colour dialog (colorpick.rs): a command asking for it, how it puts
    /// its colour on the project, and the Main as it was when it came up.
    pub colour_ask: Option<Box<crate::colorpick::Ask>>,
    pub colour_set: Option<crate::colorpick::Set>,
    pub colour_before: Option<Box<crate::colorpick::Before>>,
    pub scatter_asked: crate::layertools::Scatter,
    pub repeat_asked: crate::layertools::Repeat,
    pub grid_settings: Option<crate::guides::Settings>,
    pub fonts_window: Option<crate::projtools::Fonts>,
    /// The look of a text layer kept (Copy Text Style).
    pub text_style: Option<Layer>,
    /// Asked of the next pass, which has the window: the frame shown copied
    /// to the clipboard, a snapshot taken.
    pub copy_frame: bool,
    pub take_snapshot: bool,
    pub snapshots_saving: Vec<crate::snapshots::Saving>,
    /// Those taken before the project had a file to keep them beside.
    pub snapshots_held: Vec<crate::snapshots::Kept>,
    /// The Project panel: its search, selection and caches.
    pub project: crate::projectpanel::Panel,
    /// The box about a crash of the run before, while it is up; the work left
    /// unsaved is offered back once it is closed (`recovery_due`).
    pub crash_notice: Option<crate::crash::Notice>,
    pub recovery: Option<crate::autosave::Recovery>,
}

pub struct WavyApp {
    dock: DockState<Tab>,
    /// The window's size and state, kept for the next start.
    window: Option<crate::workspaces::Window>,
    /// The panels as they were and the panel that fills the window, while one
    /// does (Window > Maximize Panel Under Pointer).
    maximized: Option<(DockState<Tab>, Tab)>,
    /// On a screen as small as a phone's, for a finger: whether that lies on its side, and
    /// the panels as they are where there is room (touch/small.rs).
    small: Option<(bool, DockState<Tab>)>,
    state: State,
    shot: Option<Shot>,
    /// Input kept back for a frame of its own (pacing).
    held_input: Vec<egui::Event>,
    /// The pointer played for a screenshot (--pointer).
    played: crate::pacing::Played,
    /// What playing shows, written down (--play-log).
    play_log: crate::playback::Log,
    /// When the playhead is put where playing begins by itself, how long
    /// after that it does, and where that is (--play-after).
    begins: Option<(Instant, Duration, f64)>,
    drags: crate::dragtimes::Drags,
    /// The title the window was last given.
    titled: String,
    out_of_sight: OutOfSight,
    /// Brought up, minimized, to ask what becomes of what is not saved.
    raised: bool,
    /// The program for a finger, where that is how it is used.
    touch: Option<crate::touch::Face>,
}

/// A picture of the window asked for on the command line, taken once it
/// has been open `wait` (what is decoded in the background shows by then).
struct Shot {
    path: PathBuf,
    frames: u32,
    asked: bool,
    done: Arc<AtomicBool>,
    began: Instant,
    wait: Duration,
}

/// Work left unsaved by a session that is gone, offered back (offerRecovery).
impl WavyApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>, shot: Option<PathBuf>, wait: Duration, run: Option<PathBuf>, crashed: Option<PathBuf>) -> WavyApp {
        theme::apply(&cc.egui_ctx);
        cc.egui_ctx.add_plugin(crate::clipboard::Link);
        // Script dialogs belong to this window.
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = cc.window_handle() {
                if let RawWindowHandle::Win32(w) = handle.as_raw() {
                    crate::boxes::over(w.hwnd.get());
                }
            }
        }
        // The panels as they were when it was last closed; for a picture of the
        // window, as it starts.
        let last = crate::workspaces::last().filter(|_| shot.is_none());
        let tabbed = last.as_ref().is_some_and(|l| l.1);
        // A picture of the panels in another arrangement (--workspace <file>).
        let words: Vec<String> = wavy_core::place::texts();
        let shown = words.iter().position(|a| a == "--workspace").and_then(|at| words.get(at + 1)).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| crate::workspaces::read(&t));
        let kept = shown.or(last.map(|l| l.0)).unwrap_or_else(|| crate::workspaces::Kept { dock: standard_panels(), order: Vec::new(), away: Vec::new() });
        let mut dock = kept.dock;
        // The UI at the scale last chosen (ui/scalePercent, as Qt keeps it).
        if let Some(percent) = wavy_script::settings::app_int("ui", "scalePercent").filter(|p| UI_SCALES.contains(&(*p as i32))) {
            cc.egui_ctx.set_zoom_factor(percent as f32 / 100.0);
        }
        let mut state = State::blank();
        state.tabbed_panels = tabbed;
        state.drawers.arrange(&kept.order, &kept.away);
        // The extensions first: their effects load with the program's.
        state.scripts.load_extensions();
        // The OpenFX plug-ins, loaded in the background (after the
        // extensions: a plug-in named as one of their effects is renamed).
        {
            let ctx = cc.egui_ctx.clone();
            let args: Vec<String> = wavy_core::place::texts();
            crate::ofxhost::start(&args, move || ctx.request_repaint());
        }
        state.status = "Wavy-Flo in Rust (ALL-RUST.md).".to_owned();
        let asked_for = open.is_some() || shot.is_some();
        if let Some(path) = open {
            // A picture taken leaves no trace in the person's recent list.
            if shot.is_some() {
                state.open(path);
            } else {
                state.open_noted(path);
            }
        }
        // What closed the program last time, then the work back -- which is not
        // offered when a project was asked for.
        state.crash_notice = crashed.map(crate::crash::Notice::read);
        state.recovery = if asked_for { None } else { crate::autosave::Recovery::find() };
        state.autosave = Some(crate::autosave::Autosave::start());
        // Where the person keeps the cache; the card asked for off the window's
        // thread, so the first frame does not wait for it.
        state.prerender.restore();
        if let Some(megabytes) = crate::this_time("--cache").and_then(|mb| mb.parse().ok()) {
            state.prerender.this_time(megabytes);
        }
        wavy_render::card::probe();
        state.watch = crate::commands::Watch::from_settings();
        state.subject.size = crate::subjectcmds::size_from_settings();
        state.brush = crate::brush::Brush::kept();
        // The viewer's layout as last chosen (not for screenshots, which want
        // Wavy-Flo as it is: --layout asks for one).
        if shot.is_none() {
            state.panes = crate::panes::Panes::kept();
        }
        state.warp = crate::warp::Warp::kept();
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            state.media.use_proxies = crate::proxies::use_from_settings();
        }
        // Scripts/Startup: not for screenshots, which want Wavy-Flo as it is.
        if shot.is_some() {
            state.scripts.skip_startup();
        }
        if let Some(script) = run {
            state.scripts.run_file(&script);
        }
        state.font_picker.open_at_start = wavy_core::place::texts().iter().any(|a| a == "--open-font-list");
        // The tool in hand at the start (--tool pin), for a screenshot.
        let words: Vec<String> = wavy_core::place::texts();
        if let Some(name) = words.iter().position(|a| a == "--tool").and_then(|at| words.get(at + 1)) {
            let wanted = name.to_lowercase();
            if let Some((tool, _, _)) = crate::preview::Tool::ALL.iter().find(|(_, _, tip)| tip.to_lowercase().starts_with(&wanted)) {
                crate::preview::set_tool(&mut state, *tool);
            }
        }
        // The layer chosen (--select 3, as the timeline numbers them), for a
        // screenshot.
        if let Some(n) = words.iter().position(|a| a == "--select").and_then(|at| words.get(at + 1)).and_then(|n| n.parse::<usize>().ok()) {
            if n >= 1 && n <= state.scene.layers.len() {
                state.chosen = Some(n - 1);
            }
        }
        // The Graph Editor on the first animated layer (--graph), for a screenshot.
        if words.iter().any(|a| a == "--graph") {
            if let Some(i) = state.scene.layers.iter().position(|l| !crate::edit::animated_slots(l).is_empty()) {
                state.chosen = Some(i);
                state.timeline.graph = true;
            }
        }
        // The viewer's layout (--layout 4), for a screenshot; not kept.
        if let Some(layout) = words.iter().position(|a| a == "--layout").and_then(|at| words.get(at + 1)).and_then(|n| crate::panes::Layout::named(n)) {
            crate::panes::choose(&mut state, layout);
        }
        // The Speed Graph (--speed-graph), for a screenshot; not kept.
        if words.iter().any(|a| a == "--speed-graph") {
            state.timeline.graph_speed = true;
        }
        // Only these folds of the Text Animation's settings open (--folds wiggle,range),
        // for a screenshot; not kept.
        if let Some(names) = words.iter().position(|a| a == "--folds").and_then(|at| words.get(at + 1)) {
            for key in ["range", "in", "out", "color", "behavior", "handwriting", "scramble", "wiggle"] {
                state.text_anim.folds.insert(key, names.split(',').any(|n| n == key));
            }
        }
        // The Properties tab open (--properties-tab "Lens"), for a screenshot.
        if let Some(tab) = words.iter().position(|a| a == "--properties-tab").and_then(|at| words.get(at + 1)).and_then(|n| crate::properties::Tab::named(n)) {
            // What goes with the layer chosen first, so the tab asked for stays.
            crate::properties::follow(&mut state);
            state.drawers.properties.tab = tab;
            state.drawers.show("properties");
        }
        // One drawer of the Panels alone and open (--drawer character), for a
        // screenshot.
        if let Some(id) = words.iter().position(|a| a == "--drawer").and_then(|at| words.get(at + 1)) {
            state.drawers.only(id);
        }
        // That drawer (or Properties) this tall in points (--drawer-height 800), for a
        // screenshot; not kept.
        if let Some(height) = words.iter().position(|a| a == "--drawer-height").and_then(|at| words.get(at + 1)).and_then(|h| h.parse::<f32>().ok()) {
            let id = words.iter().position(|a| a == "--drawer").and_then(|at| words.get(at + 1)).map_or("properties", |id| id.as_str());
            state.drawers.set_height(id, height);
        }
        // Effect Setting on its own (--effect-setting), floated as the C++
        // floats its dock for a screenshot.
        if words.iter().any(|a| a == "--effect-setting") {
            let surface = dock.add_window(vec![Tab::Controls]);
            // As wide as --effect-setting-width says.
            let wide = words.iter().position(|a| a == "--effect-setting-width").and_then(|at| words.get(at + 1)).and_then(|w| w.parse::<f32>().ok()).unwrap_or(434.0);
            if let Some(window) = dock.get_window_state_mut(surface) {
                window.set_position(egui::pos2(8.0, 8.0)).set_size(egui::vec2(wide, 874.0));
            }
            crate::effectsetting::pick_last(&mut state);
        }
        // Main Settings open (--main-settings), for a screenshot.
        if words.iter().any(|a| a == "--main-settings") {
            state.dialogs.open_main_settings(&state.scene);
        }
        // 3D Model Settings open on the first model (--model-settings), for a
        // screenshot.
        if words.iter().any(|a| a == "--model-settings") {
            if let Some(li) = state.scene.layers.iter().position(|l| l.kind == "model") {
                state.chosen = Some(li);
                crate::modelcmds::open_settings(&mut state);
            }
        }
        // The rulers out (--rulers), for a screenshot; not kept.
        if words.iter().any(|a| a == "--rulers") {
            state.viewer.shows.rulers.rulers = true;
        }
        // The preview's resolution, 0 for Auto, else the Main's over that
        // (--preview-resolution 1), for measuring; not kept.
        if let Some(divisor) = words.iter().position(|a| a == "--preview-resolution").and_then(|at| words.get(at + 1)).and_then(|d| d.parse().ok()) {
            state.viewer.shows.resolution = divisor;
        }
        // Playing from the start (--play), for a screenshot.
        let play = words.iter().any(|a| a == "--play");
        let was = state.scene.frame;
        if play {
            // Those frames alone (--play-range 160-250).
            let range = words.iter().position(|a| a == "--play-range").and_then(|at| words.get(at + 1)).and_then(|r| r.split_once('-').map(|(a, b)| (a.parse(), b.parse())));
            if let Some((Ok(first), Ok(last))) = range {
                (state.scene.play_start, state.scene.play_end, state.scene.frame) = (first, last, f64::from(first));
            }
        }
        // As one plays who has worked elsewhere, clicks there and presses the
        // key: the playhead put there, or at the frame said last, so long after the
        // window is up, playing begun so long after that (--play-after
        // 3000,500,560); else at once.
        let after = words.iter().position(|a| a == "--play-after").and_then(|at| words.get(at + 1)).map(|t| t.split(',').map_while(|n| n.parse().ok()).collect::<Vec<u32>>());
        let begins = after.filter(|after| play && after.len() > 1).map(|after| {
            let there = std::mem::replace(&mut state.scene.frame, was);
            (Instant::now() + Duration::from_millis(after[0].into()), Duration::from_millis(after[1].into()), after.get(2).map_or(there, |&f| f.into()))
        });
        if play && begins.is_none() {
            state.toggle_play();
        }
        // The preview's frames drawn off the window's thread (a picture taken
        // of a still waits for each, so is drawn here).
        if shot.is_none() || play || crate::dragtimes::asked() {
            state.live.worker = crate::previewwork::Worker::start(cc.egui_ctx.clone(), &state.live.pictures, crate::previewwork::WORKERS);
        }
        let shot = shot.map(|path| Shot { path, frames: 0, asked: false, done: Arc::new(AtomicBool::new(false)), began: Instant::now(), wait });
        // Opened maximized, it still knows the size it goes back to.
        let window = crate::workspaces::last_window().filter(|_| shot.is_none());
        #[cfg(any(target_os = "ios", target_os = "android"))]
        wavy_script::dialogs::ask_lines_with(rfd::line);
        let touch = crate::touch::Face::new(&cc.egui_ctx, &mut state);
        WavyApp { touch, dock, maximized: None, small: None, state, shot, held_input: Vec::new(), played: crate::pacing::Played::asked(), play_log: crate::playback::Log::asked(), begins, drags: crate::dragtimes::Drags::asked(), titled: String::new(), out_of_sight: OutOfSight::default(), raised: false, window }
    }
}

/// maybeSave's question, Save, Discard or Cancel: the system's box with its Yes
/// and No named Save and Discard. Some(true) to save, None to keep the project.
#[cfg(windows)]
fn save_first() -> Option<bool> {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, MessageBoxW, SetDlgItemTextW, SetWindowsHookExW, UnhookWindowsHookEx, HCBT_ACTIVATE, IDNO, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TASKMODAL, MB_YESNOCANCEL, WH_CBT,
    };

    // Called as the box comes up, on this thread.
    unsafe extern "system" fn name_buttons(code: i32, window: WPARAM, detail: LPARAM) -> LRESULT {
        // SAFETY: the window being activated; one without these buttons is left.
        unsafe {
            if code == HCBT_ACTIVATE as i32 {
                let _ = SetDlgItemTextW(HWND(window.0 as *mut _), IDYES.0, w!("&Save"));
                let _ = SetDlgItemTextW(HWND(window.0 as *mut _), IDNO.0, w!("&Discard"));
            }
            CallNextHookEx(None, code, window, detail)
        }
    }

    // SAFETY: a hook on this thread alone, taken off once the box is closed.
    let answer = unsafe {
        let hook = SetWindowsHookExW(WH_CBT, Some(name_buttons), None, GetCurrentThreadId()).ok();
        let answer = MessageBoxW(None, w!("Save your project first?"), w!("Unsaved project"), MB_YESNOCANCEL | MB_ICONQUESTION | MB_TASKMODAL | MB_SETFOREGROUND);
        if let Some(hook) = hook {
            let _ = UnhookWindowsHookEx(hook);
        }
        answer
    };
    match answer {
        IDYES => Some(true),
        IDNO => Some(false),
        _ => None,
    }
}

#[cfg(not(windows))]
fn save_first() -> Option<bool> {
    match rfd::MessageDialog::new().set_title("Unsaved project").set_description("Save your project first?").set_buttons(rfd::MessageButtons::YesNoCancel).show() {
        rfd::MessageDialogResult::Yes => Some(true),
        rfd::MessageDialogResult::No => Some(false),
        _ => None,
    }
}

impl State {
    /// A State with a blank Main, for the tests.
    #[cfg(test)]
    pub fn for_tests() -> State {
        let mut s = State::blank();
        s.timeline.graph_speed = false;
        s
    }

    fn blank() -> State {
        let mut state = State {
            scene: Scene::default(),
            small: false,
            phone: Default::default(),
            path: None,
            dirty: false,
            chosen: None,
            picked: BTreeSet::new(),
            assets_picked: BTreeSet::new(),
            watch: Default::default(),
            proxies: Default::default(),
            cuts: Default::default(),
            bake: Default::default(),
            masks_tracing: Default::default(),
            record_motion: false,
            pose_pad: Default::default(),
            depth_pass: Default::default(),
            variations: Default::default(),
            recording: None,
            masks: Default::default(),
            paths: Default::default(),
            projecting: None,
            mask_box: Default::default(),
            feather_tool: Default::default(),
            keys: BTreeSet::new(),
            group: Wtf8::new(),
            playing: None,
            pace: Default::default(),
            timeline: timeline::View { graph_speed: crate::speedgraph::kept(), ..Default::default() },
            viewer: preview::View::default(),
            panes: Default::default(),
            status: String::new(),
            renderer: None,
            picture: None,
            shown_frame: None,
            pointer_info: None,
            drawers: Default::default(),
            statusbar: Default::default(),
            frame_ms: None,
            frame_on_card: false,
            ui_ms: 0.0,
            drawn: None,
            prerender: Default::default(),
            live: Default::default(),
            space_tap: None,
            failing_expressions: Default::default(),
            picking: None,
            pressing: None,
            changes: 0,
            roved: u64::MAX,
            draft: false,
            history: History::default(),
            clipboard: Vec::new(),
            effect_clipboard: Vec::new(),
            mask_clipboard: Vec::new(),
            copied_serial: None,
            effect_setting: Default::default(),
            key_clipboard: wavy_core::edit::KeyClipboard::default(),
            value_clipboard: None,
            expression_clipboard: None,
            expression_edit: None,
            control_choices: None,
            last_nudge: None,
            dialogs: dialogs::Dialogs::default(),
            last_edit: None,
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            media: crate::footage::Media::new(),
            #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
            media: crate::footage::Media::default(),
            autosave: None,
            scripts: crate::scripts::Scripts::default(),
            font_picker: crate::fontpick::Picker::default(),
            text_anim: crate::textanim::Panel::default(),
            window_asks: Vec::new(),
            open_tabs: Vec::new(),
            tabbed_panels: false,
            pointer_tab: None,
            front_tab: Tab::Timeline,
            carry: Default::default(),
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            queue: crate::queue::Queue::default(),
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            beats: None,
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            music: crate::musicops::Dialogs::default(),
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            tracker: crate::tracker::Tracker::default(),
            surface: Default::default(),
            subject: Default::default(),
            brush: Default::default(),
            warp: Default::default(),
            camsolve: Default::default(),
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            lyrics: None,
            ofx_press: None,
            ofx_seen: (0, Instant::now()),
            ofx_ready: false,
            sway: crate::sway::Pinning::default(),
            layer_dialog: None,
            model_dialog: None,
            packing: None,
            effect_editor: Default::default(),
            last_effect: None,
            help: Default::default(),
            crash_notice: None,
            recovery: None,
            leaving: false,
            project_settings: None,
            keymap: None,
            palette: None,
            finder: None,
            quick: None,
            gallery: None,
            keyassist: None,
            copied_curve: None,
            layer_window: None,
            marker_dialog: None,
            colour_ask: None,
            colour_set: None,
            colour_before: None,
            scatter_asked: Default::default(),
            repeat_asked: Default::default(),
            grid_settings: None,
            fonts_window: None,
            text_style: None,
            copy_frame: false,
            take_snapshot: false,
            snapshots_saving: Vec::new(),
            snapshots_held: Vec::new(),
            project: Default::default(),
        };
        // One store of layer pictures for the viewer's renderers: the window's,
        // the workers' and the pre-render's lanes'.
        let pictures = state.live.pictures.clone();
        state.prerender.share_pictures(&pictures);
        state
    }

    /// A project opened by the person: also at the head of Open Recent.
    pub(crate) fn open_noted(&mut self, path: PathBuf) {
        self.open(path.clone());
        if self.path.as_deref() == Some(path.as_path()) {
            crate::commands::note_recent(&path);
        }
    }

    pub fn open(&mut self, path: PathBuf) {
        let began = Instant::now();
        let text = match std::fs::read(&path) {
            Ok(text) => text,
            Err(e) => {
                self.status = format!("Could not read {}: {e}", path.display());
                return;
            }
        };
        match project::read_project(&text) {
            Ok(scene) => {
                self.status = format!(
                    "Opened {} -- {} layers, {}x{} at {} fps, {:.1} MB in {} ms",
                    path.display(),
                    scene.layers.len(),
                    scene.width,
                    scene.height,
                    scene.fps,
                    text.len() as f64 / 1e6,
                    began.elapsed().as_millis()
                );
                self.adopt(scene, Some(path));
            }
            Err(why) => self.status = format!("{} was not opened: {why}", path.display()),
        }
    }

    /// adoptScene: this Main in place of the one here, saved as `path`.
    pub fn adopt(&mut self, scene: Scene, path: Option<PathBuf>) {
        self.chosen = if scene.selected >= 0 { Some(scene.selected as usize) } else { None };
        self.scene = scene;
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        self.queue.set_items(crate::queue::items_from_json(&self.scene.render_queue));
        self.path = path;
        self.dirty = false;
        self.snapshots_held.clear();
        self.changes += 1;
        self.playing = None;
        self.picked.clear();
        self.keys.clear();
        self.group = Wtf8::new();
        self.history.clear();
        self.timeline = timeline::View { graph_speed: self.timeline.graph_speed, ..Default::default() };
        let opened = self.path.as_ref().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        self.scripts.notify("open", wavy_script::V::from(opened));
    }

    pub(crate) fn save_to(&mut self, path: PathBuf) {
        let began = Instant::now();
        let mut scene = self.scene.clone();
        scene.selected = self.chosen.map_or(-1, |c| c as i32);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            scene.render_queue = crate::queue::items_json(&self.queue.items);
        }
        let text = project::write_project(&scene, false);
        // Written beside it first and put in its place, so a failed write
        // never leaves half a project.
        let partial = path.with_extension("wavyflo.saving");
        let written = std::fs::write(&partial, &text).and_then(|_| std::fs::rename(&partial, &path));
        match written {
            Ok(()) => {
                self.status = format!("Saved {} ({:.1} MB in {} ms)", path.display(), text.len() as f64 / 1e6, began.elapsed().as_millis());
                self.scripts.notify("save", wavy_script::V::from(path.to_string_lossy().replace('\\', "/")));
                // Not in a test, which would leave its files in the person's list.
                #[cfg(not(test))]
                crate::commands::note_recent(&path);
                self.path = Some(path);
                self.dirty = false;
                if let Some(a) = self.autosave.as_mut() {
                    a.forget();
                }
            }
            Err(e) => {
                let _ = std::fs::remove_file(&partial);
                self.status = format!("Could not save {}: {e}", path.display());
            }
        }
    }

    pub(crate) fn open_dialog(&mut self) {
        if !self.let_go() {
            return;
        }
        if let Some(path) = rfd::FileDialog::new().add_filter("Wavy-Flo project", &["wavyflo"]).pick_file() {
            self.open_noted(path);
        }
    }

    pub(crate) fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.save_to(path),
            None => self.save_as(),
        }
    }

    pub(crate) fn save_as(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("Wavy-Flo project", &["wavyflo"]);
        if let Some(path) = &self.path {
            if let Some(name) = path.file_name() {
                dialog = dialog.set_file_name(name.to_string_lossy());
            }
        }
        if let Some(path) = dialog.save_file() {
            self.save_to(path);
        }
    }

    /// File > Import: pictures, footage, sound, Photoshop files.
    pub(crate) fn import_dialog(&mut self) {
        let mut pictures: Vec<&str> = wavy_media::images::import_image_suffixes();
        pictures.push("psd");
        let mut all = pictures.clone();
        all.extend(wavy_media::images::import_video_suffixes());
        all.extend(wavy_media::images::import_audio_suffixes());
        all.extend(wavy_render::model::SUFFIXES);
        all.extend(["json", "csv", "tsv"]);
        let picked = rfd::FileDialog::new()
            .set_title("Import media")
            .add_filter("Media", &all)
            .add_filter("Pictures", &pictures)
            .add_filter("Video", &wavy_media::images::import_video_suffixes())
            .add_filter("Audio", &wavy_media::images::import_audio_suffixes())
            .add_filter("3D models", &wavy_render::model::SUFFIXES)
            .add_filter("Data", &["json", "csv", "tsv"])
            .add_filter("All files", &["*"])
            .pick_files();
        if let Some(paths) = picked {
            crate::import::import_paths(self, &paths);
        }
    }

    /// Unsaved work about to be let go: saved first, let go, or kept (false).
    /// Show Layer Controls: the chosen layer's outline, handles, anchor and
    /// motion path in the viewer, or none of them; kept for the next start.
    pub(crate) fn toggle_layer_controls(&mut self) {
        self.viewer.shows.layer_box = !self.viewer.shows.layer_box;
        wavy_script::settings::app_set("preview", "layerBox", &wavy_script::V::from(self.viewer.shows.layer_box));
    }

    pub(crate) fn let_go(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        match save_first() {
            Some(true) => {
                self.save();
                !self.dirty
            }
            Some(false) => {
                if let Some(a) = self.autosave.as_mut() {
                    a.forget();
                }
                true
            }
            None => false,
        }
    }

    pub(crate) fn new_main(&mut self) {
        if !self.let_go() {
            return;
        }
        let autosave = self.autosave.take();
        let renderer = self.renderer.take();
        // The worker kept; what it has drawn is of the Main let go.
        let live = std::mem::take(&mut self.live);
        let scripts = std::mem::take(&mut self.scripts);
        let changes = self.changes + 1;
        let media = std::mem::take(&mut self.media);
        let font_picker = self.font_picker.carried_over();
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        let queue = std::mem::take(&mut self.queue);
        *self = State {
            status: "A new Main.".to_owned(),
            live,
            renderer,
            changes,
            autosave,
            scripts,
            font_picker,
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            queue,
            media,
            ..State::blank()
        };
        self.scripts.notify("new", wavy_script::V::Undef);
    }

    // ---- Changing the Main ------------------------------------------------------

    /// A change: the step Undo goes back to taken first.
    pub fn change<R>(&mut self, f: impl FnOnce(&mut Scene) -> R) -> R {
        self.history.checkpoint(&self.scene);
        let r = f(&mut self.scene);
        self.mark();
        r
    }

    /// The Main changed (its step already taken).
    pub fn mark(&mut self) {
        wavy_core::orientation::settle_all(&mut self.scene);
        self.dirty = true;
        self.changes += 1;
    }

    /// The Main as a drag has it so far (the step is taken when it ends).
    pub fn live(&mut self, scene: Scene) {
        self.scene = scene;
        self.changes += 1;
    }

    /// A field's change: the step taken at the first of a run of changes
    /// to it (a drag, a colour being picked), not at every one.
    pub fn continuous(&mut self, r: &egui::Response) {
        let now = Instant::now();
        let fresh = match self.last_edit {
            Some((id, at)) => id != r.id || now.duration_since(at) > Duration::from_millis(1200),
            None => true,
        };
        if r.drag_started() || (r.changed() && fresh && !r.dragged()) {
            self.history.checkpoint(&self.scene);
        }
        if r.changed() || r.dragged() {
            self.last_edit = Some((r.id, now));
        }
        if r.drag_stopped() {
            self.drop_unchanged_step();
        }
    }

    /// A step that turned out to change nothing taken back off.
    pub fn drop_unchanged_step(&mut self) {
        if self.history.top().is_some_and(|top| unchanged(top, &self.scene)) {
            self.history.drop_last();
        }
    }

    /// The layers a command works on: those picked, or the chosen one --
    /// never a locked one, and only those of the group being edited.
    pub fn targets(&self) -> Vec<usize> {
        let mut chosen: Vec<usize> = if self.picked.len() > 1 { self.picked.iter().copied().collect() } else { self.chosen.into_iter().collect() };
        chosen.retain(|&i| self.scene.layers.get(i).is_some_and(|l| !l.locked && l.group_id == self.group));
        chosen
    }

    /// A layer picked: alone, added or taken away (Ctrl), or the run to it (Shift).
    pub fn pick(&mut self, i: usize, modifiers: Modifiers) {
        if modifiers.command {
            if !self.picked.remove(&i) {
                self.picked.insert(i);
                if let Some(c) = self.chosen {
                    self.picked.insert(c);
                }
                self.chosen = Some(i);
            } else if self.chosen == Some(i) {
                self.chosen = self.picked.iter().next().copied();
            }
        } else if modifiers.shift {
            if let Some(c) = self.chosen {
                let (a, b) = (c.min(i), c.max(i));
                self.picked = (a..=b).filter(|&k| self.scene.layers[k].group_id == self.group).collect();
            }
            self.chosen = Some(i);
        } else {
            self.picked.clear();
            self.chosen = Some(i);
        }
        self.scene.selected = self.chosen.map_or(-1, |c| c as i32);
    }

    /// The picks kept to layers that are still there (after a script).
    pub fn settle_picks(&mut self) {
        let n = self.scene.layers.len();
        self.picked.retain(|&i| i < n);
        if self.chosen.is_some_and(|c| c >= n) {
            self.chosen = None;
        }
        self.keys.retain(|&(l, _, _)| l < n);
    }

    /// The Main's own record of the layer chosen, which each Undo step keeps.
    pub(crate) fn note_chosen(&mut self) {
        self.scene.selected = self.chosen.map_or(-1, |c| c as i32);
    }

    fn after_history(&mut self, layers_before: usize) {
        self.changes += 1;
        self.dirty = true;
        self.keys.clear();
        let n = self.scene.layers.len();
        self.picked.retain(|&i| i < n);
        // Chosen again as it was at that step; a locked layer never is.
        self.chosen = usize::try_from(self.scene.selected).ok().filter(|&i| self.scene.layers.get(i).is_some_and(|l| !l.locked));
        if layers_before != n || !self.chosen.is_some_and(|c| self.picked.contains(&c)) {
            self.picked.clear();
        }
    }

    pub fn undo(&mut self) {
        self.note_chosen();
        let layers = self.scene.layers.len();
        if self.history.undo(&mut self.scene) {
            self.after_history(layers);
            self.status = "Undone.".into();
        }
    }

    pub fn redo(&mut self) {
        self.note_chosen();
        let layers = self.scene.layers.len();
        if self.history.redo(&mut self.scene) {
            self.after_history(layers);
            self.status = "Redone.".into();
        }
    }

    /// The layers a layer command works on: those picked, or the chosen one.
    fn picked_layers(&self) -> Vec<usize> {
        let mut all: Vec<usize> = self.picked.iter().copied().chain(self.chosen).filter(|&i| i < self.scene.layers.len()).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Copy Effects: every effect of the chosen layer.
    pub fn copy_effects(&mut self) {
        self.copy_named_effects(&[]);
    }

    /// The chosen layer's effects `names` (every one with none named) copied,
    /// in place of whatever else was: false when there is nothing to copy.
    pub fn copy_named_effects(&mut self, names: &[String]) -> bool {
        let Some(i) = self.chosen.filter(|&i| i < self.scene.layers.len()) else { return false };
        let l = &self.scene.layers[i];
        let order = wavy_render::effects::effect_order(l);
        let copies = wavy_core::edit::copy_effects(l, names, &order);
        if copies.is_empty() {
            self.status = "This layer has no effects to copy.".into();
            return false;
        }
        self.status = if copies.len() == 1 { format!("Copied {}.", crate::effectsetting::title(&copies[0].name)) } else { format!("Copied {} effects.", copies.len()) };
        self.effect_clipboard = copies;
        self.copied_here();
        self.mask_clipboard.clear();
        self.clipboard.clear();
        self.key_clipboard = edit::KeyClipboard::default();
        self.value_clipboard = None;
        self.expression_clipboard = None;
        true
    }

    /// Paste Effects: onto every picked layer, as one step.
    pub fn paste_effects(&mut self) {
        if self.effect_clipboard.is_empty() {
            return;
        }
        let targets = self.targets();
        if targets.is_empty() {
            self.status = "Select a layer to paste the effects onto.".into();
            return;
        }
        let copies = self.effect_clipboard.clone();
        let (layers, skipped) = self.change(|scene| {
            let (mut layers, mut skipped) = (0, 0);
            for &i in &targets {
                let put = crate::effects::paste_copies(Arc::make_mut(&mut scene.layers[i]), &copies);
                skipped += copies.len() - put;
                layers += usize::from(put > 0);
            }
            (layers, skipped)
        });
        self.status = format!("Pasted {} effect{} onto {layers} layer{}.{}", copies.len(), if copies.len() == 1 { "" } else { "s" }, if layers == 1 { "" } else { "s" }, if skipped > 0 { " A Text Animation goes onto text layers only." } else { "" });
    }

    /// Layer > Group > Pre-compose: its dialog, named after the first free "Pre-comp".
    pub fn ask_precompose(&mut self) {
        if self.targets().is_empty() {
            self.status = "Select the layers to pre-compose.".into();
            return;
        }
        self.dialogs.precompose = Some((wavy_core::edit::free_group_name(&self.scene), false, false));
    }

    /// groupSelectedLayers: the picked layers put into a new group.
    pub fn group_layers(&mut self, name: &str, leave: bool, open: bool) {
        let targets = self.targets();
        let group = self.group.clone();
        let name = if name.trim().is_empty() { wavy_core::edit::free_group_name(&self.scene) } else { name.trim().to_string() };
        let made = self.change(|scene| wavy_core::edit::group_layers(scene, &targets, &group, &name, leave));
        if let Some(at) = made {
            self.chosen = Some(at);
            self.picked.clear();
            self.keys.clear();
            self.status = format!("Pre-composed into {name}.");
            if open {
                self.open_group(at);
            }
        }
    }

    /// openGroup: the group's layers in the Timeline, as a Main of their own.
    pub fn open_group(&mut self, i: usize) {
        // An instance shows its template's layers: those are opened.
        let i = if self.scene.layers.get(i).is_some_and(|l| wavy_core::essential::is_instance(l)) {
            match wavy_core::essential::template_index(&self.scene, i) {
                Some(t) => t,
                None => {
                    self.status = "Its template is gone: there is nothing to open.".into();
                    return;
                }
            }
        } else {
            i
        };
        let Some(l) = self.scene.layers.get(i).filter(|l| l.kind == "group") else { return };
        self.group = l.id.clone();
        let id = l.id.clone();
        self.chosen = self.scene.layers.iter().position(|c| c.group_id == id);
        self.picked.clear();
        self.keys.clear();
        self.timeline.graph = false;
        // The viewer shows the group alone now.
        self.changes += 1;
        self.status = "Opened the group in its own timeline.".into();
    }

    /// leaveGroup: back to the group (or the Main) it is in.
    pub fn leave_group(&mut self, to: Wtf8) {
        let from = self.group.clone();
        self.group = to;
        self.chosen = self.scene.layers.iter().position(|l| l.id == from);
        self.picked.clear();
        self.keys.clear();
        self.changes += 1;
    }

    /// The Label menu: a colour (None: the kind's own) for the picked layers.
    pub fn set_label(&mut self, colour: wavy_core::project::Color) {
        let targets = self.picked_layers();
        self.change(|scene| {
            for i in targets {
                Arc::make_mut(&mut scene.layers[i]).label_color = colour;
            }
        });
    }

    /// Select Label Group: every layer with the same label as this one.
    pub fn select_label_group(&mut self, i: usize) {
        let Some(l) = self.scene.layers.get(i) else { return };
        let (colour, kind) = (l.label_color, l.kind.clone());
        let same = |o: &Layer| if colour.valid { o.label_color == colour } else { !o.label_color.valid && o.kind == kind };
        self.picked = self.scene.layers.iter().enumerate().filter(|(_, o)| same(o)).map(|(k, _)| k).collect();
        self.chosen = self.picked.iter().next().copied();
    }

    /// The Blend Mode menu.
    pub fn set_blend(&mut self, mode: &str) {
        let targets = self.picked_layers();
        let mode = Wtf8::from(mode);
        self.change(|scene| {
            for i in targets {
                Arc::make_mut(&mut scene.layers[i]).blend_mode = mode.clone();
            }
        });
    }

    /// The Time menu's commands, on every picked video layer as one step.
    pub fn time_command(&mut self, what: &str) {
        let video: Vec<usize> = self.picked_layers().into_iter().filter(|&i| self.scene.layers[i].kind == "video").collect();
        if video.is_empty() {
            self.status = "Select a video layer to change its time.".into();
            return;
        }
        let (frame, fps) = (self.scene.frame, self.scene.fps);
        let what = what.to_string();
        self.change(|scene| {
            for &i in &video {
                let l = Arc::make_mut(&mut scene.layers[i]);
                match what.as_str() {
                    "freeze" => wavy_core::edit::freeze_at(l, frame, fps),
                    "hold" => wavy_core::edit::hold_from(l, frame, fps),
                    "last" => wavy_core::edit::freeze_on_last(l, fps),
                    "reverse" => wavy_core::edit::reverse_time(l, fps),
                    _ => {}
                }
            }
        });
        let count = if video.len() == 1 { "Layer".to_string() } else { format!("{} layers", video.len()) };
        self.status = match what.as_str() {
            "freeze" => format!("{count} frozen at frame {}.", frame.round()),
            "hold" => format!("{count} frozen from frame {} to the end.", frame.round()),
            "last" => format!("{count} frozen on the last frame."),
            _ => format!("{count} reversed in time."),
        };
    }

    /// The new layer of `kind`, chosen. (On a phone a text is written in at once: opened by two
    /// touches on what it says it takes a while.)
    pub fn add(&mut self, kind: &str) {
        let group = self.group.clone();
        if self.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
            self.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
            return;
        }
        if let Some(at) = self.change(|scene| edit::add_layer(scene, kind, &group)) {
            self.chosen = Some(at);
            self.picked.clear();
            self.keys.clear();
            if kind == "text" && self.small {
                crate::typing::start_over(self, at);
            }
        }
    }

    pub fn delete(&mut self) {
        if !self.keys.is_empty() {
            let keys: Vec<_> = self.keys.iter().copied().collect();
            self.change(|scene| edit::delete_keys(scene, &keys));
            self.keys.clear();
            return;
        }
        if crate::rowpicks::has_others(self) {
            crate::rowpicks::delete(self);
            return;
        }
        self.delete_layers();
    }

    /// The layers picked taken out of the Main.
    fn delete_layers(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        // A template among them leaves its instances one of their own.
        self.change(|scene| crate::essential::delete_layers(scene, &targets));
        self.chosen = None;
        self.picked.clear();
    }

    pub fn duplicate(&mut self) {
        if crate::rowpicks::duplicate_masks(self) || crate::rowpicks::duplicate_effects(self) {
            return;
        }
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let made = self.change(|scene| edit::duplicate_layers(scene, &targets));
        self.picked = made.iter().copied().collect();
        self.chosen = made.first().copied();
    }

    /// Copy: the picked keyframes, else the layers (copySelection). The
    /// newest copy is what Paste puts down.
    pub fn copied_here(&mut self) {
        self.copied_serial = Some(crate::clipboard::serial());
    }

    pub fn copy(&mut self) {
        if !self.keys.is_empty() {
            if let Some(clip) = edit::copy_keys(&self.scene, &self.keys, &|li, p, t| wavy_render::key_outline(&self.scene.layers[li], p, t)) {
                let n = clip.keys.len();
                self.key_clipboard = clip;
                self.copied_here();
                self.mask_clipboard.clear();
                self.clipboard.clear();
                self.effect_clipboard.clear();
                self.value_clipboard = None;
                self.expression_clipboard = None;
                self.status = format!("Copied {n} keyframe{}.", if n == 1 { "" } else { "s" });
            }
            return;
        }
        // Masks picked in the Timeline are copied whole, to paste onto other
        // layers; a property row picked gives its keys, or a still one its value.
        if crate::rowpicks::copy_masks(self) || crate::rowpicks::copy_effects(self) {
            return;
        }
        if let Some((li, props, name)) = crate::rowpicks::value_row(self) {
            let keys: Vec<(usize, usize, usize)> = props.iter().flat_map(|&p| (0..self.scene.layers[li].at(p).map_or(0, |c| c.keys.len())).map(move |k| (li, p, k))).collect();
            if keys.is_empty() {
                crate::propmenu::copy_value(self, li, &props, &name);
            } else {
                self.keys = keys.into_iter().collect();
                self.copy();
            }
            return;
        }
        self.copy_layers();
    }

    fn copy_layers(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let all = edit::layers_with_contents(&self.scene, &targets);
        self.clipboard = all.iter().map(|&i| (*self.scene.layers[i]).clone()).collect();
        self.copied_here();
        self.mask_clipboard.clear();
        self.key_clipboard = edit::KeyClipboard::default();
        self.value_clipboard = None;
        self.expression_clipboard = None;
        self.effect_clipboard.clear();
        self.status = format!("Copied {} layer{}.", targets.len(), if targets.len() == 1 { "" } else { "s" });
    }

    pub fn cut(&mut self) {
        // A property row picked: its keyframes, as Copy takes them.
        if self.keys.is_empty() {
            if let Some((li, props, _)) = crate::rowpicks::value_row(self) {
                let keys: Vec<(usize, usize, usize)> = props.iter().flat_map(|&p| (0..self.scene.layers[li].at(p).map_or(0, |c| c.keys.len())).map(move |k| (li, p, k))).collect();
                if keys.is_empty() {
                    self.status = "Nothing to cut: that property has no keyframes.".into();
                    return;
                }
                self.keys = keys.into_iter().collect();
            }
        }
        if !self.keys.is_empty() {
            self.copy();
            let n = self.key_clipboard.keys.len();
            self.delete();
            self.status = format!("Cut {n} keyframe{}.", if n == 1 { "" } else { "s" });
            return;
        }
        // Masks picked: copied whole, then taken off their layers.
        if crate::rowpicks::cut_masks(self) {
            return;
        }
        // Effects picked by their headings, the same.
        if crate::rowpicks::copy_effects(self) {
            crate::rowpicks::delete(self);
            self.status = "Cut the picked effects.".into();
            return;
        }
        self.mask_clipboard.clear();
        self.clipboard.clear();
        self.copy_layers();
        if !self.clipboard.is_empty() {
            self.delete_layers();
        }
    }

    pub fn paste(&mut self) {
        self.paste_at(false);
    }

    /// pasteSelection: keyframes copied from the playhead on (or where they
    /// were, `original`), onto the layers picked; layers copied above the
    /// chosen layer (or on top), with ids of their own, the earliest at the
    /// playhead (or where it was) and the rest keeping their distance.
    pub fn paste_at(&mut self, original: bool) {
        // Something another program copied after anything was copied here is
        // what was copied last.
        if !cfg!(test) && self.copied_serial != Some(crate::clipboard::serial()) && crate::pasteother::paste(self, &crate::clipboard::read(), None) {
            return;
        }
        // Only one clipboard holds anything: whatever was copied last.
        if !self.effect_clipboard.is_empty() {
            self.paste_effects();
            return;
        }
        if self.expression_clipboard.is_some() {
            crate::expressions::paste(self, None);
            return;
        }
        if self.value_clipboard.is_some() {
            crate::propmenu::paste_value_on_picked(self);
            return;
        }
        if !self.key_clipboard.keys.is_empty() {
            let mut targets = self.targets();
            if targets.is_empty() {
                targets.extend(self.chosen);
            }
            if targets.is_empty() {
                self.status = "Select a layer to paste keyframes onto.".into();
                return;
            }
            let clip = self.key_clipboard.clone();
            let from = if original { clip.first } else { self.scene.frame };
            // Outline keys go to the Path or Mask Path picked on their layer.
            let outlines: std::collections::HashMap<usize, Wtf8> = targets.iter().filter_map(|&li| crate::rowpicks::outline_curve(self, li).map(|c| (li, c))).collect();
            let (n, picked) = self.change(|scene| edit::paste_keys_onto(scene, &clip, &targets, from, None, &|li| outlines.get(&li).cloned()));
            self.keys = picked;
            self.status = format!("Pasted {n} keyframe{} at frame {}.", if n == 1 { "" } else { "s" }, from.round() as i64);
            return;
        }
        // Masks, when they were copied last: onto the selected layers.
        if !self.mask_clipboard.is_empty() && self.clipboard.is_empty() {
            crate::rowpicks::paste_masks(self);
            return;
        }
        if self.clipboard.is_empty() {
            return;
        }
        let mut parts = self.clipboard.clone();
        // The layers copied themselves, not what came along inside a copied group.
        let copied: std::collections::HashSet<Wtf8> = parts.iter().map(|l| l.id.clone()).collect();
        let own: Vec<bool> = parts.iter().map(|l| !copied.contains(&l.group_id)).collect();
        let top: Vec<bool> = parts.iter().zip(&own).map(|(l, &o)| o && !copied.contains(&l.structure_id)).collect();
        let earliest = parts.iter().zip(&top).filter(|(_, t)| **t).map(|(l, _)| l.start).fold(f64::MAX, f64::min);
        edit::renew_layer_ids(&mut parts);
        let shift = if original || earliest == f64::MAX { 0.0 } else { self.scene.frame - earliest };
        let group = self.group.clone();
        for (k, part) in parts.iter_mut().enumerate() {
            if own[k] {
                part.group_id = group.clone();
            }
            if top[k] {
                part.name = Wtf8::from(format!("{} Copy", part.name));
            }
            part.start += shift;
        }
        let at = self.chosen.unwrap_or(0).min(self.scene.layers.len());
        let count = parts.len();
        self.change(|scene| {
            for (k, part) in parts.into_iter().enumerate() {
                scene.layers.insert(at + k, Arc::new(part));
            }
        });
        self.picked = (at..at + count).collect();
        self.chosen = Some(at);
    }

    // ---- Picked keyframes and the Main's time ------------------------------------------

    /// One undo step for a run of nudges (nudgeCheckpoint).
    pub(crate) fn nudge_step(&mut self) {
        let now = Instant::now();
        if self.last_nudge.is_none_or(|t| now.duration_since(t) > Duration::from_millis(1200)) {
            self.history.checkpoint(&self.scene);
        }
        self.last_nudge = Some(now);
    }

    /// nudgeSelectedKeys: the picked keyframes `frames` later (earlier, below 0).
    pub fn nudge_keys(&mut self, frames: f64) {
        let mut next = self.scene.clone();
        match edit::nudge_keys(&mut next, &self.keys, frames) {
            Ok(picked) => {
                let n = self.keys.len();
                self.nudge_step();
                self.scene = next;
                self.keys = picked;
                self.mark();
                let steps = frames.abs() as i64;
                self.status = format!(
                    "Moved {n} keyframe{} {steps} frame{} {}.",
                    if n == 1 { "" } else { "s" },
                    if steps == 1 { "" } else { "s" },
                    if frames > 0.0 { "later" } else { "earlier" }
                );
            }
            Err(why) => self.status = why.into(),
        }
    }

    /// stretchKeysDialog.
    pub fn stretch_keys_dialog(&mut self) {
        if self.keys.len() < 2 {
            self.status = "Select at least 2 keyframes to stretch or shrink.".into();
            return;
        }
        self.dialogs.ask = Some(crate::dialogs::Ask::new(
            "Stretch / Shrink Keyframes",
            "Stretch factor in %: 200 makes the selected keyframes twice as far apart, 50 half as far.",
            "100",
            crate::dialogs::Then::StretchKeys,
        ));
    }

    pub fn stretch_keys(&mut self, percent: f64) {
        let mut next = self.scene.clone();
        match edit::stretch_keys(&mut next, &self.keys, percent / 100.0) {
            Some((n, picked)) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.keys = picked;
                self.mark();
                self.status = format!("Stretched {n} keyframe{} to {percent:.1}%", if n == 1 { "" } else { "s" });
            }
            None => self.status = "Those keyframes cannot be stretched so: another keyframe is in the way.".into(),
        }
    }

    /// The Wiggler (wiggleKeys): the picked keys' span filled with keys
    /// `frequency` a second, each up to `magnitude` off the line.
    pub fn wiggle_keys(&mut self, frequency: f64, magnitude: f64, smooth: bool) {
        let seed = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), std::time::SystemTime::now());
        let mut next = self.scene.clone();
        match edit::wiggle_keys(&mut next, &self.keys, frequency, magnitude, smooth, seed) {
            Ok(added) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.keys.clear();
                self.mark();
                self.status = format!("The Wiggler put in {added} keyframe{}.", if added == 1 { "" } else { "s" });
            }
            Err(why) => self.status = why.into(),
        }
    }

    /// The Smoother (smoothKeys): keys the curve does not need, within
    /// `tolerance`, taken out of the picked keys' span.
    pub fn smooth_keys(&mut self, tolerance: f64) {
        if self.keys.is_empty() {
            self.status = "Pick the keyframes of a property for the Smoother to thin out.".into();
            return;
        }
        let picks = self.keys.clone();
        let removed = self.change(|scene| edit::smooth_keys(scene, &picks, tolerance));
        self.keys.clear();
        self.status = format!("The Smoother took out {removed} keyframe{}.", if removed == 1 { "" } else { "s" });
    }

    /// Reverse Keyframes (Timeline::reverseKeys).
    pub fn reverse_keys(&mut self) {
        let mut next = self.scene.clone();
        match edit::reverse_keys(&mut next, &self.keys) {
            Some((turned, picked)) if turned > 0 => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.keys = picked;
                self.mark();
                self.status = format!("Keyframes reversed on {turned} {}.", if turned == 1 { "property" } else { "properties" });
            }
            _ => self.status = "Pick two or more keyframes of a property first.".into(),
        }
    }

    /// The layers whose keys J and K go to: those picked, else every one of
    /// the Main being edited.
    fn timing_layers(&self) -> Vec<usize> {
        let mut layers = self.targets();
        if layers.is_empty() {
            layers.extend(self.chosen.filter(|&c| c < self.scene.layers.len()));
        }
        if layers.is_empty() {
            layers = (0..self.scene.layers.len()).filter(|&i| self.scene.layers[i].group_id == self.group).collect();
        }
        layers
    }

    /// timeStretchDialog: for the picked layers, the first one's length shown.
    pub fn time_stretch_dialog(&mut self) {
        let targets = self.targets();
        let Some(&first) = targets.first() else {
            self.status = "Select a layer to stretch its time.".into();
            return;
        };
        self.dialogs.time_stretch = Some((100.0, 0, self.scene.layers[first].duration.max(1.0)));
    }

    /// The playhead to a frame, playing stopped.
    pub(crate) fn go_to(&mut self, frame: f64) {
        self.playing = None;
        self.scene.frame = frame.round().clamp(0.0, f64::from((self.scene.frames - 1).max(0)));
    }

    /// jumpToKeyframeOrMarker (J and K).
    pub fn jump(&mut self, direction: i32) {
        let layers = self.timing_layers();
        match edit::next_key_or_marker(&self.scene, &layers, direction) {
            Some(frame) => {
                self.go_to(frame);
                self.status = format!("Frame {}", self.scene.frame as i64);
            }
            None if edit::key_or_marker_frames(&self.scene, &layers).is_empty() => self.status = "No keyframes or markers to jump to.".into(),
            None => self.status = if direction > 0 { "At last keyframe / marker.".into() } else { "At first keyframe / marker.".into() },
        }
    }

    pub fn jump_marker(&mut self, direction: i32) {
        if let Some(frame) = edit::next_marker(&self.scene, direction) {
            self.go_to(frame);
        }
    }

    pub fn remove_markers(&mut self, beats_only: bool) {
        let mut next = self.scene.clone();
        if edit::remove_markers(&mut next, beats_only) {
            self.history.checkpoint(&self.scene);
            self.scene = next;
            self.mark();
        }
    }

    pub fn play_range_to_layers(&mut self) {
        let targets = self.targets();
        let mut next = self.scene.clone();
        match edit::play_range_to_layers(&mut next, &targets) {
            Ok((a, b)) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.mark();
                self.status = format!("Play Range: frames {a} to {b}");
            }
            Err(why) => self.status = why.into(),
        }
    }

    pub fn go_to_time_dialog(&mut self) {
        let now = self.scene.frame.round() as i64;
        self.dialogs.ask = Some(crate::dialogs::Ask::new(
            "Go to Time",
            &format!("Frame, timecode (h:m:s:f) or a step (+12, -1:00). Now at frame {now}."),
            &now.to_string(),
            crate::dialogs::Then::GoToTime,
        ));
    }

    pub fn go_to_time(&mut self, typed: &str) {
        match edit::typed_frame(typed, self.scene.fps, self.scene.frame.round()) {
            Some(frame) => self.go_to(frame),
            None => self.status = "Type a frame (120), a timecode (0:04:00) or a step (+12).".into(),
        }
    }

    /// The playhead to the Play Range's start or end (the Main's own without one).
    pub fn go_to_play_range(&mut self, end: bool) {
        let frame = if end { self.scene.play_last() } else { self.scene.play_first() };
        self.go_to(f64::from(frame));
    }

    pub fn clear_play_range(&mut self) {
        if self.scene.has_play_range() {
            self.change(|scene| {
                scene.play_start = -1;
                scene.play_end = -1;
            });
        }
    }

    /// liftPlayRange: Lift leaves the gap, Extract closes it.
    pub fn lift_play_range(&mut self, extract: bool) {
        let targets = self.targets();
        let mut next = self.scene.clone();
        match edit::lift_play_range(&mut next, &targets, &self.group, extract) {
            Ok(said) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.picked.clear();
                self.keys.clear();
                self.chosen = None;
                self.mark();
                self.status = said;
            }
            Err(why) => self.status = why,
        }
    }

    /// Trim Main to Play Range, or to Layers.
    pub fn trim_main(&mut self, to_layers: bool) {
        let mut next = self.scene.clone();
        let done = if to_layers { edit::trim_main_to_layers(&mut next) } else { edit::trim_main_to_play_range(&mut next) };
        match done {
            Ok(said) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.keys.clear();
                self.mark();
                self.status = said;
            }
            Err(why) => self.status = why,
        }
    }

    pub fn select_all(&mut self) {
        self.picked = (0..self.scene.layers.len()).filter(|&i| self.scene.layers[i].group_id == self.group).collect();
        self.chosen = self.picked.iter().next().copied();
    }

    pub fn deselect(&mut self) {
        self.picked.clear();
        self.keys.clear();
        self.chosen = None;
    }

    pub(crate) fn split(&mut self) {
        let frame = self.scene.frame;
        let mut cutting: Vec<usize> = self.targets().into_iter().filter(|&i| {
            let l = &self.scene.layers[i];
            frame > l.start && frame < l.start + l.duration
        }).collect();
        if cutting.is_empty() {
            self.status = "Nothing to split: put the playhead inside the selected layer first".into();
            return;
        }
        cutting.sort_unstable_by(|a, b| b.cmp(a));
        let tail = self.change(|scene| cutting.iter().filter_map(|&i| edit::split_layer(scene, i, frame)).last());
        self.picked.clear();
        if tail.is_some() {
            self.chosen = tail;
        }
    }

    pub(crate) fn trim(&mut self, in_point: bool) {
        let targets = self.targets();
        self.history.checkpoint(&self.scene);
        if edit::trim_to_playhead(&mut self.scene, &targets, in_point) {
            self.mark();
        } else {
            self.history.drop_last();
            self.status = "Nothing to trim: put the playhead inside the selected layer first".into();
        }
    }

    pub(crate) fn move_to(&mut self, in_point: bool) {
        let targets = self.targets();
        self.history.checkpoint(&self.scene);
        if edit::move_to_playhead(&mut self.scene, &targets, in_point) {
            self.mark();
        } else {
            self.history.drop_last();
        }
    }

    /// Arrange: the chosen layer up or down the stack, or to its top or bottom.
    pub(crate) fn arrange(&mut self, how: i32) {
        let Some(i) = self.chosen.filter(|&i| i < self.scene.layers.len()) else { return };
        let n = self.scene.layers.len();
        let to = match how {
            -2 => 0,
            -1 => i.saturating_sub(1),
            1 => (i + 2).min(n),
            _ => n,
        };
        if to == i || to == i + 1 {
            return;
        }
        let at = self.change(|scene| edit::move_layer(scene, i, to));
        self.chosen = Some(at);
        self.picked.clear();
    }

    /// Easy Ease and the interpolations, on the picked keys.
    pub(crate) fn ease(&mut self, kind: u32) {
        if self.keys.is_empty() {
            self.status = "Pick keyframes in the timeline first.".into();
            return;
        }
        let picked: Vec<_> = self.keys.iter().copied().collect();
        self.history.checkpoint(&self.scene);
        if edit::ease_keys(&mut self.scene, &picked, kind) {
            self.mark();
        } else {
            self.history.drop_last();
        }
    }

    pub(crate) fn toggle_hold(&mut self) {
        let picked: Vec<_> = self.keys.iter().copied().collect();
        if picked.is_empty() {
            return;
        }
        self.history.checkpoint(&self.scene);
        if edit::toggle_hold(&mut self.scene, &picked) {
            self.mark();
        } else {
            self.history.drop_last();
        }
    }

    pub(crate) fn add_marker(&mut self) {
        self.history.checkpoint(&self.scene);
        if edit::add_marker(&mut self.scene) {
            self.mark();
            self.status = "Marker added.".into();
        } else {
            self.history.drop_last();
            self.status = "There is a marker here already.".into();
        }
    }

    pub(crate) fn set_play_range(&mut self, start: bool) {
        self.change(|scene| edit::set_play_range(scene, start));
        self.status = if self.scene.has_play_range() {
            format!("Play Range: frames {} to {}", self.scene.play_start, self.scene.play_end)
        } else {
            "Play Range cleared".into()
        };
    }

    // ---- Time -------------------------------------------------------------------

    /// View > Preview Audio Only: the sound from the playhead with the picture
    /// held; pressed again (or Space) it stops.
    pub fn preview_audio_only(&mut self) {
        if self.playing.is_some() {
            self.playing = None;
            self.viewer.audio_only = false;
            return;
        }
        self.viewer.audio_only = true;
        self.playing = Some((Instant::now(), self.scene.frame));
        self.status = "Preview Audio Only: the sound plays from the playhead and the picture holds. Space stops it.".into();
    }

    pub(crate) fn toggle_play(&mut self) {
        self.viewer.audio_only = false;
        self.playing = match self.playing {
            Some(_) => None,
            None => {
                // Played once and at its end: from the start again.
                let (first, last) = (f64::from(self.scene.play_first()), f64::from(self.scene.play_last()));
                if self.viewer.shows.play_once && self.scene.frame >= last {
                    self.scene.frame = first;
                }
                self.pace.begin();
                Some((Instant::now(), self.scene.frame))
            }
        };
    }

    pub(crate) fn step(&mut self, by: f64) {
        self.playing = None;
        self.scene.frame = (self.scene.frame + by).clamp(0.0, f64::from(self.scene.frames - 1)).round();
    }

    fn title(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        format!("Wavy-Flo -- {name}{}", if self.dirty { " *" } else { "" })
    }

    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub(crate) fn open_render(&mut self) {
        if self.dialogs.rendering.is_some() {
            return;
        }
        let settings = crate::export::RenderSettings { ffmpeg_path: crate::export::export_ffmpeg(), ..crate::export::last_settings() };
        self.dialogs.render = Some(settings);
    }
}

/// The keys: the menus' own (menus.rs), then those no menu has -- tools, the
/// playhead, a name being typed in place.
fn shortcuts(ctx: &egui::Context, s: &mut State) {
    // While the shortcuts are being set, none of them runs -- nor while the
    // box about a crash is up.
    if s.keymap.is_some() || s.crash_notice.is_some() || s.recovery.is_some() {
        return;
    }
    // Keys the person moved, read as the ones they stand for.
    crate::keymap::translate(ctx);
    crate::quickeffects::keys(ctx);
    // Tap Timing has Space and Backspace while it is open, and the rest wait.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    if crate::lyricsui::tap_keys(ctx, s) {
        return;
    }
    // A modal dialog up: the keys are its own, and nothing is dropped on the
    // window behind it.
    if crate::modal::open(ctx) {
        return;
    }
    // The effect editor's text has the keyboard: Ctrl+S saves the effect.
    if crate::effecteditor::keys(ctx, s) {
        return;
    }
    // A clicked Text Animation heading's Delete, before Delete takes the layer away.
    crate::textanim::keys(ctx, s);
    // A path being drawn comes first: Backspace, Delete and Ctrl+Z take back
    // its last point, Enter leaves it open, Escape lets it go -- before any of
    // them takes away a layer or an earlier step.
    if !ctx.egui_wants_keyboard_input() && s.viewer.path.is_some() {
        crate::pen::keys(ctx, s);
    }
    // The Project panel's Delete, likewise before the layer's.
    crate::projectpanel::keys(ctx, s);
    // Effect Setting's Delete, Ctrl+C and Ctrl+X on the effect picked, likewise.
    crate::effectsetting::keys(ctx, s);
    // The Pin tool's Delete and Esc, before Delete takes the layer away.
    crate::sway::keys(ctx, s);
    // A chosen mask point's Delete and Esc, before Delete takes the layer away.
    crate::maskbox::keys(ctx, s);
    crate::maskedit::keys(ctx, s);
    // A path's chosen points likewise: Delete, Esc, Ctrl+A and the arrows.
    crate::pathedit::keys(ctx, s);
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| crate::keymap::pressed(i, m, k));
    // Files dropped on the window come in as Import brings them.
    let (packages, dropped): (Vec<PathBuf>, Vec<PathBuf>) = ctx
        .input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>())
        .into_iter()
        .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wfext")));
    // An extension package is put in (asked first); the rest come in.
    for package in &packages {
        crate::scripts::install_extension(s, package);
    }
    if !dropped.is_empty() {
        let on_timeline = crate::timeline::system_pointer(ctx).is_some_and(|at| crate::timeline::drop_media(s, &dropped, at));
        if !on_timeline {
            crate::import::import_paths(s, &dropped);
        }
    }
    let typing = ctx.egui_wants_keyboard_input();
    // Escape deselects, and is left for whatever window is open to see too.
    // (egui lets a field's focus go on Escape before this runs.)
    if !typing && s.viewer.typing.is_none() && s.palette.is_none() && s.finder.is_none() && !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(Key::Escape)) {
        // The points of a solved camera chosen in the viewer go first.
        if !crate::camerasolve::escape(s) {
            s.deselect();
        }
    }
    crate::typing::keys(ctx, s);
    crate::menus::keys(ctx, s);
    // Fields take their own keys.
    if typing {
        return;
    }
    let cmd = Modifiers::COMMAND;
    // Ctrl+T: the Type tool.
    if pressed(cmd, Key::T) {
        // With a mask chosen under the Select tool, its Mask Transform Box instead.
        if !(s.viewer.tool == crate::preview::Tool::Select && crate::maskbox::open(s, true, Vec::new())) {
            // Pressed again, the Vertical Type tool, and back, as After Effects goes.
            use crate::preview::Tool;
            let next = if s.viewer.tool == Tool::Text { Tool::VText } else { Tool::Text };
            crate::preview::set_tool(s, next);
        }
    }
    // The viewer's tools, by After Effects' keys; Q goes round the shapes.
    use crate::preview::{set_tool, Tool};
    if pressed(Modifiers::ALT, Key::W) {
        set_tool(s, Tool::Subject);
    }
    // Ctrl+B takes up the Brush; again, the Clone Stamp, the Eraser, the
    // Warp Brush, and round again.
    if pressed(cmd, Key::B) {
        set_tool(s, match s.viewer.tool {
            Tool::Brush => Tool::Clone,
            Tool::Clone => Tool::Eraser,
            Tool::Eraser => Tool::Warp,
            _ => Tool::Brush,
        });
    }
    for (key, tool) in [(Key::V, Tool::Select), (Key::H, Tool::Hand), (Key::Z, Tool::Zoom), (Key::W, Tool::Rotate), (Key::Y, Tool::Anchor), (Key::D, Tool::Pin), (Key::C, Tool::Camera)] {
        if pressed(Modifiers::NONE, key) {
            set_tool(s, tool);
        }
    }
    // G takes up the Pen; pressed again, the Feather Point tool, and again the Pen.
    if pressed(Modifiers::NONE, Key::G) {
        set_tool(s, if s.viewer.tool == Tool::Pen { Tool::FeatherPoint } else { Tool::Pen });
    }
    if pressed(Modifiers::NONE, Key::Q) {
        let next = match s.viewer.tool {
            Tool::Rect => Tool::Circle,
            Tool::Circle => Tool::Polygon,
            Tool::Polygon => Tool::Star,
            _ => Tool::Rect,
        };
        set_tool(s, next);
    }
    // = and + closer, - further, ; between a frame's detail and the whole Main.
    for (key, factor) in [(Key::Equals, 1.5), (Key::Plus, 1.5), (Key::Minus, 1.0 / 1.5)] {
        if pressed(Modifiers::NONE, key) {
            crate::timeline::zoom_time(s, factor);
        }
    }
    if pressed(Modifiers::NONE, Key::Semicolon) {
        crate::timeline::zoom_frames_or_all(s);
    }
    // The number keys pick a layer by its number.
    for (digit, key) in [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().enumerate() {
        if pressed(Modifiers::NONE, key) {
            crate::timeline::pick_by_number(s, digit);
        }
    }
    // After Effects' reveal keys: P S R T A L show one property, U what is
    // animated (UU what was changed), E the effects (EE expressions), M the
    // mask paths (MM every mask setting), F their feathers, TT their
    // opacities; with Shift one is added to what shows.
    {
        use crate::timelinerows::{EFFECTS_ONLY, MASK_FEATHERS, MASK_PATHS};
        use wavy_core::project::slot;
        let reveals = [
            (Key::P, slot::POSITION_X as i32),
            (Key::S, slot::SCALE_X as i32),
            (Key::R, slot::ROTATION as i32),
            (Key::T, slot::OPACITY as i32),
            (Key::A, slot::ANCHOR_X as i32),
            (Key::L, slot::AUDIO_LEVELS as i32),
            (Key::U, -2),
            (Key::E, EFFECTS_ONLY),
            (Key::M, MASK_PATHS),
            (Key::F, MASK_FEATHERS),
        ];
        for (key, property) in reveals {
            // The Graph Editor's own F fits its view.
            if key == Key::F && s.timeline.graph {
                continue;
            }
            let add = pressed(Modifiers::SHIFT, key);
            if add || pressed(Modifiers::NONE, key) {
                crate::timeline::reveal(s, property, add);
            }
        }
    }
    if pressed(Modifiers::NONE, Key::Enter) {
        if let Some(i) = s.chosen.filter(|&i| i < s.scene.layers.len()) {
            s.timeline.renaming = Some((i, s.scene.layers[i].name.to_string()));
        }
    }
    space_taps(ctx, s);
    // The arrows move the selected layers a pixel (ten with Shift) while the
    // viewer is worked in; Left and Right step the playhead otherwise.
    if s.viewer.focused && s.chosen.is_some() && s.viewer.path.is_none() && s.viewer.typing.is_none() && !s.viewer.dragging() {
        for (key, x, y) in [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)] {
            for (m, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
                if pressed(m, key) {
                    s.nudge_layers(x * far, y * far);
                }
            }
        }
    }
    for (key, by) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
        if pressed(Modifiers::NONE, key) {
            s.step(by);
        }
    }
    if pressed(Modifiers::NONE, Key::Home) {
        s.step(-1e9);
    }
    if pressed(Modifiers::NONE, Key::End) {
        s.step(1e9);
    }
    // PageUp goes on a frame, PageDown back; ten with Shift.
    for (m, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
        if pressed(m, Key::PageUp) {
            s.step(far);
        }
        if pressed(m, Key::PageDown) {
            s.step(-far);
        }
    }
    if pressed(cmd, Key::ArrowRight) {
        s.step(1.0);
    }
    if pressed(cmd, Key::ArrowLeft) {
        s.step(-1.0);
    }
}

/// Space held is the Hand for a while (the viewer's); a quick tap alone plays
/// or stops.
fn space_taps(ctx: &egui::Context, s: &mut State) {
    let events: Vec<(bool, bool)> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key { key: Key::Space, pressed, repeat, modifiers, .. } if modifiers.is_none() => Some((*pressed, *repeat)),
                _ => None,
            })
            .collect()
    });
    for (down, repeat) in events {
        if down && !repeat {
            s.space_tap = Some(Instant::now());
        } else if !down && s.space_tap.take().is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            s.toggle_play();
        }
    }
    // A press while it is held was a pan, not a tap.
    if ctx.input(|i| i.pointer.any_pressed()) {
        s.space_tap = None;
    }
    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space));
}

impl eframe::App for WavyApp {
    /// The OpenFX plug-ins told to let go as the program closes; an update
    /// downloaded and ready put in as it goes.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        wavy_ofx::unload_all();
        // (An iPad and Android say no more before they end the program.)
        #[cfg(any(target_os = "ios", target_os = "android"))]
        if let Some(a) = self.state.autosave.as_mut().filter(|_| self.state.dirty) {
            a.now(&self.state.scene, self.state.path.as_deref());
        }
        self.play_log.write();
        // The panels and the window as they are, for the next start.
        if self.shot.is_none() {
            if let Some((was, _)) = self.maximized.take() {
                self.dock = was;
            }
            if let Some((_, was)) = self.small.take() {
                self.dock = was;
            }
            crate::workspaces::keep_last(&self.dock, &self.state.drawers, &self.state.carry.windows, self.state.tabbed_panels, self.window);
        }
        crate::help::install_on_exit(&mut self.state);
    }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn slims(&mut self) {
        crate::filetools::let_go(&mut self.state);
        // (What nobody needed since it was last asked, and then the rest.)
        wavy_sdk::memory::sweep();
        wavy_sdk::memory::sweep();
        wavy_gpu::slims();
    }

    /// The input as egui gets it: a release after what led to it, and a typed
    /// number's Escape left to the number.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Left for another program, it plays for nobody.
        #[cfg(any(target_os = "ios", target_os = "android"))]
        if !raw.focused {
            self.state.playing = None;
        }
        self.played.step(ctx, raw);
        if let Some(face) = &mut self.touch {
            face.hear(ctx, raw);
        }
        crate::pacing::pace(&mut self.held_input, raw);
        crate::params::keep_escape(ctx, raw);
        crate::modal::popup_escape(ctx, raw);
    }

    /// All that is asked of it while the window cannot be seen, minimized or covered: a
    /// whole pass now and then.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // (Playing, often enough for the sound and the end of the range.)
        let every = Duration::from_millis(if self.state.playing.is_some() { 100 } else { 1000 });
        for command in self.out_of_sight.asks(ctx, every, Instant::now()) {
            ctx.send_viewport_cmd(command);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        let _pass = crate::boxes::Pass::begins();
        let ctx = ui.ctx().clone();
        if !self.held_input.is_empty() {
            ctx.request_repaint();
        }
        let began = Instant::now();
        // Text is set for the screen it is made on, as Qt sets it.
        wavy_render::set_screen_scale(ctx.native_pixels_per_point().unwrap_or(1.0));
        let s = &mut self.state;
        s.note_chosen();
        crate::scripts::frame(&ctx, s);
        crate::scripts::dock_new_panels(s, &mut self.dock);
        // The shortcuts' dialog before the shortcuts: a key typed into it is
        // its own.
        crate::keymap::frame(&ctx, s);
        crate::carry::keys(&ctx, s);
        shortcuts(&ctx, s);
        crate::playback::advance(s);
        self.drags.step(&ctx, s);
        crate::record::tick(s);
        crate::posepad::frame(&ctx, s);
        crate::depthpass::frame(&ctx, s);
        crate::variations::frame(&ctx, s);
        crate::commands::watch_footage(&ctx, s);
        crate::proxies::frame(&ctx, s);
        crate::findcuts::frame(&ctx, s);
        crate::projectcmds::frame(&ctx, s);
        crate::bake::frame(&ctx, s);
        crate::tracemasks::frame(&ctx, s);
        crate::pulse::listen(s.playing.is_some(), &ctx);
        let busy = s.playing.is_some() || s.timeline.drag.is_some() || s.viewer.drag.is_some();
        if let Some(a) = s.autosave.as_mut() {
            a.tick(&s.scene, s.path.as_deref(), s.dirty, busy);
        }
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        s.media.sync_sound(&ctx, &s.scene, s.playing.filter(|_| !s.pace.behind));
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        if s.media.rest_scrub() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        // (Told only where it is another: a window told something draws itself
        // again, and told that at every pass it drew itself for ever, a quarter
        // of a core with nobody at it.)
        let title = s.title();
        if self.titled != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.titled = title;
        }
        // Memory that lies ready goes back a moment after the last of the drawing.
        if wavy_sdk::memory::lying() > 0 {
            wavy_sdk::memory::sweep_in_time();
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        // What is only looked at in passing (the autosave, a render's end).
        let seen = ctx.input(|i| i.viewport().visible()) != Some(false);
        ctx.request_repaint_after(Duration::from_millis(if seen { 250 } else { 1000 }));

        self.window = crate::workspaces::window_now(&ctx, self.window);
        // On a phone the panels lie as there is room for them there, and as they were again
        // where there is more.
        let lying = self.touch.as_ref().and_then(|face| crate::touch::small::lying(ctx.content_rect().size() * face.enlarged(&ctx)));
        if self.small.as_ref().map(|s| s.0) != lying {
            if let Some((was, _)) = self.maximized.take() {
                self.dock = was;
            }
            let (turned, was) = match self.small.take() {
                Some((_, was)) => (Some(std::mem::replace(&mut self.dock, DockState::new(Vec::new()))), was),
                None => (None, std::mem::replace(&mut self.dock, DockState::new(Vec::new()))),
            };
            match lying {
                Some(lying) => {
                    self.dock = crate::touch::small::panels(lying, turned.as_ref());
                    self.small = Some((lying, was));
                    s.phone.anew();
                }
                None => self.dock = was,
            }
        }
        let small = self.small.is_some();
        s.small = small;
        crate::touch::small::set(small);
        // There what is in a menu is as high as a finger needs it: menus are drawn as the
        // context says, the panels as it said when the window's own part was begun.
        let high = ctx.global_style().spacing.interact_size.y;
        if small {
            ctx.global_style_mut(|style| style.spacing.interact_size.y = crate::touch::small::ENTRY);
        }
        s.phone.open = small.then(|| crate::touch::small::open(&self.dock)).flatten();
        s.open_tabs = self.dock.iter_all_tabs().map(|(_, t)| *t).collect();
        if self.maximized.is_none() {
            s.drawers.note_docked(&s.open_tabs);
        }
        crate::drawers::tend(s);
        s.window_asks.extend(s.drawers.take_front().map(WindowAsk::Show));
        // For a finger, a page of its own, unless the panels are what it asked for.
        let covered = self.touch.as_mut().is_some_and(|face| face.show(ui, s));
        // Behind a modal dialog the window takes no keys, nor clicks.
        crate::modal::behind(&ctx, || {
            if covered {
                return;
            }
            // (Neither on a phone: touch/phone.rs has what is in them.)
            if small {
                return;
            }
            egui::Panel::top("menus").frame(egui::Frame::new().fill(theme::WINDOW()).inner_margin(theme::pick(egui::Margin::symmetric(3, 1), egui::Margin::symmetric(6, 3)))).show(ui, |ui| crate::menus::bar(ui, s));
            egui::Panel::top("tools").frame(egui::Frame::new().fill(theme::two(0x18181B, 0x333333)).inner_margin(theme::pick(egui::Margin { left: 6, right: 6, top: 4, bottom: 4 }, egui::Margin { left: 4, right: 4, top: 5, bottom: 1 }))).show(ui, |ui| toolbar::show(ui, s));
        });
        // What the Window menu asked of the panels.
        for ask in std::mem::take(&mut s.window_asks) {
            // The panels as they were before one was maximized, put back
            // before any other ask changes them (the layout it was, until then).
            if let Some((was, _)) = self.maximized.take_if(|_| ask != WindowAsk::Maximize) {
                self.dock = was;
            }
            // (An arrangement asked for on a small screen is the one for where there is room.)
            if matches!(ask, WindowAsk::Reset | WindowAsk::Workspace(_) | WindowAsk::Saved(..)) {
                if let Some((_, was)) = self.small.take() {
                    self.dock = was;
                }
            }
            // On a phone there is one panel beside the picture: any that is asked for is that
            // one, wherever it was to lie, and none is put away.
            if self.small.is_some() {
                match ask {
                    WindowAsk::Show(tab) | WindowAsk::Float(tab) | WindowAsk::Dock(tab) => {
                        crate::touch::small::bring(&mut self.dock, tab);
                        continue;
                    }
                    WindowAsk::Close(Tab::Script(_) | Tab::Console) => {}
                    WindowAsk::Close(_) => continue,
                    _ => {}
                }
            }
            match ask {
                WindowAsk::Reset => {
                    s.tabbed_panels = false;
                    self.dock = standard_panels();
                    s.drawers.arrange(&[], &[]);
                }
                WindowAsk::Workspace(tabs) => {
                    s.tabbed_panels = tabs;
                    self.dock = if tabs { tabbed_panels() } else { standard_panels() };
                    s.drawers.arrange(&[], &[]);
                    s.status = if tabs { "Standard (Tabbed Panels): the Panels and Effect Setting are tabs of one column.".into() } else { "Essentials (Stacked Panels): the panels as Wavy-Flo starts with them.".into() };
                }
                WindowAsk::Saved(layout, name) => match crate::workspaces::read(&layout) {
                    Some(kept) => {
                        s.tabbed_panels = false;
                        self.dock = kept.dock;
                        s.drawers.arrange(&kept.order, &kept.away);
                        s.status = format!("Workspace \"{name}\".");
                    }
                    None => s.status = format!("Workspace \"{name}\" could not be read."),
                },
                WindowAsk::SaveAs(name) => {
                    crate::workspaces::save(&self.dock, &s.drawers, &s.carry.windows, &name);
                    s.status = format!("The panels as they are saved as \"{name}\" (Window > Workspaces > My Workspaces).");
                }
                WindowAsk::Maximize => match self.maximized.take() {
                    Some((was, _)) => self.dock = was,
                    None => {
                        // The panel under the pointer; else the one last
                        // typed in or pointed at; else the Preview.
                        let tab = s.pointer_tab.filter(|t| self.dock.find_tab(t).is_some()).unwrap_or(Tab::Preview);
                        let title = plain_name(s, tab);
                        let mut filled = DockState::new(vec![tab]);
                        filled.main_surface_mut()[NodeIndex::root()].set_tab_bar_hidden(true);
                        let was = std::mem::replace(&mut self.dock, filled);
                        self.maximized = Some((was, tab));
                        s.status = format!("{title} fills the window. ` again puts the panels back.");
                    }
                },
                WindowAsk::Show(tab) => match self.dock.find_tab(&tab) {
                    Some(at) => {
                        let _ = self.dock.set_active_tab(at);
                    }
                    None => crate::carry::home(&mut self.dock, tab),
                },
                WindowAsk::Leave => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                WindowAsk::Float(tab) => {
                    let area = ctx.content_rect();
                    let rect = egui::Rect::from_center_size(area.center(), crate::carry::size_of(s, &self.dock, tab, area.shrink(40.0)));
                    crate::carry::put(&mut self.dock, &mut s.drawers, tab, crate::carry::Place::Float(rect));
                    s.front_tab = tab;
                }
                WindowAsk::Dock(tab) => match tab {
                    Tab::Drawer(k) => {
                        if let Some(at) = self.dock.find_tab(&tab) {
                            self.dock.remove_tab(at);
                        }
                        s.drawers.put_back(k as usize);
                        if self.dock.find_tab(&Tab::Panels).is_none() {
                            crate::carry::home(&mut self.dock, Tab::Panels);
                        }
                    }
                    _ => crate::carry::home(&mut self.dock, tab),
                },
                WindowAsk::Close(tab) => {
                    if let Some(at) = self.dock.find_tab(&tab) {
                        self.dock.remove_tab(at);
                        closed(s, tab);
                    }
                }
            }
        }
        crate::modal::behind(&ctx, || {
            // (No room for it on a phone.)
            if !covered && !small {
                egui::Panel::bottom("status").exact_size(theme::pick(26.0, 32.0)).frame(egui::Frame::new().fill(theme::two(0x1E1E1E, 0x3B3B3B)).inner_margin(egui::Margin::symmetric(6, 0))).show(ui, |ui| crate::statusbar::show(ui, s));
            }
        });
        match s.crash_notice.as_mut() {
            Some(notice) => {
                if notice.show(&ctx) {
                    s.crash_notice = None;
                }
            }
            None => crate::autosave::show_recovery(&ctx, s),
        }
        crate::modal::behind(&ctx, || {
            if covered {
                return;
            }
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::SPLITTER()).inner_margin(theme::pick(2, 0))).show(ui, |ui| {
                if let (Some((lying, _)), None) = (&self.small, &self.maximized) {
                    let unit = crate::touch::phone::unit(&ctx);
                    crate::touch::phone::share(s, &mut self.dock, *lying, ui.available_size(), unit);
                }
                docks(ui, s, &mut self.dock, self.maximized.is_some());
            });
        });
        s.ui_ms = began.elapsed().as_secs_f64() * 1000.0;
        // (Dialogs are to be seen whole.)
        if small {
            ctx.global_style_mut(|style| style.spacing.interact_size.y = crate::touch::small::FIELD);
        }
        dialogs::show(&ctx, s);
        crate::menus::palette_window(&ctx, s);
        crate::quickeffects::frame(&ctx, s);
        crate::gallery::frame(&ctx, s);
        crate::menus::finder_window(&ctx, s);
        crate::keyassist::windows(&ctx, s);
        crate::layertools::windows(&ctx, s);
        crate::markers::dialog(&ctx, s);
        crate::guides::windows(&ctx, s);
        crate::projtools::windows(&ctx, s);
        // Even Speed's points settle on their frames once no button is held.
        if s.roved != s.changes && !ctx.input(|i| i.pointer.any_down()) {
            crate::layertools::rove_even(s);
            s.roved = s.changes;
        }
        if std::mem::take(&mut s.take_snapshot) {
            crate::snapshots::take(&ctx, s);
        }
        crate::snapshots::poll(s);
        if std::mem::take(&mut s.copy_frame) {
            match &s.shown_frame {
                Some(frame) => {
                    let size = [frame.width() as usize, frame.height() as usize];
                    // Straight colour, as a snapshot's is.
                    ctx.copy_image(egui::ColorImage::from_rgba_premultiplied(size, &crate::snapshots::straight(frame.data())));
                    s.status = format!("The frame is on the clipboard ({} \u{00d7} {}).", size[0], size[1]);
                }
                None => s.status = "There is no frame to copy yet.".into(),
            }
        }
        crate::scripts::windows(&ctx, s);
        crate::scripts::manager(&ctx, s);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        crate::queue::frame(&ctx, s);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        crate::beats::show(&ctx, s);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        crate::musicops::show(&ctx, s);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            crate::tracker::poll(&ctx, s);
            crate::lyricsui::show(&ctx, s);
        }
        crate::subjectcmds::poll(&ctx, s);
        crate::subjectcmds::window(&ctx, s);
        crate::camerasolve::poll(&ctx, s);
        crate::camerasolve::window(&ctx, s);
        crate::surfacecmds::poll(&ctx, s);
        crate::surfacecmds::window(&ctx, s);
        crate::surfacecmds::show(&ctx, s);
        crate::fontpick::frame_end(&ctx, s);
        crate::ofxhost::frame(&ctx, s);
        crate::layermenu::dialog(&ctx, s);
        crate::modelcmds::dialog(&ctx, s);
        crate::projtools::packing(&ctx, s);
        crate::expressions::window(&ctx, s);
        crate::exprcontrols::window(&ctx, s);
        crate::effecteditor::frame(&ctx, s);
        crate::help::frame(&ctx, s);
        crate::filetools::frame(&ctx, s);
        crate::effects::pressing_frame(&ctx, s);
        // Over every other dialog: theirs may have asked for it.
        crate::colorpick::show(&ctx, s);
        if let Some(face) = &mut self.touch {
            face.over(&ctx, s);
        }
        if small {
            ctx.global_style_mut(|style| style.spacing.interact_size.y = high);
        }
        // Closing (closeEvent): the Render Queue stopped first, if that is
        // what is wanted; then an effect not saved, then the project, asked
        // about. Not for a picture taken, which closes on its own, nor once
        // the person has already said (an update about to be put in place).
        let (asked, minimized) = ctx.input(|i| (i.viewport().close_requested(), i.viewport().minimized == Some(true)));
        let mut closing = asked && self.shot.is_none() && !s.leaving;
        // Minimized, the window comes up first: a question in it would not be seen.
        if closing && minimized && !self.raised && unsettled(s) {
            for command in [egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Focus, egui::ViewportCommand::CancelClose, egui::ViewportCommand::Close] {
                ctx.send_viewport_cmd(command);
            }
            (self.raised, closing) = (true, false);
        } else if closing {
            self.raised = false;
        }
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        if closing && s.queue.rendering() {
            let answer = rfd::MessageDialog::new()
                .set_title("Render Queue")
                .set_description("A render is still running in the Render Queue. Stop it and close?")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show();
            if answer == rfd::MessageDialogResult::Yes {
                s.queue.stop_and_wait();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                closing = false;
            }
        }
        if closing && (!crate::effecteditor::settled(s) || !s.let_go()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if let Some((there, rest, at)) = self.begins {
            if there.elapsed() > Duration::ZERO && there + rest > Instant::now() {
                s.scene.frame = at;
            } else if there + rest <= Instant::now() {
                (self.begins, s.scene.frame) = (None, at);
                s.toggle_play();
            }
        }
        self.play_log.note(s);
        self.drags.note(s);
        s.pace.painted(f64::from(frame.info().cpu_usage.or_else(crate::ownwindow::cost).unwrap_or(0.0)));
        crate::playback::ask(s, &ctx);
        if let Some(shot) = &mut self.shot {
            shot.frames += 1;
            if !shot.asked && shot.frames >= 8 && shot.began.elapsed() >= shot.wait {
                shot.asked = true;
                let (path, done, repaint) = (shot.path.clone(), shot.done.clone(), ctx.clone());
                ctx.request_screenshot(move |image| {
                    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Err(e) = crate::png::write(&path, image.size[0] as u32, image.size[1] as u32, &rgba) {
                        eprintln!("the picture was not written: {e}");
                    }
                    done.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                });
            }
            if shot.done.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // (Playing, it is painted as often as that asks for.)
            ctx.request_repaint_after(Duration::from_millis(if s.playing.is_some() { 100 } else { 0 }));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // (Where the touch face is the only one, what is seen beside it is its ground: while the
        // window is moved up over a keyboard.)
        let ground = if cfg!(any(target_os = "ios", target_os = "android")) { crate::touch::GROUND } else { theme::WINDOW() };
        ground.to_normalized_gamma_f32()
    }
}

/// The window out of sight, where eframe leaves the whole of a pass out: it asks for one
/// all the same, so that what goes on by itself goes on (the end of a render said, the
/// autosave, a sound playing) and nothing that is not saved is closed without asking.
#[derive(Default)]
struct OutOfSight {
    /// The next pass is a whole one, asked for here.
    looking: bool,
    /// When the last whole one was.
    looked: Option<Instant>,
}

impl OutOfSight {
    /// At the beginning of a pass, whole or not, `now`: what to tell the window for a whole
    /// one to follow, which there is no oftener than `every` so long. (One asked for is
    /// followed by another that nobody asked for: taken for a wish as well, that would go
    /// on for ever, as fast as it can.)
    fn asks(&mut self, ctx: &egui::Context, every: Duration, now: Instant) -> Vec<egui::ViewportCommand> {
        let (unseen, closing) = ctx.input(|i| (i.viewport().visible() == Some(false), i.viewport().close_requested()));
        if std::mem::take(&mut self.looking) || !unseen {
            self.looked = Some(now);
            return Vec::new();
        }
        let wait = self.looked.map_or(Duration::ZERO, |last| (last + every).saturating_duration_since(now));
        if !wait.is_zero() && !closing {
            ctx.request_repaint_after(wait);
            return Vec::new();
        }
        self.looking = true;
        let mut tell = vec![egui::ViewportCommand::RequestPaintWhileHidden];
        if closing {
            // (Not now: told again, in that pass, which sees to it.)
            tell.extend([egui::ViewportCommand::CancelClose, egui::ViewportCommand::Close]);
        }
        tell
    }
}

/// Whether something is to be asked before the program closes.
fn unsettled(s: &State) -> bool {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    if s.queue.rendering() {
        return true;
    }
    s.dirty || s.effect_editor.unsaved()
}

/// The panels in their docks, and one carried by its title followed. With one
/// that fills the window (`filled`) none is moved.
pub(crate) fn docks(ui: &mut egui::Ui, s: &mut State, dock: &mut DockState<Tab>, filled: bool) {
    let area = ui.available_rect_before_wrap();
    let small = crate::touch::small::now();
    if filled {
        s.carry.now = None;
    } else if small {
        // (On a phone the bar at its foot says which it is.)
        dock.iter_leaves_mut().for_each(|(_, leaf)| leaf.tab_bar_hidden = true);
    } else {
        crate::carry::titles(dock);
    }
    s.carry.tabs.clear();
    let titled: Vec<Tab> = dock.iter_leaves().filter(|(_, leaf)| !leaf.tab_bar_hidden).flat_map(|(_, leaf)| leaf.tabs.clone()).collect();
    s.drawers.titled = titled.contains(&Tab::Panels);
    // The tab in front of each panel: only it has a cross.
    let fronts: Vec<Tab> = dock.iter_leaves().filter_map(|(_, leaf)| leaf.tabs.get(leaf.active.0).copied()).collect();
    DockArea::new(dock)
        .style(dock_style(ui))
        .show_close_buttons(theme::classic())
        // Its own menu (Eject, Hide tab bar) is not the Qt program's: that one
        // is put on each tab in `on_tab_button`.
        .tab_context_menus(false)
        .show_add_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .hidable_tab_bars(true)
        // Carried by carry.rs, as the Timeline and the drawers are.
        .draggable_tabs(false)
        .show_inside(ui, &mut Panels { s, fronts, titled });
    if small && !filled {
        crate::touch::small::grip(ui, dock);
    }
    crate::carry::frame(&ui.ctx().clone(), s, dock, area);
}

/// The panels drawn as the Qt program's docks: a title 28 high on #1E1E1E,
/// six across between them.
fn dock_style(ui: &egui::Ui) -> egui_dock::Style {
    let mut style = egui_dock::Style::from_egui(ui.style().as_ref());
    style.main_surface_border_stroke = Stroke::NONE;
    style.dock_area_padding = Some(egui::Margin::ZERO);
    style.separator.width = 6.0;
    style.separator.color_idle = theme::SPLITTER();
    style.separator.color_hovered = theme::HIGHLIGHT();
    style.separator.color_dragged = theme::HIGHLIGHT();
    style.tab_bar.bg_fill = theme::WINDOW();
    style.tab_bar.height = 28.0;
    style.tab_bar.hline_color = theme::RULE();
    style.tab_bar.corner_radius = egui::CornerRadius::ZERO;
    style.tab_bar.inner_margin = egui::Margin { left: 4, right: 0, top: 0, bottom: 1 };
    let tab = &mut style.tab;
    for (state, ink) in [
        (&mut tab.active, 0xC2C6D4),
        (&mut tab.focused, 0xC2C6D4),
        (&mut tab.active_with_kb_focus, 0xC2C6D4),
        (&mut tab.focused_with_kb_focus, 0xC2C6D4),
        (&mut tab.hovered, 0xE6E8F0),
        (&mut tab.inactive, 0x7D808C),
        (&mut tab.inactive_with_kb_focus, 0x7D808C),
    ] {
        state.bg_fill = theme::WINDOW();
        state.outline_color = egui::Color32::TRANSPARENT;
        state.corner_radius = egui::CornerRadius::ZERO;
        state.text_color = theme::hex(ink);
    }
    tab.hline_below_active_tab_name = false;
    tab.tab_body.inner_margin = egui::Margin::ZERO;
    tab.tab_body.stroke = Stroke::NONE;
    tab.tab_body.corner_radius = egui::CornerRadius::ZERO;
    tab.tab_body.bg_fill = theme::WINDOW();
    tab.tab_body.hidden_tab_bar_drag_height = Some(0.0);
    style.buttons.show_tab_bar_size = 0.0;
    style.buttons.show_tab_bar_hover_expand = 0.0;
    style.buttons.show_tab_bar_color = egui::Color32::TRANSPARENT;
    if theme::classic() {
        classic_tabs(&mut style);
    }
    if crate::touch::small::now() {
        crate::touch::small::line_between(&mut style);
    }
    style
}

/// Classic's tabs: rounded at the top on a darker strip, the one in front the
/// panel's own grey and open to it.
fn classic_tabs(style: &mut egui_dock::Style) {
    let grey = |v: u32| theme::two(v, v);
    style.separator.width = 3.0;
    style.tab_bar.bg_fill = grey(0x252525);
    style.tab_bar.height = crate::strip::HEIGHT;
    style.tab_bar.hline_color = grey(0x232323);
    style.tab_bar.inner_margin = egui::Margin { left: 4, right: 0, top: 3, bottom: 0 };
    let tab = &mut style.tab;
    tab.spacing = 1.0;
    for (state, fill, ink) in [
        (&mut tab.active, 0x333333, 0xD8D8D8),
        (&mut tab.focused, 0x333333, 0xD8D8D8),
        (&mut tab.active_with_kb_focus, 0x333333, 0xD8D8D8),
        (&mut tab.focused_with_kb_focus, 0x333333, 0xD8D8D8),
        (&mut tab.hovered, 0x383838, 0xD8D8D8),
        (&mut tab.inactive, 0x2E2E2E, 0xA2A2A2),
        (&mut tab.inactive_with_kb_focus, 0x2E2E2E, 0xA2A2A2),
    ] {
        state.bg_fill = grey(fill);
        state.outline_color = grey(0x232323);
        state.corner_radius = egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 };
        state.text_color = grey(ink);
    }
    style.buttons.close_tab_color = grey(0x7A7A7A);
    style.buttons.close_tab_active_color = egui::Color32::WHITE;
    style.buttons.close_tab_bg_fill = egui::Color32::TRANSPARENT;
}

/// How tall a panel's title is, the line under it with it.
pub(crate) fn title_height() -> f32 {
    theme::pick(crate::strip::HEIGHT, 28.0)
}

/// Classic's menu of a panel, at its title's right end.
fn title_menu(ui: &mut egui::Ui, s: &mut State, tab: Tab) {
    let body = ui.max_rect();
    let title = egui::Rect::from_min_max(egui::pos2(body.left(), body.top() - title_height()), egui::pos2(body.right(), body.top()));
    let mut over = ui.new_child(egui::UiBuilder::new().max_rect(title).id_salt("panel title"));
    over.set_clip_rect(title);
    let menu = crate::strip::menu_mark(&mut over, egui::pos2(title.right() - 11.0, title.center().y + 1.0), "panel", "Panel Options".into());
    egui::Popup::menu(&menu).show(|ui| tab_menu(ui, s, tab));
}

/// What a panel's menu offers: to close it, to put it in a window of its own
/// or back among the others; the Panels' lists its drawers too.
pub(crate) fn tab_menu(ui: &mut egui::Ui, s: &mut State, tab: Tab) {
    let floats = s.carry.floating.contains(&tab);
    let drawer = matches!(tab, Tab::Drawer(_));
    let asks = [
        ("Close Panel", WindowAsk::Close(tab), true),
        ("Undock / Float Panel \u{2197}", WindowAsk::Float(tab), !floats),
        (if drawer { "Put Back in Panels" } else { "Dock Panel" }, WindowAsk::Dock(tab), floats || drawer),
    ];
    for (words, ask, offered) in asks {
        if offered && ui.button(words).clicked() {
            s.window_asks.push(ask);
            ui.close();
        }
    }
    if tab == Tab::Panels {
        ui.separator();
        crate::drawers::list_menu(ui, s);
    }
}

/// A panel closed: what goes with it.
fn closed(s: &mut State, tab: Tab) {
    match tab {
        Tab::Script(k) => crate::scripts::close_panel(s, k),
        Tab::Drawer(k) => s.drawers.put_away(k as usize),
        _ => {}
    }
}

/// A panel's name, as the Window menu has it.
pub(crate) fn plain_name(s: &State, tab: Tab) -> String {
    match tab {
        Tab::Project => "Project".into(),
        Tab::Preview => "Preview".into(),
        Tab::Controls => "Effect Setting".into(),
        Tab::Timeline => "Timeline".into(),
        Tab::Panels => "Panels".into(),
        Tab::Drawer(k) => crate::drawers::name(k as usize).into(),
        Tab::Script(k) => crate::scripts::panel_title(s, k),
        Tab::Console => "Script Console".into(),
    }
}

/// A panel title's arrow (out to a window of its own) and cross, at the
/// title's right end.
fn title_buttons(ui: &mut egui::Ui, s: &mut State, tab: Tab) {
    if theme::classic() {
        title_menu(ui, s, tab);
        return;
    }
    let body = ui.max_rect();
    let title = egui::Rect::from_min_max(egui::pos2(body.left(), body.top() - title_height()), egui::pos2(body.right(), body.top() - 1.0));
    let mut over = ui.new_child(egui::UiBuilder::new().max_rect(title).id_salt("panel title"));
    over.set_clip_rect(title);
    let marks = [("\u{D7}", 13.0, 0xFF5252, "Close Panel", WindowAsk::Close(tab)), ("\u{2197}", 11.0, 0x2D8CFF, "Float in a window of its own", WindowAsk::Float(tab))];
    for (k, (mark, size, lit, tip, ask)) in marks.into_iter().enumerate() {
        let at = egui::Rect::from_center_size(egui::pos2(title.right() - 6.0 - 9.0 - 22.0 * k as f32, title.center().y), egui::Vec2::splat(18.0));
        let r = over.interact(at, over.scope_id().with(mark), egui::Sense::click()).on_hover_text(tip);
        if r.hovered() {
            over.painter().rect_filled(at, 2.0, theme::hex(0x2A2A2A));
        }
        over.painter().text(at.center(), egui::Align2::CENTER_CENTER, mark, egui::FontId::proportional(size), theme::hex(if r.hovered() { lit } else { 0x8A8A8A }));
        if r.clicked() {
            s.window_asks.push(ask);
        }
    }
}

struct Panels<'a> {
    s: &'a mut State,
    fronts: Vec<Tab>,
    /// Those the dock draws the title of.
    titled: Vec<Tab>,
}

impl Panels<'_> {
    /// The gold line round the panel last clicked in (Classic).
    fn edge(&mut self, ui: &egui::Ui, body: egui::Rect, tab: Tab) {
        // The Timeline's and the Panels' own strips are inside their body.
        let above = if self.titled.contains(&tab) { title_height() } else { 0.0 };
        let whole = egui::Rect::from_min_max(egui::pos2(body.left(), body.top() - above), body.max);
        if ui.input(|i| i.pointer.any_pressed()) && ui.ctx().rect_contains_pointer(ui.layer_id(), whole) {
            self.s.front_tab = tab;
        }
        let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(whole);
        crate::strip::edge(&painter, whole, self.s.front_tab == tab);
    }
}

impl TabViewer for Panels<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        let key: u64 = match *tab {
            Tab::Project => 1,
            Tab::Preview => 2,
            Tab::Controls => 3,
            Tab::Drawer(k) => 100 + u64::from(k),
            Tab::Timeline => 4,
            Tab::Script(k) => 1000 + u64::from(k),
            Tab::Console => 5,
            Tab::Panels => 7,
        };
        egui::Id::unique(("wavy panel", key))
    }

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let name = match tab {
            Tab::Preview if theme::classic() => format!("Preview: {}", self.s.scene.layers.iter().find(|l| !self.s.group.is_empty() && l.id == self.s.group).map_or_else(|| crate::mainsettings::main_name(&self.s.scene), |l| l.name.to_string())),
            _ => plain_name(self.s, *tab),
        };
        if theme::classic() {
            // Room at its left for the grip (`on_tab_button`).
            let mut job = egui::text::LayoutJob::default();
            job.append(&name, 10.0, egui::TextFormat::simple(egui::FontId::proportional(11.0), egui::Color32::PLACEHOLDER));
            return job.into();
        }
        RichText::new(name).font(theme::semibold(11.0)).into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        if ui.rect_contains_pointer(ui.max_rect()) {
            self.s.pointer_tab = Some(*tab);
        }
        if self.titled.contains(tab) {
            title_buttons(ui, self.s, *tab);
        }
        let body = ui.max_rect();
        match tab {
            Tab::Project => crate::projectpanel::show(ui, self.s),
            Tab::Preview => preview::show(ui, self.s),
            Tab::Controls => crate::effectsetting::show(ui, self.s),
            Tab::Drawer(k) => crate::drawers::alone(ui, self.s, *k as usize),
            Tab::Timeline => timeline::show(ui, self.s),
            Tab::Panels => crate::drawers::show(ui, self.s),
            Tab::Script(k) => {
                egui::Frame::new().inner_margin(8).show(ui, |ui| crate::scripts::panel(ui, self.s, *k));
            }
            Tab::Console => {
                egui::Frame::new().inner_margin(8).show(ui, |ui| crate::scripts::console(ui, self.s));
            }
        }
        if theme::classic() {
            self.edge(ui, body, *tab);
        }
    }

    // Effect Setting and the drawers scroll under bars of their own.
    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        if matches!(tab, Tab::Controls | Tab::Drawer(_)) {
            [false, false]
        } else {
            [true, true]
        }
    }

    /// A right click on a panel's tab: the Qt program's two choices.
    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        let tab = *tab;
        self.s.carry.tabs.push((tab, response.rect));
        crate::carry::start(self.s, tab, response);
        if response.hovered() && self.s.carry.now.is_none() {
            response.ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
        if theme::classic() {
            let painter = response.ctx.layer_painter(response.layer_id).with_clip_rect(response.interact_rect);
            crate::strip::grip(&painter, egui::pos2(response.rect.left() + 9.0, response.rect.center().y));
        }
        response.held_menu(|ui| tab_menu(ui, self.s, tab));
    }

    fn is_closeable(&self, tab: &Tab) -> bool {
        if theme::classic() {
            return self.fronts.contains(tab);
        }
        matches!(tab, Tab::Script(_) | Tab::Console)
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::widgets::tab_viewer::OnCloseResponse {
        closed(self.s, *tab);
        egui_dock::widgets::tab_viewer::OnCloseResponse::Close
    }
}


#[cfg(test)]
mod dialog_tests {
    use super::*;
    use crate::params::testing::Bench;

    /// Found by clicking through: with Main Settings open, Delete took away the
    /// layer behind it, and Escape also deselected.
    #[test]
    fn a_dialog_keeps_the_windows_keys() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            wavy_core::edit::add_layer(scene, "text", &Wtf8::new());
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        s.dialogs.open_main_settings(&s.scene);
        let mut bench = Bench::new();
        let key = |k: Key| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        // As ui() runs them: the keys first, then the dialogs.
        let mut frame = |s: &mut State, events: Vec<egui::Event>| {
            bench.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                shortcuts(&ctx, s);
                dialogs::show(&ctx, s);
            });
        };
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        frame(&mut s, vec![key(Key::Delete)]);
        assert_eq!((s.scene.layers.len(), s.dialogs.main.is_some()), (1, true));
        frame(&mut s, vec![key(Key::Escape)]);
        assert!(s.dialogs.main.is_none());
        assert!(s.chosen.is_some(), "the dialog's Escape deselected the layer too");
        // Closed, the keys are the window's again.
        frame(&mut s, vec![]);
        frame(&mut s, vec![key(Key::Delete)]);
        assert_eq!(s.scene.layers.len(), 0);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use crate::params::testing::Bench;

    /// Found by clicking through: Escape ending a text typed on the canvas also
    /// deselected the layer, egui letting the field go before the keys are read.
    #[test]
    fn escape_ending_typing_keeps_the_layer() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            wavy_core::edit::add_layer(scene, "text", &Wtf8::new());
        });
        crate::typing::start(&mut s, 0);
        let mut bench = Bench::new();
        let mut typed = String::new();
        let id = egui::Id::unique("the text on the canvas");
        let mut frame = |s: &mut State, events: Vec<egui::Event>| {
            bench.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                shortcuts(&ctx, s);
                ui.add(egui::TextEdit::singleline(&mut typed).id(id));
                ctx.memory_mut(|m| m.request_focus(id));
            });
        };
        frame(&mut s, vec![]);
        frame(&mut s, vec![]);
        frame(&mut s, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert_eq!(s.chosen, Some(0), "Escape deselected the layer typed into");
    }

    #[test]
    fn out_of_sight_it_goes_on_and_asks_before_it_closes() {
        use egui::ViewportCommand::{CancelClose, Close, RequestPaintWhileHidden};
        let ctx = egui::Context::default();
        let (start, mut out) = (Instant::now(), OutOfSight::default());
        let mut told = |ms: u64, minimized: bool, closing: bool| {
            let events = if closing { vec![egui::ViewportEvent::Close] } else { Vec::new() };
            let info = egui::ViewportInfo { minimized: Some(minimized), occluded: Some(false), events, ..Default::default() };
            let raw = egui::RawInput { viewports: std::iter::once((egui::ViewportId::ROOT, info)).collect(), ..Default::default() };
            let mut told = Vec::new();
            let _ = ctx.run_logic(&raw, |ctx| told = out.asks(ctx, Duration::from_secs(1), start + Duration::from_millis(ms)));
            told
        };
        assert_eq!((told(0, false, false), told(10, false, true)), (vec![], vec![]), "seen, a whole pass follows by itself");
        assert_eq!(told(500, true, false), [], "not so soon after the last");
        assert_eq!(told(1010, true, false), [RequestPaintWhileHidden]);
        assert_eq!(told(1011, true, false), [], "that pass, whole already");
        assert_eq!(told(1012, true, false), [], "and the one that follows it unasked");
        assert_eq!(told(1500, true, true), [RequestPaintWhileHidden, CancelClose, Close], "closing at once, but kept open until it has asked");
        assert_eq!(told(1501, true, true), [], "and in that pass it asks");
        assert_eq!(told(2501, true, false), [RequestPaintWhileHidden]);
        let mut s = State::for_tests();
        s.dirty = false;
        assert!(!unsettled(&s));
        s.dirty = true;
        assert!(unsettled(&s));
    }

    #[test]
    fn undo_and_redo_choose_the_layer_chosen_then() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
        });
        // The lower one chosen; then a new text above both, typed into.
        s.chosen = Some(1);
        s.note_chosen();
        let lower = s.scene.layers[1].id.clone();
        crate::typing::start_new(&mut s, (10.0, 10.0));
        std::sync::Arc::make_mut(&mut s.scene.layers[0]).text = Wtf8::from("Halo");
        crate::typing::finish(&mut s);
        let chosen = |s: &State| s.chosen.map(|i| s.scene.layers[i].id.clone());
        let text = s.scene.layers[0].id.clone();
        s.undo();
        assert_eq!(chosen(&s), Some(text.clone()), "the typing undone: its layer still chosen");
        s.undo();
        assert_eq!((s.scene.layers.len(), chosen(&s)), (2, Some(lower)), "the layer undone: the one chosen before it");
        s.redo();
        assert_eq!(chosen(&s), Some(text), "redone: the new layer chosen again");
    }
}
