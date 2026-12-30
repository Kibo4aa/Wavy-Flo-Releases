//! The Render Queue (render_queue.cpp, render_queue_panel.cpp): renders lined
//! up to run one after another on a thread of their own, so the work goes on
//! while they run. The list is kept with the project; what each one renders
//! is the project as it was the moment Render was pressed.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::modal::ShowModal as _;
use eframe::egui::{self, Color32, RichText};
use wavy_core::project::{new_id, Json, Object, Scene, Wtf8};
use wavy_export::RenderSettings;
use wavy_script::paths;
use wavy_script::V;

use crate::app::State;
use crate::theme::{self, hex};

/// How a render stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Queued,
    Rendering,
    Done,
    Failed,
    Stopped,
}

impl Status {
    /// As scripts read it.
    fn name(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Rendering => "rendering",
            Status::Done => "done",
            Status::Failed => "failed",
            Status::Stopped => "stopped",
        }
    }
}

/// A render in the queue.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub enabled: bool,
    /// Empty: the whole Main. Otherwise a group, rendered as a Main of its own.
    pub composition: String,
    pub name: String,
    /// The format, depth, sound and frames.
    pub settings: RenderSettings,
    /// A movie's file, or the folder a PNG sequence is made in.
    pub output: String,
    // While and after it runs; not saved.
    pub state: Status,
    /// Where it went (or is going): set as Render starts.
    pub target: String,
    pub message: String,
    pub done: i32,
    pub total: i32,
}

/// renderQueueItemJson: as the project keeps it.
pub fn item_json(item: &Item) -> Object {
    let s = &item.settings;
    let mut o = Object::new();
    let text = |t: &str| Json::String(Wtf8::from(t));
    o.insert("id", text(&item.id));
    o.insert("enabled", Json::Bool(item.enabled));
    o.insert("composition", text(&item.composition));
    o.insert("name", text(&item.name));
    o.insert("output", text(&item.output));
    o.insert("format", Json::Integer(i64::from(s.format)));
    o.insert("processingDepth", Json::Integer(i64::from(s.processing_depth)));
    o.insert("bitrateMbps", Json::Integer(i64::from(s.bitrate_mbps)));
    o.insert("includeAudio", Json::Bool(s.include_audio));
    o.insert("preserveTransparency", Json::Bool(s.preserve_transparency));
    o.insert("firstFrame", Json::Integer(i64::from(s.first_frame)));
    o.insert("lastFrame", Json::Integer(i64::from(s.last_frame)));
    // Kept so a finished render still reads as finished.
    o.insert("done", Json::Bool(item.state == Status::Done));
    o
}

/// renderQueueItemFromJson.
pub fn item_from_json(o: &Object) -> Item {
    use wavy_core::edit::json_int;
    let text = |key: &str| o.get(key).map(|v| v.to_text().to_string());
    let id = text("id").filter(|i| !i.is_empty()).unwrap_or_else(|| new_id().to_string());
    // 0: the project's depth, whatever it is when the item renders.
    let depth = json_int(o.get("processingDepth"), 0);
    let settings = RenderSettings {
        format: json_int(o.get("format"), 0).clamp(0, wavy_export::RENDER_FORMAT_LAST),
        processing_depth: if matches!(depth, 8 | 16 | 32) { depth } else { 0 },
        bitrate_mbps: json_int(o.get("bitrateMbps"), 50).clamp(1, 2000),
        include_audio: o.bool_or("includeAudio", true),
        preserve_transparency: o.bool_or("preserveTransparency", false),
        ffmpeg_path: String::new(),
        first_frame: json_int(o.get("firstFrame"), 0).max(0),
        last_frame: json_int(o.get("lastFrame"), -1).max(-1),
    };
    let done = o.bool_or("done", false);
    Item {
        id,
        enabled: o.bool_or("enabled", true),
        composition: text("composition").unwrap_or_default(),
        name: text("name").unwrap_or_else(|| "Main".into()),
        settings,
        output: text("output").unwrap_or_default(),
        state: if done { Status::Done } else { Status::Queued },
        target: String::new(),
        message: if done { "Done".into() } else { String::new() },
        done: 0,
        total: 0,
    }
}

pub fn items_json(items: &[Item]) -> Vec<Json> {
    items.iter().map(|i| Json::Object(item_json(i))).collect()
}

pub fn items_from_json(list: &[Json]) -> Vec<Item> {
    list.iter().filter_map(Json::as_object).take(500).map(item_from_json).collect()
}

/// A name made safe for a file (safeName).
fn safe_name(name: &str) -> String {
    let made: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    let made = made.trim();
    if made.is_empty() {
        "Render".into()
    } else {
        made.into()
    }
}

/// defaultRenderOutput: a Main's render in a folder, by the Main's name.
pub fn default_output(folder: &str, name: &str, format: i32) -> String {
    let folder = paths::absolute(folder);
    if format == 1 {
        folder
    } else {
        format!("{}/{}{}", folder.trim_end_matches('/'), safe_name(name), wavy_export::render_format_extension(format))
    }
}

/// The folder an item's output is in (a PNG sequence's output is one).
fn folder_of(item: &Item) -> String {
    if item.settings.format == 1 {
        item.output.clone()
    } else if item.output.is_empty() {
        String::new()
    } else {
        paths::folder_of(&item.output)
    }
}

/// renderQueueTarget: where an item's render lands.
pub fn target(item: &Item) -> String {
    wavy_script::bridge::render_target(&item.output, &item.name, item.settings.format.clamp(0, wavy_export::RENDER_FORMAT_LAST))
}

/// The formats as the list names them.
fn short_format(format: i32) -> &'static str {
    ["MP4", "PNG sequence", "MOV Animation", "MOV PNG", "MOV ProRes 4444", "GIF", "WebM", "WebP", "APNG", "MP4 H.265", "MP4 AV1", "MOV ProRes 422 HQ", "MOV DNxHR HQ"]
        [format.clamp(0, wavy_export::RENDER_FORMAT_LAST) as usize]
}

enum Report {
    Item { id: String, state: Status, done: i32, total: i32, message: String },
    /// The whole run is over.
    Over,
}

struct Job {
    id: String,
    scene: Scene,
    settings: RenderSettings,
    target: String,
}

/// The renders under way, on their thread.
struct Run {
    stop: Arc<AtomicBool>,
    heard: Receiver<Report>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Run {
    /// RenderQueueRunner::start: the jobs rendered one after another.
    fn start(jobs: Vec<Job>) -> Run {
        let (tell, heard) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = std::thread::Builder::new()
            .name("render queue".into())
            .spawn(move || {
                // Behind: the preview plays on while the queue renders.
                let _workers = wavy_render::share::join_workers_behind(1.0);
                let mut renderer = wavy_render::Renderer::new();
                renderer.set_packs(wavy_render::packs::program_packs(None));
                for job in jobs {
                    let say = |state: Status, done: i32, total: i32, message: String| {
                        let _ = tell.send(Report::Item { id: job.id.clone(), state, done, total, message });
                    };
                    if stopping.load(Ordering::Relaxed) {
                        say(Status::Stopped, 0, 0, "Stopped before it began".into());
                        continue;
                    }
                    say(Status::Rendering, 0, 1, "Starting\u{2026}".into());
                    let target = Path::new(&job.target);
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let began = Instant::now();
                    let result = wavy_export::render_to_file(
                        &job.scene,
                        &job.settings,
                        target,
                        &mut renderer,
                        &mut |done, total, label| {
                            say(Status::Rendering, done, total, label.to_string());
                            !stopping.load(Ordering::Relaxed)
                        },
                        true,
                    );
                    let seconds = began.elapsed().as_secs_f64();
                    match result {
                        Ok(()) => {
                            let took = if seconds < 60.0 { format!("{seconds:.1} s") } else { format!("{} min {} s", seconds as u64 / 60, seconds as u64 % 60) };
                            say(Status::Done, 1, 1, format!("Done in {took}"));
                        }
                        Err(e) if e == "Canceled" => say(Status::Stopped, 0, 0, "Stopped".into()),
                        Err(e) => say(Status::Failed, 0, 0, e),
                    }
                }
                let _ = tell.send(Report::Over);
            })
            .ok();
        Run { stop, heard, thread }
    }

    fn wait(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The queue and its window.
#[derive(Default)]
pub struct Queue {
    pub items: Vec<Item>,
    pub shown: bool,
    selected: Option<usize>,
    /// The line under the list: how the run stands.
    overall: String,
    run: Option<Run>,
    /// The Output field being typed in: the item and the text so far.
    typing: Option<(String, String)>,
    /// A run just over, and whether all went well: said by [`ended`].
    ended: Option<bool>,
}

impl Queue {
    pub fn rendering(&self) -> bool {
        self.run.is_some()
    }

    /// The list of another project -- kept as it is while it renders.
    pub fn set_items(&mut self, items: Vec<Item>) {
        if self.rendering() {
            return;
        }
        self.items = items;
        self.selected = if self.items.is_empty() { None } else { Some(0) };
        self.typing = None;
    }

    /// The render under way stopped and waited for (Wavy-Flo closing).
    pub fn stop_and_wait(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.stop.store(true, Ordering::Relaxed);
            run.wait();
        }
        self.run = None;
    }

    fn selected(&self) -> Option<usize> {
        self.selected.filter(|&i| i < self.items.len())
    }
}

/// The list changed: kept with the project, and scripts told.
fn changed(s: &mut State) {
    s.scene.render_queue = items_json(&s.queue.items);
    s.dirty = true;
    s.scripts.notify("renderQueue", V::Undef);
}

/// The Main and every group, by id and name ("" is the Main).
fn compositions(s: &State) -> Vec<(String, String)> {
    let mut found = vec![(String::new(), crate::mainsettings::main_name(&s.scene))];
    for l in &s.scene.layers {
        if l.kind.to_str() == "group" {
            found.push((l.id.to_string(), l.name.to_string()));
        }
    }
    found
}

/// Where renders go by default: beside the project, else in Videos.
fn project_folder(s: &State) -> String {
    match s.path.as_ref().and_then(|p| p.parent()) {
        Some(folder) => paths::clean_path(&folder.to_string_lossy()),
        None => paths::videos(),
    }
}

/// addCurrent: the Main (or group) open in the editor, whole, as the last
/// render added was made.
pub fn add_current(s: &mut State) {
    let id = s.group.to_string();
    let name = compositions(s).into_iter().find(|(c, _)| *c == id).map_or_else(|| "Main".to_string(), |(_, n)| n);
    let mut settings = s.queue.items.last().map(|i| i.settings.clone()).unwrap_or_else(crate::export::last_settings);
    settings.first_frame = 0;
    settings.last_frame = -1;
    // A Main with a Play Range set renders that range, as a work area does.
    if id.is_empty() && s.scene.has_play_range() {
        settings.first_frame = s.scene.play_first();
        settings.last_frame = if s.scene.play_last() >= s.scene.frames - 1 { -1 } else { s.scene.play_last() };
    }
    let folder = match s.queue.items.last() {
        Some(last) => folder_of(last),
        None => project_folder(s),
    };
    let output = default_output(&folder, &name, settings.format);
    s.queue.items.push(Item {
        id: new_id().to_string(),
        enabled: true,
        composition: id,
        name: name.clone(),
        settings,
        output,
        state: Status::Queued,
        target: String::new(),
        message: String::new(),
        done: 0,
        total: 0,
    });
    s.queue.selected = Some(s.queue.items.len() - 1);
    changed(s);
    s.status = format!("Added \u{201C}{name}\u{201D} to the Render Queue");
}

/// renderAll: every render switched on and not done yet, one after another.
pub fn render_all(s: &mut State) {
    if s.queue.rendering() {
        return;
    }
    let project = s.scene.clone();
    let ffmpeg = crate::export::export_ffmpeg();
    let mut jobs = Vec::new();
    for item in &mut s.queue.items {
        if !item.enabled || item.state == Status::Done {
            continue;
        }
        let mut settings = item.settings.clone();
        settings.ffmpeg_path = ffmpeg.clone();
        let goes = target(item);
        let mut scene = wavy_core::edit::composition_scene(&project, &Wtf8::from(item.composition.as_str()));
        crate::layertools::leave_out_reference(&mut scene);
        jobs.push(Job { id: item.id.clone(), scene, settings, target: goes.clone() });
        item.target = goes;
        item.state = Status::Queued;
        item.message = "Waiting".into();
        item.done = 0;
        item.total = 0;
    }
    if jobs.is_empty() {
        s.queue.overall = "Nothing to render: every render here is done or switched off.".into();
        return;
    }
    s.queue.overall = format!("Rendering {} of them\u{2026}", jobs.len());
    s.queue.run = Some(Run::start(jobs));
}

/// stopAll: the render under way stops at its next frame; the rest do not start.
pub fn stop_all(s: &mut State) {
    if let Some(run) = &s.queue.run {
        run.stop.store(true, Ordering::Relaxed);
        s.queue.overall = "Stopping\u{2026}".into();
    }
}

/// Every frame: what the run has said taken in, and the window drawn.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if take_reports(s) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    if let Some(well) = s.queue.ended.take() {
        ended(ctx, well);
    }
    if s.queue.shown {
        window(ctx, s);
    }
}

/// What the run has said taken in; whether it is still going.
fn take_reports(s: &mut State) -> bool {
    let mut over = false;
    if let Some(run) = &s.queue.run {
        while let Ok(report) = run.heard.try_recv() {
            match report {
                Report::Over => over = true,
                Report::Item { id, state, done, total, message } => {
                    if let Some(item) = s.queue.items.iter_mut().find(|i| i.id == id) {
                        if state == Status::Rendering {
                            s.queue.overall = format!("\u{201C}{}\u{201D}: {message}", item.name);
                        }
                        item.state = state;
                        item.done = done;
                        item.total = total;
                        item.message = message;
                    }
                }
            }
        }
    }
    if over {
        if let Some(mut run) = s.queue.run.take() {
            run.wait();
        }
        let count = |state: Status| s.queue.items.iter().filter(|i| i.state == state).count();
        let (made, failed, stopped) = (count(Status::Done), count(Status::Failed), count(Status::Stopped));
        let mut summary = format!("Render Queue finished: {made} done");
        if failed > 0 {
            summary += &format!(", {failed} failed");
        }
        if stopped > 0 {
            summary += &format!(", {stopped} stopped");
        }
        summary.push('.');
        s.queue.overall = summary.clone();
        s.status = summary;
        // (Stopped by hand, the person is there.)
        s.queue.ended = (stopped == 0).then_some(failed == 0);
        // A finished render is kept as finished.
        changed(s);
    }
    s.queue.rendering()
}

/// A render over, said to someone who has gone on with something else: the
/// system's sound, and the program's button in the taskbar flashing until it is
/// looked at (After Effects' own sounds as a render ends).
pub fn ended(ctx: &egui::Context, well: bool) {
    if !sounds() {
        return;
    }
    let kind = if well { egui::UserAttentionType::Informational } else { egui::UserAttentionType::Critical };
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(kind));
    #[cfg(all(windows, not(test)))]
    // SAFETY: a system sound by its number, played by the system.
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND};
        let _ = MessageBeep(if well { MB_ICONASTERISK } else { MB_ICONHAND });
    }
    #[cfg(all(target_os = "macos", not(test)))]
    if !wavy_media::sound::is_unheard() {
        #[link(name = "AppKit", kind = "framework")]
        extern "C" {
            fn NSBeep();
        }
        // SAFETY: no arguments; the alert sound chosen in System Settings.
        unsafe { NSBeep() };
    }
}

/// Whether a render's end is said (the Render Queue's Sound When Done).
fn sounds() -> bool {
    wavy_script::settings::app_bool("render", "sound").unwrap_or(true)
}

/// What the window asks for, done once it is drawn.
enum Act {
    Add,
    Duplicate(usize),
    Remove(usize),
    Move(usize, usize),
    Select(usize),
    Enable(usize, bool),
    Edit(usize, Box<dyn FnOnce(&mut Item)>),
    Render,
    Stop,
    OpenFolder,
}

fn window(ctx: &egui::Context, s: &mut State) {
    let mut open = true;
    let mut acts: Vec<Act> = Vec::new();
    let running = s.queue.rendering();
    let frames = s.scene.frames.max(1);
    let chosen = s.queue.selected();
    egui::Window::new("Render Queue").open(&mut open).default_size([860.0, 600.0]).resizable(true).collapsible(false).show_centered(ctx, |ui| {
        let quiet = hex(0x9090A8);
        ui.label(RichText::new(crate::theme::heading("Render Queue")).size(crate::theme::pick(11.0, 10.0)).strong().color(quiet));
        ui.label(RichText::new("Renders run here one after another while you keep working. Each renders the project as it is when Render is pressed.").size(10.5).color(quiet));
        ui.add_space(4.0);
        let sel_rendering = chosen.is_some_and(|i| s.queue.items[i].state == Status::Rendering);
        ui.horizontal(|ui| {
            if ui.button("Add Main").on_hover_text("Adds the Main open in the editor, whole (Ctrl+M)").clicked() {
                acts.push(Act::Add);
            }
            if ui.add_enabled(chosen.is_some(), egui::Button::new("Duplicate")).on_hover_text("A copy of the selected render, to change and render again").clicked() {
                acts.push(Act::Duplicate(chosen.unwrap_or(0)));
            }
            if ui.add_enabled(chosen.is_some() && !sel_rendering, egui::Button::new("Remove")).on_hover_text("Takes the selected render off the queue").clicked() {
                acts.push(Act::Remove(chosen.unwrap_or(0)));
            }
            let row = chosen.unwrap_or(0);
            if ui.add_enabled(chosen.is_some_and(|i| i > 0), egui::Button::new("Move Up")).on_hover_text("Renders it sooner").clicked() {
                acts.push(Act::Move(row, row.saturating_sub(1)));
            }
            if ui.add_enabled(chosen.is_some_and(|i| i + 1 < s.queue.items.len()), egui::Button::new("Move Down")).on_hover_text("Renders it later").clicked() {
                acts.push(Act::Move(row, row + 1));
            }
        });
        ui.add_space(4.0);
        // The list takes what the part under it leaves (Qt stretches it): that
        // part counted as tall as it has been, so the window never creeps larger.
        let below_id = ui.scope_id().with("below the list");
        let known = ui.data(|d| d.get_temp::<(f32, f32)>(below_id));
        let (tallest, last) = known.unwrap_or((330.0, 330.0));
        let gap = (tallest - last).max(0.0);
        let top = ui.cursor().top();
        // (A pixel kept spare: rounding must not grow the window each frame.)
        let list_height = (ui.available_height() - tallest - 1.0).max(150.0);
        egui::Frame::new().fill(theme::BASE()).inner_margin(4).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("render queue list").max_height(list_height).min_scrolled_height(list_height).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // The columns: the switch, Main, Frames, Format, Output (what
                // is left) and Status.
                let width = ui.available_width();
                let fixed = [28.0, 170.0, 90.0, 130.0, 0.0, 190.0];
                let mut widths = fixed;
                widths[4] = (width - fixed.iter().sum::<f32>()).max(80.0);
                let lefts: Vec<f32> = widths.iter().scan(0.0, |x, w| {
                    let at = *x;
                    *x += w;
                    Some(at)
                }).collect();
                let font = egui::FontId::proportional(13.0);
                let (head, _) = ui.allocate_exact_size(egui::vec2(width, 22.0), egui::Sense::hover());
                for (k, title) in ["", "Main", "Frames", "Format", "Output", "Status"].iter().enumerate() {
                    ui.painter().text(egui::pos2(head.left() + lefts[k] + 6.0, head.center().y), egui::Align2::LEFT_CENTER, *title, egui::FontId::proportional(11.0), theme::QUIET());
                }
                for (row, item) in s.queue.items.iter().enumerate() {
                    let picked = chosen == Some(row);
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click());
                    let painter = ui.painter();
                    if picked {
                        painter.rect_filled(rect, 2.0, hex(0x23466E));
                    } else if response.hovered() {
                        painter.rect_filled(rect, 2.0, hex(0x2A2D36));
                    } else if row % 2 == 1 {
                        painter.rect_filled(rect, 0.0, hex(0x1A1A1C));
                    }
                    let last = if item.settings.last_frame < 0 { frames - 1 } else { item.settings.last_frame };
                    let out = if item.settings.format == 1 { format!("{}/", paths::file_name(item.output.trim_end_matches(['/', '\\']))) } else { paths::file_name(&item.output) };
                    let (status, colour) = match item.state {
                        Status::Queued => (if item.message.is_empty() { "Queued".to_string() } else { item.message.clone() }, hex(0xC8CCD8)),
                        Status::Rendering => (if item.total > 0 { format!("Rendering {}%", 100 * item.done / item.total.max(1)) } else { "Rendering".into() }, theme::HIGHLIGHT()),
                        Status::Done => (if item.message.is_empty() { "Done".into() } else { item.message.clone() }, hex(0x7FD67F)),
                        Status::Failed => (format!("Failed: {}", item.message), hex(0xFF7A7A)),
                        Status::Stopped => (if item.message.is_empty() { "Stopped".into() } else { item.message.clone() }, hex(0xE0B050)),
                    };
                    let cells: [(String, Color32, Option<String>); 5] = [
                        (item.name.clone(), theme::TEXT(), None),
                        (format!("{}\u{2013}{last}", item.settings.first_frame), theme::TEXT(), Some(format!("{} frames", (last - item.settings.first_frame + 1).max(0)))),
                        (short_format(item.settings.format).to_string(), theme::TEXT(), None),
                        (out, theme::TEXT(), Some(item.output.clone())),
                        (status, colour, Some(item.message.clone()).filter(|m| !m.is_empty())),
                    ];
                    let mut tip = None;
                    for (k, (text, colour, about)) in cells.into_iter().enumerate() {
                        let column = egui::Rect::from_min_size(egui::pos2(rect.left() + lefts[k + 1], rect.top()), egui::vec2(widths[k + 1], rect.height()));
                        painter.with_clip_rect(column.shrink2(egui::vec2(4.0, 0.0)).intersect(painter.clip_rect())).text(egui::pos2(column.left() + 6.0, column.center().y), egui::Align2::LEFT_CENTER, text, font.clone(), colour);
                        if response.hover_pos().is_some_and(|p| column.contains(p)) {
                            tip = about;
                        }
                    }
                    let response = match tip {
                        Some(tip) => response.on_hover_text(tip),
                        None => response,
                    };
                    if response.clicked() {
                        acts.push(Act::Select(row));
                    }
                    // The switch, over the row.
                    let mut on = item.enabled;
                    let switch = egui::Rect::from_center_size(egui::pos2(rect.left() + lefts[0] + 14.0, rect.center().y), egui::vec2(20.0, 20.0));
                    if ui.put(switch, egui::Checkbox::without_text(&mut on)).on_hover_text("Rendered when Render is pressed").changed() {
                        acts.push(Act::Enable(row, on));
                    }
                }
            });
        });
        ui.add_space(6.0);
        // The selected render's settings, always there: greyed without one.
        let editable = chosen.filter(|&i| s.queue.items[i].state != Status::Rendering);
        ui.add_enabled_ui(editable.is_some(), |ui| {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Selected render").strong());
                details(ui, s, chosen, frames, &mut acts);
            });
        });
        ui.add_space(6.0 + gap);
        ui.horizontal(|ui| {
            let render = crate::theme::chief(egui::Button::new(RichText::new("Render").strong().color(Color32::WHITE)), if !running && !s.queue.items.is_empty() { hex(0x1F8F70) } else { hex(0x3A4050) });
            if ui.add_enabled(!running && !s.queue.items.is_empty(), render).on_hover_text("Renders every render switched on that is not done yet, one after another").clicked() {
                acts.push(Act::Render);
            }
            if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                acts.push(Act::Stop);
            }
            ui.label(RichText::new(&s.queue.overall).color(theme::TEXT()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!s.queue.items.is_empty(), egui::Button::new("Open Output Folder")).clicked() {
                    acts.push(Act::OpenFolder);
                }
                let mut sound = sounds();
                if ui.checkbox(&mut sound, "Sound When Done").on_hover_text("A sound as a render ends, and Wavy-Flo's button in the taskbar flashing").changed() {
                    wavy_script::settings::app_set("render", "sound", &V::from(sound));
                }
            });
        });
        // All that is not the list: its own frame's edges too.
        let used = ui.min_rect().bottom() - top - list_height - gap;
        ui.data_mut(|d| d.insert_temp(below_id, (if known.is_some() { tallest.max(used) } else { used }, used)));
    });
    s.queue.shown = open;
    for act in acts {
        apply(s, act);
    }
}

/// What the form shows with no render picked: Qt's widgets as they start.
fn nothing() -> Item {
    Item {
        id: String::new(),
        enabled: false,
        composition: String::new(),
        name: String::new(),
        settings: RenderSettings { bitrate_mbps: 1, include_audio: false, last_frame: 0, ..Default::default() },
        output: String::new(),
        state: Status::Queued,
        target: String::new(),
        message: String::new(),
        done: 0,
        total: 0,
    }
}

/// The settings of the render picked.
fn details(ui: &mut egui::Ui, s: &mut State, chosen: Option<usize>, frames: i32, acts: &mut Vec<Act>) {
    let none = chosen.is_none();
    let (i, item) = chosen.map_or_else(|| (0, nothing()), |i| (i, s.queue.items[i].clone()));
    let comps = compositions(s);
    let project_depth = s.scene.processing_depth;
    let folder_default = project_folder(s);
    egui::Grid::new("render queue details").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Main");
        let shown = comps.iter().find(|(c, _)| *c == item.composition).map_or_else(|| format!("{} (gone)", item.name), |(_, n)| n.clone());
        let shown = if none { String::new() } else { shown };
        egui::ComboBox::from_id_salt("render queue main").selected_text(shown).width(220.0).show_ui(ui, |ui| {
            for (id, name) in &comps {
                if ui.selectable_label(*id == item.composition, name).clicked() && *id != item.composition {
                    let (id, name) = (id.clone(), name.clone());
                    acts.push(Act::Edit(
                        i,
                        Box::new(move |item: &mut Item| {
                            // An output named after the Main follows the Main it renders.
                            let folder = folder_of(item);
                            if item.output.is_empty() || item.output == default_output(&folder, &item.name, item.settings.format) {
                                item.output = default_output(&folder, &name, item.settings.format);
                            }
                            item.composition = id;
                            item.name = name;
                        }),
                    ));
                }
            }
        });
        ui.end_row();
        ui.label("Frames");
        ui.horizontal(|ui| {
            let mut first = item.settings.first_frame.min(frames - 1);
            if ui.add(egui::DragValue::new(&mut first).range(0..=frames - 1)).changed() {
                acts.push(Act::Edit(
                    i,
                    Box::new(move |item: &mut Item| {
                        item.settings.first_frame = first;
                        if item.settings.last_frame >= 0 && item.settings.last_frame < first {
                            item.settings.last_frame = first;
                        }
                    }),
                ));
            }
            ui.label("to");
            let mut last = if item.settings.last_frame < 0 { frames - 1 } else { item.settings.last_frame.min(frames - 1) };
            if ui.add(egui::DragValue::new(&mut last).range(0..=frames - 1)).changed() {
                // Up to the Main's last frame: "to the end", so it follows the Main if it grows.
                acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.settings.last_frame = if last >= frames - 1 { -1 } else { last })));
            }
            if ui.button("Whole Main").clicked() {
                acts.push(Act::Edit(
                    i,
                    Box::new(|item: &mut Item| {
                        item.settings.first_frame = 0;
                        item.settings.last_frame = -1;
                    }),
                ));
            }
        });
        ui.end_row();
        // Where the movie goes: a preset sets the rest (Media Encoder's).
        ui.label("Preset");
        let (main_w, main_h) = (s.scene.width, s.scene.height);
        let preset = wavy_export::render_preset_of(&item.settings, main_w, main_h);
        let shown = preset.map_or("Custom", |k| wavy_export::RENDER_PRESETS[k].name);
        egui::ComboBox::from_id_salt("render queue preset").selected_text(shown).width(220.0).show_ui(ui, |ui| {
            for (k, p) in wavy_export::RENDER_PRESETS.iter().enumerate() {
                if ui.selectable_label(preset == Some(k), p.name).on_hover_text(p.tip).clicked() && preset != Some(k) {
                    let fallback = folder_default.clone();
                    acts.push(Act::Edit(
                        i,
                        Box::new(move |item: &mut Item| {
                            let folder = folder_of(item);
                            wavy_export::apply_render_preset(&mut item.settings, k);
                            item.output = default_output(if folder.is_empty() { &fallback } else { &folder }, &item.name, item.settings.format);
                        }),
                    ));
                }
            }
        });
        ui.end_row();
        ui.label("Format");
        let names = wavy_export::render_format_names();
        egui::ComboBox::from_id_salt("render queue format").selected_text(names[item.settings.format.clamp(0, wavy_export::RENDER_FORMAT_LAST) as usize]).width(220.0).show_ui(ui, |ui| {
            for (index, name) in names.iter().enumerate() {
                let index = index as i32;
                if ui.selectable_label(item.settings.format == index, *name).clicked() && item.settings.format != index {
                    let fallback = folder_default.clone();
                    acts.push(Act::Edit(
                        i,
                        Box::new(move |item: &mut Item| {
                            let folder = folder_of(item);
                            item.settings.format = index;
                            item.output = default_output(if folder.is_empty() { &fallback } else { &folder }, &item.name, index);
                            if index == 0 {
                                item.settings.preserve_transparency = false;
                            }
                        }),
                    ));
                }
            }
        });
        ui.end_row();
        ui.label("Color depth");
        let depth = |d: i32| if d == 0 && none { "As the project".into() } else if d == 0 { format!("As the project ({project_depth} bpc)") } else if d == 32 { "32 bpc float".into() } else { format!("{d} bpc") };
        egui::ComboBox::from_id_salt("render queue depth").selected_text(depth(item.settings.processing_depth)).width(220.0).show_ui(ui, |ui| {
            for d in [0, 8, 16, 32] {
                if ui.selectable_label(item.settings.processing_depth == d, depth(d)).clicked() && item.settings.processing_depth != d {
                    acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.settings.processing_depth = d)));
                }
            }
        });
        ui.end_row();
        // Only what the format has: a bitrate for MP4, transparency for the rest.
        if item.settings.format == 0 || item.settings.format == wavy_export::RENDER_FORMAT_HEVC {
            ui.label("Video bitrate");
            let mut rate = item.settings.bitrate_mbps;
            if ui.add(egui::DragValue::new(&mut rate).range(1..=2000).suffix(" Mbps")).changed() {
                acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.settings.bitrate_mbps = rate)));
            }
            ui.end_row();
        }
        ui.label("");
        let mut audio = item.settings.include_audio;
        if ui.checkbox(&mut audio, "Include audio").changed() {
            acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.settings.include_audio = audio)));
        }
        ui.end_row();
        if wavy_export::render_format_keeps_alpha(item.settings.format) || none {
            ui.label("");
            let mut alpha = item.settings.preserve_transparency;
            if ui.checkbox(&mut alpha, "Preserve transparency").changed() {
                acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.settings.preserve_transparency = alpha)));
            }
            ui.end_row();
        }
        ui.label("Output");
        ui.horizontal(|ui| {
            let mut text = match &s.queue.typing {
                Some((id, text)) if *id == item.id => text.clone(),
                _ => item.output.clone(),
            };
            let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 90.0));
            if field.changed() {
                s.queue.typing = Some((item.id.clone(), text.clone()));
            }
            if field.lost_focus() {
                if let Some((_, typed)) = s.queue.typing.take() {
                    let typed = typed.trim().to_string();
                    if typed != item.output {
                        acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.output = typed)));
                    }
                }
            }
            if ui.button("Browse\u{2026}").clicked() {
                let chosen = if item.settings.format == 1 {
                    rfd::FileDialog::new().set_title("Folder for the frames").set_directory(&item.output).pick_folder()
                } else {
                    let (label, endings) = wavy_export::render_format_filter(item.settings.format);
                    let mut dialog = rfd::FileDialog::new().set_title("Render to").add_filter(label, endings);
                    if !item.output.is_empty() {
                        dialog = dialog.set_directory(paths::folder_of(&item.output)).set_file_name(paths::file_name(&item.output));
                    }
                    dialog.save_file()
                };
                if let Some(path) = chosen {
                    let picked = paths::clean_path(&path.to_string_lossy());
                    acts.push(Act::Edit(i, Box::new(move |item: &mut Item| item.output = picked)));
                }
            }
        });
        ui.end_row();
    });
}

fn apply(s: &mut State, act: Act) {
    match act {
        Act::Add => add_current(s),
        Act::Select(row) => {
            s.queue.selected = Some(row);
            s.queue.typing = None;
        }
        Act::Enable(row, on) => {
            if let Some(item) = s.queue.items.get_mut(row) {
                item.enabled = on;
                changed(s);
            }
        }
        Act::Duplicate(row) => {
            if let Some(item) = s.queue.items.get(row) {
                let mut copy = item.clone();
                copy.id = new_id().to_string();
                copy.state = Status::Queued;
                copy.message.clear();
                copy.done = 0;
                copy.total = 0;
                s.queue.items.insert(row + 1, copy);
                s.queue.selected = Some(row + 1);
                changed(s);
            }
        }
        Act::Remove(row) => {
            if s.queue.items.get(row).is_some_and(|i| i.state != Status::Rendering) {
                s.queue.items.remove(row);
                s.queue.selected = if s.queue.items.is_empty() { None } else { Some(row.min(s.queue.items.len() - 1)) };
                changed(s);
            }
        }
        Act::Move(row, to) => {
            if row < s.queue.items.len() && to < s.queue.items.len() && row != to {
                s.queue.items.swap(row, to);
                s.queue.selected = Some(to);
                changed(s);
            }
        }
        Act::Edit(row, change) => {
            let Some(item) = s.queue.items.get_mut(row) else { return };
            if item.state == Status::Rendering {
                return;
            }
            change(item);
            // Changed, it is a render still to make.
            if item.state != Status::Queued {
                item.state = Status::Queued;
                item.message.clear();
            }
            changed(s);
        }
        Act::Render => render_all(s),
        Act::Stop => stop_all(s),
        Act::OpenFolder => {
            let Some(item) = s.queue.selected().or(if s.queue.items.is_empty() { None } else { Some(0) }).map(|i| &s.queue.items[i]) else { return };
            let folder = folder_of(item);
            if folder.is_empty() {
                return;
            }
            let _ = std::fs::create_dir_all(&folder);
            wavy_script::bridge::open_with_shell(&folder);
        }
    }
}

// ---- Scripts (wavy.renderQueue) ----------------------------------------------------------

/// The items as scripts read them: with how each stands, how far it has
/// got and where it goes.
pub fn script_items(s: &State) -> Vec<V> {
    s.queue
        .items
        .iter()
        .map(|item| {
            let mut o = item_json(item);
            o.insert("state", Json::String(Wtf8::from(item.state.name())));
            o.insert("done", Json::Integer(i64::from(item.done)));
            o.insert("total", Json::Integer(i64::from(item.total)));
            o.insert("message", Json::String(Wtf8::from(item.message.as_str())));
            let goes = if item.target.is_empty() { target(item) } else { item.target.clone() };
            o.insert("target", Json::String(Wtf8::from(goes.as_str())));
            V::from_object(&o)
        })
        .collect()
}

/// A script's render added; false while the queue renders.
pub fn script_add(s: &mut State, item: &Object) -> bool {
    if s.queue.rendering() {
        return false;
    }
    s.queue.items.push(item_from_json(item));
    s.scene.render_queue = items_json(&s.queue.items);
    s.dirty = true;
    true
}

/// A script's render taken out; false while the queue renders, or if it is not there.
pub fn script_remove(s: &mut State, id: &str) -> bool {
    if s.queue.rendering() {
        return false;
    }
    let before = s.queue.items.len();
    s.queue.items.retain(|i| i.id != id);
    if s.queue.items.len() == before {
        return false;
    }
    s.queue.selected = s.queue.selected().or(if s.queue.items.is_empty() { None } else { Some(s.queue.items.len() - 1) });
    s.scene.render_queue = items_json(&s.queue.items);
    s.dirty = true;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_kept_and_named_as_qt_does() {
        let mut o = Object::new();
        o.insert("name", Json::String(Wtf8::from("Intro: 1/2")));
        o.insert("format", Json::Integer(99));
        o.insert("processingDepth", Json::Integer(12));
        o.insert("lastFrame", Json::Integer(-5));
        o.insert("done", Json::Bool(true));
        let item = item_from_json(&o);
        // Out of range read back in range; a finished one reads as finished.
        assert_eq!((item.settings.format, item.settings.processing_depth, item.settings.last_frame), (wavy_export::RENDER_FORMAT_LAST, 0, -1));
        assert_eq!((item.state, item.message.as_str()), (Status::Done, "Done"));
        assert!(!item.id.is_empty() && item.enabled && item.settings.include_audio);
        // As the project keeps it: every key, in Qt's order.
        let kept = item_json(&item);
        let keys: Vec<String> = kept.members().iter().map(|m| m.key.to_string()).collect();
        assert_eq!(
            keys,
            ["bitrateMbps", "composition", "done", "enabled", "firstFrame", "format", "id", "includeAudio", "lastFrame", "name", "output", "preserveTransparency", "processingDepth"]
        );
        // Where it goes: the Main's name made safe, the format's ending.
        let folder = std::env::temp_dir().join("wavy queue test");
        let folder = paths::clean_path(&folder.to_string_lossy());
        assert_eq!(default_output(&folder, "Intro: 1/2", 0), format!("{folder}/Intro_ 1_2.mp4"));
        assert_eq!(default_output(&folder, "Intro", 1), folder);
        let mut gif = item.clone();
        gif.settings.format = 5;
        gif.output = format!("{folder}/Intro.mp4");
        assert_eq!(target(&gif), format!("{folder}/Intro.gif"));
        let mut frames = gif.clone();
        frames.settings.format = 1;
        frames.output = folder.clone();
        assert_eq!(target(&frames), format!("{folder}/Intro_ 1_2 frames"));
        // A WebM, a WebP and an APNG take their own endings; an APNG named .apng is left so.
        let mut webm = gif.clone();
        webm.settings.format = 6;
        webm.output = format!("{folder}/final.mov");
        let mut webp = webm.clone();
        webp.settings.format = 7;
        let mut apng = webm.clone();
        apng.settings.format = 8;
        let mut sticker = apng.clone();
        sticker.output = format!("{folder}/sticker.apng");
        assert_eq!((target(&webm), target(&webp)), (format!("{folder}/final.webm"), format!("{folder}/final.webp")));
        assert_eq!((target(&apng), target(&sticker)), (format!("{folder}/final.png"), format!("{folder}/sticker.apng")));
        assert_eq!(default_output(&folder, "Main 01", 6), format!("{folder}/Main 01.webm"));
        let sound = [6, 7, 8].map(wavy_export::render_format_has_sound);
        let even = [6, 7, 8].map(wavy_export::render_format_needs_even_size);
        assert_eq!((sound, even), ([true, false, false], [true, false, false]));
    }

    /// A script's render (a PNG sequence of three frames) rendered by the
    /// queue on its thread, kept as done with the project, then taken out.
    #[test]
    fn a_queued_render_runs() {
        let mut s = State::for_tests();
        s.scene.width = 64;
        s.scene.height = 36;
        s.scene.frames = 3;
        let folder = std::env::temp_dir().join("wavy queue run");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let mut o = Object::new();
        o.insert("format", Json::Integer(1));
        o.insert("name", Json::String(Wtf8::from("Probe Queue")));
        o.insert("output", Json::String(Wtf8::from(paths::clean_path(&folder.to_string_lossy()).as_str())));
        o.insert("includeAudio", Json::Bool(false));
        assert!(script_add(&mut s, &o));
        render_all(&mut s);
        assert!(s.queue.rendering());
        // Nothing changes while it renders.
        assert!(!script_add(&mut s, &o));
        let began = Instant::now();
        while take_reports(&mut s) && began.elapsed().as_secs() < 120 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let item = &s.queue.items[0];
        assert_eq!(item.state, Status::Done, "{}", item.message);
        assert!(item.message.starts_with("Done in"), "{}", item.message);
        let pngs = std::fs::read_dir(&item.target).expect("the frames' folder").filter(|e| e.as_ref().is_ok_and(|e| e.path().extension().is_some_and(|x| x == "png"))).count();
        assert_eq!(pngs, 3, "in {}", item.target);
        assert!(s.scene.render_queue[0].as_object().is_some_and(|o| o.bool_or("done", false)));
        assert!(s.status.starts_with("Render Queue finished: 1 done"), "{}", s.status);
        let listed = script_items(&s);
        assert!(matches!(&listed[0], V::Map(_)));
        let id = item.id.clone();
        assert!(script_remove(&mut s, &id) && s.queue.items.is_empty() && s.scene.render_queue.is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
