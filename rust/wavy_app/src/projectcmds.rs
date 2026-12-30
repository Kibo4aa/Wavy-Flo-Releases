//! Layer > Camera > Project Picture onto Layers (main.cpp's
//! projectPictureDialog and projectPictureCore), and the Projected Picture
//! settings of a 3D layer: a picture cast onto flat 3D layers from a camera,
//! as a projector would cast it.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui;
use wavy_core::project::{Projection, Wtf8};
use wavy_render::projection::{can_be_projected, can_show};

use crate::app::State;
use crate::params::page::{self, Line};
use crate::params::{self, Num};
use crate::properties::{fold, layer_choice};

const NAME: &str = "Project Picture onto Layers";

/// The dialog, open: the layers cast onto and what is chosen.
pub struct Dialog {
    casts: Vec<Wtf8>,
    picture: Wtf8,
    camera: Wtf8,
    held: bool,
    frame: i32,
    keep_own: bool,
    hide: bool,
}

fn kept(key: &str, otherwise: bool) -> bool {
    match wavy_script::settings::app_get("camera", key).string().as_str() {
        "true" => true,
        "false" => false,
        _ => otherwise,
    }
}

pub fn open(s: &mut State) {
    let chosen = s.targets();
    let casts: Vec<usize> = chosen.iter().copied().filter(|&i| can_show(&s.scene.layers[i])).collect();
    if casts.is_empty() {
        s.status = "Select the 3D layers to cast a picture onto: flat 3D layers lined up with the picture's floor and walls.".into();
        return;
    }
    let layers = &s.scene.layers;
    // The picture: a selected layer that is not 3D, else the topmost picture
    // or footage that is not.
    let suggested = chosen
        .iter()
        .find(|&&i| !layers[i].three_d && can_be_projected(&layers[i]))
        .map(|&i| layers[i].id.clone())
        .or_else(|| layers.iter().find(|l| !l.three_d && (l.kind == "image" || l.kind == "video")).map(|l| l.id.clone()));
    let offered: Vec<&Wtf8> = layers.iter().enumerate().filter(|(i, l)| can_be_projected(l) && !casts.contains(i)).map(|(_, l)| &l.id).collect();
    let Some(first) = offered.first() else {
        s.status = "There is no picture to cast: bring a photo or footage in as a layer first.".into();
        return;
    };
    let picture = suggested.filter(|id| offered.contains(&id)).unwrap_or_else(|| (*first).clone());
    let last = (s.scene.frames - 1).max(0);
    s.projecting = Some(Dialog {
        casts: casts.iter().map(|&i| layers[i].id.clone()).collect(),
        picture,
        camera: Wtf8::new(),
        held: kept("projectHeld", true),
        frame: (s.scene.frame.floor() as i32).clamp(0, last),
        keep_own: kept("projectKeepOwn", false),
        hide: kept("projectHide", true),
    });
}

/// projectPictureCore: `picture` cast onto those of `layers` that can show
/// it, in one step. How many, and what to say of it (why none, when none).
#[allow(clippy::too_many_arguments)]
pub fn project(s: &mut State, layers: &[usize], picture: &Wtf8, camera: &Wtf8, held: bool, frame: f64, keep_own: bool, hide: bool) -> (usize, String) {
    let none = |why: &str| (0, why.to_string());
    let Some(source) = s.scene.layers.iter().find(|l| l.id == *picture && can_be_projected(l)) else {
        return none("Choose a layer with a picture to cast.");
    };
    if !camera.is_empty() && !s.scene.layers.iter().any(|l| l.id == *camera && l.kind == "camera") {
        return none("That camera is not in this Main.");
    }
    let mut targets: Vec<usize> = Vec::new();
    for &i in layers {
        let Some(l) = s.scene.layers.get(i) else { continue };
        if l.id == *picture || l.locked || !can_show(l) || targets.contains(&i) {
            continue;
        }
        targets.push(i);
    }
    if targets.is_empty() {
        return none("Select the 3D layers to cast the picture onto: flat 3D layers, such as solids, lined up with the picture's floor and walls.");
    }
    let name = source.name.to_string();
    let at = if frame.is_finite() { (frame + 0.5).floor().max(0.0) } else { 0.0 };
    let cast = Projection { picture: picture.clone(), camera: camera.clone(), held, frame: at, keep_own };
    s.change(|scene| {
        for &i in &targets {
            Arc::make_mut(&mut scene.layers[i]).set_projection(&cast);
        }
        if hide {
            for l in scene.layers.iter_mut().filter(|l| l.id == *picture) {
                Arc::make_mut(l).visible = false;
            }
        }
    });
    let said = if held { format!("{name} cast from where the camera stood at frame {at}.") } else { format!("{name} cast from the camera at every frame.") };
    (targets.len(), said)
}

fn names(s: &State, keep: impl Fn(&wavy_core::project::Layer) -> bool) -> Vec<(Wtf8, String)> {
    s.scene.layers.iter().filter(|l| keep(l)).map(|l| (l.id.clone(), l.name.to_string())).collect()
}

/// A list of layers to choose one of, `none` first when there is such a
/// choice.
fn choose(ui: &mut egui::Ui, salt: &str, chosen: &mut Wtf8, none: Option<&str>, offered: &[(Wtf8, String)]) -> bool {
    let before = chosen.clone();
    let shown = offered.iter().find(|o| o.0 == *chosen).map(|o| o.1.as_str()).or(none).unwrap_or("");
    egui::ComboBox::from_id_salt(salt).width(190.0).selected_text(shown).show_ui(ui, |ui| {
        if let Some(none) = none {
            ui.selectable_value(chosen, Wtf8::new(), none);
        }
        for (id, name) in offered {
            ui.selectable_value(chosen, id.clone(), name);
        }
    });
    *chosen != before
}

/// The dialog; called every pass over the window.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.projecting.take() else { return };
    let pictures: Vec<(Wtf8, String)> = names(s, |l| can_be_projected(l) && !d.casts.contains(&l.id));
    let cameras = names(s, |l| l.kind == "camera");
    let last = (s.scene.frames - 1).max(0);
    let mut shown = true;
    let mut answer = None;
    egui::Window::new(NAME).collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
        ui.set_max_width(400.0);
        let who = match d.casts.len() {
            1 => "The selected 3D layer shows".to_string(),
            n => format!("The {n} selected 3D layers show"),
        };
        ui.label(format!("{who} the picture as the camera saw it, cast along its rays as a projector would. Line the layers up with the picture's floor and walls first: then the camera can move and the picture stays on them."));
        egui::Grid::new("project picture").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Picture");
            choose(ui, "cast picture", &mut d.picture, None, &pictures);
            ui.end_row();
            ui.label("From");
            choose(ui, "cast from", &mut d.camera, Some("The Main's camera"), &cameras);
            ui.end_row();
            ui.checkbox(&mut d.held, "Camera held at frame");
            ui.add_enabled(d.held, crate::params::DialogNumber::new(&mut d.frame).range(0..=last));
            ui.end_row();
        });
        ui.checkbox(&mut d.keep_own, "Layers keep their own picture where none is cast");
        ui.checkbox(&mut d.hide, "Turn the picture's own layer off");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            for (key, on) in [("projectHeld", d.held), ("projectKeepOwn", d.keep_own), ("projectHide", d.hide)] {
                wavy_script::settings::app_set("camera", key, &wavy_script::V::from(on));
            }
            let layers: Vec<usize> = s.scene.layers.iter().enumerate().filter(|(_, l)| d.casts.contains(&l.id)).map(|(i, _)| i).collect();
            let (count, said) = project(s, &layers, &d.picture, &d.camera, d.held, f64::from(d.frame), d.keep_own, d.hide);
            s.status = match count {
                0 => format!("Nothing cast. {said}"),
                1 => format!("1 layer shows {said}"),
                n => format!("{n} layers show {said}"),
            };
        }
        None if shown => s.projecting = Some(d),
        _ => {}
    }
}

/// Projected Picture (the Light page and Effect Controls), on a layer a
/// picture can be cast onto.
pub fn section(ui: &mut egui::Ui, s: &mut State, li: usize) {
    if can_show(&s.scene.layers[li]) {
        fold(ui, s, "Projected Picture", "Light Projection", true, |ui, s| lines(ui, s, li));
    }
}

fn lines(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let l = &s.scene.layers[li];
    let id = l.id.clone();
    let was = l.projection();
    let mut p = was.clone();
    let casting = !p.picture.is_empty();
    let pictures = names(s, |o| o.id != id && can_be_projected(o));
    let cameras = names(s, |o| o.kind == "camera");
    let last = f64::from((s.scene.frames - 1).max(0));
    let line = |name: &'static str| Line::new(name).group(true);

    let tip = "The layer whose picture is cast onto this one, as the camera saw it. It is cast even with its eye off";
    if let Some(picked) = layer_choice(ui, line("Picture").tip(tip), &p.picture, "None", &pictures) {
        p.picture = picked;
    }
    let tip = "The camera the picture is cast from: where it stands, the way it looks and its Zoom";
    if let Some(picked) = layer_choice(ui, line("From").tip(tip).on(casting), &p.camera, "The Main's camera", &cameras) {
        p.camera = picked;
    }
    let tip = "Casts the picture from where the camera stood at that frame, so the camera can move away and the picture stays on the layers. Off, it is cast from the camera at every frame";
    page::check(ui, line("Camera held at one frame").tip(tip).on(casting), &mut p.held);
    let mut frame = p.frame;
    let edit = page::number(ui, line("Frame").on(casting && p.held), &mut frame, &Num::new(0.0, last).decimals(0));
    p.frame = frame;
    page::check(ui, line("Keeps its own picture where none is cast").on(casting), &mut p.keep_own);
    let hint = if !casting {
        "Cast a picture onto this layer from a camera, as a projector would: line 3D layers up with a photo's floor and walls, cast the photo onto them from the camera that sees it so, then move the camera. Layer > Camera > Project Picture onto Layers sets several at once.".to_string()
    } else if p.held {
        format!("Cast from where the camera stood at frame {}: move the camera away and the picture stays on the layer, seen from a new side.", p.frame)
    } else {
        "Cast from the camera at every frame, as it moves.".to_string()
    };
    page::hint(ui, &hint, true);
    // Cast for the first time: from the camera as it stands at the frame
    // shown.
    if !casting && !p.picture.is_empty() {
        p.frame = s.scene.frame.floor().max(0.0);
    }
    // The frame dragged is one step; anything picked or ticked, one of its own.
    if edit.began || edit.changed || edit.ended {
        params::apply(s, edit, |s| Arc::make_mut(&mut s.scene.layers[li]).set_projection(&p));
    } else if p != was {
        s.change(|scene| Arc::make_mut(&mut scene.layers[li]).set_projection(&p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;
    use wavy_core::project::{slot, Color};

    fn pixel(s: &State, x: u32, y: u32) -> [u8; 4] {
        let drawn = wavy_render::Renderer::new().render(&s.scene, 0.0, 200, 100);
        let p = drawn.pixel(x, y).expect("in the picture").demultiply();
        [p.red(), p.green(), p.blue(), p.alpha()]
    }

    #[test]
    fn a_picture_is_cast_onto_a_wall() {
        let mut s = State::for_tests();
        let (photo, wall) = s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
            let none = Wtf8::new();
            edit::add_layer(scene, "fill", &none);
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.color = Color::from_name(&"#ff0000".encode_utf16().collect::<Vec<_>>());
            l.name = Wtf8::from("Photo");
            let photo = l.id.clone();
            edit::add_layer(scene, "fill", &none);
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.color = Color::from_name(&"#ffffff".encode_utf16().collect::<Vec<_>>());
            l.three_d = true;
            l.p[slot::POSITION_Z].base = 300.0;
            (photo, l.id.clone())
        });
        assert_eq!(pixel(&s, 100, 50), [255, 255, 255, 255], "the wall before");
        let (count, said) = project(&mut s, &[0], &photo, &Wtf8::new(), true, 0.0, false, true);
        assert_eq!((count, said.as_str()), (1, "Photo cast from where the camera stood at frame 0."));
        assert_eq!(s.scene.layers[0].projection(), Projection { picture: photo.clone(), ..Projection::default() });
        assert!(!s.scene.layers[1].visible);
        assert_eq!(pixel(&s, 100, 50), [255, 0, 0, 255], "the photo on the wall");
        assert_eq!(pixel(&s, 2, 2)[0], pixel(&s, 2, 2)[1], "nothing red off the wall");

        // Copied together (a paste, a group), the wall's copy casts the
        // photo's copy.
        let mut parts: Vec<_> = s.scene.layers.iter().map(|l| (**l).clone()).collect();
        let map = edit::renew_layer_ids(&mut parts);
        assert_eq!(parts[0].id, map[&wall]);
        assert_eq!(parts[0].projection().picture, map[&photo]);

        // Duplicated alone, it still casts the photo, and is told apart by
        // its name.
        s.picked = [0].into_iter().collect();
        s.chosen = Some(0);
        let was = s.scene.layers[0].name.to_string();
        s.duplicate();
        assert_eq!(s.scene.layers[0].name.to_string(), format!("{was} copy"));
        assert_eq!(s.scene.layers[0].projection().picture, photo);

        // Picked in the controls as None, the layer casts nothing.
        let mut bare = (*s.scene.layers[0]).clone();
        bare.set_projection(&Projection::default());
        assert!(!bare.extra.contains("projection"));
    }

    #[test]
    fn the_projection_settings_draw() {
        let mut s = State::for_tests();
        s.change(|scene| {
            edit::add_layer(scene, "fill", &Wtf8::new());
            Arc::make_mut(&mut scene.layers[0]).three_d = true;
        });
        s.chosen = Some(0);
        s.picked = [0].into_iter().collect();
        s.change(|scene| {
            edit::add_layer(scene, "fill", &Wtf8::new());
        });
        s.chosen = Some(1);
        s.picked = [1].into_iter().collect();
        open(&mut s);
        assert!(s.projecting.is_some());
        let ctx = egui::Context::default();
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                section(ui, &mut s, 1);
                frame(ui.ctx(), &mut s);
            }).textures_delta.clear();
        }
        assert!(s.projecting.is_some(), "open until answered");
    }
}
