//! The editor's dialogs: the smaller ones, and Render (an export's settings,
//! then the render itself on a thread of its own, its progress shown and
//! cancellable). Main Settings is mainsettings.rs.

use crate::modal::ShowModal as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};

use crate::app::State;
use crate::theme;

/// A render going on: how far it has got, and how it ended.
pub struct Rendering {
    pub target: PathBuf,
    pub progress: Arc<Mutex<(i32, i32, String)>>,
    pub cancel: Arc<AtomicBool>,
    pub ended: Arc<Mutex<Option<Result<(), String>>>>,
}

/// Speed Ramp's answers: where (0 the playhead, 1 the Main's markers, 2 the
/// layer's), the speed in percent, the ramp and the hold in frames, whether the
/// speed is kept to the layer's end, whether Pixel Motion fills between.
#[derive(Clone, Copy, Debug)]
pub struct RampDraft {
    pub place: i32,
    pub percent: f64,
    pub ramp: i32,
    pub hold: i32,
    pub to_end: bool,
    pub blend: bool,
}

/// Spread Layers in Depth's answers: the nearest and the farthest Z, even
/// steps of depth (0) or of parallax (1), whether the look is kept, the camera
/// (0 none, 1 standing still, 2 drifting sideways, 3 pushing in) and by how
/// much it moves.
#[derive(Clone, Copy, Debug)]
pub struct SpreadDraft {
    pub near: f64,
    pub far: f64,
    pub spacing: i32,
    pub keep: bool,
    pub camera: i32,
    pub move_by: f64,
    /// Whether the Main is seen through a camera already: then none is added.
    pub has_camera: bool,
}

/// A drift of a twenty-fifth of the frame; a push of a seventh of the way from
/// a new camera to the nearest layer.
fn suggested_move(width: f64, near: f64, camera: i32) -> f64 {
    let reach = 50.0 * width / 36.0 + near;
    (if camera == 3 { reach.max(0.0) / 7.0 } else { width / 25.0 }).round()
}

#[derive(Default)]
pub struct Dialogs {
    pub main: Option<crate::mainsettings::MainDraft>,
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    pub render: Option<crate::export::RenderSettings>,
    pub rendering: Option<Rendering>,
    /// A message to show, and its title.
    pub told: Option<(String, String)>,
    /// Pre-compose: the group's name, whether the layers' effects go onto
    /// it, whether it is opened.
    pub precompose: Option<(String, bool, bool)>,
    /// A line of text asked for (askWavyText), and what it is for.
    pub ask: Option<Ask>,
    /// Time Stretch: the factor in %, what is held in place, the length now.
    pub time_stretch: Option<(f64, i32, f64)>,
    /// Sequence Layers: overlap or not, by how many frames, the transition,
    /// bottom first, from the playhead.
    pub sequence: Option<(bool, i32, i32, bool, bool)>,
    /// Transition at Cut, open now: the kind, the length in frames, the cut
    /// (a Main frame) and the place it goes in above.
    pub cut_transition: Option<(usize, i32, f64, usize)>,
    /// Rack Focus, Dolly Zoom, Handheld Camera or Camera on Beats, open now.
    pub camera: Option<crate::cameracmds::Draft>,
    /// Lip Sync from Audio or Auto Blink, open now.
    pub face: Option<crate::facecmds::Draft>,
    /// Furigana from Readings, open now (size %, gap %), and as it was last answered.
    pub furigana: Option<(f64, f64)>,
    pub furigana_kept: Option<(f64, f64)>,
    /// Follow a Path, open now.
    pub follow: Option<crate::pathcmds::Follow>,
    /// Follow Through, open now, and as it was last answered.
    pub follow_through: Option<crate::followthrough::Settings>,
    pub follow_through_kept: crate::followthrough::Settings,
    /// Drop with Physics: open, and what was asked last.
    pub physics: Option<crate::physics::Drop>,
    pub physics_kept: crate::physics::Drop,
    /// Footage Settings, open now.
    pub footage: Option<crate::sequences::Settings>,
    /// Make Chart, open now, and what was asked last.
    pub chart: Option<crate::chart::Chart>,
    pub chart_asked: crate::chart::Chart,
    /// Morph Shapes, open now.
    pub morph: Option<crate::pathcmds::Morph>,
    /// Save Animation Preset, open now.
    pub preset: Option<crate::presets::Saving>,
    /// Layer > Audio's dialogs.
    pub audio: Option<crate::audiocmds::Draft>,
    /// Spread Layers in Depth, open now.
    pub spread: Option<SpreadDraft>,
    /// Speed Ramp: what was asked, open now, and as it was last answered.
    pub speed_ramp: Option<RampDraft>,
    pub speed_ramp_kept: Option<RampDraft>,
    /// Change Main Length: the new length, the intro and the outro kept, and
    /// whether footage keeps its own speed.
    pub change_length: Option<(i32, i32, i32, bool)>,
    /// The Wiggler: keys a second, how far off the line, jagged or smooth.
    pub wiggler: Option<(f64, f64, bool)>,
    /// The Smoother: how far the curve may move.
    pub smoother: Option<f64>,
    /// Source Text Expression, open now.
    pub source_text: Option<crate::sourcetext::SourceDraft>,
    /// Add Counter, open now.
    pub counter: Option<crate::sourcetext::CounterDraft>,
}

/// A number kept in the settings (as Qt keeps it), or `fallback`.
fn kept_number(section: &str, key: &str, fallback: f64) -> f64 {
    match wavy_script::settings::app_get(section, key) {
        wavy_script::V::Num(v) => v,
        wavy_script::V::Int(v) => f64::from(v),
        wavy_script::V::Str(t) => t.to_string().trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

/// The Wiggler as it was last used (wiggler/frequency, magnitude, jagged).
pub fn wiggler_start() -> (f64, f64, bool) {
    let jagged = matches!(wavy_script::settings::app_get("wiggler", "jagged"), wavy_script::V::Str(t) if t.to_string() == "true") || matches!(wavy_script::settings::app_get("wiggler", "jagged"), wavy_script::V::Bool(true));
    (kept_number("wiggler", "frequency", 5.0), kept_number("wiggler", "magnitude", 20.0), jagged)
}

/// The Smoother's tolerance as last used (smoother/tolerance).
pub fn smoother_start() -> f64 {
    kept_number("smoother", "tolerance", 1.0)
}

/// Animation > Keyframe Assistant > Wiggler...
fn wiggler(ctx: &egui::Context, s: &mut State) {
    let Some((mut frequency, mut magnitude, mut jagged)) = s.dialogs.wiggler.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Wiggler").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label("Fills the picked keyframes' span with random keys: a shake you can still edit.");
        egui::Grid::new("wiggler").num_columns(2).show(ui, |ui| {
            ui.label("Frequency");
            ui.add(crate::params::DialogNumber::new(&mut frequency).range(0.1..=60.0).max_decimals(1).suffix(" per second"));
            ui.end_row();
            ui.label("Magnitude");
            ui.add(crate::params::DialogNumber::new(&mut magnitude).range(0.0..=100_000.0).max_decimals(2));
            ui.end_row();
            ui.label("Noise");
            egui::ComboBox::from_id_salt("wiggler noise").selected_text(if jagged { "Jagged" } else { "Smooth" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut jagged, false, "Smooth");
                ui.selectable_value(&mut jagged, true, "Jagged");
            });
            ui.end_row();
        });
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "Apply") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            wavy_script::settings::app_set("wiggler", "frequency", &wavy_script::V::Num(frequency));
            wavy_script::settings::app_set("wiggler", "magnitude", &wavy_script::V::Num(magnitude));
            wavy_script::settings::app_set("wiggler", "jagged", &wavy_script::V::Bool(jagged));
            s.wiggle_keys(frequency, magnitude, !jagged);
        }
        Some(false) => {}
        None if open => s.dialogs.wiggler = Some((frequency, magnitude, jagged)),
        None => {}
    }
}

/// Animation > Keyframe Assistant > Smoother...
fn smoother(ctx: &egui::Context, s: &mut State) {
    let Some(mut tolerance) = s.dialogs.smoother.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Smoother").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Tolerance");
            ui.add(crate::params::DialogNumber::new(&mut tolerance).range(0.0..=100_000.0).max_decimals(2).speed(0.1).first());
        });
        ui.label(egui::RichText::new("How far a key may move to smooth the curve.").size(11.0).color(crate::theme::hex(0x7D8696)));
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            wavy_script::settings::app_set("smoother", "tolerance", &wavy_script::V::Num(tolerance));
            s.smooth_keys(tolerance);
        }
        Some(false) => {}
        None if open => s.dialogs.smoother = Some(tolerance),
        None => {}
    }
}

/// What a prompt's answer is for.
pub enum Then {
    /// A name of its own for animation `uid` of the layer with this id.
    RenameTextAnimation { layer: wavy_core::project::Wtf8, uid: wavy_core::project::Wtf8 },
    /// The edited animation of the layer with this id kept as a preset.
    SaveTextAnimationPreset { layer: wavy_core::project::Wtf8 },
    /// The picked keyframes stretched by a percentage.
    StretchKeys,
    /// The playhead to a frame, a timecode or a step.
    GoToTime,
    /// Marker `n` named (editMarker).
    /// The rate Import Image Sequence brings the run in at.
    SequenceRate { run: String, pictures: usize },
    /// The style of an .ass's lines Import Lyrics sets.
    LyricStyle { content: String },
    /// The panels as they are, saved as a workspace of this name.
    SaveWorkspace,
}

/// A line of text asked for: a name, say -- or one of a list to choose.
pub struct Ask {
    pub title: String,
    pub label: String,
    pub text: String,
    pub then: Then,
    /// What may be chosen; empty, the text is typed.
    pub choices: Vec<String>,
}

impl Ask {
    pub fn new(title: &str, label: &str, text: &str, then: Then) -> Ask {
        Ask { title: title.to_owned(), label: label.to_owned(), text: text.to_owned(), then, choices: Vec::new() }
    }

    /// One of `choices` asked for, `at` chosen to begin with.
    pub fn choose(title: &str, label: &str, choices: Vec<String>, at: usize, then: Then) -> Ask {
        let text = choices.get(at).or(choices.first()).cloned().unwrap_or_default();
        Ask { title: title.to_owned(), label: label.to_owned(), text, then, choices }
    }
}

impl Dialogs {
    pub fn open_main_settings(&mut self, s: &wavy_core::project::Scene) {
        self.main = Some(crate::mainsettings::MainDraft::new(s));
    }
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    crate::mainsettings::show(ctx, s);
    precompose(ctx, s);
    ask(ctx, s);
    time_stretch(ctx, s);
    cut_transition(ctx, s);
    crate::cameracmds::show(ctx, s);
    crate::facecmds::show(ctx, s);
    crate::furigana::show(ctx, s);
    crate::audiocmds::show(ctx, s);
    crate::pathcmds::show(ctx, s);
    crate::followthrough::show(ctx, s);
    crate::presets::show(ctx, s);
    crate::pathcmds::show_morph(ctx, s);
    crate::chart::show(ctx, s);
    crate::sequences::show(ctx, s);
    crate::physics::show(ctx, s);
    spread(ctx, s);
    speed_ramp(ctx, s);
    change_length(ctx, s);
    sequence(ctx, s);
    wiggler(ctx, s);
    smoother(ctx, s);
    crate::sourcetext::source_text(ctx, s);
    crate::sourcetext::add_counter(ctx, s);
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    render_settings(ctx, s);
    rendering(ctx, s);
    if let Some((title, text)) = s.dialogs.told.clone() {
        let mut open = true;
        egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
            ui.label(text);
            if crate::modal::lone(ui, "OK", true) {
                s.dialogs.told = None;
            }
        });
        if !open {
            s.dialogs.told = None;
        }
    }
}

/// The Pre-compose dialog (PrecomposeDialog).
fn precompose(ctx: &egui::Context, s: &mut State) {
    let Some((mut name, mut leave, mut open_it)) = s.dialogs.precompose.take() else { return };
    let mut open = true;
    let (mut done, mut cancel) = (false, false);
    egui::Window::new("Pre-compose").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("New composition name:");
            let field = ui.text_edit_singleline(&mut name);
            crate::modal::first_text(ui, &field, &name);
        });
        ui.radio_value(&mut leave, false, "Move all attributes into the new composition");
        ui.radio_value(&mut leave, true, "Leave the effects on the group (the layers' effects move onto it)");
        ui.checkbox(&mut open_it, "Open New Composition");
        match crate::modal::ok_cancel(ui, "OK") {
            Some(true) => done = true,
            Some(false) => cancel = true,
            None => {}
        }
    });
    if done {
        s.group_layers(&name, leave, open_it);
    } else if open && !cancel {
        s.dialogs.precompose = Some((name, leave, open_it));
    }
}

/// askWavyText: a line of text, OK (or Enter) or Cancel (or Escape).
fn ask(ctx: &egui::Context, s: &mut State) {
    let Some(mut asked) = s.dialogs.ask.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new(asked.title.clone()).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label(&asked.label);
        if asked.choices.is_empty() {
            let field = ui.add(egui::TextEdit::singleline(&mut asked.text).desired_width(340.0));
            crate::modal::first_text(ui, &field, &asked.text);
        } else {
            egui::ComboBox::from_id_salt("asked choice").selected_text(asked.text.clone()).width(280.0).show_ui(ui, |ui| {
                for choice in &asked.choices {
                    ui.selectable_value(&mut asked.text, choice.clone(), choice);
                }
            });
        }
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let text = asked.text.clone();
            match asked.then {
                Then::StretchKeys => match text.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>() {
                    Ok(percent) if percent > 0.0 => s.stretch_keys(percent),
                    _ => s.status = "Type a percentage: 200 makes them twice as far apart.".into(),
                },
                Then::GoToTime => s.go_to_time(&text),
                Then::SaveWorkspace => match text.trim() {
                    "" => s.status = "A workspace needs a name.".into(),
                    name => s.window_asks.push(crate::app::WindowAsk::SaveAs(name.into())),
                },
                Then::SequenceRate { run, pictures } => crate::sequences::rate_chosen(s, &run, pictures, &text),
                #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
                Then::LyricStyle { content } => crate::lyricsui::import_lines(s, &content, if text == crate::lyricsui::EVERY_STYLE { "" } else { &text }),
                other => crate::textanim::answered(s, other, &text),
            }
        }
        Some(false) => {}
        None if open => s.dialogs.ask = Some(asked),
        None => {}
    }
}

/// timeStretchDialog: the factor, or the new length, and what stays put.
fn time_stretch(ctx: &egui::Context, s: &mut State) {
    let Some((mut percent, mut hold, original)) = s.dialogs.time_stretch.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Time Stretch").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("time stretch").num_columns(2).show(ui, |ui| {
            ui.label("Stretch Factor");
            ui.add(crate::params::DialogNumber::new(&mut percent).range(1.0..=10000.0).max_decimals(1).suffix(" %"));
            ui.end_row();
            ui.label("New Duration");
            let mut frames = (original * percent / 100.0).round().max(1.0);
            if ui.add(crate::params::DialogNumber::new(&mut frames).range(1.0..=10_000_000.0).max_decimals(0).suffix(" frames")).changed() {
                percent = frames / original * 100.0;
            }
            ui.end_row();
            ui.label("Hold in Place");
            let names = ["Layer In-point", "Current Frame", "Layer Out-point"];
            egui::ComboBox::from_id_salt("time stretch hold").selected_text(names[hold.clamp(0, 2) as usize]).show_ui(ui, |ui| {
                for (k, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut hold, k as i32, *name);
                }
            });
            ui.end_row();
        });
        ui.label(RichText::new(format!("Now {original:.0} frames. Keys, and a video's speed, follow.")).color(theme::QUIET()));
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let targets = s.targets();
            let factor = percent / 100.0;
            let mut next = s.scene.clone();
            let n = wavy_core::edit::time_stretch_layers(&mut next, &targets, factor, hold);
            if n == 0 {
                s.status = "Select a layer to stretch its time (sound keeps its own speed).".into();
            } else {
                s.history.checkpoint(&s.scene);
                s.scene = next;
                s.mark();
                s.status = format!("Stretched {n} layer{} to {percent:.1}%.", if n == 1 { "" } else { "s" });
            }
        }
        Some(false) => {}
        None if open => s.dialogs.time_stretch = Some((percent, hold, original)),
        None => {}
    }
}

/// Layer > Transition at Cut: the cut is where the later of the selected
/// layers begins, when they do not all begin together; otherwise the
/// playhead. Put in above the topmost.
pub fn open_cut_transition(s: &mut State) {
    let picked = s.targets();
    let mut cut = s.scene.frame.round();
    let mut above = 0;
    if let Some(&top) = picked.iter().min() {
        above = top;
    } else if !s.group.is_empty() {
        // Inside a group with nothing selected: at its top, as Add Effect Layer.
        if let Some((i, l)) = s.scene.layers.iter().enumerate().find(|(_, l)| l.id == s.group || l.group_id == s.group) {
            above = if l.id == s.group { i + 1 } else { i };
        }
    }
    let starts: Vec<f64> = picked.iter().filter_map(|&i| s.scene.layers.get(i)).map(|l| l.start).collect();
    let (earliest, latest) = (starts.iter().copied().fold(f64::INFINITY, f64::min), starts.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    if picked.len() >= 2 && latest > earliest {
        cut = latest;
    }
    let length = (f64::from(s.scene.fps) * 0.4).round().max(4.0) as i32;
    s.dialogs.cut_transition = Some((0, length, cut, above));
}

/// cutTransitionDialog.
fn cut_transition(ctx: &egui::Context, s: &mut State) {
    let Some((mut kind, mut length, cut, above)) = s.dialogs.cut_transition.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Transition at Cut").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("cut transition").num_columns(2).show(ui, |ui| {
            ui.label("Kind");
            egui::ComboBox::from_id_salt("cut transition kind").selected_text(wavy_core::cuttransition::NAMES[kind]).show_ui(ui, |ui| {
                for (k, name) in wavy_core::cuttransition::NAMES.iter().enumerate() {
                    ui.selectable_value(&mut kind, k, *name);
                }
            });
            ui.end_row();
            ui.label("Length");
            ui.add(crate::params::DialogNumber::new(&mut length).range(4..=600).suffix(" frames"));
            ui.end_row();
        });
        ui.label(RichText::new(format!("Over the cut at frame {cut}, above the layers it carries.")).color(theme::QUIET()));
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let packs = wavy_render::packs::program_packs(None);
            if wavy_core::cuttransition::NEEDED.iter().any(|name| packs.effect(name).is_none()) {
                s.status = "Transition at Cut: the effects it is made of did not load.".into();
                return;
            }
            let mut next = s.scene.clone();
            match wavy_core::cuttransition::add_cut_transition(&mut next, kind, cut, length, above, &s.group) {
                Some(place) => {
                    let name = next.layers[place].name.to_string();
                    s.history.checkpoint(&s.scene);
                    s.scene = next;
                    s.keys.clear();
                    s.picked = [place].into_iter().collect();
                    s.chosen = Some(place);
                    s.mark();
                    s.status = format!("{name} over the cut at frame {cut}: an Effect Layer, so it carries everything beneath it.");
                }
                None => s.status = "This Main already holds as many layers as it can carry.".into(),
            }
        }
        Some(false) => {}
        None if open => s.dialogs.cut_transition = Some((kind, length, cut, above)),
        None => {}
    }
}

/// The selected layers Spread Layers in Depth can stand in depth.
fn spreadable(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| wavy_core::depth::stands_in_depth(&s.scene.layers[i])).collect()
}

/// Layer > Spread Layers in Depth: the dialog, or what to select first.
pub fn open_spread(s: &mut State) {
    if spreadable(s).len() < 2 {
        s.dialogs.told = Some((
            "Spread Layers in Depth".into(),
            "Select two or more layers -- the front one on top, the background at the bottom -- then run Spread Layers in Depth. Locked layers and layers hung from a parent stay as they are.".into(),
        ));
        return;
    }
    let has_camera = wavy_core::depth::active_camera(&s.scene, s.scene.frame).is_some();
    let width = f64::from(s.scene.width);
    let camera = if has_camera { 0 } else { 2 };
    s.dialogs.spread = Some(SpreadDraft { near: 0.0, far: width.round(), spacing: 0, keep: true, camera, move_by: suggested_move(width, 0.0, camera), has_camera });
}

/// spreadLayersInDepth.
fn spread(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.spread.take() else { return };
    let width = f64::from(s.scene.width);
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Spread Layers in Depth").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("spread layers").num_columns(2).show(ui, |ui| {
            ui.label("Nearest layer at Z");
            ui.add(crate::params::DialogNumber::new(&mut d.near).range(-100000.0..=100000.0).speed(50.0).max_decimals(0).suffix(" px"));
            ui.end_row();
            ui.label("Farthest layer at Z");
            ui.add(crate::params::DialogNumber::new(&mut d.far).range(-100000.0..=100000.0).speed(50.0).max_decimals(0).suffix(" px"));
            ui.end_row();
            ui.label("Spacing");
            let spacings = ["Even steps in depth", "Even steps in parallax"];
            egui::ComboBox::from_id_salt("spread spacing").selected_text(spacings[d.spacing.clamp(0, 1) as usize]).show_ui(ui, |ui| {
                for (k, name) in spacings.iter().enumerate() {
                    ui.selectable_value(&mut d.spacing, k as i32, *name);
                }
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.keep, "Keep how they look in the frame");
            ui.end_row();
            ui.label("Camera");
            let cameras = ["None", "Add one, standing still", "Add one, drifting sideways", "Add one, pushing in"];
            let before = d.camera;
            ui.add_enabled_ui(!d.has_camera, |ui| {
                egui::ComboBox::from_id_salt("spread camera").selected_text(cameras[d.camera.clamp(0, 3) as usize]).show_ui(ui, |ui| {
                    for (k, name) in cameras.iter().enumerate() {
                        ui.selectable_value(&mut d.camera, k as i32, *name);
                    }
                })
            })
            .response
            .on_disabled_hover_text("The Main is already seen through a camera here: the layers are spread as it sees them.");
            if d.camera != before {
                d.move_by = suggested_move(width, d.near, d.camera);
            }
            ui.end_row();
            ui.label("Camera moves by");
            ui.add_enabled(d.camera >= 2 && !d.has_camera, crate::params::DialogNumber::new(&mut d.move_by).range(-100000.0..=100000.0).max_decimals(0).suffix(" px"));
            ui.end_row();
        });
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let picked = spreadable(s);
            let options = wavy_core::depth::SpreadOptions {
                near_z: d.near,
                far_z: d.far,
                even_parallax: d.spacing == 1,
                keep_look: d.keep,
                camera: if d.has_camera { 0 } else { d.camera },
                move_by: d.move_by,
            };
            let mut next = s.scene.clone();
            let done = wavy_core::depth::spread_layers_in_depth(&mut next, &picked, &options, &s.group);
            if done.is_empty() {
                s.status = "None of the selected layers could be spread: their depth, place or size is animated by an expression or keyframes.".into();
            } else {
                s.history.checkpoint(&s.scene);
                s.scene = next;
                s.keys.clear();
                s.picked = s.scene.layers.iter().enumerate().filter(|(_, l)| done.contains(&l.id)).map(|(i, _)| i).collect();
                s.chosen = s.picked.iter().next().copied();
                s.mark();
                let left = picked.len() - done.len();
                s.status = format!(
                    "{} layers spread in depth from Z {} to Z {}{}.",
                    done.len(),
                    d.near,
                    d.far,
                    if left > 0 { format!("; {left} left as they are") } else { String::new() }
                );
            }
        }
        Some(false) => {}
        None if open => s.dialogs.spread = Some(d),
        None => {}
    }
}

/// Layer > Time > Speed Ramp: the dialog, opened with what it was last
/// asked for (a quarter of a second of ramp and half a second of hold at first).
pub fn open_speed_ramp(s: &mut State) {
    let video: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "video").collect();
    if video.is_empty() {
        s.status = "Select a video layer to ramp its speed.".into();
        return;
    }
    let fps = f64::from(s.scene.fps.max(1));
    s.dialogs.speed_ramp = Some(s.dialogs.speed_ramp_kept.unwrap_or(RampDraft {
        place: 0,
        percent: 25.0,
        ramp: (fps / 4.0).round().max(1.0) as i32,
        hold: (fps / 2.0).round().max(1.0) as i32,
        to_end: false,
        blend: false,
    }));
}

/// speedRampDialog.
fn speed_ramp(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.speed_ramp.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Speed Ramp").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("speed ramp").num_columns(2).show(ui, |ui| {
            ui.label("Where");
            let names = ["At the Playhead", "At the Main's Markers", "At the Layer's Markers"];
            egui::ComboBox::from_id_salt("speed ramp where").selected_text(names[d.place.clamp(0, 2) as usize]).show_ui(ui, |ui| {
                for (k, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut d.place, k as i32, *name);
                }
            });
            ui.end_row();
            ui.label("Speed There");
            ui.add(crate::params::DialogNumber::new(&mut d.percent).range(-1000.0..=1000.0).max_decimals(1).suffix(" %"));
            ui.end_row();
            ui.label("Ramp");
            ui.add(crate::params::DialogNumber::new(&mut d.ramp).range(0..=100_000).suffix(" frames"));
            ui.end_row();
            let to_the_end = d.place == 0 && d.to_end;
            ui.label("Hold");
            ui.add_enabled(!to_the_end, crate::params::DialogNumber::new(&mut d.hold).range(0..=100_000).suffix(" frames"));
            ui.end_row();
        });
        ui.add_enabled(d.place == 0, egui::Checkbox::new(&mut d.to_end, "Keep this speed to the layer's end"));
        ui.checkbox(&mut d.blend, "Pixel Motion between pictures");
        let note = if d.place == 0 && d.to_end {
            "From the playhead on the footage plays at this speed, reached over the ramp. The picture at the playhead stays there; before the ramp the footage plays as it did, earlier or later."
        } else if d.place == 0 {
            "The footage slows down or speeds up about the playhead and back again. The picture at the playhead stays there; either side the footage plays as it did, earlier or later."
        } else {
            "The footage slows down or speeds up about every marker over the layer. The picture at each marker stays there; between them the footage plays faster or slower to keep up."
        };
        ui.add(egui::Label::new(RichText::new(note).color(theme::QUIET())).wrap());
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            s.dialogs.speed_ramp_kept = Some(d);
            let video: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "video").collect();
            let place = match d.place {
                1 => wavy_core::speedramp::RampWhere::MainMarkers,
                2 => wavy_core::speedramp::RampWhere::LayerMarkers,
                _ => wavy_core::speedramp::RampWhere::Playhead,
            };
            let options = wavy_core::speedramp::RampOptions { percent: d.percent, ramp_frames: d.ramp, hold_frames: d.hold, place, to_end: d.to_end, blend: d.blend };
            let mut next = s.scene.clone();
            let changed = wavy_core::speedramp::speed_ramp(&mut next, &video, &options);
            if changed == 0 {
                s.status = if !(d.place == 0 && d.to_end) && d.ramp + d.hold == 0 {
                    "Give the ramp or the hold some frames.".into()
                } else if d.place == 0 {
                    "The playhead is not over the selected video layers.".into()
                } else {
                    "No markers over the selected video layers.".into()
                };
            } else {
                s.history.checkpoint(&s.scene);
                s.scene = next;
                s.mark();
                s.status = format!("Speed Ramp: {changed} layer{} at {} %.", if changed == 1 { "" } else { "s" }, d.percent);
            }
        }
        Some(false) => {}
        None if open => s.dialogs.speed_ramp = Some(d),
        None => {}
    }
}

/// Main > Change Length, Keeping Intro and Outro: the dialog opened with the
/// Main's length and the intro and outro its markers (or a second) give.
pub fn open_change_length(s: &mut State) {
    let (intro, outro) = wavy_core::edit::main_intro_outro(&s.scene);
    s.dialogs.change_length = Some((s.scene.frames.max(1), intro, outro, true));
}

/// changeMainLengthDialog.
fn change_length(ctx: &egui::Context, s: &mut State) {
    let Some((mut length, mut intro, mut outro, mut footage)) = s.dialogs.change_length.take() else { return };
    let (before, fps) = (s.scene.frames.max(1), s.scene.fps.max(1));
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Change Main Length").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("change main length").num_columns(2).show(ui, |ui| {
            ui.label("New Length");
            ui.add(crate::params::DialogNumber::new(&mut length).range(1..=10_000_000).suffix(" frames"));
            ui.end_row();
            ui.label("Keep Intro");
            ui.add(crate::params::DialogNumber::new(&mut intro).range(0..=10_000_000).suffix(" frames"));
            ui.end_row();
            ui.label("Keep Outro");
            ui.add(crate::params::DialogNumber::new(&mut outro).range(0..=10_000_000).suffix(" frames"));
            ui.end_row();
        });
        ui.checkbox(&mut footage, "Footage keeps its own speed")
            .on_hover_text("Off: footage between the intro and the outro is stretched with the rest, through Time Remap. Sound always keeps its own speed.");
        let kept = intro + outro;
        let note = if kept >= before || kept >= length {
            format!("The intro and the outro take {kept} frames: leave some of the Main between them.")
        } else {
            format!(
                "Now {before} frames ({:.2} s). The {} frames between the intro and the outro become {} ({:.1}%): layers, keys and markers there follow; sound keeps its own speed.",
                f64::from(before) / f64::from(fps),
                before - kept,
                length - kept,
                100.0 * f64::from(length - kept) / f64::from(before - kept)
            )
        };
        ui.add(egui::Label::new(RichText::new(note).color(theme::QUIET())).wrap());
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let mut next = s.scene.clone();
            match wavy_core::edit::change_main_length(&mut next, length, intro, outro, footage) {
                Ok(()) => {
                    s.history.checkpoint(&s.scene);
                    s.scene = next;
                    s.keys.clear();
                    s.mark();
                    s.status = format!(
                        "The Main is now {length} frames (it was {before}): the first {intro} and the last {outro} kept as they were, the {} between them {} to {}.",
                        before - intro - outro,
                        if length > before { "stretched" } else { "squeezed" },
                        length - intro - outro
                    );
                }
                Err(why) => s.status = format!("The Main's length stays: {why}."),
            }
        }
        Some(false) => {}
        None if open => s.dialogs.change_length = Some((length, intro, outro, footage)),
        None => {}
    }
}

/// sequenceLayersDialog.
fn sequence(ctx: &egui::Context, s: &mut State) {
    let Some((mut overlap, mut frames, mut transition, mut bottom_first, mut from_playhead)) = s.dialogs.sequence.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Sequence Layers").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("sequence layers").num_columns(2).show(ui, |ui| {
            ui.label("Overlap");
            ui.checkbox(&mut overlap, "The next starts before this one ends");
            ui.end_row();
            ui.label("By");
            ui.add_enabled(overlap, crate::params::DialogNumber::new(&mut frames).range(1..=100_000).suffix(" frames"));
            ui.end_row();
            ui.label("Transition");
            let names = ["None", "The one ending fades out", "Cross-fade, out and in"];
            ui.add_enabled_ui(overlap, |ui| {
                egui::ComboBox::from_id_salt("sequence transition").selected_text(names[transition.clamp(0, 2) as usize]).show_ui(ui, |ui| {
                    for (k, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut transition, k as i32, *name);
                    }
                });
            });
            ui.end_row();
            ui.label("Order");
            egui::ComboBox::from_id_salt("sequence order").selected_text(if bottom_first { "Bottom layer first" } else { "Top layer first" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut bottom_first, false, "Top layer first");
                ui.selectable_value(&mut bottom_first, true, "Bottom layer first");
            });
            ui.end_row();
            ui.label("The first starts");
            egui::ComboBox::from_id_salt("sequence from").selected_text(if from_playhead { "At the playhead" } else { "Where it is now" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut from_playhead, false, "Where it is now");
                ui.selectable_value(&mut from_playhead, true, "At the playhead");
            });
            ui.end_row();
        });
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let options = wavy_core::edit::SequenceOptions {
                overlap: if overlap { frames } else { 0 },
                transition: if overlap { transition } else { 0 },
                bottom_first,
                from_playhead,
            };
            let picked = s.targets();
            let mut next = s.scene.clone();
            let n = wavy_core::edit::sequence_layers(&mut next, &picked, &options);
            if n == 0 {
                s.status = "Select two or more layers to put one after another.".into();
            } else {
                s.history.checkpoint(&s.scene);
                s.scene = next;
                s.mark();
                s.status = format!("{n} layers put one after another.");
            }
        }
        Some(false) => {}
        None if open => s.dialogs.sequence = Some((overlap, frames, transition, bottom_first, from_playhead)),
        None => {}
    }
}

/// The Render dialog's note, as the C++ words it.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
const RENDER_NOTE: &str = "16/32 bpc processing uses CPU. PNG saves 16-bit channels for 16/32 bpc processing (float HDR values are clipped to 0\u{2013}1). Animation and MP4 output 8-bit. MOV PNG supports 16-bit; ProRes uses its codec precision. PNG audio is a separate WAV. WebM keeps transparency for OBS overlays and stream alerts; WebP and APNG loop, for stickers and emotes.";

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn render_settings(ctx: &egui::Context, s: &mut State) {
    use crate::export::{render_format_has_sound, render_format_names, RENDER_FORMAT_LAST};
    let Some(mut settings) = s.dialogs.render.take() else { return };
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    let mut licences = false;
    egui::Window::new("Render Main").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(430.0);
        let names = render_format_names();
        let (width, height) = (s.scene.width, s.scene.height);
        let preset = crate::export::render_preset_of(&settings, width, height);
        egui::Grid::new("render settings").num_columns(2).show(ui, |ui| {
            // Where the movie goes: a preset sets the rest (Media Encoder's).
            ui.label("Preset");
            let shown = preset.map_or("Custom", |k| crate::export::RENDER_PRESETS[k].name);
            egui::ComboBox::from_id_salt("render preset").selected_text(shown).width(300.0).show_ui(ui, |ui| {
                for (k, p) in crate::export::RENDER_PRESETS.iter().enumerate() {
                    if ui.selectable_label(preset == Some(k), p.name).on_hover_text(p.tip).clicked() {
                        crate::export::apply_render_preset(&mut settings, k);
                    }
                }
            });
            ui.end_row();
            ui.label("Format");
            egui::ComboBox::from_id_salt("format").selected_text(names[settings.format.clamp(0, RENDER_FORMAT_LAST) as usize]).show_ui(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut settings.format, i as i32, *name);
                }
            });
            ui.end_row();
            ui.label("Color depth");
            let depth = |d: i32| if d == 0 { format!("As the project ({} bpc)", s.scene.processing_depth) } else if d == 32 { "32 bpc float".into() } else { format!("{d} bpc") };
            egui::ComboBox::from_id_salt("render depth").selected_text(depth(settings.processing_depth)).show_ui(ui, |ui| {
                for d in [0, 8, 16, 32] {
                    ui.selectable_value(&mut settings.processing_depth, d, depth(d));
                }
            });
            ui.end_row();
            if settings.format == 0 || settings.format == crate::export::RENDER_FORMAT_HEVC {
                ui.label("Video bitrate");
                ui.add(crate::params::DialogNumber::new(&mut settings.bitrate_mbps).range(1..=2000).suffix(" Mbps"))
                    .on_hover_text(if cfg!(windows) { "Target MP4 bitrate. Actual output depends on the Windows encoder and image content." } else { "Target MP4 bitrate. Actual output depends on the encoder and image content." });
                ui.end_row();
            }
        });
        // A preset made for another shape of Main says so.
        if let Some(note) = preset.and_then(|k| crate::export::render_preset_size_note(k, width, height)) {
            ui.label(RichText::new(note).color(theme::hex(0xE0B050)).size(11.0));
        }
        // A GIF, a WebP and an APNG have no sound.
        ui.add_enabled_ui(render_format_has_sound(settings.format), |ui| ui.checkbox(&mut settings.include_audio, "Include audio"));
        let keeps_alpha = crate::export::render_format_keeps_alpha(settings.format);
        if !keeps_alpha {
            settings.preserve_transparency = false;
        }
        ui.add_enabled_ui(keeps_alpha, |ui| ui.checkbox(&mut settings.preserve_transparency, "Preserve transparency"));
        ui.label(RichText::new(RENDER_NOTE).color(theme::QUIET()).size(11.0));
        if settings.format >= 2 && settings.format != crate::export::RENDER_FORMAT_HEVC {
            ui.horizontal(|ui| {
                ui.label("FFmpeg");
                ui.add(egui::TextEdit::singleline(&mut settings.ffmpeg_path).desired_width(220.0).hint_text(format!("Choose an LGPL {}", wavy_media::ffmpeg::PROGRAM)));
                if ui.button("Browse\u{2026}").clicked() {
                    let mut dialog = rfd::FileDialog::new().set_title("Select LGPL FFmpeg");
                    // On other systems it has no extension to go by.
                    if cfg!(windows) {
                        dialog = dialog.add_filter("FFmpeg (ffmpeg.exe)", &["exe"]);
                    }
                    if let Some(folder) = std::path::Path::new(&settings.ffmpeg_path).parent().filter(|f| f.is_dir()) {
                        dialog = dialog.set_directory(folder);
                    }
                    if let Some(path) = dialog.pick_file() {
                        settings.ffmpeg_path = path.to_string_lossy().into_owned();
                    }
                }
                if ui.button("Licenses\u{2026}").clicked() {
                    licences = true;
                }
            });
        }
        match crate::modal::ok_cancel_plain(ui, "OK") {
            Some(true) => go = true,
            Some(false) => cancel = true,
            None => {}
        }
    });
    if licences {
        crate::help::show_licences(s);
    }
    if cancel {
        open = false;
    }
    if go {
        render_chosen(s, settings);
    } else if open {
        s.dialogs.render = Some(settings);
    }
}

/// renderExport, what OK does: the choices kept, FFmpeg looked at, the Main's
/// size, then where to.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn render_chosen(s: &mut State, mut settings: crate::export::RenderSettings) {
    use crate::export::{render_format_filter, render_format_has_sound, render_format_needs_even_size};
    crate::export::keep_settings(&settings);
    let format = settings.format;
    if format >= 2 && format != crate::export::RENDER_FORMAT_HEVC {
        let typed = settings.ffmpeg_path.trim();
        let program = if typed.is_empty() { PathBuf::new() } else { std::path::absolute(typed).unwrap_or_else(|_| PathBuf::from(typed)) };
        let sound = settings.include_audio && render_format_has_sound(format);
        let movie = wavy_media::ffmpeg::FFmpegMovie::of_format(format);
        if let Err(why) = wavy_media::ffmpeg::check_export_ffmpeg(&program, movie, sound, &|| false) {
            s.dialogs.told = Some(("FFmpeg".into(), why));
            return;
        }
        settings.ffmpeg_path = program.to_string_lossy().into_owned();
        crate::export::keep_settings(&settings);
    }
    let (width, height) = (s.scene.width, s.scene.height);
    if width <= 0 || height <= 0 || s.scene.fps <= 0 || s.scene.frames <= 0 || i64::from(width) * i64::from(height) > 33_000_000 {
        s.dialogs.told = Some(("Render".into(), "Invalid Main size or duration.".into()));
        return;
    }
    if render_format_needs_even_size(format) && (width % 2 != 0 || height % 2 != 0) {
        let why = match format {
            0 => "H.264 requires even width and height.",
            6 => "VP9 (WebM) requires even width and height.",
            9 => "H.265 requires even width and height.",
            10 => "AV1 requires even width and height.",
            _ => "ProRes 422 and DNxHR require even width and height.",
        };
        s.dialogs.told = Some(("Render".into(), why.into()));
        return;
    }
    if let Some((w, h)) = crate::export::render_format_smallest(format).filter(|&(w, h)| width < w || height < h) {
        let why = format!("DNxHR needs a Main at least {w} by {h}.");
        s.dialogs.told = Some(("Render".into(), why.into()));
        return;
    }
    let target = if format == 1 {
        rfd::FileDialog::new().set_title("Choose output parent folder").pick_folder().map(|folder| folder.join(format!("WavyFloRender-{}", render_stamp())))
    } else {
        let (name, endings) = render_format_filter(format);
        rfd::FileDialog::new().set_title("Render movie").add_filter(name, endings).save_file().and_then(|chosen| with_ending(chosen, format))
    };
    if let Some(target) = target {
        start_render(s, settings, target);
    }
}

/// The chosen name with its format's ending (an APNG may be .apng as well as
/// .png); a name that changes to one already there is asked about.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn with_ending(chosen: PathBuf, format: i32) -> Option<PathBuf> {
    let extension = crate::export::render_format_extension(format);
    let lower = chosen.to_string_lossy().to_lowercase();
    if lower.ends_with(extension) || (format == 8 && lower.ends_with(".apng")) {
        return Some(chosen);
    }
    let mut name = chosen.into_os_string();
    name.push(extension);
    let target = PathBuf::from(name);
    if target.exists() {
        let answer = rfd::MessageDialog::new()
            .set_title("Replace output?")
            .set_description(target.display().to_string())
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if !matches!(answer, rfd::MessageDialogResult::Yes) {
            return None;
        }
    }
    Some(target)
}

/// yyyyMMdd-HHmmss-zzz by the clock here, as a PNG sequence's folder is named.
#[cfg(windows)]
fn render_stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

/// The same by the clock of the others.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
fn render_stamp() -> String {
    let past = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_millis();
    format!("{}-{past:03}", crate::autosave::clock::written(c"%Y%m%d-%H%M%S"))
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn start_render(s: &mut State, settings: crate::export::RenderSettings, target: PathBuf) {
    s.dialogs.rendering = Some(render_apart(s.scene.clone(), settings, target));
}

/// `scene` rendered to `target` on a thread of its own.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub(crate) fn render_apart(scene: wavy_core::project::Scene, settings: crate::export::RenderSettings, target: PathBuf) -> Rendering {
    let progress = Arc::new(Mutex::new((0, 1, "Preparing render\u{2026}".to_string())));
    let cancel = Arc::new(AtomicBool::new(false));
    let ended = Arc::new(Mutex::new(None));
    let (p, c, e, t) = (progress.clone(), cancel.clone(), ended.clone(), target.clone());
    std::thread::spawn(move || {
        let mut renderer = wavy_render::Renderer::new();
        renderer.set_packs(wavy_render::packs::program_packs(None));
        let result = crate::export::render_to_file(
            &scene,
            &settings,
            &t,
            &mut renderer,
            &mut |done, total, label| {
                *p.lock().unwrap_or_else(|e| e.into_inner()) = (done, total, label.to_string());
                !c.load(Ordering::Relaxed)
            },
            true,
        );
        *e.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
    Rendering { target, progress, cancel, ended }
}

fn rendering(ctx: &egui::Context, s: &mut State) {
    let Some(r) = &s.dialogs.rendering else { return };
    let ended = r.ended.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(result) = ended {
        let target = r.target.display().to_string();
        s.dialogs.rendering = None;
        if result.as_ref().err().is_none_or(|e| e != "Canceled") {
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            crate::queue::ended(ctx, result.is_ok());
        }
        s.dialogs.told = Some(match result {
            Ok(()) => ("Render complete".into(), target),
            Err(e) if e == "Canceled" => return,
            Err(e) => ("Render failed".into(), e),
        });
        return;
    }
    let (done, total, label) = r.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let cancel = r.cancel.clone();
    egui::Window::new("Rendering").collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label(label);
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).show_percentage());
        if ui.button("Cancel").clicked() {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn a_render_named_for_its_format() {
        let named = |chosen: &str, format| with_ending(PathBuf::from(chosen), format).map(|p| p.to_string_lossy().into_owned());
        let there = "Z:/wavy-no-such-folder";
        assert_eq!(named(&format!("{there}/a.mov"), 6), Some(format!("{there}/a.mov.webm")));
        assert_eq!(named(&format!("{there}/a.WEBP"), 7), Some(format!("{there}/a.WEBP")));
        assert_eq!(named(&format!("{there}/a.apng"), 8), Some(format!("{there}/a.apng")));
        assert_eq!(named(&format!("{there}/a"), 8), Some(format!("{there}/a.png")));
        let stamp = render_stamp();
        assert_eq!((stamp.len(), &stamp[8..9], &stamp[15..16]), (19, "-", "-"));
    }

    fn video(name: &str) -> wavy_core::project::Layer {
        let mut l = wavy_core::project::Layer::new();
        l.kind = "video".into();
        l.name = name.into();
        l.duration = 100.0;
        l
    }

    #[test]
    fn speed_ramp_opens_on_a_video_layer_with_a_quarter_second_of_ramp() {
        let mut s = State::for_tests();
        s.scene.fps = 24;
        let mut text = wavy_core::project::Layer::new();
        text.kind = "text".into();
        s.scene.layers.push(Arc::new(text));
        s.chosen = Some(0);
        open_speed_ramp(&mut s);
        assert!(s.dialogs.speed_ramp.is_none());
        assert_eq!(s.status, "Select a video layer to ramp its speed.");
        s.scene.layers.push(Arc::new(video("Shot")));
        s.chosen = Some(1);
        open_speed_ramp(&mut s);
        let d = s.dialogs.speed_ramp.expect("opens");
        assert_eq!((d.place, d.percent, d.ramp, d.hold, d.to_end, d.blend), (0, 25.0, 6, 12, false, false));
        // What was answered last is what it opens with next time.
        s.dialogs.speed_ramp_kept = Some(RampDraft { percent: 40.0, ..d });
        open_speed_ramp(&mut s);
        assert_eq!(s.dialogs.speed_ramp.expect("opens").percent, 40.0);
    }

    #[test]
    fn spread_wants_two_layers_and_opens_with_the_main_width() {
        let mut s = State::for_tests();
        s.scene.width = 1000;
        s.scene.layers.push(Arc::new(video("A")));
        s.chosen = Some(0);
        open_spread(&mut s);
        assert!(s.dialogs.spread.is_none());
        assert_eq!(s.dialogs.told.as_ref().map(|t| t.0.as_str()), Some("Spread Layers in Depth"));
        s.scene.layers.push(Arc::new(video("B")));
        s.picked = [0, 1].into_iter().collect();
        s.chosen = Some(0);
        open_spread(&mut s);
        let d = s.dialogs.spread.expect("opens");
        // No camera yet: one to drift sideways by a twenty-fifth of the frame.
        assert_eq!((d.near, d.far, d.camera, d.move_by, d.has_camera), (0.0, 1000.0, 2, 40.0, false));
        assert_eq!(suggested_move(1000.0, 0.0, 3), (50.0f64 * 1000.0 / 36.0 / 7.0).round());
    }
}
