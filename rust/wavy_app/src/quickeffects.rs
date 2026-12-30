//! Effect > Quick Effects (Ctrl+Space): a small window at the pointer that puts an effect or
//! an animation preset on the selected layers by a few letters of its name (finding.rs).
//! With nothing typed it holds the favorites and what was used last; what was taken for some
//! letters comes first when they are typed again. Enter puts the one picked on and closes the
//! window, Shift+Enter leaves it open for the next, Ctrl+Enter puts it on a new Effect Layer
//! over the layers -- as Enter does with no layer selected. Tab goes from both kinds to the
//! effects, the presets and round again, listed whole while nothing is typed.
//!
//! What it knows of -- favorites, nicknames, what is not to be shown -- is kept by a thing's
//! key, the one its shortcut has: "effect:" and the effect's name in projects, "preset:" and
//! a preset's name or file.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align2, Color32, Event, FontId, Galley, Key, Margin, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};
use wavy_core::edit;
use wavy_core::project::MAX_LAYERS_PER_COMPOSITION;
use wavy_script::settings;

use crate::app::State;
use crate::finding::{Found, How, Names, Typed};
use crate::modal::ShowModal as _;
use crate::presets::Preset;
use crate::{icons, strip, theme, viewbar};
use crate::touch::small::Held as _;

/// How wide it is, and how many lines it shows before it scrolls.
const WIDE: f32 = 440.0;
const LINES: usize = 12;
/// How many of what was used last it knows, and lists.
const LAST: usize = 24;
const LAST_SHOWN: usize = 6;
/// How many pairs of letters typed and what was taken for them.
const LEARNED: usize = 200;
/// What is reached for every day, before others found as well: "fractal" is Fractal Noise
/// more often than Fractal Set. What the person takes themselves goes before it.
const EVERYDAY: &[&str] = &[
    "Gaussian Blur", "Glow", "Drop Shadow", "Fill", "Tint", "Curves", "Fractal Noise", "Turbulent Displace", "Gradient Ramp", "Levels", "HSL", "Stroke", "Deep Glow", "Directional Blur", "Zoom Blur",
    "Lens Blur", "Chromatic Aberration", "RGB Split", "Glitch", "Shake", "Tile Repeat", "Corner Pin", "Transform", "Linear Wipe", "Radial Wipe", "Posterize Time", "Time Trails", "Light Sweep",
    "Light Rays", "Film Grain", "Vignette", "Halftone", "Wave Warp", "Displacement Map", "Audio Visualizer", "Color Balance", "Black & White", "Inner Shadow", "Pixelate", "Matte Choker", "Sway",
];
/// Under which it keeps what is the person's own.
const KEPT: &str = "quickEffects";

/// What a thing gives the layers.
enum What {
    /// An effect, by the name the Effects list puts it on by.
    Effect(String),
    Preset(Box<Preset>),
}

struct Thing {
    key: String,
    name: String,
    /// Where it is filed: an effect's category, a preset's group.
    place: String,
    also: Vec<&'static str>,
    /// The shortcut it was given.
    keys: String,
    what: What,
}

/// Every effect of the Effects list, then every preset.
fn things() -> Vec<Thing> {
    let mut out = Vec::new();
    for (category, effects) in crate::effects::browser_categories() {
        for (name, id) in effects {
            let key = format!("{}{id}", crate::keymap::EFFECT);
            out.push(Thing { keys: crate::keymap::keys_for(&key), key, also: crate::effects::also_called(&name, &id), name, place: category.clone(), what: What::Effect(id) });
        }
    }
    for preset in crate::presets::all_presets() {
        let place = if preset.file.is_none() { format!("Presets \u{b7} {}", preset.group) } else { "My Presets".to_string() };
        let key = format!("{}{}", crate::keymap::PRESET, crate::presets::key_of(&preset));
        out.push(Thing { keys: crate::keymap::keys_for(&key), key, name: preset.name.clone(), place, also: Vec::new(), what: What::Preset(Box::new(preset)) });
    }
    out
}

// ---- What is the person's own --------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    favorites: Vec<String>,
    /// Used last, the newest first.
    last: Vec<String>,
    hidden: Vec<String>,
    /// A nickname and whose it is.
    nicknames: Vec<(String, String)>,
    /// What was typed and what was taken for it, the newest first.
    learned: Vec<(String, String)>,
}

fn pairs(list: Vec<String>) -> Vec<(String, String)> {
    list.iter().filter_map(|t| t.split_once('\t')).map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn joined(list: &[(String, String)]) -> Vec<String> {
    list.iter().map(|(a, b)| format!("{a}\t{b}")).collect()
}

/// `key` put first in a list that holds it once and no more than `most`.
fn front(list: &mut Vec<String>, key: &str, most: usize) {
    list.retain(|k| k != key);
    list.insert(0, key.to_string());
    list.truncate(most);
}

impl Kept {
    /// (A test run leaves the person's own alone.)
    fn read() -> Kept {
        if cfg!(test) {
            return Kept::default();
        }
        let list = |name| settings::list(KEPT, name);
        Kept { favorites: list("favorites"), last: list("last"), hidden: list("hidden"), nicknames: pairs(list("nicknames")), learned: pairs(list("learned")) }
    }

    /// What is another than it was written down.
    fn write(&self, was: &Kept) {
        if cfg!(test) {
            return;
        }
        let list = |name, now: &[String]| settings::set_list(KEPT, name, now);
        if self.favorites != was.favorites {
            list("favorites", &self.favorites);
        }
        if self.last != was.last {
            list("last", &self.last);
        }
        if self.hidden != was.hidden {
            list("hidden", &self.hidden);
        }
        if self.nicknames != was.nicknames {
            list("nicknames", &joined(&self.nicknames));
        }
        if self.learned != was.learned {
            list("learned", &joined(&self.learned));
        }
    }

    fn nick(&self, key: &str) -> &str {
        self.nicknames.iter().find(|(_, k)| k == key).map_or("", |(nick, _)| nick)
    }

    /// `nick` is that thing's from now on, and no other's; none where it is empty.
    fn set_nick(&mut self, key: &str, nick: &str) {
        let nick = nick.replace('\t', " ").trim().to_string();
        self.nicknames.retain(|(n, k)| k != key && !n.eq_ignore_ascii_case(&nick));
        if !nick.is_empty() {
            self.nicknames.push((nick, key.to_string()));
        }
    }

    /// `key` was taken when `typed` was typed.
    fn learn(&mut self, typed: &Typed, key: &str) {
        if !typed.is_empty() {
            self.learned.retain(|(t, _)| t != typed.words());
            self.learned.insert(0, (typed.words().to_string(), key.to_string()));
            self.learned.truncate(LEARNED);
        }
    }

    /// What was taken last for what is typed, or for what it is the beginning of.
    fn taken_for(&self, typed: &Typed) -> Option<&str> {
        self.learned.iter().find(|(t, _)| t.starts_with(typed.words())).map(|(_, k)| k.as_str())
    }
}

/// An effect or a preset was used, in whatever way it is put on: the first of those used last.
pub fn used(key: &str) {
    if cfg!(test) {
        return;
    }
    let mut last = settings::list(KEPT, "last");
    front(&mut last, key, LAST);
    settings::set_list(KEPT, "last", &last);
}

// ---- The window's state ----------------------------------------------------------------------

/// Which kinds it lists.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Only {
    #[default]
    Both,
    Effects,
    Presets,
}

impl Only {
    const ALL: [Only; 3] = [Only::Both, Only::Effects, Only::Presets];

    fn name(self) -> &'static str {
        match self {
            Only::Both => "All",
            Only::Effects => "Effects",
            Only::Presets => "Presets",
        }
    }

    /// `by` kinds on, round and round.
    fn on(self, by: i32) -> Only {
        let at = Only::ALL.iter().position(|o| *o == self).unwrap_or(0) as i32;
        Only::ALL[(at + by).rem_euclid(3) as usize]
    }
}

/// How the one picked is put on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Close,
    /// The window stays for the next.
    Stay,
    /// On a new Effect Layer.
    Above,
}

impl Way {
    fn of(m: Modifiers) -> Way {
        if m.ctrl || m.command {
            Way::Above
        } else if m.shift {
            Way::Stay
        } else {
            Way::Close
        }
    }
}

/// Quick Effects, while it is open.
#[derive(Default)]
pub struct Quick {
    text: String,
    /// What the list was last made for.
    listed: Option<(String, Only)>,
    /// The line picked, of those that hold a thing.
    at: usize,
    only: Only,
    things: Vec<Thing>,
    kept: Kept,
    /// Its top left corner.
    stands: Option<Pos2>,
    /// A nickname being typed, and whose.
    naming: Option<(usize, String)>,
    /// What is typed next takes the place of what is typed.
    again: bool,
    field: Option<egui::Id>,
    /// Why the last one did not go on.
    refused: Option<String>,
}

/// A line of the list.
enum Line {
    Heading(String),
    /// (`filed`: the heading over it says where it is filed.)
    Thing { index: usize, found: Option<Found>, filed: bool },
}

/// What was asked of it in a frame, done once it is drawn.
enum Ask {
    Put(usize, Way),
    Favorite(usize),
    Name(usize),
    Hide(usize),
    Show(String),
    Shortcut(String),
    ForgetLast,
    ForgetDefault(String),
    Snapshot,
    Gallery,
    CopyFrame,
    SaveFrame,
}

/// The menu's and the shortcut's: open at the pointer.
pub fn open(s: &mut State) {
    s.quick = Some(Quick::default());
}

impl Quick {
    fn gather(&mut self) {
        if self.things.is_empty() {
            self.things = things();
            self.kept = Kept::read();
        }
    }

    fn lists(&self, t: &Thing) -> bool {
        let kind = match self.only {
            Only::Both => true,
            Only::Effects => matches!(t.what, What::Effect(_)),
            Only::Presets => matches!(t.what, What::Preset(_)),
        };
        kind && !self.kept.hidden.contains(&t.key)
    }

    /// The things of these keys that are here and listed.
    fn of(&self, keys: &[String]) -> Vec<usize> {
        keys.iter().filter_map(|k| self.things.iter().position(|t| t.key == *k)).filter(|&i| self.lists(&self.things[i])).collect()
    }

    /// The list. With nothing typed the favorites and what was used last, and under them, of
    /// one kind alone, all there are by where they are filed; else what the letters find, the
    /// likeliest first: what was taken for them before, then by how it was found, and among
    /// equals the favorites, those used last, those of every day, and the shorter name.
    fn lines(&self) -> Vec<Line> {
        let typed = Typed::of(&self.text);
        let (favorites, mut last) = (self.of(&self.kept.favorites), self.of(&self.kept.last));
        if typed.is_empty() {
            let mut out = Vec::new();
            let mut part = |heading: &str, list: Vec<usize>, filed: bool| {
                if !list.is_empty() {
                    out.push(Line::Heading(heading.to_string()));
                    out.extend(list.into_iter().map(|index| Line::Thing { index, found: None, filed }));
                }
            };
            last.retain(|i| !favorites.contains(i));
            last.truncate(LAST_SHOWN);
            part("Favorites", favorites, false);
            part("Recent", last, false);
            if self.only != Only::Both {
                let mut places: Vec<&str> = Vec::new();
                for t in self.things.iter().filter(|t| self.lists(t)) {
                    if !places.contains(&t.place.as_str()) {
                        places.push(&t.place);
                    }
                }
                for place in places {
                    let mut list: Vec<usize> = (0..self.things.len()).filter(|&i| self.things[i].place == place && self.lists(&self.things[i])).collect();
                    list.sort_by_key(|&i| self.things[i].name.to_lowercase());
                    part(place, list, true);
                }
            }
            return out;
        }
        let taken = self.kept.taken_for(&typed);
        let mut found: Vec<(usize, Found)> = self
            .things
            .iter()
            .enumerate()
            .filter(|(_, t)| self.lists(t))
            .filter_map(|(i, t)| typed.finds(&Names { name: &t.name, nick: self.kept.nick(&t.key), also: &t.also, place: &t.place }).map(|f| (i, f)))
            .collect();
        // A letter typed wrong is thought of only where nothing is called what was typed.
        if found.iter().any(|(_, f)| f.how < How::Slip) {
            found.retain(|(_, f)| f.how != How::Slip);
        }
        let place = |list: &[usize], i: usize| list.iter().position(|&k| k == i).unwrap_or(usize::MAX);
        found.sort_by_key(|(i, f)| {
            let t = &self.things[*i];
            let first = if f.how == How::Nick { 0 } else if taken == Some(&t.key) { 1 } else { 2 };
            let everyday = EVERYDAY.iter().position(|n| *n == t.name).unwrap_or(EVERYDAY.len());
            (first, f.how, f.also.is_some(), place(&favorites, *i), place(&last, *i), everyday, t.name.chars().count(), t.name.to_lowercase())
        });
        found.into_iter().map(|(index, f)| Line::Thing { index, found: Some(f), filed: false }).collect()
    }
}

// ---- What the keys and a click do ------------------------------------------------------------

/// The keys of the list, taken from the field before it sees them.
#[derive(Default)]
struct Keys {
    by: i32,
    pages: i32,
    kinds: i32,
    enter: Option<Way>,
    escape: bool,
    /// Its own shortcut once more.
    again: bool,
}

impl Keys {
    fn taken(ctx: &egui::Context) -> Keys {
        let mut k = Keys::default();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Event::Key { key, pressed: true, repeat, modifiers: m, .. } = e else { return true };
                match key {
                    Key::ArrowUp => k.by -= 1,
                    Key::ArrowDown => k.by += 1,
                    Key::PageUp => k.pages -= 1,
                    Key::PageDown => k.pages += 1,
                    Key::Tab => k.kinds += if m.shift { -1 } else { 1 },
                    // (Held down it is still one.)
                    Key::Enter => k.enter = k.enter.or((!repeat).then(|| Way::of(*m))),
                    Key::Escape => k.escape = true,
                    Key::Space if m.ctrl || m.command => k.again |= !repeat,
                    _ => return true,
                }
                false
            });
        });
        k
    }
}

/// Before the program's own shortcuts are read: the keys that open the window and put an
/// effect on do nothing more while they are held.
pub fn keys(ctx: &egui::Context) {
    let typing = ctx.egui_wants_keyboard_input();
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            Event::Key { key: Key::Space, pressed: true, repeat: true, modifiers, .. } => !(modifiers.ctrl || modifiers.command),
            Event::Key { key: Key::Enter, pressed: true, repeat: true, .. } => typing,
            _ => true,
        });
    });
}

/// The layers an effect goes on.
fn onto(s: &State) -> Vec<usize> {
    let picked = if s.picked.len() > 1 { s.targets() } else { s.chosen.into_iter().collect() };
    picked.into_iter().filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.is_structure())).collect()
}

/// Whether a thing goes on a layer of its own, asked for in this way: an effect does where no
/// layer is selected, or none that draws; a preset, which moves what a layer shows, never.
fn on_its_own(s: &State, what: &What, way: Way) -> bool {
    matches!(what, What::Effect(_)) && (way == Way::Above || onto(s).is_empty())
}

/// The topmost of the layers selected.
fn topmost(s: &State) -> Option<usize> {
    s.picked.iter().copied().chain(s.chosen).filter(|&i| i < s.scene.layers.len()).min()
}

/// The kind of layer made for an effect: a control that expressions read goes on an Empty.
fn own_layer(effect: &str) -> (&'static str, &'static str) {
    if crate::effects::is_control(effect) { ("empty", "Empty") } else { ("effect", "Effect Layer") }
}

/// An effect on a new layer over those selected, one step to undo.
fn put_above(s: &mut State, effect: &str) -> bool {
    if s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
        return false;
    }
    let (kind, named) = own_layer(effect);
    let group = s.group.clone();
    let under = topmost(s).map(|i| (s.scene.layers[i].id.clone(), s.scene.layers[i].structure_id.clone()));
    let made = s.change(|scene| {
        let at = edit::add_layer(scene, kind, &group)?;
        let id = scene.layers[at].id.clone();
        if let Some((under, structure)) = under {
            if let Some(before) = scene.layers.iter().position(|l| l.id == under) {
                edit::move_block(scene, at, before, &structure);
            }
        }
        scene.layers.iter().position(|l| l.id == id)
    });
    let Some(at) = made else { return false };
    s.picked.clear();
    s.keys.clear();
    s.chosen = Some(at);
    // The effect is part of the step the layer was made in.
    let held = s.history.hold();
    crate::effects::put_from_list(s, effect);
    s.history.release(held);
    if !crate::effects::is_control(effect) {
        s.status = format!("Applied {} to a new {named}", crate::effectsetting::title(effect));
    }
    true
}

impl Quick {
    /// The thing put on the layers in that way: whether it was.
    fn put(&mut self, s: &mut State, index: usize, way: Way) -> bool {
        let t = &self.things[index];
        let done = match &t.what {
            What::Effect(effect) if on_its_own(s, &t.what, way) => put_above(s, effect),
            What::Effect(effect) => crate::effects::put_from_list(s, effect),
            What::Preset(preset) => crate::presets::apply(s, preset) > 0,
        };
        self.refused = (!done).then(|| s.status.clone());
        if done {
            let key = t.key.clone();
            front(&mut self.kept.last, &key, LAST);
            self.kept.learn(&Typed::of(&self.text), &key);
        }
        done
    }
}

// ---- The window ------------------------------------------------------------------------------

/// Where its top left corner is: the pointer lies at the beginning of its field, and it is
/// whole on the screen however long its list gets. For a finger, at the top: the keyboard
/// takes the rest.
fn stands(pointer: Option<Pos2>, screen: Rect, size: Vec2, fingers: bool) -> Pos2 {
    let wanted = match pointer.filter(|p| screen.contains(*p) && !fingers) {
        Some(p) => p - Vec2::new(36.0, 19.0),
        None => Pos2::new(screen.center().x - size.x / 2.0, screen.top() + 60.0),
    };
    let last = (screen.max - size - Vec2::splat(8.0)).max(screen.min + Vec2::splat(8.0));
    wanted.clamp(screen.min + Vec2::splat(8.0), last)
}

/// The window, each frame, while it is open.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(mut q) = s.quick.take() else { return };
    q.gather();
    let was = q.kept.clone();
    let fingers = crate::touch::folder().is_some();
    let row = if fingers { 34.0 } else { 22.0 };
    let screen = ctx.content_rect();
    let lines_shown = LINES.min(((screen.height() - 120.0) / row).max(3.0) as usize);
    let size = Vec2::new(WIDE.min(screen.width() - 16.0), lines_shown as f32 * row + 76.0);
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let corner = *q.stands.get_or_insert_with(|| stands(pointer, screen, size, fingers));

    // Its keys, while no menu of its own is open over it.
    let menu = egui::Popup::is_any_open(ctx);
    let mut keys = Keys::taken(ctx);
    if menu {
        keys = Keys::default();
    }
    // A nickname being typed is let go before the window is.
    if keys.escape && q.naming.take().is_some() {
        (keys.escape, q.again) = (false, true);
    }
    if keys.kinds != 0 && q.naming.is_none() {
        q.only = q.only.on(keys.kinds);
    }

    let mut asks: Vec<Ask> = Vec::new();
    let edge = 7.0;
    let look = egui::Frame::window(&ctx.global_style()).inner_margin(edge);
    let window = egui::Window::new("Quick Effects").title_bar(false).resizable(false).collapsible(false).fixed_pos(corner).frame(look);
    let shown = window.show_modal(ctx, |ui| {
        ui.set_width(size.x - 2.0 * edge - 2.0);
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        ui.horizontal(|ui| q.head(ui, &mut asks));
        if q.naming.is_some() {
            q.naming_foot(ui, &keys);
            return;
        }
        let lines = q.lines();
        let things: Vec<usize> = lines.iter().filter_map(|l| if let Line::Thing { index, .. } = l { Some(*index) } else { None }).collect();
        // Typed on, the likeliest is picked again.
        let now = Some((q.text.clone(), q.only));
        let anew = q.listed != now;
        if anew {
            q.listed = now;
            q.at = 0;
        }
        if anew || keys.by != 0 || keys.pages != 0 {
            q.refused = None;
        }
        q.go(&keys, things.len(), lines_shown);
        q.list(ui, s, &lines, row, lines_shown as f32 * row, anew, keys.by != 0 || keys.pages != 0, &mut asks);
        q.foot(ui, s, things.get(q.at).copied());
        if let Some((way, &index)) = keys.enter.zip(things.get(q.at)) {
            asks.push(Ask::Put(index, way));
        }
    });

    let outside = shown.is_some_and(|r| !menu && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p))));
    let mut stays = !(keys.escape || keys.again || outside);
    for ask in asks {
        stays &= q.act(s, ask);
    }
    q.kept.write(&was);
    if stays {
        if std::mem::take(&mut q.again) {
            q.choose_all(ctx);
        }
        s.quick = Some(q);
    }
}

impl Quick {
    /// What is in the field chosen, for what is typed next to take its place.
    fn choose_all(&self, ctx: &egui::Context) {
        use egui::text::{CCursor, CCursorRange};
        let Some(field) = self.field else { return };
        let text = self.naming.as_ref().map_or(&self.text, |(_, nick)| nick);
        let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
        egui::TextEdit::store_state(ctx, field, state);
    }

    /// What was asked done: whether the window stays.
    fn act(&mut self, s: &mut State, ask: Ask) -> bool {
        match ask {
            Ask::Put(index, way) => {
                let done = self.put(s, index, way);
                self.again = done;
                return way == Way::Stay || !done;
            }
            Ask::Favorite(i) => {
                let key = &self.things[i].key;
                if self.kept.favorites.contains(key) {
                    self.kept.favorites.retain(|k| k != key);
                } else {
                    self.kept.favorites.push(key.clone());
                }
            }
            Ask::Name(i) => {
                self.naming = Some((i, self.kept.nick(&self.things[i].key).to_string()));
                self.again = true;
            }
            Ask::Hide(i) => {
                let key = self.things[i].key.clone();
                self.kept.favorites.retain(|k| *k != key);
                self.kept.hidden.push(key);
            }
            Ask::Show(key) => self.kept.hidden.retain(|k| *k != key),
            Ask::Shortcut(command) => {
                crate::keymap::open_at(s, &command);
                return false;
            }
            Ask::ForgetLast => (self.kept.last, self.kept.learned) = (Vec::new(), Vec::new()),
            Ask::ForgetDefault(name) => crate::owndefaults::forget(s, &name),
            Ask::Snapshot => {
                s.take_snapshot = true;
                return false;
            }
            Ask::Gallery => {
                crate::gallery::open(s);
                return false;
            }
            Ask::CopyFrame => {
                s.copy_frame = true;
                return false;
            }
            Ask::SaveFrame => {
                crate::filetools::export_frame(s);
                return false;
            }
        }
        true
    }

    /// The arrows and the Page keys: the line picked.
    fn go(&mut self, keys: &Keys, count: usize, page: usize) {
        if count == 0 {
            self.at = 0;
            return;
        }
        let last = count as i32 - 1;
        if keys.by != 0 {
            self.at = (self.at as i32 + keys.by).rem_euclid(count as i32) as usize;
        }
        if keys.pages != 0 {
            self.at = (self.at as i32 + keys.pages * (page as i32 - 1)).clamp(0, last) as usize;
        }
        self.at = self.at.min(last as usize);
    }

    /// The field, the kinds listed at its right end, and what is done to the frame shown.
    fn head(&mut self, ui: &mut egui::Ui, asks: &mut Vec<Ask>) {
        const TOOL: f32 = 22.0;
        let tools = if self.naming.is_some() { 0.0 } else { 5.0 * (TOOL + ui.spacing().item_spacing.x) };
        let kinds = if self.naming.is_some() { 6 } else { 58 };
        let wide = ui.available_width() - tools;
        let hint = match &self.naming {
            Some((i, _)) => format!("Nickname for {}, or none", self.things[*i].name),
            None => "Type an effect or a preset".to_string(),
        };
        let text = self.naming.as_mut().map_or(&mut self.text, |(_, nick)| nick);
        let edit = egui::TextEdit::singleline(text).id_salt("quick effects field").hint_text(hint).lock_focus(true).margin(Margin { left: 25, right: kinds, top: 5, bottom: 5 });
        let field = ui.add_sized([wide, 26.0], edit);
        field.request_focus();
        self.field = Some(field.id);
        let middle = field.rect.center().y;
        strip::glass(ui.painter(), Pos2::new(field.rect.left() + 14.0, middle), theme::QUIET());
        if self.naming.is_some() {
            return;
        }
        let at = Rect::from_min_max(Pos2::new(field.rect.right() - 58.0, field.rect.top()), field.rect.max);
        let kind = ui.interact(at, field.id.with("kinds"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if self.only != Only::Both { theme::accent() } else if kind.hovered() { theme::TEXT() } else { theme::QUIET() };
        ui.painter().text(Pos2::new(at.right() - 9.0, middle), Align2::RIGHT_CENTER, self.only.name(), FontId::proportional(11.0), ink);
        if kind.on_hover_text("All, the effects alone, or the presets alone \u{b7} Tab").clicked() {
            self.only = self.only.on(1);
        }

        let mut tool = |icon: &str, tip: &str, ask: Ask| {
            if viewbar::icon_button(ui, icon, false, true, tip).clicked() {
                asks.push(ask);
            }
        };
        tool("snapshot", "Take Snapshot \u{b7} Shift+F5 \u{b7} the frame goes to the clipboard and, once the project is saved, into a Snapshots folder beside it", Ask::Snapshot);
        tool("gallery", "Snapshot Gallery \u{b7} the snapshots taken, to look through and to compare", Ask::Gallery);
        tool("copyFrame", "Copy Frame \u{b7} Ctrl+Alt+C", Ask::CopyFrame);
        tool("saveFrame", "Save Frame As\u{2026} \u{b7} Ctrl+Alt+S", Ask::SaveFrame);
        let gear = viewbar::icon_button(ui, "gear", false, true, "Nicknames, what is hidden, shortcuts");
        egui::Popup::menu(&gear).show(|ui| self.gear(ui, asks));
    }

    /// The menu of the gear: what the person made of it, to be changed back.
    fn gear(&self, ui: &mut egui::Ui, asks: &mut Vec<Ask>) {
        ui.set_min_width(190.0);
        let of = |key: &str| self.things.iter().position(|t| t.key == key);
        ui.menu_button("Nicknames", |ui| {
            let mut any = false;
            for (nick, key) in &self.kept.nicknames {
                if let Some(i) = of(key) {
                    any = true;
                    if crate::menus::plain_button(ui, &self.things[i].name, nick, true).on_hover_text("Change it, or empty it for none").clicked() {
                        asks.push(Ask::Name(i));
                        ui.close();
                    }
                }
            }
            if !any {
                ui.add_enabled(false, egui::Button::new("None Yet: Right-Click an Effect"));
            }
        });
        ui.menu_button("Hidden", |ui| {
            for key in &self.kept.hidden {
                let name = of(key).map_or(key.as_str(), |i| &self.things[i].name);
                if ui.button(name).on_hover_text("Show it again").clicked() {
                    asks.push(Ask::Show(key.clone()));
                    ui.close();
                }
            }
            if self.kept.hidden.is_empty() {
                ui.add_enabled(false, egui::Button::new("Nothing Is Hidden"));
            }
        });
        ui.menu_button("Own Defaults", |ui| {
            let mut any = false;
            for t in &self.things {
                let What::Effect(name) = &t.what else { continue };
                if !crate::owndefaults::has(name) {
                    continue;
                }
                any = true;
                if ui.button(&t.name).on_hover_text("Remove it: a new one starts as Wavy-Flo has it again").clicked() {
                    asks.push(Ask::ForgetDefault(name.clone()));
                    ui.close();
                }
            }
            if !any {
                ui.add_enabled(false, egui::Button::new("None Yet: Save as Default, in an Effect's Menu in Effect Setting"));
            }
        });
        if ui.add_enabled(!self.kept.last.is_empty(), egui::Button::new("Clear Recent")).on_hover_text("What was used last, and what was taken for which letters").clicked() {
            asks.push(Ask::ForgetLast);
            ui.close();
        }
        ui.separator();
        if ui.button("Keyboard Shortcuts\u{2026}").clicked() {
            asks.push(Ask::Shortcut(crate::keymap::QUICK.into()));
            ui.close();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn list(&self, ui: &mut egui::Ui, s: &State, lines: &[Line], row: f32, tall: f32, anew: bool, moved: bool, asks: &mut Vec<Ask>) {
        if lines.is_empty() {
            let (first, second) = if Typed::of(&self.text).is_empty() {
                ("A few letters are enough: gb finds Gaussian Blur.", "Tab lists every effect, then every preset.")
            } else {
                ("Nothing is called that.", "Fewer letters find more.")
            };
            ui.add_space(6.0);
            for (text, ink) in [(first, theme::TEXT()), (second, theme::QUIET())] {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(text).size(11.5).color(ink));
                });
            }
            ui.add_space(4.0);
            return;
        }
        let mut area = egui::ScrollArea::vertical().id_salt("quick effects list").max_height(tall).min_scrolled_height(tall).auto_shrink([false, true]);
        // A list made anew begins at its top, its first heading with it.
        if anew || (moved && self.at == 0) {
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut n = 0;
            for line in lines {
                match line {
                    Line::Heading(text) => {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
                        ui.painter().text(Pos2::new(rect.left() + 7.0, rect.center().y + 1.0), Align2::LEFT_CENTER, text, FontId::proportional(10.5), theme::QUIET());
                    }
                    Line::Thing { index, found, filed } => {
                        self.line(ui, s, *index, found.as_ref(), row, [n == self.at, moved, *filed], asks);
                        n += 1;
                    }
                }
            }
        });
    }

    /// One thing's line: its sign, its name with the letters typed marked, its nickname, its
    /// shortcut, where it is filed (but where its heading says it), and the star that makes it
    /// a favorite.
    #[allow(clippy::too_many_arguments)]
    fn line(&self, ui: &mut egui::Ui, s: &State, index: usize, found: Option<&Found>, row: f32, [picked, moved, filed]: [bool; 3], asks: &mut Vec<Ask>) {
        let t = &self.things[index];
        let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row), Sense::click());
        if picked && moved {
            r.scroll_to_me(None);
        }
        let star = Rect::from_center_size(Pos2::new(rect.right() - 13.0, rect.center().y), Vec2::new(22.0, row));
        let starred = ui.interact(star, r.id.with("star"), Sense::click());
        if r.clicked() {
            asks.push(Ask::Put(index, Way::of(ui.input(|i| i.modifiers))));
        }
        if starred.clicked() {
            asks.push(Ask::Favorite(index));
        }
        r.held_menu(|ui| self.menu(ui, s, index, asks));
        if !ui.is_rect_visible(rect) {
            return;
        }
        let over = r.hovered() || starred.hovered() || r.context_menu_opened();
        let chosen = ui.visuals().selection;
        let painter = ui.painter();
        if picked {
            painter.rect_filled(rect, 2.0, chosen.bg_fill);
        } else if over {
            painter.rect_filled(rect, 2.0, theme::two(0x2B2E35, 0x404040));
        }
        let ink = if picked { chosen.stroke.color } else { theme::TEXT() };
        let quiet = if picked { chosen.stroke.color.gamma_multiply(0.72) } else { theme::QUIET() };
        let middle = rect.center().y;

        // The sign: an effect's fx, a preset's key.
        let sign = Pos2::new(rect.left() + 15.0, middle);
        match t.what {
            What::Effect(_) => {
                painter.text(sign, Align2::CENTER_CENTER, "fx", theme::effect_sign(12.0), quiet);
            }
            What::Preset(_) => {
                let points = [(0.0, -4.0), (4.0, 0.0), (0.0, 4.0), (-4.0, 0.0)].map(|(x, y)| sign + Vec2::new(x, y)).to_vec();
                painter.add(egui::Shape::convex_polygon(points, quiet, Stroke::NONE));
            }
        }

        let favorite = self.kept.favorites.contains(&t.key);
        if favorite || over || picked {
            let gold = if picked { ink } else { theme::accent() };
            icons::paint(painter, star.center(), if favorite { "favorite" } else { "favoriteNot" }, if favorite { gold } else { quiet }, 13.0, false);
        }
        // From the right: where it is filed, its shortcut. What is left is the name's.
        let small = FontId::proportional(11.0);
        let place = cut(ui, if filed { "" } else { &t.place }, &small, quiet, rect.width() * 0.4);
        let mut right = star.left() - 4.0 - place.size().x;
        painter.galley(Pos2::new(right, middle - place.size().y / 2.0), place, quiet);
        if !t.keys.is_empty() {
            let keys = cut(ui, &t.keys, &small, ink, 110.0);
            right -= keys.size().x + 10.0;
            painter.galley(Pos2::new(right, middle - keys.size().y / 2.0), keys, ink);
        }
        let left = rect.left() + 29.0;
        let name = self.name(ui, t, found, ink, quiet, picked, right - 10.0 - left);
        painter.galley(Pos2::new(left, middle - name.size().y / 2.0), name, ink);
        starred.on_hover_text(if favorite { "Remove from Favorites" } else { "Add to Favorites: listed before anything is typed" });
    }

    /// Its name, the letters it was found by marked, and what else it was found by after it.
    #[allow(clippy::too_many_arguments)]
    fn name(&self, ui: &egui::Ui, t: &Thing, found: Option<&Found>, ink: Color32, quiet: Color32, picked: bool, wide: f32) -> Arc<Galley> {
        let font = FontId::proportional(12.0);
        let mark = if picked { ink } else { theme::accent() };
        let letters = found.map_or(&[][..], |f| &f.letters);
        let mut job = LayoutJob { wrap: TextWrapping { max_width: wide.max(20.0), max_rows: 1, break_anywhere: true, ..Default::default() }, ..Default::default() };
        for (i, c) in t.name.chars().enumerate() {
            let on = letters.contains(&i);
            let mut how = TextFormat { font_id: font.clone(), color: if on { mark } else { ink }, ..Default::default() };
            if on && picked {
                how.underline = Stroke::new(1.0, ink);
            }
            job.append(c.encode_utf8(&mut [0; 4]), 0.0, how);
        }
        let after = |job: &mut LayoutJob, text: &str| job.append(text, 7.0, TextFormat { font_id: FontId::proportional(11.0), color: quiet, valign: egui::Align::Center, ..Default::default() });
        let nick = self.kept.nick(&t.key);
        if !nick.is_empty() {
            after(&mut job, nick);
        }
        if let Some(also) = found.and_then(|f| f.also) {
            after(&mut job, &format!("({also})"));
        }
        ui.painter().layout_job(job)
    }

    /// A line's own menu.
    fn menu(&self, ui: &mut egui::Ui, s: &State, index: usize, asks: &mut Vec<Ask>) {
        let t = &self.things[index];
        ui.set_min_width(200.0);
        let mut item = |ui: &mut egui::Ui, text: &str, ask: Ask| {
            if ui.button(text).clicked() {
                asks.push(ask);
                ui.close();
            }
        };
        if !onto(s).is_empty() || matches!(t.what, What::Preset(_)) {
            item(ui, "Apply to Selected Layers", Ask::Put(index, Way::Close));
        }
        if let What::Effect(effect) = &t.what {
            item(ui, &format!("Apply to a New {}", own_layer(effect).1), Ask::Put(index, Way::Above));
        }
        ui.separator();
        item(ui, if self.kept.favorites.contains(&t.key) { "Remove from Favorites" } else { "Add to Favorites" }, Ask::Favorite(index));
        item(ui, "Nickname\u{2026}", Ask::Name(index));
        item(ui, "Keyboard Shortcut\u{2026}", Ask::Shortcut(t.key.clone()));
        ui.separator();
        item(ui, "Do Not Show Here", Ask::Hide(index));
    }

    /// What Enter does with the one picked, and the keys held with it.
    fn foot(&self, ui: &mut egui::Ui, s: &State, picked: Option<usize>) {
        let Some(index) = picked else { return };
        if let Some(why) = &self.refused {
            note(ui, &[(why, theme::WARNING())]);
            return;
        }
        let what = &self.things[index].what;
        let onto = match what {
            What::Effect(_) => onto(s),
            What::Preset(_) => crate::presets::timing_targets(s),
        };
        let new = if let What::Effect(effect) = what { own_layer(effect).1 } else { "" };
        let on = match onto.as_slice() {
            [] if new.is_empty() => {
                note(ui, &[("Select a layer first: a preset moves the layers selected.", theme::WARNING())]);
                return;
            }
            [] => format!("a new {new}, as no layer is selected"),
            [one] => {
                let name = s.scene.layers[*one].name.to_string();
                if name.chars().count() > 22 { name.chars().take(21).chain(['\u{2026}']).collect() } else { name }
            }
            many => format!("{} layers", many.len()),
        };
        let (ink, quiet) = (theme::TEXT(), theme::QUIET());
        let mut words = vec![("Enter".to_string(), ink), (format!(" on {on}"), quiet), ("    Shift+Enter".into(), ink), (" and stay".into(), quiet)];
        if !new.is_empty() && !onto.is_empty() {
            words.extend([("    Ctrl+Enter".to_string(), ink), (format!(" on a new {new}"), quiet)]);
        }
        let words: Vec<(&str, Color32)> = words.iter().map(|(t, c)| (t.as_str(), *c)).collect();
        note(ui, &words);
    }

    /// The line under a nickname being typed; Enter keeps it, Escape does not.
    fn naming_foot(&mut self, ui: &mut egui::Ui, keys: &Keys) {
        let name = self.naming.as_ref().map_or("", |(i, _)| &self.things[*i].name);
        note(ui, &[(name, theme::TEXT()), (": a short name of your own to find it by. ", theme::QUIET()), ("Enter", theme::TEXT()), (" keeps it.", theme::QUIET())]);
        if keys.enter.is_some() {
            if let Some((i, nick)) = self.naming.take() {
                let key = self.things[i].key.clone();
                self.kept.set_nick(&key, &nick);
                self.again = true;
            }
        }
    }
}

/// A small line of the window's foot, cut where it has no more room.
fn note(ui: &mut egui::Ui, words: &[(&str, Color32)]) {
    let mut job = LayoutJob { wrap: TextWrapping { max_width: ui.available_width() - 14.0, max_rows: 1, break_anywhere: true, ..Default::default() }, ..Default::default() };
    for (text, ink) in words {
        job.append(text, 0.0, TextFormat { font_id: FontId::proportional(10.5), color: *ink, ..Default::default() });
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, theme::RULE()));
    let words = ui.painter().layout_job(job);
    ui.painter().galley(Pos2::new(rect.left() + 7.0, rect.center().y + 1.0 - words.size().y / 2.0), words, theme::QUIET());
}

/// Words cut to `wide`.
fn cut(ui: &egui::Ui, text: &str, font: &FontId, ink: Color32, wide: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_string(), font.clone(), ink);
    job.wrap = TextWrapping { max_width: wide, max_rows: 1, break_anywhere: true, ..Default::default() };
    ui.painter().layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use wavy_core::project::Wtf8;

    /// A key pressed and let go. (egui tells by that whether it is held.)
    fn press(key: Key, modifiers: Modifiers) -> Vec<Event> {
        [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec()
    }

    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const SHIFT: Modifiers = Modifiers::SHIFT;

    /// Three shapes, the first of them the topmost.
    fn three() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            for kind in ["rect", "circle", "star"] {
                edit::add_layer(scene, kind, &Wtf8::new());
            }
        });
        s
    }

    /// Frames of the window alone, each with its events.
    fn play(bench: &mut Bench, s: &mut State, frames: Vec<Vec<Event>>) {
        for events in frames {
            bench.frame(events, |ui| frame(ui.ctx(), s));
        }
    }

    fn typed(text: &str) -> Vec<Event> {
        vec![Event::Text(text.into())]
    }

    /// It is opened, its first frames drawn, and `text` typed into it.
    fn asked(bench: &mut Bench, s: &mut State, text: &str) {
        open(s);
        play(bench, s, vec![vec![], vec![], typed(text), vec![]]);
        assert_eq!(s.quick.as_ref().map(|q| q.text.as_str()), Some(text));
    }

    fn names(q: &Quick) -> Vec<String> {
        q.lines().iter().filter_map(|l| if let Line::Thing { index, .. } = l { Some(q.things[*index].name.clone()) } else { None }).collect()
    }

    fn has(s: &State, i: usize, effect: &str) -> bool {
        edit::effect_present(&s.scene.layers[i], effect)
    }

    /// Every effect and preset there is, the packs' too.
    fn all_there_are() -> Quick {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        wavy_render::packs::program_packs(Some(&folder));
        let q = Quick { things: things(), ..Quick::default() };
        assert!(q.things.len() > 250, "{}: build.sh first", q.things.len());
        q
    }

    /// What a motion designer types, and what is meant by it, among all there are
    /// (`-- --ignored`; after build.sh).
    #[test]
    #[ignore]
    fn the_first_one_found_is_the_one_meant() {
        let mut q = all_there_are();
        for name in EVERYDAY {
            assert!(q.things.iter().any(|t| t.name == *name), "{name} is one of them no more");
        }
        let mut others = Vec::new();
        for (text, meant) in [
            ("g", "Gaussian Blur"),
            ("blur", "Gaussian Blur"),
            ("gb", "Gaussian Blur"),
            ("gau", "Gaussian Blur"),
            ("guassian", "Gaussian Blur"),
            ("fast blur", "Gaussian Blur"),
            ("glow", "Glow"),
            ("dg", "Deep Glow"),
            ("fill", "Fill"),
            ("tint", "Tint"),
            ("ramp", "Gradient Ramp"),
            ("noise", "Noise"),
            ("fractal", "Fractal Noise"),
            ("turb", "Turbulent Displace"),
            ("pin", "Corner Pin"),
            ("drop", "Drop Shadow"),
            ("wiggle", "Wiggle"),
            ("shake", "Shake"),
            ("echo", "Time Trails"),
            ("mosaic", "Pixelate"),
            ("roughen", "Ragged Edges"),
            ("motion tile", "Tile Repeat"),
            ("radio waves", "Pulse Rings"),
            ("venetian", "Venetian Blinds"),
            ("hue sat", "HSL"),
            ("cc", "Color Cycle"),
            ("wipe", "Linear Wipe"),
            ("matte", "Matte Choker"),
            ("set matte", "Matte from Layer"),
            ("light", "Light Sweep"),
            ("disp", "Displacement Map"),
            ("rgb", "RGB Split"),
            ("vhs", "VHS"),
            ("keylight", "Screen Key"),
            ("chro ab", "Chromatic Aberration"),
            ("slider", "Slider Control"),
            ("fade in", "Fade In"),
            ("popin", "Pop In"),
        ] {
            q.text = text.into();
            let found = names(&q);
            if found.first().is_none_or(|n| n != meant) {
                others.push(format!("{text}: {:?}, not {meant}", found.iter().take(5).collect::<Vec<_>>()));
            }
        }
        assert!(others.is_empty(), "{others:#?}");
        // One letter wrong is thought of only where nothing is called what was typed.
        q.text = "glow".into();
        assert!(!names(&q).contains(&"Grow In".to_string()));
        // One kind alone.
        q.text = "in".into();
        q.only = Only::Presets;
        assert!(q.lines().iter().all(|l| matches!(l, Line::Thing { index, .. } if q.things[*index].key.starts_with("preset:own:"))));
    }

    /// Every one can be found by its own name, all of it: first, or after others called the
    /// same (`-- --ignored`; after build.sh).
    #[test]
    #[ignore]
    fn everything_is_found_by_its_name() {
        let mut q = all_there_are();
        for i in 0..q.things.len() {
            q.text = q.things[i].name.clone();
            let first = names(&q).into_iter().next().unwrap_or_default();
            assert_eq!(first.to_lowercase(), q.text.to_lowercase());
        }
        // A letter typed is answered well within a frame.
        let began = std::time::Instant::now();
        for text in ["b", "bl", "blu", "blur", "gau bl", "qqqq", "shadow", "guassian"] {
            q.text = text.into();
            names(&q);
        }
        assert!(began.elapsed().as_millis() < 8 * 16, "{:?}", began.elapsed());
    }

    #[test]
    fn enter_puts_it_on_every_layer_selected() {
        let (mut bench, mut s) = (Bench::new(), three());
        (s.chosen, s.picked) = (Some(0), [0, 2].into());
        let steps = s.history.steps().0;
        asked(&mut bench, &mut s, "gb");
        play(&mut bench, &mut s, vec![press(Key::Enter, Modifiers::NONE)]);
        assert!(s.quick.is_none(), "closed");
        assert_eq!([0, 1, 2].map(|i| has(&s, i, "Gaussian Blur")), [true, false, true]);
        assert_eq!(s.history.steps().0, steps + 1, "one step to undo");
        assert_eq!(s.scene.layers.len(), 3);
    }

    /// Shift+Enter leaves it open, what was typed chosen to be typed over; the arrows go to
    /// another, and round.
    #[test]
    fn several_are_put_on_one_after_another() {
        let (mut bench, mut s) = (Bench::new(), three());
        s.chosen = Some(1);
        asked(&mut bench, &mut s, "glow");
        play(&mut bench, &mut s, vec![press(Key::Enter, SHIFT), vec![], typed("fill"), vec![]]);
        assert_eq!(s.quick.as_ref().map(|q| q.text.as_str()), Some("fill"), "typed over");
        play(&mut bench, &mut s, vec![press(Key::ArrowDown, Modifiers::NONE), press(Key::ArrowUp, Modifiers::NONE), press(Key::Enter, SHIFT)]);
        assert!(s.quick.is_some() && has(&s, 1, "Glow") && has(&s, 1, "Fill"));
        // Up from the first is the last.
        play(&mut bench, &mut s, vec![typed("blur"), press(Key::ArrowUp, Modifiers::NONE)]);
        let q = s.quick.as_ref().expect("open");
        assert_eq!(q.at, names(q).len() - 1);
        play(&mut bench, &mut s, vec![press(Key::Escape, Modifiers::NONE)]);
        assert!(s.quick.is_none());
    }

    /// Ctrl+Enter: on a new Effect Layer straight over the topmost layer selected, one step;
    /// with no layer selected that is what Enter does, and a preset waits for one.
    #[test]
    fn an_effect_goes_on_a_layer_of_its_own() {
        let (mut bench, mut s) = (Bench::new(), three());
        s.chosen = Some(1);
        let steps = s.history.steps().0;
        asked(&mut bench, &mut s, "gb");
        play(&mut bench, &mut s, vec![press(Key::Enter, CTRL)]);
        assert_eq!((s.scene.layers.len(), s.chosen, s.history.steps().0), (4, Some(1), steps + 1));
        assert!(s.scene.layers[1].kind == "effect" && has(&s, 1, "Gaussian Blur") && !has(&s, 2, "Gaussian Blur"));
        assert!(s.quick.is_none());

        s.deselect();
        asked(&mut bench, &mut s, "slider");
        play(&mut bench, &mut s, vec![press(Key::Enter, Modifiers::NONE)]);
        assert_eq!((s.scene.layers.len(), s.chosen), (5, Some(0)));
        assert!(s.scene.layers[0].kind == "empty" && edit::expression_controls(&s.scene.layers[0]).len() == 1);

        s.deselect();
        let changes = s.changes;
        asked(&mut bench, &mut s, "fade in");
        play(&mut bench, &mut s, vec![press(Key::Enter, Modifiers::NONE)]);
        assert_eq!(s.changes, changes);
        assert!(s.quick.as_ref().is_some_and(|q| q.refused.is_some()), "stays, and says why");
        s.chosen = Some(2);
        play(&mut bench, &mut s, vec![press(Key::Enter, Modifiers::NONE)]);
        assert!(s.quick.is_none() && s.changes > changes && s.scene.layers.len() == 5);
    }

    /// What was taken for some letters is first when they are typed again; a favorite goes
    /// before its equals, a nickname before all, and what is hidden is not listed.
    #[test]
    fn it_learns_and_is_told() {
        let mut q = Quick { things: things(), ..Quick::default() };
        let key = |q: &Quick, name: &str| q.things.iter().find(|t| t.name == name).map(|t| t.key.clone()).expect(name);
        let first = |q: &Quick| names(q).swap_remove(0);
        q.text = "slide".into();
        assert_eq!(first(&q), "Slide Up In", "the shortest");
        let (down, left) = (key(&q, "Slide Down In"), key(&q, "Slide In From Left"));
        q.kept.favorites.push(down.clone());
        assert_eq!(first(&q), "Slide Down In");
        q.kept.learn(&Typed::of("Slide "), &left);
        assert_eq!(first(&q), "Slide In From Left");
        q.text = "sl".into();
        assert_eq!(first(&q), "Slide In From Left", "and for the beginning of it");
        q.kept.set_nick(&down, " SL ");
        assert_eq!(first(&q), "Slide Down In");
        // One nickname is one thing's; none takes it away.
        q.kept.set_nick(&left, "sl");
        assert_eq!((q.kept.nick(&down), q.kept.nick(&left)), ("", "sl"));
        q.kept.set_nick(&left, "");
        assert!(q.kept.nicknames.is_empty());
        q.kept.hidden.push(left);
        assert!(!names(&q).contains(&"Slide In From Left".to_string()));
        // Nothing typed: the favorites, then what was used last.
        q.text.clear();
        q.kept.last = vec![key(&q, "Glow"), down];
        assert_eq!(names(&q), ["Slide Down In", "Glow"]);
        q.only = Only::Presets;
        assert!(names(&q).len() > 20 && !names(&q).contains(&"Glow".to_string()), "all there are of one kind");
        // As it is kept and read again.
        let pairs_of = [("sl".to_string(), "preset:own:Slide Down In".to_string())];
        assert_eq!(pairs(joined(&pairs_of)), pairs_of);
    }

    /// A nickname typed where the letters were: Enter keeps it, Escape lets it go, and either
    /// goes back to the list.
    #[test]
    fn a_nickname_is_typed_in_the_same_field() {
        let (mut bench, mut s) = (Bench::new(), three());
        s.chosen = Some(0);
        asked(&mut bench, &mut s, "gaussian");
        let quick = |s: &State| s.quick.as_ref().map(|q| (q.text.clone(), q.naming.as_ref().map(|n| n.1.clone()), q.kept.nicknames.clone())).expect("open");
        for (last, nicknames) in [(Key::Escape, vec![]), (Key::Enter, vec![("soft".to_string(), "effect:Gaussian Blur".to_string())])] {
            let q = s.quick.as_mut().expect("open");
            let i = q.things.iter().position(|t| t.name == "Gaussian Blur").expect("there");
            q.act(&mut State::for_tests(), Ask::Name(i));
            play(&mut bench, &mut s, vec![vec![], typed("soft"), vec![]]);
            assert_eq!(quick(&s), ("gaussian".into(), Some("soft".into()), vec![]));
            play(&mut bench, &mut s, vec![press(last, Modifiers::NONE)]);
            assert_eq!(quick(&s), ("gaussian".into(), None, nicknames));
        }
        // What was typed before is chosen, to be typed over.
        play(&mut bench, &mut s, vec![typed("so"), vec![]]);
        assert_eq!(quick(&s).0, "so");
        assert_eq!(names(s.quick.as_ref().expect("open"))[0], "Gaussian Blur");
        play(&mut bench, &mut s, vec![press(Key::Enter, Modifiers::NONE)]);
        assert!(has(&s, 0, "Gaussian Blur"));
    }

    /// Its shortcut opens it, also while a field has the keyboard, and closes it; held down it
    /// does neither again. A press beside it closes it.
    #[test]
    fn its_shortcut_opens_and_closes_it() {
        let (mut bench, mut s) = (Bench::new(), three());
        let space = |pressed| vec![Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers: CTRL }];
        let mut turn = |s: &mut State, events: Vec<Event>| {
            bench.frame(events, |ui| {
                keys(ui.ctx());
                if !crate::modal::open(ui.ctx()) {
                    crate::menus::keys(ui.ctx(), s);
                }
                frame(ui.ctx(), s);
            });
            s.quick.is_some()
        };
        assert!(!turn(&mut s, vec![moved(60.0, 60.0)]));
        assert!(turn(&mut s, space(true)));
        assert!(turn(&mut s, space(true)) && turn(&mut s, space(true)) && turn(&mut s, space(false)));
        assert!(!turn(&mut s, space(true)));
        assert!(!turn(&mut s, space(true)) && !turn(&mut s, space(true)) && !turn(&mut s, space(false)));
        assert!(turn(&mut s, press(Key::Space, CTRL)) && turn(&mut s, vec![]));
        assert!(!turn(&mut s, vec![button(395.0, 295.0, true)]), "a press beside it");
    }

    /// The Enter that put an effect on, still held once the window is gone, is not one for the
    /// panels: there it names the layer anew.
    #[test]
    fn a_held_enter_ends_with_it() {
        let mut bench = Bench::new();
        let enter = |pressed| vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }];
        let mut left = |events: Vec<Event>| {
            let mut seen = false;
            bench.frame(events, |ui| {
                keys(ui.ctx());
                seen = ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: Key::Enter, pressed: true, .. })));
            });
            seen
        };
        assert!(left(enter(true)));
        assert!(!left(enter(true)) && !left(enter(true)) && !left(enter(false)));
        assert!(left(enter(true)), "pressed anew");
    }

    #[test]
    fn it_stands_at_the_pointer_and_whole_on_the_screen() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let size = Vec2::new(440.0, 340.0);
        assert_eq!(stands(Some(Pos2::new(700.0, 300.0)), screen, size, false), Pos2::new(664.0, 281.0));
        assert_eq!(stands(Some(Pos2::new(1595.0, 895.0)), screen, size, false), Pos2::new(1152.0, 552.0));
        assert_eq!(stands(Some(Pos2::new(2.0, 2.0)), screen, size, false), Pos2::new(8.0, 8.0));
        // For a finger, or with the pointer out of the window: in the middle, near the top.
        for at in [stands(Some(Pos2::new(700.0, 600.0)), screen, size, true), stands(None, screen, size, false)] {
            assert_eq!(at, Pos2::new(580.0, 60.0));
        }
        // A window smaller than it: its top left corner is on it.
        assert_eq!(stands(None, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), size, false), Pos2::new(8.0, 8.0));
    }
}
