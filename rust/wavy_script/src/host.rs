//! What a script reaches of the editor (script_host.h's ScriptHost). Every
//! part but the Main itself is optional: a host without menus, a Render
//! Queue or a playing preview leaves those as they are here.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use tiny_skia::Pixmap;
use wavy_core::project::{Object, Scene};

use crate::value::V;

/// A long piece of work on a thread of its own (a movie rendered, a point
/// tracked): watched by the script while it runs, so the script can hear how
/// far it is and stop it.
#[derive(Default)]
pub struct Work {
    pub done: AtomicI32,
    pub total: AtomicI32,
    pub finished: AtomicBool,
    pub cancel: AtomicBool,
    /// What it came to (an error's text, a target), once finished.
    pub outcome: Mutex<Option<Result<String, String>>>,
    /// Whether each step waits for the script to have heard of it (its
    /// onProgress answers before the next frame, as renderToFile's callback did).
    pub gated: AtomicBool,
    /// The last step the script heard of.
    pub heard: AtomicI32,
}

impl Work {
    pub fn new() -> Arc<Work> {
        let work = Work::default();
        work.heard.store(-1, Ordering::Relaxed);
        Arc::new(work)
    }

    /// A step reported by the work's thread: false when it is to stop. Where
    /// the script listens, it waits until the script has heard of it.
    pub fn step(&self, done: i32, total: i32) -> bool {
        self.done.store(done, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        if self.gated.load(Ordering::Acquire) {
            let began = std::time::Instant::now();
            while self.heard.load(Ordering::Acquire) < done && !self.cancel.load(Ordering::Relaxed) && began.elapsed() < std::time::Duration::from_secs(30) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        !self.cancel.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> (i32, i32) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    pub fn finish(&self, outcome: Result<String, String>) {
        *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        self.finished.store(true, Ordering::Release);
    }
}

pub trait Host {
    /// The project as it is.
    fn scene(&mut self) -> &mut Scene;
    /// Wavy-Flo's own version.
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
    /// The Main's name.
    fn main_name(&mut self) -> Option<String> {
        None
    }
    /// "" for the Main, or the group shown.
    fn active_composition(&mut self) -> Option<String> {
        None
    }
    fn open_composition(&mut self, _id: &str) {}
    /// Layer ids, top first; None where there is no editor to have chosen any.
    fn selected_layers(&mut self) -> Option<Vec<String>> {
        None
    }
    fn select_layers(&mut self, _ids: &[String]) {}
    /// Before the first change of a run (the Undo step).
    fn checkpoint(&mut self) {}
    /// After a run that changed something.
    fn refresh(&mut self) {}
    fn effect_names(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Every effect as wavy.effects tells of it.
    fn effect_info(&mut self) -> Vec<V> {
        Vec::new()
    }
    /// Whether apply_effect can put effects on layers.
    fn applies_effects(&mut self) -> bool {
        false
    }
    /// An effect put on a layer the way the Effects panel does; None where the
    /// host cannot.
    fn apply_effect(&mut self, _layer: &str, _effect: &str) -> Option<bool> {
        None
    }
    /// What the project keeps the effect called so under; None for one there is not.
    fn effect_key(&mut self, effect: &str) -> Option<String> {
        Some(effect.to_string())
    }
    fn project_file(&mut self) -> Option<String> {
        None
    }
    /// To this path ("" where it is).
    fn save_project(&mut self, _path: &str) -> bool {
        false
    }
    fn import_files(&mut self, _paths: &[String]) {}
    fn undo(&mut self) {}
    fn redo(&mut self) {}
    /// $.writeln, wavy.log.
    fn log(&mut self, _text: &str) {}
    fn playing(&mut self) -> Option<bool> {
        None
    }
    fn set_playing(&mut self, _on: bool) {}
    /// Up with every change of the project (and every Undo and Redo).
    fn revision(&mut self) -> Option<u64> {
        None
    }
    /// The status bar's message.
    fn status(&mut self, _text: &str, _ms: i32) {}
    /// The editor's menu items, "File/Save Project" ...
    fn commands(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Whether there are menus a script can add to.
    fn has_menus(&mut self) -> bool {
        false
    }
    /// A menu item by its whole path ("Layer/Precompose") or its own name when
    /// only one item has it: None when there is none, else whether it can be
    /// done now (its menu brought up to date first, as opening it would).
    fn command_state(&mut self, _path: &str) -> Option<bool> {
        None
    }
    /// ... and run as if clicked, as part of the script's Undo step.
    fn run_command(&mut self, _path: &str) {}
    /// A menu item of the script's own (its menu path, "Scripts" first when
    /// only a name was given). None where there are no menus; Err why not.
    fn add_command(&mut self, _id: i32, _path: &[String], _shortcut: &str) -> Option<Result<(), String>> {
        None
    }
    fn remove_command(&mut self, _id: i32) {}
    /// The Text Animation presets: each {name, settings, in?, out?...}.
    fn text_presets(&mut self) -> Vec<V> {
        Vec::new()
    }
    /// A frame of `scene` as the editor draws it (premultiplied), `width`
    /// by `height`; None draws it with the plain renderer.
    fn render(&mut self, _scene: &Scene, _frame: f64, _width: u32, _height: u32) -> Option<Pixmap> {
        None
    }
    /// A movie (or a PNG sequence) of `scene` rendered to `target` on a
    /// thread of its own, with the Render dialog's settings ({format,
    /// processingDepth, bitrateMbps, includeAudio, preserveTransparency,
    /// firstFrame, lastFrame}).
    fn render_video(&mut self, scene: Scene, settings: &Object, target: &Path) -> Result<Arc<Work>, String> {
        render_in_background(scene, settings, target, String::new())
    }
    /// The Render Queue: its items (with state, done, total, message and target).
    fn render_queue_items(&mut self) -> Vec<V> {
        Vec::new()
    }
    fn render_queue_add(&mut self, _item: &Object) -> bool {
        false
    }
    fn render_queue_remove(&mut self, _id: &str) -> bool {
        false
    }
    fn render_queue_run(&mut self, _start: bool) {}
    fn render_queue_busy(&mut self) -> bool {
        false
    }
    /// wavy.ui.panel: a panel docked in the editor, titled; false where there is none.
    fn dock_panel(&mut self, _id: i32, _title: &str) -> bool {
        false
    }
}

/// A movie rendered as the Render dialog renders one (wavy_export), on a
/// thread of its own: `settings` as Host::render_video has them, FFmpeg where
/// the person put it ("" to look for it).
pub fn render_in_background(scene: Scene, settings: &Object, target: &Path, ffmpeg: String) -> Result<Arc<Work>, String> {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        use wavy_core::edit::json_int;
        let rs = wavy_export::RenderSettings {
            format: json_int(settings.get("format"), 0).clamp(0, wavy_export::RENDER_FORMAT_LAST),
            processing_depth: json_int(settings.get("processingDepth"), 0),
            bitrate_mbps: json_int(settings.get("bitrateMbps"), 50).clamp(1, 2000),
            include_audio: settings.bool_or("includeAudio", true),
            preserve_transparency: settings.bool_or("preserveTransparency", false),
            ffmpeg_path: ffmpeg,
            first_frame: json_int(settings.get("firstFrame"), 0).max(0),
            last_frame: json_int(settings.get("lastFrame"), -1),
        };
        let work = Work::new();
        let watching = work.clone();
        let target = target.to_path_buf();
        std::thread::spawn(move || {
            let mut renderer = wavy_render::Renderer::new();
            renderer.set_packs(wavy_render::packs::program_packs(None));
            let result = wavy_export::render_to_file(
                &scene,
                &rs,
                &target,
                &mut renderer,
                &mut |done, total, _label| watching.step(done, total),
                true,
            );
            watching.finish(result.map(|()| String::new()));
        });
        Ok(work)
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    {
        let _ = (scene, settings, target, ffmpeg);
        Err("Movies cannot be rendered here".into())
    }
}
