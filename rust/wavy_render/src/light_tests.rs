//! Light worked out by the graphics card where it lays a layer (lights.rs,
//! `wavy_gpu`'s lit.rs) held against the same worked out here. Nothing is
//! checked where there is no card.

use std::cell::Cell;
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::edit;
use wavy_core::project::{slot, Color, Json, Layer, Object, Scene, Wtf8};

use crate::follow_tests::shape;
use crate::{staged, Renderer};

const WIDE: u32 = 400;
const HIGH: u32 = 240;
const KINDS: [&str; 5] = ["Point", "Spot", "Sun", "Ambient", "Environment"];

/// Colours that change smoothly on a plane laid back in depth, behind it.
fn floor() -> Layer {
    let mut l = shape("floor", "rect", (200.0, 120.0), 460.0, [210, 190, 160, 255]);
    l.three_d = true;
    l.accepts_lights = true;
    l.p[slot::ROTATION_X].base = -38.0;
    l.p[slot::POSITION_Z].base = 60.0;
    // (Through a picture of its own, kept and put where it goes.)
    l.blur = 3.0;
    l
}

fn square(at: (f64, f64, f64), side: f64, colour: [u8; 4]) -> Layer {
    let mut l = shape("square", "rect", (at.0, at.1), side, colour);
    l.three_d = true;
    l.accepts_lights = true;
    l.casts_shadows = true;
    l.p[slot::POSITION_Z].base = at.2;
    l.p[slot::ROTATION_Y].base = 20.0;
    l
}

fn lamp(kind: &str, with: impl Fn(&mut Layer)) -> Layer {
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, frames: 30, ..Scene::default() };
    s.layers.clear();
    let at = edit::add_layer(&mut s, &format!("light/{kind}"), &Wtf8::default()).expect("a light");
    let mut l = (*s.layers[at]).clone();
    l.duration = 90.0;
    l.id = format!("lamp {kind}").into();
    l.color = Color::from_str("#ffe0c0");
    l.p[slot::LIGHT_INTENSITY].base = 80.0;
    with(&mut l);
    l
}

fn scene(layers: Vec<Layer>) -> Scene {
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, ..Scene::default() };
    s.layers = layers.into_iter().map(Arc::new).collect();
    s
}

/// A mask over the middle of a layer, 40 px a side, and so far wider.
fn mask(expansion: f64) -> Json {
    let pair = |x: f64, y: f64| crate::maskshapes::pair((x, y));
    let node = |(x, y): (f64, f64)| {
        let mut o = Object::new();
        o.insert("p", pair(x, y));
        o.insert("in", pair(0.0, 0.0));
        o.insert("out", pair(0.0, 0.0));
        Json::Object(o)
    };
    let mut o = Object::new();
    o.insert("points", Json::Array([(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)].map(node).to_vec()));
    o.insert("closed", Json::Bool(true));
    o.insert("mode", Json::String("Add".into()));
    o.insert("expansion", Json::Double(expansion));
    Json::Object(o)
}

/// The frame as it comes out here, and as it does with the card putting it
/// together: how far apart at the most away from the edges of what is drawn as
/// `without` of the scene is not -- the card draws an outline's edges finer --,
/// and how many values are more than two there.
fn apart(s: &Scene, frame: f64, outlined: &[&str]) -> Option<(u8, usize, Pixmap)> {
    let edges = edges_of(s, frame, outlined);
    let draw = || Renderer::new().render(s, frame, WIDE, HIGH);
    let here = draw();
    wavy_gpu::card()?;
    staged::THERE.with(|t| t.set(true));
    let before = staged::frames();
    let there = draw();
    staged::THERE.with(|t| t.set(false));
    assert!(staged::frames() > before, "on the card: {:?}", staged::failure());
    let differ = |(a, b): (&u8, &u8)| a.abs_diff(*b);
    let within = |(k, d): (usize, u8)| if edges[k / 4] { 0 } else { d };
    let all: Vec<u8> = here.data().iter().zip(there.data()).map(differ).enumerate().map(within).collect();
    let most = all.iter().copied().max().unwrap_or(0);
    let many = all.iter().filter(|d| **d > 2).count();
    if many > 0 {
        let k = all.iter().position(|d| *d == most).unwrap() / 4;
        let at = |p: &Pixmap| <[u8; 4]>::try_from(&p.data()[k * 4..k * 4 + 4]).unwrap();
        println!("  {most} apart at ({}, {}): {:?} here, {:?} there; {many} by more than two", k as u32 % WIDE, k as u32 / WIDE, at(&here), at(&there));
    }
    Some((most, many, here))
}

/// Where the edges of these layers are, a pixel round them.
fn edges_of(s: &Scene, frame: f64, outlined: &[&str]) -> Vec<bool> {
    let mut edges = vec![false; (WIDE * HIGH) as usize];
    for id in outlined {
        let mut one = s.clone();
        one.layers.retain(|l| l.id == *id || l.kind == "camera");
        let drawn = Renderer::new().render(&one, frame, WIDE, HIGH);
        let there = |x: i32, y: i32| drawn.pixel(x.clamp(0, WIDE as i32 - 1) as u32, y.clamp(0, HIGH as i32 - 1) as u32).map_or(0, |p| p.alpha());
        for (k, edge) in edges.iter_mut().enumerate() {
            let (x, y) = (k as i32 % WIDE as i32, k as i32 / WIDE as i32);
            let own = there(x, y);
            *edge |= (-1..=1).any(|dy| (-1..=1).any(|dx| there(x + dx, y + dy).abs_diff(own) > 4));
        }
    }
    edges
}

/// Every kind of lamp, every falloff, shine, only the shadows, the shadows of
/// planes: on a layer that is a picture, its edges out of the frame.
#[test]
fn light_falls_on_the_card_as_it_falls_here() {
    let mut wide = floor();
    wide.p[slot::SHAPE_WIDTH].base = 2400.0;
    wide.p[slot::SHAPE_HEIGHT].base = 2400.0;
    wide.p[slot::ROTATION_X].base = -18.0;
    let mut worst = 0;
    for kind in KINDS {
        for (falloff, shine, gloss, only) in [(0, 0.0, 0.0, false), (1, 70.0, 20.0, false), (2, 100.0, 60.0, false), (0, 0.0, 0.0, true)] {
            for softness in [0.0, 14.0] {
                let mut ground = wide.clone();
                ground.p[slot::SURFACE_SHINE].base = shine;
                ground.p[slot::SURFACE_GLOSS].base = gloss;
                if only {
                    ground.extra.insert("shadowsOnly", Json::Bool(true));
                }
                let mut caster = square((150.0, 90.0, -120.0), 60.0, [255, 255, 255, 255]);
                caster.opacity_to(0.7);
                let bulb = lamp(kind, |l| {
                    l.light_falloff = falloff;
                    l.p[slot::LIGHT_SHADOW_SOFTNESS].base = softness;
                    l.p[slot::LIGHT_SHADOW_DARKNESS].base = 85.0;
                });
                let s = scene(vec![bulb, lamp("Ambient", |_| {}), caster, ground]);
                let Some((most, many, here)) = apart(&s, 3.0, &["square"]) else { return };
                let shows = here.data().iter().filter(|v| **v > 8).count();
                println!("{kind} falloff {falloff} shine {shine} only {only} softness {softness}: {most} apart, {many} by more than two; {shows} shown");
                worst = worst.max(many);
            }
        }
    }
    // (A few on the edge of a shadow that is not soft at all.)
    assert!(worst < 40, "{worst} values more than two apart");
}

/// The shadow of a model, near and far, soft and hard; a model lit itself; the
/// camera's fog over all of it.
#[test]
fn what_a_model_shadows_is_the_same_on_the_card() {
    let mut worst = 0;
    for kind in ["Point", "Spot", "Sun"] {
        for (softness, fogged) in [(0.0, false), (3.0, true), (26.0, false)] {
            let mut cube = crate::model::tests::cube_layer(90.0);
            cube.id = "cube".into();
            cube.duration = 90.0;
            cube.casts_shadows = true;
            cube.p[slot::POSITION_X].base = 170.0;
            cube.p[slot::POSITION_Y].base = 100.0;
            cube.p[slot::POSITION_Z].base = -90.0;
            cube.p[slot::ROTATION_Y].base = 30.0;
            cube.p[slot::ROTATION_X].base = 25.0;
            let bulb = lamp(kind, |l| {
                l.p[slot::LIGHT_SHADOW_SOFTNESS].base = softness;
                l.p[slot::LIGHT_SHADOW_DARKNESS].base = 100.0;
            });
            let mut ground = floor();
            ground.p[slot::SHAPE_WIDTH].base = 2400.0;
            ground.p[slot::SHAPE_HEIGHT].base = 2400.0;
            ground.p[slot::SURFACE_SHINE].base = 40.0;
            let mut layers = vec![bulb, lamp("Ambient", |_| {}), cube, ground];
            if fogged {
                let mut s = scene(Vec::new());
                let at = edit::add_layer(&mut s, "camera", &Wtf8::default()).expect("a camera");
                let mut camera = (*s.layers[at]).clone();
                camera.duration = 90.0;
                camera.fog_enabled = true;
                camera.fog_amount = 70.0;
                (camera.fog_start, camera.fog_end) = (500.0, 760.0);
                layers.insert(0, camera);
            }
            let Some((most, many, _)) = apart(&scene(layers), 3.0, &[]) else { return };
            println!("{kind} softness {softness} fog {fogged}: {most} apart, {many} by more than two");
            worst = worst.max(many);
        }
    }
    assert!(worst < 60, "{worst} values more than two apart");
}

/// On the move through the shutter: each moment lit where it is then.
#[test]
fn light_on_what_moves_is_the_same_on_the_card() {
    let moving = |mut l: Layer, which: usize, far: f64| {
        l.motion_blur = true;
        let base = l.p[which].base;
        l.p[which].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, base - far);
            wavy_core::keys::set(k, 30.0, base + far);
        });
        l
    };
    let mut words = Layer::new();
    words.id = "words".into();
    words.kind = "text".into();
    words.text = "Wavy".into();
    words.duration = 90.0;
    words.three_d = true;
    words.accepts_lights = true;
    words.p[slot::POSITION_X].base = 260.0;
    words.p[slot::POSITION_Y].base = 150.0;
    words.p[slot::POSITION_Z].base = -40.0;
    let mut square = moving(square((150.0, 90.0, -120.0), 60.0, [255, 200, 120, 255]), slot::POSITION_X, 160.0);
    square.p[slot::OPACITY].base = 0.8;
    let mut ground = floor();
    ground.p[slot::SHAPE_WIDTH].base = 2400.0;
    ground.p[slot::SHAPE_HEIGHT].base = 2400.0;
    let ground = moving(ground, slot::ROTATION_X, 25.0);
    let bulb = moving(lamp("Point", |l| l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 8.0), slot::POSITION_X, 200.0);
    let s = scene(vec![bulb, lamp("Ambient", |_| {}), moving(words, slot::POSITION_Y, 120.0), square, ground]);
    let Some((most, many, _)) = apart(&s, 14.0, &[]) else { return };
    println!("moving: {most} apart, {many} by more than two");
    // (The square's edges, smeared.)
    assert!(most <= 6 && many < 4000, "{most} apart, {many} by more than two");
}

/// Lit by a picture all round it, turning, on a surface that mirrors it: at one
/// moment, and at each of the shutter's -- the picture made into light once.
#[test]
fn a_picture_all_round_lights_the_same_on_the_card() {
    let mut sky = shape("sky", "rect", (200.0, 120.0), 300.0, [250, 160, 60, 255]);
    sky.p[slot::SHAPE_HEIGHT].base = 120.0;
    sky.blur = 30.0;
    let mut around = lamp("Environment", |l| l.p[slot::ROTATION_Y].base = 40.0);
    around.set_light_picture(&"sky".into());
    around.p[slot::ROTATION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, -60.0);
        wavy_core::keys::set(k, 30.0, 90.0);
    });
    let mut ground = floor();
    ground.p[slot::SHAPE_WIDTH].base = 2400.0;
    ground.p[slot::SHAPE_HEIGHT].base = 2400.0;
    ground.p[slot::ROTATION_X].base = -18.0;
    ground.p[slot::SURFACE_SHINE].base = 70.0;
    ground.p[slot::SURFACE_GLOSS].base = 55.0;
    let plain = {
        let mut lone = around.clone();
        lone.set_light_picture(&"".into());
        Renderer::new().render(&scene(vec![lone, ground.clone()]), 12.0, WIDE, HIGH)
    };
    for blurred in [false, true] {
        ground.motion_blur = blurred;
        ground.p[slot::POSITION_X].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, 100.0);
            wavy_core::keys::set(k, 30.0, 300.0);
        });
        sky.visible = false;
        let s = scene(vec![around.clone(), ground.clone(), sky.clone()]);
        let Some((most, many, here)) = apart(&s, 12.0, &[]) else { return };
        let other = here.data().iter().zip(plain.data()).filter(|(a, b)| a.abs_diff(**b) > 8).count();
        println!("a picture all round, blurred {blurred}: {most} apart, {many} by more than two; {other} other than without it");
        assert!(other > 20_000, "the picture is seen in it: {other}");
        assert!(most <= 2, "{most} apart, {many} by more than two");
    }
}

thread_local! {
    /// Silhouettes cut on this thread, and the bytes its moments drew here.
    pub(crate) static CUT: Cell<usize> = const { Cell::new(0) };
    pub(crate) static DRAWN: Cell<usize> = const { Cell::new(0) };
}

/// `which` of a layer's curves going from one value to another in a second, and
/// the layer blurred as it goes.
fn going(l: &mut Layer, which: usize, from: f64, to: f64) {
    l.motion_blur = true;
    l.p[which].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, from);
        wavy_core::keys::set(k, 30.0, to);
    });
}

/// What a lamp throws a layer's shadow with is cut out once for all the moments
/// and frames it is the same at, wherever the layer and the lamp go; and anew where
/// the layer draws something else, is masked otherwise, or its shadow is softer.
/// The light that falls is the same as with none kept.
#[test]
fn a_silhouette_is_cut_out_once() {
    let film = |with: &dyn Fn(&mut Layer, &mut Layer)| {
        let mut caster = square((150.0, 90.0, -120.0), 60.0, [255, 255, 255, 255]);
        going(&mut caster, slot::POSITION_X, 60.0, 340.0);
        let mut bulb = lamp("Point", |l| l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 9.0);
        going(&mut bulb, slot::POSITION_Y, 20.0, 120.0);
        with(&mut caster, &mut bulb);
        scene(vec![bulb, lamp("Ambient", |_| {}), caster, floor()])
    };
    let alone = || {
        let mut r = Renderer::new();
        r.set_sample_lanes(false);
        r
    };
    let mut kept = alone();
    let mut cut = |s: &Scene| {
        let mut count = 0;
        for frame in [4.0, 5.0, 6.0, 7.0] {
            CUT.with(|n| n.set(0));
            let picture = kept.render(s, frame, WIDE, HIGH);
            count += CUT.with(Cell::get);
            assert!(picture.data() == alone().render(s, frame, WIDE, HIGH).data(), "frame {frame} is another with what is kept");
        }
        count
    };
    // (One seen for the first time may be of something that moves in itself.)
    assert_eq!(cut(&film(&|_, _| {})), 2);
    assert_eq!(cut(&film(&|_, _| {})), 0, "again");
    assert_eq!(cut(&film(&|_, bulb| bulb.p[slot::LIGHT_SHADOW_SOFTNESS].base = 21.0)), 2, "softer");
    assert_eq!(cut(&film(&|caster, _| caster.p[slot::SHAPE_WIDTH].base = 90.0)), 2, "wider");
    assert_eq!(cut(&film(&|caster, _| caster.masks = vec![mask(0.0)].into())), 2, "masked");
    assert_eq!(cut(&film(&|caster, _| caster.masks = vec![mask(8.0)].into())), 2, "masked wider");
    let many = cut(&film(&|caster, _| going(caster, slot::SHAPE_WIDTH, 40.0, 120.0)));
    assert!(many > 8, "another at every moment: {many}");
    // (A mask is where it is at the frame, all the shutter through.)
    let many = cut(&film(&|caster, _| {
        caster.masks = vec![mask(0.0)].into();
        let curve = caster.add_extra(&"Mask/0/expansion".into(), 0.0);
        caster.at_mut(curve).unwrap().keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, 0.0);
            wavy_core::keys::set(k, 30.0, 30.0);
        });
    }));
    assert!(many >= 4, "another at every frame: {many}");
}

/// The bytes the moments of a frame drew here with the card putting it together.
fn drawn_here(s: &Scene, frame: f64) -> usize {
    let mut r = Renderer::new();
    r.set_sample_lanes(false);
    staged::THERE.with(|t| t.set(true));
    DRAWN.with(|n| n.set(0));
    r.render(s, frame, WIDE, HIGH);
    staged::THERE.with(|t| t.set(false));
    DRAWN.with(Cell::get)
}

/// A layer's glow and its shadow, and the layer over them, are told the card as what
/// they are at every moment of the shutter: nothing of them is drawn here first, and
/// they come out as they do here.
#[test]
fn what_glows_is_laid_on_the_card() {
    type Wears = (&'static str, fn(&mut Layer));
    let wears: [Wears; 5] = [
        ("a glow", |l| l.glow = 9.0),
        ("a shadow", |l| l.shadow = 12.0),
        ("a wide glow", |l| l.glow = 60.0),
        ("a glow and a shadow", |l| (l.glow, l.shadow) = (8.0, 14.0)),
        ("a blur and a glow", |l| (l.blur, l.glow) = (3.0, 9.0)),
    ];
    for deep in [false, true] {
        for (name, wear) in wears {
            for opacity in [1.0, 0.6] {
                let mut l = shape("one", "star", (200.0, 120.0), 90.0, [120, 200, 255, 255]);
                if deep {
                    l.three_d = true;
                    l.p[slot::ROTATION_Y].base = 35.0;
                    l.p[slot::POSITION_Z].base = -60.0;
                }
                wear(&mut l);
                l.p[slot::OPACITY].base = opacity;
                going(&mut l, slot::POSITION_X, 100.0, 300.0);
                let s = scene(vec![l]);
                let Some((most, many, here)) = apart(&s, 12.0, &["one"]) else { return };
                let (shown, drawn) = (here.data().iter().filter(|v| **v > 8).count(), drawn_here(&s, 12.0));
                println!("{name}, deep {deep}, opacity {opacity}: {most} apart, {many} by more than two; {shown} shown, {drawn} bytes drawn here");
                assert!(shown > 40_000 && most <= 2 && drawn == 0, "{name}, deep {deep}, opacity {opacity}: {most} apart, {drawn} bytes drawn here");
            }
        }
    }
}

/// An extruded layer's face is the card's to lay at every moment, over its walls or
/// under them, lit or not.
#[test]
fn a_face_is_laid_on_the_card_with_its_walls() {
    for turn in [28.0, 152.0] {
        for lit in [false, true] {
            for kind in ["rect", "text"] {
                let mut l = shape("one", "rect", (200.0, 120.0), 90.0, [120, 200, 255, 255]);
                if kind == "text" {
                    l.kind = "text".into();
                    l.text = "Wa".into();
                }
                l.three_d = true;
                l.accepts_lights = lit;
                l.p[slot::ROTATION_Y].base = turn;
                l.p[slot::EXTRUDE_DEPTH].base = 40.0;
                going(&mut l, slot::POSITION_X, 100.0, 300.0);
                let mut layers = vec![l];
                if lit {
                    layers.insert(0, lamp("Point", |_| {}));
                    layers.insert(1, lamp("Ambient", |_| {}));
                }
                let s = scene(layers);
                let Some((most, many, here)) = apart(&s, 12.0, &["one"]) else { return };
                let (shown, drawn) = (here.data().iter().filter(|v| **v > 8).count(), drawn_here(&s, 12.0));
                println!("{kind} turned {turn}, lit {lit}: {most} apart, {many} by more than two; {shown} shown, {drawn} bytes drawn here");
                // (Its walls only; and letters, and what it is seen to have on its
                // back: at all the moments not as much as the frame once.)
                let room = if kind == "rect" && turn < 90.0 { 100_000 } else { (WIDE * HIGH * 4) as usize };
                assert!(shown > 20_000 && many < 8 && drawn < room, "{kind} turned {turn}, lit {lit}: {many} by more than two, {drawn} bytes drawn here");
            }
        }
    }
}

trait Faded {
    fn opacity_to(&mut self, v: f64);
}
impl Faded for Layer {
    fn opacity_to(&mut self, v: f64) {
        self.p[slot::OPACITY].base = v;
    }
}

// ---- Shadows as fine as they are seen (shade.rs) ---------------------------------------------

/// A layer over the floor, nearer to whoever looks, that throws the shadow its
/// effects give it.
fn thrower() -> Layer {
    let mut l = square((150.0, 90.0, -120.0), 70.0, [255, 255, 255, 255]);
    l.set_casts_its_effects(true);
    l
}

/// What it falls on: a plain wall behind, all of the frame and more.
fn wall() -> Layer {
    let mut l = shape("wall", "rect", (200.0, 120.0), 2400.0, [200, 180, 140, 255]);
    l.p[slot::SHAPE_HEIGHT].base = 2400.0;
    l.three_d = true;
    l.accepts_lights = true;
    l
}

/// By every lamp that throws one, however soft and in whichever colour; on what is
/// lit, on what shows the shadows alone, and on what shows in them.
#[test]
fn a_fine_shadow_is_the_same_on_the_card() {
    let mut worst = 0;
    for kind in ["Point", "Spot", "Sun"] {
        for (softness, diffusion, colour) in [(0.0, 0.0, "#000000"), (3.0, 0.0, "#2040c0"), (0.0, 30.0, "#106030"), (9.0, 12.0, "#000000")] {
            for (only, own) in [(false, false), (true, false), (true, true)] {
                let mut ground = wall();
                ground.p[slot::ROTATION_X].base = -38.0;
                ground.set_shadows_only(only);
                ground.set_shown_in_shadow(own);
                ground.p[slot::SURFACE_SHINE].base = if only { 0.0 } else { 40.0 };
                let mut caster = thrower();
                caster.blur = 2.0;
                caster.opacity_to(0.8);
                caster.set_casts_only(true);
                let bulb = lamp(kind, |l| {
                    l.p[slot::LIGHT_SHADOW_SOFTNESS].base = softness;
                    l.p[slot::LIGHT_SHADOW_DIFFUSION].base = diffusion;
                    l.set_shadow_colour(&Color::from_str(colour));
                });
                let s = scene(vec![bulb, lamp("Ambient", |_| {}), caster, ground]);
                let Some((most, many, here)) = apart(&s, 3.0, &[]) else { return };
                let shows = here.data().iter().filter(|v| **v > 8).count();
                println!("{kind} softness {softness} diffusion {diffusion} {colour} only {only} own {own}: {most} apart, {many} by more than two; {shows} shown");
                assert!(shows > 2000, "a shadow is seen");
                worst = worst.max(many);
            }
        }
    }
    assert!(worst < 40, "{worst} values more than two apart");
}

/// A layer that only throws its shadow is not seen, and its shadow is the one it
/// throws when it is.
#[test]
fn a_shadow_is_seen_without_its_layer() {
    let film = |only: bool| {
        let mut caster = thrower();
        caster.set_casts_only(only);
        let bulb = lamp("Point", |l| l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 2.0);
        scene(vec![bulb, caster, wall()])
    };
    let render = |s: &Scene| Renderer::new().render(s, 3.0, WIDE, HIGH);
    let (seen, unseen) = (render(&film(false)), render(&film(true)));
    let covers = {
        let mut lone = thrower();
        lone.accepts_lights = false;
        render(&scene(vec![lone]))
    };
    let (mut beside, mut there, mut dark) = (0, 0, 0);
    for ((a, b), c) in seen.pixels().iter().zip(unseen.pixels()).zip(covers.pixels()) {
        if c.alpha() == 0 {
            assert_eq!(a, b, "beside it all is as it was");
            beside += 1;
            dark += usize::from(b.red() < 60);
        } else if c.alpha() == 255 {
            there += usize::from(a != b);
        }
    }
    assert!(beside > 60_000 && there > 1500 && dark > 1000, "{beside} {there} {dark}");
    let mut none = film(true);
    Arc::make_mut(&mut none.layers[1]).casts_shadows = false;
    assert!(render(&none).data() != unseen.data(), "it is seen where it throws none");
}

/// The shadow is what the effects make of the layer: blurred where it is, and as it
/// was where they are hidden.
#[test]
fn a_shadow_has_the_shape_its_effects_give_it() {
    let film = |with: &dyn Fn(&mut Layer)| {
        let mut caster = thrower();
        caster.p[slot::ROTATION_Y].base = 0.0;
        caster.p[slot::POSITION_X].base = 200.0;
        caster.p[slot::POSITION_Y].base = 120.0;
        caster.set_casts_only(true);
        with(&mut caster);
        let sun = lamp("Sun", |l| {
            l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 0.0;
            (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base, l.p[slot::POSITION_Z].base) = (200.0, 120.0, -900.0);
            (l.p[slot::LIGHT_AIM_X].base, l.p[slot::LIGHT_AIM_Y].base, l.p[slot::LIGHT_AIM_Z].base) = (200.0, 120.0, 0.0);
        });
        let s = scene(vec![sun, caster, wall()]);
        let picture = Renderer::new().render(&s, 3.0, WIDE, HIGH);
        (0..WIDE).map(|x| picture.pixel(x, 120).unwrap().red()).collect::<Vec<u8>>()
    };
    let steps = |row: &[u8]| row[..200].iter().filter(|v| (12..row[4] - 12).contains(*v)).count();
    let plain = film(&|_| {});
    assert!(plain[4] > 100 && plain[200] < 4, "lit beside it, dark in it: {} {}", plain[4], plain[200]);
    assert!(steps(&plain) <= 2, "no wider than its edge is: {}", steps(&plain));
    let soft = film(&|l| l.blur = 12.0);
    assert!(steps(&soft) > 10, "as soft as the layer is: {}", steps(&soft));
    let hidden = film(&|l| {
        l.blur = 12.0;
        l.hidden_effects.insert("Gaussian Blur", Json::Bool(true));
    });
    assert_eq!(hidden, plain, "hidden, it does nothing");
    // As it was before 0.57 it has no effects.
    let old = film(&|l| {
        l.blur = 12.0;
        l.set_casts_its_effects(false);
    });
    assert!(steps(&old) <= 3, "{}", steps(&old));
}

/// An effect that draws by itself, whatever it is given: a ball half as large as its
/// layer that rolls across it, as much of a pixel as it covers of it.
unsafe extern "C" fn rolls(pixels: *mut std::ffi::c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const wavy_sdk::Context) -> i32 {
    let Some(c) = wavy_sdk::Context::read(context) else { return 1 };
    let ball = Box::from_raw(ball(v, n, context).cast::<[f64; 3]>());
    let rows = wavy_sdk::Pixels::new(pixels, stride);
    let place = wavy_sdk::raster_place(&c, width, height);
    for y in 0..height {
        for (x, p) in rows.floats(y, width as usize * 4).chunks_exact_mut(4).enumerate() {
            let a = of_the_ball(&ball, x as i32 + place.x, y + place.y);
            p.copy_from_slice(&[a * 0.2, a * 0.7, a * 0.4, a]);
        }
    }
    0
}
unsafe extern "C" fn ball(v: *const f32, _: i32, context: *const wavy_sdk::Context) -> *mut std::ffi::c_void {
    let Some(c) = wavy_sdk::Context::read(context) else { return std::ptr::null_mut() };
    let way = f64::from(*v) * c.seconds * c.scale;
    Box::into_raw(Box::new([c.box_x + 0.3 * c.box_width + way, c.box_y + 0.5 * c.box_height, 0.25 * c.box_width])).cast()
}
fn of_the_ball(ball: &[f64; 3], x: i32, y: i32) -> f32 {
    (ball[2] + 0.5 - (f64::from(x) + 0.5 - ball[0]).hypot(f64::from(y) + 0.5 - ball[1])).clamp(0.0, 1.0) as f32
}
unsafe extern "C" fn covered_by_the_ball(amount: *mut f32, width: i32, height: i32, stride: i32, ball: *const std::ffi::c_void, context: *const wavy_sdk::Context) -> i32 {
    let Some(c) = wavy_sdk::Context::read(context) else { return 1 };
    let place = wavy_sdk::raster_place(&c, width, height);
    for y in 0..height {
        let row = std::slice::from_raw_parts_mut(amount.byte_add((y * stride) as usize), width as usize);
        row.iter_mut().enumerate().for_each(|(x, a)| *a = of_the_ball(&*ball.cast(), x as i32 + place.x, y + place.y));
    }
    TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    0
}
unsafe extern "C" fn no_ball(ball: *mut std::ffi::c_void) {
    drop(Box::from_raw(ball.cast::<[f64; 3]>()));
}
static TOLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What throws a shadow is drawn as what it covers alone, where its effect can tell that:
/// the same shadow as its picture throws, still and moving, larger and smaller where it
/// falls. And by its picture where another effect follows, where it is let through in part
/// or masked; and, but for how far that goes, where it turns while the shutter is open.
#[test]
fn a_shadow_is_drawn_from_what_its_effect_covers() {
    static WAY: wavy_sdk::Shared<[wavy_sdk::Parameter; 1]> = wavy_sdk::Shared([wavy_sdk::number(c"way", c"Way", 0.0, 9000.0, 40.0, 1.0, None, None)]);
    let whole = wavy_sdk::WFX_WHOLE_LAYER | wavy_sdk::WFX_PREMULTIPLIED | wavy_sdk::WFX_MOVES_ALONE;
    let draws = wavy_sdk::Effect { process: Some(rolls), ..wavy_sdk::Effect::new(c"Ball", c"Ball", c"Another's", 4, whole, &WAY.0) };
    let tells = draws.covering(ball, covered_by_the_ball, no_ball);
    let packs = |e: &wavy_sdk::Effect| Arc::new(crate::packs::Packs::of(Arc::new(crate::packs::make(e, std::path::Path::new("ball.wfx")).unwrap_or_else(|why| panic!("{why}")))));
    let film = |with: &dyn Fn(&mut Layer)| {
        let mut caster = thrower();
        caster.p[slot::ROTATION_Y].base = 0.0;
        caster.set_casts_only(true);
        caster.motion_blur = true;
        caster.applied_effects.insert("Ball", Json::Bool(true));
        with(&mut caster);
        scene(vec![lamp("Point", |l| l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 1.0), caster, wall()])
    };
    let draw = |e: &wavy_sdk::Effect, s: &Scene| {
        TOLD.store(0, std::sync::atomic::Ordering::Relaxed);
        let mut r = Renderer::new();
        r.set_packs(packs(e));
        (r.render(s, 14.0, WIDE, HIGH), TOLD.load(std::sync::atomic::Ordering::Relaxed))
    };
    type Way = (&'static str, bool, fn(&mut Layer));
    let ways: [Way; 8] = [
        ("still", true, |l| l.motion_blur = false),
        ("rolling", true, |_| {}),
        ("nearer the light and off", true, |l| {
            going(l, slot::POSITION_Z, -500.0, 500.0);
            going(l, slot::POSITION_X, -300.0, 300.0);
        }),
        ("turning", true, |l| going(l, slot::ROTATION, 0.0, 700.0)),
        ("blurred before, which is not seen", true, |l| l.blur = 6.0),
        ("blurred after", false, |l| {
            l.blur = 6.0;
            l.effect_order = ["Ball", "Gaussian Blur"].map(|name| Json::String(name.into())).into();
        }),
        ("half let through", false, |l| {
            let mut half = Object::new();
            half.insert(wavy_core::project::settings::OPACITY, Json::Double(50.0));
            l.surface_effects.insert("Ball", Json::Object(half));
        }),
        ("cut by a mask", false, |l| l.masks = vec![mask(0.0)]),
    ];
    for (name, alone, with) in ways {
        let s = film(&with);
        let ((by_picture, none), (told, times)) = (draw(&draws, &s), draw(&tells, &s));
        assert_eq!((none, times > 0), (0, alone), "{name}: asked {times} times");
        let most = by_picture.data().iter().zip(told.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        println!("{name}: {most} apart at the most, asked {times} times");
        assert!(most <= if alone { 6 } else { 0 }, "{name}: {most}");
    }
    // The check of effects looks at the same, and finds one that tells another shape.
    let said = |e: &wavy_sdk::Effect| crate::cutcheck::told_by_itself(&crate::packs::make(e, std::path::Path::new("ball.wfx")).unwrap_or_else(|why| panic!("{why}"))).map(|found| found.problems.len());
    unsafe extern "C" fn all_of_it(amount: *mut f32, width: i32, height: i32, stride: i32, _: *const std::ffi::c_void, _: *const wavy_sdk::Context) -> i32 {
        (0..height).for_each(|y| std::slice::from_raw_parts_mut(amount.byte_add((y * stride) as usize), width as usize).fill(1.0));
        0
    }
    assert_eq!([said(&draws), said(&tells), said(&draws.covering(ball, all_of_it, no_ball))], [None, Some(0), Some(1)]);
    // One of an SDK that had no such thing yet is read as ever.
    let before = wavy_sdk::Effect { struct_size: std::mem::offset_of!(wavy_sdk::Effect, covers) as u32, ..tells };
    assert_eq!((said(&before), draw(&before, &film(&|_| {})).1), (None, 0));
}

/// The colour a light gives its shadows is what is left of its light in them; and a
/// layer shown in its shadows has its own.
#[test]
fn a_shadow_has_the_colour_its_light_gives_it() {
    let film = |colour: &str, shown: Option<bool>| {
        let mut caster = thrower();
        caster.p[slot::SHAPE_WIDTH].base = 160.0;
        caster.p[slot::SHAPE_HEIGHT].base = 160.0;
        caster.p[slot::ROTATION_Y].base = 0.0;
        caster.p[slot::POSITION_X].base = 200.0;
        caster.p[slot::POSITION_Y].base = 120.0;
        caster.set_casts_only(true);
        let sun = lamp("Sun", |l| {
            l.color = Color::from_str("white");
            l.p[slot::LIGHT_INTENSITY].base = 100.0;
            l.set_shadow_colour(&Color::from_str(colour));
            (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base, l.p[slot::POSITION_Z].base) = (200.0, 120.0, -900.0);
            (l.p[slot::LIGHT_AIM_X].base, l.p[slot::LIGHT_AIM_Y].base, l.p[slot::LIGHT_AIM_Z].base) = (200.0, 120.0, 0.0);
        });
        let mut ground = wall();
        ground.p[slot::SURFACE_SHINE].base = 0.0;
        if let Some(own) = shown {
            ground.set_shadows_only(true);
            ground.set_shown_in_shadow(own);
        }
        let picture = Renderer::new().render(&scene(vec![sun, caster, ground]), 3.0, WIDE, HIGH);
        let at = |x: u32, y: u32| <[u8; 4]>::try_from(&picture.data()[((y * WIDE + x) * 4) as usize..][..4]).unwrap();
        (at(200, 120), at(6, 6))
    };
    let near = |a: [u8; 4], b: [u8; 4]| assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1), "{a:?}, not {b:?}");
    let (within, beside) = film("#000000", None);
    near(within, [0, 0, 0, 255]);
    near(beside, [200, 180, 140, 255]);
    // Half the red, all the green, a fifth of the blue.
    let (within, beside) = film("#80ff33", None);
    near(within, [100, 180, 28, 255]);
    near(beside, [200, 180, 140, 255]);
    near(film("#000000", Some(false)).0, [0, 0, 0, 255]);
    let (within, beside) = film("#80ff33", Some(false));
    near(within, [128, 255, 51, 255]);
    near(beside, [0; 4]);
    let (within, beside) = film("#80ff33", Some(true));
    near(within, [200, 180, 140, 255]);
    near(beside, [0; 4]);
}

/// A shadow that moves over what stands still is blurred as the mean of it at every
/// moment is, however it moves -- in its plane, turning out of it, changing its
/// shape -- and by whichever light; and a layer without Motion Blur throws one that
/// is not.
#[test]
fn a_moving_shadow_is_blurred_on_what_stands_still() {
    type Moves = fn(&mut Layer);
    let ways: [(&str, Moves); 4] = [
        ("across", |l| going(l, slot::POSITION_X, -600.0, 1000.0)),
        ("turning", |l| going(l, slot::ROTATION, 0.0, 700.0)),
        ("out of its plane", |l| {
            going(l, slot::ROTATION_Y, -300.0, 500.0);
            going(l, slot::POSITION_Z, -700.0, 500.0);
        }),
        ("another shape", |l| going(l, slot::SHAPE_WIDTH, 0.0, 300.0)),
    ];
    for kind in ["Point", "Sun"] {
        for (name, moves) in ways {
            let film = |blurred: bool| {
                let mut caster = thrower();
                caster.set_casts_only(true);
                moves(&mut caster);
                caster.motion_blur = blurred;
                // (No brighter anywhere than a picture tells: the mean of what is cut
                // off is another than what is cut off of the mean.)
                let bulb = lamp(kind, |l| {
                    l.p[slot::LIGHT_SHADOW_SOFTNESS].base = 1.0;
                    l.p[slot::LIGHT_INTENSITY].base = 70.0;
                });
                let mut ground = wall();
                ground.p[slot::SURFACE_SHINE].base = 0.0;
                scene(vec![bulb, lamp("Ambient", |l| l.p[slot::LIGHT_INTENSITY].base = 20.0), caster, ground])
            };
            let frame = 14.0;
            let s = film(true);
            let render = |s: &Scene, at: f64| {
                let mut r = Renderer::new();
                r.set_sample_lanes(false);
                CUT.with(|n| n.set(0));
                r.render(s, at, WIDE, HIGH)
            };
            let blurred = render(&s, frame);
            assert_eq!(CUT.with(Cell::get), 1, "one is made for the frame");
            // The mean of so many moments, each drawn by itself.
            const MOMENTS: usize = 64;
            let still = Scene { motion_blur: false, ..s.clone() };
            let mut sums = vec![0u32; blurred.data().len()];
            for k in 0..MOMENTS {
                render(&still, s.shutter_moment(frame, k, MOMENTS)).data().iter().zip(&mut sums).for_each(|(v, sum)| *sum += u32::from(*v));
            }
            let apart = |a: &Pixmap| {
                let each: Vec<u32> = a.data().iter().zip(&sums).map(|(v, sum)| u32::from(*v).abs_diff((sum + MOMENTS as u32 / 2) / MOMENTS as u32)).collect();
                (each.iter().copied().max().unwrap(), each.iter().map(|&d| f64::from(d * d)).sum::<f64>() / each.len() as f64)
            };
            let sharp = render(&film(false), frame);
            let ((most, mean), (without, by)) = (apart(&blurred), apart(&sharp));
            println!("{kind}, {name}: {most} at the most from the mean of {MOMENTS}, {:.2} on the whole; not blurred {without}, {:.2}", mean.sqrt(), by.sqrt());
            assert!(mean * 25.0 < by && f64::from(most) < 0.35 * f64::from(without), "{kind}, {name}");
        }
    }
}

/// Kept for all it falls on, for as long as it is the same; and no other than one
/// made anew.
#[test]
fn a_fine_shadow_is_made_once() {
    let film = |with: &dyn Fn(&mut Layer, &mut Layer)| {
        let mut caster = thrower();
        caster.set_casts_only(true);
        let mut bulb = lamp("Sun", |_| {});
        with(&mut caster, &mut bulb);
        let mut other = wall();
        other.id = "other".into();
        other.p[slot::ROTATION_Y].base = 50.0;
        other.p[slot::OPACITY].base = 0.5;
        scene(vec![bulb, lamp("Ambient", |_| {}), caster, other, wall()])
    };
    let mut kept = Renderer::new();
    let mut cut = |s: &Scene| {
        [4.0, 5.0, 6.0, 7.0].map(|frame| {
            CUT.with(|n| n.set(0));
            let picture = kept.render(s, frame, WIDE, HIGH);
            let count = CUT.with(Cell::get);
            assert!(picture.data() == Renderer::new().render(s, frame, WIDE, HIGH).data(), "frame {frame} is another with what is kept");
            count
        })
    };
    assert_eq!(cut(&film(&|_, _| {})), [1, 0, 0, 0]);
    // (Where a sun throws it changes nothing of it.)
    assert_eq!(cut(&film(&|_, bulb| going(bulb, slot::LIGHT_AIM_X, 0.0, 400.0))), [0, 0, 0, 0]);
    assert_eq!(cut(&film(&|caster, _| caster.blur = 4.0)), [1, 0, 0, 0], "another shape");
    assert_eq!(cut(&film(&|_, bulb| bulb.p[slot::LIGHT_SHADOW_SOFTNESS].base = 21.0)), [1, 0, 0, 0], "softer");
    assert_eq!(cut(&film(&|_, bulb| bulb.p[slot::LIGHT_SHADOW_DIFFUSION].base = 21.0)), [0, 0, 0, 0], "it is read otherwise, no more");
    assert_eq!(cut(&film(&|caster, _| going(caster, slot::SHAPE_WIDTH, 40.0, 120.0))), [1; 4], "another at every frame");
}

/// At a cut from one camera and its lamp to another pair, the first frame is seen by
/// the second camera in the second lamp's light at every moment of the shutter, though
/// that opens before they start; and the last one by the first all through.
#[test]
fn a_frame_is_seen_by_its_own_camera_and_lit_by_its_own_lamp() {
    let camera = |id: &str, x: f64| {
        let mut c = Layer { id: id.into(), kind: "camera".into(), three_d: true, duration: 60.0, ..Layer::new() };
        c.p[slot::POSITION_X].base = x;
        c.p[slot::POSITION_Y].base = 120.0;
        c.p[slot::POSITION_Z].base = -500.0;
        c.p[slot::CAMERA_ZOOM].base = 480.0;
        c.fog_enabled = true;
        c.fog_start = 300.0 + x;
        c.fog_end = 1400.0;
        c
    };
    let sun = |id: &str, colour: &str| {
        let mut l = lamp("Sun", |l| l.color = Color::from_str(colour));
        (l.id, l.duration) = (id.into(), 60.0);
        l
    };
    const CUT: f64 = 20.0;
    // (It turns, so that it is drawn at the moments of the shutter.)
    let mut wheel = square((200.0, 120.0, 0.0), 90.0, [230, 200, 90, 255]);
    wheel.motion_blur = true;
    wheel.duration = 60.0;
    going(&mut wheel, slot::ROTATION, 0.0, 600.0);
    let cut = |both: bool, second: bool| {
        let pair = |ids: [&str; 2], x: f64, colour: &str, (start, end): (f64, f64)| {
            [camera(ids[0], x), sun(ids[1], colour)].map(|l| Layer { start, duration: end - start, ..l })
        };
        let spans = if both { [(0.0, CUT), (CUT, 60.0)] } else { [(0.0, 60.0); 2] };
        let first = pair(["one", "lamp one"], 150.0, "#ff8040", spans[0]);
        let other = pair(["two", "lamp two"], 260.0, "#60a0ff", spans[1]);
        let mut layers = Vec::new();
        if both || !second {
            layers.extend(first);
        }
        if both || second {
            layers.extend(other);
        }
        layers.push(wheel.clone());
        scene(layers)
    };
    let drawn = |s: &Scene, frame: f64| {
        let mut r = Renderer::new();
        r.set_sample_lanes(false);
        r.render(s, frame, WIDE, HIGH)
    };
    for (frame, second) in [(CUT - 1.0, false), (CUT, true), (CUT + 1.0, true)] {
        let (whole, alone) = (drawn(&cut(true, second), frame), drawn(&cut(false, second), frame));
        assert!(alone.data().iter().any(|&v| v > 0), "nothing at {frame}");
        assert!(whole.data() == alone.data(), "another camera or lamp in frame {frame}");
    }
}
