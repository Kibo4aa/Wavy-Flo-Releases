//! A picture made of no more than shows of it (wanted.rs) shows what the whole of it does,
//! to the last bit: every effect that is run so, and a floor in perspective wearing several
//! that move, as a film plays.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::keys;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};

use crate::cut_tests::{on_threads, packs};
use crate::cutcheck::{drawn_in_parts, run_in_parts};
use crate::follow_tests::{keyed, set, shape, wear};
use crate::packs::Packs;
use crate::Renderer;

/// Every effect the program comes with. (By hand: `WAVY_THROWS` more settings of each,
/// `WAVY_ONLY` those of these ids, a comma between them.)
#[test]
fn every_effect_makes_of_a_part_what_it_makes_of_the_whole() {
    let Some(packs) = packs() else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(6);
    let only = std::env::var("WAVY_ONLY").ok();
    let effects: Vec<_> = packs.effects.iter().filter(|e| only.as_ref().is_none_or(|ids| ids.split(',').any(|id| id == e.id))).collect();
    let looked = on_threads(&effects, |e| run_in_parts(e, throws));
    let (mut wrong, mut parts) = (Vec::new(), 0);
    for (e, looked) in effects.iter().zip(&looked) {
        let Some(looked) = looked else { continue };
        println!("{:<24} {:>3} looked at, {:>3} of them from all of it, {:.1e} of 255 apart", e.id, looked.at, looked.whole, looked.worst.0);
        parts += usize::from(looked.whole < looked.at);
        if looked.worst.0 > 0.0 {
            wrong.push(format!("{}: {:e} of 255 apart: {}", e.id, looked.worst.0, looked.worst.1));
        }
    }
    println!("{parts} of {} effects are made in part", effects.len());
    assert!(only.is_some() || parts > 60, "{parts} effects made in part");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every effect with a shader on the graphics card (`WAVY_THROWS` and `WAVY_ONLY` as above).
#[test]
fn the_card_makes_of_a_part_what_it_makes_of_the_whole() {
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    let Some(packs) = packs() else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(4);
    let only = std::env::var("WAVY_ONLY").ok();
    let effects: Vec<_> = packs.effects.iter().filter(|e| only.as_ref().is_none_or(|ids| ids.split(',').any(|id| id == e.id))).collect();
    let looked = on_threads(&effects, |e| drawn_in_parts(card, e, throws));
    let (mut wrong, mut parts, mut all) = (Vec::new(), 0, 0);
    for (e, looked) in effects.iter().zip(&looked) {
        let Some(looked) = looked else { continue };
        println!("{:<24} {:>3} looked at, {:>3} of them from all of it, {:.1e} of 255 apart", e.id, looked.at, looked.whole, looked.worst.0);
        (all, parts) = (all + 1, parts + usize::from(looked.whole < looked.at));
        if looked.worst.0 > 0.0 {
            wrong.push(format!("{}: {:e} of 255 apart: {}", e.id, looked.worst.0, looked.worst.1));
        }
    }
    println!("{parts} of {all} effects are drawn in part");
    assert!(only.is_some() || parts > 60, "{parts} effects drawn in part");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const WIDE: u32 = 480;
const HIGH: u32 = 270;

/// A floor that runs from under the camera to far off, wearing these.
fn floor(id: &str, effects: &[&str]) -> Layer {
    let mut l = shape(id, "rect", (240.0, 230.0), 1300.0, [90, 60, 200, 255]);
    l.three_d = true;
    l.p[slot::POSITION_Z].base = 200.0;
    l.p[slot::ROTATION_X].base = 82.0;
    l.p[slot::ROTATION].keys.edit(|k| {
        keys::set(k, 0.0, 0.0);
        keys::set(k, 60.0, 40.0);
    });
    l.effect_order = effects.iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    for effect in effects.iter().filter(|e| **e != "Gaussian Blur") {
        wear(&mut l, effect);
    }
    l.motion_blur = true;
    l
}

fn camera(lens: bool) -> Layer {
    let mut c = Layer::new();
    c.id = "camera".into();
    c.kind = "camera".into();
    c.three_d = true;
    c.duration = 90.0;
    c.p[slot::POSITION_X].base = 240.0;
    c.p[slot::POSITION_Y].base = 60.0;
    c.p[slot::POSITION_Z].base = -420.0;
    c.p[slot::POSITION_Z].keys.edit(|k| {
        keys::set(k, 0.0, -420.0);
        keys::set(k, 60.0, 100.0);
    });
    c.p[slot::CAMERA_ZOOM].base = 420.0;
    c.motion_blur = true;
    if lens {
        (c.dof_enabled, c.dof_focus_distance, c.dof_f_stop, c.dof_blur_level) = (true, 400.0, 1.8, 60.0);
    }
    c
}

fn film(layers: Vec<Layer>, motion_blur: bool) -> Scene {
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, ..Scene::default() };
    s.layers = layers.into_iter().map(Arc::new).collect();
    s.motion_blur = motion_blur;
    s
}

/// Frames in a row as one renderer draws them, and how many pictures of them were made of
/// no more than shows.
fn played(s: &Scene, packs: &Arc<Packs>, whole: bool, lanes: bool) -> (Vec<Pixmap>, usize) {
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    r.set_sample_lanes(lanes);
    r.rasters.shelf().memory(|m| m.never_in_parts = whole);
    let frames = (10..15).map(|frame| r.render(s, f64::from(frame), WIDE, HIGH)).collect();
    (frames, r.rasters.shelf().memory(|m| m.in_parts))
}

/// A floor in perspective with effects that move, as the film plays, with and without
/// motion blur, before a lens that is out of focus, in lanes and by one thread, in linear
/// light, among lights: made of what shows of it, and whole. With no number in any memory
/// that was not written.
#[test]
fn a_floor_made_of_what_shows_is_the_floor() {
    let Some(packs) = packs() else { return };
    let scenes = floors();
    wavy_sdk::memory::spoil(Some(0xff));
    let mut wrong = Vec::new();
    for (name, s) in &scenes {
        let (whole, none) = played(s, &packs, true, false);
        assert_eq!(none, 0, "{name}");
        for lanes in [false, true] {
            let (parts, made) = played(s, &packs, false, lanes);
            println!("{name}: {made} pictures made in part");
            if made < 4 {
                wrong.push(format!("{name}: {made} pictures of what shows"));
            }
            for (k, (a, b)) in whole.iter().zip(&parts).enumerate() {
                let other = a.data().iter().zip(b.data()).filter(|(a, b)| a != b).count();
                if other > 0 {
                    wrong.push(format!("{name}, frame {k}, lanes {lanes}: {other} bytes are others"));
                }
            }
        }
    }
    wavy_sdk::memory::spoil(None);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same where the graphics card draws the effects and puts the frame together: a
/// picture is then by itself what shows of it, no larger. (Where that lies on the frame is
/// told from another corner: between two of its pixels it may come to the next of 255.)
#[test]
fn on_the_card_too() {
    let Some(packs) = packs() else { return };
    if wavy_gpu::card().is_none_or(|card| !card.blurs()) {
        return println!("no card");
    }
    crate::card::THERE.with(|t| t.set(true));
    crate::staged::THERE.with(|t| t.set(true));
    let mut wrong = Vec::new();
    for (name, s) in &floors() {
        let (whole, none) = played(s, &packs, true, false);
        let (parts, made) = played(s, &packs, false, false);
        let mut apart = [0usize; 256];
        whole.iter().zip(&parts).for_each(|(a, b)| a.data().iter().zip(b.data()).for_each(|(a, b)| apart[usize::from(a.abs_diff(*b))] += 1));
        let all: usize = apart.iter().sum();
        let most = apart.iter().rposition(|&n| n > 0).unwrap_or(0);
        println!("{name}: {made} pictures made in part; {most} of 255 apart at the most, {:.4} % of it at all", (all - apart[0]) as f64 * 100.0 / all as f64);
        if none != 0 || made < 4 || most > 1 {
            wrong.push(format!("{name}: {made} pictures of what shows, {most} of 255 apart"));
        }
    }
    crate::card::THERE.with(|t| t.set(false));
    crate::staged::THERE.with(|t| t.set(false));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Some of the effects by the card and some by the processor, whichever comes of a lot, as
/// where a film is played: no farther from the processor's picture than the card's own is.
#[test]
fn by_either_in_turn() {
    let Some(packs) = packs() else { return };
    if wavy_gpu::card().is_none_or(|card| !card.blurs()) {
        return println!("no card");
    }
    let apart = |a: &[Pixmap], b: &[Pixmap]| {
        let mut apart = [0usize; 256];
        a.iter().zip(b).for_each(|(a, b)| a.data().iter().zip(b.data()).for_each(|(a, b)| apart[usize::from(a.abs_diff(*b))] += 1));
        (apart.iter().rposition(|&n| n > 0).unwrap_or(0), apart[3..].iter().sum::<usize>())
    };
    let mut wrong = Vec::new();
    for (name, s) in &floors() {
        let (processor, _) = played(s, &packs, true, false);
        crate::card::THERE.with(|t| t.set(true));
        crate::staged::THERE.with(|t| t.set(true));
        let (card, _) = played(s, &packs, true, false);
        let (most, off) = apart(&processor, &card);
        for lot in 0..3u64 {
            crate::card::BY_LOT.with(|t| t.set(Some(crate::keys::mixed(lot, 7))));
            let (parts, made) = played(s, &packs, false, false);
            let (farthest, more) = apart(&processor, &parts);
            println!("{name}, lot {lot}: {made} pictures made in part, {farthest} of 255 at the most and {more} bytes more than 2 apart; the card's {most} and {off}");
            if made < 4 || farthest > most.max(3) || more > off + off / 4 + 40 {
                wrong.push(format!("{name}, lot {lot}: {farthest} of 255 and {more} bytes, the card's {most} and {off}"));
            }
        }
        crate::card::BY_LOT.with(|t| t.set(None));
        crate::card::THERE.with(|t| t.set(false));
        crate::staged::THERE.with(|t| t.set(false));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Floors, and what each of them is to try.
fn floors() -> Vec<(&'static str, Scene)> {
    let twirled = |id: &str| {
        let mut l = floor(id, &["Turbulent Displace", "Twirl", "Spin Blur", "Gaussian Blur"]);
        l.blur = 3.0;
        set(&mut l, "Turbulent Displace", "amount", 24.0);
        set(&mut l, "Twirl", "angle", 70.0);
        set(&mut l, "Spin Blur", "angle", 6.0);
        keyed(&mut l, "Turbulent Displace.evolution", 0.0, 200.0);
        l
    };
    let blurred = |id: &str| {
        let mut l = floor(id, &["Fractal Noise", "Displacement Map", "Gaussian Blur"]);
        l.blur = 5.0;
        keyed(&mut l, "Fractal Noise.evolution", 0.0, 300.0);
        l
    };
    let light = || {
        let mut l = shape("light", "rect", (180.0, 40.0), 10.0, [255, 230, 200, 255]);
        l.kind = "light".into();
        l.three_d = true;
        l.p[slot::POSITION_Z].base = -100.0;
        l
    };
    let ground = || shape("ground", "rect", (240.0, 135.0), 600.0, [20, 30, 50, 255]);
    let mut scenes = vec![
        ("still camera, no motion blur", film(vec![floor_at_rest(twirled("a")), camera(false), ground()], false)),
        ("motion blur", film(vec![twirled("b"), camera(false), ground()], true)),
        ("motion blur and a lens", film(vec![twirled("c"), camera(true), ground()], true)),
        ("a lens", film(vec![blurred("d"), camera(true), ground()], false)),
        ("lit", film(vec![twirled("e"), light(), camera(false), ground()], true)),
        ("two of them", film(vec![twirled("f"), blurred("g"), camera(false)], true)),
    ];
    let mut linear = film(vec![blurred("h"), camera(true), ground()], true);
    linear.linear_light = true;
    scenes.push(("linear light", linear));
    scenes
}

/// The floor without its turning, so that it is its effects alone that move.
fn floor_at_rest(mut l: Layer) -> Layer {
    l.p[slot::ROTATION].keys.edit(|k| k.clear());
    l
}

/// One that stands still is made once and whole; one that is worked on is, and the copies
/// of a Repeater are.
#[test]
fn what_is_kept_is_whole() {
    let Some(packs) = packs() else { return };
    let mut still = floor("still", &["Turbulent Displace", "Gaussian Blur"]);
    still.blur = 3.0;
    let s = film(vec![still.clone(), camera(false)], true);
    let (_, made) = played(&s, &packs, false, false);
    assert_eq!(made, 0, "it stands still, and the camera goes round it");
    let mut copies = still.clone();
    keyed(&mut copies, "Turbulent Displace.evolution", 0.0, 200.0);
    let moving = film(vec![copies.clone(), camera(false)], true);
    assert!(played(&moving, &packs, false, false).1 >= 4);
    (copies.repeater_enabled, copies.repeater_copies) = (true, 3);
    let s = film(vec![copies, camera(false)], false);
    assert_eq!(played(&s, &packs, false, false).1, 0, "a Repeater");
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    r.set_interactive(true);
    for frame in 10..14 {
        r.render(&moving, f64::from(frame), WIDE, HIGH);
    }
    assert_eq!(r.rasters.shelf().memory(|m| m.in_parts), 0, "worked on");
}
