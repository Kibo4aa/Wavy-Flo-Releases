//! The program for a finger: on an iPad, an iPhone and on Android, and on a computer with
//! `--touch <folder>`, to see it there.
//!
//! What it begins with are the projects in its folder (home.rs). One that is touched is
//! played (player.rs), made a movie of and handed on (movie.rs). All the rest is the
//! program as on a computer, a touch on Edit away: the same panels on the same project.
//! Everything here is drawn by the program itself and asks the system for four things
//! alone (`system`), so it is the same wherever there is a finger.

mod begin;
mod home;
mod look;
mod mouse;
mod movie;
pub mod phone;
mod player;
pub mod small;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Vec2};

use crate::app::State;
pub use look::{faces, GROUND};
use look::{Mark, Paints, QUIET, TEXT};

/// What two fingers do that came down on this part of the window, with nothing lying over it.
pub(crate) fn two_fingers(ui: &egui::Ui, within: Rect) -> Option<egui::MultiTouchInfo> {
    let two = ui.ctx().multi_touch()?;
    (within.contains(two.start_pos) && ui.ctx().layer_id_at(two.start_pos) == Some(ui.layer_id())).then_some(two)
}

/// Whose projects are shown, where the program is for a finger.
pub fn folder() -> Option<PathBuf> {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        Some(system::documents())
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        crate::this_time("--touch").map(PathBuf::from)
    }
}

/// What is typed in `field` has several lines: Enter begins a new one, and a keyboard on the
/// screen shows that on its key. Called right after the field, in every pass.
pub fn several_lines(field: &egui::Response) {
    is_typed(field, wavy_window::Writing::Lines);
}

/// What is typed in `field` is a number: a phone's keyboard shows its digits at once. Called
/// like [`several_lines`].
pub fn a_number(field: &egui::Response) {
    is_typed(field, wavy_window::Writing::Number);
}

fn is_typed(field: &egui::Response, kind: wavy_window::Writing) {
    if field.has_focus() {
        field.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(wavy_window::TYPED), kind));
    }
}

/// What is asked of the system.
#[cfg(any(target_os = "ios", target_os = "android"))]
mod system {
    pub use eframe::{aside, awake, documents, held, holds, immersed, opened, ASIDE};
    #[cfg(target_os = "android")]
    pub use eframe::leave;
    #[cfg(not(target_os = "android"))]
    pub fn leave() {}

    /// `file` handed on to whatever takes it, out of `from`.
    pub fn share(file: &std::path::Path, from: egui::Rect) {
        eframe::share(&[file.to_path_buf()], from);
    }

    use eframe::egui;
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod system {
    use eframe::egui;

    /// (On a computer nothing is touched: its mouse stands in for a finger on the plate.)
    pub const ASIDE: egui::TouchDeviceId = egui::TouchDeviceId(u64::MAX);
    pub fn aside(_: Vec<egui::Rect>) {}
    pub fn holds(_: bool) {}
    pub fn held() -> Option<(egui::Pos2, f32)> {
        None
    }
    pub fn awake(_: bool) {}
    pub fn immersed(_: bool) {}
    pub fn leave() {}

    pub fn opened() -> Vec<std::path::PathBuf> {
        Vec::new()
    }

    pub fn share(file: &std::path::Path, _: egui::Rect) {
        wavy_script::places::reveal(file);
    }
}

/// The screen, and what of it the system's own things leave.
#[derive(Clone, Copy)]
struct Room {
    whole: Rect,
    safe: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Home,
    Player,
    /// The panels, as on a computer.
    Edit,
}

/// What a touch asks for.
#[derive(Clone, Debug, PartialEq)]
enum Go {
    /// A project chosen from all there are on the device.
    Ask,
    Open(PathBuf),
    /// One begun here.
    New,
    Rename(PathBuf),
    Duplicate(PathBuf),
    /// Handed on, out of its card.
    Share(PathBuf, Rect),
    Delete(PathBuf),
    Home,
    Edit,
    Movie,
    /// The files the project is without looked for in a folder the person picks.
    Find,
}

pub struct Face {
    page: Page,
    home: home::Home,
    player: player::Player,
    movie: Option<movie::Movie>,
    begin: Option<begin::Begin>,
    /// To be opened, and since how many passes that is said.
    opening: Option<(PathBuf, u32)>,
    /// Work that was not saved is offered back (autosave.rs).
    offered: bool,
    /// Said at the foot for a while, and how much longer than others.
    said: Option<(String, Instant, Duration)>,
    /// What the program said of itself last (a computer has a line at the foot for it).
    told: String,
    /// What the system's things take of the edges, while they are there.
    edges: egui::epaint::MarginF32,
    mouse: mouse::Mouse,
    /// How large the person chose all to be drawn, and how large it was asked to be last.
    chosen: f32,
    asked: f32,
    /// How much smaller all is drawn while a dialog is up that has no room otherwise.
    fits: f32,
}

/// How high what lies over the panels is, in a finger's points.
const HEADER: f32 = 48.0;

/// How long something said stays.
const SAID: Duration = Duration::from_secs(5);

impl Face {
    /// Where the program is for a finger. What `s` has open is played.
    pub fn new(ctx: &egui::Context, s: &mut State) -> Option<Face> {
        let folder = folder()?;
        // A finger is broader than a pointer: a touch beside a small thing is for it.
        ctx.all_styles_mut(|style| style.interaction.interact_radius = 10.0);
        // One held still is the other button of the mouse already (the window's `holds`), and
        // two touches of a finger are further apart than two clicks.
        ctx.options_mut(|o| (o.input_options.max_click_duration, o.input_options.max_double_click_delay) = (f64::INFINITY, 0.4));
        let mut face = Face {
            page: Page::Home,
            home: home::Home::new(folder, ctx),
            player: player::Player::new(0),
            movie: None,
            begin: None,
            opening: None,
            offered: false,
            said: None,
            told: String::new(),
            edges: egui::epaint::MarginF32::ZERO,
            mouse: mouse::Mouse::new(),
            chosen: 1.0,
            asked: 0.0,
            fits: 1.0,
        };
        if s.path.is_some() {
            face.opened(ctx, s);
        }
        Some(face)
    }

    /// What the project that is open is called.
    fn name(s: &State) -> String {
        s.path.as_ref().and_then(|p| p.file_stem()).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned())
    }

    fn room(&mut self, ctx: &egui::Context, playing_alone: bool) -> Room {
        let (whole, inside) = (ctx.viewport_rect(), ctx.content_rect());
        // (While the system's clock is away the page stays as it lies.)
        if !playing_alone {
            self.edges = egui::epaint::MarginF32 { left: inside.left() - whole.left(), right: whole.right() - inside.right(), top: inside.top() - whole.top(), bottom: whole.bottom() - inside.bottom() };
        }
        Room { whole, safe: whole - self.edges }
    }

    /// How much larger than the person chose all is drawn in this pass.
    pub fn enlarged(&self, ctx: &egui::Context) -> f32 {
        let now = ctx.zoom_factor();
        if (now - self.asked).abs() < 1e-3 { now / self.chosen } else { 1.0 }
    }

    /// The panels are drawn larger on a phone, for the finger and the eye, from the pass
    /// after this one on; nothing else is, and nowhere else.
    fn scale(&mut self, ctx: &egui::Context) {
        let now = ctx.zoom_factor();
        if (now - self.asked).abs() >= 1e-3 {
            (self.chosen, self.asked) = (now, now);
        }
        // (A tablet with everything drawn half as large again lays its panels as a phone does:
        // larger still is not asked for there.)
        let phone = small::lying(ctx.viewport_rect().size() * now).is_some();
        // (Those of the pass before this one: this one's are not drawn yet.)
        let room = ctx.content_rect().size() - Vec2::splat(8.0);
        self.fits = if phone { small::fitting(small::dialogs(), room, self.fits) } else { 1.0 };
        let wanted = self.chosen * self.fits * if self.page == Page::Edit && phone { small::LARGER } else { 1.0 };
        if (wanted - now).abs() >= 1e-3 {
            ctx.set_zoom_factor(wanted);
            self.asked = wanted;
        }
    }

    /// What came in for a pass, before egui has it: what is done with the mouse on the screen
    /// is a mouse's.
    pub fn hear(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.mouse.hear(ctx, raw);
    }

    /// Over all that was drawn in a pass: a phone's bars and what is chosen from there, the
    /// mouse, and how long a finger is held already.
    pub fn over(&mut self, ctx: &egui::Context, s: &mut State) {
        let panels = self.page == Page::Edit && self.movie.is_none() && self.begin.is_none();
        let whole = ctx.viewport_rect();
        let mut safe = whole - self.edges;
        let mut paints = Paints::OWN;
        if panels && s.small {
            paints = Paints::of_the_panels();
            let room = Room { whole, safe };
            let name = format!("{}{}", Face::name(s), if s.dirty { " \u{2022}" } else { "" });
            if phone::bars(ctx, s, room, &name, &mut self.mouse) {
                self.leave_the_panels(s);
            }
            phone::over(ctx, s, room);
            let unit = phone::unit(ctx);
            safe.min.y += phone::HEADER * unit;
            if safe.width() > safe.height() { safe.max.x -= phone::SIDE * unit } else { safe.max.y -= phone::FOOT * unit }
        } else {
            s.phone.away();
            safe.min.y += HEADER;
        }
        self.mouse.show(ctx, panels.then_some(safe), &paints);
        // (What is drawn or pushed about may stand still meanwhile.)
        system::holds(self.page != Page::Player && s.viewer.drag.is_none());
        if let Some((at, part)) = system::held() {
            mouse::ring(ctx, at, part, paints.on);
        }
    }

    /// This pass of it. False where the panels are to be shown, in what is left of `ui`.
    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut State) -> bool {
        let ctx = ui.ctx().clone();
        small::set_enlarged(self.enlarged(&ctx));
        // Opened with the program, from Files or a mail.
        if let Some(path) = system::opened().pop() {
            self.opening = Some((path, 0));
        }
        self.open(&ctx, s);
        // What was offered back and taken is what it goes on with.
        if std::mem::replace(&mut self.offered, s.recovery.is_some()) && !self.offered && s.dirty {
            self.opened(&ctx, s);
        }
        let alone = self.page == Page::Player && self.player.alone(s) && self.movie.is_none();
        let room = self.room(&ctx, alone);
        let busy = self.movie.as_ref().is_some_and(movie::Movie::going);
        system::immersed(alone);
        system::awake(busy || s.playing.is_some());
        let back = self.back(&ctx, s);
        let page = self.page;
        let go = match page {
            Page::Home => {
                s.playing = None;
                ui.painter().rect_filled(room.whole, 0.0, GROUND);
                self.home.show(ui, room.safe, self.opening.as_ref().map(|o| o.0.as_path()))
            }
            Page::Player => self.player.show(ui, s, room, &Face::name(s), busy),
            Page::Edit => self.over_the_panels(ui, s, room, back),
        };
        // (One page at a time: the editing may have ended in this same pass.)
        let go = go.or((back && page == Page::Player).then_some(Go::Home));
        if back && page == Page::Home {
            system::leave();
        }
        if let Some(go) = go {
            self.go(&ctx, s, go);
        }
        // (After that: a sheet lies over the page from the pass on in which it was asked
        // for, or a second touch right after would still go to what is under it.)
        if let Some(movie) = &mut self.movie {
            if !movie.show(&ctx, s, room, self.home.folder(), &Face::name(s)) {
                self.movie = None;
            }
        }
        if let Some(begin) = &mut self.begin {
            let asked = begin.show(&ctx, room, self.home.folder());
            if begin.gone(&ctx) {
                self.begin = None;
            }
            match asked {
                Some(begin::Asked::Begin(start)) => self.begun(&ctx, s, &start),
                Some(begin::Asked::Rename(old, to)) => self.renamed(s, &old, to),
                None => {}
            }
        }
        // What the program says of itself (that a command cannot be used now, and why).
        if self.told != s.status {
            self.told.clone_from(&s.status);
            if page == Page::Edit && s.small && !self.told.is_empty() && !self.told.starts_with("Frame ") {
                self.tell(self.told.clone());
            }
        }
        self.say(&ctx, room, page == Page::Edit && s.small);
        self.scale(&ctx);
        // (Where it goes to another page the one that was shown stays for this pass.)
        page != Page::Edit
    }

    /// Whether Android's Back (or a mouse's or a keyboard's) leaves the page. What lies
    /// over it goes first: a sheet, a menu, a dialog, which know it as Escape.
    fn back(&mut self, ctx: &egui::Context, s: &mut State) -> bool {
        use egui::{Event, Key};
        let is = |e: &Event, down: bool| matches!(e, Event::Key { key: Key::BrowserBack, pressed, .. } if *pressed == down);
        if !ctx.input(|i| i.events.iter().any(|e| is(e, true) || is(e, false))) {
            return false;
        }
        if self.movie.is_some() || self.begin.is_some() {
            self.movie = self.movie.take().filter(movie::Movie::going);
            if let Some(begin) = &mut self.begin {
                begin.closed = true;
            }
            ctx.input_mut(|i| i.events.retain(|e| !is(e, true) && !is(e, false)));
            return false;
        }
        if ctx.input(|i| i.events.iter().any(|e| is(e, true))) && !egui::Popup::is_any_open(ctx) && s.phone.back() {
            ctx.input_mut(|i| i.events.retain(|e| !is(e, true) && !is(e, false)));
            return false;
        }
        let covered = egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some()) || ctx.text_edit_focused();
        ctx.input_mut(|i| {
            let pressed = i.events.iter().any(|e| is(e, true));
            if covered {
                for e in &mut i.events {
                    if let Event::Key { key: key @ Key::BrowserBack, .. } = e {
                        *key = Key::Escape;
                    }
                }
            } else {
                i.events.retain(|e| !is(e, true) && !is(e, false));
            }
            pressed && !covered
        })
    }

    fn go(&mut self, ctx: &egui::Context, s: &mut State, go: Go) {
        match go {
            Go::Ask => {
                if let Some(path) = rfd::FileDialog::new().set_title("Open a project").add_filter("Wavy-Flo project", &["wavyflo"]).set_directory(self.home.folder()).pick_file() {
                    self.opening = Some((path, 0));
                }
            }
            Go::Open(path) => self.opening = Some((path, 0)),
            Go::New => self.begin = Some(begin::Begin::new(self.home.folder())),
            Go::Rename(path) => self.begin = Some(begin::Begin::rename(path)),
            Go::Duplicate(path) => {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let copy = movie::free_name(path.parent().unwrap_or(self.home.folder()), &name, begin::ENDING);
                // (The newest is the first: a copy is as new as it was made.)
                let made = std::fs::copy(&path, &copy).and_then(|_| std::fs::File::options().write(true).open(&copy)?.set_modified(std::time::SystemTime::now()));
                if let Err(why) = made {
                    self.tell(format!("It could not be copied: {why}"));
                }
                self.home.again();
            }
            Go::Share(path, from) => system::share(&path, from),
            Go::Delete(path) => {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let asked = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Warning).set_title(format!("Delete {name}?")).set_description("The project goes for good. The pictures, sounds and movies it uses stay.").set_buttons(rfd::MessageButtons::OkCancelCustom("Delete".into(), "Cancel".into())).show();
                if matches!(asked, rfd::MessageDialogResult::Ok) || matches!(&asked, rfd::MessageDialogResult::Custom(what) if what == "Delete") {
                    match std::fs::remove_file(&path) {
                        // (The one that is open goes with its file.)
                        Ok(()) if s.path.as_deref() == Some(path.as_path()) => {
                            s.dirty = false;
                            s.new_main();
                        }
                        Ok(()) => {}
                        Err(why) => self.tell(format!("It could not be deleted: {why}")),
                    }
                    self.home.again();
                }
            }
            Go::Home => {
                s.playing = None;
                self.page = Page::Home;
            }
            Go::Edit => {
                s.playing = None;
                (s.viewer.zoom, s.viewer.pan) = (1.0, Vec2::ZERO);
                self.page = Page::Edit;
                self.first_time();
            }
            Go::Movie => {
                s.playing = None;
                self.movie = Some(movie::Movie::new());
            }
            Go::Find => {
                // (Android lets nobody read a folder elsewhere: there the files themselves are
                // chosen, and come here.)
                let dialog = rfd::FileDialog::new().set_directory(self.home.folder());
                let folders: Vec<PathBuf> = if cfg!(target_os = "android") {
                    let mut all: Vec<PathBuf> = dialog.set_title("The missing files").pick_files().unwrap_or_default().iter().filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
                    all.dedup();
                    all
                } else {
                    dialog.set_title("Where the missing files are").pick_folder().into_iter().collect()
                };
                if !folders.is_empty() {
                    let before = self.player.missing;
                    for folder in &folders {
                        self.player.missing = crate::projtools::read_beside(&mut s.scene, folder);
                    }
                    let found = before.saturating_sub(self.player.missing);
                    if found > 0 {
                        s.changes += 1;
                    }
                    self.tell(match (found, self.player.missing) {
                        (0, _) => "None of them is there.".into(),
                        (_, 0) => "All of them were found.".into(),
                        (n, left) => format!("{n} found, {left} still missing."),
                    });
                }
            }
        }
        ctx.request_repaint();
    }

    /// A project begun: it lies in the folder from now on, and is open in the panels.
    fn begun(&mut self, ctx: &egui::Context, s: &mut State, start: &begin::Start) {
        if !s.let_go() {
            return;
        }
        // (Asked about already.)
        s.dirty = false;
        s.new_main();
        (s.scene.width, s.scene.height, s.scene.fps, s.scene.frames) = (start.width, start.height, start.fps, start.frames);
        s.save_to(start.path.clone());
        if s.path.is_none() {
            if let Some(begin) = &mut self.begin {
                begin.fault = Some(s.status.clone());
            }
            return;
        }
        self.begin = None;
        self.opened(ctx, s);
        self.go(ctx, s, Go::Edit);
    }

    fn renamed(&mut self, s: &mut State, old: &Path, to: PathBuf) {
        let Some(begin) = &mut self.begin else { return };
        if let Err(why) = std::fs::rename(old, &to) {
            begin.fault = Some(why.to_string());
            return;
        }
        begin.closed = true;
        if s.path.as_deref() == Some(old) {
            s.path = Some(to);
        }
        self.home.again();
    }

    fn tell(&mut self, what: String) {
        self.said = Some((what, Instant::now(), Duration::ZERO));
    }

    /// Said once, where the panels are seen for the first time: what a finger has for a mouse's
    /// other button and its wheel, which nothing on the screen would tell.
    fn first_time(&mut self) {
        use wavy_script::{settings, V};
        if cfg!(test) || matches!(settings::app_get("touch", "hold"), V::Str(_)) {
            return;
        }
        settings::app_set("touch", "hold", &V::from("told"));
        self.tell("Hold a finger on anything for its menu. Two fingers scroll and zoom. The mouse at the top has clicks, a wheel and keys.".into());
        if let Some((_, _, longer)) = &mut self.said {
            *longer = Duration::from_secs(5);
        }
    }

    /// The project that is to be opened, once its card has been seen to be touched.
    fn open(&mut self, ctx: &egui::Context, s: &mut State) {
        let Some((path, passes)) = &mut self.opening else { return };
        *passes += 1;
        ctx.request_repaint();
        if *passes < 3 && self.page == Page::Home {
            return;
        }
        let path = path.clone();
        self.opening = None;
        // The one that is open already goes on where it was left.
        if s.path.as_deref() == Some(path.as_path()) && s.dirty {
            self.home.left();
            self.page = Page::Player;
            return;
        }
        if !s.let_go() {
            return;
        }
        s.open_noted(path.clone());
        if s.path.as_deref() == Some(path.as_path()) {
            self.opened(ctx, s);
        } else {
            self.tell(s.status.clone());
        }
    }

    /// A project has just been opened: what it reads is looked for beside it, and until its
    /// frame is drawn its picture stands in for that.
    fn opened(&mut self, ctx: &egui::Context, s: &mut State) {
        // (One given back that was never saved lies beside nothing: anywhere in here.)
        let folder = s.path.as_deref().and_then(Path::parent).unwrap_or(self.home.folder()).to_path_buf();
        let missing = crate::projtools::read_beside(&mut s.scene, &folder);
        // (Of a Main with a range to play the rest is not to be seen here.)
        s.scene.frame = s.scene.frame.clamp(f64::from(s.scene.play_first()), f64::from(s.scene.play_last().max(s.scene.play_first())));
        self.player = player::Player::new(missing);
        self.movie = None;
        self.home.left();
        self.page = Page::Player;
        let known = s.path.as_deref().and_then(|p| self.home.picture(p)).cloned();
        s.picture = Some(known.unwrap_or_else(|| ctx.load_texture("frame", egui::ColorImage::filled([1, 1], ground_of(&s.scene)), egui::TextureOptions::LINEAR)));
        s.drawn = None;
        s.live.shown_region = None;
    }

    /// Over the panels: back to the player, and the project saved.
    fn over_the_panels(&mut self, ui: &mut egui::Ui, s: &mut State, room: Room, back: bool) -> Option<Go> {
        let mut go = back.then_some(());
        let (top, foot) = (room.safe.top() - room.whole.top(), room.whole.bottom() - room.safe.bottom());
        if s.small {
            over_and_under(ui, room);
            if back {
                self.leave_the_panels(s);
            }
            return None;
        }
        egui::Panel::top("touch over the panels").exact_size(top + HEADER).frame(egui::Frame::new().fill(GROUND)).show_separator_line(false).show(ui, |ui| {
            let line = room.safe.top() + 24.0;
            let back = look::line(ui.painter(), "Done", look::strong(17.0), TEXT, 100.0);
            let at = Rect::from_min_size(Pos2::new(room.safe.left() + 10.0, line - 22.0), Vec2::new(46.0 + back.size().x, 44.0));
            let r = look::touched(ui, at, "done", "Done editing");
            let ink = if r.is_pointer_button_down_on() { QUIET } else { TEXT };
            look::mark(ui.painter(), Mark::Back, Pos2::new(at.left() + 16.0, line), 22.0, ink);
            ui.painter().galley_with_override_text_color(Pos2::new(at.left() + 30.0, line - back.size().y / 2.0), back, ink);
            if r.clicked() {
                go = Some(());
            }
            let wide = look::word_width(ui.painter(), None, "Save");
            let save = Rect::from_min_size(Pos2::new(room.safe.right() - 16.0 - wide, line - 18.0), Vec2::new(wide, 36.0));
            ui.add_enabled_ui(s.dirty || s.path.is_none(), |ui| {
                if look::word_button(ui, save, None, "Save", false).clicked() {
                    s.save();
                }
            });
            // The mouse and the keys that a finger has not.
            let mouse = Pos2::new(save.left() - 28.0, line);
            if look::mark_button(ui, mouse, Mark::Mouse, 24.0, if self.mouse.on { look::MINT } else { TEXT }, "Mouse and keys").clicked() {
                self.mouse.turn(!self.mouse.on);
            }
            let wide = wide + 50.0;
            let title = format!("{}{}", Face::name(s), if s.dirty { " \u{2022}" } else { "" });
            look::write(ui.painter(), Pos2::new(room.whole.center().x, line), Align2::CENTER_CENTER, look::line(ui.painter(), &title, look::strong(16.0), TEXT, (room.safe.width() - 2.0 * at.width().max(wide) - 60.0).max(40.0)));
        });
        if foot > 0.0 {
            egui::Panel::bottom("touch under the panels").exact_size(foot).frame(egui::Frame::new().fill(GROUND)).show_separator_line(false).show(ui, |_| {});
        }
        if go.is_some() {
            self.leave_the_panels(s);
        }
        None
    }

    fn leave_the_panels(&mut self, s: &mut State) {
        s.playing = None;
        // (What was looked at from close by, or in part, is the panels'.)
        s.viewer.seen = None;
        self.page = if s.path.is_some() || s.dirty { Page::Player } else { Page::Home };
    }

    /// What there is to say; `small`: over a phone's panels.
    fn say(&mut self, ctx: &egui::Context, room: Room, small: bool) {
        let Some((what, since, longer)) = &self.said else { return };
        let (gone, stays) = (since.elapsed(), if small { phone::SAID } else { SAID } + *longer);
        // (Read, it goes with the next touch: something is to be seen where it lies.)
        let read = gone > Duration::from_secs(1) && ctx.input(|i| i.pointer.any_pressed());
        if gone >= stays || read {
            self.said = None;
            return;
        }
        ctx.request_repaint_after(if gone + Duration::from_millis(300) > stays { Duration::from_millis(16) } else { stays - gone - Duration::from_millis(300) });
        let there = ((stays - gone).as_secs_f32() / 0.3).min(1.0);
        let mut painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("touch said")));
        painter.set_opacity(there);
        let unit = if small { phone::unit(ctx) } else { 1.0 };
        let p = if small { Paints::of_the_panels() } else { Paints::OWN };
        let (letters, beside, around, middle) = if small { (14.0, 70.0, Vec2::new(28.0, 18.0), phone::said_at(room, unit)) } else { (16.0, 100.0, Vec2::new(40.0, 26.0), Pos2::new(room.safe.center().x, room.safe.bottom() - 150.0)) };
        let text = look::lines(&painter, what, look::plain(letters * unit), p.text, (room.safe.width() - beside * unit).min(560.0));
        let at = Rect::from_center_size(middle, text.size() + around * unit);
        painter.rect(at, CornerRadius::same(p.round(if small { 13.0 } else { 16.0 } * unit)), p.raised, p.hairline(), egui::StrokeKind::Inside);
        look::write(&painter, at.center(), Align2::CENTER_CENTER, text);
    }
}

/// The room of the bars round a phone's panels, and of what the system has at its edges:
/// what is on them comes when the panels are drawn ([`phone::bars`]).
fn over_and_under(ui: &mut egui::Ui, room: Room) {
    let unit = phone::unit(ui.ctx());
    let (whole, safe) = (room.whole, room.safe);
    let ground = egui::Frame::new().fill(Paints::of_the_panels().ground);
    egui::Panel::top("touch over the panels").exact_size(safe.top() - whole.top() + phone::HEADER * unit).frame(ground).show_separator_line(false).show(ui, |_| {});
    let foot = whole.bottom() - safe.bottom();
    if safe.width() > safe.height() {
        if foot > 0.0 {
            egui::Panel::bottom("touch under the panels").exact_size(foot).frame(ground).show_separator_line(false).show(ui, |_| {});
        }
        let left = safe.left() - whole.left();
        if left > 0.0 {
            egui::Panel::left("touch left of the panels").exact_size(left).resizable(false).frame(ground).show_separator_line(false).show(ui, |_| {});
        }
        egui::Panel::right("touch beside the panels").exact_size(whole.right() - safe.right() + phone::SIDE * unit).resizable(false).frame(ground).show_separator_line(false).show(ui, |_| {});
    } else {
        egui::Panel::bottom("touch under the panels").exact_size(foot + phone::FOOT * unit).frame(ground).show_separator_line(false).show(ui, |_| {});
    }
}

/// What a project's picture is laid on: its background, as an export has it.
fn ground_of(s: &wavy_core::project::Scene) -> Color32 {
    let [r, g, b, a] = s.background.rgba_f();
    let of = |v: f32| (v * a * 255.0).round() as u8;
    Color32::from_rgb(of(r), of(g), of(b))
}
