//! Layer > Lip Sync from Audio and Auto Blink: a PNG-tuber's face. The reading
//! of the voice and the blinks are in wavy_core::lipsync; this finds the
//! sound, asks what it needs and tells what it did.

use crate::modal::ShowModal as _;
use std::sync::atomic::{AtomicU32, Ordering};

use std::sync::Arc;

use eframe::egui::{self, RichText};
use wavy_core::edit;
use wavy_core::keys::Key;
use wavy_core::lipsync::{self, Settings, SHAPES};
use wavy_core::project::frame::Frames;
use wavy_core::project::{KeyList, Layer, Scene};
use wavy_render::model::{self, pose};

use crate::app::State;
use crate::theme;

/// What a face dialog is asking, kept while it is open.
#[derive(Clone, Debug)]
pub enum Draft {
    Blink { eyes: Vec<usize>, shut: usize, open: Option<usize>, half: Option<usize>, from: f64, to: f64, frames: i32, seed: i32 },
    Lip { mouths: Vec<usize>, source: i32, vowels: bool, order: Vec<usize>, pickers: [Option<usize>; SHAPES], sensitivity: f64, hold: i32, ahead: i32 },
    /// The same for a 3D model: its sliders keyed rather than pictures.
    ModelBlink { model: usize, from: f64, to: f64, frames: i32, seed: i32 },
    ModelLip { model: usize, source: i32, sensitivity: f64, hold: i32, ahead: i32, wide: i32 },
}

static SEED: AtomicU32 = AtomicU32::new(0);

/// A seed to start from: Qt's `QRandomGenerator::global()->bounded(100000)`.
fn fresh_seed() -> i32 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() ^ (d.as_secs() as u32));
    let step = SEED.fetch_add(7919, Ordering::Relaxed);
    (now.wrapping_add(step) % 100_000) as i32
}

/// Something seen, not a camera, a light, a sound or an Effect Layer's Struktur:
/// what may be a mouth or eyes.
fn picture(s: &State, i: usize) -> bool {
    s.scene.layers.get(i).is_some_and(|l| !["audio", "camera", "light"].contains(&&*l.kind.to_str()) && !l.is_structure())
}

fn told(s: &mut State, title: &str, text: &str) {
    s.dialogs.told = Some((title.into(), text.into()));
}

/// The sound layers a mouth may follow.
fn sources(scene: &Scene) -> Vec<usize> {
    scene.layers.iter().enumerate().filter(|(_, l)| ["audio", "video"].contains(&&*l.kind.to_str())).map(|(i, _)| i).collect()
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

/// The Main frames the mouths (or eyes) cover: the first, the last.
fn span_of(scene: &Scene, layers: &[usize]) -> Option<(i32, i32)> {
    let (mut from, mut to) = (1e18f64, -1e18f64);
    for &i in layers {
        let l = scene.layers.get(i)?;
        from = from.min(l.start);
        to = to.max(l.start + l.duration);
    }
    let first = from.floor().max(0.0) as i32;
    let last = f64::from(scene.frames).min(to.ceil()) as i32 - 1;
    (last >= first).then_some((first, last))
}

/// qRound64.
fn round64(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// The Main's sound over Main frames `first` to `last`: mono, 48 kHz, the first
/// frame's first sample first; none where nothing is heard.
fn sound_over(scene: &Scene, source: i32, first: i32, last: i32) -> Option<Vec<f32>> {
    let fps = f64::from(scene.fps.max(1));
    let (a, b) = (round64(f64::from(first) * 48000.0 / fps), round64(f64::from(last + 1) * 48000.0 / fps));
    let frames = Frames::new(scene);
    let (sound, heard) = wavy_render::sound::main_sound(scene, &frames, source, a, b - a);
    heard.then_some(sound)
}

/// Lip Sync from Audio, the loudness way: mouth pictures shown one at a time by
/// how loud the sound is, frame by frame -- shut in a pause, wider as the voice
/// rises. `mouths` from shut to widest; `source` an audio or video layer heard
/// alone (a vocal stem), or -1 for everything heard. `sensitivity` scales the
/// loudness (1: the loud parts open the mouth all the way); `hold` is the
/// fewest frames a mouth stays (2 animates on twos); `lead` how many frames the
/// mouth moves before its sound, as animators time it. Held Opacity keyframes
/// replace the mouths' own over the time they share. How many times the mouth
/// changes, or -1 when there is nothing to hear.
pub fn lip_sync_loudness(scene: &mut Scene, source: i32, mouths: &[usize], sensitivity: f64, hold: i32, lead: i32) -> i32 {
    if mouths.len() < 2 || mouths.iter().any(|&i| i >= scene.layers.len()) {
        return -1;
    }
    let Some((first, last)) = span_of(scene, mouths) else { return -1 };
    let fps = f64::from(scene.fps.max(1));
    // How loud each frame is: the root of the mean square over the frame's own span.
    let mut loud = vec![0.0f64; (last - first + 1) as usize];
    let mut any = false;
    {
        let frames = Frames::new(scene);
        for f in first..=last {
            let (a, b) = (round64(f64::from(f) * 48000.0 / fps), round64(f64::from(f + 1) * 48000.0 / fps));
            let (sound, heard) = wavy_render::sound::main_sound(scene, &frames, source, a, b - a);
            if !heard {
                continue;
            }
            any = true;
            let sum: f64 = sound.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            loud[(f - first) as usize] = if sound.is_empty() { 0.0 } else { (sum / sound.len() as f64).sqrt() };
        }
    }
    if !any {
        return -1;
    }
    let states: Vec<i32> = lipsync::loudness_states(&loud, mouths.len(), sensitivity, hold, lead).into_iter().map(|v| v as i32).collect();
    let layers: Vec<Option<usize>> = mouths.iter().map(|&i| Some(i)).collect();
    lipsync::key_shown_states(scene, &layers, &states, first) as i32
}

/// Lip Sync from Audio by vowel: each frame's sound read as the mouth it calls
/// for -- closed in its pauses, else the vowel sung or said -- and that mouth's
/// picture shown. A vowel with no picture borrows the nearest (`mouth_stand_in`);
/// one picture may show several. `sensitivity` closes the mouth as the loudness
/// way does (1: under 0.15 of the loud parts), `hold` is the fewest frames a
/// mouth stays, `lead` how many frames it moves before the sound. What to tell
/// (how many times the mouth changes and what the voice sang), or none when
/// there is nothing to hear or no mouth is given.
pub fn lip_sync_vowels(scene: &mut Scene, source: i32, mouths: &[Option<usize>; SHAPES], sensitivity: f64, hold: i32, lead: i32) -> Option<String> {
    // The layers, each once, and the place in that list of the one showing each shape.
    let mut layers: Vec<usize> = Vec::new();
    let mut place = [None::<usize>; SHAPES];
    let mut has = [false; SHAPES];
    for shape in 0..SHAPES {
        let Some(index) = mouths[shape] else { continue };
        if index >= scene.layers.len() || i64::from(source) == index as i64 {
            return None;
        }
        let at = layers.iter().position(|&l| l == index).unwrap_or_else(|| {
            layers.push(index);
            layers.len() - 1
        });
        place[shape] = Some(at);
        has[shape] = true;
    }
    if layers.is_empty() {
        return None;
    }
    let (first, last) = span_of(scene, &layers)?;
    let sound = sound_over(scene, source, first, last)?;
    let settings = Settings {
        fps: f64::from(scene.fps.max(1)),
        close_below_db: 20.0 * (sensitivity.max(1e-3) / 0.15).log10(),
        shortest_frames: hold.max(1),
        lead_frames: lead.max(0),
    };
    let (shapes, _) = lipsync::shapes(&sound, 48000.0, last - first + 1, &settings);
    let states: Vec<i32> = shapes.iter().map(|&shape| lipsync::mouth_stand_in(shape as i32, &has).and_then(|shown| place[shown]).map_or(-1, |p| p as i32)).collect();
    let slots: Vec<Option<usize>> = layers.iter().map(|&i| Some(i)).collect();
    let changes = lipsync::key_shown_states(scene, &slots, &states, first);
    let total = shapes.len() as f64;
    let mut count = [0usize; SHAPES];
    for &shape in &shapes {
        count[shape] += 1;
    }
    let mut parts: Vec<String> = (lipsync::A..SHAPES).map(|shape| format!("{} {}%", lipsync::shape_name(shape), (100.0 * count[shape] as f64 / total).round())).collect();
    parts.push(format!("closed {}%", (100.0 * count[lipsync::CLOSED] as f64 / total).round()));
    Some(format!("The mouth changes {changes} times with the voice: {}.", parts.join(", ")))
}

// ---- A 3D model's face ----------------------------------------------------------

/// A 3D model's mouth: which vowels it has a slider for -- its expressions or
/// shapes named A, I, U, E and O -- the closed mouth always (all of them at
/// 0). How many vowels, and which.
fn model_mouth(l: &Layer) -> (usize, [bool; SHAPES]) {
    let mut has = [false; SHAPES];
    let mut count = 0;
    if l.kind == "model" {
        let names = pose::slider_names(&model::model_mesh(&l.path.to_str()));
        for shape in lipsync::A..SHAPES {
            has[shape] = names.iter().any(|n| n.eq_ignore_ascii_case(lipsync::shape_name(shape)));
            count += usize::from(has[shape]);
        }
    }
    has[lipsync::CLOSED] = true;
    (count, has)
}

/// The sliders a 3D model blinks by: Blink, else Blink Left and Blink Right.
fn model_blink_sliders(l: &Layer) -> Vec<&'static str> {
    if l.kind != "model" {
        return Vec::new();
    }
    let names = pose::slider_names(&model::model_mesh(&l.path.to_str()));
    let has = |wanted: &str| names.iter().any(|n| n.eq_ignore_ascii_case(wanted));
    if has("Blink") {
        return vec!["Blink"];
    }
    ["Blink Left", "Blink Right"].into_iter().filter(|s| has(s)).collect()
}

/// `values`, one a Main frame from `first`, as the keys of the layer's Slider
/// Control `name` -- made where it has none -- straight between them, a key
/// only where the line bends; its own keys gone.
fn key_model_slider(l: &mut Layer, name: &str, values: &[f64], first: i32) {
    if values.is_empty() {
        return;
    }
    let wanted = name.to_lowercase();
    let found = edit::expression_controls(l).into_iter().find(|c| c.name.to_str().to_lowercase() == wanted).map(|c| c.uid);
    let uid = found.unwrap_or_else(|| edit::add_expression_control(l, "slider", name));
    let Some(at) = l.find_extra(&edit::expression_control_curve(&uid, "Slider")) else { return };
    let start = l.start;
    let n = values.len();
    let keys: Vec<Key> = (0..n)
        .filter(|&i| i == 0 || i + 1 == n || ((values[i + 1] - values[i]) - (values[i] - values[i - 1])).abs() > 1e-9)
        .map(|i| Key { frame: f64::from(first) + i as f64 - start, value: values[i], ..Default::default() })
        .collect();
    if let Some(p) = l.at_mut(at) {
        p.keys = KeyList::from_keys(&keys);
        p.base = values[0];
    }
}

/// Lip Sync from Audio on a 3D model: its A, I, U, E and O sliders -- made
/// where it has none -- keyed to the vowel the voice sings or says on each
/// frame of the model's time, all 0 in its pauses, each change blended over a
/// frame either side. `wide` is how far a vowel opens the mouth, %. How many
/// times the mouth changes and what to tell, or none where there is nothing
/// to hear (or no mouth).
pub fn lip_sync_model(scene: &mut Scene, at: usize, source: i32, sensitivity: f64, hold: i32, lead: i32, wide: f64) -> Option<(usize, String)> {
    if at >= scene.layers.len() || i64::from(source) == at as i64 {
        return None;
    }
    let (count, has) = model_mouth(&scene.layers[at]);
    if count == 0 {
        return None;
    }
    let (first, last) = span_of(scene, &[at])?;
    let sound = sound_over(scene, source, first, last)?;
    let settings = Settings {
        fps: f64::from(scene.fps.max(1)),
        close_below_db: 20.0 * (sensitivity.max(1e-3) / 0.15).log10(),
        shortest_frames: hold.max(1),
        lead_frames: lead.max(0),
    };
    let (shapes, _) = lipsync::shapes(&sound, 48000.0, last - first + 1, &settings);
    // The vowel each frame shows: its own, or the nearest the model has.
    let shown: Vec<usize> = shapes.iter().map(|&s| lipsync::mouth_stand_in(s as i32, &has).unwrap_or(lipsync::CLOSED)).collect();
    let changes = shown.windows(2).filter(|w| w[0] != w[1]).count();
    let whole = wide.clamp(0.0, 100.0);
    let n = shown.len();
    let l = Arc::make_mut(&mut scene.layers[at]);
    for shape in lipsync::A..SHAPES {
        if !has[shape] {
            continue;
        }
        // Its whole on its frames, a quarter and three quarters on the frames
        // either side of each change.
        let on = |i: usize| if shown[i] == shape { whole } else { 0.0 };
        let values: Vec<f64> = (0..n).map(|i| 0.25 * on(i.saturating_sub(1)) + 0.5 * on(i) + 0.25 * on((i + 1).min(n - 1))).collect();
        key_model_slider(l, lipsync::shape_name(shape), &values, first);
    }
    let total = shapes.len() as f64;
    let mut heard = [0usize; SHAPES];
    for &shape in &shapes {
        heard[shape] += 1;
    }
    let mut parts: Vec<String> = (lipsync::A..SHAPES).map(|s| format!("{} {}%", lipsync::shape_name(s), (100.0 * heard[s] as f64 / total).round())).collect();
    parts.push(format!("closed {}%", (100.0 * heard[lipsync::CLOSED] as f64 / total).round()));
    Some((changes, format!("The model's mouth changes {changes} times with the voice: {}.", parts.join(", "))))
}

/// Auto Blink on a 3D model: its Blink slider -- or Blink Left and Blink
/// Right -- made where it has none and keyed shut and open again, half shut a
/// frame either side, when pictures would blink. Over the model's time. How
/// many blinks.
pub fn auto_blink_model(scene: &mut Scene, at: usize, every_from: f64, every_to: f64, shut_frames: i32, seed: u32) -> usize {
    let sliders = scene.layers.get(at).map_or_else(Vec::new, |l| model_blink_sliders(l));
    if sliders.is_empty() {
        return 0;
    }
    let Some((first, last)) = span_of(scene, &[at]) else { return 0 };
    let (states, blinks) = lipsync::blink_states(first, last, scene.fps.max(1), every_from, every_to, shut_frames, true, seed);
    let values: Vec<f64> = states.iter().map(|&s| match s { 1 => 100.0, 2 => 50.0, _ => 0.0 }).collect();
    let l = Arc::make_mut(&mut scene.layers[at]);
    for name in sliders {
        key_model_slider(l, name, &values, first);
    }
    blinks
}

/// Layer > Lip Sync from Audio.
pub fn open_lip_sync(s: &mut State) {
    // A 3D model with a mouth -- a VRM avatar's A, I, U, E and O -- moves it
    // by its sliders rather than by pictures.
    if let Some(model) = s.targets().into_iter().find(|&i| model_mouth(&s.scene.layers[i]).0 > 0) {
        s.dialogs.face = Some(Draft::ModelLip { model, source: -1, sensitivity: 1.0, hold: 2, ahead: 1, wide: 100 });
        return;
    }
    let mut mouths: Vec<usize> = s.targets().into_iter().filter(|&i| picture(s, i)).collect();
    if mouths.len() < 2 {
        told(
            s,
            "Lip Sync from Audio",
            "Select the mouth pictures -- two or more, such as shut, half open and open, or a closed mouth and one for each vowel, A, I, U, E and O -- then run Lip Sync from Audio.",
        );
        return;
    }
    mouths.sort_unstable();
    let mut pickers = [None; SHAPES];
    let mut named = 0;
    for shape in 0..SHAPES {
        pickers[shape] = lipsync::mouth_layer_guess(&s.scene, shape, &mouths);
        if pickers[shape].is_some() && shape != lipsync::CLOSED {
            named += 1;
        }
    }
    // Mouths named for their vowels: by vowel to begin with.
    s.dialogs.face = Some(Draft::Lip { order: mouths.clone(), mouths, source: -1, vowels: named >= 2, pickers, sensitivity: 1.0, hold: 2, ahead: 1 });
}

/// Layer > Auto Blink.
pub fn open_auto_blink(s: &mut State) {
    // A 3D model that blinks by a slider -- a VRM avatar's Blink -- has it keyed.
    if let Some(model) = s.targets().into_iter().find(|&i| !model_blink_sliders(&s.scene.layers[i]).is_empty()) {
        let frames = ((f64::from(s.scene.fps.max(1)) * 0.1).round() as i32).max(1);
        s.dialogs.face = Some(Draft::ModelBlink { model, from: 2.0, to: 5.0, frames, seed: fresh_seed() });
        return;
    }
    let mut eyes: Vec<usize> = s.targets().into_iter().filter(|&i| picture(s, i)).collect();
    if eyes.is_empty() {
        told(s, "Auto Blink", "Select the shut-eyes picture (and the open eyes and a half-shut one, if there are), then run Auto Blink.");
        return;
    }
    eyes.sort_unstable();
    let fps = s.scene.fps.max(1);
    s.dialogs.face = Some(Draft::Blink {
        shut: eyes[0],
        open: eyes.get(1).copied(),
        half: eyes.get(2).copied(),
        eyes,
        from: 2.0,
        to: 5.0,
        frames: ((f64::from(fps) * 0.1).round() as i32).max(1),
        seed: fresh_seed(),
    });
}

/// A drop-down over `layers` (and "(none)" when `optional`).
fn layer_choice(ui: &mut egui::Ui, id: &str, scene: &Scene, layers: &[usize], current: &mut Option<usize>, optional: bool) {
    let name = |i: Option<usize>| i.and_then(|i| scene.layers.get(i)).map_or("(none)".to_string(), |l| l.name.to_string());
    egui::ComboBox::from_id_salt(id).selected_text(name(*current)).show_ui(ui, |ui| {
        if optional {
            ui.selectable_value(current, None, "(none)");
        }
        for &i in layers {
            ui.selectable_value(current, Some(i), name(Some(i)));
        }
    });
}

/// The face dialogs.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.face.take() else { return };
    let title = match draft {
        Draft::Blink { .. } | Draft::ModelBlink { .. } => "Auto Blink",
        Draft::Lip { .. } | Draft::ModelLip { .. } => "Lip Sync from Audio",
    };
    let mut open = true;
    let mut answer = None;
    let heard = sources(&s.scene);
    egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        match &mut draft {
            Draft::ModelBlink { model, from, to, frames, seed } => {
                if let Some(l) = s.scene.layers.get(*model) {
                    let sliders = model_blink_sliders(l);
                    ui.set_max_width(380.0);
                    ui.label(format!(
                        "{}: its {}{} keyed shut and open again, half shut a frame either side -- made where it has none.",
                        l.name,
                        sliders.join(" and "),
                        if sliders.len() == 1 { " slider" } else { " sliders" }
                    ));
                }
                egui::Grid::new("model blink").num_columns(2).show(ui, |ui| {
                    ui.label("A blink every, from");
                    ui.add(crate::params::DialogNumber::new(from).range(0.2..=60.0).suffix(" s"));
                    ui.end_row();
                    ui.label("to");
                    ui.add(crate::params::DialogNumber::new(to).range(0.2..=60.0).suffix(" s"));
                    ui.end_row();
                    ui.label("Eyes shut for");
                    ui.add(crate::params::DialogNumber::new(frames).range(1..=30).suffix(" frames"));
                    ui.end_row();
                    ui.label("Seed");
                    ui.add(crate::params::DialogNumber::new(seed).range(0..=99_999));
                    ui.end_row();
                });
            }
            Draft::ModelLip { model, source, sensitivity, hold, ahead, wide } => {
                if let Some(l) = s.scene.layers.get(*model) {
                    ui.set_max_width(400.0);
                    ui.label(format!(
                        "{}: its sliders A, I, U, E and O -- made where it has none -- are keyed to the vowel the voice sings \
                         or says on each frame, and all to 0 in its pauses, each change blended over a frame either side. A \
                         voice on its own, a vocal stem, reads best.",
                        l.name
                    ));
                }
                egui::Grid::new("model lip sync").num_columns(2).show(ui, |ui| {
                    ui.label("Sound");
                    let name = |i: i32| if i < 0 { "Everything heard".to_string() } else { s.scene.layers.get(i as usize).map_or(String::new(), |l| l.name.to_string()) };
                    egui::ComboBox::from_id_salt("model lip source").selected_text(name(*source)).show_ui(ui, |ui| {
                        ui.selectable_value(source, -1, "Everything heard");
                        for &i in &heard {
                            ui.selectable_value(source, i as i32, name(i as i32));
                        }
                    });
                    ui.end_row();
                    ui.label("Sensitivity");
                    ui.add(crate::params::DialogNumber::new(sensitivity).range(0.1..=10.0).speed(0.1));
                    ui.end_row();
                    ui.label("Hold each mouth at least");
                    ui.add(crate::params::DialogNumber::new(hold).range(1..=12).suffix(" frames"));
                    ui.end_row();
                    ui.label("Mouth moves ahead of the sound");
                    ui.add(crate::params::DialogNumber::new(ahead).range(0..=6).suffix(" frames"));
                    ui.end_row();
                    ui.label("Mouth opens");
                    ui.add(crate::params::DialogNumber::new(wide).range(5..=100).suffix(" %")).on_hover_text("How far a vowel opens the mouth.");
                    ui.end_row();
                });
            }
            Draft::Blink { eyes, shut, open, half, from, to, frames, seed } => {
                egui::Grid::new("auto blink").num_columns(2).show(ui, |ui| {
                    let mut now = Some(*shut);
                    ui.label("Shut eyes");
                    layer_choice(ui, "blink shut", &s.scene, eyes, &mut now, false);
                    if let Some(n) = now {
                        *shut = n;
                    }
                    ui.end_row();
                    ui.label("Open eyes");
                    layer_choice(ui, "blink open", &s.scene, eyes, open, true);
                    ui.end_row();
                    ui.label("Half-shut eyes");
                    layer_choice(ui, "blink half", &s.scene, eyes, half, true);
                    ui.end_row();
                    ui.label("A blink every, from");
                    ui.add(crate::params::DialogNumber::new(from).range(0.2..=60.0).suffix(" s"));
                    ui.end_row();
                    ui.label("to");
                    ui.add(crate::params::DialogNumber::new(to).range(0.2..=60.0).suffix(" s"));
                    ui.end_row();
                    ui.label("Eyes shut for");
                    ui.add(crate::params::DialogNumber::new(frames).range(1..=30).suffix(" frames"));
                    ui.end_row();
                    ui.label("Seed");
                    ui.add(crate::params::DialogNumber::new(seed).range(0..=99_999));
                    ui.end_row();
                });
            }
            Draft::Lip { mouths, source, vowels, order, pickers, sensitivity, hold, ahead } => {
                egui::Grid::new("lip sync").num_columns(2).show(ui, |ui| {
                    ui.label("Sound");
                    let name = |i: i32| if i < 0 { "Everything heard".to_string() } else { s.scene.layers.get(i as usize).map_or(String::new(), |l| l.name.to_string()) };
                    egui::ComboBox::from_id_salt("lip source").selected_text(name(*source)).show_ui(ui, |ui| {
                        ui.selectable_value(source, -1, "Everything heard");
                        for &i in &heard {
                            ui.selectable_value(source, i as i32, name(i as i32));
                        }
                    });
                    ui.end_row();
                    ui.label("Mouths follow");
                    let text = if *vowels { "The vowel sung or said: A, I, U, E, O" } else { "How loud the sound is: shut to wide" };
                    egui::ComboBox::from_id_salt("lip follow").selected_text(text).show_ui(ui, |ui| {
                        ui.selectable_value(vowels, false, "How loud the sound is: shut to wide");
                        ui.selectable_value(vowels, true, "The vowel sung or said: A, I, U, E, O");
                    });
                    ui.end_row();
                    if !*vowels {
                        ui.label("Mouths, shut first");
                        ui.vertical(|ui| {
                            for k in 0..order.len() {
                                ui.horizontal(|ui| {
                                    ui.label(s.scene.layers.get(order[k]).map_or(String::new(), |l| l.name.to_string()));
                                    if ui.small_button("\u{25B2}").on_hover_text("Earlier: a narrower mouth").clicked() && k > 0 {
                                        order.swap(k, k - 1);
                                    }
                                    if ui.small_button("\u{25BC}").on_hover_text("Later: a wider mouth").clicked() && k + 1 < order.len() {
                                        order.swap(k, k + 1);
                                    }
                                });
                            }
                        });
                        ui.end_row();
                    } else {
                        let labels = ["Closed mouth", "A (as in ah)", "I (as in ee)", "U (as in oo)", "E (as in eh)", "O (as in oh)"];
                        for shape in 0..SHAPES {
                            ui.label(labels[shape]);
                            layer_choice(ui, &format!("lip vowel {shape}"), &s.scene, mouths, &mut pickers[shape], true);
                            ui.end_row();
                        }
                    }
                    ui.label("Sensitivity");
                    ui.add(crate::params::DialogNumber::new(sensitivity).range(0.1..=10.0).speed(0.1));
                    ui.end_row();
                    ui.label("Hold each mouth at least");
                    ui.add(crate::params::DialogNumber::new(hold).range(1..=12).suffix(" frames"));
                    ui.end_row();
                    ui.label("Mouth moves ahead of the sound");
                    ui.add(crate::params::DialogNumber::new(ahead).range(0..=6).suffix(" frames"));
                    ui.end_row();
                });
                if *vowels {
                    ui.label(
                        RichText::new("Each frame shows the mouth for the vowel the voice sings or says there, and the closed one in its pauses. A vowel with no picture borrows the nearest: I and E, U and O stand in for each other, A for any. A voice on its own, a vocal stem, reads best.")
                            .color(theme::QUIET()),
                    );
                }
            }
        }
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => accept(s, &draft),
        Some(false) => {}
        None if open => s.dialogs.face = Some(draft),
        None => {}
    }
}

/// What the dialog asked, done.
fn accept(s: &mut State, draft: &Draft) {
    match draft {
        Draft::ModelBlink { model, from, to, frames, seed } => {
            let mut blinks = 0;
            apply(s, |scene| {
                blinks = auto_blink_model(scene, *model, *from, *to, *frames, *seed as u32);
                true
            });
            s.status = format!("{blinks} blinks over the model's time.");
        }
        Draft::ModelLip { model, source, sensitivity, hold, ahead, wide } => {
            let mut said = None;
            apply(s, |scene| {
                said = lip_sync_model(scene, *model, *source, *sensitivity, *hold, *ahead, f64::from(*wide)).map(|(_, said)| said);
                said.is_some()
            });
            s.status = said.unwrap_or_else(|| "There is no sound to follow over the model's time.".into());
        }
        Draft::Blink { shut, open, half, from, to, frames, seed, .. } => {
            let (shut, open, half, from, to, frames, seed) = (*shut, *open, *half, *from, *to, *frames, *seed as u32);
            if open == Some(shut) || half == Some(shut) || (half.is_some() && half == open) {
                s.status = "Pick a different layer for each of the eyes.".into();
                return;
            }
            let mut blinks = 0;
            apply(s, |scene| {
                blinks = lipsync::auto_blink(scene, shut, open, half, from, to, frames, seed);
                true
            });
            s.status = format!("{blinks} blinks over the eyes' time.");
        }
        Draft::Lip { mouths, source, vowels, order, pickers, sensitivity, hold, ahead } => {
            let (source, sensitivity, hold, ahead) = (*source, *sensitivity, *hold, *ahead);
            if *vowels {
                let mut said = None;
                let picked = *pickers;
                apply(s, |scene| {
                    said = lip_sync_vowels(scene, source, &picked, sensitivity, hold, ahead);
                    said.is_some()
                });
                s.status = said.unwrap_or_else(|| "There is no sound to follow over the mouths' time, or no mouth is chosen.".into());
            } else {
                let order = if order.is_empty() { mouths } else { order };
                let mut changes = -1;
                apply(s, |scene| {
                    changes = lip_sync_loudness(scene, source, order, sensitivity, hold, ahead);
                    changes >= 0
                });
                s.status = if changes < 0 { "There is no sound to follow over the mouths' time.".into() } else { format!("The mouth changes {changes} times with the sound.") };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::{slot, Layer};

    /// A scene of 30 frames a second: a sound layer holding `pcm` and the
    /// pictures, each three seconds long.
    fn state(path: &str, pcm: Vec<i16>, names: &[&str]) -> State {
        wavy_render::sound::set_decoded_sound(path, pcm);
        let mut s = State::for_tests();
        s.scene.fps = 30;
        s.scene.frames = 90;
        let mut sound = Layer::new();
        sound.kind = "audio".into();
        sound.name = "Voice".into();
        sound.path = path.into();
        sound.duration = 90.0;
        s.scene.layers.push(Arc::new(sound));
        for name in names {
            let mut l = Layer::new();
            l.kind = "shape".into();
            l.name = (*name).into();
            l.duration = 90.0;
            s.scene.layers.push(Arc::new(l));
        }
        s
    }

    /// A tone (a stand-in for a voice) that is loud for the middle second only.
    fn tone() -> Vec<i16> {
        let mut pcm = Vec::new();
        for n in 0..48000 * 3 {
            let loud = (48000..96000).contains(&n);
            let v = if loud { (12000.0 * (2.0 * std::f64::consts::PI * 220.0 * n as f64 / 48000.0).sin()) as i16 } else { 0 };
            pcm.push(v);
            pcm.push(v);
        }
        pcm
    }

    /// A VRM 1.0 face of one triangle: the five vowels and blink, each a shape.
    fn face_file() -> std::path::PathBuf {
        let presets = ["aa", "ih", "ou", "ee", "oh", "blink"];
        let targets = vec![r#"{"POSITION":1}"#; 6].join(",");
        let preset: Vec<String> = presets.iter().enumerate().map(|(i, p)| format!(r#""{p}":{{"morphTargetBinds":[{{"node":0,"index":{i},"weight":1}}]}}"#)).collect();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"targets":[%T]}]}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}],
"extensions":{"VRMC_vrm":{"specVersion":"1.0","expressions":{"preset":{%P}}}},
"buffers":[{"byteLength":72,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD8AAAAA"}]}"#
            .replace("%T", &targets)
            .replace("%P", &preset.join(","));
        let folder = std::env::temp_dir().join(format!("wavy_facecmds_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("face.gltf");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_models_mouth_and_eyes_are_its_sliders() {
        let mut s = state("check://face-model", sung(&[750.0, 1200.0, 3200.0], 3.0), &[]);
        crate::modelcmds::add_model(&mut s, &face_file()).expect("added");
        assert_eq!(model_mouth(&s.scene.layers[0]).0, 5);
        assert_eq!(model_blink_sliders(&s.scene.layers[0]), ["Blink"]);
        open_lip_sync(&mut s);
        let Some(Draft::ModelLip { model: 0, source: -1, .. }) = s.dialogs.face.clone() else { panic!("{:?}", s.dialogs.face) };
        let draft = s.dialogs.face.take().unwrap();
        let before = s.history.steps().0;
        accept(&mut s, &draft);
        assert!(s.status.starts_with("The model's mouth changes "), "{}", s.status);
        assert_eq!(s.history.steps().0, before + 1);
        let slider = |s: &State, name: &str, frame: f64| {
            let l = &s.scene.layers[0];
            let c = edit::expression_controls(l).into_iter().find(|c| c.name.to_str() == name).expect(name);
            let at = l.find_extra(&edit::expression_control_curve(&c.uid, "Slider")).unwrap();
            l.at(at).unwrap().keyed_at(frame)
        };
        // An "ah" all along: A open in full, the rest shut.
        assert_eq!(slider(&s, "A", 45.0), 100.0);
        assert_eq!(slider(&s, "O", 45.0), 0.0);
        open_auto_blink(&mut s);
        let draft = s.dialogs.face.take().unwrap();
        assert!(matches!(draft, Draft::ModelBlink { model: 0, frames: 3, .. }), "{draft:?}");
        accept(&mut s, &draft);
        assert!(s.status.ends_with("blinks over the model's time."), "{}", s.status);
        assert!((0..90).any(|f| slider(&s, "Blink", f64::from(f)) == 100.0), "it shuts its eyes");
        wavy_render::sound::forget_decoded_sound("check://face-model");
    }

    #[test]
    fn the_mouth_opens_with_the_voice_and_one_undo_takes_the_keys_away() {
        let mut s = state("check://face-loud", tone(), &["Shut", "Open"]);
        s.picked = [1, 2].into_iter().collect();
        s.chosen = Some(1);
        open_lip_sync(&mut s);
        let Some(Draft::Lip { vowels, order, .. }) = s.dialogs.face.clone() else { panic!("{:?}", s.dialogs.told) };
        assert!(!vowels);
        assert_eq!(order, vec![1, 2]);
        let draft = s.dialogs.face.take().unwrap();
        let before = s.history.steps().0;
        accept(&mut s, &draft);
        assert!(s.status.starts_with("The mouth changes 2 times with the sound."), "{}", s.status);
        let opacity = |s: &State, li: usize, f: f64| s.scene.layers[li].p[slot::OPACITY].keyed_at(f);
        // Shut (the first) in the quiet, the open mouth (the second) in the loud second.
        assert_eq!((opacity(&s, 1, 10.0), opacity(&s, 2, 10.0)), (1.0, 0.0));
        assert_eq!((opacity(&s, 1, 45.0), opacity(&s, 2, 45.0)), (0.0, 1.0));
        assert_eq!((opacity(&s, 1, 80.0), opacity(&s, 2, 80.0)), (1.0, 0.0));
        assert_eq!(s.history.steps().0, before + 1);
        s.undo();
        assert!(s.scene.layers[1].p[slot::OPACITY].keys.keys().is_empty());
        wavy_render::sound::forget_decoded_sound("check://face-loud");
    }

    /// A pulse train at 120 Hz through a resonator at each formant, as stereo 16-bit.
    fn sung(formants: &[f64], seconds: f64) -> Vec<i16> {
        let rate = 48000.0;
        let count = (seconds * rate) as usize;
        let mut x = vec![0.0f64; count];
        for n in (0..count).step_by(400) {
            x[n] = 1.0;
        }
        for &f in formants {
            let r = (-std::f64::consts::PI * 90.0 / rate).exp();
            let (a1, a2) = (-2.0 * r * (2.0 * std::f64::consts::PI * f / rate).cos(), r * r);
            let (mut y1, mut y2) = (0.0, 0.0);
            for v in x.iter_mut() {
                let y = *v - a1 * y1 - a2 * y2;
                y2 = y1;
                y1 = y;
                *v = y;
            }
        }
        let peak = x.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-9);
        x.into_iter().flat_map(|v| {
            let v = (v / peak * 12000.0) as i16;
            [v, v]
        }).collect()
    }

    #[test]
    fn the_mouth_follows_the_vowel_sung_and_closes_in_the_pause() {
        // A, I, U, E, O a half second each, then a pause: 3 seconds of 30 frames.
        let mut pcm = Vec::new();
        for f in [[750.0, 1200.0, 3200.0], [300.0, 2200.0, 3200.0], [350.0, 1350.0, 3200.0], [480.0, 1900.0, 3200.0], [500.0, 850.0, 3200.0]] {
            pcm.extend(sung(&f, 0.5));
        }
        pcm.resize(48000 * 2 * 3, 0);
        let mut s = state("check://face-vowels", pcm, &["Mouth closed", "Mouth A", "Mouth I", "Mouth U", "Mouth E", "Mouth O"]);
        s.picked = (1..=6).collect();
        s.chosen = Some(1);
        open_lip_sync(&mut s);
        let Some(Draft::Lip { vowels, pickers, .. }) = s.dialogs.face.clone() else { panic!() };
        assert!(vowels, "mouths named for their vowels start by vowel");
        assert_eq!(pickers, [Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)]);
        let draft = s.dialogs.face.take().unwrap();
        accept(&mut s, &draft);
        assert!(s.status.starts_with("The mouth changes "), "{}", s.status);
        assert!(s.status.contains("closed"), "{}", s.status);
        let shown = |s: &State, f: f64| (1..=6).filter(|&li| s.scene.layers[li].p[slot::OPACITY].keyed_at(f) > 0.5).collect::<Vec<_>>();
        // The middle of each half second (15 frames): its vowel's picture alone.
        for (n, li) in [2usize, 3, 4, 5, 6].into_iter().enumerate() {
            assert_eq!(shown(&s, n as f64 * 15.0 + 7.0), vec![li], "vowel {n}");
        }
        // The pause (2.5 s on): the closed mouth.
        assert_eq!(shown(&s, 80.0), vec![1]);
        wavy_render::sound::forget_decoded_sound("check://face-vowels");
    }

    #[test]
    fn with_nothing_to_hear_nothing_is_keyed() {
        // No layer sounds: the voice's own layer is not one that is heard.
        let mut s = state("check://face-quiet", vec![0; 48000 * 3 * 2], &["Shut", "Open"]);
        Arc::make_mut(&mut s.scene.layers[0]).kind = "shape".into();
        s.picked = [1, 2].into_iter().collect();
        s.chosen = Some(1);
        open_lip_sync(&mut s);
        let draft = s.dialogs.face.take().unwrap();
        let before = s.history.steps().0;
        accept(&mut s, &draft);
        assert_eq!(s.history.steps().0, before, "no undo step when nothing changed");
        assert!(s.scene.layers[1].p[slot::OPACITY].keys.keys().is_empty());
        wavy_render::sound::forget_decoded_sound("check://face-quiet");
    }

    #[test]
    fn one_picture_is_not_enough_for_a_mouth_and_none_for_eyes() {
        let mut s = state("check://face-none", vec![0; 4], &["Only"]);
        s.picked = [1].into_iter().collect();
        s.chosen = Some(1);
        open_lip_sync(&mut s);
        assert!(s.dialogs.face.is_none());
        assert_eq!(s.dialogs.told.as_ref().map(|t| t.0.as_str()), Some("Lip Sync from Audio"));
        s.dialogs.told = None;
        s.chosen = Some(0);
        s.picked.clear();
        open_auto_blink(&mut s);
        assert!(s.dialogs.face.is_none(), "a sound layer is no eyes");
        assert_eq!(s.dialogs.told.as_ref().map(|t| t.0.as_str()), Some("Auto Blink"));
        wavy_render::sound::forget_decoded_sound("check://face-none");
    }

    #[test]
    fn auto_blink_asks_for_different_pictures_and_keys_them_in_one_step() {
        let mut s = state("check://face-blink", vec![0; 4], &["Eyes shut", "Eyes open"]);
        s.picked = [1, 2].into_iter().collect();
        s.chosen = Some(1);
        open_auto_blink(&mut s);
        let Some(Draft::Blink { shut, open, half, .. }) = s.dialogs.face.clone() else { panic!() };
        assert_eq!((shut, open, half), (1, Some(2), None));
        // The same picture twice is refused and nothing changes.
        let before = s.history.steps().0;
        accept(&mut s, &Draft::Blink { eyes: vec![1, 2], shut: 1, open: Some(1), half: None, from: 2.0, to: 5.0, frames: 3, seed: 5 });
        assert_eq!(s.status, "Pick a different layer for each of the eyes.");
        assert_eq!(s.history.steps().0, before);
        accept(&mut s, &Draft::Blink { eyes: vec![1, 2], shut: 1, open: Some(2), half: None, from: 1.0, to: 2.0, frames: 3, seed: 5 });
        assert!(s.status.ends_with("blinks over the eyes' time."), "{}", s.status);
        assert!(!s.scene.layers[1].p[slot::OPACITY].keys.keys().is_empty());
        assert_eq!(s.history.steps().0, before + 1);
        wavy_render::sound::forget_decoded_sound("check://face-blink");
    }
}
