//! Where footage and sound are not played yet (off Windows and macOS): the
//! same doors as footage.rs, for the parts of the program that knock on them.

use eframe::egui;
use wavy_core::project::Scene;

#[derive(Default)]
pub struct Media {
    pub muted: bool,
    pub scrub_sound: bool,
}

impl Media {
    pub fn set_scrub_sound(&mut self, on: bool) {
        self.scrub_sound = on;
    }

    pub fn begin_scrub(&mut self, _: &egui::Context, _: &Scene) {}

    pub fn hear_scrub(&mut self, _: &egui::Context, _: &Scene, _ctrl: bool) {}

    pub fn meters(&mut self, _: &egui::Context, _: &Scene) -> [f32; 2] {
        [0.0; 2]
    }
}
