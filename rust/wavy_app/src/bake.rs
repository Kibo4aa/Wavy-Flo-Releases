//! Layer > Bake into Footage (bakeTargets, bakeIntoFootage): the chosen layers
//! drawn alone into PNG pictures that keep their transparency, brought back as
//! one footage layer above them; they are turned off and tucked under it, kept
//! to change and bake again. One undo step.

use crate::modal::ShowModal as _;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use wavy_core::edit::structure_contents;
use wavy_core::project::{new_id, slot, tidy_structures, Json, Layer, Scene, Wtf8};

use crate::app::State;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
use crate::export::RenderSettings;

/// What is to be baked, and how it goes back in.
pub struct Plan {
    /// The Main with the chosen alone drawn.
    baking: Scene,
    /// The run of pictures goes into this folder.
    pub target: PathBuf,
    from: i32,
    to: i32,
    chosen: Vec<Wtf8>,
    drawn: HashSet<Wtf8>,
    title: String,
    kept_mode: Wtf8,
}

fn draws(l: &Layer) -> bool {
    l.visible && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty" | b"effect") && !l.is_structure()
}

/// bakeTargets: the chosen layers that draw, and the Main's frames they are on.
pub fn targets(s: &State) -> Result<(Vec<usize>, i32, i32), String> {
    if !s.group.is_empty() {
        return Err("Bake into Footage works in the Main itself, not inside a group.".into());
    }
    // Sound is left as it is: only what draws is baked.
    let mut chosen: Vec<usize> = s.targets().into_iter().filter(|&i| {
        let l = &s.scene.layers[i];
        l.visible && !l.is_reference() && l.kind != "audio"
    }).collect();
    chosen.sort_unstable();
    if chosen.is_empty() {
        return Err("Select the layers to bake: turned on, and not Reference Layers.".into());
    }
    let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
    for &index in &chosen {
        let mut those = vec![index];
        if s.scene.layers[index].is_structure() {
            those.extend(structure_contents(&s.scene, index));
        }
        for each in those {
            let l = &s.scene.layers[each];
            if draws(l) {
                first = first.min(l.start);
                last = last.max(l.start + l.duration);
            }
        }
    }
    if first > last {
        return Err("Nothing among the selected layers draws a picture to bake.".into());
    }
    let from = (((first + 1e-9).floor()) as i32).max(0);
    let to = (((last - 1e-9).ceil()) as i32 - 1).min(s.scene.frames - 1);
    if to < from {
        return Err("The selected layers are on none of the Main's frames.".into());
    }
    Ok((chosen, from, to))
}

/// Where the pictures go and what is drawn into them.
pub fn plan(s: &State, folder: &str) -> Result<Plan, String> {
    let (chosen, from, to) = targets(s)?;
    if folder.trim().is_empty() {
        return Err("Choose a folder for the baked pictures.".into());
    }
    // Kept by id: the list changes under them. What is drawn: the chosen and,
    // for a Layer Struktur, what it holds; and the layers they are cut out by.
    let (mut ids, mut drawn, mut mattes) = (Vec::new(), HashSet::new(), HashSet::new());
    for &index in &chosen {
        let l = &s.scene.layers[index];
        ids.push(l.id.clone());
        drawn.insert(l.id.clone());
        if l.is_structure() {
            for inside in structure_contents(&s.scene, index) {
                drawn.insert(s.scene.layers[inside].id.clone());
            }
        }
    }
    for l in &s.scene.layers {
        if drawn.contains(&l.id) && !l.track_matte_id.is_empty() {
            mattes.insert(l.track_matte_id.clone());
        }
    }
    let top = &s.scene.layers[chosen[0]];
    let alone = chosen.len() == 1 && !top.is_structure();
    let kept_mode = if alone { top.blend_mode.clone() } else { Wtf8::from("normal") };
    let title = if chosen.len() == 1 { top.name.to_string() } else { format!("{} and {} more", top.name, chosen.len() - 1) };
    // The Main with them alone drawn: its cameras and lights stay, and what
    // they are cut out by; the rest is turned off and nothing is isolated.
    let mut baking = s.scene.clone();
    for slot in &mut baking.layers {
        let l = Arc::make_mut(slot);
        l.isolated = false;
        if drawn.contains(&l.id) {
            if alone {
                l.blend_mode = Wtf8::from("normal");
            }
            continue;
        }
        if !l.group_id.is_empty() || l.kind == "camera" || l.kind == "light" || mattes.contains(&l.id) {
            continue;
        }
        l.visible = false;
    }
    let base: String = title.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let base = match base.trim() {
        "" => "Layers",
        named => named,
    };
    let folder = Path::new(folder.trim());
    if std::fs::create_dir_all(folder).is_err() {
        return Err(format!("Bake into Footage: {} cannot be made.", native(folder)));
    }
    let mut target = folder.join(format!("{base} baked"));
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("{base} baked {n}"));
        n += 1;
    }
    Ok(Plan { baking, target, from, to, chosen: ids, drawn, title, kept_mode })
}

fn native(path: &Path) -> String {
    path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR)
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
pub fn render(_: &Plan, _: &mut wavy_render::Renderer, _: &mut dyn FnMut(i32, i32, &str) -> bool) -> Result<(), String> {
    Err("rendering to files is not there on this system yet".into())
}

/// The pictures drawn; `progress` answering false stops it.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub fn render(plan: &Plan, renderer: &mut wavy_render::Renderer, progress: &mut dyn FnMut(i32, i32, &str) -> bool) -> Result<(), String> {
    let settings = RenderSettings { format: 1, include_audio: false, preserve_transparency: true, first_frame: plan.from, last_frame: plan.to, ..RenderSettings::default() };
    crate::export::render_to_file(&plan.baking, &settings, &plan.target, renderer, progress, false)
}

/// The baked pictures brought in as footage and put where the layers were.
pub fn finish(s: &mut State, plan: &Plan, drawn: Result<(), String>) -> Result<(), String> {
    if let Err(failed) = drawn {
        return Err(if failed == "Canceled" { "Bake into Footage stopped: nothing changed.".into() } else { format!("Bake into Footage could not draw the pictures: {failed}") });
    }
    let count = plan.to - plan.from + 1;
    let run = format!("{}/frame-[000000-{:06}].png|{}", plan.target.to_string_lossy().replace('\\', "/"), count - 1, s.scene.fps.max(1));
    let was = s.scene.assets.len();
    let steps = s.history.steps().0;
    if crate::import::import_paths(s, &[PathBuf::from(run)]) == 0 || s.scene.assets.len() <= was {
        s.dialogs.told = None;
        return Err(format!("Bake into Footage: the pictures in {} could not be read back.", native(&plan.target)));
    }
    // Brought in as footage (the one undo step), then put in the Main.
    let held = s.history.hold();
    crate::import::add_asset(s, was, f64::from(plan.from));
    let made = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.kind == "video"));
    let Some(made) = made else {
        s.history.release(held);
        if s.history.steps().0 > steps {
            s.undo();
        }
        return Err("Bake into Footage: the baked pictures could not be put in the Main.".into());
    };
    let mut sounds = 0;
    s.change(|scene| {
        let mut baked = (*scene.layers.remove(made)).clone();
        baked.name = Wtf8::from(format!("{} (baked)", plan.title).as_str());
        baked.named_by_hand = true;
        baked.start = f64::from(plan.from);
        baked.duration = f64::from(count);
        baked.blend_mode = plan.kept_mode.clone();
        let at = scene.layers.iter().position(|l| plan.chosen.contains(&l.id)).unwrap_or(scene.layers.len());
        if let Some(l) = scene.layers.get(at) {
            baked.structure_id = l.structure_id.clone();
        }
        // Footage that has sound keeps it playing, from a sound layer of its
        // own.
        let heard: Vec<Layer> = scene
            .layers
            .iter()
            .filter(|l| plan.drawn.contains(&l.id) && l.visible && l.audio_enabled && crate::timelinerows::has_sound(l))
            .map(|l| {
                let mut sound = Layer {
                    id: new_id(),
                    kind: "audio".into(),
                    name: Wtf8::from(format!("{} (sound)", l.name).as_str()),
                    named_by_hand: true,
                    path: l.path.clone(),
                    group_id: baked.group_id.clone(),
                    structure_id: baked.structure_id.clone(),
                    start: l.start,
                    duration: l.duration,
                    source_offset_ms: l.source_offset_ms,
                    source_duration_ms: l.source_duration_ms,
                    time_remap: l.time_remap,
                    ..Layer::default()
                };
                sound.p[slot::TIME_REMAP] = l.p[slot::TIME_REMAP].clone();
                sound.p[slot::AUDIO_LEVELS] = l.p[slot::AUDIO_LEVELS].clone();
                for key in ["markers", "keepPitch"] {
                    if let Some(kept) = l.extra.get(key) {
                        sound.extra.insert(key, kept.clone());
                    }
                }
                sound
            })
            .collect();
        sounds = heard.len();
        let id = baked.id.clone();
        scene.layers.insert(at, Arc::new(baked));
        for (i, sound) in heard.into_iter().enumerate() {
            scene.layers.insert(at + 1 + i, Arc::new(sound));
        }
        for slot in &mut scene.layers {
            if plan.chosen.contains(&slot.id) {
                let l = Arc::make_mut(slot);
                l.visible = false;
                l.extra.insert("tucked", Json::Bool(true));
            }
        }
        tidy_structures(scene);
        scene.selected = scene.layers.iter().position(|l| l.id == id).map_or(-1, |i| i as i32);
    });
    s.history.release(held);
    s.chosen = usize::try_from(s.scene.selected).ok();
    s.picked = s.chosen.into_iter().collect();
    let mut said = format!("{} baked into {count} frames of footage, Main frames {} to {}, in {}; ", plan.title, plan.from, plan.to, native(&plan.target));
    said += if plan.chosen.len() == 1 { "the layer is off and tucked under it." } else { "the layers are off and tucked under it." };
    if sounds > 0 {
        said += " Their sound plays from a sound layer of its own.";
    }
    s.status = said;
    Ok(())
}

struct Running {
    plan: Arc<Plan>,
    progress: Arc<Mutex<(i32, i32, String)>>,
    cancel: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Result<(), String>>,
}

#[derive(Default)]
pub struct Bake {
    /// The dialog, open: the folder the pictures go into.
    dialog: Option<String>,
    running: Option<Running>,
}

/// The menu command: asks where the pictures go.
pub fn open(s: &mut State) {
    if s.bake.running.is_some() {
        return;
    }
    if let Err(why) = targets(s) {
        s.status = why;
        return;
    }
    let kept = wavy_script::settings::app_get("bake", "folder");
    let mut folder = if kept.is_undef() { String::new() } else { kept.string() };
    if folder.is_empty() || !Path::new(&folder).is_dir() {
        folder = match &s.path {
            Some(project) => project.parent().unwrap_or(Path::new("")).join(format!("{} Baked", project.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).to_string_lossy().into_owned(),
            None => wavy_script::places::home().join("Documents").join("Wavy-Flo Baked").to_string_lossy().into_owned(),
        };
    }
    s.bake.dialog = Some(folder.replace('/', std::path::MAIN_SEPARATOR_STR));
}

/// The dialog and the baking; called every pass over the window.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if let Some(mut folder) = s.bake.dialog.take() {
        match targets(s) {
            Err(why) => s.status = why,
            Ok((chosen, from, to)) => {
                let what = if chosen.len() == 1 { s.scene.layers[chosen[0]].name.to_string() } else { format!("{} layers", chosen.len()) };
                let mut shown = true;
                let mut answer = None;
                egui::Window::new("Bake into Footage").collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(format!("{what}, Main frames {from} to {to}: drawn alone into PNG pictures that keep their transparency, and brought back as one footage layer above them. They are turned off and tucked under it, kept to change and bake again."));
                    ui.horizontal(|ui| {
                        ui.label("Into");
                        ui.add(egui::TextEdit::singleline(&mut folder).desired_width(300.0));
                        if ui.button("Browse\u{2026}").clicked() {
                            if let Some(picked) = rfd::FileDialog::new().set_title("Bake into Footage").set_directory(&folder).pick_folder() {
                                folder = picked.to_string_lossy().into_owned();
                            }
                        }
                    });
                    if let Some(ok) = crate::modal::ok_cancel_plain(ui, "Bake") {
                        answer = Some(ok);
                    }
                });
                match answer {
                    Some(true) => start(s, &folder),
                    None if shown => s.bake.dialog = Some(folder),
                    _ => {}
                }
            }
        }
    }
    let Some(running) = &s.bake.running else { return };
    if running.thread.is_finished() {
        let Some(r) = s.bake.running.take() else { return };
        let drawn = r.thread.join().unwrap_or_else(|_| Err("it failed".into()));
        if let Err(why) = finish(s, &r.plan, drawn) {
            s.status = why;
        }
        return;
    }
    let (done, total, label) = running.progress.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let cancel = running.cancel.clone();
    egui::Window::new("Bake into Footage").id(egui::Id::unique("baking")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label(label);
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(260.0));
        if crate::modal::lone(ui, "Cancel", false) {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

fn start(s: &mut State, folder: &str) {
    wavy_script::settings::app_set("bake", "folder", &wavy_script::V::from(folder.trim().replace('\\', "/")));
    let plan = match plan(s, folder) {
        Ok(plan) => Arc::new(plan),
        Err(why) => {
            s.status = why;
            return;
        }
    };
    s.playing = None;
    let progress = Arc::new(Mutex::new((0, 1, "Baking\u{2026}".to_string())));
    let cancel = Arc::new(AtomicBool::new(false));
    let (p, c, job) = (progress.clone(), cancel.clone(), plan.clone());
    let thread = std::thread::spawn(move || {
        let mut renderer = wavy_render::Renderer::new();
        renderer.set_packs(wavy_render::packs::program_packs(None));
        render(&job, &mut renderer, &mut |done, total, label| {
            *p.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (done, total, label.to_string());
            !c.load(Ordering::Relaxed)
        })
    });
    s.bake.running = Some(Running { plan, progress, cancel, thread });
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn a_solid_baked_and_the_layer_tucked_under_it() {
        let folder = std::env::temp_dir().join(format!("wavy-bake-{}", std::process::id()));
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 64;
            scene.height = 36;
            scene.fps = 30;
            scene.frames = 60;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "fill", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.start = 10.0;
            l.duration = 4.0;
            l.name = "Box".into();
            l.blend_mode = "screen".into();
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        let steps = s.history.steps().0;
        let plan = plan(&s, &folder.to_string_lossy()).unwrap();
        assert_eq!((plan.from, plan.to), (10, 13));
        let mut renderer = wavy_render::Renderer::new();
        let drawn = render(&plan, &mut renderer, &mut |_, _, _| true);
        finish(&mut s, &plan, drawn).unwrap();
        assert_eq!(s.history.steps().0, steps + 1);
        assert_eq!(s.scene.layers.len(), 2);
        let (baked, kept) = (&s.scene.layers[0], &s.scene.layers[1]);
        assert_eq!((baked.name.to_string(), baked.kind.to_string(), baked.start, baked.duration, baked.blend_mode.to_string()), ("Box (baked)".into(), "video".into(), 10.0, 4.0, "screen".into()));
        assert!(!kept.visible && crate::layertools::switched(kept, "tucked"));
        assert_eq!(std::fs::read_dir(&plan.target).unwrap().count(), 4);
        assert!(s.status.ends_with("the layer is off and tucked under it."), "{}", s.status);
        s.undo();
        assert_eq!((s.scene.layers.len(), s.scene.layers[0].visible, s.scene.assets.len()), (1, true, 0));
        let _ = std::fs::remove_dir_all(folder);
    }
}
