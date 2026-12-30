//! Scripts in the editor (main.cpp's scriptHost, runScriptFile,
//! openScriptPanel, fillScriptsMenu, runStartupScripts): each runs on a
//! thread of its own (wavy_script::Script), its calls of the bridge answered
//! here between frames against the Main being worked on; its windows and
//! docked panels drawn in egui, what the person does with them sent back.

use crate::modal::ShowModal as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, KeyboardShortcut, Modifiers, RichText};
use wavy_core::project::{Scene, Wtf8};
use wavy_script::ui::Tree;
use wavy_script::{Host, Script, Start, V};

use crate::app::{State, Tab};
use crate::theme;

/// A menu item a script put in (wavy.app.addCommand).
pub struct Command {
    pub id: i32,
    pub path: Vec<String>,
    pub shortcut: Option<KeyboardShortcut>,
}

/// One script alive.
pub struct Running {
    pub key: u32,
    pub script: Script,
    pub commands: Vec<Command>,
    /// Its failure shown already.
    told: bool,
}

/// A docked panel a script fills: its tab, its script, its Panel.
pub struct PanelTab {
    pub tab: u32,
    pub script: u32,
    pub control: i32,
    pub title: String,
    /// The panel's file, for one opened from the ScriptUI Panels menu.
    pub file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Scripts {
    pub running: Vec<Running>,
    pub panels: Vec<PanelTab>,
    /// Docked panels waiting to be put in the dock.
    pub to_dock: Vec<u32>,
    next: u32,
    last_tick: Option<Instant>,
    /// Pictures shown in script windows, by script, control and what they show.
    pictures: HashMap<(u32, i32, String), egui::TextureHandle>,
    /// The Script Console's transcript, newest last: what scripts logged (0),
    /// what was typed (1), what it gave back (2), where it failed (3), notes (4).
    pub log: Vec<(u8, String)>,
    /// The console's own script, its input, its earlier runs.
    console: Option<u32>,
    console_seen: usize,
    pub console_input: String,
    console_history: Vec<String>,
    history_at: usize,
    console_to_dock: bool,
    waiting_completion: bool,
    started: bool,
    /// The file of a panel being opened, until its script docks it.
    pending_file: Option<(u32, PathBuf)>,
    /// The extensions found (extensions.h), and whether their effects were
    /// handed to the packs.
    pub extensions: Vec<wavy_script::extensions::Extension>,
    effects_added: bool,
    /// The Manage Extensions window, and a new extension's name being typed.
    pub managing: bool,
    new_name: String,
}

/// The folders scripts are kept in, with the kinds of files run as scripts.
fn scripts_in(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| matches!(x.to_string_lossy().to_lowercase().as_str(), "jsx" | "jsxbin" | "js" | "wfs")))
                .collect()
        })
        .unwrap_or_default();
    found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    found
}

fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl Scripts {
    fn start(&mut self, name: &str, start: Start) -> u32 {
        self.next += 1;
        let key = self.next;
        self.running.push(Running { key, script: Script::start(name, start), commands: Vec::new(), told: false });
        key
    }

    /// The scripts in Scripts/Startup not run (screenshots, self-tests).
    pub fn skip_startup(&mut self) {
        self.started = true;
    }

    /// An event of the editor's told to every script listening ("save",
    /// "open" with the project's path, "new").
    pub fn notify(&mut self, event: &str, data: V) {
        for r in self.running.iter_mut() {
            r.script.notify(event, data.clone());
        }
    }

    /// Window > Script Console: its engine started once for the session, its panel docked.
    pub fn open_console(&mut self) {
        if self.console.is_none_or(|k| !self.running.iter().any(|r| r.key == k)) {
            let key = self.start("Script Console", Start::Console);
            self.console = Some(key);
            self.console_seen = 0;
            self.log.push((4, format!("Wavy-Flo {} script console. The whole wavy API is here (SCRIPTING.md); each run is one Undo step.", env!("CARGO_PKG_VERSION"))));
        }
        self.console_to_dock = true;
    }

    fn console_script(&mut self) -> Option<&mut Running> {
        let key = self.console?;
        self.running.iter_mut().find(|r| r.key == key)
    }

    /// runScriptFile.
    pub fn run_file(&mut self, path: &Path) {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        self.start(&name, Start::File(path.to_string_lossy().into_owned()));
    }

    /// loadExtensions: the extensions found again; their effect folders
    /// handed to the packs the first time (before the packs are loaded).
    pub fn load_extensions(&mut self) {
        self.extensions = wavy_script::extensions::find_extensions(&[]);
        if !self.effects_added {
            self.effects_added = true;
            let folders: Vec<PathBuf> = self.extensions.iter().filter(|e| e.usable()).flat_map(|e| e.effect_folders.iter().map(PathBuf::from)).collect();
            wavy_render::packs::add_effect_folders(&folders);
        }
    }

    /// openExtensionPanel: an extension's panel, docked under its title.
    pub fn open_extension_panel(&mut self, part: &wavy_script::extensions::Part) {
        let path = PathBuf::from(&part.script);
        if self.panels.iter().any(|p| p.file.as_deref() == Some(path.as_path())) {
            return;
        }
        let key = self.start(&part.title, Start::Panel { file: part.script.clone(), title: part.title.clone() });
        self.pending_file = Some((key, path));
    }

    /// openScriptPanel: a panel script docked (shown again if it is open).
    pub fn open_panel(&mut self, path: &Path) -> Option<u32> {
        if let Some(p) = self.panels.iter().find(|p| p.file.as_deref() == Some(path)) {
            return Some(p.tab);
        }
        let title = stem(path);
        let key = self.start(&title, Start::Panel { file: path.to_string_lossy().into_owned(), title: title.clone() });
        // Its tab comes when the script asks for its panel (uiDock); the
        // file is noted on it then.
        self.pending_file = Some((key, path.to_path_buf()));
        None
    }
}

/// The editor as a script reaches it.
struct AppHost<'a> {
    s: &'a mut State,
    key: u32,
    commands: &'a mut Vec<Command>,
    panels: &'a mut Vec<PanelTab>,
    to_dock: &'a mut Vec<u32>,
    log: &'a mut Vec<(u8, String)>,
    pending: Option<PathBuf>,
    next_tab: u32,
}

fn shortcut_of(text: &str) -> Option<KeyboardShortcut> {
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "meta" => modifiers = modifiers | Modifiers::COMMAND,
            "alt" | "option" => modifiers = modifiers | Modifiers::ALT,
            "shift" => modifiers = modifiers | Modifiers::SHIFT,
            other => key = egui::Key::from_name(&other.to_uppercase()).or_else(|| egui::Key::from_name(part)),
        }
    }
    key.map(|k| KeyboardShortcut::new(modifiers, k))
}

impl Host for AppHost<'_> {
    fn scene(&mut self) -> &mut Scene {
        &mut self.s.scene
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
    fn main_name(&mut self) -> Option<String> {
        Some(crate::mainsettings::main_name(&self.s.scene))
    }
    fn active_composition(&mut self) -> Option<String> {
        Some(self.s.group.to_string())
    }
    fn open_composition(&mut self, id: &str) {
        if id.is_empty() || self.s.scene.layers.iter().any(|l| l.id == id && l.kind == "group") {
            self.s.group = Wtf8::from(id);
            self.s.picked.clear();
            self.s.chosen = None;
            self.s.changes += 1;
        }
    }
    fn selected_layers(&mut self) -> Option<Vec<String>> {
        let mut picked: Vec<usize> = self.s.picked.iter().copied().chain(self.s.chosen).collect();
        picked.sort_unstable();
        picked.dedup();
        Some(picked.into_iter().filter_map(|i| self.s.scene.layers.get(i)).map(|l| l.id.to_string()).collect())
    }
    fn select_layers(&mut self, ids: &[String]) {
        let picked: Vec<usize> = ids.iter().filter_map(|id| self.s.scene.layers.iter().position(|l| l.id == id.as_str())).collect();
        self.s.picked = picked.iter().copied().collect();
        self.s.chosen = picked.first().copied();
        self.s.scene.selected = self.s.chosen.map_or(-1, |c| c as i32);
    }
    fn checkpoint(&mut self) {
        self.s.history.checkpoint(&self.s.scene);
    }
    fn refresh(&mut self) {
        self.s.mark();
        self.s.settle_picks();
    }
    fn effect_names(&mut self) -> Vec<String> {
        crate::effects::effect_names()
    }
    fn effect_info(&mut self) -> Vec<V> {
        crate::effects::effect_info()
    }
    fn applies_effects(&mut self) -> bool {
        true
    }
    fn apply_effect(&mut self, layer: &str, effect: &str) -> Option<bool> {
        let li = self.s.scene.layers.iter().position(|l| l.id == layer)?;
        let Some(key) = crate::effects::effect_key(effect) else { return Some(false) };
        // As the Effects panel refuses them.
        let l = &self.s.scene.layers[li];
        if l.is_structure() || (key == "Text-Animation" && l.kind != "text") {
            return Some(false);
        }
        crate::effects::apply_to(Arc::make_mut(&mut self.s.scene.layers[li]), &key);
        Some(true)
    }
    fn effect_key(&mut self, effect: &str) -> Option<String> {
        crate::effects::effect_key(effect)
    }
    fn project_file(&mut self) -> Option<String> {
        Some(self.s.path.as_ref().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default())
    }
    fn save_project(&mut self, path: &str) -> bool {
        if path.is_empty() {
            match self.s.path.clone() {
                Some(p) => self.s.save_to(p),
                None => return false,
            }
        } else {
            self.s.save_to(PathBuf::from(path));
        }
        !self.s.dirty
    }
    fn import_files(&mut self, paths: &[String]) {
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        crate::import::import_paths(self.s, &paths);
    }
    fn undo(&mut self) {
        self.s.undo();
    }
    fn redo(&mut self) {
        self.s.redo();
    }
    fn log(&mut self, text: &str) {
        self.s.status = text.to_string();
        self.log.push((0, text.to_string()));
        if self.log.len() > 5000 {
            self.log.drain(..1000);
        }
    }
    fn playing(&mut self) -> Option<bool> {
        Some(self.s.playing.is_some())
    }
    fn set_playing(&mut self, on: bool) {
        if on != self.s.playing.is_some() {
            self.s.toggle_play();
        }
    }
    fn revision(&mut self) -> Option<u64> {
        Some(self.s.changes)
    }
    fn status(&mut self, text: &str, _ms: i32) {
        self.s.status = text.to_string();
    }
    fn has_menus(&mut self) -> bool {
        true
    }
    fn commands(&mut self) -> Vec<String> {
        crate::menus::menu_paths()
    }
    fn command_state(&mut self, path: &str) -> Option<bool> {
        crate::menus::menu_command(self.s, path, false)
    }
    fn run_command(&mut self, path: &str) {
        // Part of the script's own step: the item's own checkpoint is not taken.
        let held = self.s.history.hold();
        crate::menus::menu_command(self.s, path, true);
        self.s.history.release(held);
    }
    fn add_command(&mut self, id: i32, path: &[String], shortcut: &str) -> Option<Result<(), String>> {
        let keys = if shortcut.trim().is_empty() {
            None
        } else {
            match shortcut_of(shortcut) {
                Some(k) => Some(k),
                None => return Some(Err(format!("\"{shortcut}\" is not a shortcut Wavy-Flo can read"))),
            }
        };
        self.commands.push(Command { id, path: path.to_vec(), shortcut: keys });
        Some(Ok(()))
    }
    fn remove_command(&mut self, id: i32) {
        self.commands.retain(|c| c.id != id);
    }
    fn text_presets(&mut self) -> Vec<V> {
        // The built-in ones, then the person's own.
        let mut presets = wavy_script::built_in_text_presets();
        presets.extend(crate::textanim::own_presets().iter().map(V::from_object));
        presets
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn render_queue_items(&mut self) -> Vec<V> {
        crate::queue::script_items(self.s)
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn render_queue_add(&mut self, item: &wavy_core::project::Object) -> bool {
        crate::queue::script_add(self.s, item)
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn render_queue_remove(&mut self, id: &str) -> bool {
        crate::queue::script_remove(self.s, id)
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn render_queue_run(&mut self, start: bool) {
        if start {
            crate::queue::render_all(self.s);
        } else {
            crate::queue::stop_all(self.s);
        }
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn render_queue_busy(&mut self) -> bool {
        self.s.queue.rendering()
    }
    fn dock_panel(&mut self, id: i32, title: &str) -> bool {
        let tab = self.next_tab;
        self.next_tab += 1;
        self.panels.push(PanelTab { tab, script: self.key, control: id, title: title.to_string(), file: self.pending.take() });
        self.to_dock.push(tab);
        true
    }
}

/// Every frame: the scripts' calls answered, their timers and events sent,
/// those that ended let go, their failures told.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    let mut scripts = std::mem::take(&mut s.scripts);
    #[cfg(windows)]
    wavy_script::dialogs::adopt_active_window();
    if !scripts.started {
        scripts.started = true;
        // Scripts in each Scripts folder's Startup, and the extensions' own,
        // as Wavy-Flo starts.
        for folder in wavy_script::paths::script_folders() {
            for path in scripts_in(&Path::new(&folder).join("Startup")) {
                scripts.run_file(&path);
            }
        }
        let startup: Vec<String> = scripts.extensions.iter().filter(|e| e.usable()).flat_map(|e| e.startup.clone()).collect();
        for script in startup {
            scripts.run_file(Path::new(&script));
        }
    }
    let tick = scripts.last_tick.is_none_or(|t| t.elapsed() >= Duration::from_millis(50));
    if tick {
        scripts.last_tick = Some(Instant::now());
    }
    let mut next_tab = scripts.panels.iter().map(|p| p.tab + 1).max().unwrap_or(1);
    let mut any_busy = false;
    let mut next_due: Option<Instant> = None;
    for r in scripts.running.iter_mut() {
        let pending = scripts.pending_file.take_if(|(k, _)| *k == r.key).map(|(_, p)| p);
        let mut host = AppHost {
            s,
            key: r.key,
            commands: &mut r.commands,
            panels: &mut scripts.panels,
            to_dock: &mut scripts.to_dock,
            log: &mut scripts.log,
            pending,
            next_tab,
        };
        if tick {
            r.script.tick(&mut host);
        }
        let budget = if r.script.busy() { Duration::from_millis(30) } else { Duration::ZERO };
        r.script.service(&mut host, budget);
        next_tab = host.next_tab;
        if let Some(back) = host.pending.take() {
            scripts.pending_file = Some((r.key, back));
        }
        any_busy |= r.script.busy();
        if let Some(due) = r.script.bridge.next_due() {
            next_due = Some(next_due.map_or(due, |d: Instant| d.min(due)));
        }
        if !r.told {
            if let Some(Err(why)) = &r.script.finished {
                r.told = true;
                let text = format!("{} stopped.\n\n{why}", r.script.name);
                s.status = text.replace("\n\n", ": ");
                rfd::MessageDialog::new().set_title("Script").set_description(text).set_level(rfd::MessageLevel::Warning).show();
            }
        }
    }
    // Those done with: run and gone, nothing of them left about.
    let mut i = 0;
    while i < scripts.running.len() {
        let r = &mut scripts.running[i];
        let done = r.script.finished.is_some() && !r.script.alive() && Some(r.key) != scripts.console;
        if done || r.script.gone {
            let mut r = scripts.running.remove(i);
            let mut host = AppHost {
                s,
                key: r.key,
                commands: &mut r.commands,
                panels: &mut scripts.panels,
                to_dock: &mut scripts.to_dock,
                log: &mut scripts.log,
                pending: None,
                next_tab,
            };
            r.script.end(&mut host);
            let key = r.key;
            scripts.panels.retain(|p| p.script != key);
        } else {
            i += 1;
        }
    }
    // What the console's runs gave back.
    if let Some(key) = scripts.console {
        if let Some(r) = scripts.running.iter_mut().find(|r| r.key == key) {
            for (ok, text) in r.script.bridge.console.iter().skip(scripts.console_seen) {
                if !text.is_empty() {
                    scripts.log.push((if *ok { 2 } else { 3 }, text.clone()));
                }
            }
            scripts.console_seen = r.script.bridge.console.len();
            if scripts.waiting_completion {
                if let Some(names) = r.script.bridge.completions.take() {
                    scripts.waiting_completion = false;
                    let text = scripts.console_input.clone();
                    let begun = text.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).next().unwrap_or("").to_string();
                    let shared = names.iter().skip(1).fold(names.first().cloned().unwrap_or_default(), |acc, n| {
                        acc.chars().zip(n.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect()
                    });
                    if shared.len() > begun.len() {
                        scripts.console_input.push_str(&shared[begun.len()..]);
                    }
                    if names.len() > 1 {
                        scripts.log.push((4, names.iter().take(40).cloned().collect::<Vec<_>>().join("  ")));
                    }
                }
            }
        }
    }
    // Shortcuts of the extensions' commands, and of the scripts' own menu
    // items: none behind a modal dialog.
    let behind = crate::modal::open(ctx);
    let mut run = Vec::new();
    for e in scripts.extensions.iter().filter(|e| !behind && e.usable()) {
        for c in &e.commands {
            if let Some(k) = shortcut_of(&c.shortcut) {
                if ctx.input_mut(|input| crate::keymap::pressed(input, k.modifiers, k.logical_key)) {
                    run.push(PathBuf::from(&c.script));
                }
            }
        }
    }
    for script in run {
        scripts.run_file(&script);
    }
    for r in scripts.running.iter_mut().filter(|_| !behind) {
        for c in &r.commands {
            if let Some(k) = c.shortcut {
                if ctx.input_mut(|input| crate::keymap::pressed(input, k.modifiers, k.logical_key)) {
                    r.script.command(c.id);
                }
            }
        }
    }
    if any_busy {
        ctx.request_repaint();
    } else if let Some(due) = next_due {
        ctx.request_repaint_after(due.saturating_duration_since(Instant::now()).max(Duration::from_millis(5)));
    } else if !scripts.running.is_empty() {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    s.scripts = scripts;
}

/// File > Scripts: Run Script File..., the scripts in the Scripts folders,
/// and the person's own folder opened.
pub fn scripts_menu(ui: &mut egui::Ui, s: &mut State) {
    if ui.button("Run Script File\u{2026}").clicked() {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Run Script File")
            .add_filter("Scripts", &["jsx", "jsxbin", "js", "jsxinc", "wfs"])
            .add_filter("All files", &["*"])
            .pick_file()
        {
            s.scripts.run_file(&path);
        }
    }
    let mut any = false;
    for folder in wavy_script::paths::script_folders() {
        for path in scripts_in(Path::new(&folder)) {
            if !any {
                ui.separator();
                any = true;
            }
            if ui.button(stem(&path)).clicked() {
                s.scripts.run_file(&path);
            }
        }
    }
    ui.separator();
    if ui.button("Open Scripts Folder").clicked() {
        let own = wavy_script::paths::script_folders().pop().unwrap_or_default();
        let _ = std::fs::create_dir_all(Path::new(&own).join("ScriptUI Panels"));
        let _ = std::fs::create_dir_all(Path::new(&own).join("Startup"));
        wavy_script::bridge::open_with_shell(&own);
    }
}

/// Window > ScriptUI Panels: the panel scripts there are.
pub fn panels_menu(ui: &mut egui::Ui, s: &mut State) {
    let mut any = false;
    for folder in wavy_script::paths::script_folders() {
        for path in scripts_in(&Path::new(&folder).join("ScriptUI Panels")) {
            any = true;
            if ui.button(stem(&path)).clicked() {
                s.scripts.open_panel(&path);
            }
        }
    }
    if !any {
        ui.add_enabled(false, egui::Button::new("(none yet: put panel scripts in Scripts/ScriptUI Panels)"));
    }
}

/// The scripts' own menu items (wavy.app.addCommand), under their menus.
pub fn commands_menu(ui: &mut egui::Ui, s: &mut State) {
    let mut clicked = None;
    for r in &s.scripts.running {
        for c in &r.commands {
            let label = c.path[1..].join(" \u{203A} ");
            let shown = match c.shortcut {
                Some(k) => format!("{label}\t{}", ui.ctx().format_shortcut(&k)),
                None => label,
            };
            let place = if c.path[0] == "Scripts" { String::new() } else { format!("{} \u{203A} ", c.path[0]) };
            if ui.button(format!("{place}{shown}")).clicked() {
                clicked = Some((r.key, c.id));
            }
        }
    }
    if let Some((key, id)) = clicked {
        if let Some(r) = s.scripts.running.iter_mut().find(|r| r.key == key) {
            r.script.command(id);
        }
    }
}

pub fn has_commands(s: &State) -> bool {
    s.scripts.running.iter().any(|r| !r.commands.is_empty())
}

/// The Script Console's panel: the transcript above, what is typed below.
pub fn console(ui: &mut egui::Ui, s: &mut State) {
    let sc = &mut s.scripts;
    let colour = |kind: u8| match kind {
        1 => egui::Color32::from_rgb(0x7A, 0x80, 0x94),
        2 => egui::Color32::from_rgb(0x5F, 0xD3, 0xC4),
        3 => egui::Color32::from_rgb(0xFF, 0x6B, 0x6B),
        4 => egui::Color32::from_rgb(0x7A, 0x80, 0x94),
        _ => egui::Color32::from_rgb(0xD8, 0xDC, 0xE6),
    };
    let input_height = 78.0;
    egui::ScrollArea::vertical().max_height((ui.available_height() - input_height - 34.0).max(60.0)).stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
        for (kind, text) in &sc.log {
            ui.label(RichText::new(text).monospace().color(colour(*kind)));
        }
    });
    let id = egui::Id::unique("script console input");
    let focused = ui.memory(|m| m.has_focus(id));
    let mut run = false;
    let single_line = !sc.console_input.contains('\n');
    if focused {
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                run = true;
            }
            if single_line && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) && sc.history_at > 0 {
                sc.history_at -= 1;
                sc.console_input = sc.console_history[sc.history_at].clone();
            }
            if single_line && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                if sc.history_at + 1 < sc.console_history.len() {
                    sc.history_at += 1;
                    sc.console_input = sc.console_history[sc.history_at].clone();
                } else {
                    sc.history_at = sc.console_history.len();
                    sc.console_input.clear();
                }
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                sc.waiting_completion = true;
            }
        });
    }
    ui.add_sized(
        [ui.available_width(), input_height],
        egui::TextEdit::multiline(&mut sc.console_input).id(id).font(egui::TextStyle::Monospace).hint_text("wavy.project.selection.length").lock_focus(true),
    );
    ui.horizontal(|ui| {
        ui.label(RichText::new("Enter runs \u{B7} Shift+Enter new line \u{B7} \u{2191}\u{2193} earlier runs \u{B7} Tab finishes a name").color(theme::QUIET()).size(10.0));
        if ui.button("Run").clicked() {
            run = true;
        }
        if ui.button("Clear").clicked() {
            sc.log.clear();
        }
    });
    let complete = sc.waiting_completion && sc.running.iter().any(|r| Some(r.key) == sc.console && !r.script.busy());
    if complete {
        let text = sc.console_input.clone();
        if let Some(r) = sc.console_script() {
            r.script.complete(&text);
        }
    }
    if run {
        let code = sc.console_input.trim().to_string();
        if !code.is_empty() {
            sc.log.push((1, format!("> {}", code.replace('\n', "\n  "))));
            if sc.console_history.last() != Some(&code) {
                sc.console_history.push(code.clone());
            }
            sc.history_at = sc.console_history.len();
            sc.console_input.clear();
            if let Some(r) = sc.console_script() {
                r.script.console(&code);
            }
        }
    }
}

/// New docked panels put in the dock, floating as the Qt program floats them.
pub fn dock_new_panels(s: &mut State, dock: &mut egui_dock::DockState<Tab>) {
    if std::mem::take(&mut s.scripts.console_to_dock) && dock.find_tab(&Tab::Console).is_none() {
        dock.add_window(vec![Tab::Console]);
    }
    for tab in std::mem::take(&mut s.scripts.to_dock) {
        dock.add_window(vec![Tab::Script(tab)]);
    }
}

pub fn panel_title(s: &State, tab: u32) -> String {
    s.scripts.panels.iter().find(|p| p.tab == tab).map_or_else(|| "Script".into(), |p| p.title.clone())
}

/// A docked panel closed: its script goes with it.
pub fn close_panel(s: &mut State, tab: u32) {
    let Some(p) = s.scripts.panels.iter().position(|p| p.tab == tab) else { return };
    let panel = s.scripts.panels.remove(p);
    if let Some(r) = s.scripts.running.iter_mut().find(|r| r.key == panel.script) {
        r.script.bridge.ui.remove(panel.control);
    }
}

/// A docked panel's content.
pub fn panel(ui: &mut egui::Ui, s: &mut State, tab: u32) {
    let Some(p) = s.scripts.panels.iter().find(|p| p.tab == tab) else {
        ui.label(RichText::new("This panel's script has ended.").color(theme::QUIET()));
        return;
    };
    let (key, control) = (p.script, p.control);
    let Some(r) = s.scripts.running.iter_mut().find(|r| r.key == key) else { return };
    let mut events = Vec::new();
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let mut draw = Draw { tree: &mut r.script.bridge.ui, images: &r.script.bridge.images, pictures: &mut s.scripts.pictures, key, events: &mut events };
        draw.children(ui, control);
    });
    for (id, event, argument) in events {
        r.script.dispatch(id, event, argument);
    }
}

/// Every script window shown (palettes, windows, dialogs), drawn over the editor.
pub fn windows(ctx: &egui::Context, s: &mut State) {
    let pictures = &mut s.scripts.pictures;
    for r in s.scripts.running.iter_mut() {
        let tops: Vec<i32> = r.script.bridge.ui.controls.iter().filter(|(_, c)| c.alive && c.parent == 0 && c.is_window() && c.shown).map(|(&k, _)| k).collect();
        let mut events = Vec::new();
        let mut closing = Vec::new();
        for id in tops {
            let Some(c) = r.script.bridge.ui.get(id).cloned() else { continue };
            let mut open = true;
            let mut window = egui::Window::new(if c.text.is_empty() { r.script.name.clone() } else { c.text.clone() })
                .id(egui::Id::unique(("script window", r.key, id)))
                .open(&mut open)
                .collapsible(false)
                .resizable(true);
            if c.kind == "dialog" {
                window = window.order(egui::Order::Foreground);
            } else if c.location != [0, 0] {
                window = window.default_pos([c.location[0] as f32, c.location[1] as f32]);
            }
            if c.size[0] > 0 && c.size[1] > 0 {
                window = window.default_size([c.size[0] as f32, c.size[1] as f32]);
            }
            let key = r.key;
            let body = |ui: &mut egui::Ui| {
                let mut draw = Draw { tree: &mut r.script.bridge.ui, images: &r.script.bridge.images, pictures, key, events: &mut events };
                draw.children(ui, id);
            };
            // A "dialog" is exec()'d, as ScriptUI's is; a palette or window stays.
            if c.kind == "dialog" {
                window.show_modal(ctx, body);
            } else if c.location == [0, 0] {
                window.show_centered(ctx, body);
            } else {
                window.show(ctx, body);
            }
            if !open {
                closing.push(id);
            }
        }
        for (id, event, argument) in events {
            r.script.dispatch(id, event, argument);
        }
        for id in closing {
            r.script.close_request(id);
        }
    }
}

/// A script's controls drawn, what the person did with them gathered.
struct Draw<'a> {
    tree: &'a mut Tree,
    images: &'a std::collections::BTreeMap<i32, wavy_script::bridge::Image>,
    pictures: &'a mut HashMap<(u32, i32, String), egui::TextureHandle>,
    key: u32,
    events: &'a mut Vec<(i32, &'static str, V)>,
}

impl Draw<'_> {
    fn children(&mut self, ui: &mut egui::Ui, parent: i32) {
        let Some(p) = self.tree.get(parent).cloned() else { return };
        let kids = self.tree.children(parent);
        let spacing = p.spacing.max(0) as f32;
        let fill = p.align_h == "fill";
        let body = |ui: &mut egui::Ui, me: &mut Self| {
            ui.spacing_mut().item_spacing = egui::vec2(spacing.min(12.0), spacing.min(12.0) * 0.6);
            for k in kids {
                me.control(ui, k, fill);
            }
        };
        if p.orientation == "row" {
            ui.horizontal_wrapped(|ui| body(ui, self));
        } else {
            ui.vertical(|ui| body(ui, self));
        }
    }

    fn texture(&mut self, ctx: &egui::Context, control: i32, what: String, read: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>) -> Option<egui::TextureHandle> {
        let index = (self.key, control, what);
        if let Some(t) = self.pictures.get(&index) {
            return Some(t.clone());
        }
        let (w, h, rgba) = read()?;
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let t = ctx.load_texture(format!("script picture {:?}", index), image, egui::TextureOptions::LINEAR);
        self.pictures.insert(index, t.clone());
        Some(t)
    }

    fn control(&mut self, ui: &mut egui::Ui, id: i32, fill: bool) {
        let Some(c) = self.tree.get(id).cloned() else { return };
        if c.hidden {
            return;
        }
        let mut changed_text = None;
        let response = ui.add_enabled_ui(c.enabled, |ui| -> Option<egui::Response> {
            match c.kind.as_str() {
                "panel" => {
                    let r = egui::Frame::group(ui.style()).show(ui, |ui| {
                        if !c.text.is_empty() {
                            ui.label(RichText::new(&c.text).strong());
                        }
                        self.children(ui, id);
                    });
                    Some(r.response)
                }
                "group" | "tab" => Some(ui.scope(|ui| self.children(ui, id)).response),
                "tabbedpanel" => {
                    let pages = self.tree.children(id);
                    let mut current = c.selection.first().copied().unwrap_or(0).max(0) as usize;
                    ui.horizontal(|ui| {
                        for (n, page) in pages.iter().enumerate() {
                            let title = self.tree.get(*page).map(|p| p.text.clone()).unwrap_or_default();
                            if ui.selectable_label(n == current, title).clicked() && n != current {
                                current = n;
                                if let Some(k) = self.tree.controls.get_mut(&id) {
                                    k.selection = vec![n as i32];
                                }
                                self.events.push((id, "change", V::Undef));
                            }
                        }
                    });
                    ui.separator();
                    if let Some(&page) = pages.get(current) {
                        self.children(ui, page);
                    }
                    None
                }
                "button" | "iconbutton" => {
                    let r = if fill { ui.add_sized([ui.available_width(), 22.0], egui::Button::new(&c.text)) } else { ui.button(&c.text) };
                    if r.clicked() {
                        self.events.push((id, "click", V::Undef));
                    }
                    Some(r)
                }
                "statictext" => Some(if c.multiline { ui.add(egui::Label::new(&c.text).wrap()) } else { ui.label(&c.text) }),
                "edittext" => {
                    let mut text = c.text.clone();
                    let width = if c.characters > 0 { c.characters as f32 * 7.5 + 12.0 } else if fill { ui.available_width() } else { 160.0 };
                    let edit = if c.multiline { egui::TextEdit::multiline(&mut text) } else { egui::TextEdit::singleline(&mut text) };
                    let edit = edit.desired_width(width).interactive(!c.readonly).password(c.password);
                    let r = ui.add(edit);
                    if c.multiline {
                        crate::touch::several_lines(&r);
                    }
                    if r.changed() {
                        changed_text = Some(text);
                        self.events.push((id, "changing", V::Undef));
                    }
                    if r.lost_focus() {
                        self.events.push((id, "change", V::Undef));
                    }
                    Some(r)
                }
                "checkbox" => {
                    let mut on = c.checked;
                    let r = ui.checkbox(&mut on, &c.text);
                    if r.clicked() {
                        if let Some(k) = self.tree.controls.get_mut(&id) {
                            k.checked = on;
                        }
                        self.events.push((id, "click", V::Undef));
                    }
                    Some(r)
                }
                "radiobutton" => {
                    let r = ui.radio(c.checked, &c.text);
                    if r.clicked() {
                        for e in self.tree.click(id) {
                            self.events.push((e.0, e.1, V::Undef));
                        }
                    }
                    Some(r)
                }
                "slider" | "scrollbar" => {
                    let mut value = c.value_of_position();
                    let (lo, hi) = (c.minimum.min(c.maximum), c.minimum.max(c.maximum));
                    let r = ui.add(egui::Slider::new(&mut value, lo..=hi).show_value(false));
                    if r.changed() {
                        if let Some(k) = self.tree.controls.get_mut(&id) {
                            k.position = k.position_of(value);
                        }
                        self.events.push((id, "changing", V::Undef));
                        if !r.dragged() {
                            self.events.push((id, "change", V::Undef));
                        }
                    }
                    if r.drag_stopped() {
                        self.events.push((id, "change", V::Undef));
                    }
                    Some(r)
                }
                "progressbar" => Some(ui.add(egui::ProgressBar::new(c.position as f32 / 1000.0).desired_width(if fill { ui.available_width() } else { 160.0 }))),
                "dropdownlist" => {
                    let current = c.selection.first().copied().unwrap_or(-1);
                    let shown = usize::try_from(current).ok().and_then(|i| c.items.get(i)).cloned().unwrap_or_default();
                    let mut picked = None;
                    let r = egui::ComboBox::from_id_salt(("script dropdown", self.key, id)).selected_text(shown).show_ui(ui, |ui| {
                        for (n, item) in c.items.iter().enumerate() {
                            if item == "-" {
                                ui.separator();
                            } else if ui.selectable_label(n as i32 == current, item).clicked() {
                                picked = Some(n as i32);
                            }
                        }
                    });
                    if let Some(n) = picked {
                        if let Some(k) = self.tree.controls.get_mut(&id) {
                            k.selection = vec![n];
                        }
                        self.events.push((id, "change", V::Undef));
                    }
                    Some(r.response)
                }
                "listbox" => {
                    let multi = ui.input(|i| i.modifiers.command);
                    let r = egui::ScrollArea::vertical().id_salt(("script list", self.key, id)).max_height(140.0).show(ui, |ui| {
                        for (n, item) in c.items.iter().enumerate() {
                            let on = c.selection.contains(&(n as i32));
                            let row = ui.selectable_label(on, item);
                            if row.clicked() {
                                if let Some(k) = self.tree.controls.get_mut(&id) {
                                    if multi {
                                        if on {
                                            k.selection.retain(|&s| s != n as i32);
                                        } else {
                                            k.selection.push(n as i32);
                                            k.selection.sort_unstable();
                                        }
                                    } else {
                                        k.selection = vec![n as i32];
                                    }
                                }
                                self.events.push((id, "change", V::Undef));
                            }
                            if row.double_clicked() {
                                self.events.push((id, "doubleclick", V::Undef));
                            }
                        }
                    });
                    let _ = r;
                    None
                }
                "image" | "wfpicture" => {
                    let ctx = ui.ctx().clone();
                    let texture = if c.picture > 0 {
                        let image = self.images.get(&c.picture).cloned();
                        self.texture(&ctx, id, format!("picture {}", c.picture), move || image.map(|i| (i.width, i.height, i.rgba)))
                    } else if !c.image.is_empty() {
                        let path = c.image.clone();
                        self.texture(&ctx, id, path.clone(), move || wavy_media::images::read_image_file(&path).ok().map(|r| {
                            let mut rgba = r.rgba;
                            if r.premultiplied {
                                wavy_render::pixels::unpremultiply_all(&mut rgba);
                            }
                            (r.width, r.height, rgba)
                        }))
                    } else {
                        None
                    };
                    texture.map(|t| {
                        let size = t.size_vec2();
                        let scale = (600.0 / size.x).min(1.0);
                        ui.image((t.id(), size * scale))
                    })
                }
                "wfcolor" => {
                    let mut rgba = c.color.rgba_f();
                    let resp = crate::theme::colour_button(ui, &mut rgba, "Colour", true);
                    if resp.changed() {
                        if let Some(k) = self.tree.controls.get_mut(&id) {
                            k.color = wavy_script::value::color_from(&V::List(rgba.iter().map(|&f| V::Num(f64::from(f))).collect()));
                        }
                        self.events.push((id, "changing", V::Undef));
                        self.events.push((id, "change", V::Undef));
                    }
                    Some(resp)
                }
                "wfnumber" => {
                    let mut value = c.number;
                    let r = ui.add(egui::DragValue::new(&mut value).range(c.number_min..=c.number_max).speed(c.step.max(0.001)).max_decimals(c.decimals.max(0) as usize));
                    if r.changed() {
                        if let Some(k) = self.tree.controls.get_mut(&id) {
                            k.number = value;
                        }
                        if !r.dragged() {
                            self.events.push((id, "change", V::Undef));
                        }
                    }
                    if r.drag_stopped() {
                        self.events.push((id, "change", V::Undef));
                    }
                    Some(r)
                }
                "wfline" => Some(ui.separator()),
                _ => None,
            }
        });
        if let Some(text) = changed_text {
            if let Some(k) = self.tree.controls.get_mut(&id) {
                k.text = text;
            }
        }
        if let Some(r) = response.inner {
            if !c.help_tip.is_empty() {
                r.on_hover_text(&c.help_tip);
            }
        }
    }
}

/// Window > Extensions (fillExtensionsMenu): each extension's panels and
/// commands -- one with more than one thing in it has a menu of its own --,
/// then Manage, Install and the folder.
pub fn extensions_menu(ui: &mut egui::Ui, s: &mut State) {
    let mut open_panel = None;
    let mut run = None;
    let mut any = false;
    for e in s.scripts.extensions.iter().filter(|e| e.usable() && (!e.panels.is_empty() || !e.commands.is_empty())) {
        any = true;
        let items = |ui: &mut egui::Ui| {
            let mut panel = None;
            let mut command = None;
            for p in &e.panels {
                if ui.button(&p.title).clicked() {
                    panel = Some(p.clone());
                }
            }
            for c in &e.commands {
                let label = if c.shortcut.is_empty() { c.title.clone() } else { format!("{}\t{}", c.title, c.shortcut) };
                if ui.button(label).on_hover_text(&e.name).clicked() {
                    command = Some(PathBuf::from(&c.script));
                }
            }
            (panel, command)
        };
        let (panel, command) = if !e.loose && e.panels.len() + e.commands.len() > 1 {
            ui.menu_button(&e.name, items).inner.unwrap_or((None, None))
        } else {
            items(ui)
        };
        open_panel = open_panel.or(panel);
        run = run.or(command);
    }
    if !any {
        ui.add_enabled(false, egui::Button::new("(none yet: Install Extension\u{2026} puts one in)"));
    }
    ui.separator();
    if ui.button("Manage Extensions\u{2026}").clicked() {
        s.scripts.managing = true;
    }
    if ui.button("Install Extension\u{2026}").clicked() {
        install_from_file(s);
    }
    if ui.button("Open Extensions Folder").clicked() {
        let folder = wavy_script::extensions::user_extensions_folder();
        let _ = std::fs::create_dir_all(&folder);
        wavy_script::bridge::open_with_shell(&folder);
    }
    if let Some(p) = open_panel {
        s.scripts.open_extension_panel(&p);
    }
    if let Some(script) = run {
        s.scripts.run_file(&script);
    }
}

/// installExtensionFile: a package chosen, said what it holds, put in.
fn install_from_file(s: &mut State) {
    let Some(path) = rfd::FileDialog::new().set_title("Install Extension").add_filter("Wavy-Flo extension", &["wfext"]).pick_file() else { return };
    install_extension(s, &path);
}

/// A package (chosen, or dropped on the window): said what it holds, put in.
pub fn install_extension(s: &mut State, path: &std::path::Path) {
    let package = path.to_string_lossy().into_owned();
    let e = match wavy_script::extensions::peek_extension(&package) {
        Ok(e) => e,
        Err(why) => {
            rfd::MessageDialog::new().set_title("Install Extension").set_description(format!("{} cannot be put in: {why}.", path.display())).set_level(rfd::MessageLevel::Warning).show();
            return;
        }
    };
    let holds = format!(
        "{} panel(s), {} command(s), {} start-up script(s), {} effect folder(s)",
        e.panels.len(),
        e.commands.len(),
        e.startup.len(),
        e.effect_folders.len()
    );
    let ask = format!("{} {}{}\n\n{}\n{holds}\n\nIts scripts run with everything a script can do. Put it in?", e.name, e.version, if e.author.is_empty() { String::new() } else { format!(" by {}", e.author) }, e.description);
    if rfd::MessageDialog::new().set_title("Install Extension").set_description(ask).set_buttons(rfd::MessageButtons::YesNo).show() != rfd::MessageDialogResult::Yes {
        return;
    }
    let there = s.scripts.extensions.iter().any(|x| x.id == e.id && !x.built_in);
    let replace = there
        && rfd::MessageDialog::new()
            .set_title("Install Extension")
            .set_description(format!("\"{}\" is put in already. Replace it?", e.id))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
    if there && !replace {
        return;
    }
    match wavy_script::extensions::install_extension(&package, replace, "") {
        Ok(id) => {
            s.scripts.load_extensions();
            s.status = format!("Extension {id} put in. Its start-up scripts and effects take part from the next start.");
        }
        Err(why) => {
            rfd::MessageDialog::new().set_title("Install Extension").set_description(format!("It was not put in: {why}.")).set_level(rfd::MessageLevel::Warning).show();
        }
    }
}

/// Manage Extensions: each one turned on or off, packed, taken out; a new
/// one made from the starter.
pub fn manager(ctx: &egui::Context, s: &mut State) {
    if !s.scripts.managing {
        return;
    }
    let mut open = true;
    let mut reload = false;
    let mut status = None;
    egui::Window::new("Manage Extensions").open(&mut open).default_size([520.0, 420.0]).collapsible(false).show_modal(ctx, |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            if s.scripts.extensions.is_empty() {
                ui.label(RichText::new("No extensions yet.").color(theme::QUIET()));
            }
            for e in s.scripts.extensions.clone() {
                ui.separator();
                ui.horizontal(|ui| {
                    let mut on = e.enabled;
                    if ui.checkbox(&mut on, RichText::new(&e.name).strong()).changed() {
                        wavy_script::extensions::set_enabled(&e.id, on);
                        reload = true;
                    }
                    ui.label(RichText::new(format!("{} {}", e.version, if e.author.is_empty() { String::new() } else { format!("by {}", e.author) })).color(theme::QUIET()));
                });
                if !e.description.is_empty() {
                    ui.label(&e.description);
                }
                if !e.problem.is_empty() {
                    ui.label(RichText::new(format!("Not used: {}", e.problem)).color(egui::Color32::from_rgb(0xE0, 0x80, 0x60)));
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if e.built_in { "Comes with Wavy-Flo" } else if e.loose { "A panel script" } else { "Put in by you" }).color(theme::QUIET()).size(11.0));
                    if !e.loose && ui.small_button("Pack\u{2026}").clicked() {
                        if let Some(target) = rfd::FileDialog::new().add_filter("Wavy-Flo extension", &["wfext"]).set_file_name(format!("{}.wfext", e.id)).save_file() {
                            status = Some(match wavy_script::extensions::pack_extension(&e.folder, &target.to_string_lossy()) {
                                Ok(()) => format!("{} packed as {}", e.name, target.display()),
                                Err(why) => format!("{} was not packed: {why}", e.name),
                            });
                        }
                    }
                    if !e.built_in && ui.small_button("Remove").clicked() {
                        let sure = rfd::MessageDialog::new()
                            .set_title("Remove Extension")
                            .set_description(format!("Put {} in the Recycle Bin?", e.name))
                            .set_buttons(rfd::MessageButtons::YesNo)
                            .show()
                            == rfd::MessageDialogResult::Yes;
                        if sure {
                            status = Some(match wavy_script::extensions::remove_extension(&e) {
                                Ok(()) => format!("{} taken out", e.name),
                                Err(why) => format!("{} was not taken out: {why}", e.name),
                            });
                            reload = true;
                        }
                    }
                });
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Install\u{2026}").clicked() {
                install_from_file(s);
            }
            ui.add(egui::TextEdit::singleline(&mut s.scripts.new_name).hint_text("New extension's name").desired_width(170.0));
            if ui.button("New Extension").clicked() {
                status = Some(match wavy_script::extensions::create_extension_template(&s.scripts.new_name, "") {
                    Ok(folder) => {
                        wavy_script::bridge::open_with_shell(&folder);
                        reload = true;
                        format!("A new extension in {folder}")
                    }
                    Err(why) => format!("The extension was not made: {why}"),
                });
            }
            if ui.button("Open Folder").clicked() {
                let folder = wavy_script::extensions::user_extensions_folder();
                let _ = std::fs::create_dir_all(&folder);
                wavy_script::bridge::open_with_shell(&folder);
            }
        });
    });
    if reload {
        s.scripts.load_extensions();
    }
    if let Some(text) = status {
        s.status = text;
    }
    if !open {
        s.scripts.managing = false;
    }
}
