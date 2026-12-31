//! What a layer's effects do while the shutter is open (shutter.rs) -- once,
//! as they are at the frame, unless what they move shows -- and what the
//! camera's Depth of Field does to a layer they are done with (out_of_focus).

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};

use crate::follow_tests::{keyed, packs, set, shape, sliders, wear};
use crate::packs::Packs;
use crate::{depth_of_field_blur, lay, Renderer};

const WIDE: u32 = 800;
const HIGH: u32 = 450;
const FRAME: f64 = 10.0;

fn scene(layers: Vec<Layer>) -> Scene {
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
}

/// A square going `far` pixels a frame, its switch on.
fn moving(far: f64) -> Layer {
    let mut l = shape("moving", "rect", (0.0, 225.0), 160.0, [230, 120, 40, 255]);
    l.motion_blur = true;
    l.p[slot::POSITION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 300.0 - far * 10.0);
        wavy_core::keys::set(k, 30.0, 300.0 + far * 20.0);
    });
    l
}

fn renderer(packs: &Arc<Packs>) -> Renderer {
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    // Its pictures all its own, to be counted.
    r.lanes_from = f64::INFINITY;
    r
}

fn apart(a: &Pixmap, b: &Pixmap) -> u8 {
    a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
}

/// Whole frames at the shutter's moments, unblurred, and their mean.
fn averaged(packs: &Arc<Packs>, s: &Scene, frame: f64, samples: usize) -> Pixmap {
    let mut sharp = renderer(packs);
    sharp.set_motion_blur(false);
    let all = [0, 0, WIDE, HIGH];
    let mut sums = vec![0u16; (WIDE * HIGH * 4) as usize];
    for k in 0..samples {
        lay::add_box(&mut sums, &sharp.render(s, s.shutter_moment(frame, k, samples), WIDE, HIGH), all);
    }
    let mut mean = Pixmap::new(WIDE, HIGH).unwrap();
    lay::average_and_clear_box(&mut sums, samples as u64, &mut mean, all);
    mean
}

/// Turned by its Orientation a layer in depth is drawn as by its rotation about the same axis,
/// standing or on the move, and through one renderer frame after frame; a flat one is not turned.
#[test]
fn an_orientation_is_drawn_as_the_rotation_about_that_axis() {
    let blank = Arc::new(Packs::default());
    for (oriented, rotated) in [(slot::ORIENTATION_X, slot::ROTATION_X), (slot::ORIENTATION_Y, slot::ROTATION_Y), (slot::ORIENTATION_Z, slot::ROTATION)] {
        let turning = |p: usize, three_d: bool| {
            let mut l = shape("turned", "rect", (400.0, 225.0), 220.0, [230, 120, 40, 255]);
            l.three_d = three_d;
            l.p[p].base = 35.0;
            if three_d {
                l.p[p].keys.edit(|list| {
                    wavy_core::keys::set(list, 0.0, 10.0);
                    wavy_core::keys::set(list, 40.0, 90.0);
                });
            }
            scene(vec![l])
        };
        let ([a, b], mut one, mut other) = ([oriented, rotated].map(|p| turning(p, true)), renderer(&blank), renderer(&blank));
        let mut before: Option<Pixmap> = None;
        for frame in [0.0, 7.0, 20.0, 33.0] {
            let (ours, theirs) = (one.render(&a, frame, WIDE, HIGH), other.render(&b, frame, WIDE, HIGH));
            assert!(apart(&ours, &theirs) <= 1, "{oriented} at {frame}: {} steps apart", apart(&ours, &theirs));
            assert!(before.as_ref().is_none_or(|before| before.data() != ours.data()), "{oriented} at {frame}: it stands still");
            before = Some(ours);
        }
        if oriented != slot::ORIENTATION_Z {
            let mut plain = turning(oriented, false);
            let flat = renderer(&blank).render(&plain, 0.0, WIDE, HIGH);
            Arc::make_mut(&mut plain.layers[0]).p[oriented].base = 0.0;
            assert!(flat.data() == renderer(&blank).render(&plain, 0.0, WIDE, HIGH).data(), "a flat layer is not turned");
        }
    }
}

#[test]
fn a_moving_layers_effects_are_run_once_and_as_they_are_at_the_frame() {
    let Some(packs) = packs() else { return };
    let mut l = moving(40.0);
    for effect in ["Tint", "Zoom Blur"] {
        wear(&mut l, effect);
    }
    let mut held = l.clone();
    // At frame 10, a third of the way.
    keyed(&mut l, "Tint/amount", 0.0, 90.0);
    keyed(&mut l, "Zoom Blur/amount", 6.0, 12.0);
    set(&mut held, "Tint", "amount", 30.0);
    set(&mut held, "Zoom Blur", "amount", 8.0);
    let (keyed, held) = (scene(vec![l]), scene(vec![held]));
    let mut r = renderer(&packs);
    let drawn = r.render(&keyed, FRAME, WIDE, HIGH);
    assert_eq!(r.picture_counts().1, 1, "made once for all the moments");
    assert_eq!(drawn.data(), renderer(&packs).render(&held, FRAME, WIDE, HIGH).data());
    // Smeared all the same.
    let mut sharp = renderer(&packs);
    sharp.set_motion_blur(false);
    let smear = apart(&drawn, &sharp.render(&keyed, FRAME, WIDE, HIGH));
    assert!(smear > 60, "{smear}");
}

#[test]
fn an_effect_that_moves_the_layer_smears_it() {
    let Some(packs) = packs() else { return };
    // The picture carried round within the square, against the way it goes.
    let mut l = moving(12.0);
    l.p[slot::SHAPE_WIDTH].base = 400.0;
    wear(&mut l, "Gradient");
    wear(&mut l, "offset");
    keyed(&mut l, "offset/shiftX", 0.0, 1500.0);
    let s = scene(vec![l]);
    let mut r = renderer(&packs);
    let drawn = r.render(&s, FRAME, WIDE, HIGH);
    assert!(r.look_moves(&s, 0, FRAME));
    assert!(r.picture_counts().1 >= 8, "sampled: {:?}", r.picture_counts());
    let off = apart(&drawn, &averaged(&packs, &s, FRAME, 8));
    assert!(off <= 2, "{off} steps from the mean of whole frames");
    // A tenth of a pixel over the shutter: nothing anyone sees.
    let mut slow = s.clone();
    let l = Arc::make_mut(&mut slow.layers[0]);
    let at = l.extra_curve_ids.iter().position(|id| *id == *"offset/shiftX").unwrap();
    l.extra_curves[at].keys.edit(|k| wavy_core::keys::set(k, 30.0, 6.0));
    assert!(!r.look_moves(&slow, 0, FRAME));
}

#[test]
fn grain_keeps_its_grain_on_a_moving_layer() {
    let Some(packs) = packs() else { return };
    let mut l = moving(40.0);
    wear(&mut l, "Film Grain");
    for (setting, value) in [("amount", 60.0), ("animated", 1.0), ("rate", 30.0), ("size", 6.0)] {
        set(&mut l, "Film Grain", setting, value);
    }
    let s = scene(vec![l]);
    let mut r = renderer(&packs);
    // One frame's pattern gives way to the next: no movement.
    for frame in [9.0, 10.0, 11.0] {
        assert!(!r.look_moves(&s, 0, frame), "frame {frame}");
    }
    let made = r.picture_counts().1;
    let one = r.render(&s, 10.0, WIDE, HIGH);
    assert_eq!(r.picture_counts().1 - made, 1);
    // Another pattern the frame after.
    let mut still = s.clone();
    Arc::make_mut(&mut still.layers[0]).p[slot::POSITION_X].keys.edit(|k| k.clear());
    still.motion_blur = false;
    assert_ne!(one.data(), r.render(&s, 11.0, WIDE, HIGH).data());
    assert_ne!(r.render(&still, 10.0, WIDE, HIGH).data(), r.render(&still, 11.0, WIDE, HIGH).data());
}

/// Layers whose effects go slowly, swing, jump, and move by themselves: one frame in
/// eight says of those between whether their look moves (`look_rests_between`).
fn looks_over_time() -> Vec<(&'static str, Layer)> {
    let wide = |effects: &[&str]| {
        let mut l = moving(12.0);
        l.p[slot::SHAPE_WIDTH].base = 400.0;
        effects.iter().for_each(|e| wear(&mut l, e));
        l
    };
    let shifted = |keys: &[(f64, f64)]| {
        let mut l = wide(&["Gradient", "offset"]);
        keyed(&mut l, "offset/shiftX", 0.0, 0.0);
        let at = l.extra_curve_ids.iter().position(|id| *id == *"offset/shiftX").unwrap();
        l.extra_curves[at].keys.edit(|k| {
            k.clear();
            keys.iter().for_each(|&(frame, value)| wavy_core::keys::set(k, frame, value));
        });
        l
    };
    let swing: Vec<(f64, f64)> = (0..12).map(|k| (f64::from(k) * 4.0, if k % 2 == 0 { 0.0 } else { 120.0 })).collect();
    let stirred = |amount: f64| {
        let mut l = wide(&["Gradient", "Turbulent Displace"]);
        set(&mut l, "Turbulent Displace", "amount", amount);
        set(&mut l, "Turbulent Displace", "speed", 0.2);
        l
    };
    let mut lit = wide(&["Gradient", "Tint"]);
    keyed(&mut lit, "Tint/amount", 0.0, 60.0);
    vec![
        ("goes slowly", shifted(&[(0.0, 0.0), (48.0, 1.0)])),
        ("goes fast", shifted(&[(0.0, 0.0), (48.0, 4000.0)])),
        ("swings in time with the frames tested", shifted(&swing)),
        ("stands, jumps and stands", shifted(&[(0.0, 5.0), (19.0, 5.0), (20.0, 700.0), (48.0, 700.0)])),
        ("changes its colour", lit),
        ("moves by itself", stirred(30.0)),
        ("hardly moves by itself", stirred(2.0)),
    ]
}

#[test]
fn a_frame_in_eight_says_of_the_rest_whether_a_look_moves() {
    let Some(packs) = packs() else { return };
    use crate::shutter::LOOKED;
    for (what, l) in looks_over_time() {
        let s = scene(vec![l]);
        // Each by itself, as one is that somebody works on.
        let mut own = renderer(&packs);
        own.set_interactive(true);
        let each: Vec<bool> = (0..40).map(|frame| own.look_moves(&s, 0, f64::from(frame))).collect();
        let before = LOOKED.with(std::cell::Cell::get);
        for backwards in [false, true] {
            let mut r = renderer(&packs);
            let mut all: Vec<i32> = (0..40).collect();
            if backwards {
                all.reverse();
            }
            for frame in all {
                assert_eq!(r.look_moves(&s, 0, f64::from(frame)), each[frame as usize], "{what}, frame {frame}, backwards {backwards}");
            }
        }
        let looked = (LOOKED.with(std::cell::Cell::get) - before) / 2;
        match what {
            // (Every eighth, and the first eight: as the shutter opens for frame 0
            // the layer is not there.)
            "goes slowly" | "changes its colour" => assert!(looked <= 13, "{what}: {looked} of 40 tested, {each:?}"),
            "goes fast" => assert!(each[2..38].iter().all(|moves| *moves), "{what}: {each:?}"),
            "swings in time with the frames tested" => assert!(each.contains(&true) && looked >= 35, "{what}: {looked}, {each:?}"),
            "stands, jumps and stands" => assert!(each.contains(&true) && looked <= 25, "{what}: {looked}, {each:?}"),
            "hardly moves by itself" => assert!(looked <= 25, "{what}: {looked}"),
            _ => {}
        }
    }
}

/// Drawn ahead, in any order, by several who keep their pictures together, with tests
/// made for frames to come: every frame is what it is alone.
#[test]
fn frames_drawn_ahead_are_what_each_is_alone() {
    let Some(packs) = packs() else { return };
    use crate::shutter::LOOKED;
    let (wide, high) = (400, 225);
    for (what, l) in looks_over_time() {
        let s = scene(vec![l]);
        let pictures = crate::Pictures::new();
        let mut lanes: Vec<Renderer> = (0..3).map(|_| renderer(&packs)).collect();
        lanes.iter_mut().for_each(|r| r.share_pictures(&pictures));
        let before = LOOKED.with(std::cell::Cell::get);
        let mut late = 0;
        for frame in [4, 0, 1, 3, 2, 8, 9, 7, 11, 12, 16, 15, 19, 20, 24, 23, 27, 26, 33, 36] {
            let r = &mut lanes[frame as usize % 3];
            let looked = LOOKED.with(std::cell::Cell::get);
            let drawn = r.render_ahead(&s, f64::from(frame), wide, high).pixels().expect("a picture");
            late += usize::from(frame > 26 && LOOKED.with(std::cell::Cell::get) != looked);
            r.look_on(&s);
            assert_eq!(drawn.data(), renderer(&packs).render(&s, f64::from(frame), wide, high).data(), "{what}, frame {frame}");
        }
        assert!(LOOKED.with(std::cell::Cell::get) > before);
        if what == "goes slowly" {
            assert_eq!(late, 0, "the tests were made before their frames came");
        }
    }
}

/// An effect shown another layer where that lies in the Main: one standing
/// still as its own layer goes by cuts it there all the while the shutter is
/// open; one going along with it is read once.
#[test]
fn an_effect_shown_another_layer_has_it_where_it_is() {
    let Some(packs) = packs() else { return };
    for along in [false, true] {
        let mut l = moving(32.0);
        l.p[slot::SHAPE_WIDTH].base = 300.0;
        wear(&mut l, "matteFromLayer");
        set(&mut l, "matteFromLayer", "source", 1.0);
        let mut round = shape("round", "circle", (300.0, 225.0), 120.0, [255; 4]);
        round.visible = false;
        if along {
            round.p[slot::POSITION_X] = l.p[slot::POSITION_X].clone();
        }
        let s = scene(vec![l, round]);
        let mut r = renderer(&packs);
        let drawn = r.render(&s, FRAME, WIDE, HIGH);
        assert_eq!(r.look_moves(&s, 0, FRAME), !along);
        let off = apart(&drawn, &averaged(&packs, &s, FRAME, 8));
        assert!(off <= 2, "along {along}: {off} steps from the mean of whole frames");
        // The circle's edge, 60 pixels to the left of its middle: hard where
        // it stands, smeared where it goes.
        let edge = drawn.pixel(236, 225).unwrap().alpha();
        assert!(if along { edge > 40 } else { edge == 0 }, "along {along}: {edge}");
    }
}

/// A layer that stands still and draws something that goes: an outline
/// growing, a line drawn on, letters round a ring, particles.
fn going_by_itself() -> Vec<(&'static str, Layer)> {
    let keys = |l: &mut Layer, at: usize, from: f64, to: f64| {
        l.p[at].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, from);
            wavy_core::keys::set(k, 30.0, to);
        });
    };
    let still = |id: &str, kind: &str, side: f64| {
        let mut l = shape(id, kind, (400.0, 225.0), side, [240, 230, 200, 255]);
        l.motion_blur = true;
        l
    };
    let mut growing = still("growing", "rect", 120.0);
    keys(&mut growing, slot::SHAPE_WIDTH, 60.0, 1500.0);
    let mut drawn_on = still("drawn on", "circle", 300.0);
    drawn_on.color = wavy_core::project::Color::rgba8(0, 0, 0, 0);
    drawn_on.stroke_width = 14.0;
    drawn_on.stroke_color = wavy_core::project::Color::rgba8(255, 240, 200, 255);
    keys(&mut drawn_on, slot::SHAPE_TRIM_END, 0.0, 100.0);
    let mut dashes = drawn_on.clone();
    dashes.id = "dashes".into();
    dashes.p[slot::SHAPE_TRIM_END].keys.edit(|k| k.clear());
    dashes.p[slot::SHAPE_DASH].base = 60.0;
    dashes.p[slot::SHAPE_DASH_GAP].base = 60.0;
    keys(&mut dashes, slot::SHAPE_DASH_OFFSET, 0.0, 1200.0);
    let mut round = still("round", "rect", 100.0);
    round.kind = "text".into();
    round.text = "ARUS ARUS ARUS".into();
    round.font_size = 50.0;
    wear(&mut round, "Text Along Path");
    set(&mut round, "Text Along Path", "radius", 140.0);
    keyed(&mut round, "Text Along Path/shift", 0.0, 100.0);
    let mut sparks = still("sparks", "rect", 20.0);
    sparks.particles_on = true;
    sparks.p[slot::PARTICLE_RATE].base = 40.0;
    sparks.p[slot::PARTICLE_SPEED].base = 900.0;
    sparks.p[slot::PARTICLE_SIZE].base = 16.0;
    vec![("growing", growing), ("drawn on", drawn_on), ("dashes", dashes), ("round a ring", round), ("particles", sparks)]
}

#[test]
fn what_a_still_layer_draws_smears_as_it_goes() {
    let Some(packs) = packs() else { return };
    for (what, l) in going_by_itself() {
        let s = scene(vec![l]);
        let mut r = renderer(&packs);
        // (Letters are laid out in a picture of their own: averaged there.)
        let (samples, within) = r.shutter_moments(&s.layers[0], &s, &Frames::new(&s), 0, FRAME, FRAME, WIDE, HIGH);
        assert!((3..=16).contains(&samples), "{what}: {samples} moments");
        assert_eq!(within, s.layers[0].kind == "text", "{what}");
        let drawn = r.render(&s, FRAME, WIDE, HIGH);
        // (An outline drawn a strip at a time has a sample of its edge fall on
        // the other side here and there: a sixteenth, as in bands.rs.)
        let mean = averaged(&packs, &s, FRAME, samples);
        let far = drawn.data().iter().zip(mean.data()).filter(|(a, b)| a.abs_diff(**b) > 2).count();
        println!("{what}: {far} values, {} steps", apart(&drawn, &mean));
        assert!(apart(&drawn, &mean) <= 16 && far <= 400, "{what}: {far} values, {} steps from the mean of whole frames", apart(&drawn, &mean));
        let mut sharp = renderer(&packs);
        sharp.set_motion_blur(false);
        let smear = apart(&drawn, &sharp.render(&s, FRAME, WIDE, HIGH));
        assert!(smear > 60, "{what}: {smear}");
        // Its switch off, or nothing of it going: once.
        let mut off = s.clone();
        Arc::make_mut(&mut off.layers[0]).motion_blur = false;
        assert_eq!(r.moments_of(&off, &Frames::new(&off), 0, FRAME, WIDE, HIGH), 0, "{what}");
        assert_eq!(r.render(&off, FRAME, WIDE, HIGH).data(), sharp.render(&s, FRAME, WIDE, HIGH).data(), "{what}");
    }
    let mut still = shape("still", "star", (400.0, 225.0), 200.0, [255; 4]);
    still.motion_blur = true;
    let s = scene(vec![still]);
    assert_eq!(renderer(&packs).moments_of(&s, &Frames::new(&s), 0, FRAME, WIDE, HIGH), 0);
}

/// With effects on it, what such a layer draws is averaged ahead of them, and
/// they are run once.
#[test]
fn the_effects_of_a_still_layer_are_run_once_over_what_goes_in_it() {
    let Some(packs) = packs() else { return };
    let runs = |id: &str| crate::timing::cost(id, "Twirl").map_or(0, |c| c.runs);
    for (what, mut l) in going_by_itself() {
        l.id = format!("{what} through effects").as_str().into();
        // Nothing here but moves and mixes pixels: over the mean it is the mean
        // of it over each.
        wear(&mut l, "Twirl");
        set(&mut l, "Twirl", "angle", 40.0);
        l.blur = 3.0;
        l.effect_order = ["Twirl", "Gaussian Blur"].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
        let id = l.id.to_str().to_string();
        let s = scene(vec![l]);
        let mut r = renderer(&packs);
        let (samples, within) = r.shutter_moments(&s.layers[0], &s, &Frames::new(&s), 0, FRAME, FRAME, WIDE, HIGH);
        assert!(within && samples >= 3, "{what}: {samples}");
        assert_eq!(r.moments_of(&s, &Frames::new(&s), 0, FRAME, WIDE, HIGH), 0, "{what}: drawn once in the frame");
        let before = runs(&id);
        let drawn = r.render(&s, FRAME, WIDE, HIGH);
        assert_eq!(runs(&id) - before, 1, "{what}");
        let off = apart(&drawn, &averaged(&packs, &s, FRAME, samples));
        // (Particles' box, whose middle Twirl turns about, goes with them: here
        // it is the frame's all along.)
        assert!(off <= if what == "particles" { 12 } else { 6 }, "{what}: {off} steps from the mean of whole frames");
        let mut sharp = renderer(&packs);
        sharp.set_motion_blur(false);
        let smear = apart(&drawn, &sharp.render(&s, FRAME, WIDE, HIGH));
        assert!(smear > 30, "{what}: {smear}");
        // Another picture the frame after, and the kept one when it comes back.
        assert_ne!(drawn.data(), r.render(&s, FRAME + 1.0, WIDE, HIGH).data(), "{what}");
        let made = r.picture_counts().1;
        assert_eq!(drawn.data(), r.render(&s, FRAME, WIDE, HIGH).data(), "{what}");
        if what != "particles" {
            assert_eq!(r.picture_counts().1, made, "{what}: kept");
        }
        // Its transform carrying it as well, every moment is one of its own.
        let mut going = s.clone();
        Arc::make_mut(&mut going.layers[0]).p[slot::POSITION_X].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, 100.0);
            wavy_core::keys::set(k, 30.0, 700.0);
        });
        let (samples, within) = r.shutter_moments(&going.layers[0], &going, &Frames::new(&going), 0, FRAME, FRAME, WIDE, HIGH);
        assert!(!within && samples >= 3, "{what}: {samples}");
    }
}

/// The same by lanes, in a group and through a matte.
#[test]
fn looks_are_told_the_lanes_and_stay_out_of_groups() {
    let Some(packs) = packs() else { return };
    let mut l = moving(12.0);
    wear(&mut l, "Gradient");
    wear(&mut l, "offset");
    keyed(&mut l, "offset/shiftX", 0.0, 1500.0);
    let mut matte = shape("matte", "circle", (0.0, 225.0), 150.0, [255; 4]);
    matte.motion_blur = true;
    matte.p[slot::POSITION_X] = l.p[slot::POSITION_X].clone();
    let mut group = Layer::new();
    group.id = "group".into();
    group.kind = "group".into();
    group.duration = 90.0;
    group.p[slot::POSITION_X].base = 400.0;
    group.p[slot::POSITION_Y].base = 225.0;
    let mut inside = l.clone();
    inside.group_id = "group".into();
    let mut cut = l.clone();
    cut.track_matte_id = "matte".into();
    for (what, s) in [("alone", scene(vec![l])), ("in a group", scene(vec![group, inside])), ("through a matte", scene(vec![matte, cut]))] {
        let mut turns = Vec::new();
        for from in [0.0, f64::INFINITY] {
            let mut r = renderer(&packs);
            r.lanes_from = from;
            turns.push(r.render(&s, FRAME, WIDE, HIGH));
        }
        assert_eq!(turns[0].data(), turns[1].data(), "{what}");
        let off = apart(&turns[0], &averaged(&packs, &s, FRAME, 8));
        assert!(off <= 2, "{what}: {off} steps from the mean of whole frames");
    }
}

/// A picture each moment of the shutter only puts elsewhere is laid at all of
/// them at once: byte for byte as drawn whole at each and summed.
#[test]
fn a_picture_put_elsewhere_by_each_moment_is_laid_as_summed_whole() {
    let Some(packs) = packs() else { return };
    let keys = |l: &mut Layer, at: usize, from: f64, to: f64| {
        l.p[at].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, from);
            wavy_core::keys::set(k, 30.0, to);
        });
    };
    let mut slides = moving(40.0);
    slides.p[slot::SHAPE_WIDTH].base = 420.0;
    slides.p[slot::SHAPE_HEIGHT].base = 300.0;
    wear(&mut slides, "Gradient");
    wear(&mut slides, "Twirl");
    let mut turns = slides.clone();
    keys(&mut turns, slot::ROTATION, 0.0, 500.0);
    let mut grows = slides.clone();
    keys(&mut grows, slot::SCALE_X, 0.6, 2.4);
    // Going out of the frame, most of it clear.
    let mut leaves = slides.clone();
    leaves.p[slot::SHAPE_WIDTH].base = 60.0;
    wear(&mut leaves, "Star Glow");
    keys(&mut leaves, slot::POSITION_X, 200.0, 1450.0);
    let mut faded = turns.clone();
    faded.p[slot::OPACITY].base = 0.37;
    let mut letters = turns.clone();
    letters.kind = "text".into();
    letters.text = "ARUS".into();
    letters.font_size = 120.0;
    let mut group = Layer::new();
    group.id = "group".into();
    group.kind = "group".into();
    group.duration = 90.0;
    group.motion_blur = true;
    group.p[slot::POSITION_X].base = 400.0;
    group.p[slot::POSITION_Y].base = 225.0;
    group.p[slot::OPACITY].base = 0.8;
    keys(&mut group, slot::POSITION_X, 200.0, 1100.0);
    keys(&mut group, slot::ROTATION, 0.0, 90.0);
    let mut inside = slides.clone();
    inside.group_id = "group".into();
    inside.motion_blur = false;
    inside.p[slot::POSITION_X].keys.edit(|k| k.clear());
    // (Fitted to what it holds.)
    group.group_fitted = true;
    group.group_box = [0.0, 0.0, 800.0, 450.0];
    // Seen by a camera going by, bare, in its fog, and passing beside it.
    let past = |fog: bool, near: bool| {
        let mut s = through_a_lens(&["Twirl"]);
        s.motion_blur = true;
        let camera = Arc::make_mut(&mut s.layers[0]);
        camera.dof_enabled = false;
        camera.fog_enabled = fog;
        (camera.fog_start, camera.fog_end, camera.fog_amount) = (600.0, 2600.0, 70.0);
        keys(camera, slot::POSITION_X, 0.0, 900.0);
        keys(camera, slot::ROTATION_Y, 20.0, -30.0);
        let l = Arc::make_mut(&mut s.layers[1]);
        // (A name of its own: another test counts what "seen" has run.)
        l.id = "past".into();
        l.motion_blur = true;
        l.p[slot::OPACITY].base = 0.7;
        l.p[slot::SHAPE_WIDTH].base = 900.0;
        if near {
            l.p[slot::ROTATION_Y].base = 80.0;
            l.p[slot::POSITION_Z].base = -1100.0;
        }
        s
    };
    let ground = || shape("ground", "rect", (300.0, 200.0), 500.0, [40, 70, 160, 200]);
    let mut scenes = vec![("a group", scene(vec![group, inside, ground()]))];
    // With its light and its shadow beside it: two pictures and three at each moment.
    let mut glows = turns.clone();
    (glows.glow, glows.p[slot::OPACITY].base) = (30.0, 0.8);
    let mut throws = glows.clone();
    (throws.shadow, throws.three_d) = (24.0, true);
    for (what, l) in [("sliding", slides), ("turning", turns), ("growing", grows), ("leaving", leaves), ("faded", faded), ("letters", letters), ("glowing", glows), ("with a shadow", throws)] {
        scenes.push((what, scene(vec![l, ground()])));
    }
    scenes.extend([("past a camera", past(false, false)), ("in its fog", past(true, false)), ("beside it", past(false, true))]);
    for (what, s) in scenes {
        let laid = || crate::places::LAID.with(std::cell::Cell::get);
        for frame in [FRAME, 14.0] {
            let before = laid();
            let at_once = renderer(&packs).render(&s, frame, WIDE, HIGH);
            assert!(laid() > before, "{what}: laid at once");
            let mut whole = renderer(&packs);
            whole.places = false;
            let before = laid();
            let whole = whole.render(&s, frame, WIDE, HIGH);
            assert_eq!(laid(), before);
            assert!(at_once.data() == whole.data(), "{what} at {frame}: {} steps", apart(&at_once, &whole));
        }
    }
}

/// A still layer whose drawing moves and whose only effect is a shadow is
/// blurred where it is drawn sharp: not at the whole pixel nearest to that.
#[test]
fn a_shadow_alone_leaves_what_moves_where_it_is() {
    let Some(packs) = packs() else { return };
    // Too large for a picture of it to be kept: its corner in the frame, its
    // upper edge going up by six pixels a frame.
    let mut l = shape("grows", "rect", (1360.37, 1160.41), 2400.0, [250, 240, 220, 255]);
    l.p[slot::SHAPE_HEIGHT].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 1800.0);
        wavy_core::keys::set(k, 30.0, 2160.0);
    });
    l.shadow = 14.0;
    l.motion_blur = true;
    let s = scene(vec![l, shape("ground", "rect", (300.0, 200.0), 500.0, [40, 70, 160, 255])]);
    let samples = 8;
    let drawn = renderer(&packs).render(&s, FRAME, WIDE, HIGH);
    let mean = averaged(&packs, &s, FRAME, samples);
    let far = drawn.data().iter().zip(mean.data()).filter(|(a, b)| a.abs_diff(**b) > 6).count();
    assert!(far <= 40, "{far} values are more than 6 steps from the mean of whole frames");
}

/// Layers that go together, some of them only pictures and shapes, some drawn as
/// they always were, between them and over them: as summed whole.
#[test]
fn layers_that_move_together_are_laid_as_summed_whole() {
    let Some(packs) = packs() else { return };
    let along = |mut l: Layer, id: &str, y: f64| {
        l.id = id.into();
        l.p[slot::POSITION_Y].base = y;
        l
    };
    let mut worn = moving(40.0);
    worn.p[slot::SHAPE_WIDTH].base = 420.0;
    wear(&mut worn, "Gradient");
    wear(&mut worn, "Twirl");
    let mut faded = worn.clone();
    faded.p[slot::OPACITY].base = 0.6;
    faded.p[slot::ROTATION].base = 20.0;
    // Drawn as they were: a hairline, one through a mask, one with a glow.
    let mut hair = moving(40.0);
    hair.color = wavy_core::project::Color::rgba8(0, 0, 0, 0);
    hair.stroke_width = 0.8;
    hair.stroke_color = wavy_core::project::Color::rgba8(255, 255, 255, 255);
    let mut glows = moving(40.0);
    glows.glow = 12.0;
    glows.p[slot::SHAPE_WIDTH].base = 60.0;
    let mut star = moving(40.0);
    star.shape_kind = "star".into();
    star.stroke_width = 7.0;
    star.stroke_mode = 1;
    star.stroke_color = wavy_core::project::Color::rgba8(20, 60, 200, 180);
    star.p[slot::OUTER_RADIUS].base = 150.0;
    star.p[slot::INNER_RADIUS].base = 60.0;
    let mut copies = star.clone();
    copies.repeater_enabled = true;
    copies.repeater_copies = 5;
    copies.repeater_position_x = 60.0;
    copies.p[slot::OPACITY].base = 0.5;
    let turned = |mut l: Layer| {
        l.three_d = true;
        l.p[slot::ROTATION_Y].base = 35.0;
        l
    };
    let ground = || shape("ground", "rect", (300.0, 200.0), 500.0, [40, 70, 160, 200]);
    let pictures = vec![along(worn.clone(), "a", 120.0), along(faded.clone(), "b", 200.0), along(turned(worn.clone()), "c", 260.0), along(turned(faded.clone()), "d", 300.0), ground()];
    let mixed = vec![
        along(hair.clone(), "a", 200.0),
        along(worn.clone(), "b", 120.0),
        along(star.clone(), "c", 200.0),
        along(glows, "d", 260.0),
        along(turned(star.clone()), "e", 240.0),
        along(faded.clone(), "f", 200.0),
        along(turned(faded), "g", 180.0),
        ground(),
    ];
    // How far a value may be: a shape's edge cut at other rows, and what was cut
    // out of the frame laid in one, come out a hair different. How many are more
    // than one step apart goes with where the rows are cut, which goes with the
    // machine's processors: 53 values of the shape on twelve or more, 125 on
    // four, and none of them more than 3 apart.
    for (what, layers, most, few) in [
        ("pictures", pictures, 0, 0),
        ("everything", mixed, 6, 400),
        ("a shape", vec![along(star, "a", 200.0), ground()], 6, 200),
        ("copies", vec![along(copies, "a", 200.0), ground()], 6, 200),
        ("only a hairline", vec![along(hair, "a", 200.0), ground()], 0, 0),
    ] {
        let s = scene(layers);
        let mut turns = Vec::new();
        for (lanes, places) in [(f64::INFINITY, false), (f64::INFINITY, true), (0.0, true)] {
            let mut r = renderer(&packs);
            (r.lanes_from, r.places) = (lanes, places);
            turns.push(r.render(&s, FRAME, WIDE, HIGH));
        }
        assert!(turns[1].data() == turns[2].data(), "{what}: by lanes");
        let apart = |a: &Pixmap, b: &Pixmap, by: u8| a.data().iter().zip(b.data()).filter(|(a, b)| a.abs_diff(**b) > by).count();
        let (far, near) = (apart(&turns[0], &turns[1], most), apart(&turns[0], &turns[1], 1));
        assert!(far == 0 && near <= few, "{what}: {far} values more than {most} steps apart, {near} more than one");
    }
}

/// A camera whose lens blurs what is not at its focus, going slowly towards a
/// gradient square standing far behind that.
fn through_a_lens(wearing: &[&str]) -> Scene {
    let mut camera = Layer::new();
    camera.id = "camera".into();
    camera.kind = "camera".into();
    camera.three_d = true;
    camera.duration = 90.0;
    camera.p[slot::POSITION_X].base = f64::from(WIDE) / 2.0;
    camera.p[slot::POSITION_Y].base = f64::from(HIGH) / 2.0;
    camera.p[slot::POSITION_Z].base = -1200.0;
    camera.p[slot::CAMERA_ZOOM].base = 1200.0;
    camera.dof_enabled = true;
    camera.dof_focus_distance = 500.0;
    camera.dof_f_stop = 1.4;
    camera.dof_blur_level = 100.0;
    let mut l = shape("seen", "rect", (400.0, 225.0), 220.0, [230, 120, 40, 255]);
    l.three_d = true;
    wear(&mut l, "Gradient");
    for effect in wearing {
        wear(&mut l, effect);
    }
    l.effect_order = std::iter::once(&"Gradient").chain(wearing).map(|n| Json::String(Wtf8::from(*n))).collect();
    let mut s = scene(vec![camera, l]);
    s.motion_blur = false;
    s
}

fn focus_of(s: &Scene, frame: f64) -> f64 {
    depth_of_field_blur(&s.layers[1], s, &Frames::new(s), 1, frame)
}

/// `s` with the lens off and its blur put on the layer, at the end of its
/// effects or before them.
fn blurred_instead(s: &Scene, last: bool) -> Scene {
    let mut s2 = s.clone();
    let blur = focus_of(s, FRAME);
    Arc::make_mut(&mut s2.layers[0]).dof_enabled = false;
    let l = Arc::make_mut(&mut s2.layers[1]);
    l.blur = blur;
    let own = Json::String(Wtf8::from("Gaussian Blur"));
    let at = if last { l.effect_order.len() } else { 0 };
    l.effect_order.insert(at, own);
    s2
}

#[test]
fn the_lens_blurs_a_layer_its_effects_are_done_with() {
    let Some(packs) = packs() else { return };
    // Bare, it is as the layer's own blur would have it.
    let bare = through_a_lens(&[]);
    assert!(focus_of(&bare, FRAME) > 4.0, "{}", focus_of(&bare, FRAME));
    let drawn = renderer(&packs).render(&bare, FRAME, WIDE, HIGH);
    let off = apart(&drawn, &renderer(&packs).render(&blurred_instead(&bare, true), FRAME, WIDE, HIGH));
    assert!(off <= 3, "bare: {off}");
    // Over a hard-edged effect it is a soft edge, not a hard edge of a blur.
    let s = through_a_lens(&["Threshold"]);
    let drawn = renderer(&packs).render(&s, FRAME, WIDE, HIGH);
    let after = apart(&drawn, &renderer(&packs).render(&blurred_instead(&s, true), FRAME, WIDE, HIGH));
    let before = apart(&drawn, &renderer(&packs).render(&blurred_instead(&s, false), FRAME, WIDE, HIGH));
    assert!(after <= 3 && before > 60, "after {after}, before {before}");
}

/// A layer the camera flies past is far larger than the frame: the lens blurs
/// only what shows of it, and the frame is as if it had blurred all of it --
/// square on, turned, and with the shutter open as it goes by.
#[test]
fn the_lens_blurs_what_shows_of_a_layer_far_larger_than_the_frame() {
    let Some(packs) = packs() else { return };
    for (turned, moving, blur) in [(0.0, false, 14.0), (35.0, false, 9.0), (0.0, true, 9.0), (-25.0, true, 12.0)] {
        // (Under an effect that takes all of it: bare, it is cut before.)
        let mut s = through_a_lens(&["Twirl"]);
        Arc::make_mut(&mut s.layers[0]).dof_blur_level = blur;
        let l = Arc::make_mut(&mut s.layers[1]);
        // (A name of its own: another test counts what "seen" has run.)
        l.id = "flown past".into();
        l.p[slot::POSITION_Z].base = -1010.0;
        l.p[slot::ROTATION_Y].base = turned;
        l.p[slot::SCALE_X].base = 3.0;
        l.p[slot::SCALE_Y].base = 3.0;
        if moving {
            s.motion_blur = true;
            let l = Arc::make_mut(&mut s.layers[1]);
            l.motion_blur = true;
            l.p[slot::POSITION_X].keys.edit(|k| {
                wavy_core::keys::set(k, 0.0, 200.0);
                wavy_core::keys::set(k, 30.0, 1100.0);
            });
        }
        let (mut cut, mut whole) = (renderer(&packs), renderer(&packs));
        whole.whole_lens = true;
        cut.set_sample_lanes(false);
        whole.set_sample_lanes(false);
        // (As the viewer draws: what it showed last is kept, to be looked at.)
        cut.set_interactive(true);
        whole.set_interactive(true);
        let id = s.layers[1].id.clone();
        let a = cut.render(&s, FRAME, WIDE, HIGH);
        crate::raster::ALL_OF_IT.with(|a| a.set(true));
        let b = whole.render(&s, FRAME, WIDE, HIGH);
        crate::raster::ALL_OF_IT.with(|a| a.set(false));
        let pixels = |r: &Renderer| r.rasters.shelf().memory(|m| m.last(&id, 0, FRAME)).map_or(0, |l| l.picture.width() * l.picture.height());
        println!("turned {turned}, moving {moving}: {} of {}", pixels(&cut), pixels(&whole));
        assert!(pixels(&cut) > 0 && pixels(&cut) * 2 < pixels(&whole), "turned {turned}, moving {moving}: {} of {}", pixels(&cut), pixels(&whole));
        let shows = b.data().chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(shows * 3 > b.data().len() / 4, "it fills the frame: {shows}");
        let off = apart(&a, &b);
        assert!(off <= 1, "turned {turned}, moving {moving}: {off} apart");
    }
}

/// Of a layer seen in perspective, far larger than the frame, only what shows
/// is drawn at all, and once for all the moments of a shutter: the frame is as
/// if all of it had been.
#[test]
fn of_a_layer_the_camera_flies_past_only_what_shows_is_drawn() {
    let Some(packs) = packs() else { return };
    for (turned, moving, blur) in [(0.0, false, 0.0), (35.0, false, 9.0), (0.0, true, 9.0), (-25.0, true, 0.0), (62.0, false, 0.0), (62.0, true, 4.0)] {
        let mut s = through_a_lens(&[]);
        let camera = Arc::make_mut(&mut s.layers[0]);
        (camera.dof_enabled, camera.dof_blur_level) = (blur > 0.0, blur);
        let l = Arc::make_mut(&mut s.layers[1]);
        l.id = "flown past, bare".into();
        l.p[slot::POSITION_Z].base = -1010.0;
        l.p[slot::ROTATION_Y].base = turned;
        l.p[slot::SCALE_X].base = 4.0;
        l.p[slot::SCALE_Y].base = 4.0;
        if moving {
            s.motion_blur = true;
            let l = Arc::make_mut(&mut s.layers[1]);
            l.motion_blur = true;
            l.p[slot::POSITION_X].keys.edit(|k| {
                wavy_core::keys::set(k, 0.0, 380.0);
                wavy_core::keys::set(k, 30.0, 480.0);
            });
        }
        let draw = |all: bool| {
            let mut r = renderer(&packs);
            r.set_sample_lanes(false);
            r.set_interactive(true);
            r.whole_lens = all;
            crate::raster::ALL_OF_IT.with(|a| a.set(all));
            crate::raster::LARGEST.with(|n| n.set(0));
            let picture = r.render(&s, FRAME, WIDE, HIGH);
            crate::raster::ALL_OF_IT.with(|a| a.set(false));
            let pixels = crate::raster::LARGEST.with(|n| n.get());
            (picture, pixels, r.picture_counts().1)
        };
        let ((a, part, made), (b, all, _)) = (draw(false), draw(true));
        println!("turned {turned}, moving {moving}, blurred {blur}: {part} of {all}");
        // (Square on and sharp it is drawn point by point, through no picture.)
        assert!(part * 2 < all || all == 0 && turned == 0.0 && blur == 0.0, "turned {turned}, moving {moving}: {part} of {all}");
        assert!(made <= 4, "turned {turned}, moving {moving}: {made} pictures made");
        let shows = b.data().chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(shows * 3 > b.data().len() / 4, "it fills the frame: {shows}");
        let off = apart(&a, &b);
        assert!(off <= 1, "turned {turned}, moving {moving}: {off} apart");
    }
}

#[test]
fn the_effects_are_not_run_again_as_the_camera_moves() {
    let Some(packs) = packs() else { return };
    let mut s = through_a_lens(&["Twirl", "Tint"]);
    Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_Z].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, -1200.0);
        wavy_core::keys::set(k, 30.0, -1140.0);
    });
    let runs = || crate::timing::cost("seen", "Twirl").map_or(0, |c| c.runs);
    let mut r = renderer(&packs);
    let _ = r.render(&s, FRAME, WIDE, HIGH);
    let (was, made) = (runs(), r.picture_counts().1);
    assert_eq!(made, 2, "sharp, and through the lens");
    assert_ne!(focus_of(&s, 10.0), focus_of(&s, 12.0));
    for frame in [11.0, 12.0] {
        let _ = r.render(&s, frame, WIDE, HIGH);
    }
    assert_eq!((runs(), r.picture_counts().1), (was, made + 2));
    // Nor made again for the moments of a shutter.
    s.motion_blur = true;
    let l = Arc::make_mut(&mut s.layers[1]);
    l.motion_blur = true;
    l.p[slot::POSITION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 300.0);
        wavy_core::keys::set(k, 30.0, 900.0);
    });
    let _ = r.render(&s, 13.0, WIDE, HIGH);
    assert_eq!((runs(), r.picture_counts().1), (was, made + 3));
}

/// Fogged, faded or in perspective, a picture is laid in one pass as it was in
/// five: byte for byte.
#[test]
fn a_dressed_picture_is_laid_as_pass_by_pass() {
    let Some(packs) = packs() else { return };
    let mut s = through_a_lens(&[]);
    let camera = Arc::make_mut(&mut s.layers[0]);
    camera.dof_enabled = false;
    camera.fog_enabled = true;
    (camera.fog_start, camera.fog_end, camera.fog_amount) = (900.0, 2600.0, 80.0);
    camera.p[slot::ROTATION_Y].base = 9.0;
    let mut layers = vec![s.layers[0].clone()];
    let text = |id: &str, z: f64, opacity: f64| {
        let mut l = shape(id, "rect", (380.0, 200.0), 200.0, [250, 220, 90, 255]);
        l.kind = "text".into();
        l.text = "Arus".into();
        l.font_size = 90.0;
        l.three_d = true;
        l.p[slot::POSITION_Z].base = z;
        l.p[slot::OPACITY].base = opacity;
        l
    };
    let ring = |id: &str, copies: i32| {
        let mut l = shape(id, "circle", (400.0, 225.0), 500.0, [255; 4]);
        l.three_d = true;
        l.color = wavy_core::project::Color::rgba8(0, 0, 0, 0);
        l.stroke_width = 2.0;
        l.stroke_color = wavy_core::project::Color::rgba8(255, 240, 200, 255);
        l.p[slot::OPACITY].base = 0.6;
        l.repeater_enabled = copies > 1;
        l.repeater_copies = copies;
        l.repeater_position_z = 150.0;
        l.p[slot::POSITION_Z].base = 300.0;
        l
    };
    let mut flat = text("flat", 0.0, 0.45);
    flat.three_d = false;
    flat.p[slot::ROTATION].base = 17.0;
    let mut still = flat.clone();
    still.id = "still".into();
    still.p[slot::ROTATION].base = 0.0;
    let mut turned = text("turned", 700.0, 0.8);
    turned.p[slot::ROTATION_Y].base = 40.0;
    layers.extend([ring("rings", 6), turned, text("near", -200.0, 1.0), flat, still, text("far", 1500.0, 0.3)].into_iter().map(Arc::new));
    s.layers = layers;
    for blurred in [false, true] {
        s.motion_blur = blurred;
        for l in s.layers.iter_mut().skip(1) {
            let l = Arc::make_mut(l);
            l.motion_blur = blurred;
            let at = l.p[slot::POSITION_X].base;
            l.p[slot::POSITION_X].keys.edit(|k| {
                k.clear();
                wavy_core::keys::set(k, 0.0, at - 200.0);
                wavy_core::keys::set(k, 20.0, at + 200.0);
            });
        }
        for only in std::iter::once(None).chain((1..s.layers.len()).map(Some)) {
            let mut s = s.clone();
            if let Some(only) = only {
                s.layers = [s.layers[0].clone(), s.layers[only].clone()].to_vec();
            }
            // Drawn twice: the second time what is clear is known.
            let draw = |dresses: bool| {
                let mut r = renderer(&packs);
                r.dresses = dresses;
                [FRAME, FRAME, 14.0].map(|f| r.render(&s, f, WIDE, HIGH))
            };
            let (one, five) = (draw(true), draw(false));
            for (a, b) in one.iter().zip(&five) {
                assert!(a.data() == b.data(), "{only:?}, blurred {blurred}: {} apart", apart(a, b));
            }
            assert!(one[0].data().iter().any(|&v| v != 0), "{only:?} shows");
        }
    }
}

/// Which effects are sampled while the shutter is open -- left to themselves,
/// and their first two sliders keyed from end to end over a second -- and how
/// long it takes to tell. `cargo test -p wavy_render --release looks_of -- --ignored --nocapture`
#[test]
#[ignore]
fn looks_of_every_effect() {
    let packs = packs().expect("the packs built (sh build.sh)");
    let (mut sampled, mut took) = ([0; 2], 0.0);
    for e in &packs.effects {
        let mut told = Vec::new();
        for (way, count) in sampled.iter_mut().enumerate() {
            let mut l = moving(20.0);
            l.p[slot::SHAPE_WIDTH].base = 500.0;
            l.p[slot::SHAPE_HEIGHT].base = 300.0;
            wear(&mut l, "Gradient");
            wear(&mut l, &e.id);
            if way == 1 {
                for (id, to) in sliders(e) {
                    keyed(&mut l, &format!("{}/{id}", e.id), to * 0.5, to);
                }
            }
            let s = scene(vec![l]);
            let mut r = renderer(&packs);
            let began = std::time::Instant::now();
            let moves = r.look_moves(&s, 0, FRAME);
            let ms = began.elapsed().as_secs_f64() * 1000.0;
            took += ms;
            *count += usize::from(moves);
            told.push(format!("{} {ms:.1}", if moves { "SAMPLED" } else { "held" }));
        }
        println!("{:26} alone: {:16} keyed: {}", e.id, told[0], told[1]);
    }
    println!("{} effects, sampled {} left alone and {} keyed, {took:.0} ms in all", packs.effects.len(), sampled[0], sampled[1]);
}
