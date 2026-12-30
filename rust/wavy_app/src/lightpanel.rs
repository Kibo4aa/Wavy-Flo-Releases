//! The Light settings (main.cpp's Light tab): a light's Lamp and Aim, and how
//! a 3D layer takes the scene's lights (Surface) -- the Properties panel's
//! Light page, and Effect Controls.

use std::sync::Arc;

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Wtf8};

use crate::app::State;
use crate::edit;
use crate::params::page::{self, Line};
use crate::params::{self, Num};
use crate::properties::{self, fold, layer_choice, property};

const POINT: i32 = 0;
const SPOT: i32 = 1;
const SUN: i32 = 2;
const AMBIENT: i32 = 3;
const ENVIRONMENT: i32 = 4;

const KIND_HINTS: [&str; 5] = [
    "Shines every way from where it is",
    "A cone from where it is towards its aim",
    "From far away, along its aim: the same everywhere",
    "Evenly on everything, from no direction",
    "From every side, as a picture wrapped round the scene",
];
const FALLOFFS: [(&str, &str); 3] = [
    ("None", "As strong however far it reaches"),
    ("Smooth", "Whole within Radius, then fading out over Falloff Distance"),
    ("Inverse Square", "Whole within Radius, then weaker with the square of the distance, like a real lamp"),
];

/// particlesFitLayer: a layer that draws something.
pub(crate) fn draws(l: &Layer) -> bool {
    !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty" | b"effect" | b"group") && !l.is_structure()
}

/// layerCanBeLit: a layer the scene's lights can reach.
pub fn can_be_lit(l: &Layer) -> bool {
    l.three_d && draws(l)
}

/// One change to the layer, its own undo step.
fn set(s: &mut State, li: usize, change: impl FnOnce(&mut Layer)) {
    s.change(|scene| change(Arc::make_mut(&mut scene.layers[li])));
}

fn names(s: &State, keep: impl Fn(&Layer) -> bool) -> Vec<(Wtf8, String)> {
    s.scene.layers.iter().filter(|l| keep(l)).map(|l| (l.id.clone(), l.name.to_string())).collect()
}

/// A light's own settings: its lamp, where it aims and what it does.
pub fn lamp(ui: &mut egui::Ui, s: &mut State, li: usize) {
    fold(ui, s, "Lamp", "Light Lamp", true, |ui, s| lamp_lines(ui, s, li));
    let kind = s.scene.layers[li].light_kind.clamp(0, 4);
    if kind == SPOT || kind == SUN {
        fold(ui, s, "Aim", "Light Aim", true, |ui, s| aim(ui, s, li));
    }
    page::hint(
        ui,
        if kind == ENVIRONMENT {
            "An Environment light lights every 3D layer and model from all round, as its picture wrapped round the scene would: its middle straight ahead, its top straight up. Turn the light layer to turn it; a layer's Shine shows it reflected. The picture's layer can be hidden: it still lights."
        } else {
            "A light reaches 3D layers only. Where none of its light falls a layer goes dark, as it would in a room: an Ambient light lifts what the others leave in shadow."
        },
        false,
    );
}

fn lamp_lines(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let l = s.scene.layers[li].clone();
    let kind = l.light_kind.clamp(0, 4);
    let line = |name: &'static str| Line::new(name).group(true);
    let mut picked = kind as usize;
    let e = page::choice(ui, line("Kind"), &mut picked, &edit::LIGHT_KINDS, &KIND_HINTS);
    params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).light_kind = picked as i32);

    let hex = l.color.name().to_uppercase();
    let mut rgba = l.color.rgba_f();
    let e = page::swatch(ui, line("Color").tip(&hex), &mut rgba, ("Light Color", false));
    params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).color = properties::to_colour(rgba));

    if kind == ENVIRONMENT {
        // Any layer with a picture of its own.
        let pictured = names(s, |o| o.id != l.id && draws(o));
        let tip = "The layer whose picture this light wraps round the scene, read as a panorama: its middle straight ahead, its top straight up. It lights even with its eye off";
        if let Some(id) = layer_choice(ui, line("Picture").tip(tip), &l.light_picture(), "None: its colour from every side", &pictured) {
            set(s, li, |l| l.set_light_picture(&id));
        }
    }
    let number = |least: f64, most: f64, unit: &'static str| Num::new(least, most).decimals(0).suffix(unit);
    property(ui, s, Some(li), line("Intensity"), slot::LIGHT_INTENSITY, &number(0.0, 1000.0, " %"));
    if kind == SPOT {
        property(ui, s, Some(li), line("Cone Angle"), slot::LIGHT_CONE_ANGLE, &number(1.0, 180.0, "\u{00B0}").decimals(1));
        property(ui, s, Some(li), line("Cone Feather"), slot::LIGHT_CONE_FEATHER, &number(0.0, 100.0, " %"));
    }
    if kind == POINT || kind == SPOT {
        let falloff = l.light_falloff.clamp(0, 2);
        let mut picked = falloff as usize;
        let items = FALLOFFS.map(|f| f.0);
        let tips = FALLOFFS.map(|f| f.1);
        let e = page::choice(ui, line("Falloff"), &mut picked, &items, &tips);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).light_falloff = picked as i32);
        if falloff != 0 {
            property(ui, s, Some(li), line("Radius"), slot::LIGHT_RADIUS, &number(0.0, 100000.0, " px"));
        }
        if falloff == 1 {
            property(ui, s, Some(li), line("Falloff Distance"), slot::LIGHT_FALLOFF_DISTANCE, &number(1.0, 100000.0, " px"));
        }
    }
    // Ambient light comes from nowhere, an Environment light from
    // everywhere: neither throws shadows.
    if kind != AMBIENT && kind != ENVIRONMENT {
        let mut on = l.light_shadows;
        let tip = "Layers in this light's way throw shadows -- those whose Casts shadows is on, under Surface";
        let e = page::check(ui, line("Casts shadows").tip(tip), &mut on);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).light_shadows = on);
        if l.light_shadows {
            property(ui, s, Some(li), line("Shadow Darkness"), slot::LIGHT_SHADOW_DARKNESS, &number(0.0, 100.0, " %"));
            property(ui, s, Some(li), line("Shadow Softness"), slot::LIGHT_SHADOW_SOFTNESS, &number(0.0, 500.0, " px"));
            let tip = "How much softer a shadow is the farther behind its layer it falls: so many pixels for every hundred. Of layers whose shadow has the shape of their effects";
            property(ui, s, Some(li), line("Shadow Diffusion").tip(tip), slot::LIGHT_SHADOW_DIFFUSION, &number(0.0, 200.0, " %").decimals(1));
            let colour = l.shadow_colour();
            let mut rgba = colour.rgba_f();
            let tip = format!("{}: what is left of the light where a shadow falls", colour.name().to_uppercase());
            let e = page::swatch(ui, line("Shadow Color").tip(&tip), &mut rgba, ("Shadow Color", false));
            params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).set_shadow_colour(&properties::to_colour(rgba)));
        }
    }
}

/// Points the light at `where`, keyed where its aim is.
fn aim_at(s: &mut State, li: usize, to: [f64; 3]) {
    let t = s.scene.frame - s.scene.layers[li].start;
    s.change(|scene| {
        for (index, value) in [(slot::LIGHT_AIM_X, to[0]), (slot::LIGHT_AIM_Y, to[1]), (slot::LIGHT_AIM_Z, to[2])] {
            edit::set_property(scene, li, index, t, value);
        }
    });
}

/// Where a layer stands now: its anchor in the scene.
fn standing(s: &State, i: usize) -> [f64; 3] {
    let l = &s.scene.layers[i];
    let frames = Frames::new(&s.scene);
    let t = s.scene.frame - l.start;
    let at = |index: usize| frames.value(i, index as i32, t) as f32;
    let z = if l.three_d { at(slot::ANCHOR_Z) } else { 0.0 };
    let p = frames.world_matrix(i, s.scene.frame).map([at(slot::ANCHOR_X), at(slot::ANCHOR_Y), z]);
    [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]
}

fn aim(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let l = s.scene.layers[li].clone();
    let kept = l.aim_at_id();
    let aimable = names(s, |o| wavy_core::camera::can_keep_aimed_at(&l, o));
    // Keeping aimed at a layer, its own aim waits.
    let free = !aimable.iter().any(|a| a.0 == kept);
    let line = |name: &'static str| Line::new(name).group(true);
    // The aim on one line, as the Timeline writes a position.
    let axes = [slot::LIGHT_AIM_X, slot::LIGHT_AIM_Y, slot::LIGHT_AIM_Z];
    let px = Num::new(-100000.0, 100000.0).decimals(1);
    let specs = [px.tip("Aim X"), px.tip("Aim Y"), px.tip("Aim Z")];
    let mut aimed = axes.map(|p| properties::value_now(s, li, p));
    let at = line("Aim").on(free).room(ui, 18.0);
    let done = page::values(ui, at, "light aim", free, &mut aimed, &specs, None);
    params::apply(s, done.edit, |s| properties::set_value(s, li, axes[done.which], aimed[done.which]));
    if page::wide_button(ui, "Aim at the middle of the frame", "", free, true, 21.0) {
        let middle = [f64::from(s.scene.width) / 2.0, f64::from(s.scene.height) / 2.0, 0.0];
        aim_at(s, li, middle);
    }
    let layers = names(s, |o| o.id != l.id && draws(o));
    let tip = "Points the light at where a layer is now";
    if let Some(id) = layer_choice(ui, line("Aim at").tip(tip).on(free), &Wtf8::new(), "Choose a layer\u{2026}", &layers) {
        if let Some(i) = s.scene.layers.iter().position(|o| o.id == id) {
            let to = standing(s, i);
            aim_at(s, li, to);
        }
    }
    let tip = "Keeps the light shining at this layer wherever it or the light goes";
    if let Some(id) = layer_choice(ui, line("Keep aimed at").tip(tip), &kept, "Nothing", &aimable) {
        crate::cameracmds::set_keep_aimed(s, &[li], &id);
    }
}

/// How a 3D layer takes the scene's lights.
pub fn surface(ui: &mut egui::Ui, s: &mut State, li: usize) {
    if can_be_lit(&s.scene.layers[li]) {
        fold(ui, s, "Surface", "Light Surface", true, |ui, s| surface_lines(ui, s, li));
    }
}

fn surface_lines(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let l = s.scene.layers[li].clone();
    let (mut lights, mut shadowing) = (0, 0);
    for o in s.scene.layers.iter().filter(|o| o.kind == "light" && o.visible) {
        lights += 1;
        shadowing += i32::from(o.light_shadows && o.light_kind != AMBIENT);
    }
    let line = |name: &'static str| Line::new(name).group(true);
    let mut takes = l.accepts_lights;
    let e = page::check(ui, line("Lit by the scene's lights"), &mut takes);
    params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).accepts_lights = takes);
    let percent = Num::new(0.0, 100.0).decimals(0).suffix(" %");
    property(ui, s, Some(li), line("Shine").on(l.accepts_lights), slot::SURFACE_SHINE, &percent);
    property(ui, s, Some(li), line("Gloss").on(l.accepts_lights), slot::SURFACE_GLOSS, &percent);
    let mut casts = l.casts_shadows;
    let tip = "This layer throws a shadow on the 3D layers behind it, from every light whose Casts shadows is on";
    let e = page::check(ui, line("Casts shadows").tip(tip), &mut casts);
    params::apply(s, e, |s| {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.casts_shadows = casts;
        // (Those from before 0.57 keep the shadow they had until it is asked for.)
        if casts {
            l.set_casts_its_effects(true);
        }
    });
    if l.casts_shadows {
        let mut shaped = l.casts_its_effects();
        let tip = "The shadow is that of the layer with its effects: as sharp as it is seen, as soft as the light's Shadow Diffusion makes it where it falls, and blurred as it moves where Motion Blur is on. Off: that of the layer without them, as it was before 0.57";
        let e = page::check(ui, line("Shadow of its effects").tip(tip).on(l.kind != "model"), &mut shaped);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).set_casts_its_effects(shaped));
        let mut unseen = l.casts_only();
        let tip = "The layer itself is not drawn, only the shadow it throws on others";
        let e = page::check(ui, line("Shows only its shadow").tip(tip), &mut unseen);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).set_casts_only(unseen));
    }
    // A 3D model shows its own picture whatever: it is no plane to catch
    // them.
    let catches = l.kind != "model";
    if catches {
        let mut only = l.shadows_only();
        let tip = "The layer itself is not drawn, only the shadows other layers throw on it, darkening what is behind it. Line it up with a floor or wall in your footage to set 3D layers' shadows into the shot";
        let e = page::check(ui, line("Shows only the shadows on it").tip(tip).on(l.accepts_lights), &mut only);
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).set_shadows_only(only));
        if l.shadows_only() {
            let mut own = l.shown_in_shadow();
            let tip = "Where shadows fall this layer shows as it is, and nowhere else. Laid over another it gives that one's shadows their colors";
            let e = page::check(ui, line("In its own colors").tip(tip).on(l.accepts_lights), &mut own);
            params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).set_shown_in_shadow(own));
        }
    }
    let catcher = catches && l.shadows_only();
    let text = if l.casts_only() {
        let mut text = "This layer is not seen itself, only the shadow it throws on the 3D layers behind it.".to_string();
        if shadowing == 0 {
            text.push_str(" No light casts shadows yet: tick Casts shadows on one.");
        }
        text
    } else if lights == 0 && catcher {
        "No light in this Main yet: add one with Layer \u{2192} Add Light. Showing only the shadows on it, this layer shows nothing until a light throws one.".to_string()
    } else if lights == 0 {
        "No light in this Main yet: add one with Layer \u{2192} Add Light. Until then this layer is drawn as it always was.".to_string()
    } else if !l.accepts_lights {
        "This layer ignores the lights and is drawn as it always was.".to_string()
    } else if catcher {
        let mut text = if l.shown_in_shadow() {
            "This layer shows only where other layers throw shadows on it, as strong as they are.".to_string()
        } else {
            "Only the shadows other layers throw on it show, in the light's Shadow Color: line it up with a floor or wall in your footage to set them into the shot.".to_string()
        };
        if shadowing == 0 {
            text.push_str(" No light casts shadows yet: tick Casts shadows on one.");
        }
        text
    } else {
        let plural = if lights == 1 { "" } else { "s" };
        let mut text = format!("Lit by {lights} light{plural}. Shine is how strong the highlight is where a light glances off towards the camera; Gloss how small and sharp it is.");
        if l.casts_shadows && shadowing == 0 {
            text.push_str(" No light casts shadows yet: tick Casts shadows on one to see this layer's shadow.");
        }
        text
    };
    page::hint(ui, &text, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(s: &mut State, li: usize) {
        let ctx = egui::Context::default();
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                if s.scene.layers[li].kind == "light" {
                    lamp(ui, s, li);
                }
                surface(ui, s, li);
            }).textures_delta.clear();
        }
    }

    #[test]
    fn every_kind_of_light_and_a_lit_layer_draw() {
        let mut s = State::for_tests();
        s.add("light/Environment");
        for kind in 0..5 {
            Arc::make_mut(&mut s.scene.layers[0]).light_kind = kind;
            drawn(&mut s, 0);
        }
        s.add("fill");
        Arc::make_mut(&mut s.scene.layers[0]).three_d = true;
        assert!(can_be_lit(&s.scene.layers[0]));
        let steps = s.history.steps();
        drawn(&mut s, 0);
        assert_eq!(s.history.steps(), steps, "drawing changes nothing");
    }

    /// An Environment light wraps its picture round the scene: a layer facing
    /// the camera takes its colour from behind the camera.
    #[test]
    fn an_environment_lights_a_layer_with_its_picture() {
        let mut s = State::for_tests();
        s.scene.width = 64;
        s.scene.height = 36;
        s.scene.layers.clear();
        s.add("fill");
        let wall = s.scene.layers[0].id.clone();
        set(&mut s, 0, |l| {
            l.three_d = true;
            l.color = wavy_core::project::Color::from_str("white");
            l.p[slot::POSITION_X].base = 32.0;
            l.p[slot::POSITION_Y].base = 18.0;
        });
        // A red picture, hidden: it still lights.
        s.add("fill");
        set(&mut s, 0, |l| {
            l.color = wavy_core::project::Color::from_str("red");
            l.visible = false;
        });
        let red = s.scene.layers[0].id.clone();
        s.add("light/Environment");
        set(&mut s, 0, |l| l.set_light_picture(&red));

        let li = s.scene.layers.iter().position(|l| l.id == wall).unwrap();
        let mut renderer = wavy_render::Renderer::new();
        let picture = renderer.render(&s.scene, 0.0, 64, 36);
        let p = picture.pixel(32, 18).unwrap();
        assert!(p.red() > 200 && p.green() < 20 && p.blue() < 20, "{:?} of layer {li}", (p.red(), p.green(), p.blue()));
        // With no picture it is the light's own colour from every side.
        let light = 0;
        set(&mut s, light, |l| l.set_light_picture(&Wtf8::new()));
        let picture = renderer.render(&s.scene, 0.0, 64, 36);
        let p = picture.pixel(32, 18).unwrap();
        assert!(p.red() > 200 && p.green() > 200 && p.blue() > 200, "{:?}", (p.red(), p.green(), p.blue()));
    }

    /// The Qt program's own checks of an Environment light (lights_checks.cpp):
    /// a picture white above the horizon and black below, its layer hidden.
    #[test]
    fn an_environment_lights_planes_as_the_qt_program_does() {
        use wavy_core::project::{Color, Picture, Scene};
        let mut sky = vec![0u8; 64 * 32 * 4];
        for (i, p) in sky.chunks_exact_mut(4).enumerate() {
            let v = if i < 64 * 16 { 255 } else { 0 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let mut picture = Layer::new();
        picture.kind = "image".into();
        picture.picture = Picture::Data(crate::import::png_data_url(&sky, 64, 32).unwrap());
        picture.duration = 90.0;
        picture.visible = false;
        picture.p[slot::POSITION_X].base = 320.0;
        picture.p[slot::POSITION_Y].base = 180.0;
        let plane = |colour: &str, turn: f64, shine: f64, gloss: f64| {
            let mut l = Layer::new();
            l.kind = "shape".into();
            l.shape_kind = "rect".into();
            l.duration = 90.0;
            l.three_d = true;
            l.color = Color::from_str(colour);
            for (index, value) in [(slot::POSITION_X, 320.0), (slot::POSITION_Y, 180.0), (slot::SHAPE_WIDTH, 400.0), (slot::SHAPE_HEIGHT, 240.0), (slot::ROTATION_X, turn), (slot::SURFACE_SHINE, shine), (slot::SURFACE_GLOSS, gloss)] {
                l.p[index].base = value;
            }
            l
        };
        let light = |kind: i32, pictured: bool| {
            let mut l = Layer::new();
            l.kind = "light".into();
            l.duration = 90.0;
            l.three_d = true;
            l.light_kind = kind;
            l.color = Color::from_str("white");
            for (index, value) in [(slot::POSITION_X, 320.0), (slot::POSITION_Y, 180.0), (slot::POSITION_Z, -400.0), (slot::LIGHT_AIM_X, 320.0), (slot::LIGHT_AIM_Y, 180.0)] {
                l.p[index].base = value;
            }
            if pictured {
                l.set_light_picture(&picture.id);
            }
            l
        };
        let mut renderer = wavy_render::Renderer::new();
        let mut grey = |layers: &[&Layer]| {
            let scene = Scene { width: 640, height: 360, fps: 30, frames: 90, layers: layers.iter().map(|l| Arc::new((*l).clone())).collect(), ..Scene::default() };
            i32::from(renderer.render(&scene, 10.0, 640, 360).pixel(320, 180).unwrap().green())
        };
        // All of its picture the way it faces: half of it on a plane facing
        // the camera, (1 + sin 60) / 2 on one leaning back to face the sky,
        // (1 - sin 60) / 2 on one leaning forward to face the ground.
        let around = light(ENVIRONMENT, true);
        let ahead = grey(&[&around, &plane("white", 0.0, 0.0, 30.0), &picture]);
        let skyward = grey(&[&around, &plane("white", -60.0, 0.0, 30.0), &picture]);
        let earthward = grey(&[&around, &plane("white", 60.0, 0.0, 30.0), &picture]);
        assert!((ahead - 128).abs() <= 6 && (skyward - 238).abs() <= 8 && (earthward - 17).abs() <= 8, "{ahead} {skyward} {earthward}");
        // Turning the light's layer turns its picture.
        let mut upside_down = around.clone();
        upside_down.p[slot::ROTATION].base = 180.0;
        let turned = grey(&[&upside_down, &plane("white", -60.0, 0.0, 30.0), &picture]);
        assert!((turned - 17).abs() <= 8, "{turned}");
        // With no picture it is its colour from every side.
        let plain = light(ENVIRONMENT, false);
        let as_environment = grey(&[&plain, &plane("#c8785a", 0.0, 0.0, 30.0)]);
        let as_ambient = grey(&[&light(AMBIENT, false), &plane("#c8785a", 0.0, 0.0, 30.0)]);
        assert!((as_environment - as_ambient).abs() <= 1, "{as_environment} {as_ambient}");
        let reflected = grey(&[&plain, &plane("black", 0.0, 50.0, 30.0)]);
        assert!((reflected - 128).abs() <= 2, "{reflected}");
        // A shiny black plane mirrors the picture.
        let mirrored = (grey(&[&around, &plane("black", -60.0, 100.0, 100.0), &picture]), grey(&[&around, &plane("black", 60.0, 100.0, 100.0), &picture]));
        assert!(mirrored.0 > 230 && mirrored.1 < 25, "{mirrored:?}");
        // It lights the same with its layer hidden or shown.
        let lit = plane("white", 0.0, 0.0, 30.0);
        let mut shown = picture.clone();
        shown.visible = true;
        shown.p[slot::POSITION_X].base = -1000.0;
        assert_eq!(grey(&[&around, &lit, &picture]), grey(&[&around, &lit, &shown]));
    }
}
