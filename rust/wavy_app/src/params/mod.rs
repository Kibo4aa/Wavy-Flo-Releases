//! The controls of a setting, drawn as the Qt program draws them (effect_ui.h
//! and main.cpp's ScrubSpin), so a panel only says what it edits:
//!
//! * [`number`] -- a blue value dragged right or up to raise it, clicked to
//!   type; with [`Num::angle`] an angle as After Effects writes it, "0x+0,0°".
//! * [`choice`] -- a list; [`combo`] -- a list in a box.
//! * [`check`] / [`check_text`] -- a switch.
//! * [`swatch`] -- a colour and its picker.
//! * [`gradient`] -- a gradient of colour stops and its editor.
//! * [`field`] -- a line of typed text in its box.
//! * [`point`] -- X, Y (and Z), and picking it in the viewer.
//! * [`transform`] -- values as the Timeline's Transform rows arrange them.
//! * [`slider`] -- a groove and handle.
//! * [`buttons`] -- a heading's chevron, fx eye and bin, a lock, push buttons.
//! * [`rows`] -- the lines they sit in: keyframe icon, name, value.
//! * [`page`] -- a Properties page's lines, one call each.
//! * [`cell`] -- a value behind its sign (size, leading, tracking, stroke).
//! * [`marks`] -- buttons of drawn marks, and the marks.
//! * [`paragraph`] -- the alignment buttons and the room about paragraphs.
//! * [`custom`] -- your own control drawn and handled, as AE's Drawbot.
//! * [`space`] -- how far apart things stand.
//!
//! Each control says with an [`Edit`] when an edit began, changed the value and
//! ended, and [`apply`] makes one undo step of it:
//!
//! ```ignore
//! let mut x = s.scene.layers[li].main_x;
//! let edit = params::number(ui, ("x", li), &mut x, &Num::new(-1e5, 1e5));
//! params::apply(s, edit, |s| Arc::make_mut(&mut s.scene.layers[li]).main_x = x);
//! ```

#![allow(dead_code, unused_imports)] // the whole kit is here to be called, whatever is in use yet

pub mod buttons;
mod cell;
mod check;
mod choice;
mod custom;
mod field;
mod gradient;
pub mod marks;
mod number;
pub mod page;
pub mod paragraph;
mod point;
pub mod rows;
pub mod space;
mod slider;
mod swatch;
pub mod transform;

pub use cell::cell;
pub use check::{check, check_inked, check_text, check_words};
pub use choice::{choice, choice_tip, choice_wide, combo, combo_look, ComboLook};
pub use custom::{custom, custom_at, Canvas};
pub use field::field;
pub use gradient::gradient;
pub use number::{decimal_mark, keep_escape, number, number_at, tab_stop, text_width as number_width, typed_out, typed_over, typed_value, typing as number_typing, unit, unit_ink, written, DialogNumber, Num, SCRUB_TIP};
pub use point::{point, Picked};
pub use slider::{slider, SliderLook};
pub use swatch::{swatch, swatch_at, Dialog as SwatchDialog, Frame as SwatchFrame};

use crate::app::State;

/// What an edit of one control did in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    /// An undo step is due: the first change of a drag, a pick or a typing.
    pub began: bool,
    pub changed: bool,
    /// The edit is over: its step is dropped if nothing came of it.
    pub ended: bool,
}

impl Edit {
    /// A change made at once, such as a click.
    pub const AT_ONCE: Edit = Edit { began: true, changed: true, ended: true };

    pub fn merge(&mut self, other: Edit) {
        self.began |= other.began;
        self.changed |= other.changed;
        self.ended |= other.ended;
    }
}

/// `edit` put on the project: its undo step taken, and `set` run when the
/// value changed. `set` changes the project and takes no step of its own.
pub fn apply(s: &mut State, edit: Edit, set: impl FnOnce(&mut State)) {
    if edit.began {
        s.history.checkpoint(&s.scene);
    }
    if edit.changed {
        set(s);
        s.mark();
    }
    if edit.ended {
        s.drop_unchanged_step();
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! A window of its own for a control, driven as the pointer would.
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};

    pub struct Bench {
        pub ctx: egui::Context,
        pub size: Vec2,
        time: f64,
    }

    impl Bench {
        pub fn new() -> Bench {
            Bench { ctx: egui::Context::default(), size: Vec2::new(400.0, 300.0), time: 0.0 }
        }

        /// One frame with these events, `draw` filling a window of `size` (400 x 300).
        pub fn frame(&mut self, events: Vec<Event>, mut draw: impl FnMut(&mut egui::Ui)) {
            self.time += 1.0 / 60.0;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, ..Default::default() };
            self.ctx.run_ui(input, |ui| draw(ui)).textures_delta.clear();
        }
    }

    pub fn moved(x: f32, y: f32) -> Event {
        Event::PointerMoved(Pos2::new(x, y))
    }

    pub fn button(x: f32, y: f32, pressed: bool) -> Event {
        Event::PointerButton { pos: Pos2::new(x, y), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    /// What a finger tells the program that comes down at `from`, is drawn as far as `by` and
    /// leaves again: the events of each frame.
    pub fn finger(from: Pos2, by: Vec2) -> Vec<Vec<Event>> {
        let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(1), phase, pos, force: None };
        let mut all = vec![vec![touch(egui::TouchPhase::Start, from), moved(from.x, from.y), button(from.x, from.y, true)]];
        for k in (1..=6).filter(|_| by != Vec2::ZERO) {
            let to = from + by * k as f32 / 6.0;
            all.push(vec![touch(egui::TouchPhase::Move, to), moved(to.x, to.y)]);
        }
        let to = from + by;
        all.push(vec![touch(egui::TouchPhase::End, to), button(to.x, to.y, false), Event::PointerGone]);
        all.push(Vec::new());
        all
    }
}
