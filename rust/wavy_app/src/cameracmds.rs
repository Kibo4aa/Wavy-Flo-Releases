//! Layer > Camera: Create Orbit Empty, Look at / Keep Aimed at / Focus on /
//! Follow Focus on the Selected Layer, Fit Depth Fog, Rack Focus, Dolly Zoom,
//! Handheld Camera, Camera on Beats and Camera Moves -- the work is in
//! wavy_core::camera; this asks what it needs and tells what it did.

use crate::modal::ShowModal as _;
use eframe::egui::{self, RichText};
use wavy_core::camera::{self, BeatOptions};
use wavy_core::chan;
use wavy_core::mmdcamera;
use wavy_core::project::frame::Frames;
use wavy_core::project::{Scene, Wtf8};

use crate::app::State;
use crate::theme;

/// What a camera dialog is asking, kept while it is open.
#[derive(Clone, Debug)]
pub enum Draft {
    Rack { camera: usize, subject: usize, frames: i32 },
    Dolly { camera: usize, subject: usize, push: bool, share: f64, frames: i32, eased: bool },
    Handheld { camera: usize, style: usize, amount: f64, speed: f64 },
    Beats { camera: usize, shake: usize, options: BeatOptions, beats: usize, by_hand: usize, hand_free: bool },
    /// Import Camera Motion (.chan): the file read, and how it is to be taken.
    ChanImport { name: String, text: String, count: usize, first: f64, last: f64, view_given: bool, form: ChanForm, start: i32 },
    /// Import MMD Camera Motion (.vmd): the file read, where it starts and the
    /// 3D model it frames, among `models` (place and name).
    VmdImport { name: String, data: Vec<u8>, keys: usize, first: i32, frames: i32, start: i32, fit: Option<usize>, models: Vec<(usize, String)> },
    /// Export Camera Motion (.chan): the camera, the frames, how it is written.
    ChanExport { camera: usize, from: i32, to: i32, play_range: bool, form: ChanForm, first_number: i32 },
    /// Camera Moves: which move (in camera::CAMERA_MOVES), by how much, over
    /// how many frames, eased how (in EASES), and with motion blur or not.
    Move { camera: usize, kind: usize, amount: f64, frames: i32, ease: usize, blur: bool },
}

/// The eases Camera Moves offers: what the dialog says, the key's ease name.
const EASES: [(&str, &str); 4] = [("Ease In and Out", "easeInOut"), ("Ease Out (slow to arrive)", "easeOut"), ("Ease In (slow to leave)", "easeIn"), ("Linear", "linear")];

/// A move's own amount, length, ease and motion blur, for `camera`.
fn move_defaults(s: &State, camera: usize, kind: usize) -> (f64, i32, usize, bool) {
    let m = &camera::CAMERA_MOVES[kind];
    let frames = (m.seconds * f64::from(s.scene.fps.max(1))).round().max(1.0) as i32;
    let ease = EASES.iter().position(|e| e.1 == m.ease).unwrap_or(0);
    (camera::camera_move_default(&s.scene, camera, kind), frames, ease, m.blur)
}

/// Layer > Camera > Camera Moves > `move_name`: its dialog, the amount and
/// length it starts with suited to the camera and the Main.
pub fn open_camera_move(s: &mut State, move_name: &str) {
    let Some(kind) = camera::CAMERA_MOVES.iter().position(|m| m.name == move_name) else { return };
    let (camera, _) = camera::camera_for_command(&s.scene, &s.targets());
    let Some(camera) = camera else {
        s.status = "Add a camera (Layer > New > Add Camera), or select one, to move it.".into();
        return;
    };
    let (amount, frames, ease, blur) = move_defaults(s, camera, kind);
    s.dialogs.camera = Some(Draft::Move { camera, kind, amount, frames, ease, blur });
}

/// An amount as the status says it: whole where it is whole.
fn said_amount(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

/// The rows Import and Export Camera Motion share: the turn order, the up
/// axis and how long a unit is.
#[derive(Clone, Debug, PartialEq)]
pub struct ChanForm {
    pub order: usize,
    pub z_up: bool,
    pub unit: f64,
}

impl Default for ChanForm {
    fn default() -> ChanForm {
        ChanForm { order: 0, z_up: false, unit: 100.0 }
    }
}

impl ChanForm {
    fn show(&mut self, ui: &mut egui::Ui) {
        ui.label("Turn Order");
        let name = |k: usize| match chan::ORDERS[k] {
            "XYZ" => "XYZ (Blender)".to_string(),
            "ZXY" => "ZXY (Nuke)".to_string(),
            other => other.to_string(),
        };
        egui::ComboBox::from_id_salt("chan order").selected_text(name(self.order)).show_ui(ui, |ui| {
            for k in 0..chan::ORDERS.len() {
                ui.selectable_value(&mut self.order, k, name(k));
            }
        });
        ui.end_row();
        ui.label("Up Axis");
        egui::ComboBox::from_id_salt("chan up").selected_text(if self.z_up { "Z (Blender's own axes)" } else { "Y (Nuke, most .chan files)" }).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.z_up, false, "Y (Nuke, most .chan files)");
            ui.selectable_value(&mut self.z_up, true, "Z (Blender's own axes)");
        });
        ui.end_row();
        ui.label("A Unit Is");
        ui.add(crate::params::DialogNumber::new(&mut self.unit).range(0.001..=100_000.0).max_decimals(3).suffix(" pixels"));
        ui.end_row();
    }
}

/// The change made on a copy of the Main, and taken as one undo step when it
/// did something.
fn apply(s: &mut State, f: impl FnOnce(&mut Scene) -> bool) -> bool {
    let mut next = s.scene.clone();
    if !f(&mut next) {
        return false;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.mark();
    true
}

fn name(s: &State, i: usize) -> String {
    s.scene.layers.get(i).map(|l| l.name.to_string()).unwrap_or_default()
}

/// The camera a command works on and the layer it is aimed at, said to the
/// person when either is missing.
fn camera_and_subject(s: &mut State, no_camera: &str, no_subject: &str) -> Option<(usize, usize)> {
    let (camera, subject) = camera::camera_for_command(&s.scene, &s.targets());
    match (camera, subject) {
        (Some(c), Some(l)) => Some((c, l)),
        (None, _) => {
            s.status = no_camera.into();
            None
        }
        (Some(_), None) => {
            s.status = no_subject.into();
            None
        }
    }
}

/// Layer > Camera > Create Orbit Empty.
pub fn create_orbit_empty(s: &mut State) {
    let (camera, _) = camera::camera_for_command(&s.scene, &s.targets());
    let Some(camera) = camera else {
        s.status = "Add a camera, or select one, to orbit.".into();
        return;
    };
    let camera_name = name(s, camera);
    let group = s.group.clone();
    let mut made = None;
    if apply(s, |scene| {
        made = camera::create_orbit_empty(scene, camera, &group);
        made.is_some()
    }) {
        if let Some(at) = made {
            s.picked = [at].into_iter().collect();
            s.chosen = Some(at);
            s.status = format!("Turn {} to swing {camera_name} round the point it is focused on.", name(s, at));
        }
    }
}

/// Layer > Camera > Look at Selected Layer.
pub fn look_at(s: &mut State) {
    let Some((camera, subject)) = camera_and_subject(s, "Add a camera to point at the selected layer.", "Select the layer to point the camera at.") else { return };
    let mut why = None;
    if apply(s, |scene| match camera::look_at(scene, camera, subject) {
        Ok(()) => true,
        Err(e) => {
            why = Some(e);
            false
        }
    }) {
        s.status = format!("{} turned to look at {}.", name(s, camera), name(s, subject));
    } else if let Some(e) = why {
        s.status = e.into();
    }
}

/// Layer > Camera > Focus on Selected Layer.
pub fn focus_on(s: &mut State) {
    let Some((camera, subject)) = camera_and_subject(s, "Add a camera to focus on the selected layer.", "Select the layer to focus the camera on.") else { return };
    let mut result = None;
    apply(s, |scene| {
        let r = camera::focus_on(scene, camera, subject);
        let changed = matches!(r, Ok(Some(_)));
        result = Some(r);
        changed
    });
    match result {
        Some(Ok(Some(depth))) => s.status = format!("{} focused on {}, {depth:.1} px ahead.", name(s, camera), name(s, subject)),
        Some(Err(e)) => s.status = e.into(),
        _ => {}
    }
}

/// Layer > Camera > Follow Focus on Selected Layer.
pub fn follow_focus(s: &mut State) {
    let Some((camera, subject)) = camera_and_subject(s, "Add a camera to follow focus on the selected layer.", "Select the layer for the camera to keep in focus.") else { return };
    let mut stopped = false;
    apply(s, |scene| {
        stopped = camera::follow_focus(scene, camera, subject);
        true
    });
    let (c, f) = (name(s, camera), name(s, subject));
    s.status = if stopped {
        format!("{c} no longer follows {f}.")
    } else if s.scene.layers[camera].dof_enabled {
        format!("{c} keeps {f} in focus.")
    } else {
        format!("{c} keeps {f} in focus once its Depth of Field is on (Lens).")
    };
}

/// Layer > Camera > Keep Aimed at Selected Layer: the selected cameras and
/// Spot or Sun lights -- with none selected, the camera the Main is seen
/// through -- keep aimed at the first other selected layer; asked again with
/// that layer, they stop.
pub fn keep_aimed(s: &mut State) {
    let mut aimers = Vec::new();
    let mut subject = None;
    for i in s.targets() {
        let l = &s.scene.layers[i];
        if l.kind == "camera" || l.kind == "light" {
            aimers.push(i);
        } else if subject.is_none() && l.kind != "audio" {
            subject = Some(i);
        }
    }
    if aimers.is_empty() {
        if let (Some(c), _) = camera::camera_for_command(&s.scene, &[]) {
            aimers.push(c);
        }
    }
    let (false, Some(subject)) = (aimers.is_empty(), subject) else {
        s.status = if aimers.is_empty() {
            "Add a camera, or select a Spot or Sun light, to keep aimed at the selected layer.".into()
        } else {
            "Select the layer to keep aimed at, as well.".into()
        };
        return;
    };
    let target = s.scene.layers[subject].id.clone();
    // Asked again with the layer they keep aimed at, they stop.
    let again = aimers.iter().all(|&i| s.scene.layers[i].aim_at_id() == target);
    let asked = if again { Wtf8::new() } else { target };
    set_keep_aimed(s, &aimers, &asked);
}

/// setKeepAimed: the one undo step behind it, said to the person.
pub fn set_keep_aimed(s: &mut State, aimers: &[usize], target: &Wtf8) -> bool {
    let mut said = Err(String::new());
    let done = apply(s, |scene| {
        said = camera::set_keep_aimed(scene, aimers, target);
        said.is_ok()
    });
    match said {
        Ok(text) => s.status = text,
        Err(text) => s.status = text,
    }
    done
}

/// Layer > Camera > Fit Depth Fog to Selected Layers.
pub fn fit_depth_fog(s: &mut State) {
    let (camera, _) = camera::camera_for_command(&s.scene, &s.targets());
    let Some(camera) = camera else {
        s.status = "Add a camera to fit its Depth Fog to the selected layers.".into();
        return;
    };
    let layers = s.targets();
    let mut result = None;
    apply(s, |scene| {
        let r = camera::fit_depth_fog(scene, camera, &layers);
        let ok = r.is_ok();
        result = Some(r);
        ok
    });
    match result {
        Some(Ok((start, end))) => s.status = format!("{}'s Depth Fog begins {start:.0} px ahead and is full at {end:.0} px.", name(s, camera)),
        Some(Err(e)) => s.status = e.into(),
        None => {}
    }
}

/// Layer > Camera > Rack Focus to Selected Layer.
pub fn open_rack_focus(s: &mut State) {
    let Some((camera, subject)) = camera_and_subject(s, "Add a camera to pull focus to the selected layer.", "Select the layer to pull focus to.") else { return };
    let frames = ((f64::from(s.scene.fps) * 0.75).round() as i32).max(1);
    s.dialogs.camera = Some(Draft::Rack { camera, subject, frames });
}

/// Layer > Camera > Dolly Zoom on Selected Layer.
pub fn open_dolly_zoom(s: &mut State) {
    let Some((camera, subject)) = camera_and_subject(s, "Add a camera to dolly-zoom on the selected layer.", "Select the layer to keep the same size as the camera moves.") else { return };
    s.dialogs.camera = Some(Draft::Dolly { camera, subject, push: true, share: 50.0, frames: (s.scene.fps * 2).max(1), eased: true });
}

/// Layer > Camera > Handheld Camera.
pub fn open_handheld(s: &mut State) {
    let (camera, _) = camera::camera_for_command(&s.scene, &s.targets());
    let Some(camera) = camera else {
        s.status = "Add a camera to shake it as one held by hand.".into();
        return;
    };
    s.dialogs.camera = Some(Draft::Handheld { camera, style: 0, amount: 100.0, speed: 100.0 });
}

/// Layer > Camera > Camera on Beats.
pub fn open_camera_on_beats(s: &mut State) {
    let (camera, _) = camera::camera_for_command(&s.scene, &s.targets());
    let Some(camera) = camera else {
        s.status = "Add a camera to move it on the beat.".into();
        return;
    };
    let beats = s.scene.markers.iter().filter(|m| m.beat).count();
    let by_hand = s.scene.markers.len() - beats;
    if beats + by_hand == 0 {
        s.dialogs.told = Some((
            "Camera on Beats".into(),
            "There are no markers to hit: detect the beats first (Composition > Detect Beats from Audio), or add markers with *.".into(),
        ));
        return;
    }
    let options = BeatOptions { hand_markers_too: beats == 0, ..BeatOptions::default() };
    s.dialogs.camera = Some(Draft::Beats { camera, shake: 3, options, beats, by_hand, hand_free: beats > 0 && by_hand > 0 });
}

/// View > 3D View: the viewer looks at the Main from a side (1 Front to 6
/// Back), or through its camera again (0). Choosing a side again frames it
/// afresh. Never saved, never rendered.
pub fn show_three_d_view(s: &mut State, view: usize) {
    use wavy_core::view3d;
    let view = view.min(view3d::COUNT - 1);
    // A drag across the side left is over, and the side chosen framed afresh.
    crate::sideview::release(s);
    s.viewer.side.look_from(view);
    s.panes.fresh = None;
    s.drawn = None;
    if view == 0 {
        s.status = "The viewer looks through the Main's camera again.".into();
        return;
    }
    let any = s.scene.layers.iter().any(|l| l.three_d && l.kind != "audio" && !l.is_structure());
    s.status = format!(
        "{}: the Main looked at from {}; the Select tool moves its 3D layers across it. F12 goes back to the camera.{}",
        view3d::title(view),
        view3d::from_where(view),
        if any { "" } else { " No layer of this Main is 3D yet." }
    );
}

/// Whether the viewer looks from this view.
pub fn is_three_d_view(s: &State, view: usize) -> bool {
    s.viewer.side.view == view
}

/// View > 3D View > New Camera from This View: a camera layer standing where
/// the viewer looks from -- a side, or the Custom View turned to a shot -- so
/// what was found there becomes the Main's own view, with the zoom the view
/// had. The viewer then looks through it; one undo takes it away.
pub fn camera_from_three_d_view(s: &mut State) {
    use wavy_core::view3d;
    let view = s.viewer.side.view;
    if view == 0 {
        s.status = "Look at the Main from a side or from the Custom View first: View > 3D View.".into();
        return;
    }
    let base = if s.group.is_empty() { s.scene.clone() } else { wavy_core::edit::composition_scene(&s.scene, &s.group) };
    let framed = crate::preview::side_box(s, &base);
    let mut shown = base;
    view3d::aim(&mut shown, view, &framed, 0.8, s.viewer.side.yaw, s.viewer.side.pitch);
    let Some((place, zoom)) = view3d::camera_place_from_view(&shown) else { return };
    let title = view3d::title(view);
    let name = format!("Camera from {title}");
    let group = s.group.clone();
    let width = f64::from(s.scene.width.max(1));
    let middle = [0, 1, 2].map(|i| f64::from(framed.low[i] + framed.high[i]) / 2.0);
    let made = s.change(|scene| {
        let at = wavy_core::edit::add_layer(scene, "camera", &group)?;
        let l = std::sync::Arc::make_mut(&mut scene.layers[at]);
        use wavy_core::project::slot;
        l.p[slot::POSITION_X].base = place.x;
        l.p[slot::POSITION_Y].base = place.y;
        l.p[slot::POSITION_Z].base = place.z;
        l.p[slot::ROTATION_X].base = place.rotation_x;
        l.p[slot::ROTATION_Y].base = place.rotation_y;
        l.p[slot::ROTATION].base = place.rotation_z;
        l.p[slot::CAMERA_ZOOM].base = zoom;
        l.lens_focal_length = zoom * 36.0 / width;
        // Focused where the view was aimed: the middle of what it framed.
        l.dof_focus_distance = ((place.x - middle[0]).powi(2) + (place.y - middle[1]).powi(2) + (place.z - middle[2]).powi(2)).sqrt();
        l.name = Wtf8::from(name.clone());
        Some(at)
    });
    if let Some(at) = made {
        s.picked = [at].into_iter().collect();
        s.chosen = Some(at);
        s.viewer.side.view = 0;
        s.drawn = None;
        s.status = format!("{name} now frames the Main as the {title} did. Undo takes it away.");
    }
}

/// Layer > Camera > Import Camera Motion (.chan, or an FBX's camera): the
/// file asked for and read, then how to take it.
pub fn open_import_chan(s: &mut State) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Import Camera Motion")
        .add_filter("Camera motion", &["chan", "fbx"])
        .add_filter("Camera motion (.chan)", &["chan"])
        .add_filter("FBX camera", &["fbx"])
        .add_filter("Text", &["txt"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    let mut name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = match std::fs::metadata(&path) {
        Ok(m) if m.len() <= 512 * 1024 * 1024 => std::fs::read(&path).ok(),
        _ => None,
    };
    let Some(bytes) = bytes else {
        s.status = format!("Import Camera Motion: {} could not be read.", path.display());
        return;
    };
    // An FBX: its first camera, a line a frame of the Main.
    let fbx = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fbx")) || bytes.starts_with(b"Kaydara FBX");
    let text = if fbx {
        match wavy_render::model::fbx::camera_chan(&bytes, f64::from(s.scene.fps.max(1))) {
            Ok((text, camera)) => {
                if !camera.trim().is_empty() && !camera.trim().eq_ignore_ascii_case("camera") {
                    name = camera;
                }
                text
            }
            Err(why) => {
                s.status = format!("Import Camera Motion: {} cannot be used: {why}.", path.display());
                return;
            }
        }
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    match chan::lines_of(&text) {
        Ok(lines) => {
            let (first, last) = (lines[0].frame, lines[lines.len() - 1].frame);
            s.dialogs.camera = Some(Draft::ChanImport { name, count: lines.len(), first, last, view_given: chan::view_given(&lines), text, form: ChanForm::default(), start: 0 });
        }
        Err(why) => s.status = format!("Import Camera Motion: {why}"),
    }
}

/// Layer > Camera > Import MMD Camera Motion (.vmd): the file asked for and
/// read, then where its first frame lands.
pub fn open_import_vmd(s: &mut State) {
    let mut dialog = rfd::FileDialog::new().set_title("Import MMD Camera Motion").add_filter("MMD camera motion", &["vmd"]).add_filter("All files", &["*"]);
    let kept = wavy_script::settings::app_get("mmdCamera", "folder");
    if !kept.is_undef() && std::path::Path::new(&kept.string()).is_dir() {
        dialog = dialog.set_directory(kept.string());
    }
    let Some(path) = dialog.pick_file() else { return };
    if let Some(folder) = path.parent() {
        wavy_script::settings::app_set("mmdCamera", "folder", &wavy_script::V::from(folder.to_string_lossy().replace('\\', "/")));
    }
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let data = match std::fs::metadata(&path) {
        Ok(m) if m.len() <= 256 * 1024 * 1024 => std::fs::read(&path).ok(),
        _ => None,
    };
    let Some(data) = data else {
        s.status = format!("Import MMD Camera Motion: {} could not be read.", path.display());
        return;
    };
    match mmdcamera::read_camera(&data) {
        Ok(read) => {
            let (first, frames) = (read.keys[0].frame, read.keys[read.keys.len() - 1].frame + 1);
            let models: Vec<(usize, String)> = s.scene.layers.iter().enumerate().filter(|(_, l)| l.kind == "model").map(|(i, l)| (i, l.name.to_string())).collect();
            // The model chosen, else the first.
            let fit = models.iter().find(|m| Some(m.0) == s.chosen).or(models.first()).map(|m| m.0);
            let start = start_of(s, fit);
            s.dialogs.camera = Some(Draft::VmdImport { name, keys: read.keys.len(), first, frames, data, start, fit, models });
        }
        Err(why) => s.status = format!("Import MMD Camera Motion: the file cannot be used: {why}."),
    }
}

/// Where the motion starts to keep step with the model's dance: where its
/// layer starts, 0 with no model.
fn start_of(s: &State, fit: Option<usize>) -> i32 {
    fit.and_then(|i| s.scene.layers.get(i)).map_or(0, |l| (l.start.round() as i64).clamp(0, 10_000_000) as i32)
}

/// Layer > Camera > Export Camera Motion (.chan).
pub fn open_export_chan(s: &mut State) {
    let Some(camera) = chan::camera_to_export(&s.scene, s.chosen) else {
        s.status = "Export Camera Motion: this Main has no camera. Add one (Layer > New > Add Camera), or select it.".into();
        return;
    };
    let l = &s.scene.layers[camera];
    let (start, end) = (l.start, l.start + l.duration);
    let from = s.scene.play_first().max((start - 1e-9).ceil() as i32);
    let to = s.scene.play_last().min((end - 1e-9).ceil() as i32 - 1);
    if to < from {
        s.status = format!("Export Camera Motion: {} is on none of the frames to export.", l.name);
        return;
    }
    s.dialogs.camera = Some(Draft::ChanExport { camera, from, to, play_range: s.scene.has_play_range(), form: ChanForm::default(), first_number: 1 });
}

fn percent(ui: &mut egui::Ui, value: &mut f64, most: f64) {
    ui.add(crate::params::DialogNumber::new(value).range(0.0..=most).speed(1.0).suffix(" %").max_decimals(0));
}

/// The camera dialogs.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.camera.take() else { return };
    let title = match draft {
        Draft::Rack { .. } => "Rack Focus to Selected Layer",
        Draft::Dolly { .. } => "Dolly Zoom on Selected Layer",
        Draft::Handheld { .. } => "Handheld Camera",
        Draft::Beats { .. } => "Camera on Beats",
        Draft::ChanImport { .. } => "Import Camera Motion",
        Draft::VmdImport { .. } => "Import MMD Camera Motion",
        Draft::ChanExport { .. } => "Export Camera Motion",
        Draft::Move { .. } => "Camera Moves",
    };
    let mut open = true;
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        match &mut draft {
            Draft::Rack { frames, .. } => {
                ui.horizontal(|ui| {
                    ui.label("Over this many frames:");
                    ui.add(crate::params::DialogNumber::new(frames).range(1..=100_000));
                });
            }
            Draft::Dolly { push, share, frames, eased, .. } => {
                egui::Grid::new("dolly zoom").num_columns(2).show(ui, |ui| {
                    ui.label("Move");
                    let before = *push;
                    egui::ComboBox::from_id_salt("dolly way").selected_text(if *push { "Push In, toward the layer" } else { "Pull Out, away from the layer" }).show_ui(ui, |ui| {
                        ui.selectable_value(push, true, "Push In, toward the layer");
                        ui.selectable_value(push, false, "Pull Out, away from the layer");
                    });
                    if before != *push {
                        *share = share.clamp(1.0, if *push { 90.0 } else { 400.0 });
                    }
                    ui.end_row();
                    ui.label("How Far");
                    ui.add(crate::params::DialogNumber::new(share).range(1.0..=if *push { 90.0 } else { 400.0 }).max_decimals(0).suffix(" % of the way to it"));
                    ui.end_row();
                    ui.label("Over");
                    ui.add(crate::params::DialogNumber::new(frames).range(1..=100_000).suffix(" frames"));
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(eased, "Ease in and out");
                    ui.end_row();
                });
                ui.label(RichText::new("The camera moves while its Zoom changes with it: the layer stays the size it is, and all that is nearer or further swells or shrinks round it.").color(theme::QUIET()));
            }
            Draft::Handheld { style, amount, speed, .. } => {
                egui::Grid::new("handheld").num_columns(2).show(ui, |ui| {
                    ui.label("Style");
                    let names = ["Steady Hands", "Walking", "Running", "Earthquake", "No Shake"];
                    egui::ComboBox::from_id_salt("handheld style").selected_text(names[*style]).show_ui(ui, |ui| {
                        for (k, n) in names.iter().enumerate() {
                            ui.selectable_value(style, k, *n);
                        }
                    });
                    ui.end_row();
                    ui.add_enabled_ui(*style < 4, |ui| {
                        ui.label("Amount");
                    });
                    ui.add_enabled_ui(*style < 4, |ui| percent(ui, amount, 1000.0));
                    ui.end_row();
                    ui.add_enabled_ui(*style < 4, |ui| {
                        ui.label("Speed");
                    });
                    ui.add_enabled_ui(*style < 4, |ui| {
                        ui.add(crate::params::DialogNumber::new(speed).range(10.0..=1000.0).max_decimals(0).suffix(" %"));
                    });
                    ui.end_row();
                });
                ui.label(RichText::new("Position and Rotation wander as a camera held by hand does. The camera's Shake Amount slider says how much: key it to calm the shot, or to shake it harder on a hit.").color(theme::QUIET()));
            }
            Draft::Beats { shake, options, beats, by_hand, hand_free, .. } => {
                egui::Grid::new("camera on beats").num_columns(2).show(ui, |ui| {
                    ui.label("Shake");
                    let names = ["Steady Hands", "Walking", "Running", "Earthquake", "No Shake (Zoom Punch only)"];
                    egui::ComboBox::from_id_salt("beats shake").selected_text(names[*shake]).show_ui(ui, |ui| {
                        for (k, n) in names.iter().enumerate() {
                            ui.selectable_value(shake, k, *n);
                        }
                    });
                    ui.end_row();
                    ui.label("Shake between hits");
                    percent(ui, &mut options.calm_percent, 1000.0);
                    ui.end_row();
                    ui.label("Shake on a hit");
                    percent(ui, &mut options.hit_percent, 2000.0);
                    ui.end_row();
                    ui.label("Zoom punch (0 = none)");
                    percent(ui, &mut options.punch_percent, 100.0);
                    ui.end_row();
                    ui.label("Settles in");
                    ui.add(crate::params::DialogNumber::new(&mut options.settle_frames).range(1..=240).suffix(" frames"));
                    ui.end_row();
                    ui.label("On");
                    let every = |n: i32| match n {
                        1 => "Every beat".to_string(),
                        n => format!("Every {n}{} beat", if n == 2 { "nd" } else { "th" }),
                    };
                    egui::ComboBox::from_id_salt("beats every").selected_text(every(options.every_nth)).show_ui(ui, |ui| {
                        for n in [1, 2, 4, 8] {
                            ui.selectable_value(&mut options.every_nth, n, every(n));
                        }
                    });
                    ui.end_row();
                });
                ui.add_enabled(*hand_free, egui::Checkbox::new(&mut options.hand_markers_too, "Hit the markers placed by hand too"));
                ui.label(RichText::new(format!("{beats} beat markers, {by_hand} placed by hand. The Shake Amount and Zoom Punch sliders are keyed on the hits; move their keys or change their values in the timeline.")).color(theme::QUIET()));
            }
            Draft::ChanImport { count, first, last, view_given, form, start, .. } => {
                egui::Grid::new("chan import").num_columns(2).show(ui, |ui| {
                    form.show(ui);
                    ui.label("First Line on Frame");
                    ui.add(crate::params::DialogNumber::new(start).range(0..=10_000_000));
                    ui.end_row();
                });
                let view = if *view_given { "with the field of view" } else { "without a field of view (the camera keeps a 50 mm lens)" };
                ui.label(RichText::new(format!("{count} lines, the file's frames {first} to {last}, {view}. A new camera is keyed on each.")).color(theme::QUIET()));
            }
            Draft::VmdImport { keys, first, frames, start, fit, models, .. } => {
                egui::Grid::new("vmd import").num_columns(2).show(ui, |ui| {
                    const NONE: &str = "No model (MMD's origin under the middle)";
                    ui.label("Fit To");
                    let shown = models.iter().find(|m| Some(m.0) == *fit).map_or(NONE, |m| m.1.as_str());
                    let before = *fit;
                    egui::ComboBox::from_id_salt("vmd fit")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(fit, None, NONE);
                            for (i, name) in models.iter() {
                                ui.selectable_value(fit, Some(*i), name);
                            }
                        })
                        .response
                        .on_hover_text(
                            "The 3D model layer the camera frames as MMD's would, as that layer plays MMD dances: as large as \
                             the model is and where it stands now. With no model, MMD's origin is under the middle of the \
                             Main and its first look sees the Main as it is.",
                        );
                    if *fit != before {
                        *start = start_of(s, *fit);
                    }
                    ui.end_row();
                    ui.label("Motion Starts on Frame");
                    ui.add(crate::params::DialogNumber::new(start).range(0..=10_000_000))
                        .on_hover_text("The Main frame the motion's frame 0 lands on: where the model layer starts, for its dance and the camera to keep in step.");
                    ui.end_row();
                });
                let last = *frames - 1;
                ui.label(
                    RichText::new(format!(
                        "{keys} camera keys, MMD frames {first} to {last} ({:.1} s). A new camera is keyed on the frames of the Main; MMD's cuts stay cuts.",
                        f64::from(last) / 30.0
                    ))
                    .color(theme::QUIET()),
                );
            }
            Draft::Move { camera, kind, amount, frames, ease, blur } => {
                egui::Grid::new("camera move").num_columns(2).show(ui, |ui| {
                    ui.label("Move");
                    let before = *kind;
                    egui::ComboBox::from_id_salt("camera move kind").selected_text(camera::CAMERA_MOVES[*kind].name).show_ui(ui, |ui| {
                        for (k, m) in camera::CAMERA_MOVES.iter().enumerate() {
                            ui.selectable_value(kind, k, m.name);
                        }
                    });
                    // Another move: its own amount, length, ease and blur.
                    if *kind != before {
                        (*amount, *frames, *ease, *blur) = move_defaults(s, *camera, *kind);
                    }
                    ui.end_row();
                    let m = &camera::CAMERA_MOVES[*kind];
                    let (least, most) = match m.how {
                        camera::Move::Zoom => (1.0, 10_000.0),
                        camera::Move::Slide { .. } => (-100_000.0, 100_000.0),
                        _ => (-3600.0, 3600.0),
                    };
                    ui.label("By");
                    ui.add(crate::params::DialogNumber::new(amount).range(least..=most).max_decimals(1).suffix(m.unit));
                    ui.end_row();
                    ui.label("Over");
                    ui.add(crate::params::DialogNumber::new(frames).range(1..=100_000).suffix(" frames"));
                    ui.end_row();
                    ui.label("Ease");
                    egui::ComboBox::from_id_salt("camera move ease").selected_text(EASES[*ease].0).show_ui(ui, |ui| {
                        for (k, e) in EASES.iter().enumerate() {
                            ui.selectable_value(ease, k, e.0);
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(blur, "Motion blur on for the 3D layers it sees").on_hover_text("Switches the Main's motion blur on, and each 3D layer's: a fast move then streaks.");
                    ui.end_row();
                });
                let m = &camera::CAMERA_MOVES[*kind];
                let c = s.scene.layers.get(*camera).map(|l| l.name.to_string()).unwrap_or_default();
                ui.label(RichText::new(format!("{} Keyed on {c} from the playhead.", m.about)).color(theme::QUIET()));
            }
            Draft::ChanExport { camera, from, to, play_range, form, first_number } => {
                egui::Grid::new("chan export").num_columns(2).show(ui, |ui| {
                    form.show(ui);
                    ui.label("Number the First Frame");
                    ui.add(crate::params::DialogNumber::new(first_number).range(-10_000_000..=10_000_000));
                    ui.end_row();
                });
                let name = s.scene.layers.get(*camera).map(|l| l.name.to_string()).unwrap_or_default();
                ui.label(RichText::new(format!("{name} on Main frames {from} to {to}{}: a line a frame, its field of view last.", if *play_range { " (the Play Range)" } else { "" })).color(theme::QUIET()));
            }
        }
        let row = if matches!(draft, Draft::Rack { .. } | Draft::Beats { .. }) { crate::modal::ok_cancel } else { crate::modal::ok_cancel_plain };
        if let Some(ok) = row(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => accept(s, &draft),
        Some(false) => {}
        None if open => s.dialogs.camera = Some(draft),
        None => {}
    }
}

/// What the dialog asked, done.
fn accept(s: &mut State, draft: &Draft) {
    match draft {
        Draft::Rack { camera, subject, frames } => {
            let (c, l) = (name(s, *camera), name(s, *subject));
            let (camera, subject, frames) = (*camera, *subject, *frames);
            if apply(s, |scene| camera::rack_focus(scene, camera, subject, frames)) {
                s.status = format!("{c} pulls focus to {l} over {frames} frames.");
            } else {
                s.status = format!("{l} is not ahead of {c} then.");
            }
        }
        Draft::Dolly { camera, subject, push, share, frames, eased } => {
            let (c, l) = (name(s, *camera), name(s, *subject));
            let (camera, subject, frames, eased) = (*camera, *subject, *frames, *eased);
            let signed = if *push { 1.0 } else { -1.0 } * share / 100.0;
            if apply(s, |scene| camera::dolly_zoom(scene, camera, subject, signed, frames, eased)) {
                s.status = format!("{l} stays the size it is as {c} {}.", if signed > 0.0 { "pushes in" } else { "pulls out" });
            } else {
                s.status = format!("{l} is not ahead of {c}.");
            }
        }
        Draft::Handheld { camera, style, amount, speed } => {
            let c = name(s, *camera);
            let camera = *camera;
            let chosen = if *style >= 4 { -1 } else { *style as i32 };
            let (amount, speed) = (*amount, *speed);
            let mut changed = 0;
            apply(s, |scene| {
                changed = camera::handheld_camera(scene, camera, chosen, amount, speed);
                changed > 0
            });
            s.status = if chosen < 0 {
                format!("{c} is steady again.")
            } else if changed <= 0 {
                format!("{c}'s Position and Rotation have expressions of their own.")
            } else {
                format!("{c} is held by hand: {}.", camera::SHAKE_STYLES[chosen as usize])
            };
        }
        Draft::ChanImport { name, text, form, start, .. } => {
            let (order, z_up, unit, start, group) = (chan::ORDERS[form.order], form.z_up, form.unit, *start, s.group.clone());
            let mut said = Err(String::new());
            let mut at = None;
            apply(s, |scene| {
                said = chan::import_camera(scene, text, name, order, z_up, unit, start, &group);
                at = said.is_ok().then_some(scene.selected as usize);
                said.is_ok()
            });
            match said {
                Ok(text) => {
                    s.status = text;
                    s.picked = at.into_iter().collect();
                    s.chosen = at;
                }
                Err(why) => s.status = format!("Import Camera Motion: {why}"),
            }
        }
        Draft::VmdImport { name, data, start, fit, .. } => {
            let (start, group) = (*start, s.group.clone());
            let fitted = fit.and_then(|li| s.scene.layers.get(li).map(|l| (li, l.kind == "model", l.name.to_string())));
            let mut said = Err(String::new());
            let mut at = None;
            if fitted.as_ref().is_some_and(|f| !f.1) {
                s.status = "Import MMD Camera Motion: the layer to fit the camera to is not a 3D model.".into();
                return;
            }
            apply(s, |scene| {
                let li = fitted.as_ref().map(|f| f.0);
                // MMD's space is left-handed: its z the other way round.
                let places = move |scene: &Scene, count: usize| -> Option<Vec<mmdcamera::Place>> {
                    let frames = Frames::new(scene);
                    (0..count)
                        .map(|n| {
                            let m = wavy_render::model::place::motion_to_main(&frames, li?, f64::from(start) + n as f64, 11.6)?.m;
                            Some(std::array::from_fn(|r| [f64::from(m[0][r]), f64::from(m[1][r]), -f64::from(m[2][r]), f64::from(m[3][r])]))
                        })
                        .collect()
                };
                let fit = fitted.as_ref().map(|f| mmdcamera::Fit { name: f.2.clone(), places: &places });
                said = mmdcamera::import_camera_fitted(scene, data, name, start, &group, fit);
                at = said.is_ok().then_some(scene.selected as usize);
                said.is_ok()
            });
            match said {
                Ok(text) => {
                    s.status = text;
                    s.picked = at.into_iter().collect();
                    s.chosen = at;
                }
                Err(why) => s.status = format!("Import MMD Camera Motion: {why}"),
            }
        }
        Draft::ChanExport { camera, from, to, form, first_number, .. } => {
            let name = name(s, *camera);
            let mut base: String = name.trim().chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
            if base.is_empty() {
                base = "Camera".into();
            }
            let text = match chan::export_camera(&s.scene, *camera, chan::ORDERS[form.order], form.z_up, form.unit, *from, *to, *first_number) {
                Ok(text) => text,
                Err(why) => {
                    s.status = format!("Export Camera Motion: {why}");
                    return;
                }
            };
            let Some(mut path) = rfd::FileDialog::new().set_title("Export Camera Motion").set_file_name(format!("{base}.chan")).add_filter("Camera motion", &["chan"]).save_file() else { return };
            if path.extension().is_none() {
                path.set_extension("chan");
            }
            s.status = match std::fs::write(&path, text.as_bytes()) {
                Ok(()) => format!("{} frames of {name} written to {}.", to - from + 1, path.display()),
                Err(_) => format!("Export Camera Motion: {} could not be written.", path.display()),
            };
        }
        Draft::Move { camera, kind, amount, frames, ease, blur } => {
            let (camera, kind, amount, frames, blur) = (*camera, *kind, *amount, *frames, *blur);
            let (c, group, ease_name) = (name(s, camera), s.group.clone(), EASES[(*ease).min(EASES.len() - 1)].1);
            let m = &camera::CAMERA_MOVES[kind];
            let mut said = Err("");
            apply(s, |scene| {
                said = camera::camera_move(scene, camera, kind, amount, frames, ease_name, blur, &group);
                said.is_ok()
            });
            s.status = match said {
                Ok(done) => {
                    let mut text = format!("{c}: {} by {}{} over {frames} frames.", m.name, said_amount(amount), m.unit);
                    if let Some(empty) = done.orbit_empty {
                        text += &format!(" It swings on {}.", name(s, empty));
                    }
                    if done.blurred > 0 {
                        text += &format!(" Motion blur on for {} layer{}.", done.blurred, if done.blurred == 1 { "" } else { "s" });
                    }
                    text
                }
                Err(why) => format!("{}: {why}", m.name),
            };
        }
        Draft::Beats { camera, shake, options, .. } => {
            let camera = *camera;
            let mut options = options.clone();
            options.shake_style = if *shake >= 4 { -1 } else { *shake as i32 };
            let mut hit = 0;
            apply(s, |scene| {
                hit = camera::camera_on_beats(scene, camera, &options);
                hit > 0
            });
            s.status = if hit > 0 {
                format!("{} hits {hit} beat{}.", name(s, camera), if hit == 1 { "" } else { "s" })
            } else {
                "Nothing to do: no marker falls inside the camera, or its Zoom and Position carry expressions of their own.".into()
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::{slot, Layer};

    /// A camera over a plain layer, the layer selected with it.
    fn state() -> State {
        let mut s = State::for_tests();
        s.scene.width = 1280;
        s.scene.height = 720;
        s.scene.frames = 300;
        let mut l = Layer::new();
        l.name = "Subject".into();
        l.kind = "shape".into();
        l.duration = 300.0;
        l.p[slot::POSITION_X].base = 1140.0;
        s.scene.layers.push(Arc::new(l));
        s.add("camera");
        s.picked = [0, 1].into_iter().collect();
        s.chosen = Some(0);
        s
    }

    #[test]
    fn looking_at_a_layer_is_one_undo_step() {
        let mut s = state();
        assert_eq!(s.scene.layers[0].kind.to_str(), "camera");
        look_at(&mut s);
        assert!(s.status.contains("turned to look at Subject"), "{}", s.status);
        assert!(s.scene.layers[0].p[slot::ROTATION_Y].base > 10.0);
        s.undo();
        assert_eq!(s.scene.layers[0].p[slot::ROTATION_Y].base, 0.0);
    }

    #[test]
    fn a_command_with_no_camera_says_so_and_changes_nothing() {
        let mut s = State::for_tests();
        let before = s.history.steps().0;
        look_at(&mut s);
        assert_eq!(s.status, "Add a camera to point at the selected layer.");
        create_orbit_empty(&mut s);
        assert_eq!(s.status, "Add a camera, or select one, to orbit.");
        assert_eq!(s.history.steps().0, before);
    }

    #[test]
    fn keep_aimed_asked_twice_stops() {
        let mut s = state();
        keep_aimed(&mut s);
        assert!(s.status.contains("keeps aimed at Subject"), "{}", s.status);
        assert!(!s.scene.layers[0].aim_at_id().is_empty());
        keep_aimed(&mut s);
        assert!(s.status.contains("no longer keeps aimed"), "{}", s.status);
        assert!(s.scene.layers[0].aim_at_id().is_empty());
    }

    #[test]
    fn the_orbit_empty_is_selected_and_the_dialogs_open_with_their_defaults() {
        let mut s = state();
        create_orbit_empty(&mut s);
        let at = s.chosen.expect("selected");
        assert_eq!(s.scene.layers[at].kind.to_str(), "empty");
        assert!(s.status.starts_with("Turn Camera"), "{}", s.status);
        let mut s = state();
        open_rack_focus(&mut s);
        assert!(matches!(s.dialogs.camera, Some(Draft::Rack { frames: 23, .. })));
        open_dolly_zoom(&mut s);
        assert!(matches!(s.dialogs.camera, Some(Draft::Dolly { push: true, .. })));
        s.dialogs.camera = None;
        open_camera_on_beats(&mut s);
        assert!(s.dialogs.camera.is_none() && s.dialogs.told.is_some(), "no markers to hit");
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::{slot, Layer};

    fn state() -> State {
        let mut s = State::for_tests();
        s.scene.width = 1280;
        s.scene.height = 720;
        s.scene.frames = 60;
        let mut l = Layer::new();
        l.name = "Card".into();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.three_d = true;
        l.duration = 60.0;
        l.p[slot::POSITION_X].base = 640.0;
        l.p[slot::POSITION_Y].base = 360.0;
        s.scene.layers.push(Arc::new(l));
        s
    }

    #[test]
    fn a_side_is_chosen_and_becomes_a_camera_that_one_undo_takes_away() {
        let mut s = state();
        camera_from_three_d_view(&mut s);
        assert!(s.status.starts_with("Look at the Main from a side"), "{}", s.status);
        show_three_d_view(&mut s, 2);
        assert!(is_three_d_view(&s, 2) && !is_three_d_view(&s, 0));
        assert!(s.status.starts_with("Top view: the Main looked at from above"), "{}", s.status);
        let before = s.scene.layers.len();
        camera_from_three_d_view(&mut s);
        assert_eq!(s.scene.layers.len(), before + 1);
        assert!(is_three_d_view(&s, 0), "the viewer looks through it");
        let at = s.chosen.expect("selected");
        let camera = &s.scene.layers[at];
        assert_eq!(camera.kind.to_str(), "camera");
        assert_eq!(camera.name.to_str(), "Camera from Top view");
        // Above the Main, looking down: turned a quarter about X.
        assert!((camera.p[slot::ROTATION_X].base.abs() - 90.0).abs() < 1e-3, "{}", camera.p[slot::ROTATION_X].base);
        assert!(camera.p[slot::POSITION_Y].base < 0.0);
        s.undo();
        assert_eq!(s.scene.layers.len(), before);
    }

    #[test]
    fn the_viewer_draws_the_side_it_is_set_to() {
        let mut s = state();
        let base = s.scene.clone();
        let front = {
            s.viewer.side.view = 1;
            crate::preview::side_scene(&mut s, base.clone())
        };
        assert!(front.view_camera_on && front.view_camera_zoom > 1.0);
        s.viewer.side.view = 0;
        assert!(!crate::preview::side_scene(&mut s, base).view_camera_on);
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    fn lines() -> String {
        let mut text = String::from("# a camera\n");
        for n in 1..=10 {
            text.push_str(&format!("{n}\t{}\t1\t10\t0\t{}\t0\t45\n", f64::from(n) * 0.5, f64::from(n) * 2.0));
        }
        text
    }

    #[test]
    fn importing_camera_motion_adds_a_camera_one_undo_takes_away() {
        let mut s = State::for_tests();
        s.scene.width = 1280;
        s.scene.height = 720;
        s.scene.frames = 100;
        let before = s.scene.layers.len();
        accept(&mut s, &Draft::ChanImport { name: "shot".into(), text: lines(), count: 10, first: 1.0, last: 10.0, view_given: true, form: ChanForm::default(), start: 5 });
        assert_eq!(s.scene.layers.len(), before + 1, "{}", s.status);
        assert!(s.status.starts_with("shot Camera keyed from 10 lines, Main frames 5 to 14"), "{}", s.status);
        let at = s.chosen.expect("the new camera is selected");
        assert_eq!(s.scene.layers[at].name.to_str(), "shot Camera");
        s.undo();
        assert_eq!(s.scene.layers.len(), before);
    }

    #[test]
    fn a_file_that_holds_no_camera_path_is_said_and_adds_nothing() {
        let mut s = State::for_tests();
        accept(&mut s, &Draft::ChanImport { name: "x".into(), text: "1 2 3\n".into(), count: 1, first: 1.0, last: 1.0, view_given: false, form: ChanForm::default(), start: 0 });
        assert!(s.status.starts_with("Import Camera Motion: Line 1 is not a frame"), "{}", s.status);
        assert!(s.scene.layers.is_empty());
        accept(&mut s, &Draft::VmdImport { name: "x".into(), data: b"nonsense".to_vec(), keys: 1, first: 0, frames: 1, start: 0, fit: None, models: Vec::new() });
        assert_eq!(s.status, "Import MMD Camera Motion: the file cannot be used: it is not an MMD motion (.vmd).");
        assert!(s.scene.layers.is_empty());
    }

    #[test]
    fn exporting_camera_motion_with_no_camera_says_so() {
        let mut s = State::for_tests();
        open_export_chan(&mut s);
        assert!(s.status.starts_with("Export Camera Motion: this Main has no camera."), "{}", s.status);
        assert!(s.dialogs.camera.is_none());
        s.scene.frames = 50;
        s.add("camera");
        open_export_chan(&mut s);
        match &s.dialogs.camera {
            Some(Draft::ChanExport { from, to, first_number, .. }) => assert_eq!((*from, *to, *first_number), (0, 49, 1)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_camera_motion_is_fitted_to_a_model() {
        let folder = std::env::temp_dir().join(format!("wavy_vmd_fit_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("body.obj"), "v -1 0 0\nv 1 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
        // One key of MMD's: 45 back, looking at 10 up, 30 degrees high.
        let mut vmd = b"Vocaloid Motion Data 0002".to_vec();
        vmd.resize(50, 0);
        for n in [0u32, 0, 1, 0] {
            vmd.extend(n.to_le_bytes());
        }
        for v in [-45.0f32, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0] {
            vmd.extend(v.to_le_bytes());
        }
        for _ in 0..6 {
            vmd.extend([20u8, 107, 20, 107]);
        }
        vmd.extend(30u32.to_le_bytes());
        vmd.push(0);
        let mut s = State::for_tests();
        let at = crate::modelcmds::add_model(&mut s, &folder.join("body.obj")).expect("added");
        let models = vec![(at, "body".to_string())];
        accept(&mut s, &Draft::VmdImport { name: "dance".into(), data: vmd, keys: 1, first: 0, frames: 1, start: 0, fit: Some(at), models });
        assert!(s.status.contains("fitted to body as it stands now"), "{}", s.status);
        let camera = &s.scene.layers[s.chosen.expect("the camera chosen")];
        assert!(camera.kind == "camera");
    }
}
