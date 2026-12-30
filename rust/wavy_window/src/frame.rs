//! What the program takes from eframe on a computer, by the names it has there.

use std::marker::PhantomData;

/// What the program ends with.
pub type Result<T = ()> = std::result::Result<T, String>;

/// OpenGL, which there is none of here.
pub mod glow {
    pub struct Context;
}

/// The program, as eframe has it (the parts of it that are used).
pub trait App {
    /// A pass of the window: what is to be seen of it now.
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut Frame);

    /// A pass while it cannot be seen.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut Frame) {
        _ = (ctx, frame);
    }

    /// The program closes, or goes behind for the system to end it when it likes.
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {}

    /// It has been behind for a while, or the system is short of memory: what is only kept
    /// to be quicker is let go of. (Of those that are behind, the system ends the ones first
    /// that hold the most.)
    fn slims(&mut self) {}

    /// What lies under everything.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }

    /// The input as it comes in, before egui has it.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, _raw: &mut egui::RawInput) {}
}

/// How the last pass went.
#[derive(Default)]
pub struct IntegrationInfo {
    /// The seconds it took.
    pub cpu_usage: Option<f32>,
}

#[derive(Default)]
pub struct Frame {
    pub(crate) info: IntegrationInfo,
}

impl Frame {
    pub fn info(&self) -> &IntegrationInfo {
        &self.info
    }
}

/// What the program is made with.
pub struct CreationContext<'a> {
    pub egui_ctx: egui::Context,
    made: PhantomData<&'a ()>,
}

impl CreationContext<'_> {
    pub(crate) fn new(egui_ctx: egui::Context) -> Self {
        CreationContext { egui_ctx, made: PhantomData }
    }
}

// ---- Typing over the keyboard -------------------------------------------------------

/// What is typed is not to lie under the keyboard on the screen: by how many points the
/// window is shown higher than it is, `covered` of its `high` being under that.
pub fn lifted(typed: Option<&egui::output::IMEOutput>, high: f32, covered: f32) -> f32 {
    let Some(typed) = typed.filter(|_| covered > 0.0) else { return 0.0 };
    let seen = high - covered;
    let bottom = typed.cursor_rect.bottom().max(typed.rect.bottom().min(typed.cursor_rect.bottom() + 40.0));
    (bottom + 12.0 - seen).clamp(0.0, covered)
}

/// What the keyboard on the screen is told, `out` being what it was told last: to come (true)
/// as something is typed into, to go (false) as nothing is any more; and to come once more as
/// what is typed is `touched` again, for it may have been put away by hand since, or hold a
/// word half written that belongs where the caret was.
pub fn keyboard_told(out: bool, typed: Option<&egui::output::IMEOutput>, touched: bool) -> Option<bool> {
    let again = touched && typed.is_some_and(|t| t.should_interrupt_composition);
    (typed.is_some() != out || again).then_some(typed.is_some())
}

/// Whether what is shown was pressed or let go of in this pass.
pub fn is_touched(raw: &egui::RawInput) -> bool {
    raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. }))
}

/// What is shown, so much higher. Where the system writes over it (the time, the battery: the
/// uppermost `over` points) that stays on the plain `ground`, not on what has come to lie there.
pub fn higher(shapes: &mut Vec<egui::epaint::ClippedShape>, by: f32, over: f32, ground: egui::Color32) {
    if by == 0.0 {
        return;
    }
    let mut wide = 0.0f32;
    for shape in shapes.iter_mut() {
        shape.transform(egui::emath::TSTransform::from_translation(egui::vec2(0.0, -by)));
        wide = wide.max(shape.clip_rect.right().min(1e5));
    }
    if over > 0.0 {
        let strip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(wide, over));
        shapes.push(egui::epaint::ClippedShape::new(strip, egui::Shape::rect_filled(strip, 0.0, ground)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect, Vec2};

    /// Shown higher all of it is, and under the clock there is the ground alone; shown where
    /// it is, nothing is changed.
    #[test]
    fn what_is_higher_does_not_lie_under_the_clock() {
        let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 900.0));
        let of = |by: f32| {
            let mut shapes = vec![egui::epaint::ClippedShape::new(room, egui::Shape::rect_filled(Rect::from_min_size(Pos2::new(10.0, 50.0), Vec2::splat(20.0)), 0.0, egui::Color32::WHITE))];
            higher(&mut shapes, by, 30.0, egui::Color32::BLACK);
            shapes.iter().map(|s| (s.clip_rect, s.shape.visual_bounding_rect())).collect::<Vec<_>>()
        };
        assert_eq!(of(0.0).len(), 1);
        assert_eq!(of(0.0)[0].1.top(), 50.0);
        let shapes = of(35.0);
        assert_eq!((shapes[0].1.top(), shapes[0].0.top()), (15.0, -35.0));
        assert_eq!(shapes[1].1, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 30.0)), "over all that is there");
    }

    /// The keyboard comes with what is typed and goes with it; put away by hand it is back at
    /// the next touch of that, and at no other time.
    #[test]
    fn the_keyboard_comes_back_when_what_is_typed_is_touched() {
        let typed = |again: bool| egui::output::IMEOutput { rect: Rect::ZERO, cursor_rect: Rect::ZERO, purpose: egui::IMEPurpose::Normal, should_interrupt_composition: again };
        assert_eq!(keyboard_told(false, Some(&typed(true)), false), Some(true));
        assert_eq!(keyboard_told(true, None, true), Some(false));
        assert_eq!(keyboard_told(false, None, true), None);
        assert_eq!(keyboard_told(true, Some(&typed(false)), true), None, "a touch elsewhere");
        assert_eq!(keyboard_told(true, Some(&typed(true)), false), None, "asked for by the program, pass after pass");
        assert_eq!(keyboard_told(true, Some(&typed(true)), true), Some(true));
    }

    #[test]
    fn what_is_typed_stays_above_the_keyboard() {
        let typed = |top: f32| egui::output::IMEOutput { rect: Rect::from_min_size(Pos2::new(10.0, top), Vec2::new(300.0, 30.0)), cursor_rect: Rect::from_min_size(Pos2::new(40.0, top + 5.0), Vec2::new(1.0, 20.0)), purpose: egui::IMEPurpose::Normal, should_interrupt_composition: false };
        // No keyboard, and one that does not reach it.
        assert_eq!(lifted(Some(&typed(700.0)), 820.0, 0.0), 0.0);
        assert_eq!(lifted(Some(&typed(300.0)), 820.0, 400.0), 0.0);
        assert_eq!(lifted(None, 820.0, 400.0), 0.0);
        // Under it: a little above its edge afterwards, and never past the window's own end.
        assert_eq!(lifted(Some(&typed(500.0)), 820.0, 400.0), 122.0);
        assert_eq!(lifted(Some(&typed(815.0)), 820.0, 400.0), 400.0);
    }
}
