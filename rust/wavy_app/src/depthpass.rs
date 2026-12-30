//! Layer > Camera > Bake Depth Pass: each 3D layer drawn grey by how far ahead
//! of the camera it stands (depthPassImage) over the Play Range into PNG
//! pictures, brought back as a footage layer at the top, off.

use crate::modal::ShowModal as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::{tidy_structures, Color, Scene, Wtf8};

use crate::app::State;

/// Black stands `near` px ahead of the camera or farther than `far`...: each
/// pixel's grey, white near and black far, as `width` x `height` opaque
/// pictures. None without a camera.
pub fn depth_pass_image(renderer: &mut wavy_render::Renderer, source: &Scene, frame: f64, near: f64, far: f64) -> Option<tiny_skia::Pixmap> {
    // Drawn twice through the camera's Depth Fog, all fog from near to far:
    // toward black, then toward white. A layer's pixel of colour c, covering a
    // and standing f of the way into the fog, comes out a*c*(1-f) the first
    // time and a*(c*(1-f)+f) the second: the two differ by a*f whatever c is.
    // What is covered less that difference is the depth, white near and black
    // far, for anything Depth Fog reaches.
    let mut s = source.clone();
    s.frame = frame;
    s.view_camera_on = false;
    s.linear_light = false;
    s.background = Color::rgba8(0, 0, 0, 0);
    let nearer = near.min(far).max(0.0);
    let farther = near.max(far).max(nearer + 1e-3);
    let mattes: Vec<Wtf8> = s.layers.iter().filter(|l| !l.track_matte_id.is_empty()).map(|l| l.track_matte_id.clone()).collect();
    let mut viewed = false;
    for slot in &mut s.layers {
        let l = Arc::make_mut(slot);
        l.isolated = false;
        if l.kind == "camera" {
            viewed = true;
            l.fog_enabled = true;
            l.fog_amount = 100.0;
            l.fog_start = nearer;
            l.fog_end = farther;
            continue;
        }
        // Left as they are: lights, what a layer is cut out by, what lies in a
        // group or holds others. Left out: what has no depth.
        if l.kind == "light" || mattes.contains(&l.id) || !l.group_id.is_empty() || l.is_structure() {
            continue;
        }
        if !l.three_d || l.kind == "effect" || l.kind == "audio" {
            l.visible = false;
            continue;
        }
        l.blend_mode = Wtf8::from("normal");
    }
    if !viewed {
        return None;
    }
    let (w, h) = (s.width.max(1) as u32, s.height.max(1) as u32);
    let mut through = |fog: Color| {
        for slot in &mut s.layers {
            if slot.kind == "camera" {
                Arc::make_mut(slot).fog_color = fog;
            }
        }
        renderer.render(&s, frame, w, h)
    };
    let dark = through(Color::rgba8(0, 0, 0, 255));
    let light = through(Color::rgba8(255, 255, 255, 255));
    if dark.width() != light.width() || dark.height() != light.height() {
        return None;
    }
    let mut depth = tiny_skia::Pixmap::new(dark.width(), dark.height())?;
    for ((out, a), b) in depth.data_mut().chunks_exact_mut(4).zip(dark.data().chunks_exact(4)).zip(light.data().chunks_exact(4)) {
        let into = (f64::from(b[0]) - f64::from(a[0]) + f64::from(b[1]) - f64::from(a[1]) + f64::from(b[2]) - f64::from(a[2])) / (3.0 * 255.0);
        let grey = (f64::from(a[3]) / 255.0 - into).clamp(0.0, 1.0);
        let g = (grey * 255.0).round() as u8;
        out.copy_from_slice(&[g, g, g, 255]);
    }
    Some(depth)
}

/// depthPassRange: White At and Black At offered for the camera a command
/// works on.
pub fn range(s: &State) -> Option<(f64, f64)> {
    let camera = wavy_core::camera::camera_for_command(&s.scene, &s.targets()).0?;
    let frames = Frames::new(&s.scene);
    let view = frames.world_matrix(camera, s.scene.frame).inverted()?;
    let (mut nearest, mut farthest, mut found) = (0.0f64, 0.0f64, false);
    for (i, l) in s.scene.layers.iter().enumerate() {
        if !l.visible || !wavy_core::camera::can_take_depth_fog(l) {
            continue;
        }
        let world = frames.world_matrix(i, s.scene.frame);
        // The layer's origin as this camera sees it: how far ahead it is.
        let p = [world.at(0, 3), world.at(1, 3), world.at(2, 3)];
        let ahead = f64::from(view.at(2, 0) * p[0] + view.at(2, 1) * p[1] + view.at(2, 2) * p[2] + view.at(2, 3));
        if !ahead.is_finite() || ahead < 1.0 {
            continue;
        }
        nearest = if found { nearest.min(ahead) } else { ahead };
        farthest = if found { farthest.max(ahead) } else { ahead };
        found = true;
    }
    if !found {
        return None;
    }
    let margin = (farthest - nearest).max(farthest * 0.2).max(1.0) * 0.1;
    Some(((nearest - margin).max(1.0), farthest + margin))
}

/// What is drawn and where.
pub struct Plan {
    scene: Scene,
    pub target: PathBuf,
    near: f64,
    far: f64,
    from: i32,
    to: i32,
}

fn native(path: &Path) -> String {
    path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR)
}

pub fn plan(s: &State, folder: &str, near: f64, far: f64) -> Result<Plan, String> {
    if !s.group.is_empty() {
        return Err("Bake Depth Pass works in the Main itself, not inside a group.".into());
    }
    let camera = s.scene.layers.iter().any(|l| l.kind == "camera");
    let standing = s.scene.layers.iter().any(|l| l.visible && wavy_core::camera::can_take_depth_fog(l));
    if !camera {
        return Err("Add a camera first: a depth pass is how far ahead of it each 3D layer stands.".into());
    }
    if !standing {
        return Err("A depth pass needs 3D layers: turn on 3D for the layers that stand in depth.".into());
    }
    if !(near >= 0.0) || !(far > near) {
        return Err("Black has to stand farther ahead of the camera than white.".into());
    }
    if folder.trim().is_empty() {
        return Err("Choose a folder for the depth pictures.".into());
    }
    let folder = Path::new(folder.trim());
    if std::fs::create_dir_all(folder).is_err() {
        return Err(format!("Bake Depth Pass: {} cannot be made.", native(folder)));
    }
    let mut target = folder.join("Depth Pass");
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("Depth Pass {n}"));
        n += 1;
    }
    Ok(Plan { scene: s.scene.clone(), target, near, far, from: s.scene.play_first(), to: s.scene.play_last() })
}

/// The pictures drawn; `progress` answering false stops it.
pub fn render(plan: &Plan, renderer: &mut wavy_render::Renderer, progress: &mut dyn FnMut(i32, i32, &str) -> bool) -> Result<(), String> {
    std::fs::create_dir_all(&plan.target).map_err(|e| e.to_string())?;
    let count = plan.to - plan.from + 1;
    for i in 0..count {
        if !progress(i, count, &format!("Drawing the depth\u{2026} frame {} of {count}", i + 1)) {
            return Err("Canceled".into());
        }
        let picture = depth_pass_image(renderer, &plan.scene, f64::from(plan.from + i), plan.near, plan.far).ok_or("there is no camera")?;
        picture.save_png(plan.target.join(format!("frame-{i:06}.png"))).map_err(|e| e.to_string())?;
    }
    progress(count, count, "Done");
    Ok(())
}

/// The pictures brought in as footage (one undo step) and put at the top, off.
pub fn finish(s: &mut State, plan: &Plan, drawn: Result<(), String>) -> Result<(), String> {
    if let Err(failed) = drawn {
        return Err(if failed == "Canceled" { "Bake Depth Pass stopped: nothing changed.".into() } else { format!("Bake Depth Pass could not draw the pictures: {failed}") });
    }
    let count = plan.to - plan.from + 1;
    let run = format!("{}/frame-[000000-{:06}].png|{}", plan.target.to_string_lossy().replace('\\', "/"), count - 1, s.scene.fps.max(1));
    let was = s.scene.assets.len();
    let steps = s.history.steps().0;
    if crate::import::import_paths(s, &[PathBuf::from(run)]) == 0 || s.scene.assets.len() <= was {
        s.dialogs.told = None;
        return Err(format!("Bake Depth Pass: the pictures in {} could not be read back.", native(&plan.target)));
    }
    let held = s.history.hold();
    crate::import::add_asset(s, was, f64::from(plan.from));
    let made = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.kind == "video"));
    let Some(made) = made else {
        s.history.release(held);
        if s.history.steps().0 > steps {
            s.undo();
        }
        return Err("Bake Depth Pass: the depth pictures could not be put in the Main.".into());
    };
    s.change(|scene| {
        let mut pass = (*scene.layers.remove(made)).clone();
        pass.name = "Depth Pass".into();
        pass.named_by_hand = true;
        pass.start = f64::from(plan.from);
        pass.duration = f64::from(count);
        pass.visible = false;
        pass.structure_id = Wtf8::new();
        scene.layers.insert(0, Arc::new(pass));
        tidy_structures(scene);
        scene.selected = 0;
    });
    s.history.release(held);
    s.chosen = Some(0);
    s.picked = s.chosen.into_iter().collect();
    s.status = format!(
        "Depth Pass: {count} frames, Main frames {} to {}, white {:.0} px ahead of the camera and black at {:.0}, in {}. It is off at the top: a matte by distance, or a map for a depth blur.",
        plan.from,
        plan.to,
        plan.near,
        plan.far,
        native(&plan.target)
    );
    Ok(())
}

struct Running {
    plan: Arc<Plan>,
    progress: Arc<Mutex<(i32, i32, String)>>,
    cancel: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Result<(), String>>,
}

#[derive(Default)]
pub struct DepthPass {
    /// The dialog, open: the folder, White At, Black At.
    dialog: Option<(String, f64, f64)>,
    running: Option<Running>,
}

/// The menu command.
pub fn open(s: &mut State) {
    if s.depth_pass.running.is_some() {
        return;
    }
    s.playing = None;
    let Some((near, far)) = range(s) else {
        s.status = if s.scene.layers.iter().any(|l| l.kind == "camera") {
            "A depth pass needs 3D layers in front of the camera.".into()
        } else {
            "Add a camera first: a depth pass is how far ahead of it each 3D layer stands.".into()
        };
        return;
    };
    let kept = wavy_script::settings::app_get("bake", "folder");
    let mut folder = if kept.is_undef() { String::new() } else { kept.string() };
    if folder.is_empty() || !Path::new(&folder).is_dir() {
        folder = match &s.path {
            Some(project) => project.parent().unwrap_or(Path::new("")).join(format!("{} Baked", project.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).to_string_lossy().into_owned(),
            None => wavy_script::places::home().join("Documents").join("Wavy-Flo Baked").to_string_lossy().into_owned(),
        };
    }
    s.depth_pass.dialog = Some((folder.replace('/', std::path::MAIN_SEPARATOR_STR), near.round(), far.round()));
}

pub fn frame(ctx: &egui::Context, s: &mut State) {
    if let Some((mut folder, mut near, mut far)) = s.depth_pass.dialog.take() {
        let mut shown = true;
        let mut answer = None;
        let (from, to) = (s.scene.play_first(), s.scene.play_last());
        egui::Window::new("Bake Depth Pass").collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(format!("Main frames {from} to {to}: each 3D layer drawn grey by how far ahead of the camera it stands -- white at White At, black at Black At and where nothing 3D is -- into PNG pictures, and brought back as a footage layer, off, at the top: a matte by distance, a map for a depth blur, or a pass for another program."));
            egui::Grid::new("depth_pass_form").num_columns(2).show(ui, |ui| {
                ui.label("White At");
                ui.add(crate::params::DialogNumber::new(&mut near).range(0.0..=1_000_000.0).max_decimals(0).suffix(" px ahead"));
                ui.end_row();
                ui.label("Black At");
                ui.add(crate::params::DialogNumber::new(&mut far).range(1.0..=1_000_000.0).max_decimals(0).suffix(" px ahead"));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.label("Into");
                ui.add(egui::TextEdit::singleline(&mut folder).desired_width(300.0));
                if ui.button("Browse\u{2026}").clicked() {
                    if let Some(picked) = rfd::FileDialog::new().set_title("Bake Depth Pass").set_directory(&folder).pick_folder() {
                        folder = picked.to_string_lossy().into_owned();
                    }
                }
            });
            if let Some(ok) = crate::modal::ok_cancel_plain(ui, "Bake") {
                answer = Some(ok);
            }
        });
        match answer {
            Some(true) => start(s, &folder, near, far),
            None if shown => s.depth_pass.dialog = Some((folder, near, far)),
            _ => {}
        }
    }
    let Some(running) = &s.depth_pass.running else { return };
    if running.thread.is_finished() {
        let Some(r) = s.depth_pass.running.take() else { return };
        let drawn = r.thread.join().unwrap_or_else(|_| Err("it failed".into()));
        if let Err(why) = finish(s, &r.plan, drawn) {
            s.status = why;
        }
        return;
    }
    let (done, total, label) = running.progress.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let cancel = running.cancel.clone();
    egui::Window::new("Bake Depth Pass").id(egui::Id::unique("depth_baking")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label(label);
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).desired_width(260.0));
        if crate::modal::lone(ui, "Cancel", false) {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

fn start(s: &mut State, folder: &str, near: f64, far: f64) {
    wavy_script::settings::app_set("bake", "folder", &wavy_script::V::from(folder.trim().replace('\\', "/")));
    let plan = match plan(s, folder, near, far) {
        Ok(plan) => Arc::new(plan),
        Err(why) => {
            s.status = why;
            return;
        }
    };
    let progress = Arc::new(Mutex::new((0, 1, "Drawing the depth\u{2026}".to_string())));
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
    s.depth_pass.running = Some(Running { plan, progress, cancel, thread });
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    #[test]
    fn two_cards_in_depth_are_two_greys_and_the_pass_comes_in_off() {
        let folder = std::env::temp_dir().join(format!("wavy-depth-{}", std::process::id()));
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 128;
            scene.height = 72;
            scene.fps = 30;
            scene.frames = 3;
            scene.layers.clear();
        });
        for (x, z, colour) in [(32.0, 0.0, "#ff0000"), (96.0, 100.0, "#00ff00")] {
            s.change(|scene| {
                wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
                // A new layer goes on top.
                let l = Arc::make_mut(&mut scene.layers[0]);
                l.three_d = true;
                l.color = Color::from_str(colour);
                l.p[slot::POSITION_X].base = x;
                l.p[slot::POSITION_Y].base = 36.0;
                l.p[slot::POSITION_Z].base = z;
                l.p[slot::SHAPE_WIDTH].base = 30.0;
                l.p[slot::SHAPE_HEIGHT].base = 30.0;
            });
        }
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "camera", &Wtf8::new());
        });
        let (near, far) = range(&s).unwrap();
        assert!(far > near && near > 0.0, "{near} {far}");
        let mut renderer = wavy_render::Renderer::new();
        let picture = depth_pass_image(&mut renderer, &s.scene, 0.0, near, far).unwrap();
        let grey = |x: u32| picture.pixel(x, 36).unwrap().red();
        // The nearer card is whiter than the farther, and nothing is black.
        assert!(grey(32) > grey(84) && grey(84) > 0, "{near} {far} {} {}", grey(32), grey(84));
        assert_eq!(picture.pixel(64, 4).unwrap().red(), 0);
        let steps = s.history.steps().0;
        let plan = plan(&s, &folder.to_string_lossy(), near, far).unwrap();
        let drawn = render(&plan, &mut renderer, &mut |_, _, _| true);
        finish(&mut s, &plan, drawn).unwrap();
        assert_eq!(s.history.steps().0, steps + 1);
        assert_eq!(std::fs::read_dir(&plan.target).unwrap().count(), 3);
        assert!(!s.scene.layers[0].visible && s.scene.layers[0].name.to_str() == "Depth Pass", "{}", s.status);
        s.undo();
        assert_eq!(s.scene.layers.len(), 3);
        let _ = std::fs::remove_dir_all(folder);
    }
}
