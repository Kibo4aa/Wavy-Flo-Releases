//! A mouse on the screen, and the keys that go with it.
//!
//! The panels are made for a pointer that hovers, a second button, a wheel, and Shift, Ctrl
//! and Alt under the other hand. A finger has none of these, and hides what it touches. Here
//! they are, on a small plate over the panels that is pushed to where it is not in the way: a
//! pad that moves an arrow, as a laptop's does (a touch on it is a click, a second one held
//! on to is a drag, two fingers scroll); the two buttons, held as long as the finger is on
//! them; the wheel, which goes on for a while when it is flicked; and the three keys, for the
//! next click, or locked, or for as long as they are held. On its other side is what only a
//! keyboard has: the properties of a layer by their letters, trimming, the frames.
//!
//! Nothing below it knows of it. The window keeps what comes down on the plate aside
//! (`system::aside`), so it is no mouse of egui's and no finger of a pinch; from that is made
//! here what a mouse and a keyboard would have told, before egui is told of anything
//! ([`Mouse::hear`]). A finger beside it goes on touching the panels itself: the keys are
//! held for that as well, and the arrow is where it touched last.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, Stroke, TouchPhase, Vec2};

use super::look::{self, Mark, Paints};
use super::system;

/// What moved no farther on it is a touch, in a finger's points.
const STAYS: f32 = 6.0;
/// And one that was no longer than this, in seconds.
const TOUCH: f64 = 0.3;
/// After a touch on the pad so long, the next one there takes hold of what is under the arrow.
const AGAIN: f64 = 0.32;
/// A key held goes on after so long, and so often.
const REPEATS: (f64, f64) = (0.42, 0.075);
/// How far the wheel turns what is under the arrow for each point it is pulled.
const TURNS: f32 = 3.0;

/// What a tile of the other side is: its word, the keys it stands for as they come with the
/// program, and whether it goes on while it is held.
struct Tile(&'static str, &'static str, bool);

/// What is used most first.
const TILES: [Tile; 45] = [
    Tile("Undo", "Ctrl+Z", true),
    Tile("Redo", "Ctrl+Y", true),
    Tile("Delete", "Del", false),
    Tile("Copy", "Ctrl+C", false),
    Tile("Paste", "Ctrl+V", false),
    Tile("Duplicate", "Ctrl+D", false),
    Tile("Position", "P", false),
    Tile("Scale", "S", false),
    Tile("Rotation", "R", false),
    Tile("Opacity", "T", false),
    Tile("Anchor", "A", false),
    Tile("Animated", "U", false),
    Tile("Easy Ease", "F9", false),
    Tile("Key before", "J", true),
    Tile("Key after", "K", true),
    Tile("Split", "Ctrl+Shift+D", false),
    Tile("Trim In", "Alt+[", false),
    Tile("Trim Out", "Alt+]", false),
    Tile("Move In", "[", false),
    Tile("Move Out", "]", false),
    Tile("Esc", "Esc", false),
    Tile("Effects", "Ctrl+Space", false),
    Tile("Group", "Ctrl+G", false),
    Tile("Select All", "Ctrl+A", false),
    Tile("Frame \u{2212}1", "PgDown", true),
    Tile("Frame +1", "PgUp", true),
    Tile("Play", "Space", false),
    Tile("Start", "Home", false),
    Tile("End", "End", false),
    Tile("Marker", "*", false),
    Tile("Range In", "B", false),
    Tile("Range Out", "N", false),
    Tile("Fit Time", ";", false),
    Tile("Closer", "=", true),
    Tile("Farther", "-", true),
    Tile("Graph", "Shift+F3", false),
    Tile("Left", "Left", true),
    Tile("Right", "Right", true),
    Tile("Rename", "Return", false),
    Tile("Up", "Up", true),
    Tile("Down", "Down", true),
    Tile("Masks", "M", false),
    Tile("Audio", "L", false),
    Tile("Cut", "Ctrl+X", false),
    Tile("Save", "Ctrl+S", false),
];

/// The keys that are held: their words, and what they are for egui.
const HELD: [(&str, Modifiers); 3] = [("Shift", Modifiers::SHIFT), ("Ctrl", Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true }), ("Alt", Modifiers::ALT)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// By this it is pushed elsewhere.
    Grip,
    /// To its other side.
    Turn,
    Away,
    Button(PointerButton),
    Wheel,
    Pad,
    /// Shift, Ctrl or Alt.
    Held(usize),
    Tile(usize),
    /// Where there is no tile.
    List,
}

/// How a key that is held is so without a finger on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum For {
    #[default]
    Nothing,
    /// What is clicked, dragged or scrolled next.
    Next,
    /// All, until it is touched again.
    All,
}

#[derive(Debug)]
struct Finger {
    id: u64,
    part: Part,
    from: Pos2,
    at: Pos2,
    since: f64,
    moved: bool,
    /// On the pad: it came down right after a touch there. On a key that is held: something
    /// was done with it.
    more: bool,
    /// How often a tile has done what it does.
    done: u32,
}

/// Where everything on it is, in the window's points.
struct Laid {
    whole: Rect,
    /// How far it can be pushed, each way.
    way: Vec2,
    /// (The tiles as they lie before they are pushed along.)
    parts: Vec<(Part, Rect)>,
    /// The room the tiles are pushed along in, and how far they can be.
    list: Rect,
    more: f32,
    /// How large one of a finger's points is.
    unit: f32,
}

pub struct Mouse {
    /// It lies over the panels.
    pub on: bool,
    /// Its other side is up.
    keys: bool,
    /// Where it lies in the room it has: 0 to 1, each way.
    place: Vec2,
    laid: Laid,
    fingers: Vec<Finger>,
    arrow: Option<Pos2>,
    /// egui has no pointer: it is to be told of the arrow again.
    gone: bool,
    /// Something of it egui was told of last, that it is to be told is over when it is put away.
    there: bool,
    /// The button of its own that is down, and whether by the pad.
    holds: Option<(PointerButton, bool)>,
    held: [For; 3],
    /// The keys held on a keyboard that is joined, and what egui knows to be held.
    joined: Modifiers,
    told: Modifiers,
    /// When the pad was touched last.
    touched: f64,
    /// The wheel: as it is turned now (what egui was told began), how fast, and how far it
    /// was, for its picture.
    turning: bool,
    speed: f32,
    turned: f32,
    /// How far the tiles are pushed along.
    pushed: f32,
    /// The fingers on the panels themselves.
    others: Vec<u64>,
    heard: f64,
    /// The arrow has been moved: what the pad is for needs no telling.
    known: bool,
    /// The mouse's button came down on it, on a computer.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    pressed: bool,
}

impl Mouse {
    pub fn new() -> Mouse {
        let mut mouse = Mouse {
            on: false,
            keys: false,
            place: vec2(1.0, 1.0),
            laid: Laid::NOWHERE,
            fingers: Vec::new(),
            arrow: None,
            gone: true,
            there: false,
            holds: None,
            held: [For::Nothing; 3],
            joined: Modifiers::NONE,
            told: Modifiers::NONE,
            touched: f64::NEG_INFINITY,
            turning: false,
            speed: 0.0,
            turned: 0.0,
            pushed: 0.0,
            others: Vec::new(),
            heard: 0.0,
            known: false,
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            pressed: false,
        };
        if let (wavy_script::V::Str(kept), false) = (wavy_script::settings::app_get("touch", "mouse"), cfg!(test)) {
            mouse.read(&kept.to_string());
        }
        mouse
    }

    /// As it is kept: "on keys 0.98 0.9".
    fn read(&mut self, kept: &str) {
        let numbers: Vec<f32> = kept.split_whitespace().filter_map(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
        if let [x, y] = numbers[..] {
            self.place = vec2(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        }
        (self.on, self.keys) = (kept.starts_with("on "), kept.contains(" keys "));
    }

    fn written(&self) -> String {
        format!("{} {} {:.3} {:.3}", if self.on { "on" } else { "off" }, if self.keys { "keys" } else { "mouse" }, self.place.x, self.place.y)
    }

    fn keep(&self) {
        if !cfg!(test) {
            wavy_script::settings::app_set("touch", "mouse", &wavy_script::V::from(self.written().as_str()));
        }
    }

    pub fn turn(&mut self, on: bool) {
        (self.on, self.gone) = (on, true);
        self.keep();
    }

    /// The arrow is out.
    fn points(&self) -> bool {
        self.on && !self.keys
    }

    // ---- What it hears, and what it tells egui -------------------------------------

    /// The events of a pass, those that are its own made into a mouse's and a keyboard's.
    pub fn hear(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw.time.unwrap_or(self.heard + 1.0 / 60.0);
        let passed = (now - self.heard).clamp(0.001, 0.1) as f32;
        self.heard = now;
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        self.as_a_finger(raw);
        let mut out = Vec::with_capacity(raw.events.len() + 4);
        if std::mem::replace(&mut self.there, self.on) && !self.on {
            self.let_go(&mut out);
        }
        self.tell(&mut out);
        let (mut slid, mut pulled, mut scrolled) = (Vec2::ZERO, 0.0, Vec2::ZERO);
        for event in std::mem::take(&mut raw.events) {
            match event {
                Event::Touch { device_id, id, phase, pos, .. } if device_id == system::ASIDE => {
                    if self.on {
                        self.finger(id.0, phase, pos, (&mut slid, &mut pulled, &mut scrolled), &mut out);
                    }
                }
                Event::Touch { id, phase, .. } => {
                    self.others.retain(|&k| k != id.0);
                    if matches!(phase, TouchPhase::Start | TouchPhase::Move) {
                        self.others.push(id.0);
                    }
                    out.push(event);
                }
                Event::ModifiersChanged(keys) => {
                    self.joined = keys;
                    self.tell(&mut out);
                }
                // (A finger beside it while its own button is down: there is one pointer.)
                Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone if self.holds.is_some() => {}
                Event::PointerMoved(to) => {
                    (self.arrow, self.gone) = (Some(to), false);
                    out.push(event);
                }
                Event::PointerGone => {
                    self.gone = true;
                    out.push(event);
                }
                Event::PointerButton { pos, button, pressed, modifiers } => {
                    out.push(Event::PointerButton { pos, button, pressed, modifiers: modifiers | self.own() });
                    self.used(!pressed, &mut out);
                }
                Event::MouseWheel { unit, delta, phase, source, modifiers } => {
                    out.push(Event::MouseWheel { unit, delta, phase, source, modifiers: modifiers | self.own() });
                    self.used(phase == TouchPhase::End, &mut out);
                }
                _ => out.push(event),
            }
        }
        if self.on {
            self.goes_on(ctx, now, passed, (slid, pulled, scrolled), &mut out);
        }
        // With nothing touched egui has no pointer: the arrow is one, and lies where it is.
        if self.points() && self.gone && self.others.is_empty() && !out.iter().any(|e| matches!(e, Event::PointerGone)) {
            if let Some(at) = self.arrow {
                self.gone = false;
                out.push(Event::PointerMoved(at));
            }
        }
        if self.points() && self.gone {
            ctx.request_repaint();
        }
        raw.events = out;
    }

    /// What goes by time, and what a pass's movement comes to.
    fn goes_on(&mut self, ctx: &egui::Context, now: f64, passed: f32, (slid, pulled, scrolled): (Vec2, f32, Vec2), out: &mut Vec<Event>) {
        let unit = self.laid.unit.max(1e-3);
        if slid != Vec2::ZERO {
            // Slow it is exact, quick it goes far: across the window in a few of them.
            let quick = (slid.length() / unit / passed / 900.0).min(1.0);
            let far = ctx.content_rect().width().max(ctx.content_rect().height()) / unit / 420.0;
            let by = slid * (0.85 + quick * far.clamp(1.4, 3.6));
            let within = ctx.viewport_rect().shrink(1.0);
            let to = within.clamp(self.arrow.unwrap_or(within.center()) + by);
            (self.arrow, self.gone, self.known) = (Some(to), false, true);
            out.push(Event::PointerMoved(to));
        }
        if scrolled != Vec2::ZERO {
            self.roll(scrolled * 2.0, out);
        }
        let on_it = self.fingers.iter().any(|f| f.part == Part::Wheel);
        if on_it {
            if pulled != 0.0 {
                self.roll(vec2(0.0, -pulled * TURNS), out);
            }
            // (How fast it was the last few passes, not the last alone.)
            self.speed += (-pulled * TURNS / passed - self.speed) * (passed * 18.0).min(1.0);
        } else if self.speed != 0.0 {
            self.speed *= (-passed * 3.2).exp();
            if self.speed.abs() < 24.0 * unit {
                self.speed = 0.0;
                self.stand(out);
            } else {
                self.roll(vec2(0.0, self.speed * passed), out);
            }
        }
        let mut again = Vec::new();
        for f in &mut self.fingers {
            let Part::Tile(k) = f.part else { continue };
            if TILES[k].2 && !f.moved && now >= f.since + REPEATS.0 + f64::from(f.done) * REPEATS.1 {
                f.done += 1;
                again.push(k);
            }
        }
        again.into_iter().for_each(|k| self.press(k, out));
        if self.speed != 0.0 || !self.fingers.is_empty() {
            ctx.request_repaint();
        }
    }

    fn finger(&mut self, id: u64, phase: TouchPhase, at: Pos2, (slid, pulled, scrolled): (&mut Vec2, &mut f32, &mut Vec2), out: &mut Vec<Event>) {
        let (now, unit) = (self.heard, self.laid.unit);
        let there = self.fingers.iter().position(|f| f.id == id);
        if phase == TouchPhase::Start {
            if let Some(old) = there {
                self.fingers.remove(old);
            }
            let part = self.part_at(at);
            let mut finger = Finger { id, part, from: at, at, since: now, moved: false, more: false, done: 0 };
            match part {
                Part::Pad => {
                    if self.on_pad() > 0 {
                        // Two scroll: what one had hold of it lets go of.
                        self.lift(true, out);
                        self.fingers.iter_mut().filter(|f| f.part == Part::Pad).for_each(|f| f.moved = true);
                        finger.moved = true;
                    } else {
                        finger.more = now - self.touched < AGAIN && self.holds.is_none();
                    }
                }
                Part::Button(button) if self.holds.is_none() => self.down(button, false, out),
                Part::Wheel => self.speed = 0.0,
                _ => {}
            }
            self.fingers.push(finger);
            self.tell(out);
            return;
        }
        let Some(k) = there else { return };
        if matches!(phase, TouchPhase::Move) {
            let two = self.on_pad() > 1;
            let f = &mut self.fingers[k];
            // (From where it was taken for a move on: a touch moves nothing.)
            let began = !f.moved && f.from.distance(at) > STAYS * unit;
            f.moved |= began;
            let by = at - f.at;
            if !f.moved {
                return;
            }
            f.at = at;
            let (part, takes) = (f.part, began && f.more);
            match part {
                Part::Pad if two => *scrolled += by / 2.0,
                Part::Pad => {
                    if takes && self.holds.is_none() {
                        self.down(PointerButton::Primary, true, out);
                    }
                    *slid += if began { Vec2::ZERO } else { by };
                }
                Part::Wheel => *pulled += by.y,
                Part::Tile(_) | Part::List => self.pushed = (self.pushed - by.y).clamp(0.0, self.laid.more),
                Part::Grip => self.push_by(by),
                _ => {}
            }
            return;
        }
        let f = self.fingers.remove(k);
        let meant = phase == TouchPhase::End;
        let touch = meant && !f.moved;
        match f.part {
            Part::Pad => {
                if self.holds.is_some_and(|h| h.1) {
                    self.lift(true, out);
                } else if touch && now - f.since < TOUCH && self.holds.is_none() {
                    self.down(PointerButton::Primary, true, out);
                    self.lift(true, out);
                    self.touched = now;
                }
                if self.on_pad() == 1 && self.speed == 0.0 {
                    self.stand(out);
                }
            }
            Part::Button(button) if self.holds == Some((button, false)) => self.lift(false, out),
            Part::Wheel if touch => {
                // A touch above its middle is a notch up, below it one down.
                let up = self.laid.parts.iter().any(|(p, r)| *p == Part::Wheel && f.at.y < r.center().y);
                out.push(Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, if up { 1.0 } else { -1.0 }), phase: TouchPhase::Move, source: MouseWheelSource::Wheel, modifiers: self.now() });
                self.turned += if up { 12.0 * unit } else { -12.0 * unit };
                self.used(true, out);
            }
            Part::Wheel => {
                if self.speed.abs() < 120.0 * unit {
                    self.speed = 0.0;
                    self.stand(out);
                }
            }
            Part::Held(k) if touch && !f.more => {
                self.held[k] = match self.held[k] {
                    For::Nothing => For::Next,
                    For::Next => For::All,
                    For::All => For::Nothing,
                };
            }
            Part::Tile(k) if touch && f.done == 0 => self.press(k, out),
            Part::Grip => self.keep(),
            Part::Turn if touch => {
                self.keys = !self.keys;
                self.keep();
                self.stand(out);
                if self.keys && self.others.is_empty() {
                    out.push(Event::PointerGone);
                    self.gone = true;
                }
            }
            Part::Away if touch => self.turn(false),
            _ => {}
        }
        self.tell(out);
    }

    /// What is under a finger there: that nearest to it, between two of them.
    fn part_at(&self, at: Pos2) -> Part {
        if self.laid.list.contains(at) {
            let along = at + vec2(0.0, self.pushed);
            return self.laid.parts.iter().find(|(part, r)| matches!(part, Part::Tile(_)) && r.contains(along)).map_or(Part::List, |(part, _)| *part);
        }
        let near = |r: &Rect| r.distance_sq_to_pos(at);
        self.laid.parts.iter().filter(|(part, _)| !matches!(part, Part::Tile(_))).min_by(|a, b| near(&a.1).total_cmp(&near(&b.1))).map_or(Part::Grip, |(part, _)| *part)
    }

    fn on_pad(&self) -> usize {
        self.fingers.iter().filter(|f| f.part == Part::Pad).count()
    }

    fn push_by(&mut self, by: Vec2) {
        let way = self.laid.way;
        for (place, by, way) in [(&mut self.place.x, by.x, way.x), (&mut self.place.y, by.y, way.y)] {
            if way > 0.0 {
                *place = (*place + by / way).clamp(0.0, 1.0);
            }
        }
    }

    fn down(&mut self, button: PointerButton, by_pad: bool, out: &mut Vec<Event>) {
        let Some(pos) = self.arrow else { return };
        self.holds = Some((button, by_pad));
        self.gone = false;
        out.push(Event::PointerMoved(pos));
        out.push(Event::PointerButton { pos, button, pressed: true, modifiers: self.now() });
        self.used(false, out);
    }

    fn lift(&mut self, by_pad: bool, out: &mut Vec<Event>) {
        let Some((button, _)) = self.holds.take_if(|h| h.1 == by_pad) else { return };
        let Some(pos) = self.arrow else { return };
        out.push(Event::PointerButton { pos, button, pressed: false, modifiers: self.now() });
        self.used(true, out);
    }

    /// The wheel turned, whichever way: what is under the arrow goes by that.
    fn roll(&mut self, by: Vec2, out: &mut Vec<Event>) {
        let mut told = |delta, phase, modifiers| out.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase, source: MouseWheelSource::Trackpad, modifiers });
        let keys = self.now();
        if !std::mem::replace(&mut self.turning, true) {
            told(Vec2::ZERO, TouchPhase::Start, keys);
        }
        told(by, TouchPhase::Move, keys);
        self.turned += by.y / TURNS;
        self.used(false, out);
    }

    fn stand(&mut self, out: &mut Vec<Event>) {
        if std::mem::take(&mut self.turning) {
            out.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::ZERO, phase: TouchPhase::End, source: MouseWheelSource::Trackpad, modifiers: self.now() });
            self.used(true, out);
        }
    }

    /// What a tile stands for, as from a keyboard, with the keys that are held besides.
    fn press(&mut self, k: usize, out: &mut Vec<Event>) {
        let Tile(_, keys, _) = TILES[k];
        let own = self.now();
        match keys {
            "Ctrl+C" => out.push(Event::Copy),
            "Ctrl+X" => out.push(Event::Cut),
            // (What is there the program asks for itself, when it sees this.)
            "Ctrl+V" => out.push(Event::Paste(String::new())),
            "*" => out.push(Event::Text("*".into())),
            _ => {
                let Some((ctrl, alt, shift, key)) = crate::keymap::chord_of(keys) else { return };
                let modifiers = Modifiers { alt, ctrl, shift, mac_cmd: false, command: ctrl } | own;
                out.extend([true, false].map(|pressed| Event::Key { key, physical_key: Some(crate::keymap::AS_IT_CAME), pressed, repeat: false, modifiers }));
            }
        }
        self.used(true, out);
    }

    // ---- Shift, Ctrl and Alt ----

    /// Those that are held here.
    fn own(&self) -> Modifiers {
        let mut all = Modifiers::NONE;
        for (k, (_, is)) in HELD.iter().enumerate() {
            if self.on && (self.held[k] != For::Nothing || self.fingers.iter().any(|f| f.part == Part::Held(k))) {
                all = all | *is;
            }
        }
        all
    }

    fn now(&self) -> Modifiers {
        self.joined | self.own()
    }

    /// Something was done with the keys as they are, and is `over`: those that were for that
    /// alone are let go.
    fn used(&mut self, over: bool, out: &mut Vec<Event>) {
        self.fingers.iter_mut().filter(|f| matches!(f.part, Part::Held(_))).for_each(|f| f.more = true);
        if over {
            self.held.iter_mut().filter(|h| **h == For::Next).for_each(|h| *h = For::Nothing);
            self.tell(out);
        }
    }

    fn tell(&mut self, out: &mut Vec<Event>) {
        let now = self.now();
        if std::mem::replace(&mut self.told, now) != now {
            out.push(Event::ModifiersChanged(now));
        }
    }

    /// Put away, it holds nothing and points at nothing.
    fn let_go(&mut self, out: &mut Vec<Event>) {
        self.fingers.clear();
        (self.held, self.speed) = ([For::Nothing; 3], 0.0);
        self.stand(out);
        self.lift(true, out);
        self.lift(false, out);
        if self.others.is_empty() {
            out.push(Event::PointerGone);
        }
    }

    /// On a computer (`--touch`) its button on the plate is a finger there.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn as_a_finger(&mut self, raw: &mut egui::RawInput) {
        let whole = if self.on { self.laid.whole } else { Rect::NOTHING };
        let touch = |phase, pos| Event::Touch { device_id: system::ASIDE, id: egui::TouchId(0), phase, pos, force: None };
        raw.events.retain_mut(|e| {
            match *e {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if whole.contains(pos) => {
                    self.pressed = true;
                    *e = touch(TouchPhase::Start, pos);
                }
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } if self.pressed => {
                    self.pressed = false;
                    *e = touch(TouchPhase::End, pos);
                }
                Event::PointerMoved(pos) if self.pressed => *e = touch(TouchPhase::Move, pos),
                Event::PointerMoved(pos) => return !whole.contains(pos),
                Event::PointerGone if self.pressed => return false,
                _ => {}
            }
            true
        });
    }

    // ---- How it looks -----------------------------------------------------------------

    /// It lies over all else at the end of a pass, in `room`; where there is none, it is
    /// nowhere.
    pub fn show(&mut self, ctx: &egui::Context, room: Option<Rect>, paints: &Paints) {
        let Some(room) = room.filter(|_| self.on) else {
            self.laid = Laid::NOWHERE;
            system::aside(Vec::new());
            return;
        };
        let unit = 1.0 / ctx.zoom_factor();
        self.laid = Laid::new(room.shrink(8.0 * unit), self.place, unit, self.keys);
        self.pushed = self.pushed.clamp(0.0, self.laid.more);
        system::aside(vec![self.laid.whole.expand(4.0 * unit)]);
        let within = ctx.viewport_rect().shrink(1.0);
        // (It begins in the middle of what is free of it.)
        let arrow = *self.arrow.get_or_insert_with(|| pos2(room.center().x, room.top() + room.height() * 0.3));
        self.arrow = Some(within.clamp(arrow));
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("touch mouse")));
        self.plate(&painter, paints);
        if self.points() {
            pointer(&painter, within.clamp(arrow), unit);
        }
    }

    fn at(&self, part: Part) -> bool {
        self.fingers.iter().any(|f| f.part == part)
    }

    fn plate(&self, painter: &egui::Painter, p: &Paints) {
        let (unit, whole) = (self.laid.unit, self.laid.whole);
        let round = |r: f32| CornerRadius::same(p.round((r * unit).round().clamp(1.0, 60.0)));
        painter.add(egui::Shadow { offset: [0, (6.0 * unit) as i8], blur: (22.0 * unit) as u8, spread: 0, color: Color32::from_black_alpha(130) }.as_shape(whole, round(20.0)));
        painter.rect(whole, round(20.0), p.card, p.hairline(), egui::StrokeKind::Inside);
        for &(part, room) in &self.laid.parts {
            let held = self.at(part);
            match part {
                Part::Grip => {
                    let ink = if held { p.text } else { p.quiet };
                    painter.rect_filled(Rect::from_center_size(room.center(), vec2(34.0, 4.0) * unit), round(2.0), ink.gamma_multiply(if held { 1.0 } else { 0.55 }));
                }
                Part::Turn => look::mark(painter, if self.keys { Mark::Mouse } else { Mark::Keys }, room.center(), 21.0 * unit, if held { p.text } else { p.quiet }),
                Part::Away => look::mark(painter, Mark::Close, room.center(), 18.0 * unit, if held { p.text } else { p.quiet }),
                Part::Button(button) => {
                    // (The two and the wheel between them are a mouse's upper end.)
                    let left = button == PointerButton::Primary;
                    let (far, near) = (p.round(16.0 * unit), p.round(7.0 * unit));
                    let corners = if left { CornerRadius { nw: far, ne: near, sw: near, se: near } } else { CornerRadius { nw: near, ne: far, sw: near, se: near } };
                    let on = held || left && self.holds.is_some_and(|h| h.0 == button);
                    painter.rect(room, corners, if on { p.on } else { p.raised }, p.edge(), egui::StrokeKind::Inside);
                    look::write(painter, room.center(), Align2::CENTER_CENTER, look::line(painter, if left { "Left" } else { "Right" }, look::strong(14.0 * unit), if on { p.over_on } else { p.text }, room.width()));
                }
                Part::Wheel => self.wheel(painter, room, held, p),
                Part::Pad => {
                    painter.rect(room, round(12.0), p.sunk[usize::from(held)], p.hairline(), egui::StrokeKind::Inside);
                    if !self.known {
                        let text = look::lines(painter, "Slide to move the arrow.\nTouch to click, twice to drag.\nTwo fingers scroll.", look::plain(11.5 * unit), p.quiet, room.width() - 16.0 * unit);
                        look::write(painter, room.center(), Align2::CENTER_CENTER, text);
                    }
                }
                Part::Held(k) => {
                    let (ground, ink) = match self.held[k] {
                        _ if held => (p.on, p.over_on),
                        For::All => (p.on, p.over_on),
                        For::Next => (p.raised, p.on),
                        For::Nothing => (p.raised, p.text),
                    };
                    painter.rect(room, round(10.0), ground, p.edge(), egui::StrokeKind::Inside);
                    if self.held[k] == For::Next && !held {
                        painter.rect_stroke(room, round(10.0), Stroke::new(1.6 * unit, p.on), egui::StrokeKind::Inside);
                    }
                    look::write(painter, room.center(), Align2::CENTER_CENTER, look::line(painter, HELD[k].0, look::strong(14.0 * unit), ink, room.width()));
                }
                Part::Tile(_) | Part::List => {}
            }
        }
        if self.keys {
            let list = self.laid.list;
            let painter = painter.with_clip_rect(list);
            for &(part, room) in &self.laid.parts {
                let Part::Tile(k) = part else { continue };
                let room = room.translate(vec2(0.0, -self.pushed));
                if !room.intersects(list) {
                    continue;
                }
                let on = self.fingers.iter().any(|f| f.part == part && !f.moved);
                painter.rect(room, round(9.0), if on { p.lifted } else { p.raised }, p.edge(), egui::StrokeKind::Inside);
                let Tile(name, keys, _) = TILES[k];
                let middle = room.center();
                look::write(&painter, middle - vec2(0.0, 1.5 * unit), Align2::CENTER_BOTTOM, look::fitted(&painter, name, (look::strong, 13.0 * unit, 9.0 * unit), p.text, room.width() - 6.0 * unit));
                look::write(&painter, middle + vec2(0.0, 3.0 * unit), Align2::CENTER_TOP, look::fitted(&painter, keys, (look::plain, 10.0 * unit, 8.0 * unit), p.quiet, room.width() - 4.0 * unit));
            }
            // How much more there is, and where.
            if self.laid.more > 0.0 {
                let high = list.height() * list.height() / (list.height() + self.laid.more);
                let top = list.top() + (list.height() - high) * self.pushed / self.laid.more;
                painter.rect_filled(Rect::from_min_size(pos2(list.right() - 2.5 * unit, top), vec2(2.5 * unit, high)), round(1.0), p.quiet.gamma_multiply(0.5));
            }
        }
    }

    /// The wheel from the front: its ridges go by as it turns, and are nearer each other
    /// towards its edges.
    fn wheel(&self, painter: &egui::Painter, room: Rect, held: bool, p: &Paints) {
        let unit = self.laid.unit;
        let corner = CornerRadius::same(p.round(13.0 * unit));
        painter.rect(room, corner, if held { p.lifted } else { p.raised }, p.hairline(), egui::StrokeKind::Inside);
        let (middle, half) = (room.center(), room.height() / 2.0 - 15.0 * unit);
        const APART: f32 = 0.42;
        let from = -(self.turned / half).rem_euclid(APART) - 1.6;
        for k in 0..9 {
            let angle: f32 = from + APART * k as f32;
            if angle.abs() >= 1.45 {
                continue;
            }
            let y = middle.y + angle.sin() * half;
            let wide = (6.0 + 3.0 * angle.cos()) * unit;
            painter.line_segment([pos2(middle.x - wide, y), pos2(middle.x + wide, y)], Stroke::new(1.8 * unit, p.quiet.gamma_multiply(0.25 + 0.75 * angle.cos())));
        }
        for way in [-1.0, 1.0] {
            let tip = middle.y + way * (room.height() / 2.0 - 5.0 * unit);
            let back = tip - way * 4.5 * unit;
            painter.add(egui::Shape::convex_polygon(vec![pos2(middle.x, tip), pos2(middle.x - 4.5 * unit, back), pos2(middle.x + 4.5 * unit, back)], if held { p.text } else { p.quiet }, Stroke::NONE));
        }
    }
}

impl Laid {
    const NOWHERE: Laid = Laid { whole: Rect::NOTHING, way: Vec2::ZERO, parts: Vec::new(), list: Rect::NOTHING, more: 0.0, unit: 1.0 };

    /// Its parts, in a room it lies at `place` of.
    fn new(room: Rect, place: Vec2, unit: f32, keys: bool) -> Laid {
        // On a tablet there is more of it, and there are more frames to go over with it.
        let large = room.width().min(room.height()) / unit > 560.0;
        let (wide, buttons, pad, held) = if large { (248.0, 72.0, 150.0, 44.0) } else { (204.0, 58.0, 104.0, 40.0) };
        const EDGE: f32 = 9.0;
        const BAR: f32 = 34.0;
        const GAP: f32 = 6.0;
        let size = vec2(wide, BAR + buttons + GAP + pad + GAP + held + EDGE) * unit;
        let way = (room.size() - size).max(Vec2::ZERO);
        let whole = Rect::from_min_size(room.min + way * place, size);
        // In a finger's points, from its corner.
        let of = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(whole.min + vec2(x, y) * unit, vec2(w, h) * unit);
        let mut parts = vec![(Part::Grip, of(48.0, 0.0, wide - 96.0, BAR)), (Part::Turn, of(0.0, 0.0, 48.0, BAR)), (Part::Away, of(wide - 48.0, 0.0, 48.0, BAR))];
        let inside = wide - 2.0 * EDGE;
        let foot = BAR + buttons + GAP + pad + GAP;
        let third = (inside - 2.0 * GAP) / 3.0;
        parts.extend((0..3).map(|k| (Part::Held(k), of(EDGE + (third + GAP) * k as f32, foot, third, held))));
        let mut laid = Laid { whole, way, parts, list: Rect::NOTHING, more: 0.0, unit };
        if keys {
            let across = if large { 4 } else { 3 };
            let list = of(EDGE, BAR, inside, buttons + GAP + pad);
            const HIGH: f32 = 44.0;
            let each = (inside - GAP * (across - 1) as f32) / across as f32;
            for k in 0..TILES.len() {
                let (column, row) = ((k % across) as f32, (k / across) as f32);
                laid.parts.push((Part::Tile(k), of(EDGE + (each + GAP) * column, BAR + (HIGH + GAP) * row, each, HIGH)));
            }
            let all = TILES.len().div_ceil(across) as f32 * (HIGH + GAP) - GAP;
            laid.more = (all * unit - list.height()).max(0.0);
            laid.list = list;
        } else {
            const WHEEL: f32 = 46.0;
            let half = (inside - WHEEL - 2.0 * GAP) / 2.0;
            laid.parts.extend([
                (Part::Button(PointerButton::Primary), of(EDGE, BAR, half, buttons)),
                (Part::Wheel, of(EDGE + half + GAP, BAR, WHEEL, buttons)),
                (Part::Button(PointerButton::Secondary), of(EDGE + half + 2.0 * GAP + WHEEL, BAR, half, buttons)),
                (Part::Pad, of(EDGE, BAR + buttons + GAP, inside, pad)),
            ]);
        }
        laid
    }
}

// ---- The arrow --------------------------------------------------------------------

/// The arrow at `at`, or what the pointer is there: the tool in the viewer, the arrows at an
/// edge that is pulled.
fn pointer(painter: &egui::Painter, at: Pos2, unit: f32) {
    let ctx = painter.ctx();
    let (icon, own) = ctx.output(|o| (o.cursor_icon, o.cursor_image.clone()));
    if let Some(own) = own {
        let size = [usize::from(own.size[0]), usize::from(own.size[1])];
        let picture = look::kept(ctx, egui::Id::unique(("touch pointer", own.rgba.as_ptr() as usize, size)), || egui::ColorImage::from_rgba_unmultiplied(size, &own.rgba));
        let per = ctx.pixels_per_point();
        let corner = at - vec2(f32::from(own.hotspot[0]), f32::from(own.hotspot[1])) / per;
        painter.image(picture.id(), Rect::from_min_size(corner, picture.size_vec2() / per), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        return;
    }
    let line = |from: Vec2, to: Vec2| {
        painter.line_segment([at + from * unit, at + to * unit], Stroke::new(3.6 * unit, Color32::from_black_alpha(190)));
        painter.line_segment([at + from * unit, at + to * unit], Stroke::new(1.7 * unit, Color32::WHITE));
    };
    // (Across, down, and both.)
    use CursorIcon as I;
    let ways: &[(f32, f32)] = match icon {
        I::ResizeHorizontal | I::ResizeColumn | I::ResizeEast | I::ResizeWest => &[(1.0, 0.0)],
        I::ResizeVertical | I::ResizeRow | I::ResizeNorth | I::ResizeSouth => &[(0.0, 1.0)],
        I::ResizeNwSe | I::ResizeNorthWest | I::ResizeSouthEast => &[(0.75, 0.75)],
        I::ResizeNeSw | I::ResizeNorthEast | I::ResizeSouthWest => &[(0.75, -0.75)],
        I::Move | I::AllScroll => &[(1.0, 0.0), (0.0, 1.0)],
        I::Crosshair | I::Cell => {
            line(vec2(-9.0, 0.0), vec2(9.0, 0.0));
            line(vec2(0.0, -9.0), vec2(0.0, 9.0));
            return;
        }
        I::Text => {
            line(vec2(0.0, -8.0), vec2(0.0, 8.0));
            line(vec2(-3.0, -9.0), vec2(3.0, -9.0));
            line(vec2(-3.0, 9.0), vec2(3.0, 9.0));
            return;
        }
        _ => {
            look::mark(painter, Mark::Arrow, at + vec2(8.0, 10.0) * unit, 24.0 * unit, Color32::WHITE);
            return;
        }
    };
    for &(x, y) in ways {
        let (along, over) = (vec2(x, y), vec2(-y, x));
        line(along * -9.0, along * 9.0);
        for end in [-1.0, 1.0] {
            line(along * 9.0 * end, along * 5.5 * end + over * 3.5);
            line(along * 9.0 * end, along * 5.5 * end - over * 3.5);
        }
    }
}

/// Round a finger that is held still, how much of it is over until it is the other button
/// (of `part`, 0 to 1): farther out than the finger covers.
pub fn ring(ctx: &egui::Context, at: Pos2, part: f32, ink: Color32) {
    // (Not for a touch: that is over by then.)
    const FROM: f32 = 0.3;
    let part = (part - FROM) / (1.0 - FROM);
    if part <= 0.0 {
        return;
    }
    let unit = 1.0 / ctx.zoom_factor();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("touch held")));
    let far = 36.0 * unit;
    painter.circle_stroke(at, far, Stroke::new(6.0 * unit, Color32::from_black_alpha((110.0 * part.min(0.5) * 2.0) as u8)));
    let steps = (48.0 * part).ceil().max(2.0) as usize;
    let round = (0..=steps).map(|k| {
        let angle = std::f32::consts::TAU * (part * k as f32 / steps as f32 - 0.25);
        at + vec2(angle.cos(), angle.sin()) * far
    });
    painter.add(egui::Shape::line(round.collect(), Stroke::new(4.0 * unit, ink)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Sense;
    use TouchPhase::{End, Move, Start};

    /// A thing to click and drag, and a list beside it, under the plate's arrow.
    struct Bench {
        ctx: egui::Context,
        mouse: Mouse,
        now: f64,
        coming: Vec<Event>,
        held: Vec<Event>,
        clicks: usize,
        twice: usize,
        others: usize,
        drags: usize,
        dragged: Vec2,
        /// With which keys it was clicked last, and which keys were pressed.
        with: Modifiers,
        keys: Vec<(egui::Key, Modifiers)>,
        scrolled: f32,
        hovered: bool,
    }

    const THING: Rect = Rect { min: pos2(60.0, 60.0), max: pos2(200.0, 120.0) };
    const LIST: Rect = Rect { min: pos2(220.0, 60.0), max: pos2(380.0, 360.0) };

    impl Bench {
        fn new(keys: bool) -> Bench {
            let mut mouse = Mouse::new();
            (mouse.on, mouse.keys, mouse.arrow) = (true, keys, Some(pos2(100.0, 90.0)));
            let ctx = egui::Context::default();
            ctx.options_mut(|o| (o.input_options.max_click_duration, o.input_options.max_double_click_delay) = (f64::INFINITY, 0.4));
            let mut b = Bench { ctx, mouse, now: 1.0, coming: Vec::new(), held: Vec::new(), clicks: 0, twice: 0, others: 0, drags: 0, dragged: Vec2::ZERO, with: Modifiers::NONE, keys: Vec::new(), scrolled: 0.0, hovered: false };
            (0..3).for_each(|_| b.pass());
            b
        }

        fn pass(&mut self) {
            self.now += 1.0 / 60.0;
            let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 800.0))), time: Some(self.now), events: std::mem::take(&mut self.coming), ..Default::default() };
            self.mouse.hear(&self.ctx.clone(), &mut raw);
            crate::pacing::pace(&mut self.held, &mut raw);
            let ctx = self.ctx.clone();
            let _ = ctx.run_ui(raw, |ui| {
                let r = ui.interact(THING, egui::Id::unique("thing"), Sense::click_and_drag());
                self.hovered = r.hovered();
                if r.clicked() {
                    self.clicks += 1;
                    self.with = ui.input(|i| i.modifiers);
                }
                self.twice += usize::from(r.double_clicked());
                self.others += usize::from(r.secondary_clicked());
                self.drags += usize::from(r.drag_started());
                self.dragged += r.drag_delta();
                self.keys.extend(ui.input(|i| i.events.iter().filter_map(|e| if let Event::Key { key, pressed: true, modifiers, physical_key: Some(crate::keymap::AS_IT_CAME), .. } = e { Some((*key, *modifiers)) } else { None }).collect::<Vec<_>>()));
                let mut list = ui.new_child(egui::UiBuilder::new().max_rect(LIST));
                self.scrolled = egui::ScrollArea::vertical().max_height(LIST.height()).show(&mut list, |ui| ui.allocate_exact_size(vec2(100.0, 5000.0), Sense::hover())).state.clamped_offset().y;
            });
            self.mouse.show(&ctx, Some(Rect::from_min_max(pos2(0.0, 48.0), pos2(400.0, 800.0))), &Paints::OWN);
        }

        fn passes(&mut self, count: usize) {
            (0..count).for_each(|_| self.pass());
        }

        /// The middle of a part of the plate.
        fn part(&self, part: Part) -> Pos2 {
            self.mouse.laid.parts.iter().find(|(p, _)| *p == part).expect("it is there").1.center()
        }

        fn finger(&mut self, id: u64, phase: TouchPhase, pos: Pos2) {
            self.coming.push(Event::Touch { device_id: system::ASIDE, id: egui::TouchId(id), phase, pos, force: None });
        }

        fn touch(&mut self, at: Pos2) {
            self.finger(1, Start, at);
            self.passes(3);
            self.finger(1, End, at);
            self.passes(3);
        }

        /// One that is on the panels themselves, as the window tells of it.
        fn beside(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let real = |phase| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(9), phase, pos: at, force: None };
            self.coming.extend([real(Start), Event::PointerMoved(at)]);
            self.pass();
            self.coming.extend([Event::PointerMoved(at), press(true)]);
            self.passes(2);
            self.coming.extend([real(End), press(false), Event::PointerGone]);
            self.passes(4);
        }

        fn is_free(&self) -> bool {
            !self.ctx.input(|i| i.pointer.any_down()) && self.mouse.holds.is_none() && self.mouse.fingers.is_empty() && !self.mouse.turning
        }
    }

    #[test]
    fn a_touch_on_the_pad_is_a_click_and_the_second_held_on_to_a_drag() {
        let mut b = Bench::new(false);
        assert!(b.hovered, "the arrow lies on it");
        let pad = b.part(Part::Pad);
        b.touch(pad);
        assert_eq!((b.clicks, b.others, b.drags), (1, 0, 0));
        b.passes(40);
        // Twice.
        b.touch(pad);
        b.touch(pad + vec2(3.0, 0.0));
        assert_eq!((b.clicks, b.twice), (3, 1));
        b.passes(40);
        // And held on to.
        b.touch(pad);
        b.finger(1, Start, pad);
        b.pass();
        for k in 1..=10 {
            b.finger(1, Move, pad + vec2(4.0 * k as f32, 0.0));
            b.pass();
        }
        assert_eq!((b.clicks, b.drags), (4, 1));
        assert!(b.dragged.x > 20.0 && b.dragged.y == 0.0, "{:?}", b.dragged);
        b.finger(1, End, pad + vec2(40.0, 0.0));
        b.passes(3);
        assert_eq!((b.clicks, b.drags), (4, 1));
        assert!(b.is_free());
    }

    #[test]
    fn the_arrow_goes_farther_the_quicker_it_is_pushed() {
        let far = |step: f32, count: usize| {
            let mut b = Bench::new(false);
            let (pad, from) = (b.part(Part::Pad), b.mouse.arrow.expect("out").x);
            b.finger(1, Start, pad);
            b.pass();
            (1..=count).for_each(|k| {
                b.finger(1, Move, pad + vec2(step * k as f32, 0.0));
                b.pass();
            });
            b.finger(1, End, pad + vec2(step * count as f32, 0.0));
            b.passes(2);
            assert_eq!((b.clicks, b.drags), (0, 0));
            (b.mouse.arrow.expect("out").x - from) / (step * count as f32)
        };
        let (slow, quick) = (far(1.0, 60), far(20.0, 4));
        assert!((0.7..1.1).contains(&slow) && quick > 1.4, "{slow} {quick}");
    }

    #[test]
    fn its_buttons_are_held_as_long_as_they_are_touched() {
        let mut b = Bench::new(false);
        let (left, right, pad) = (b.part(Part::Button(PointerButton::Primary)), b.part(Part::Button(PointerButton::Secondary)), b.part(Part::Pad));
        b.touch(right);
        assert_eq!((b.clicks, b.others), (0, 1));
        b.finger(1, Start, left);
        b.passes(2);
        assert!(b.ctx.input(|i| i.pointer.primary_down()));
        // With the other hand on the pad it is a drag.
        b.finger(2, Start, pad);
        for k in 1..=12 {
            b.finger(2, Move, pad + vec2(0.0, 2.0 * k as f32));
            b.pass();
        }
        b.finger(2, End, pad + vec2(0.0, 24.0));
        b.passes(2);
        assert!(b.ctx.input(|i| i.pointer.primary_down()));
        b.finger(1, End, left);
        b.passes(3);
        assert_eq!((b.clicks, b.others, b.drags), (0, 1, 1));
        assert!(b.dragged.y > 8.0 && b.is_free());
    }

    #[test]
    fn its_wheel_turns_what_is_under_the_arrow_and_goes_on_when_flicked() {
        let mut b = Bench::new(false);
        b.mouse.arrow = Some(LIST.center());
        b.mouse.gone = true;
        b.passes(3);
        let wheel = b.part(Part::Wheel);
        // Below its middle a notch down.
        b.touch(wheel + vec2(0.0, 18.0));
        b.passes(30);
        let one = b.scrolled;
        assert!(one > 10.0, "{one}");
        b.touch(wheel - vec2(0.0, 18.0));
        b.passes(30);
        assert!(b.scrolled < 1.0, "{}", b.scrolled);
        // Pulled down it scrolls down, and flicked it goes on for a while.
        b.finger(1, Start, wheel);
        b.pass();
        for k in 1..=6 {
            b.finger(1, Move, wheel + vec2(0.0, 9.0 * k as f32));
            b.pass();
        }
        let pulled = b.scrolled;
        assert!((54.0 * TURNS * 0.7..=54.0 * TURNS + 1.0).contains(&pulled), "{pulled}");
        b.finger(1, End, wheel + vec2(0.0, 54.0));
        b.passes(120);
        let flicked = b.scrolled;
        assert!(flicked > pulled + 60.0, "{pulled} {flicked}");
        b.passes(120);
        assert!(b.is_free() && b.mouse.speed == 0.0 && b.scrolled - flicked < 40.0);
        // Two fingers on the pad scroll as they would on it itself.
        let (pad, was) = (b.part(Part::Pad), b.scrolled);
        b.finger(1, Start, pad);
        b.finger(2, Start, pad + vec2(40.0, 0.0));
        b.pass();
        for k in 1..=5 {
            b.finger(1, Move, pad + vec2(0.0, 8.0 * k as f32));
            b.finger(2, Move, pad + vec2(40.0, 8.0 * k as f32));
            b.pass();
        }
        b.finger(1, End, pad + vec2(0.0, 40.0));
        b.finger(2, End, pad + vec2(40.0, 40.0));
        b.passes(3);
        assert!(was - b.scrolled > 40.0, "{was} {}", b.scrolled);
        assert_eq!((b.clicks, b.others, b.drags), (0, 0, 0));
        assert!(b.is_free());
    }

    #[test]
    fn a_key_is_held_for_the_next_or_for_all_or_as_long_as_it_is_touched() {
        let mut b = Bench::new(false);
        let (shift, ctrl) = (b.part(Part::Held(0)), b.part(Part::Held(1)));
        let shifted = |b: &Bench| b.ctx.input(|i| i.modifiers.shift);
        // For the next: also of a finger that is on the panels themselves.
        b.touch(shift);
        assert!(shifted(&b) && b.mouse.held[0] == For::Next);
        b.beside(pos2(150.0, 100.0));
        assert_eq!((b.clicks, b.with.shift), (1, true));
        assert!(!shifted(&b) && b.mouse.held[0] == For::Nothing);
        // For all, until it is touched again.
        b.touch(ctrl);
        b.touch(ctrl);
        for _ in 0..2 {
            b.beside(pos2(150.0, 100.0));
            assert!(b.with.command && b.with.ctrl && !b.with.shift);
        }
        b.touch(ctrl);
        assert!(b.ctx.input(|i| i.modifiers.is_none()));
        // And while a finger is on it: then a touch of it is no wish for more.
        b.finger(5, Start, shift);
        b.passes(2);
        b.touch(b.part(Part::Pad));
        assert!(b.with.shift);
        b.finger(5, End, shift);
        b.passes(2);
        assert!(!shifted(&b) && b.mouse.held[0] == For::Nothing);
        b.beside(pos2(150.0, 100.0));
        assert!(b.with.is_none());
    }

    #[test]
    fn the_arrow_lies_where_the_panels_were_touched_last() {
        let mut b = Bench::new(false);
        b.beside(pos2(300.0, 200.0));
        assert_eq!(b.mouse.arrow, Some(pos2(300.0, 200.0)));
        assert_eq!(b.ctx.input(|i| i.pointer.hover_pos()), Some(pos2(300.0, 200.0)));
        // Put away, there is none, and nothing is held any more.
        b.touch(b.part(Part::Held(2)));
        b.finger(1, Start, b.part(Part::Button(PointerButton::Primary)));
        b.passes(2);
        b.mouse.turn(false);
        b.passes(3);
        assert!(b.is_free() && b.ctx.input(|i| i.pointer.hover_pos().is_none() && i.modifiers.is_none()));
        assert!(b.mouse.laid.parts.is_empty());
    }

    #[test]
    fn its_other_side_has_the_keys_of_a_keyboard() {
        for Tile(name, keys, _) in TILES {
            assert!(keys == "*" || crate::keymap::chord_of(keys).is_some(), "{name}: {keys}");
        }
        let mut b = Bench::new(true);
        let tile = |b: &Bench, name: &str| b.part(Part::Tile(TILES.iter().position(|t| t.0 == name).expect("there")));
        assert!(!b.hovered, "there is no arrow on that side");
        b.touch(tile(&b, "Position"));
        assert_eq!(b.keys, [(egui::Key::P, Modifiers::NONE)]);
        // With Shift for the next one.
        b.touch(b.part(Part::Held(0)));
        b.touch(tile(&b, "Scale"));
        assert_eq!(b.keys[1..], [(egui::Key::S, Modifiers::SHIFT)]);
        assert!(b.mouse.held[0] == For::Nothing);
        // Held, it goes on; pushed along, it is none of them.
        b.keys.clear();
        b.finger(1, Start, tile(&b, "Undo"));
        b.passes(48);
        b.finger(1, End, tile(&b, "Undo"));
        b.passes(2);
        assert!((3..=8).contains(&b.keys.len()), "{}", b.keys.len());
        b.keys.clear();
        let from = tile(&b, "Rotation");
        b.finger(1, Start, from);
        for k in 1..=10 {
            b.finger(1, Move, from - vec2(0.0, 10.0 * k as f32));
            b.pass();
        }
        b.finger(1, End, from - vec2(0.0, 100.0));
        b.passes(2);
        assert!(b.keys.is_empty() && b.mouse.pushed > 80.0);
        // What lies there now is what is touched.
        let below = tile(&b, "Key after") - vec2(0.0, b.mouse.pushed);
        b.touch(below);
        assert_eq!(b.keys, [(egui::Key::K, Modifiers::NONE)]);
    }

    #[test]
    fn it_lies_where_it_was_put() {
        let mut b = Bench::new(false);
        let (grip, was) = (b.part(Part::Grip), b.mouse.laid.whole);
        b.finger(1, Start, grip);
        b.pass();
        for k in 1..=10 {
            b.finger(1, Move, grip - vec2(6.0, 20.0) * k as f32);
            b.pass();
        }
        b.finger(1, End, grip - vec2(60.0, 200.0));
        b.passes(2);
        let moved = b.mouse.laid.whole.min - was.min;
        assert!((moved + vec2(60.0, 200.0)).length() < 1.0, "{moved:?}");
        let kept = b.mouse.written();
        let mut again = Mouse::new();
        again.read(&kept);
        assert!(again.on && !again.keys && (again.place - b.mouse.place).length() < 0.01, "{kept}");
        // What cannot be read is as it comes.
        again.read("nonsense");
        assert!(!again.on && (again.place - b.mouse.place).length() < 0.01);
    }
}
