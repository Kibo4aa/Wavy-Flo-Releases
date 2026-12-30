//! What came in from the system for egui to be told, pass by pass; and what a finger is of it.
//!
//! egui goes by a mouse. One finger is its button held, from where it comes down to where it
//! is lifted. Two are no mouse: they bring near and move what lies under them
//! (`egui::Context::multi_touch`), and nothing is to be taken hold of, chosen or opened by the
//! first of them meanwhile. As one is always there before the other, the first is told of a
//! moment later, or as soon as it moves or is lifted; told already, it lets go. (With its
//! button up the mouse is between the two meanwhile: egui makes a pinch of them only where it
//! has one, and what lies under it is what they are for.)
//!
//! What lies under two and only scrolls knows nothing of them: it is told of a wheel that
//! turns as far as they move.
//!
//! One that is held still is the other button: what it had hold of it lets go of, and there
//! is a click of that one where it is ([`holds`], [`held`]).
//!
//! A pen has nothing to do with a second one: it presses at once, and the hand that rests
//! beside it is nobody's.
//!
//! What comes down on one of the places that are kept [`aside`] is no mouse either, whatever
//! the others do meanwhile: the program is told of it as it is, and egui is not to be.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, TouchDeviceId, TouchId, TouchPhase, Vec2};

/// How long the first finger waits for a second: two of one hand come down within that.
const WAITS: Duration = Duration::from_millis(60);
/// Farther than this it has moved, in points, and is alone.
const STAYS: f32 = 4.0;
/// What moved no farther may still be a click for egui.
const CLICK: f32 = 6.0;
/// Held still for so long, it is the other button.
const HELD: Duration = Duration::from_millis(500);

/// The device of a touch that came down on a place kept aside.
pub const ASIDE: TouchDeviceId = TouchDeviceId(u64::MAX);

thread_local! {
    static PLACES: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
    static HOLDS: Cell<bool> = const { Cell::new(true) };
    static HOLDING: Cell<Option<(Pos2, f32)>> = const { Cell::new(None) };
}

/// The places where what touches the window is no mouse: the program finds it among the
/// events of a pass, from [`ASIDE`], before egui has them.
pub fn aside(places: Vec<Rect>) {
    PLACES.set(places);
}

/// Whether a finger held still is the other button of the mouse. (Not while it has hold of
/// what is looked at while it is held.)
pub fn holds(on: bool) {
    HOLDS.set(on);
}

/// The finger that is held still: where, and how much of the time that takes is over, 0 to 1.
pub fn held() -> Option<(Pos2, f32)> {
    HOLDING.get()
}

/// One of those that touch the screen, as the system tells of it.
#[derive(Clone, Copy, Debug)]
pub struct Finger {
    pub device: u64,
    pub id: u64,
    pub at: Pos2,
    /// How hard, 0 to 1, where it is known.
    pub force: Option<f32>,
    /// A pen, or a mouse's button that comes as a touch.
    pub pen: bool,
}

/// The one that is the mouse.
#[derive(Clone, Copy, Debug)]
enum Pointer {
    None,
    /// Down, and not told of yet.
    Waits { id: u64, at: Pos2, since: Instant },
    /// The button is held: since `from`, and is now `at`. `seen` where a pass has been told of
    /// a move since; `still` since when it has not moved, until it does.
    Holds { id: u64, from: Pos2, at: Pos2, pen: bool, seen: bool, still: Option<Instant> },
}

pub struct Events {
    /// The events of the next pass, and of those after it.
    passes: VecDeque<Vec<Event>>,
    /// Nothing more goes into the last of them.
    closed: bool,
    /// The fingers that are down.
    down: Vec<Finger>,
    /// Those that came down on a place kept aside.
    aside: Vec<u64>,
    pointer: Pointer,
    /// The wheel that two fingers turn: where they are.
    wheel: Option<Pos2>,
    /// The keys egui knows to be held.
    keys: Modifiers,
}

impl Events {
    pub const fn new() -> Events {
        Events { passes: VecDeque::new(), closed: false, down: Vec::new(), aside: Vec::new(), pointer: Pointer::None, wheel: None, keys: Modifiers::NONE }
    }

    pub fn push(&mut self, event: Event) {
        if self.closed || self.passes.is_empty() {
            self.passes.push_back(Vec::new());
            self.closed = false;
        }
        self.passes.back_mut().expect("one was put there").push(event);
    }

    /// What comes from now on is for the pass after.
    fn close(&mut self) {
        self.closed = !self.passes.is_empty();
    }

    /// What this pass is told.
    pub fn pass(&mut self, modifiers: Modifiers, now: Instant) -> Vec<Event> {
        if let Pointer::Waits { id, at, since } = self.pointer {
            if now >= since + WAITS {
                self.press(id, at, false, since, modifiers);
            }
        }
        HOLDING.set(None);
        if let Pointer::Holds { at, still: Some(since), .. } = self.pointer {
            let over = now.saturating_duration_since(since);
            if !HOLDS.get() {
                // (From then on it only drags.)
                self.moves();
            } else if over >= HELD {
                self.other(at, modifiers);
            } else {
                HOLDING.set(Some((at, over.as_secs_f32() / HELD.as_secs_f32())));
            }
        }
        let mut events = self.passes.pop_front().unwrap_or_default();
        // (Those of a keyboard that is joined: each event has them with it, and what looks at
        // them while it draws goes by what it was told of them last.)
        if std::mem::replace(&mut self.keys, modifiers) != modifiers {
            events.insert(0, Event::ModifiersChanged(modifiers));
        }
        self.closed &= !self.passes.is_empty();
        if let (Pointer::Holds { seen, .. }, true) = (&mut self.pointer, self.passes.is_empty()) {
            let pressed = events.iter().any(|e| matches!(e, Event::PointerButton { .. }));
            *seen |= !pressed && events.iter().any(|e| matches!(e, Event::PointerMoved(_)));
        }
        events
    }

    /// When another pass is due for what is still here.
    pub fn next(&self, now: Instant) -> Option<Instant> {
        match self.pointer {
            _ if !self.passes.is_empty() => Some(now),
            Pointer::Waits { since, .. } => Some(since + WAITS),
            // (It is shown how long it takes yet.)
            Pointer::Holds { still: Some(_), .. } => Some(now),
            _ => None,
        }
    }

    pub fn finger(&mut self, finger: Finger, phase: TouchPhase, modifiers: Modifiers, now: Instant) {
        let Finger { id, at, pen, .. } = finger;
        let kept = self.aside.iter().position(|&a| a == id);
        let begins = phase == TouchPhase::Start;
        if kept.is_some() && !begins || begins && PLACES.with_borrow(|all| all.iter().any(|r| r.contains(at))) {
            match (phase, kept) {
                (TouchPhase::Start, None) => self.aside.push(id),
                (TouchPhase::End | TouchPhase::Cancel, Some(k)) => _ = self.aside.remove(k),
                _ => {}
            }
            self.push(Event::Touch { device_id: ASIDE, id: TouchId(id), phase, pos: at, force: finger.force });
            // (Each its own pass: one that only touched is seen held.)
            return self.close();
        }
        self.aside.retain(|&a| a != id);
        let known = self.down.iter().position(|f| f.id == id);
        if phase == TouchPhase::Start {
            // (One the system never said was lifted.)
            if let Some(k) = known {
                let old = self.down[k];
                self.finger(old, TouchPhase::Cancel, modifiers, now);
            }
            if pen {
                for other in std::mem::take(&mut self.down) {
                    self.touch(other, TouchPhase::Cancel);
                }
                self.let_go(modifiers);
                self.press(id, at, true, now, modifiers);
            } else if self.down.iter().any(|f| f.pen) {
                return;
            }
            self.down.push(finger);
            self.touch(finger, phase);
            if self.down.len() > 1 {
                self.let_go(modifiers);
                self.rest(modifiers);
                self.between(modifiers);
            } else if !pen {
                self.pointer = Pointer::Waits { id, at, since: now };
                self.push(Event::PointerMoved(at));
            }
            // (A pinch begins where the mouse was a pass ago, with the fingers where they are
            // as this one ends.)
            self.close();
            return;
        }
        let Some(known) = known else { return };
        self.touch(finger, phase);
        self.down[known] = finger;
        if phase == TouchPhase::Move {
            match &mut self.pointer {
                Pointer::Waits { id: first, at: from, .. } if *first == id && from.distance(at) > STAYS => {
                    let from = *from;
                    self.press(id, from, false, now, modifiers);
                    self.moved(at);
                }
                Pointer::Holds { id: first, .. } if *first == id => self.moved(at),
                Pointer::None => self.between(modifiers),
                _ => {}
            }
            return;
        }
        self.down.remove(known);
        match self.pointer {
            Pointer::Waits { id: first, at: from, .. } if first == id => {
                self.pointer = Pointer::None;
                if phase == TouchPhase::End {
                    self.press(id, from, false, now, modifiers);
                    self.lift(at, modifiers);
                }
                self.push(Event::PointerGone);
            }
            Pointer::Holds { id: first, .. } if first == id => {
                match phase {
                    TouchPhase::End => self.lift(at, modifiers),
                    _ => self.let_go(modifiers),
                }
                self.push(Event::PointerGone);
            }
            Pointer::None if self.down.len() == 1 => {
                self.rest(modifiers);
                self.push(Event::PointerGone);
            }
            Pointer::None => {
                self.rest(modifiers);
                self.between(modifiers);
            }
            _ => {}
        }
    }

    /// The mouse where the middle of two or more is, and its wheel turned as far as that has
    /// moved. (Lifted one by one, the middle leaps: that is no turn.)
    fn between(&mut self, modifiers: Modifiers) {
        if self.down.len() > 1 {
            let all = self.down.iter().fold(Vec2::ZERO, |sum, f| sum + f.at.to_vec2());
            let middle = (all / self.down.len() as f32).to_pos2();
            self.push(Event::PointerMoved(middle));
            match self.wheel.replace(middle) {
                None => self.turn(Vec2::ZERO, TouchPhase::Start, modifiers),
                Some(was) if was != middle => self.turn(middle - was, TouchPhase::Move, modifiers),
                _ => {}
            }
        }
    }

    fn turn(&mut self, delta: Vec2, phase: TouchPhase, modifiers: Modifiers) {
        self.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase, source: MouseWheelSource::Trackpad, modifiers });
    }

    fn rest(&mut self, modifiers: Modifiers) {
        if self.wheel.take().is_some() {
            self.turn(Vec2::ZERO, TouchPhase::End, modifiers);
        }
    }

    fn touch(&mut self, finger: Finger, phase: TouchPhase) {
        let Finger { device, id, at, force, .. } = finger;
        self.push(Event::Touch { device_id: TouchDeviceId(device), id: TouchId(id), phase, pos: at, force });
    }

    fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
        self.push(Event::PointerButton { pos, button, pressed, modifiers });
    }

    /// (With a pass of its own: what lies under it egui finds by where the pointer is at the
    /// pass's end, and what is pressed and lifted in one was never seen held.)
    fn press(&mut self, id: u64, at: Pos2, pen: bool, since: Instant, modifiers: Modifiers) {
        self.pointer = Pointer::Holds { id, from: at, at, pen, seen: false, still: Some(since) };
        self.push(Event::PointerMoved(at));
        self.button(at, PointerButton::Primary, true, modifiers);
        self.close();
    }

    fn moved(&mut self, to: Pos2) {
        if let Pointer::Holds { at, from, still, .. } = &mut self.pointer {
            *at = to;
            still.take_if(|_| from.distance(to) > CLICK);
            self.push(Event::PointerMoved(to));
        }
    }

    /// The one that is the mouse is held for a drag, however still it is.
    fn moves(&mut self) {
        if let Pointer::Holds { still, .. } = &mut self.pointer {
            *still = None;
        }
    }

    /// The one that is the mouse has been held still: a click of the other button where it
    /// is, and until it is lifted it is nothing more.
    fn other(&mut self, at: Pos2, modifiers: Modifiers) {
        self.push(Event::PointerGone);
        self.close();
        self.lift(at, modifiers);
        self.close();
        self.push(Event::PointerMoved(at));
        for pressed in [true, false] {
            self.button(at, PointerButton::Secondary, pressed, modifiers);
            self.close();
        }
        self.push(Event::PointerGone);
        self.close();
    }

    /// (A drag that was quicker than the passes is seen before it is over.)
    fn lift(&mut self, at: Pos2, modifiers: Modifiers) {
        if let Pointer::Holds { seen: false, .. } = self.pointer {
            self.close();
        }
        self.pointer = Pointer::None;
        self.button(at, PointerButton::Primary, false, modifiers);
    }

    /// The one that is the mouse is it no longer. What it dragged stays where that is; what it
    /// only touched was not clicked: with the pointer gone egui forgets it, and the button
    /// comes up a pass later.
    fn let_go(&mut self, modifiers: Modifiers) {
        if let Pointer::Holds { from, at, pen, .. } = self.pointer {
            if !pen && from.distance(at) <= CLICK {
                self.push(Event::PointerGone);
                self.close();
            }
            self.lift(at, modifiers);
        }
        self.pointer = Pointer::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Rect, Sense};

    /// A window with a thing in it that can be clicked and dragged, and what came of it.
    struct Window {
        told: Events,
        ctx: egui::Context,
        now: Instant,
        began: Instant,
        clicks: usize,
        others: usize,
        dragged: Vec2,
        drags: usize,
        held: usize,
        zoomed: f32,
        /// How far a list beside the thing is scrolled, and what came down beside both.
        scrolled: f32,
        aside: Vec<(u64, TouchPhase)>,
    }

    const THING: Rect = Rect { min: pos2(100.0, 100.0), max: pos2(300.0, 140.0) };
    const LIST: Rect = Rect { min: pos2(500.0, 100.0), max: pos2(700.0, 500.0) };

    impl Window {
        fn new() -> Window {
            let now = Instant::now();
            let mut w = Window { told: Events::new(), ctx: egui::Context::default(), now, began: now, clicks: 0, others: 0, dragged: Vec2::ZERO, drags: 0, held: 0, zoomed: 1.0, scrolled: 0.0, aside: Vec::new() };
            // (All that a held one is, is told by its time: as the program has egui.)
            w.ctx.options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
            // (Where things are egui knows from the pass before.)
            w.pass();
            w.pass();
            w
        }

        fn pass(&mut self) {
            let mut events = self.told.pass(Modifiers::NONE, self.now);
            events.retain(|e| match e {
                Event::Touch { device_id: ASIDE, id, phase, .. } => {
                    self.aside.push((id.0, *phase));
                    false
                }
                _ => true,
            });
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some((self.now - self.began).as_secs_f64()),
                events,
                ..Default::default()
            };
            let (mut clicks, mut moved, mut drags, mut held) = (0, Vec2::ZERO, 0, 0);
            let (others, scrolled) = (&mut self.others, &mut self.scrolled);
            let _ = self.ctx.run_ui(raw, |ui| {
                let mut list = ui.new_child(egui::UiBuilder::new().max_rect(LIST));
                *scrolled = egui::ScrollArea::vertical().max_height(LIST.height()).show(&mut list, |ui| ui.allocate_exact_size(vec2(200.0, 3000.0), Sense::hover())).state.clamped_offset().y;
                let r = ui.interact(THING, ui.scope_id().with("thing"), Sense::click_and_drag());
                clicks += usize::from(r.clicked());
                *others += usize::from(r.secondary_clicked());
                drags += usize::from(r.drag_started());
                held += usize::from(r.is_pointer_button_down_on());
                moved += if r.dragged() { r.drag_delta() } else { Vec2::ZERO };
            });
            self.clicks += clicks;
            self.dragged += moved;
            self.drags += drags;
            self.held += held;
            self.zoomed *= self.ctx.input(|i| i.multi_touch().map_or(1.0, |two| two.zoom_delta));
        }

        /// Passes at the screen's refreshes for so long, as long as any is asked for.
        fn after(&mut self, ms: u64) {
            for _ in 0..ms.div_ceil(16) {
                self.now += Duration::from_millis(16);
                if self.told.next(self.now).is_some_and(|at| at <= self.now) {
                    self.pass();
                }
            }
        }

        fn finger(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
            self.told.finger(Finger { device: 0, id, at: pos2(x, y), force: None, pen: false }, phase, Modifiers::NONE, self.now);
        }

        fn pen(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
            self.told.finger(Finger { device: 0, id, at: pos2(x, y), force: Some(0.5), pen: true }, phase, Modifiers::NONE, self.now);
        }

        fn is_free(&self) -> bool {
            !self.ctx.input(|i| i.pointer.any_down()) && self.ctx.dragged_id().is_none() && self.told.down.is_empty() && self.told.next(self.now).is_none()
        }
    }

    use TouchPhase::{Cancel, End, Move, Start};

    #[test]
    fn a_touch_is_a_click() {
        // However short it was: the whole of it between two passes.
        for ms in [0, 10, 40, 90, 300] {
            let mut w = Window::new();
            w.finger(1, Start, 150.0, 120.0);
            w.after(ms);
            w.finger(1, End, 151.0, 121.0);
            w.after(100);
            assert_eq!((w.clicks, w.drags), (1, 0), "{ms} ms");
            assert!(w.held > 0, "{ms} ms: seen held");
            assert!(w.is_free());
        }
    }

    #[test]
    fn held_still_it_is_the_other_button() {
        for pen in [false, true] {
            let mut w = Window::new();
            let finger = |w: &mut Window, phase, x, y| if pen { w.pen(1, phase, x, y) } else { w.finger(1, phase, x, y) };
            finger(&mut w, Start, 150.0, 120.0);
            w.after(300);
            // (No finger is quite still.)
            finger(&mut w, Move, 152.0, 121.0);
            w.after(100);
            assert!(held().is_some_and(|(at, part)| at == pos2(152.0, 121.0) && (0.6..1.0).contains(&part)), "{:?}", held());
            assert_eq!((w.clicks, w.others), (0, 0));
            w.after(200);
            assert_eq!((w.clicks, w.others, w.drags, held()), (0, 1, 0, None), "pen: {pen}");
            // From then on it is nothing more, wherever it goes.
            finger(&mut w, Move, 260.0, 121.0);
            w.after(50);
            finger(&mut w, End, 260.0, 121.0);
            w.after(50);
            assert_eq!((w.clicks, w.others, w.drags), (0, 1, 0), "pen: {pen}");
            assert!(w.is_free());
        }
    }

    #[test]
    fn what_moves_or_is_to_be_held_is_not_the_other_button() {
        let mut w = Window::new();
        w.finger(1, Start, 150.0, 120.0);
        w.after(100);
        w.finger(1, Move, 180.0, 120.0);
        w.after(900);
        w.finger(1, End, 180.0, 120.0);
        w.after(50);
        assert_eq!((w.clicks, w.others, w.drags), (0, 0, 1));
        // The program has hold of something by it.
        w.finger(2, Start, 150.0, 120.0);
        w.after(100);
        holds(false);
        w.after(900);
        holds(true);
        w.after(900);
        w.finger(2, Move, 180.0, 120.0);
        w.after(50);
        w.finger(2, End, 180.0, 120.0);
        w.after(50);
        assert_eq!((w.clicks, w.others, w.drags), (0, 0, 2));
        assert!(w.is_free());
    }

    #[test]
    fn what_came_down_aside_is_nobodys_and_hinders_nobody() {
        let mut w = Window::new();
        aside(vec![Rect::from_min_size(pos2(600.0, 520.0), vec2(100.0, 60.0))]);
        w.finger(7, Start, 650.0, 540.0);
        w.after(700);
        // One finger drags, as ever, while that is held; and that goes where it likes.
        w.finger(1, Start, 150.0, 120.0);
        w.after(100);
        w.finger(1, Move, 190.0, 120.0);
        w.finger(7, Move, 150.0, 130.0);
        w.after(32);
        w.finger(1, End, 190.0, 120.0);
        w.finger(7, End, 150.0, 130.0);
        w.after(100);
        aside(Vec::new());
        assert_eq!((w.clicks, w.others, w.drags, w.zoomed), (0, 0, 1, 1.0));
        assert_eq!(w.aside, [(7, Start), (7, Move), (7, End)]);
        assert!(w.is_free() && w.told.aside.is_empty());
    }

    #[test]
    fn the_keys_of_a_joined_keyboard_are_told_as_they_change() {
        let mut told = Events::new();
        let now = Instant::now();
        assert!(told.pass(Modifiers::NONE, now).is_empty());
        assert_eq!(told.pass(Modifiers::SHIFT, now), [Event::ModifiersChanged(Modifiers::SHIFT)]);
        told.push(Event::PointerGone);
        assert_eq!(told.pass(Modifiers::SHIFT, now), [Event::PointerGone]);
        assert_eq!(told.pass(Modifiers::NONE, now), [Event::ModifiersChanged(Modifiers::NONE)]);
    }

    #[test]
    fn two_fingers_scroll_what_knows_nothing_of_them() {
        let mut w = Window::new();
        w.finger(1, Start, 560.0, 300.0);
        w.after(30);
        w.finger(2, Start, 640.0, 300.0);
        for k in 1..=10 {
            w.finger(1, Move, 560.0, 300.0 - 12.0 * k as f32);
            w.finger(2, Move, 640.0, 300.0 - 12.0 * k as f32);
            w.after(16);
        }
        w.finger(1, End, 560.0, 180.0);
        w.after(32);
        w.finger(2, End, 640.0, 180.0);
        w.after(100);
        assert!((w.scrolled - 120.0).abs() < 13.0, "{}", w.scrolled);
        assert!(w.is_free() && w.told.wheel.is_none());
    }

    #[test]
    fn one_finger_drags_from_where_it_came_down() {
        for fast in [false, true] {
            let mut w = Window::new();
            // It leaves the thing at once: what is dragged is what it came down on.
            w.finger(1, Start, 105.0, 138.0);
            if !fast {
                w.after(100);
            }
            for k in 1..=10 {
                w.finger(1, Move, 105.0 + 20.0 * k as f32, 138.0 + 10.0 * k as f32);
                w.after(16);
            }
            w.finger(1, End, 305.0, 238.0);
            w.after(50);
            assert_eq!((w.clicks, w.drags), (0, 1), "fast: {fast}");
            assert!((w.dragged - vec2(200.0, 100.0)).length() < 7.0, "{:?}", w.dragged);
            assert!(w.is_free());
        }
    }

    #[test]
    fn a_flick_quicker_than_the_passes_is_a_drag() {
        let mut w = Window::new();
        w.finger(1, Start, 150.0, 120.0);
        w.finger(1, Move, 170.0, 120.0);
        w.finger(1, Move, 200.0, 120.0);
        w.finger(1, End, 210.0, 120.0);
        w.after(100);
        assert_eq!((w.clicks, w.drags), (0, 1));
        assert!((w.dragged - vec2(60.0, 0.0)).length() < 11.0, "{:?}", w.dragged);
        assert!(w.is_free());
    }

    #[test]
    fn two_fingers_take_hold_of_nothing() {
        // The second with the first, a moment after it, and long after.
        for ms in [0, 30, 200] {
            let mut w = Window::new();
            w.finger(1, Start, 150.0, 120.0);
            w.after(ms);
            w.finger(2, Start, 250.0, 120.0);
            for k in 1..=10 {
                w.finger(1, Move, 150.0 - 4.0 * k as f32, 120.0);
                w.finger(2, Move, 250.0 + 6.0 * k as f32, 120.0);
                w.after(16);
            }
            // One is lifted, and the other goes on alone: still nothing.
            w.finger(1, End, 110.0, 120.0);
            w.after(50);
            w.finger(2, Move, 200.0, 125.0);
            w.after(50);
            w.finger(2, End, 200.0, 125.0);
            w.after(50);
            assert_eq!((w.clicks, w.drags, w.dragged), (0, 0, Vec2::ZERO), "{ms} ms");
            assert!((w.zoomed - 2.0).abs() < 0.05, "{ms} ms: {}", w.zoomed);
            assert!(w.is_free());
            // And the next touch is a touch.
            w.finger(3, Start, 150.0, 120.0);
            w.after(100);
            w.finger(3, End, 150.0, 120.0);
            w.after(50);
            assert_eq!((w.clicks, w.drags), (1, 0), "{ms} ms");
        }
    }

    #[test]
    fn what_was_dragged_stays_where_the_second_finger_found_it() {
        let mut w = Window::new();
        w.finger(1, Start, 150.0, 120.0);
        w.finger(1, Move, 190.0, 120.0);
        w.after(32);
        w.finger(2, Start, 250.0, 220.0);
        w.after(32);
        w.finger(1, Move, 100.0, 300.0);
        w.after(32);
        assert_eq!((w.clicks, w.drags), (0, 1));
        assert!((w.dragged - vec2(40.0, 0.0)).length() < 7.0, "{:?}", w.dragged);
        assert!(!w.ctx.input(|i| i.pointer.any_down()));
    }

    #[test]
    fn what_the_system_takes_back_is_no_click() {
        for ms in [0, 200] {
            let mut w = Window::new();
            w.finger(1, Start, 150.0, 120.0);
            w.after(ms);
            w.finger(1, Cancel, 150.0, 120.0);
            w.after(50);
            assert_eq!((w.clicks, w.drags), (0, 0), "{ms} ms");
            assert!(w.is_free());
        }
    }

    #[test]
    fn a_pen_presses_at_once_and_the_hand_beside_it_does_nothing() {
        let mut w = Window::new();
        // The hand comes down first.
        w.finger(1, Start, 250.0, 130.0);
        w.after(100);
        w.pen(2, Start, 150.0, 120.0);
        w.after(16);
        w.after(16);
        assert!(w.ctx.input(|i| i.pointer.any_down()));
        w.finger(3, Start, 270.0, 130.0);
        w.finger(1, Move, 240.0, 130.0);
        w.pen(2, Move, 190.0, 120.0);
        w.after(32);
        w.finger(3, End, 270.0, 130.0);
        w.pen(2, End, 190.0, 120.0);
        w.after(50);
        assert_eq!((w.clicks, w.drags, w.zoomed), (0, 1, 1.0));
        assert!((w.dragged - vec2(40.0, 0.0)).length() < 7.0, "{:?}", w.dragged);
        assert!(w.is_free());
    }
}
