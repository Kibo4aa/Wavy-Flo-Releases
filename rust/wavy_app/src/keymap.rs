//! The keyboard's shortcuts (main.cpp's setupShortcuts and shortcutDialog,
//! Edit > Keyboard Shortcuts...): every command the keys reach, by name,
//! with its own shortcut and the one the person set instead -- kept as Qt
//! kept them, "shortcuts/<id>" in the settings, written as Qt writes a key
//! ("Ctrl+Shift+E"), an empty one for none.
//!
//! The program's keys are written for the shortcuts as they come. A key the
//! person moved is turned into the one it stands for before they are read,
//! and a shortcut moved away from a key lets that key go -- so every command
//! follows, wherever its key is read.

use crate::modal::ShowModal as _;
use std::sync::RwLock;

use eframe::egui::{self, Key, Modifiers, RichText};
use wavy_script::V;

use crate::app::State;
use crate::theme;

/// A command the keys reach: its id (as Qt names it in the settings), its
/// name, and its own shortcut.
pub struct Binding {
    pub id: &'static str,
    pub name: &'static str,
    pub default: &'static str,
}

const fn b(id: &'static str, name: &'static str, default: &'static str) -> Binding {
    Binding { id, name, default }
}

/// Effect > Quick Effects..., among the commands.
pub const QUICK: &str = "action/Effects/Quick Effects";

/// Every command with a shortcut of its own.
pub const BINDINGS: &[Binding] = &[
    b("action/File/New", "File / New Project", "Ctrl+N"),
    b("action/File/Open Project…", "File / Open Project…", "Ctrl+O"),
    b("action/File/Save Project", "File / Save Project", "Ctrl+S"),
    b("action/File/Save Project As…", "File / Save Project As…", "Ctrl+Shift+S"),
    b("action/File/Project Settings…", "File / Project Settings…", "Ctrl+Alt+Shift+K"),
    b("action/File/Add Selected Items to Main", "File / Add Selected Items to Main", "Ctrl+/"),
    b("action/File/Import image / video", "File / Import Image / Video", "Ctrl+I"),
    b("action/File/Add to Render Queue", "File / Add to Render Queue", "Ctrl+M"),
    b("action/File/Render Queue…", "File / Render Queue…", "Ctrl+Alt+M"),
    b("action/Edit/Undo", "Edit / Undo", "Ctrl+Z"),
    b("action/Edit/Redo", "Edit / Redo", "Ctrl+Shift+Z"),
    b("action/Edit/Cut", "Edit / Cut", "Ctrl+X"),
    b("action/Edit/Copy", "Edit / Copy", "Ctrl+C"),
    b("action/Edit/Paste", "Edit / Paste", "Ctrl+V"),
    b("action/Edit/Paste at Original Time", "Edit / Paste at Original Time", "Ctrl+Alt+V"),
    b("action/Edit/Duplicate layer", "Edit / Duplicate", "Ctrl+D"),
    b("action/Edit/Split layer at playhead", "Edit / Split Layer at Playhead", "Ctrl+Shift+D"),
    b("action/Edit/Delete selection", "Edit / Delete", "Del"),
    b("action/Edit/Select All", "Edit / Select All", "Ctrl+A"),
    b("action/Edit/Deselect All", "Edit / Deselect All", "Ctrl+Shift+A"),
    b("action/Edit/Select Next Layer", "Edit / Select Next Layer", "Ctrl+Down"),
    b("action/Edit/Select Previous Layer", "Edit / Select Previous Layer", "Ctrl+Up"),
    b("action/Edit/Add Next Layer to Selection", "Edit / Add Next Layer to Selection", "Ctrl+Shift+Down"),
    b("action/Edit/Add Previous Layer to Selection", "Edit / Add Previous Layer to Selection", "Ctrl+Shift+Up"),
    b("action/Edit/Trim layer in to playhead", "Edit / Trim Layer In to Playhead", "Alt+["),
    b("action/Edit/Trim layer out to playhead", "Edit / Trim Layer Out to Playhead", "Alt+]"),
    b("action/Edit/Move layer in to playhead", "Edit / Move Layer In to Playhead", "["),
    b("action/Edit/Move layer out to playhead", "Edit / Move Layer Out to Playhead", "]"),
    b("action/Edit/Keyframes 1 Frame Later", "Animation / Keyframes 1 Frame Later", "Alt+Right"),
    b("action/Edit/Keyframes 1 Frame Earlier", "Animation / Keyframes 1 Frame Earlier", "Alt+Left"),
    b("action/Edit/Keyframes 10 Frames Later", "Animation / Keyframes 10 Frames Later", "Alt+Shift+Right"),
    b("action/Edit/Keyframes 10 Frames Earlier", "Animation / Keyframes 10 Frames Earlier", "Alt+Shift+Left"),
    b("action/Edit/Stretch / Shrink Keyframes…", "Animation / Stretch / Shrink Keyframes…", "Alt+S"),
    b("action/Main/Settings", "Main / Main Settings", "Ctrl+K"),
    b("action/Main/Title/Action Safe", "View / Title / Action Safe", "'"),
    b("action/Main/Show Layer Controls", "View / Layer Outline and Handles", "Ctrl+Shift+H"),
    b("action/Main/Previous Keyframe / Marker", "Main / Previous Keyframe / Marker", "J"),
    b("action/Main/Next Keyframe / Marker", "Main / Next Keyframe / Marker", "K"),
    b("action/Main/Go to Time…", "Main / Go to Time…", "Alt+Shift+J"),
    b("action/Main/Play Range Start", "Main / Play Range Start", "B"),
    b("action/Main/Play Range End", "Main / Play Range End", "N"),
    b("action/Main/Play Range to Selected Layers", "Main / Play Range to Selected Layers", "Ctrl+Alt+B"),
    b("action/Main/Go to Play Range Start", "Main / Go to Play Range Start", "Shift+Home"),
    b("action/Main/Go to Play Range End", "Main / Go to Play Range End", "Shift+End"),
    b("action/Main/Take Snapshot", "View / Take Snapshot", "Shift+F5"),
    b("action/Layer/Pre-compose / Group Layers…", "Layer / Pre-compose / Group Layers…", "Ctrl+G"),
    b("action/Layer/Ungroup", "Layer / Ungroup", "Ctrl+Shift+G"),
    b("action/Layer/Put into New Layer Struktur", "Layer / Put into New Layer Struktur", "Ctrl+Alt+G"),
    b("action/Layer/Take out of Layer Struktur", "Layer / Take out of Layer Struktur", "Ctrl+Alt+Shift+G"),
    b("action/Layer/Lock Layer", "Layer / Lock Layer", "Ctrl+L"),
    b("action/Layer/Unlock All Layers", "Layer / Unlock All Layers", "Ctrl+Shift+L"),
    b("action/Layer/Hide Other Layers", "Layer / Hide Other Layers", "Ctrl+Alt+Shift+V"),
    b("action/Transform/Fit to Main", "Layer / Transform / Fit to Main", "Ctrl+Alt+F"),
    b("action/Transform/Fit to Main Height", "Layer / Transform / Fit to Main Height", "Ctrl+Alt+Shift+H"),
    b("action/Transform/Center Anchor in Layer Content", "Layer / Transform / Center Anchor in Layer Content", "Ctrl+Alt+Home"),
    b("action/Time/Time Stretch...", "Layer / Time / Time Stretch...", "Ctrl+Alt+R"),
    b("action/Layer/Go to Layer In-Point", "Layer / Go to Layer In-Point", "I"),
    b("action/Layer/Go to Layer Out-Point", "Layer / Go to Layer Out-Point", "O"),
    b("action/Layer/Move Layer 1 Frame Later", "Layer / Move Layer 1 Frame Later", "Alt+PgUp"),
    b("action/Layer/Move Layer 1 Frame Earlier", "Layer / Move Layer 1 Frame Earlier", "Alt+PgDown"),
    b("action/Layer/Move Layer 10 Frames Later", "Layer / Move Layer 10 Frames Later", "Alt+Shift+PgUp"),
    b("action/Layer/Move Layer 10 Frames Earlier", "Layer / Move Layer 10 Frames Earlier", "Alt+Shift+PgDown"),
    b("action/Arrange/Bring to Front", "Layer / Arrange / Bring to Front", "Ctrl+Shift+]"),
    b("action/Arrange/Bring Forward", "Layer / Arrange / Bring Forward", "Ctrl+]"),
    b("action/Arrange/Send Backward", "Layer / Arrange / Send Backward", "Ctrl+["),
    b("action/Arrange/Send to Back", "Layer / Arrange / Send to Back", "Ctrl+Shift+["),
    b("action/Animation/Toggle Hold Keyframe", "Animation / Toggle Hold Keyframe", "Ctrl+Alt+H"),
    b("action/Animation/Graph Editor", "Animation / Graph Editor", "Shift+F3"),
    b("action/Effects/Remove All Effects", "Effect / Remove All Effects", "Ctrl+Shift+E"),
    b("action/Effects/Apply Last Effect", "Effect / Apply Last Effect", "Ctrl+Alt+Shift+E"),
    b(QUICK, "Effect / Quick Effects…", "Ctrl+Space"),
    b("key/F9", "Easy Ease", "F9"),
    b("key/Shift+F9", "Easy Ease In", "Shift+F9"),
    b("key/Ctrl+Shift+F9", "Easy Ease Out", "Ctrl+Shift+F9"),
    b("key/Space", "Play / Pause", "Space"),
    b("key/Home", "First frame", "Home"),
    b("key/End", "Last frame", "End"),
    b("key/PgDown", "Next frame", "PgDown"),
    b("key/PgUp", "Previous frame", "PgUp"),
    b("key/Ctrl+T", "Type tool", "Ctrl+T"),
    b("key/V", "Selection tool", "V"),
    b("key/H", "Hand tool", "H"),
    b("key/Z", "Zoom tool", "Z"),
    b("key/W", "Rotation tool", "W"),
    b("key/Y", "Anchor Point tool", "Y"),
    b("key/G", "Pen tool", "G"),
    b("key/D", "Pin tool", "D"),
    b("key/Q", "Shape tool (Rectangle, Ellipse, Polygon, Star)", "Q"),
];

/// A shortcut: the modifiers held (Ctrl, Alt, Shift) and the key.
pub type Chord = (bool, bool, bool, Key);

/// A key as Qt writes it in a key sequence: "PgUp", "Del", "Up", "'", "]".
fn key_name(key: Key) -> &'static str {
    match key {
        Key::PageUp => "PgUp",
        Key::PageDown => "PgDown",
        Key::Delete => "Del",
        Key::Escape => "Esc",
        Key::Enter => "Return",
        Key::Insert => "Ins",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::Quote => "'",
        Key::Slash => "/",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backslash => "\\",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Semicolon => ";",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Backtick => "`",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        other => other.name(),
    }
}

/// A shortcut as Qt writes it (QKeySequence::PortableText).
pub fn text_of(c: Chord) -> String {
    let (ctrl, alt, shift, key) = c;
    let mut out = String::new();
    if ctrl {
        out += "Ctrl+";
    }
    if alt {
        out += "Alt+";
    }
    if shift {
        out += "Shift+";
    }
    out + key_name(key)
}

/// A shortcut read as Qt writes it; none for an empty one or one not read.
pub fn chord_of(text: &str) -> Option<Chord> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // "Ctrl++" ends in the key "+"; a lone "+" is that key too.
    let (mods, key) = match text.strip_suffix("++") {
        Some(m) => (m, "+"),
        None => text.rsplit_once('+').filter(|(_, k)| !k.is_empty()).unwrap_or(("", text)),
    };
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        match m.to_lowercase().as_str() {
            "ctrl" | "control" | "meta" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => return None,
        }
    }
    let name = match key {
        "PgUp" => "PageUp",
        "PgDown" => "PageDown",
        "Del" => "Delete",
        "Ins" => "Insert",
        other => other,
    };
    Key::from_name(name).map(|k| (ctrl, alt, shift, k))
}

/// The shortcuts the person set instead of a command's own, by id: none for
/// a command left as it is, Some(None) for one with no shortcut at all.
static SET: RwLock<Option<Vec<(usize, Option<Chord>)>>> = RwLock::new(None);

/// What the settings hold, read once and again after the dialog saves.
fn changed() -> Vec<(usize, Option<Chord>)> {
    if let Some(set) = SET.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return set.clone();
    }
    let mut set = Vec::new();
    for (i, b) in BINDINGS.iter().enumerate() {
        if wavy_script::settings::app_have("shortcuts", b.id) {
            let now = match wavy_script::settings::app_get("shortcuts", b.id) {
                V::Str(t) => chord_of(&t.to_string()),
                _ => None,
            };
            if now != chord_of(b.default) {
                set.push((i, now));
            }
        }
    }
    *SET.write().unwrap_or_else(|e| e.into_inner()) = Some(set.clone());
    set
}

/// A command's shortcut now.
pub fn current(i: usize) -> Option<Chord> {
    changed().into_iter().find(|(k, _)| *k == i).map_or_else(|| chord_of(BINDINGS[i].default), |(_, c)| c)
}

/// A menu item's label, "Name\tShortcut", with the shortcut its command has
/// now (as Qt's menus show the action's own): the command whose shortcut
/// as it came is the one written, as remapped -- or none, if taken away.
pub fn label(text: &str) -> String {
    label_by(text, current)
}

fn label_by(text: &str, now: impl Fn(usize) -> Option<Chord>) -> String {
    let Some((name, default)) = text.split_once('\t') else { return text.to_string() };
    let command = BINDINGS.iter().position(|b| b.default == default && b.id.starts_with("action/")).or_else(|| BINDINGS.iter().position(|b| b.default == default));
    match command {
        Some(i) => match now(i) {
            Some(c) => format!("{name}\t{}", text_of(c)),
            None => name.to_string(),
        },
        None => text.to_string(),
    }
}

// ---- A shortcut for a command that has none of its own -------------------------------------

/// What an effect goes by among the commands: this, then its name in projects.
pub const EFFECT: &str = "effect:";
/// And an animation preset: this, then its key (presets::key_of).
pub const PRESET: &str = "preset:";

/// The shortcuts given to commands that come without one: the command -- a
/// menu's whole path, "Layer/New/Add Text Layer", [`EFFECT`] and an effect's
/// name, or [`PRESET`] and a preset's key -- and its keys.
static OWN: RwLock<Option<Vec<(String, Chord)>>> = RwLock::new(None);

fn own() -> Vec<(String, Chord)> {
    if let Some(set) = OWN.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return set.clone();
    }
    let set = match wavy_script::settings::app_get("shortcuts", "more") {
        V::Str(t) if !cfg!(test) => own_of(&t.to_string()),
        _ => Vec::new(),
    };
    *OWN.write().unwrap_or_else(|e| e.into_inner()) = Some(set.clone());
    set
}

/// As they are kept: "Ctrl+Alt+1 <command>", one to a line.
fn own_of(text: &str) -> Vec<(String, Chord)> {
    text.lines().filter_map(|line| line.split_once(' ')).filter_map(|(keys, command)| chord_of(keys).map(|c| (command.to_string(), c))).collect()
}

fn own_text(set: &[(String, Chord)]) -> String {
    set.iter().map(|(command, c)| format!("{} {command}", text_of(*c))).collect::<Vec<_>>().join("\n")
}

/// The shortcut given to `command`; "" for none.
pub fn keys_for(command: &str) -> String {
    own().iter().find(|(c, _)| c == command).map_or_else(String::new, |(_, k)| text_of(*k))
}

/// The shortcut given to the menu item `name`; "" for none.
pub fn own_keys(name: &str) -> String {
    own().iter().find(|(c, _)| c.strip_suffix(name).is_some_and(|menu| menu.ends_with('/'))).map_or_else(String::new, |(_, k)| text_of(*k))
}

/// The commands whose given shortcut was pressed, their keys taken. While a
/// field has the keyboard, only those with Ctrl or Alt.
pub fn own_pressed(ctx: &egui::Context, typing: bool) -> Vec<String> {
    let set = own();
    if set.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            let egui::Event::Key { key, modifiers, physical_key, pressed: true, .. } = e else { return true };
            if *physical_key == Some(AS_IT_CAME) {
                return true;
            }
            let now = chord_of_event(*modifiers, *key);
            let hit = set.iter().find(|(_, c)| *c == now).filter(|_| !typing || now.0 || now.1);
            out.extend(hit.map(|(command, _)| command.clone()));
            hit.is_none()
        });
    });
    out
}

/// Every command there is no binding for: its name in the shortcuts, how the
/// dialog lists it, and the keys it comes with, where it has some all the same.
fn others() -> Vec<(String, String, Option<Chord>)> {
    let mut out: Vec<(String, String, Option<Chord>)> = Vec::new();
    for (path, entry) in crate::menus::commands() {
        let keys = entry.keys();
        // Those with keys of the table above are listed there.
        if !keys.is_empty() && BINDINGS.iter().any(|b| b.default == keys) {
            continue;
        }
        let name = path.replace('/', " / ").replace("  /  ", " / ");
        out.push((path, name, chord_of(keys)));
    }
    for (category, effects) in crate::effects::browser_categories() {
        out.extend(effects.into_iter().map(|(label, id)| (format!("{EFFECT}{id}"), format!("Effect / {category} / {label}"), None)));
    }
    for preset in crate::presets::all_presets() {
        let group = if preset.group.is_empty() { "My Presets" } else { preset.group };
        out.push((format!("{PRESET}{}", crate::presets::key_of(&preset)), format!("Animation Preset / {group} / {}", preset.name), None));
    }
    out
}

/// The place on a keyboard of a key that is on none: it stands for the command that has it as
/// the program comes, whatever the person has moved to it since (the tiles of touch/mouse.rs).
pub const AS_IT_CAME: Key = Key::F35;

/// Whether `key` was pressed with just these modifiers, and takes it: Qt's
/// shortcuts match exactly, where egui's let an extra Shift or Alt through
/// (Ctrl+Shift+C would copy). A sign typed with Shift or without (+, =) lets
/// Shift be.
pub fn pressed(i: &mut egui::InputState, modifiers: Modifiers, key: Key) -> bool {
    use Key::*;
    let sign = matches!(key, Colon | Comma | Backslash | Slash | Pipe | Questionmark | Exclamationmark | OpenBracket | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick | Minus | Period | Plus | Equals | Semicolon | Quote);
    let ctrl = |m: Modifiers| m.ctrl || m.command;
    let mut found = false;
    i.events.retain(|e| {
        let hit = matches!(e, egui::Event::Key { key: k, modifiers: m, pressed: true, .. }
            if *k == key && ctrl(*m) == ctrl(modifiers) && m.alt == modifiers.alt && (m.shift == modifiers.shift || (sign && !modifiers.shift)));
        found |= hit;
        !hit
    });
    found
}

fn chord_of_event(modifiers: Modifiers, key: Key) -> Chord {
    (modifiers.ctrl || modifiers.command, modifiers.alt, modifiers.shift, key)
}

/// The keys pressed, as the program's own shortcuts read them: a key the
/// person moved a command to becomes that command's own, a command's own key
/// moved away (and given to no other) is let go. While a field has the
/// keyboard, only keys with Ctrl or Alt are turned, and none let go.
pub fn translate(ctx: &egui::Context) {
    let set = changed();
    if set.is_empty() {
        return;
    }
    let typing = ctx.egui_wants_keyboard_input();
    ctx.input_mut(|i| {
        i.events.retain_mut(|e| {
            let egui::Event::Key { key, modifiers, physical_key, .. } = e else { return true };
            let now = chord_of_event(*modifiers, *key);
            if *physical_key == Some(AS_IT_CAME) || typing && !now.0 && !now.1 {
                return true;
            }
            if let Some((k, _)) = set.iter().find(|(_, c)| *c == Some(now)) {
                if let Some((ctrl, alt, shift, own)) = chord_of(BINDINGS[*k].default) {
                    *key = own;
                    *modifiers = Modifiers { alt, ctrl, shift, mac_cmd: false, command: ctrl };
                }
                return true;
            }
            !set.iter().any(|(k, _)| chord_of(BINDINGS[*k].default) == Some(now))
        });
    });
}

// ---- Edit > Keyboard Shortcuts... -------------------------------------------------------

/// The dialog's state: every command's shortcut as it is being set.
pub struct Dialog {
    keys: Vec<Option<Chord>>,
    /// The commands with no shortcut of their own (`others`), what each is given.
    more: Vec<(String, String, Option<Chord>)>,
    given: Vec<Option<Chord>>,
    search: String,
    /// The command whose field is waiting for a key.
    recording: Option<usize>,
    error: String,
}

impl Dialog {
    /// The shortcut of row `i`: those that come with one, then the others.
    fn slot(&mut self, i: usize) -> &mut Option<Chord> {
        let own = self.keys.len();
        if i < own { &mut self.keys[i] } else { &mut self.given[i - own] }
    }
}

/// Whether the dialog is open: the program's keys wait while it records one.
pub fn open(s: &mut State) {
    let (more, set) = (others(), own());
    let given = more.iter().map(|(command, ..)| set.iter().find(|(c, _)| c == command).map(|(_, k)| *k)).collect();
    s.keymap = Some(Dialog { keys: (0..BINDINGS.len()).map(current).collect(), more, given, search: String::new(), recording: None, error: String::new() });
}

/// [`open`] at one command -- of the table by its id, or of the others by its
/// name among them -- its field waiting for the keys.
pub fn open_at(s: &mut State, command: &str) {
    open(s);
    let Some(d) = s.keymap.as_mut() else { return };
    let own = BINDINGS.iter().position(|b| b.id == command).map(|i| (i, BINDINGS[i].name.to_string()));
    let row = own.or_else(|| d.more.iter().position(|m| m.0 == command).map(|i| (BINDINGS.len() + i, d.more[i].1.clone())));
    if let Some((i, name)) = row {
        (d.search, d.recording) = (name, Some(i));
    }
}

/// What to say of a shortcut two commands have; none where there is none.
fn twice(d: &Dialog) -> Option<String> {
    let table = d.keys.iter().zip(BINDINGS).filter_map(|(k, b)| k.map(|k| (k, b.name)));
    let fixed = d.more.iter().filter_map(|m| m.2.map(|k| (k, m.1.as_str())));
    let given = d.more.iter().zip(&d.given).filter_map(|(m, k)| k.map(|k| (k, m.1.as_str())));
    let mut used: Vec<(Chord, &str)> = Vec::new();
    // (Two that come with the same keys, one after the other, are not the
    // person's to part: only what is set here is looked at against them.)
    used.extend(fixed);
    for (k, name) in table.chain(given) {
        if let Some((_, other)) = used.iter().find(|(c, had)| *c == k && *had != name) {
            return Some(format!("Shortcut {} is assigned to {other} and {name}. Change one of these shortcuts.", text_of(k)));
        }
        used.push((k, name));
    }
    None
}

/// The dialog, each frame. True while it is open (the program's own keys
/// wait, so a key typed into it does not run).
pub fn frame(ctx: &egui::Context, s: &mut State) -> bool {
    let Some(d) = s.keymap.as_mut() else { return false };
    // A key pressed while a field records: that field's shortcut.
    if let Some(i) = d.recording {
        let got = ctx.input_mut(|input| {
            let mut found = None;
            input.events.retain(|e| match e {
                egui::Event::Key { key, modifiers, pressed: true, .. } if found.is_none() => {
                    found = Some(chord_of_event(*modifiers, *key));
                    false
                }
                egui::Event::Key { .. } | egui::Event::Text(_) => false,
                _ => true,
            });
            found
        });
        if let Some(chord) = got {
            if chord.3 == Key::Escape && !chord.0 && !chord.1 && !chord.2 {
                d.recording = None;
            } else {
                *d.slot(i) = Some(chord);
                d.recording = None;
                d.error.clear();
            }
        }
    }
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Keyboard Shortcuts").default_size([650.0, 620.0]).collapsible(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label("Click a shortcut field, then press a key combination. Clear the field to disable it. Every menu command and effect can have one.");
        let search = ui.add(egui::TextEdit::singleline(&mut d.search).hint_text("Search commands\u{2026}").desired_width(f32::INFINITY));
        if crate::modal::first_field(ui) {
            search.request_focus();
        }
        let query = d.search.to_lowercase();
        // 620 high as the Qt dialog, less where the window is small.
        let room = (ui.ctx().content_rect().height() - 180.0).clamp(160.0, 495.0);
        egui::ScrollArea::vertical().max_height(room).auto_shrink([false, false]).show(ui, |ui| {
            // Command stretches, Shortcut is as wide as its field and button.
            let command = (ui.available_width() - 222.0).max(160.0);
            egui::Grid::new("keyboard shortcuts").num_columns(2).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.allocate_ui(egui::vec2(command, 18.0), |ui| {
                    ui.set_min_width(command);
                    ui.label(RichText::new("Command").strong());
                });
                ui.label(RichText::new("Shortcut").strong());
                ui.end_row();
                let names: Vec<(String, Option<Chord>)> = BINDINGS.iter().map(|b| (b.name.to_string(), None)).chain(d.more.iter().map(|m| (m.1.clone(), m.2))).collect();
                for (i, (name, comes_with)) in names.iter().enumerate() {
                    if !query.is_empty() && !name.to_lowercase().contains(&query) {
                        continue;
                    }
                    let tip = comes_with.map(|c| format!("Always {}; what is set here is a second one.", text_of(c)));
                    let name = ui.label(name);
                    if let Some(tip) = tip {
                        name.on_hover_text(tip);
                    }
                    ui.horizontal(|ui| {
                        let now = *d.slot(i);
                        let shown = if d.recording == Some(i) { "Press a key\u{2026}".to_string() } else { now.map(text_of).unwrap_or_default() };
                        let field = ui.add(egui::Button::new(RichText::new(shown).monospace()).min_size(egui::vec2(170.0, 0.0)).selected(d.recording == Some(i)));
                        if field.clicked() {
                            d.recording = if d.recording == Some(i) { None } else { Some(i) };
                        }
                        if now.is_some() && ui.small_button("\u{2715}").on_hover_text("No shortcut").clicked() {
                            *d.slot(i) = None;
                            d.recording = None;
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if !d.error.is_empty() {
            ui.label(RichText::new(&d.error).color(theme::hex(0xFFB84D)));
        }
        let mut restore = false;
        match crate::modal::ok_cancel_after(ui, "Save", true, |ui| restore = ui.button("Restore Defaults").clicked()) {
            Some(true) => answer = Some(1),
            Some(false) => answer = Some(0),
            None => {}
        }
        if restore {
            answer = Some(2);
        }
    });
    match answer {
        Some(2) => {
            d.keys = BINDINGS.iter().map(|b| chord_of(b.default)).collect();
            d.given.fill(None);
            d.error.clear();
        }
        Some(1) => {
            // A shortcut given to two commands: said, not saved.
            if let Some(error) = twice(d) {
                d.error = error;
                return true;
            }
            for (i, k) in d.keys.iter().enumerate() {
                wavy_script::settings::app_set("shortcuts", BINDINGS[i].id, &V::from(k.map(text_of).unwrap_or_default().as_str()));
            }
            let given: Vec<(String, Chord)> = d.more.iter().zip(&d.given).filter_map(|(m, k)| k.map(|k| (m.0.clone(), k))).collect();
            wavy_script::settings::app_set("shortcuts", "more", &V::from(own_text(&given)));
            *OWN.write().unwrap_or_else(|e| e.into_inner()) = Some(given);
            *SET.write().unwrap_or_else(|e| e.into_inner()) = None;
            s.keymap = None;
            s.status = "Keyboard shortcuts saved.".into();
            return true;
        }
        Some(_) => {
            s.keymap = None;
            return true;
        }
        None => {}
    }
    if !open {
        s.keymap = None;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command that comes without a shortcut is given one: kept, shown and
    /// run by it, never one another command has.
    #[test]
    fn any_command_can_have_a_shortcut() {
        let more = others();
        assert!(more.len() > 100, "{}", more.len());
        let at = more.iter().position(|m| m.0.ends_with("/Loop Playback")).expect("a command with no keys");
        let mut d = Dialog { keys: BINDINGS.iter().map(|b| chord_of(b.default)).collect(), given: vec![None; more.len()], more, search: String::new(), recording: None, error: String::new() };
        assert_eq!(twice(&d), None);
        *d.slot(BINDINGS.len() + at) = chord_of("Ctrl+S");
        assert!(twice(&d).is_some_and(|e| e.contains("Save Project") && e.contains("Loop Playback")), "{:?}", twice(&d));
        *d.slot(BINDINGS.len() + at) = chord_of("Ctrl+Alt+9");
        assert_eq!(twice(&d), None);
        let set = own_of(&own_text(&[(d.more[at].0.clone(), chord_of("Ctrl+Alt+9").expect("reads")), (format!("{EFFECT}Glow"), chord_of("Ctrl+Alt+0").expect("reads"))]));
        assert_eq!(set.len(), 2);
        *OWN.write().unwrap() = Some(set);
        assert_eq!((own_keys("Loop Playback").as_str(), own_keys("Playback").as_str()), ("Ctrl+Alt+9", ""));
        assert_eq!(keys_for("effect:Glow"), "Ctrl+Alt+0");
        let ctx = egui::Context::default();
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers { ctrl: true, command: true, alt: true, ..Default::default() } };
        let mut s = State::for_tests();
        let once = s.viewer.shows.play_once;
        let input = egui::RawInput { events: vec![press(Key::Num9), press(Key::Num8)], ..Default::default() };
        let mut ran = Vec::new();
        ctx.run_ui(input, |ui| ran.extend(own_pressed(ui.ctx(), true))).textures_delta.clear();
        assert_eq!(ran.len(), 1, "{ran:?}");
        assert_eq!(crate::menus::menu_command(&mut s, &ran[0], false), Some(true));
        assert_eq!(s.viewer.shows.play_once, once, "asked, not run");
        *OWN.write().unwrap() = Some(Vec::new());
    }

    /// Every command's own shortcut reads, none twice, and reads back as written.
    #[test]
    fn menus_show_the_shortcut_a_command_has_now() {
        let save = BINDINGS.iter().position(|b| b.id == "action/File/Save Project").expect("Save");
        let as_came = |i: usize| chord_of(BINDINGS[i].default);
        assert_eq!(label_by("Save\tCtrl+S", as_came), "Save\tCtrl+S");
        let moved = |i: usize| if i == save { chord_of("Ctrl+Alt+S") } else { as_came(i) };
        assert_eq!(label_by("Save\tCtrl+S", moved), "Save\tCtrl+Alt+S");
        let gone = |i: usize| if i == save { None } else { as_came(i) };
        assert_eq!(label_by("Save\tCtrl+S", gone), "Save");
        // A label with no shortcut, or one no command has, is left as it is.
        assert_eq!(label_by("Exit", as_came), "Exit");
        assert_eq!(label_by("Odd\tCtrl+Alt+Shift+F12", as_came), "Odd\tCtrl+Alt+Shift+F12");
    }

    #[test]
    fn a_shortcut_takes_only_its_own_modifiers() {
        let event = |modifiers: Modifiers, key: Key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let ctrl_shift = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
        let mut i = egui::InputState::default();
        i.events = vec![event(ctrl_shift, Key::C), event(Modifiers::SHIFT, Key::Plus)];
        assert!(!pressed(&mut i, Modifiers::COMMAND, Key::C), "Ctrl+Shift+C is not Ctrl+C");
        assert!(pressed(&mut i, Modifiers::COMMAND | Modifiers::SHIFT, Key::C));
        assert!(!pressed(&mut i, Modifiers::COMMAND | Modifiers::SHIFT, Key::C), "taken once");
        // + needs Shift on most keyboards.
        assert!(pressed(&mut i, Modifiers::NONE, Key::Plus));
    }

    #[test]
    fn the_shortcuts_read_as_qt_writes_them() {
        let mut seen = Vec::new();
        for b in BINDINGS {
            let c = chord_of(b.default).unwrap_or_else(|| panic!("{} does not read", b.default));
            assert_eq!(text_of(c), b.default, "{}", b.name);
            assert!(!seen.contains(&c), "{} twice", b.default);
            seen.push(c);
        }
        assert_eq!(chord_of("Ctrl+Alt+Shift+K"), Some((true, true, true, Key::K)));
        assert_eq!(chord_of("Alt+PgDown"), Some((false, true, false, Key::PageDown)));
        assert_eq!(chord_of("Ctrl+/"), Some((true, false, false, Key::Slash)));
        assert_eq!(chord_of(""), None);
        assert_eq!(chord_of("Hyper+K"), None);
    }
}
