//! A point parameter's line: its values as the Timeline's Transform rows
//! arrange them, "797,8 x 560,0" ([`transform`]), then the button that picks it
//! in the viewer.

use std::hash::Hash;

use eframe::egui;

use super::buttons::PickButton;
use super::{space, transform, Edit, Num};

/// What a point's controls did: its values' edit, and the pick button clicked.
#[derive(Clone, Copy, Default)]
pub struct Picked {
    pub edit: Edit,
    pub pick: bool,
}

/// The axes of `values` (two or three), each within `spec`; then the pick
/// button (`None`: no button).
pub fn point(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, values: &mut [f64], spec: &Num, picking: Option<PickButton>) -> Picked {
    let mut done = Picked::default();
    let salt = egui::IdSalt::new(salt);
    // Room kept for the button after the values.
    let button = if picking.is_some() { space::FIELD_GAP + 20.0 } else { 0.0 };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::FIELD_GAP;
        done.edit = transform::values(ui, salt, values, &[*spec], None, button).edit;
        if let Some(button) = picking {
            done.pick = super::buttons::pick(ui, button);
        }
    });
    done
}
