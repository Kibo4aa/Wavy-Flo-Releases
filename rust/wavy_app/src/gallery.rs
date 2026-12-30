//! View > Snapshot > Snapshot Gallery: the snapshots taken (snapshots.rs), the oldest first,
//! small in a row, and the one picked large over it. Up to four stand side by side to be
//! compared, two of them also one over the other, parted by a line dragged across. From here
//! one is copied, saved elsewhere, shown in its folder, or put against the frame as it is now
//! in the viewer.
//!
//! The pictures are read beside the window, each at exactly the size it is shown in: those
//! shown large first, then the small ones in sight. A folder of hundreds opens as fast as one
//! of three.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use eframe::egui::{self, Align2, Color32, ColorImage, Event, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Vec2};
use wavy_core::edit;

use crate::app::State;
use crate::modal::ShowModal as _;
use crate::snapshots::{Kept, Source};
use crate::theme;

/// A small picture's room, the most compared, and what is left between those.
const SMALL: Vec2 = Vec2::new(128.0, 72.0);
const MOST: usize = 4;
const GAP: f32 = 6.0;

/// A picture as it was last read.
#[derive(Default)]
enum Picture {
    #[default]
    None,
    /// For a room of so many pixels.
    Read(TextureHandle, [usize; 2]),
    Unreadable,
}

impl Picture {
    fn texture(&self) -> Option<&TextureHandle> {
        if let Picture::Read(texture, _) = self { Some(texture) } else { None }
    }

    /// Whether it is still to be read for such a room.
    fn lacks(&self, room: [usize; 2]) -> bool {
        match self {
            Picture::None => true,
            Picture::Read(_, made) => *made != room,
            Picture::Unreadable => false,
        }
    }
}

struct Shot {
    kept: Kept,
    /// The time it was taken at in the Main; the whole name of another project's.
    label: String,
    small: Picture,
    large: Picture,
    /// Its own size, once it was read.
    size: Option<[usize; 2]>,
}

/// A picture to be read: which one, whether large, and the room it is for.
#[derive(Clone, Copy, PartialEq)]
struct Wish {
    shot: usize,
    large: bool,
    room: [usize; 2],
}

struct Read {
    wish: Wish,
    picture: Option<(ColorImage, [usize; 2])>,
}

/// What the readers are to read, written anew each frame: what has gone out of sight before
/// its turn is not read.
#[derive(Default)]
struct Wanted {
    next: Vec<(Wish, Source)>,
    doing: Vec<Wish>,
    over: bool,
}

/// Two threads that read, gone with what holds them.
struct Readers {
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    told: Receiver<Read>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Readers {
    fn new(ctx: &egui::Context) -> Readers {
        let wanted: Arc<(Mutex<Wanted>, Condvar)> = Arc::default();
        let (tell, told) = channel();
        for _ in 0..2 {
            let (wanted, tell, ctx) = (wanted.clone(), tell.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut w = held(&wanted.0);
                loop {
                    if w.over {
                        return;
                    }
                    if w.next.is_empty() {
                        w = wanted.1.wait(w).unwrap_or_else(PoisonError::into_inner);
                        continue;
                    }
                    let (wish, source) = w.next.remove(0);
                    w.doing.push(wish);
                    drop(w);
                    let picture = source.bytes().and_then(|bytes| picture(&bytes, wish.room));
                    w = held(&wanted.0);
                    w.doing.retain(|d| *d != wish);
                    if tell.send(Read { wish, picture }).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Readers { wanted, told }
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        held(&self.wanted.0).over = true;
        self.wanted.1.notify_all();
    }
}

/// How large a picture of this size is in a room of so many pixels: whole, and no larger than
/// it is itself.
fn fit(own: [usize; 2], room: [usize; 2]) -> [usize; 2] {
    let by = (room[0] as f64 / own[0].max(1) as f64).min(room[1] as f64 / own[1].max(1) as f64).min(1.0);
    own.map(|n| ((n as f64 * by).round() as usize).max(1))
}

/// A picture file's pixels as they fit in `room`, and its own size.
fn picture(bytes: &[u8], room: [usize; 2]) -> Option<(ColorImage, [usize; 2])> {
    let mut read = image::load_from_memory(bytes).ok()?.to_rgba8();
    let own = [read.width() as usize, read.height() as usize];
    // (Multiplied by the alpha before it is made smaller, or what is clear would colour the edges.)
    for p in read.pixels_mut().filter(|p| p.0[3] < 255) {
        let a = u32::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    let to = fit(own, room);
    if to != own {
        read = image::imageops::resize(&read, to[0] as u32, to[1] as u32, image::imageops::FilterType::CatmullRom);
        // (That filter may leave a colour a little over its alpha.)
        for p in read.pixels_mut().filter(|p| p.0[3] < 255) {
            let a = p.0[3];
            for c in &mut p.0[..3] {
                *c = (*c).min(a);
            }
        }
    }
    Some((ColorImage::from_rgba_premultiplied(to, read.as_raw()), own))
}

/// The gallery, while it is open.
#[derive(Default)]
pub struct Gallery {
    shots: Vec<Shot>,
    /// Those shown large, the one picked last at the end.
    chosen: Vec<usize>,
    /// A click adds to those shown, as it does with Ctrl.
    compare: bool,
    /// Two one over the other, and where the line that parts them is.
    wipe: bool,
    line: f32,
    readers: Option<Readers>,
    /// The one picked is brought into sight.
    bring: bool,
    /// The small ones in sight, and the pixels each large one has.
    seen: Vec<usize>,
    room: [usize; 2],
    /// How high the buttons under them are.
    foot: f32,
    /// Opened while a snapshot was still being written: looked again once it is.
    early: bool,
}

/// The menu's: the gallery at the newest.
pub fn open(s: &mut State) {
    let project = s.path.as_ref().and_then(|p| p.file_stem()).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned());
    let shots: Vec<Shot> = crate::snapshots::all(s).into_iter().map(|kept| Shot { label: label(&kept.name, &project), kept, small: Picture::None, large: Picture::None, size: None }).collect();
    let chosen = shots.len().checked_sub(1).into_iter().collect();
    s.gallery = Some(Gallery { shots, chosen, line: 0.5, bring: true, foot: 26.0, early: !s.snapshots_saving.is_empty(), ..Gallery::default() });
}

/// The time a snapshot was named by, "00:00:01:15", and what tells it from others of that time.
fn time_of(name: &str) -> Option<(String, &str)> {
    let at = name.rfind(" (").filter(|&at| name[at + 2..].strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok()));
    let (first, again) = name.split_at(at.unwrap_or(name.len()));
    let parts: Vec<&str> = first.rsplit(' ').next()?.split('-').collect();
    (parts.len() == 4 && parts.iter().all(|p| p.len() >= 2 && p.bytes().all(|c| c.is_ascii_digit()))).then(|| (parts.join(":"), again))
}

/// What a snapshot is called here: its time where there is nothing but that after the
/// project's own name, else its whole name.
fn label(name: &str, project: &str) -> String {
    match (time_of(name), name.strip_prefix(project)) {
        (Some((time, again)), Some(rest)) if rest.trim_start().len() == time.len() + again.len() => format!("{time}{again}"),
        _ => name.to_string(),
    }
}

/// The rooms of `n` pictures as wide to as high as `aspect`, as large as they get in `within`.
fn rooms(within: Rect, n: usize, aspect: f32) -> Vec<Rect> {
    let room = |across: usize| {
        let down = n.div_ceil(across);
        Vec2::new((within.width() - GAP * (across - 1) as f32) / across as f32, (within.height() - GAP * (down - 1) as f32) / down as f32)
    };
    let wide = |r: Vec2| r.x.min(r.y * aspect);
    // (Beside each other, where they are not clearly larger one under the other.)
    let across = (1..=n.max(1)).rev().reduce(|best, fewer| if wide(room(fewer)) > wide(room(best)) * 1.15 { fewer } else { best }).unwrap_or(1);
    let size = room(across);
    (0..n).map(|i| Rect::from_min_size(within.min + Vec2::new((i % across) as f32 * (size.x + GAP), (i / across) as f32 * (size.y + GAP)), size)).collect()
}

/// What was asked for in a frame.
enum Ask {
    Copy,
    SaveAs,
    Reveal,
    GoTo,
    InViewer,
}

impl Gallery {
    /// The one that was picked last: what is done, is done with it.
    fn last(&self) -> Option<&Shot> {
        self.chosen.last().and_then(|&i| self.shots.get(i))
    }

    /// A small picture pressed: shown alone, or added to and taken from those shown.
    fn pick(&mut self, i: usize, add: bool) {
        if !add {
            self.chosen = vec![i];
        } else if let Some(at) = self.chosen.iter().position(|&c| c == i) {
            if self.chosen.len() > 1 {
                self.chosen.remove(at);
            }
        } else {
            self.chosen.push(i);
            if self.chosen.len() > MOST {
                self.chosen.remove(0);
            }
        }
        self.bring = true;
    }

    /// The arrows: from the one picked last to the next that is not shown yet.
    fn step(&mut self, by: i32) {
        let Some(last) = self.chosen.last().copied() else { return };
        let mut to = last as i32 + by;
        while usize::try_from(to).is_ok_and(|t| self.chosen.contains(&t)) {
            to += by.signum();
        }
        if let Some(to) = usize::try_from(to).ok().filter(|&t| t < self.shots.len()) {
            self.chosen.pop();
            self.chosen.push(to);
            self.bring = true;
        }
    }

    fn set_compare(&mut self, on: bool) {
        self.compare = on;
        if let Some(&i) = self.chosen.last() {
            if !on {
                (self.chosen, self.wipe) = (vec![i], false);
            } else if self.chosen.len() == 1 && self.shots.len() > 1 {
                // The one before it, to begin with.
                self.chosen.insert(0, if i > 0 { i - 1 } else { 1 });
            }
        }
    }

    /// What was read since, taken in.
    fn take_in(&mut self, ctx: &egui::Context) {
        let Some(readers) = &self.readers else { return };
        let _still = held(&readers.wanted.0);
        for Read { wish, picture } in readers.told.try_iter() {
            let shot = &mut self.shots[wish.shot];
            let read = match picture {
                Some((picture, own)) => {
                    shot.size = Some(own);
                    Picture::Read(ctx.load_texture(format!("snapshot {}", shot.kept.name), picture, egui::TextureOptions::LINEAR), wish.room)
                }
                None => Picture::Unreadable,
            };
            *(if wish.large { &mut shot.large } else { &mut shot.small }) = read;
        }
    }

    /// What is to be read for what is in sight now, and next to it; the large ones out of
    /// sight are let go.
    fn ask(&mut self, ctx: &egui::Context) {
        let mut large = self.chosen.clone();
        large.reverse();
        if let [one] = large[..] {
            large.extend([one + 1, one.wrapping_sub(1)].into_iter().filter(|&i| i < self.shots.len()));
        }
        for (i, shot) in self.shots.iter_mut().enumerate() {
            if !large.contains(&i) && matches!(shot.large, Picture::Read(..)) {
                shot.large = Picture::None;
            }
        }
        let small = (SMALL * ctx.pixels_per_point()).round();
        let small = [small.x as usize, small.y as usize];
        let wishes = large.iter().map(|&shot| Wish { shot, large: true, room: self.room }).chain(self.seen.iter().map(|&shot| Wish { shot, large: false, room: small }));
        let readers = self.readers.get_or_insert_with(|| Readers::new(ctx));
        let mut wanted = held(&readers.wanted.0);
        let next: Vec<(Wish, Source)> = wishes
            .filter(|w| {
                let shot = &self.shots[w.shot];
                (if w.large { &shot.large } else { &shot.small }).lacks(w.room) && !wanted.doing.contains(w)
            })
            .map(|w| (w, self.shots[w.shot].kept.source.clone()))
            .collect();
        if !next.is_empty() {
            readers.wanted.1.notify_all();
        }
        wanted.next = next;
    }

    /// The pictures shown, in `within`.
    fn large(&mut self, ui: &mut egui::Ui, within: Rect, checker: egui::TextureId) {
        let painter = ui.painter().with_clip_rect(within);
        painter.rect_filled(within, 0.0, theme::two(0x121212, 0x232323));
        // (In the order they were taken, whichever was picked first.)
        let mut shown = self.chosen.clone();
        shown.sort_unstable();
        let scale = ui.ctx().pixels_per_point();
        let first = shown.iter().find_map(|&i| self.shots[i].size).unwrap_or([16, 9]);
        let wipe = self.wipe && shown.len() == 2;
        let rooms = if wipe { vec![within; 2] } else { rooms(within, shown.len(), first[0] as f32 / first[1].max(1) as f32) };
        let Some(room) = rooms.first() else { return };
        self.room = [(room.width() * scale) as usize, (room.height() * scale) as usize];
        let place = |room: Rect, own: [usize; 2]| {
            let [w, h] = fit(own, self.room);
            let size = Vec2::new(w as f32, h as f32) / scale;
            let corner = (room.center() - size / 2.0).to_vec2() * scale;
            Rect::from_min_size((corner.round() / scale).to_pos2(), size)
        };
        let paint = |clip: Rect, room: Rect, i: usize| -> Option<Rect> {
            let painter = painter.with_clip_rect(clip.intersect(within));
            let shot = &self.shots[i];
            let Some((texture, own)) = shot.large.texture().or(shot.small.texture()).zip(shot.size) else {
                if matches!(shot.large, Picture::Unreadable) {
                    painter.text(room.center(), Align2::CENTER_CENTER, "This picture cannot be read.", FontId::proportional(12.0), theme::QUIET());
                }
                return None;
            };
            let at = place(room, own);
            painter.image(checker, at, Rect::from_min_size(Pos2::ZERO, at.size() / 20.0), Color32::WHITE);
            painter.image(texture.id(), at, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            Some(at)
        };
        let label = |at: Pos2, side: Align2, i: usize| {
            let shot = &self.shots[i];
            let words = painter.layout_no_wrap(format!("{}  \u{b7}  {}", shot.label, ago(shot.kept.taken)), FontId::proportional(11.0), Color32::from_gray(235));
            let r = side.anchor_size(at, words.size() + Vec2::new(12.0, 6.0));
            painter.rect_filled(r, 3.0, Color32::from_black_alpha(170));
            painter.galley(r.min + Vec2::new(6.0, 3.0), words, Color32::from_gray(235));
        };

        if wipe {
            let (a, b) = (shown[0], shown[1]);
            let at = place(within, first);
            let r = ui.interact(within, ui.scope_id().with("wipe"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            if let Some(p) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on()) {
                self.line = ((p.x - at.left()) / at.width().max(1.0)).clamp(0.0, 1.0);
            }
            let x = at.left() + at.width() * self.line;
            paint(Rect::from_min_max(within.min, Pos2::new(x, within.bottom())), within, a);
            paint(Rect::from_min_max(Pos2::new(x, within.top()), within.max), within, b);
            painter.line_segment([Pos2::new(x, at.top()), Pos2::new(x, at.bottom())], Stroke::new(1.0, Color32::WHITE));
            painter.circle_filled(Pos2::new(x, at.center().y), 4.0, Color32::WHITE);
            label(at.left_bottom() + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, a);
            label(at.right_bottom() + Vec2::new(-6.0, -6.0), Align2::RIGHT_BOTTOM, b);
            return;
        }
        let mut picked = None;
        for (&i, &room) in shown.iter().zip(&rooms) {
            let Some(at) = paint(room, room, i).filter(|_| shown.len() > 1) else { continue };
            label(at.left_bottom() + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, i);
            if self.chosen.last() == Some(&i) {
                painter.rect_stroke(at, 0.0, Stroke::new(1.0, theme::accent()), StrokeKind::Outside);
            }
            if ui.interact(at, ui.scope_id().with(("large", i)), Sense::click()).on_hover_text("Copy, Save As and the rest are done with the one picked").clicked() {
                picked = Some(i);
            }
        }
        if let Some(i) = picked {
            self.chosen.retain(|&c| c != i);
            self.chosen.push(i);
            self.bring = true;
        }
    }

    /// The small ones in their row.
    fn small(&mut self, ui: &mut egui::Ui) {
        let mut picked = None;
        let bring = std::mem::take(&mut self.bring);
        self.seen.clear();
        // (A wheel that turns one way only goes along the row.)
        ui.style_mut().always_scroll_the_only_direction = true;
        egui::ScrollArea::horizontal().id_salt("snapshots").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for i in 0..self.shots.len() {
                    let (cell, r) = ui.allocate_exact_size(SMALL + Vec2::new(4.0, 20.0), Sense::click());
                    let (on, last) = (self.chosen.contains(&i), self.chosen.last() == Some(&i));
                    if bring && last {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        picked = Some((i, ui.input(|i| i.modifiers.command || i.modifiers.shift)));
                    }
                    if !ui.is_rect_visible(cell) {
                        continue;
                    }
                    self.seen.push(i);
                    let shot = &self.shots[i];
                    let room = Rect::from_min_size(cell.min + Vec2::splat(2.0), SMALL);
                    let painter = ui.painter();
                    painter.rect_filled(room, 1.0, theme::two(0x121212, 0x232323));
                    match &shot.small {
                        Picture::Read(texture, _) => {
                            let at = Rect::from_center_size(room.center(), texture.size_vec2() / ui.ctx().pixels_per_point());
                            painter.with_clip_rect(room.intersect(ui.clip_rect())).image(texture.id(), at, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                        }
                        Picture::Unreadable => {
                            painter.text(room.center(), Align2::CENTER_CENTER, "\u{00d7}", FontId::proportional(14.0), theme::QUIET());
                        }
                        Picture::None => {}
                    }
                    if on || r.hovered() {
                        painter.rect_stroke(room, 1.0, Stroke::new(if last { 2.0 } else { 1.0 }, if on { theme::accent() } else { theme::QUIET() }), StrokeKind::Outside);
                    }
                    let ink = if on { theme::TEXT() } else { theme::QUIET() };
                    let words = painter.layout_no_wrap(shot.label.clone(), FontId::proportional(10.5), ink);
                    let words_at = Pos2::new((room.center().x - words.size().x / 2.0).max(room.left()), room.bottom() + 3.0);
                    let under = Rect::from_min_max(room.left_bottom(), cell.max);
                    painter.with_clip_rect(under.intersect(ui.clip_rect())).galley(words_at, words, ink);
                    r.on_hover_ui(|ui| {
                        ui.label(&shot.kept.name);
                        ui.label(egui::RichText::new(told(shot)).size(11.0).color(theme::QUIET()));
                    });
                }
            });
        });
        if let Some((i, add)) = picked {
            self.pick(i, add || self.compare);
        }
    }

    /// What is done with those shown: the comparing at the left, then what the one picked is for.
    fn foot(&mut self, ui: &mut egui::Ui, asks: &mut Vec<Ask>) {
        let row = ui.horizontal_wrapped(|ui| {
            let (several, two) = (self.chosen.len() > 1, self.chosen.len() == 2);
            let compare = egui::Button::new("Compare").selected(several || self.compare);
            if ui.add_enabled(self.shots.len() > 1, compare).on_hover_text("Up to four side by side: click those to compare, or click with Ctrl at any time").clicked() {
                self.set_compare(!(several || self.compare));
            }
            let wipe = egui::Button::new("Wipe").selected(two && self.wipe);
            if ui.add_enabled(two, wipe).on_hover_text("One over the other, parted by a line: drag it across").on_disabled_hover_text("With two compared: one over the other, parted by a line").clicked() {
                self.wipe = !self.wipe;
            }
            ui.separator();
            let Some(last) = self.last() else { return };
            let (timed, file) = (time_of(&last.kept.name).is_some(), matches!(last.kept.source, Source::File(_)));
            let mut button = |text: &str, enabled: bool, tip: &str, ask: Ask| {
                if ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(tip).clicked() {
                    asks.push(ask);
                }
            };
            button("Compare in Viewer", true, "The snapshot left of a line across the viewer, its frame as it is now right of it \u{b7} Ctrl+F5 ends it, F5 holds the snapshot up", Ask::InViewer);
            button("Go to Its Frame", timed, "The playhead where the snapshot was taken", Ask::GoTo);
            button("Copy", true, "The picture to the clipboard \u{b7} Ctrl+C", Ask::Copy);
            button("Save As\u{2026}", true, "The picture as a PNG or a JPEG of its own", Ask::SaveAs);
            button(crate::effecteditor::SHOW, file, "The file in the project's Snapshots folder", Ask::Reveal);
            ui.add_space(6.0);
            ui.label(egui::RichText::new(told(last)).size(11.0).color(theme::QUIET()));
        });
        let tall = row.response.rect.height();
        if (tall - self.foot).abs() > 0.5 {
            self.foot = tall;
            ui.ctx().request_discard("the gallery's buttons in as many rows as they need");
        }
    }

    /// What was asked done with the one picked: whether the gallery stays.
    fn act(&self, ctx: &egui::Context, s: &mut State, ask: Ask) -> bool {
        let Some(Shot { kept, .. }) = self.last() else { return true };
        let frame = time_of(&kept.name).and_then(|(time, _)| edit::typed_frame(&time, s.scene.fps, s.scene.frame.round()));
        match ask {
            Ask::Copy => match kept.source.bytes().and_then(|b| image::load_from_memory(&b).ok()).map(|p| p.to_rgba8()) {
                Some(picture) => {
                    let size = [picture.width() as usize, picture.height() as usize];
                    // Its bytes as they are: the clipboard holds straight colour.
                    ctx.copy_image(ColorImage::from_rgba_premultiplied(size, picture.as_raw()));
                    s.status = format!("{} is on the clipboard ({} \u{00d7} {}).", kept.name, size[0], size[1]);
                }
                None => s.status = format!("{} cannot be read.", kept.name),
            },
            Ask::SaveAs => {
                let dialog = rfd::FileDialog::new().set_title("Save Snapshot As").set_file_name(format!("{}.png", kept.name)).add_filter("PNG", &["png"]).add_filter("JPEG", &["jpg", "jpeg"]);
                if let Some(to) = dialog.save_file() {
                    s.status = match save_as(&kept.source, &to) {
                        Ok(to) => format!("Saved {}", to.display()),
                        Err(why) => format!("The snapshot could not be saved: {why}"),
                    };
                }
            }
            Ask::Reveal => {
                if let Source::File(path) = &kept.source {
                    wavy_script::places::reveal(path);
                }
            }
            Ask::GoTo => {
                if let Some(to) = frame {
                    s.go_to(to);
                }
                return false;
            }
            Ask::InViewer => {
                let most = ctx.input(|i| i.max_texture_side).min(4096);
                let Some((picture, _)) = kept.source.bytes().and_then(|b| picture(&b, [most; 2])) else {
                    s.status = format!("{} cannot be read.", kept.name);
                    return true;
                };
                s.viewer.shows.snapshot = Some(ctx.load_texture("snapshot", picture, egui::TextureOptions::LINEAR));
                if let Some(to) = frame {
                    s.go_to(to);
                }
                crate::viewbar::set_comparing(s, true);
                s.status = "The snapshot is left of the line, the frame as it is now right of it. Ctrl+F5 ends the comparison.".into();
                return false;
            }
        }
        true
    }
}

/// How large it is and when it was taken, in words.
fn told(shot: &Shot) -> String {
    let size = shot.size.map_or(String::new(), |[w, h]| format!("{w} \u{00d7} {h}  \u{b7}  "));
    let kept = if matches!(shot.kept.source, Source::Held(_)) { "  \u{b7}  held until the program closes" } else { "" };
    format!("{size}{}{kept}", ago(shot.kept.taken))
}

/// How long ago that was.
fn ago(then: SystemTime) -> String {
    let seconds = then.elapsed().map_or(0, |e| e.as_secs());
    let some = |n: u64, of: &str| format!("{n} {of}{} ago", if n == 1 { "" } else { "s" });
    match seconds {
        0..=59 => "just now".into(),
        60..=3599 => some(seconds / 60, "minute"),
        3600..=86_399 => some(seconds / 3600, "hour"),
        _ => some(seconds / 86_400, "day"),
    }
}

/// The picture written to `to`: a JPEG by its ending -- over black where it is clear -- else
/// the PNG as it is.
fn save_as(source: &Source, to: &Path) -> Result<PathBuf, String> {
    let bytes = source.bytes().ok_or("it is no longer there")?;
    let ending = to.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !["jpg", "jpeg"].contains(&ending.as_str()) {
        // (A name may have points of its own: the ending is put after them.)
        let to = if ending == "png" { to.to_path_buf() } else { PathBuf::from(format!("{}.png", to.display())) };
        return std::fs::write(&to, bytes).map(|_| to).map_err(|e| e.to_string());
    }
    let picture = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.to_rgba8();
    let over = image::RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|c| ((u32::from(c) * u32::from(a) + 127) / 255) as u8))
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&over).map_err(|e| e.to_string())?;
    std::fs::write(to, out).map(|_| to.to_path_buf()).map_err(|e| e.to_string())
}

/// The gallery, each frame, while it is open.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if s.gallery.as_ref().is_some_and(|g| g.early) && s.snapshots_saving.is_empty() {
        open(s);
    }
    let Some(mut g) = s.gallery.take() else { return };
    g.take_in(ctx);
    let mut asks: Vec<Ask> = Vec::new();
    let (mut by, mut end, mut escape) = (0, None, false);
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            match e {
                Event::Copy => asks.push(Ask::Copy),
                Event::Key { key: Key::ArrowLeft, pressed: true, .. } => by -= 1,
                Event::Key { key: Key::ArrowRight, pressed: true, .. } => by += 1,
                Event::Key { key: Key::Home, pressed: true, .. } => end = Some(0),
                Event::Key { key: Key::End, pressed: true, .. } => end = Some(usize::MAX),
                Event::Key { key: Key::Escape, pressed: true, .. } => escape = true,
                _ => return true,
            }
            false
        });
    });
    if by != 0 {
        g.step(by);
    }
    if let Some(end) = end.filter(|_| !g.shots.is_empty()) {
        g.pick(end.min(g.shots.len() - 1), false);
    }

    let screen = ctx.content_rect();
    let size = Vec2::new((screen.width() * 0.86).min(1500.0), (screen.height() * 0.86).min(980.0));
    let checker = crate::preview::checker(ctx, s);
    let mut open = true;
    egui::Window::new("Snapshot Gallery").open(&mut open).collapsible(false).resizable(false).fixed_size(size).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show_modal(ctx, |ui| {
        let within = ui.available_rect_before_wrap();
        ui.set_min_size(within.size());
        if g.shots.is_empty() {
            let say = |down: f32, words: &str, size: f32, ink: Color32| ui.painter().text(within.center() + Vec2::new(0.0, down), Align2::CENTER_CENTER, words, FontId::proportional(size), ink);
            say(-10.0, "No snapshots yet", 14.0, theme::TEXT());
            say(12.0, "Shift+F5, or the camera under the viewer, takes one of the frame shown there.", 11.5, theme::QUIET());
            return;
        }
        let between = ui.spacing().item_spacing.y;
        let below = SMALL.y + 20.0 + ui.spacing().scroll.allocated_width() + g.foot + 3.0 * between;
        let large = Rect::from_min_size(within.min, Vec2::new(within.width(), (within.height() - below).max(60.0)));
        ui.allocate_rect(large, Sense::hover());
        g.large(ui, large, checker);
        g.small(ui);
        g.foot(ui, &mut asks);
    });
    g.ask(ctx);

    let mut stays = open && !escape;
    for ask in asks {
        stays &= g.act(ctx, s, ask);
    }
    if stays {
        s.gallery = Some(g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::Modifiers;

    fn a_file(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("wavy-gallery-{}-{name}", std::process::id()));
        std::fs::create_dir_all(folder.join("Snapshots")).unwrap();
        folder.join("My MV.wavyflo")
    }

    /// A project with snapshots of one colour each, taken a minute apart.
    fn taken(file: &Path, colours: &[[u8; 4]]) -> State {
        for (i, colour) in colours.iter().enumerate() {
            let picture = image::RgbaImage::from_pixel(320, 180, image::Rgba(*colour));
            let to = file.with_file_name("Snapshots").join(format!("My MV 00-00-0{}-15.png", i + 1));
            picture.save(&to).unwrap();
            let when = SystemTime::now() - std::time::Duration::from_secs(60 * (colours.len() - i) as u64 + 5);
            std::fs::File::options().append(true).open(&to).unwrap().set_modified(when).unwrap();
        }
        let mut s = State::for_tests();
        s.change(|scene| (scene.width, scene.height, scene.fps, scene.frames) = (320, 180, 30, 300));
        s.path = Some(file.to_path_buf());
        s
    }

    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    fn turn(bench: &mut Bench, s: &mut State, events: Vec<Event>) {
        bench.frame(events, |ui| frame(ui.ctx(), s));
    }

    /// Frames until everything in sight was read.
    fn read(bench: &mut Bench, s: &mut State) {
        let began = std::time::Instant::now();
        loop {
            turn(bench, s, vec![]);
            let g = s.gallery.as_ref().expect("it is open");
            let done = g.chosen.iter().all(|&i| !g.shots[i].large.lacks(g.room)) && !g.seen.is_empty() && g.seen.iter().all(|&i| g.shots[i].small.texture().is_some());
            if done {
                return;
            }
            assert!(began.elapsed().as_secs() < 20, "nothing is read");
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }

    fn window() -> Bench {
        let mut bench = Bench::new();
        bench.size = Vec2::new(900.0, 600.0);
        bench
    }

    fn chosen(s: &State) -> &[usize] {
        &s.gallery.as_ref().expect("it is open").chosen
    }

    #[test]
    fn it_opens_at_the_newest_and_goes_through_them() {
        let file = a_file("through");
        let mut s = taken(&file, &[[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
        let mut bench = window();
        open(&mut s);
        read(&mut bench, &mut s);
        assert_eq!(chosen(&s), [2]);
        let g = s.gallery.as_ref().unwrap();
        assert_eq!(g.shots.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["00:00:01:15", "00:00:02:15", "00:00:03:15"]);
        assert_eq!((g.shots[2].size, told(&g.shots[1])), (Some([320, 180]), "320 \u{00d7} 180  \u{b7}  2 minutes ago".to_string()));
        assert!(g.shots[1].large.texture().is_some() && g.shots[0].large.texture().is_none(), "the next one is ready, no others");

        turn(&mut bench, &mut s, key(Key::ArrowRight));
        assert_eq!(chosen(&s), [2], "there is none after it");
        turn(&mut bench, &mut s, key(Key::ArrowLeft));
        turn(&mut bench, &mut s, key(Key::ArrowLeft));
        assert_eq!(chosen(&s), [0]);
        turn(&mut bench, &mut s, key(Key::End));
        assert_eq!(chosen(&s), [2]);
        turn(&mut bench, &mut s, key(Key::Escape));
        assert!(s.gallery.is_none());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn up_to_four_are_compared() {
        let file = a_file("compared");
        let mut s = taken(&file, &[[200, 0, 0, 255]; 6]);
        open(&mut s);
        let g = s.gallery.as_mut().unwrap();
        g.set_compare(true);
        assert_eq!(g.chosen, [4, 5], "with the one before it");
        g.step(-1);
        assert_eq!(g.chosen, [4, 3], "over the one that is there already");
        g.pick(0, true);
        g.pick(1, true);
        g.pick(2, true);
        assert_eq!(g.chosen, [3, 0, 1, 2]);
        g.pick(0, true);
        assert_eq!(g.chosen, [3, 1, 2]);
        let mut bench = window();
        read(&mut bench, &mut s);
        let g = s.gallery.as_mut().unwrap();
        g.set_compare(false);
        assert_eq!(g.chosen, [2]);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn the_line_between_two_is_dragged() {
        let file = a_file("line");
        let mut s = taken(&file, &[[200, 0, 0, 255], [0, 0, 200, 255]]);
        open(&mut s);
        let g = s.gallery.as_mut().unwrap();
        g.set_compare(true);
        g.wipe = true;
        let mut bench = window();
        read(&mut bench, &mut s);
        // (A picture of 320 points in the middle of the window.)
        for events in [vec![moved(450.0, 250.0)], vec![button(450.0, 250.0, true)], vec![moved(530.0, 250.0)], vec![button(530.0, 250.0, false)]] {
            turn(&mut bench, &mut s, events);
        }
        let line = s.gallery.as_ref().unwrap().line;
        assert!((line - 0.75).abs() < 0.01, "{line}");
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn one_is_put_against_its_frame() {
        let file = a_file("against");
        let mut s = taken(&file, &[[255, 0, 0, 255], [0, 255, 0, 255]]);
        let mut bench = window();
        open(&mut s);
        read(&mut bench, &mut s);
        let ctx = bench.ctx.clone();
        let g = s.gallery.take().unwrap();
        assert!(!g.act(&ctx, &mut s, Ask::InViewer), "the viewer is what is looked at now");
        assert_eq!((s.scene.frame, s.viewer.shows.comparing, s.viewer.shows.snapshot.is_some()), (75.0, true, true));
        s.scene.frame = 0.0;
        assert!(!g.act(&ctx, &mut s, Ask::GoTo));
        assert_eq!(s.scene.frame, 75.0);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn one_is_saved_as_it_is_or_as_a_jpeg() {
        let file = a_file("saved");
        let s = taken(&file, &[[200, 100, 50, 128]]);
        let source = crate::snapshots::all(&s).remove(0).source;
        let to = |name: &str| file.with_file_name(name);
        assert_eq!(save_as(&source, &to("Take 1.5")).unwrap(), to("Take 1.5.png"), "the name's own point is not an ending");
        assert_eq!(std::fs::read(to("Take 1.5.png")).unwrap(), source.bytes().unwrap());
        let jpeg = image::open(save_as(&source, &to("shown.JPG")).unwrap()).unwrap().to_rgb8();
        let p = jpeg.get_pixel(100, 100).0;
        assert!(p.iter().zip([100, 50, 25]).all(|(a, b)| a.abs_diff(b) <= 3), "over black where it is clear: {p:?}");
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn its_rooms_are_as_large_as_they_get() {
        let within = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(1200.0, 700.0));
        for (n, across, down) in [(1, 1, 1), (2, 2, 1), (3, 2, 2), (4, 2, 2)] {
            let rooms = rooms(within, n, 16.0 / 9.0);
            assert_eq!(rooms.len(), n);
            let size = Vec2::new((1200.0 - GAP * (across - 1) as f32) / across as f32, (700.0 - GAP * (down - 1) as f32) / down as f32);
            for (i, r) in rooms.iter().enumerate() {
                assert!((r.size() - size).length() < 0.01 && within.expand(0.1).contains_rect(*r), "{n}: {r:?}");
                assert!(rooms[..i].iter().all(|o| !o.shrink(0.1).intersects(*r)), "{n}");
            }
        }
        // Pictures higher than wide stand beside each other.
        assert!(rooms(within, 4, 9.0 / 16.0).iter().all(|r| r.top() == within.top()));
        assert_eq!((fit([1920, 1080], [960, 700]), fit([320, 180], [960, 700]), fit([1080, 1920], [960, 960])), ([960, 540], [320, 180], [540, 960]));
    }

    #[test]
    fn a_snapshot_is_called_by_its_time() {
        assert_eq!(time_of("My MV 00-01-02-03 (12)"), Some(("00:01:02:03".to_string(), " (12)")));
        assert_eq!((time_of("My MV"), time_of("My MV (2)"), time_of("2026-12-29"), time_of("")), (None, None, None, None));
        for (name, called) in [("My MV 00-01-02-03", "00:01:02:03"), ("My MV 00-01-02-03 (2)", "00:01:02:03 (2)"), ("My MV final 00-01-02-03", "My MV final 00-01-02-03"), ("logo", "logo")] {
            assert_eq!(label(name, "My MV"), called);
        }
    }

    /// A picture that is partly clear keeps its colours when it is made smaller.
    #[test]
    fn a_smaller_picture_has_no_dark_edges() {
        let half = image::RgbaImage::from_fn(200, 100, |x, _| image::Rgba(if x < 101 { [255, 255, 255, 255] } else { [0, 0, 0, 0] }));
        let mut png = Vec::new();
        half.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (small, own) = picture(&png, [50, 50]).unwrap();
        assert_eq!((small.size, own), ([50, 25], [200, 100]));
        assert!(small.pixels.iter().all(|p| p.r().abs_diff(p.a()) <= 1), "white, however clear");
    }
}
