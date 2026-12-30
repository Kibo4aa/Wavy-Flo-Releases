//! Layer > Time > Find Cuts in Footage (findCutsCore, findCuts): each video
//! layer whose time runs straight on has its footage read for the cuts from
//! one shot to the next, and at each one inside the layer either a layer
//! marker named "Cut" or a split. One undo step.

use crate::modal::ShowModal as _;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::{sort_markers, Marker, Wtf8};
use wavy_media::footage::layer_footage_time;

use crate::app::State;
use crate::layertools::{layer_markers, set_layer_markers, source_start};

/// A layer to read, by its id.
struct Job {
    id: Wtf8,
    name: String,
    source: String,
    duration_ms: f64,
}

/// What reading one gave: the new shots' times (100 ns), or why not.
type Found = Result<Vec<i64>, String>;

struct Reading {
    jobs: Arc<Vec<Job>>,
    /// Why layers were left out before reading.
    notes: Vec<String>,
    split: bool,
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<f64>>,
    thread: std::thread::JoinHandle<Vec<Found>>,
}

#[derive(Default)]
pub struct FindCuts {
    /// The dialog, open: split or mark, and the sensitivity.
    dialog: Option<(bool, i32)>,
    reading: Option<Reading>,
}

/// timeLayerTargets: the selected video layers.
fn targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "video").collect()
}

fn jobs_of(s: &State, layers: &[usize]) -> (Vec<Job>, Vec<String>) {
    let (mut jobs, mut notes) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for &i in layers {
        let Some(l) = s.scene.layers.get(i) else { continue };
        if !seen.insert(i) || l.kind != "video" || l.locked || l.path.is_empty() || l.duration < 2.0 {
            continue;
        }
        if l.time_remap {
            notes.push(format!("{}: its time is remapped", l.name));
            continue;
        }
        jobs.push(Job { id: l.id.clone(), name: l.name.to_string(), source: wavy_render::footage_source(l), duration_ms: l.source_duration_ms });
    }
    (jobs, notes)
}

/// Every job's footage read, one after another. Stops at the first that was
/// told to.
fn read(jobs: &[Job], sensitivity: f64, progress: &mut dyn FnMut(f64) -> bool) -> Vec<Found> {
    let mut all = Vec::new();
    for (c, job) in jobs.iter().enumerate() {
        let mut part = |f: f64| progress((c as f64 + f) / jobs.len() as f64);
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        let found = wavy_media::cuts::find_footage_cuts(&job.source, job.duration_ms, sensitivity, &mut part).map(|c| c.times);
        #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
        let found: Found = {
            let _ = (&mut part, sensitivity, &job.source, job.duration_ms);
            Err("Finding cuts is not there on this system.".into())
        };
        let stopped = found.as_ref().err().is_some_and(|why| why == "Stopped.");
        all.push(found);
        if stopped {
            break;
        }
    }
    all
}

/// Marks or splits what was found; how many cuts, and what each layer gave.
fn apply(s: &mut State, jobs: &[Job], found: &[Found], mut notes: Vec<String>, split: bool) -> (usize, String) {
    if found.iter().any(|f| f.as_ref().err().is_some_and(|why| why == "Stopped.")) {
        return (0, "Stopped.".into());
    }
    let fps = s.scene.fps.max(1);
    // A layer's id, and the Main's frames to cut at.
    let mut plan: Vec<(Wtf8, Vec<f64>)> = Vec::new();
    let mut cuts = 0;
    for (job, found) in jobs.iter().zip(found) {
        let times = match found {
            Ok(times) => times,
            Err(why) => {
                notes.push(format!("{}: {why}", job.name));
                continue;
            }
        };
        let Some(li) = s.scene.layers.iter().position(|l| l.id == job.id) else { continue };
        let l = &s.scene.layers[li];
        let frames = Frames::new(&s.scene);
        let time_at = |f: f64| layer_footage_time(l, &frames, li, f, fps);
        // Each cut at the first whole frame of the layer that shows the new
        // shot, the frame before it showing the old one: cuts in footage the
        // layer leaves out are passed over.
        let mut at: Vec<f64> = Vec::new();
        let last = (l.duration - 1e-9).ceil() as i64;
        let mut f = 1i64;
        for &time in times {
            if time_at(0.0) >= time - 5000 {
                continue;
            }
            while f < last && time_at(f as f64) < time - 5000 {
                f += 1;
            }
            if f >= last {
                break;
            }
            let frame = l.start + f as f64;
            if at.last().is_none_or(|&before| frame > before + 0.5) {
                at.push(frame);
            }
        }
        if at.is_empty() {
            notes.push(format!("{}: no cut", job.name));
            continue;
        }
        cuts += at.len();
        notes.push(format!("{}: {} cut{}", job.name, at.len(), if at.len() == 1 { "" } else { "s" }));
        plan.push((job.id.clone(), at));
    }
    let said = notes.join("; ");
    if cuts == 0 {
        return (0, said);
    }
    let mut pieces: HashSet<Wtf8> = HashSet::new();
    s.change(|scene| {
        for (id, at) in &plan {
            if split {
                pieces.insert(id.clone());
                // From the last cut back, each taken off the head, which keeps
                // its id.
                for &cut in at.iter().rev() {
                    let Some(head) = scene.layers.iter().position(|l| &l.id == id) else { break };
                    if let Some(tail) = edit::split_layer(scene, head, cut) {
                        pieces.insert(scene.layers[tail].id.clone());
                    }
                }
            } else {
                let fps = scene.fps;
                let Some(index) = scene.layers.iter().position(|l| &l.id == id) else { continue };
                let l = Arc::make_mut(&mut scene.layers[index]);
                let start = source_start(l, fps);
                let mut markers = layer_markers(l);
                for &cut in at {
                    if !markers.iter().any(|m| (start + m.frame - cut).abs() < 0.5) {
                        markers.push(Marker { frame: cut - start, label: Wtf8::from("Cut"), ..Marker::default() });
                    }
                }
                sort_markers(&mut markers);
                set_layer_markers(l, &markers);
            }
        }
    });
    if split {
        s.picked = (0..s.scene.layers.len()).filter(|&i| pieces.contains(&s.scene.layers[i].id)).collect();
        s.chosen = s.picked.iter().next().copied();
    }
    (cuts, said)
}

fn say(s: &mut State, cuts: usize, said: &str, split: bool) {
    s.status = if cuts == 0 {
        format!("No cut made. {said}")
    } else {
        format!("{cuts} cut{} {}. {said}", if cuts == 1 { "" } else { "s" }, if split { "made: each shot is a layer, selected" } else { "marked" })
    };
}

/// The menu command: asks what to do at each cut.
pub fn open(s: &mut State) {
    if targets(s).is_empty() {
        s.status = "Select the video layers to look for cuts in.".into();
        return;
    }
    if s.cuts.reading.is_some() {
        return;
    }
    let split = wavy_script::settings::app_get("cuts", "split").string() == "true";
    let kept = wavy_script::settings::app_get("cuts", "sensitivity").num();
    s.cuts.dialog = Some((split, if kept.is_finite() { (kept as i32).clamp(1, 100) } else { 50 }));
}

/// The dialog and the reading; called every pass over the window.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if let Some((mut split, mut sensitivity)) = s.cuts.dialog.take() {
        const WHAT: [&str; 2] = ["Mark each cut", "Split the layer at each cut"];
        let mut shown = true;
        let mut answer = None;
        egui::Window::new("Find Cuts in Footage").collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
            egui::Grid::new("find cuts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("At each cut");
                egui::ComboBox::from_id_salt("cuts what").selected_text(WHAT[usize::from(split)]).show_ui(ui, |ui| {
                    ui.selectable_value(&mut split, false, WHAT[0]);
                    ui.selectable_value(&mut split, true, WHAT[1]);
                });
                ui.end_row();
                ui.label("Sensitivity");
                ui.add(crate::params::DialogNumber::new(&mut sensitivity).range(1..=100));
                ui.end_row();
            });
            ui.set_max_width(380.0);
            ui.label("Reads the footage of each selected video layer, small, for the pictures where one shot gives way to the next. Higher sensitivity finds softer cuts; a flash is no cut. Layers whose time is remapped are left out.");
            if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
                answer = Some(ok);
            }
        });
        match answer {
            Some(true) => start(s, split, sensitivity),
            None if shown => s.cuts.dialog = Some((split, sensitivity)),
            _ => {}
        }
    }
    let Some(reading) = &s.cuts.reading else { return };
    if reading.thread.is_finished() {
        let Some(r) = s.cuts.reading.take() else { return };
        let found = r.thread.join().unwrap_or_default();
        let (cuts, said) = apply(s, &r.jobs, &found, r.notes, r.split);
        say(s, cuts, &said, r.split);
        return;
    }
    let done = *reading.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stop = reading.stop.clone();
    egui::Window::new("Find Cuts in Footage").id(egui::Id::unique("looking for cuts")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label("Looking for cuts\u{2026}");
        ui.add(egui::ProgressBar::new(done as f32).desired_width(260.0));
        if ui.button("Stop").clicked() {
            stop.store(true, Ordering::Relaxed);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

fn start(s: &mut State, split: bool, sensitivity: i32) {
    wavy_script::settings::app_set("cuts", "split", &wavy_script::V::from(split.to_string()));
    wavy_script::settings::app_set("cuts", "sensitivity", &wavy_script::V::from(sensitivity.to_string()));
    let (jobs, notes) = jobs_of(s, &targets(s));
    if jobs.is_empty() {
        say(s, 0, &notes.join("; "), split);
        return;
    }
    let jobs = Arc::new(jobs);
    let (stop, done) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(0.0)));
    let (jobs2, stop2, done2) = (jobs.clone(), stop.clone(), done.clone());
    let thread = std::thread::spawn(move || {
        read(&jobs2, f64::from(sensitivity), &mut |f| {
            *done2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = f;
            !stop2.load(Ordering::Relaxed)
        })
    });
    s.cuts.reading = Some(Reading { jobs, notes, split, stop, done, thread });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found_at(frames: &[i64]) -> Vec<Found> {
        vec![Ok(frames.iter().map(|&k| k * 10_000_000 / 30).collect())]
    }

    /// The Qt program's own check: a 60 frame layer starting at 5, its shots
    /// changing at pictures 20 and 35, marked and split at 25 and 40.
    #[test]
    fn marked_and_split_at_the_shots() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.fps = 30;
            scene.frames = 90;
            let l = wavy_core::project::Layer {
                kind: "video".into(),
                name: "Shots".into(),
                path: "shots.mp4".into(),
                start: 5.0,
                duration: 60.0,
                source_duration_ms: 2000.0,
                ..wavy_core::project::Layer::default()
            };
            scene.layers.clear();
            scene.layers.push(Arc::new(l));
        });
        let steps = s.history.steps().0;
        let (jobs, notes) = jobs_of(&s, &[0]);
        let (marked, said) = apply(&mut s, &jobs, &found_at(&[20, 35]), notes, false);
        assert_eq!((marked, said.as_str()), (2, "Shots: 2 cuts"));
        assert_eq!(s.history.steps().0, steps + 1);
        let markers = layer_markers(&s.scene.layers[0]);
        let at: Vec<f64> = markers.iter().map(|m| source_start(&s.scene.layers[0], 30) + m.frame).collect();
        assert_eq!(at, vec![25.0, 40.0]);
        assert_eq!(markers[0].label, Wtf8::from("Cut"));
        s.undo();
        assert!(layer_markers(&s.scene.layers[0]).is_empty());
        let (jobs, notes) = jobs_of(&s, &[0]);
        let (split, _) = apply(&mut s, &jobs, &found_at(&[20, 35]), notes, true);
        let mut spans: Vec<(f64, f64)> = s.scene.layers.iter().map(|l| (l.start, l.duration)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!((split, spans), (2, vec![(5.0, 20.0), (25.0, 15.0), (40.0, 25.0)]));
    }
}
