//! Input handed to egui a frame at a time where its order matters.
//!
//! egui works a frame's events out together. A control that acts while the
//! button is held -- a value's drag, a Timeline switch -- never sees a press
//! and its release that share a frame: a quick click does nothing, and a quick
//! drag loses the movement that arrived with its release. Qt hands a widget
//! each of them as it happens, so what would share a frame here is split: a
//! movement waits for the frame after its press, a release for the frame after
//! whatever led to it, and a change of the keys held for the frame after the
//! click made with them.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};

/// This frame's input, what was held over from the last one first; the rest
/// from the first event that has to wait is held. True when something was, and
/// another frame is to be asked for.
pub fn pace(held: &mut Vec<Event>, raw: &mut RawInput) -> bool {
    let mut events = std::mem::take(held);
    events.append(&mut raw.events);
    let (mut pressed, mut moved, mut released) = (false, false, false);
    let cut = events.iter().position(|e| match e {
        Event::PointerButton { pressed: true, .. } => {
            pressed = true;
            false
        }
        Event::PointerMoved(_) => {
            moved = true;
            pressed
        }
        Event::PointerButton { pressed: false, .. } => {
            released = true;
            pressed || moved
        }
        Event::ModifiersChanged(_) => released,
        _ => false,
    });
    if let Some(at) = cut {
        *held = events.split_off(at);
    }
    raw.events = events;
    !held.is_empty()
}

/// The pointer played as `--pointer` says, a step a frame, so that a
/// screenshot can show what a press or a drag does: `x,y` moves it, `down` and
/// `up` press and let go the left button, `right` clicks the other, `ctrl`
/// holds Ctrl, `alt` Alt and `shift` Shift from there on, until `free` lets it
/// go, `key:S` presses a key, `copy`, `cut` and `paste` are Ctrl+C, X and V,
/// `text:words` types (no spaces), `wait` lets ten frames pass.
#[derive(Default)]
pub struct Played {
    steps: std::collections::VecDeque<String>,
    at: Pos2,
    keys: Modifiers,
}

impl Played {
    pub fn asked() -> Played {
        let words: Vec<String> = wavy_core::place::texts();
        let steps = words.iter().position(|a| a == "--pointer").and_then(|at| words.get(at + 1)).cloned().unwrap_or_default();
        // (The window is laid out by then.)
        let steps = steps.split_whitespace().flat_map(|s| std::iter::repeat_n(s.to_string(), if s == "wait" { 10 } else { 1 }));
        Played::of(std::iter::repeat_n("wait".to_string(), 10).chain(steps).collect())
    }

    fn of(steps: std::collections::VecDeque<String>) -> Played {
        // Nothing to play is no work.
        if steps.iter().all(|s| s == "wait") { Played::default() } else { Played { steps, ..Played::default() } }
    }

    /// The next step put among the frame's input; the window's own pointer is
    /// left out of it while it plays.
    pub fn step(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        if self.steps.is_empty() && self.at == Pos2::ZERO {
            return;
        }
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { .. } | Event::MouseMoved(_)));
        if let Some(step) = self.steps.pop_front() {
            let press = |button, pressed| Event::PointerButton { pos: self.at, button, pressed, modifiers: self.keys };
            match step.as_str() {
                "down" | "up" => raw.events.push(press(PointerButton::Primary, step == "down")),
                "right" => raw.events.extend([true, false].map(|p| press(PointerButton::Secondary, p))),
                "ctrl" | "alt" | "shift" | "free" => {
                    self.keys = match step.as_str() {
                        "ctrl" => Modifiers::CTRL | Modifiers::COMMAND,
                        "alt" => Modifiers::ALT,
                        "shift" => Modifiers::SHIFT,
                        _ => Modifiers::NONE,
                    };
                    raw.events.push(Event::ModifiersChanged(self.keys));
                }
                "copy" => raw.events.push(Event::Copy),
                "cut" => raw.events.push(Event::Cut),
                "paste" => raw.events.push(Event::Paste(" ".into())),
                "wait" => {}
                text if text.starts_with("text:") => raw.events.push(Event::Text(text[5..].into())),
                key if key.starts_with("key:") => {
                    if let Some(key) = egui::Key::from_name(&key[4..]) {
                        raw.events.extend([true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: self.keys }));
                    }
                }
                _ => {
                    if let Some((x, y)) = step.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                        self.at = Pos2::new(x, y);
                        raw.events.push(Event::PointerMoved(self.at));
                    }
                }
            }
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use crate::params::{number_at, Num};
    use eframe::egui::{Id, Modifiers, Pos2, Rect, Vec2};

    /// The frames egui gets for events that arrive together.
    fn frames(events: Vec<Event>) -> Vec<Vec<Event>> {
        let mut held = Vec::new();
        let mut raw = RawInput { events, ..Default::default() };
        let mut out = Vec::new();
        loop {
            let more = pace(&mut held, &mut raw);
            out.push(std::mem::take(&mut raw.events));
            if !more {
                return out;
            }
        }
    }

    #[test]
    fn a_quick_click_is_pressed_then_let_go() {
        let (at, down, up) = (moved(1.0, 1.0), button(1.0, 1.0, true), button(1.0, 1.0, false));
        assert_eq!(frames(vec![at.clone(), down.clone(), up.clone()]), [vec![at, down], vec![up]]);
    }

    #[test]
    fn a_movement_comes_before_the_release_and_after_the_press() {
        let (down, over, up) = (button(1.0, 1.0, true), moved(9.0, 1.0), button(9.0, 1.0, false));
        assert_eq!(frames(vec![over.clone(), up.clone()]), [vec![over.clone()], vec![up.clone()]]);
        assert_eq!(frames(vec![down.clone(), over.clone(), up.clone()]), [vec![down], vec![over], vec![up]]);
    }

    /// egui reads Ctrl or Shift as of the end of the frame.
    #[test]
    fn the_keys_of_a_click_are_let_go_after_it() {
        let (up, keys) = (button(1.0, 1.0, false), Event::ModifiersChanged(Modifiers::NONE));
        assert_eq!(frames(vec![up.clone(), keys.clone()]), [vec![up], vec![keys]]);
    }

    #[test]
    fn what_has_nothing_to_wait_for_goes_at_once_and_in_order() {
        let alone = vec![button(9.0, 1.0, false), moved(12.0, 1.0), moved(14.0, 1.0)];
        assert_eq!(frames(alone.clone()), [alone]);
        // Held events go ahead of what has come since.
        let mut held = vec![button(9.0, 1.0, false)];
        let mut raw = RawInput { events: vec![moved(12.0, 1.0)], ..Default::default() };
        assert!(!pace(&mut held, &mut raw));
        assert_eq!(raw.events, [button(9.0, 1.0, false), moved(12.0, 1.0)]);
    }

    /// Pressed, moved and let go between two frames: a number still takes the
    /// whole drag.
    #[test]
    fn a_quick_drag_of_a_number_loses_nothing() {
        let spec = Num::new(-1000.0, 1000.0);
        let mut bench = Bench::new();
        let mut held = Vec::new();
        let mut value = 10.0;
        let mut arrive = |events: Vec<Event>, value: &mut f64| {
            let mut raw = RawInput { events, ..Default::default() };
            loop {
                let more = pace(&mut held, &mut raw);
                bench.frame(std::mem::take(&mut raw.events), |ui| {
                    let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0));
                    number_at(ui, at, Id::unique("n"), value, &spec);
                });
                if !more {
                    break;
                }
            }
        };
        arrive(vec![], &mut value);
        arrive(vec![moved(20.0, 19.0)], &mut value);
        arrive(vec![button(20.0, 19.0, true)], &mut value);
        arrive(vec![moved(50.0, 19.0), button(50.0, 19.0, false)], &mut value);
        assert_eq!(value, 40.0);
        // All of it at once, and the pointer gone off the number by the end.
        arrive(vec![moved(20.0, 19.0)], &mut value);
        arrive(vec![button(20.0, 19.0, true), moved(220.0, 19.0), button(220.0, 19.0, false)], &mut value);
        assert_eq!(value, 240.0);
    }
}
