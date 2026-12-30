//! The projects in the program's folder, each with a picture out of it. The folder is
//! looked through, and the pictures are drawn, on a thread of their own, one after
//! another, the newest first, and only while they are what is looked at; each is kept
//! until its project is another.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Vec2};
use wavy_core::project::Scene;

use super::look::{self, Mark, CARD, GROUND, MINT, QUIET, TEXT};
use super::Go;

/// Movies made here lie in this folder among the projects.
pub const MOVIES: &str = "Exports";

/// How often the folder is looked through again while it is shown: files come in from
/// other programs.
const AGAIN: Duration = Duration::from_secs(3);

/// How deep a project's folder may lie.
const DEEP: usize = 4;

/// What is told of a project besides its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Told {
    width: i32,
    height: i32,
    fps: i32,
    frames: i32,
}

impl Told {
    fn of(s: &Scene) -> Told {
        Told { width: s.width, height: s.height, fps: s.fps, frames: s.play_last() - s.play_first() + 1 }
    }

    fn written(&self) -> String {
        format!("{} {} {} {}", self.width, self.height, self.fps, self.frames)
    }

    fn read(text: &str) -> Option<Told> {
        let n: Vec<i32> = text.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let [width, height, fps, frames] = n[..] else { return None };
        Some(Told { width, height, fps, frames })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Found {
    path: PathBuf,
    modified: SystemTime,
    bytes: u64,
}

struct Project {
    found: Found,
    told: Option<Told>,
    picture: Option<egui::TextureHandle>,
    /// Why there is none.
    fault: Option<String>,
}

enum Came {
    All(Vec<Found>),
    Drawn(Found, Result<(Told, egui::ColorImage), String>),
}

pub struct Home {
    folder: PathBuf,
    projects: Vec<Project>,
    /// Looked through at least once.
    known: bool,
    asked: Option<Instant>,
    ask: Sender<()>,
    came: Receiver<Came>,
    /// This page is what is looked at.
    seen: Arc<AtomicBool>,
}

impl Home {
    pub fn new(folder: PathBuf, ctx: &egui::Context) -> Home {
        let (ask, asks) = channel();
        let (tell, came) = channel();
        let seen = Arc::new(AtomicBool::new(false));
        let (there, on, ctx) = (folder.clone(), seen.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("projects".into()).stack_size(16 << 20).spawn(move || work(&there, &asks, &tell, &on, &ctx));
        Home { folder, projects: Vec::new(), known: false, asked: None, ask, came, seen }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// What lies in the folder is another now: looked at again at once.
    pub fn again(&mut self) {
        self.asked = None;
    }

    /// The page is left: nothing is drawn for it meanwhile.
    pub fn left(&mut self) {
        self.seen.store(false, Ordering::Relaxed);
        self.asked = None;
    }

    /// The picture there is of a project, to stand in for it until it is drawn itself.
    pub fn picture(&self, path: &Path) -> Option<&egui::TextureHandle> {
        self.projects.iter().find(|p| p.found.path == path)?.picture.as_ref()
    }

    fn take_in(&mut self, ctx: &egui::Context) {
        while let Ok(came) = self.came.try_recv() {
            match came {
                Came::All(all) => {
                    self.known = true;
                    let mut had: HashMap<PathBuf, Project> = self.projects.drain(..).map(|p| (p.found.path.clone(), p)).collect();
                    // (One that is another now keeps its old picture until the new one is
                    // there.)
                    self.projects = all
                        .into_iter()
                        .map(|found| match had.remove(&found.path) {
                            Some(p) => Project { found, ..p },
                            None => Project { found, told: None, picture: None, fault: None },
                        })
                        .collect();
                }
                Came::Drawn(found, made) => {
                    if let Some(p) = self.projects.iter_mut().find(|p| p.found == found) {
                        match made {
                            Ok((told, picture)) => {
                                (p.told, p.fault) = (Some(told), None);
                                p.picture = Some(ctx.load_texture("project", picture, egui::TextureOptions::LINEAR));
                            }
                            Err(why) => p.fault = Some(why),
                        }
                    }
                }
            }
        }
    }

    /// The page. `room` has nothing of the system's over it; `opening`: that project is
    /// being opened.
    pub fn show(&mut self, ui: &mut egui::Ui, room: Rect, opening: Option<&Path>) -> Option<Go> {
        let ctx = ui.ctx().clone();
        self.seen.store(true, Ordering::Relaxed);
        self.take_in(&ctx);
        if self.asked.is_none_or(|at| at.elapsed() >= AGAIN) {
            self.asked = Some(Instant::now());
            let _ = self.ask.send(());
        }
        ctx.request_repaint_after(AGAIN);
        let mut go = None;
        let edge = if room.width() < 600.0 { 20.0 } else { 36.0 };
        let page = Rect::from_min_max(Pos2::new(room.left() + edge, room.top()), Pos2::new(room.right() - edge, room.bottom()));
        // The heading, which stays while the projects go by under it.
        let head = Rect::from_min_size(page.min, Vec2::new(page.width(), 96.0));
        let painter = ui.painter().clone();
        let line = head.top() + 52.0;
        look::sign(&painter, Pos2::new(head.left(), line), 54.0);
        let mut right = head.right();
        for (which, word, asked, to) in [(Mark::New, "New", true, Go::New), (Mark::Folder, "Open\u{2026}", false, Go::Ask)] {
            let small = page.width() < 480.0;
            let wide = look::brief_width(&painter, which, word, small);
            let at = Rect::from_min_size(Pos2::new(right - wide, line - 21.0), Vec2::new(wide, 42.0));
            right = at.left() - 10.0;
            if look::brief_button(ui, at, which, word, asked, small).clicked() {
                go = Some(to);
            }
        }
        look::write(&painter, Pos2::new(head.left() + 72.0, line), egui::Align2::LEFT_CENTER, look::fitted(&painter, "Projects", (look::heavy, 32.0, 20.0), TEXT, right - 6.0 - head.left() - 72.0));
        let body = Rect::from_min_max(Pos2::new(room.left(), head.bottom()), Pos2::new(room.right(), ui.max_rect().bottom()));
        if self.known && self.projects.is_empty() {
            return nothing_yet(ui, Rect::from_min_max(Pos2::new(page.left(), head.bottom()), page.max)).then_some(Go::New).or(go);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("projects"));
        child.set_clip_rect(body);
        let foot = ui.max_rect().bottom() - room.bottom();
        egui::ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut child, |ui| {
            let gap = if page.width() < 600.0 { 16.0 } else { 22.0 };
            let across = ((page.width() + gap) / (264.0 + gap)).floor().max(1.0);
            let wide = (page.width() - gap * (across - 1.0)) / across;
            let high = (wide * 9.0 / 16.0).round() + 66.0;
            let down = (self.projects.len() as f32 / across).ceil();
            let (all, _) = ui.allocate_exact_size(Vec2::new(body.width(), 8.0 + down * (high + gap) + foot), egui::Sense::hover());
            for (k, p) in self.projects.iter().enumerate() {
                let (x, y) = (k as f32 % across, (k as f32 / across).floor());
                let min = Pos2::new(page.left() + x * (wide + gap), all.top() + 8.0 + y * (high + gap));
                let card = Rect::from_min_size(min, Vec2::new(wide, high));
                if !ui.is_rect_visible(card) {
                    continue;
                }
                go = p.show(ui, card, opening == Some(p.found.path.as_path())).or(go.take());
            }
        });
        // The projects fade under the heading as they go by.
        let mut mesh = egui::Mesh::default();
        let fade = Rect::from_min_size(body.min, Vec2::new(body.width(), 14.0));
        for (at, colour) in [(fade.left_top(), GROUND), (fade.right_top(), GROUND), (fade.left_bottom(), Color32::TRANSPARENT), (fade.right_bottom(), Color32::TRANSPARENT)] {
            mesh.colored_vertex(at, colour);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        painter.add(egui::Shape::mesh(mesh));
        go
    }
}

/// What to do where there is no project; whether one is to be begun.
fn nothing_yet(ui: &egui::Ui, room: Rect) -> bool {
    let painter = ui.painter();
    let middle = room.center() - Vec2::new(0.0, 72.0);
    look::mark(painter, Mark::Folder, middle - Vec2::new(0.0, 56.0), 56.0, QUIET);
    let wide = room.width().min(440.0);
    look::write(painter, middle, egui::Align2::CENTER_CENTER, look::line(painter, "No projects here yet", look::strong(20.0), TEXT, wide));
    let how = if cfg!(target_os = "ios") {
        "Begin one here, or open one from anywhere with Open. One from a computer: File \u{203A} Pack Project gathers it and what it uses in one folder there, and that goes into On My iPad \u{203A} Wavy-Flo in Files."
    } else if cfg!(target_os = "android") {
        "Begin one here, or open one from anywhere with Open. One from a computer: File \u{203A} Pack Project gathers it and what it uses in one folder there, and by a cable that goes into Android \u{203A} data \u{203A} com.wavyflo.trial \u{203A} files on this device."
    } else {
        "Begin one here, or put a project and what it uses into this folder: File \u{203A} Pack Project gathers both in one."
    };
    let text = painter.layout_job({
        let mut job = egui::text::LayoutJob::simple(how.to_owned(), look::plain(16.0), QUIET, wide);
        job.halign = egui::Align::Center;
        job
    });
    let under = middle.y + 26.0 + text.size().y + 26.0;
    painter.galley(Pos2::new(middle.x, middle.y + 26.0), text, QUIET);
    let button = Rect::from_center_size(Pos2::new(middle.x, under + 24.0), Vec2::new(look::word_width(painter, Some(Mark::New), "New project") + 12.0, 48.0));
    look::word_button(ui, button, Some(Mark::New), "New project", true).clicked()
}

impl Project {
    /// Its card: touched it is opened; held, there is what else can be done with it.
    fn show(&self, ui: &egui::Ui, card: Rect, opening: bool) -> Option<Go> {
        let name = self.found.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let r = look::touched(ui, card, &self.found.path, &name);
        let painter = ui.painter();
        let held = r.is_pointer_button_down_on() || opening;
        let round = CornerRadius::same(14);
        painter.rect_filled(card, round, if held { look::RAISED } else { CARD });
        let window = Rect::from_min_size(card.min, Vec2::new(card.width(), card.height() - 66.0));
        let top = CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
        painter.rect_filled(window, top, Color32::BLACK);
        match (&self.picture, &self.fault) {
            (Some(picture), _) => {
                let size = picture.size_vec2();
                let scale = (window.width() / size.x).min(window.height() / size.y);
                // (As good as filling it: it fills it.)
                let at = if (size.y * scale - window.height()).abs() < 2.0 && (size.x * scale - window.width()).abs() < 2.0 { window } else { Rect::from_center_size(window.center(), size * scale) };
                let corners = if at == window { top } else { CornerRadius::ZERO };
                egui::Image::from_texture((picture.id(), at.size())).corner_radius(corners).paint_at(ui, at);
            }
            (None, Some(_)) => look::mark(painter, Mark::Missing, window.center(), 34.0, QUIET),
            (None, None) => look::mark(painter, Mark::Play, window.center(), 34.0, Color32::from_white_alpha(28)),
        }
        if held {
            painter.rect_filled(window, top, Color32::from_black_alpha(70));
        }
        if opening {
            egui::Spinner::new().size(34.0).color(MINT).paint_at(ui, Rect::from_center_size(window.center(), Vec2::splat(34.0)));
        }
        if let Some(told) = &self.told {
            let text = look::line(painter, &length(f64::from(told.frames) / f64::from(told.fps.max(1))), look::strong(13.0), TEXT, 90.0);
            let room = Rect::from_min_max(window.max - text.size() - Vec2::new(22.0, 14.0), window.max - Vec2::splat(8.0));
            painter.rect_filled(room, CornerRadius::same(7), Color32::from_black_alpha(175));
            look::write(painter, room.center(), egui::Align2::CENTER_CENTER, text);
        }
        let (x, wide) = (card.left() + 16.0, card.width() - 32.0);
        look::write(painter, Pos2::new(x, window.bottom() + 23.0), egui::Align2::LEFT_CENTER, look::line(painter, &name, look::strong(16.0), TEXT, wide));
        let mut said = match (&self.told, &self.fault) {
            (Some(t), _) => vec![format!("{} \u{d7} {}", t.width, t.height), format!("{} fps", t.fps)],
            (None, Some(why)) => vec![why.clone()],
            _ => Vec::new(),
        };
        if self.fault.is_none() {
            said.push(day(self.found.modified, SystemTime::now()));
        }
        look::write(painter, Pos2::new(x, window.bottom() + 45.0), egui::Align2::LEFT_CENTER, look::line(painter, &said.join("  \u{b7}  "), look::plain(13.5), QUIET, wide));
        let mut go = r.clicked().then(|| Go::Open(self.found.path.clone()));
        egui::Popup::context_menu(&r).id(r.id.with("held")).frame(look::menu_frame()).close_behavior(egui::PopupCloseBehavior::CloseOnClick).show(|ui| {
            let path = &self.found.path;
            for (name, to) in [("Rename\u{2026}", Go::Rename(path.clone())), ("Duplicate", Go::Duplicate(path.clone())), ("Share\u{2026}", Go::Share(path.clone(), card)), ("Delete\u{2026}", Go::Delete(path.clone()))] {
                let ink = if matches!(to, Go::Delete(_)) { look::RED } else { TEXT };
                if look::menu_row(ui, name, ink, false).clicked() {
                    go = Some(to);
                }
            }
        });
        go
    }
}

/// So many seconds as people say them: 3:32, 1:02:05.
pub fn length(seconds: f64) -> String {
    let all = seconds.max(0.0).round() as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The day of a time, as it is spoken of today.
#[cfg(not(windows))]
fn day(when: SystemTime, now: SystemTime) -> String {
    use crate::autosave::clock::written_of;
    let that = written_of(when, c"%Y-%m-%d");
    if that == written_of(now, c"%Y-%m-%d") {
        return format!("Today {}", written_of(when, c"%H:%M"));
    }
    // (Noon of the day before, whatever the clocks were set to in between.)
    let hour: u64 = written_of(now, c"%H").parse().unwrap_or(12);
    if that == written_of(now - Duration::from_secs((hour + 12) * 3600), c"%Y-%m-%d") {
        return "Yesterday".into();
    }
    let same_year = that.get(..4) == written_of(now, c"%Y").get(..4);
    let text = written_of(when, if same_year { c"%e %b" } else { c"%e %b %Y" });
    text.trim().to_string()
}

#[cfg(windows)]
fn day(when: SystemTime, _: SystemTime) -> String {
    let days = when.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    let (y, m, d) = crate::autosave::clock::date(days as i64);
    format!("{y}-{m:02}-{d:02}")
}

// ---- On the thread of its own -------------------------------------------------------

/// The projects in `folder` and the folders in it, the newest first.
fn projects_in(folder: &Path) -> Vec<Found> {
    let mut all = Vec::new();
    let mut folders = vec![(folder.to_path_buf(), 0)];
    while let Some((next, deep)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else { continue };
        for entry in entries.flatten() {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue };
            // (What begins with a dot is the system's.)
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                if deep < DEEP && !(deep == 0 && entry.file_name() == MOVIES) {
                    folders.push((path, deep + 1));
                }
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wavyflo")) {
                if let Ok(m) = entry.metadata() {
                    all.push(Found { path, modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH), bytes: m.len() });
                }
            }
        }
    }
    all.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
    all
}

/// What a project's picture is kept under: another project, another name. (Its place is
/// told from the folder: an iPad gives the program's another name at each update.)
fn key(found: &Found, folder: &Path) -> String {
    let when = found.modified.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let place = found.path.strip_prefix(folder).unwrap_or(&found.path);
    let text = format!("{}|{when}|{}", place.display(), found.bytes);
    let hash = |seed: u64| text.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{:016x}{:016x}", hash(0xcbf2_9ce4_8422_2325), hash(0x6c62_272e_07bb_0142))
}

fn work(folder: &Path, asks: &Receiver<()>, tell: &Sender<Came>, seen: &AtomicBool, ctx: &egui::Context) {
    wavy_render::priority::lower();
    // What is left of a movie that was being made when the program was ended. (Elsewhere
    // than here another Wavy-Flo may be making it.)
    #[cfg(any(target_os = "ios", target_os = "android"))]
    for entry in std::fs::read_dir(folder.join(MOVIES)).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(".wavy-render-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let kept = wavy_script::places::cache().join("Projects");
    let mut had: HashMap<PathBuf, String> = HashMap::new();
    let mut last: Option<Vec<Found>> = None;
    while asks.recv().is_ok() {
        while asks.try_recv().is_ok() {}
        let all = projects_in(folder);
        if last.as_ref() != Some(&all) {
            if tell.send(Came::All(all.clone())).is_err() {
                return;
            }
            ctx.request_repaint();
            last = Some(all.clone());
        }
        let mut pen = None;
        for found in &all {
            let key = key(found, folder);
            if had.get(&found.path) == Some(&key) {
                continue;
            }
            // While something plays, it has the machine for itself.
            while !seen.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let made = kept_picture(&kept, &key).map_or_else(
                || {
                    let made = draw(pen.get_or_insert_with(Pen::new), &found.path);
                    if let Ok((told, picture)) = &made {
                        keep(&kept, &key, told, picture);
                    }
                    made
                },
                Ok,
            );
            had.insert(found.path.clone(), key);
            if tell.send(Came::Drawn(found.clone(), made)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
        // The pictures of projects there are no more.
        if pen.take().is_some() && !all.is_empty() {
            let wanted: std::collections::HashSet<&str> = had.iter().filter(|(p, _)| all.iter().any(|f| f.path == **p)).map(|(_, k)| k.as_str()).collect();
            for entry in std::fs::read_dir(&kept).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.split('.').next().is_some_and(|k| k.len() == 32 && !wanted.contains(k)) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn kept_picture(folder: &Path, key: &str) -> Option<(Told, egui::ColorImage)> {
    let told = Told::read(&std::fs::read_to_string(folder.join(format!("{key}.txt"))).ok()?)?;
    let read = wavy_media::images::read_image_file(&folder.join(format!("{key}.png")).to_string_lossy()).ok()?;
    let size = [read.width as usize, read.height as usize];
    (read.rgba.len() == size[0] * size[1] * 4).then(|| (told, egui::ColorImage::from_rgba_unmultiplied(size, &read.rgba)))
}

fn keep(folder: &Path, key: &str, told: &Told, picture: &egui::ColorImage) {
    let _ = std::fs::create_dir_all(folder);
    let rgba: Vec<u8> = picture.pixels.iter().flat_map(|c| c.to_array()).collect();
    if crate::png::write(&folder.join(format!("{key}.png")), picture.size[0] as u32, picture.size[1] as u32, &rgba).is_ok() {
        let _ = std::fs::write(folder.join(format!("{key}.txt")), told.written());
    }
}

/// What draws the pictures: made for the first that is wanted, and gone with the last.
struct Pen {
    renderer: wavy_render::Renderer,
}

impl Pen {
    fn new() -> Pen {
        let mut renderer = wavy_render::Renderer::new();
        renderer.set_packs(wavy_render::packs::program_packs(None));
        Pen { renderer }
    }
}

/// The frame of a project that shows the most of it: the liveliest of three.
fn draw(pen: &mut Pen, path: &Path) -> Result<(Told, egui::ColorImage), String> {
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut scene = wavy_core::project::read_project(&text).map_err(|why| why.to_string())?;
    crate::layertools::leave_out_reference(&mut scene);
    if let Some(folder) = path.parent() {
        crate::projtools::read_beside(&mut scene, folder);
    }
    // For a card on a screen of two pixels to a point.
    let (w, h) = (f64::from(scene.width.max(1)), f64::from(scene.height.max(1)));
    let scale = (760.0 / w).min(760.0 / h).min(1.0);
    let size = [((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1)];
    let (first, last) = (scene.play_first(), scene.play_last());
    let mut readers = crate::prerender::Readers::default();
    let mut best: Option<(f64, tiny_skia::Pixmap)> = None;
    for share in [0.16, 0.42, 0.68] {
        let frame = (f64::from(first) + f64::from(last - first) * share).round();
        crate::prerender::set_footage(&mut pen.renderer, &scene, frame, &mut readers);
        let picture = pen.renderer.render(&scene, frame, size[0], size[1]);
        let lively = liveliness(picture.data());
        if best.as_ref().is_none_or(|b| lively > b.0) {
            best = Some((lively, picture));
        }
    }
    pen.renderer.footage.clear();
    let picture = best.ok_or("nothing was drawn")?.1;
    let under = super::ground_of(&scene);
    let pixels = picture.data().chunks_exact(4).map(|p| under.blend(Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]))).collect();
    Ok((Told::of(&scene), egui::ColorImage::new([size[0] as usize, size[1] as usize], pixels)))
}

/// How much there is to see: how far the pixels are from one another in brightness.
fn liveliness(rgba: &[u8]) -> f64 {
    let (mut n, mut sum, mut squares) = (0.0, 0.0, 0.0);
    for p in rgba.chunks_exact(4).step_by(7) {
        let light = 0.3 * f64::from(p[0]) + 0.59 * f64::from(p[1]) + 0.11 * f64::from(p[2]);
        n += 1.0;
        sum += light;
        squares += light * light;
    }
    if n == 0.0 { 0.0 } else { squares / n - (sum / n) * (sum / n) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_as_they_are_spoken_of() {
        assert_eq!((length(212.0).as_str(), length(59.6).as_str(), length(3725.0).as_str(), length(0.0).as_str()), ("3:32", "1:00", "1:02:05", "0:00"));
        #[cfg(not(windows))]
        {
            let now = SystemTime::now();
            assert!(day(now, now).starts_with("Today "));
            let hour: u64 = crate::autosave::clock::written_of(now, c"%H").parse().unwrap();
            assert_eq!(day(now - Duration::from_secs((hour + 1) * 3600), now), "Yesterday");
            let long_ago = day(SystemTime::UNIX_EPOCH + Duration::from_secs(86_400 * 200), now);
            assert!(long_ago.ends_with(" 1970") && long_ago.contains("Jul"), "{long_ago}");
        }
    }

    /// The projects of a folder and of those in it, the newest first, without the movies
    /// made here; a picture kept is found again until its project is another.
    #[test]
    fn projects_are_found_and_their_pictures_kept() {
        let folder = std::env::temp_dir().join(format!("wavy-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for (within, name) in [("", "One.wavyflo"), ("Two (packed)", "Two.WAVYFLO"), ("Two (packed)/Footage", "cat.png"), (MOVIES, "Not.wavyflo"), ("", ".hidden.wavyflo")] {
            std::fs::create_dir_all(folder.join(within)).unwrap();
            std::fs::write(folder.join(within).join(name), b"x").unwrap();
        }
        let old = std::fs::File::options().write(true).open(folder.join("One.wavyflo")).unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(500)).unwrap();
        let all = projects_in(&folder);
        let names: Vec<_> = all.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Two.WAVYFLO", "One.wavyflo"]);
        let (told, kept) = (Told { width: 1920, height: 1080, fps: 60, frames: 12720 }, folder.join("kept"));
        let picture = egui::ColorImage::new([2, 1], vec![Color32::from_rgb(1, 2, 3), Color32::from_rgb(250, 0, 9)]);
        let mine = key(&all[0], &folder);
        assert!(kept_picture(&kept, &mine).is_none());
        keep(&kept, &mine, &told, &picture);
        let back = kept_picture(&kept, &mine).unwrap();
        assert_eq!((back.0, back.1.pixels), (told, picture.pixels));
        assert_ne!(key(&Found { bytes: 2, ..all[0].clone() }, &folder), mine);
        assert_ne!(key(&all[1], &folder), mine);
        // The same in another folder, as an iPad's is after an update.
        let moved = Found { path: PathBuf::from("/elsewhere").join(all[0].path.strip_prefix(&folder).unwrap()), ..all[0].clone() };
        assert_eq!(key(&moved, Path::new("/elsewhere")), mine);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_liveliest_frame_is_the_one_with_the_most_to_see() {
        let flat = [40u8, 40, 40, 255].repeat(70);
        let lively: Vec<u8> = (0..70).flat_map(|k| [(k % 2 * 200) as u8, 0, 0, 255]).collect();
        assert!(liveliness(&lively) > liveliness(&flat) && liveliness(&flat) < 1e-6 && liveliness(&[]) == 0.0);
    }
}
