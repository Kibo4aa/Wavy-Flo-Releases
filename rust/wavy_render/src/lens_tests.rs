//! A layer out of the camera's focus is made only as fine as the lens lets
//! through (raster::plan): held, effect by effect, against the same made as
//! sharp as it would be in focus.

use std::sync::Arc;

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};

use crate::follow_tests::{packs, set, shape, wear};
use crate::packs::Packs;
use crate::{depth_of_field_blur, Renderer};

const WIDE: u32 = 480;
const HIGH: u32 = 270;
const FRAME: f64 = 10.0;

/// A layer standing `near` times its own size before a camera whose lens blurs
/// it by `radius` of the frame's pixels.
fn before_a_lens(mut l: Layer, near: f64, radius: f64) -> Scene {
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
    camera.dof_focus_distance = 4000.0;
    camera.dof_f_stop = 1.4;
    l.three_d = true;
    l.p[slot::POSITION_X].base = f64::from(WIDE) / 2.0;
    l.p[slot::POSITION_Y].base = f64::from(HIGH) / 2.0;
    l.p[slot::POSITION_Z].base = -1200.0 + 1200.0 / near;
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, frame: FRAME, layers: vec![Arc::new(camera), Arc::new(l)], ..Scene::default() };
    s.motion_blur = false;
    // The blur grows with its level: the level that makes it `radius`.
    let (mut low, mut high) = (0.0, 4000.0);
    for _ in 0..40 {
        let level = (low + high) / 2.0;
        Arc::make_mut(&mut s.layers[0]).dof_blur_level = level;
        if depth_of_field_blur(&s.layers[1], &s, &Frames::new(&s), 1, FRAME) * near < radius {
            low = level;
        } else {
            high = level;
        }
    }
    Arc::make_mut(&mut s.layers[0]).dof_blur_level = high;
    s
}

/// How far apart the two are at the most, and on the whole.
fn off(s: &Scene, packs: &Arc<Packs>) -> (u8, f64, [i64; 2]) {
    let mut sizes = [0; 2];
    let [a, b] = [true, false].map(|sharp| {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.set_sample_lanes(false);
        crate::raster::SHARP.with(|a| a.set(sharp));
        crate::raster::MADE.with(|n| n.set(0));
        let picture = r.render(s, FRAME, WIDE, HIGH);
        sizes[usize::from(!sharp)] = crate::raster::MADE.with(std::cell::Cell::get);
        crate::raster::SHARP.with(|a| a.set(false));
        picture
    });
    let far = a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b));
    let sum: u64 = far.clone().map(u64::from).sum();
    (far.max().unwrap_or(0), sum as f64 / a.data().len() as f64, sizes)
}

/// A star that wears effect `e`, set one way or another (`way` 0: as it comes), and a
/// blur of its own of `radius` after it. Every other one stands straight: what an effect
/// cuts off along a row or a column of pixels, it then cuts there all along.
fn blurred_after(e: &crate::packs::PackEffect, way: u64, radius: f64, side: f64) -> Scene {
    let mut l = shape("softened", "star", (0.0, 0.0), side, [230, 120, 40, 255]);
    l.p[slot::OUTER_RADIUS].base = side * 0.5;
    l.p[slot::INNER_RADIUS].base = side * 0.23;
    l.p[slot::POSITION_X].base = f64::from(WIDE) / 2.0 + 0.3;
    l.p[slot::POSITION_Y].base = f64::from(HIGH) / 2.0 - 0.4;
    l.p[slot::ROTATION].base = if way % 2 == 0 { 0.0 } else { 11.0 };
    for name in ["Gradient", e.id.as_str(), "Gaussian Blur"] {
        wear(&mut l, name);
    }
    let mut turn = e.id.bytes().fold(way.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    let mut any = || {
        turn = (turn ^ (turn >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        (turn >> 40) as f64 / (1u64 << 24) as f64
    };
    for p in crate::packs::parameters(&e.api).iter().filter(|_| way > 0) {
        let (from, to, id) = (f64::from(p.minimum), f64::from(p.maximum), crate::packs::text(p.id));
        match p.kind {
            // (Not all the way to its ends, where few go.)
            wavy_sdk::WFX_FLOAT => set(&mut l, &e.id, &id, from + (to - from) * (0.05 + 0.6 * any())),
            wavy_sdk::WFX_CHOICE => set(&mut l, &e.id, &id, (from + (to - from + 1.0) * any()).floor().min(to)),
            wavy_sdk::WFX_BOOL => set(&mut l, &e.id, &id, (any() * 2.0).floor()),
            _ => {}
        }
    }
    l.blur = radius;
    l.effect_order = ["Gradient", &e.id, "Gaussian Blur"].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, frame: FRAME, layers: vec![Arc::new(l)], motion_blur: false, ..Scene::default() }
}

/// How far apart, of 255, a layer that ends in a blur may be made no finer than that
/// leaves it and as sharp as it shows: any pixel, and all of them on the whole.
const APART: (u8, f64) = (6, 0.55);

/// How far apart each effect is under a blur of its own, made no finer than that leaves
/// it and as sharp as it shows: with so many settings of it (`ways`), at each radius, on
/// a star so large, the most of all pixels and the mean.
fn under_blurs(packs: &std::sync::Arc<Packs>, wanted: &(dyn Fn(&crate::packs::PackEffect) -> bool + Sync), ways: std::ops::Range<u64>, radii: &[f64], side: f64, any: bool) -> Vec<(String, Vec<(u8, f64)>)> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let all = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|t| {
        for _ in 0..8 {
            t.spawn(|| {
                crate::softer::ANYTHING.with(|a| a.set(any));
                while let Some(e) = packs.effects.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    if !wanted(e) {
                        continue;
                    }
                    let told = ways.clone().map(|way| {
                        let apart: Vec<_> = radii.iter().map(|&radius| off(&blurred_after(e, way, radius, side), packs)).collect();
                        (apart.iter().map(|a| a.0).max().unwrap_or(0), apart.iter().map(|a| a.1).fold(0.0, f64::max))
                    });
                    let told = told.collect();
                    all.lock().unwrap().push((e.id.clone(), told));
                }
            });
        }
    });
    all.into_inner().unwrap()
}

/// Every effect that says it looks the same however large its picture is keeps its word: a
/// layer that wears it and ends in a blur is drawn no finer than that leaves it, and is
/// what it was to within what nobody sees.
#[test]
fn no_effect_is_far_apart_under_a_blur_of_its_own() {
    let Some(packs) = packs() else { return };
    let says = |e: &crate::packs::PackEffect| e.api.any_size.is_some() || e.text.as_ref().is_some_and(|t| t.says_any_size());
    assert!(packs.effects.iter().filter(|e| says(e)).count() > 100, "so many said it");
    // One whose edges show, and one larger than the frame.
    let mut wrong = Vec::new();
    for (side, ways, radii) in [(220.0, 0..4, &[20.0, 46.0][..]), (700.0, 0..2, &[34.0][..])] {
        for (name, told) in under_blurs(&packs, &says, ways, radii, side, false) {
            wrong.extend(told.iter().filter(|(far, mean)| *far > APART.0 || *mean > APART.1).map(|(far, mean)| format!("{name} on one of {side}: {far} apart, {mean:.2} on the whole")));
        }
    }
    // Those whose word depends on how they are set, set so that it counts.
    let settings: [(&str, &[(&str, f64)]); 7] = [
        ("Twirl", &[("angle", 420.0)]),
        ("Twirl", &[("angle", -1000.0), ("radius", 900.0), ("centerX", 40.0)]),
        ("Turbulent Displace", &[("amount", 110.0), ("size", 430.0), ("complexity", 2.0)]),
        ("Turbulent Displace", &[("amount", 190.0), ("size", 60.0), ("complexity", 4.0)]),
        ("Gradient Ramp", &[("apply", 1.0), ("shape", 1.0)]),
        ("Gradient Ramp", &[("apply", 1.0), ("shape", 2.0), ("repeat", 2.0)]),
        ("Zoom Blur", &[("amount", 60.0)]),
    ];
    for (name, set_so) in settings {
        let e = packs.effect(name).unwrap();
        for side in [220.0, 700.0] {
            let mut s = blurred_after(e, 0, 34.0, side);
            for (id, v) in set_so {
                set(Arc::make_mut(&mut s.layers[0]), name, id, *v);
            }
            let (far, mean, [full, less]) = off(&s, &packs);
            // (Of one that smears far, all is made of the smaller where a part was of the other.)
            if far > APART.0 || mean > APART.1 || side == 700.0 && less * 5 > full * 2 && name != "Zoom Blur" {
                wrong.push(format!("{name} {set_so:?} on one of {side}: {far} apart, {mean:.2} on the whole, {less} of {full} pixels"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Nor does one move a line that it cuts straight across its layer. (A threshold cuts a
/// ramp off between two rows of pixels: with larger pixels that is elsewhere, all along.)
#[test]
fn no_effect_moves_a_straight_cut_under_a_blur_of_its_own() {
    let Some(packs) = packs() else { return };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|t| {
        for _ in 0..8 {
            t.spawn(|| {
                while let Some(e) = packs.effects.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    if e.api.any_size.is_none() && !e.text.as_ref().is_some_and(|t| t.says_any_size()) {
                        continue;
                    }
                    for (way, side) in [(0, 221.3), (2, 228.2), (0, 235.1), (2, 243.9), (4, 221.3), (0, 243.9), (4, 226.4)] {
                        let mut s = blurred_after(e, way, 30.27, side);
                        let l = Arc::make_mut(&mut s.layers[0]);
                        l.shape_kind = "rect".into();
                        (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base) = (side, side);
                        let (far, mean, _) = off(&s, &packs);
                        // (On the whole, too, as much more as it is larger than the star.)
                        if far > APART.0 || mean > 1.5 * APART.1 {
                            wrong.lock().unwrap().push(format!("{} on a square of {side}: {far} apart, {mean:.2} on the whole", e.id));
                        }
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// So it is whatever the layer is, and however it lies.
#[test]
fn a_layer_that_ends_in_a_blur_is_drawn_no_finer_than_that_leaves_it() {
    let Some(packs) = packs() else { return };
    let place = |l: &mut Layer, x: f64, y: f64| (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (x, y);
    let mut words = Layer::new();
    (words.id, words.kind, words.text, words.duration) = ("softened".into(), "text".into(), "Wavy-Flo".into(), 90.0);
    words.p[slot::SCALE_X].base = 1.4;
    words.p[slot::SCALE_Y].base = 1.4;
    place(&mut words, 240.3, 130.7);
    let mut lined = shape("softened", "star", (240.0, 135.0), 240.0, [40, 180, 220, 255]);
    (lined.stroke_width, lined.stroke_color) = (9.0, wavy_core::project::Color::rgba8(250, 240, 90, 255));
    let mut turned = shape("softened", "rect", (200.0, 120.0), 190.0, [230, 90, 160, 255]);
    turned.p[slot::ROTATION].base = 23.0;
    turned.p[slot::OPACITY].base = 0.7;
    let mut coloured = shape("softened", "circle", (240.0, 135.0), 230.0, [120, 220, 120, 255]);
    wear(&mut coloured, "Gradient");
    let mut wrong = Vec::new();
    let kinds = [("text", words), ("a stroked star", lined), ("a turned square", turned), ("a coloured disc", coloured)];
    for (what, l) in kinds {
        for radius in [12.0, 34.0, 80.0] {
            let mut l = l.clone();
            wear(&mut l, "Gaussian Blur");
            l.blur = radius;
            let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, frame: FRAME, layers: vec![Arc::new(l)], motion_blur: false, ..Scene::default() };
            let (far, mean, [full, less]) = off(&s, &packs);
            println!("{what} under {radius}: {far} apart, {mean:.3} on the whole, {less} of {full} pixels");
            if far > 4 || mean > 0.5 || radius > 20.0 && less * 5 > full * 3 {
                wrong.push(format!("{what} under {radius}: {far} apart, {mean:.3} on the whole, {less} of {full} pixels"));
            }
            // Lying in depth before a camera, off to one side.
            let l = Arc::make_mut(&mut s.layers[0]);
            l.three_d = true;
            l.p[slot::ROTATION_Y].base = 48.0;
            let (far, mean, _) = off(&s, &packs);
            if far > 4 || mean > 0.5 {
                wrong.push(format!("{what} under {radius}, turned away: {far} apart, {mean:.3} on the whole"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// While its slider is dragged, what reaches a blur is kept as ever: at a size of its own
/// for each width it would be made anew for each.
#[test]
fn a_blur_being_dragged_runs_nothing_before_it() {
    let Some(packs) = packs() else { return };
    let e = packs.effect("Zoom Blur").unwrap();
    let mut s = blurred_after(e, 0, 20.0, 220.0);
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    r.set_interactive(true);
    let runs = || crate::timing::cost("softened", "Zoom Blur").map_or(0, |c| c.runs);
    let mut ran = Vec::new();
    // (Whatever the one before took: what is quickly made again is not kept.)
    crate::follow::KEEP_ALL.with(|k| k.set(true));
    for k in 0..6 {
        Arc::make_mut(&mut s.layers[0]).blur = 20.0 + 3.0 * f64::from(k);
        r.set_changing(if k > 0 { vec!["softened".into()] } else { Vec::new() });
        let _ = r.render(&s, FRAME, WIDE, HIGH);
        ran.push(runs());
    }
    crate::follow::KEEP_ALL.with(|k| k.set(false));
    assert_eq!(ran[5], ran[1], "the effect before ran again for each step: {ran:?}");
    // Let go, it is the frame it is made anew.
    r.set_changing(Vec::new());
    let let_go = r.render(&s, FRAME, WIDE, HIGH);
    let mut fresh = Renderer::new();
    fresh.set_packs(packs.clone());
    assert!(let_go.data() == fresh.render(&s, FRAME, WIDE, HIGH).data(), "let go, it is another");
}

/// Every effect in turn, or those of WAVY_ONLY, with a blur of the layer's own after it,
/// whether it says that it looks the same at any size or not: the furthest apart first.
#[test]
#[ignore = "measures"]
fn how_far_each_effect_is_apart_under_a_blur_of_its_own() {
    let Some(packs) = packs() else { return };
    let number = |name: &str, or: f64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let only: Option<Vec<String>> = std::env::var("WAVY_ONLY").ok().map(|v| v.split(',').map(|n| n.trim().to_string()).collect());
    let wanted = |e: &crate::packs::PackEffect| only.as_ref().is_none_or(|only| only.contains(&e.id));
    let ways = number("WAVY_FROM", 0.0) as u64..number("WAVY_WAYS", 6.0) as u64;
    let mut all = under_blurs(&packs, &wanted, ways.clone(), &[20.0, 34.0, 46.0], number("WAVY_SIDE", 220.0), true);
    all.sort_by_key(|(_, told)| std::cmp::Reverse(told.iter().map(|t| t.0).max()));
    for (name, told) in &all {
        println!("JAUH {name}: {}", told.iter().map(|(far, mean)| format!("{far} ({mean:.3})")).collect::<Vec<_>>().join(" | "));
        // And at what settings it is further than it may be.
        let e = packs.effect(name).unwrap();
        for (way, (far, mean)) in ways.clone().zip(told).filter(|(_, (far, mean))| *far > APART.0 || *mean > APART.1) {
            let s = blurred_after(e, way, 20.0, 220.0);
            let values = crate::packs::values(&s.layers[0], e, &Frames::new(&s), 0, 0.0);
            let told = crate::packs::parameters(&e.api).iter().zip(&e.offsets).map(|(p, &at)| format!("{} {}", crate::packs::text(p.id), values.get(at).copied().unwrap_or(0.0)));
            println!("  {far} ({mean:.3}): {}", told.collect::<Vec<_>>().join(", "));
        }
    }
}

/// Every effect in turn, or those worn by the layers of the film WAVY_FILM
/// names, with its settings: how far apart, the furthest first.
#[test]
#[ignore = "measures"]
fn how_far_each_effect_is_apart_made_as_soft_as_it_shows() {
    let Some(packs) = packs() else { return };
    let film = std::env::var("WAVY_FILM").ok().map(|f| wavy_core::project::read_project(&std::fs::read(f).unwrap()).unwrap());
    let worn: Vec<(String, Layer)> = match &film {
        Some(film) => {
            let mut seen = std::collections::HashSet::new();
            let tiles = film.layers.iter().filter(|l| l.kind == "image" && l.three_d && !l.applied_effects.members().is_empty() && seen.insert(l.name.clone()));
            tiles
                .map(|t| {
                    let mut l = Layer::new();
                    (l.id, l.name, l.kind, l.path, l.duration) = (t.id.clone(), t.name.clone(), t.kind.clone(), t.path.clone(), 90.0);
                    (l.applied_effects, l.surface_effects, l.effect_order) = (t.applied_effects.clone(), t.surface_effects.clone(), t.effect_order.clone());
                    (l.blur, l.glow, l.shadow) = (t.blur, t.glow, t.shadow);
                    (t.name.to_str().into_owned(), l)
                })
                .collect()
        }
        None => packs
            .effects
            .iter()
            .map(|e| {
                let mut l = shape("softened", "star", (0.0, 0.0), 220.0, [230, 120, 40, 255]);
                l.p[slot::OUTER_RADIUS].base = 110.0;
                l.p[slot::INNER_RADIUS].base = 50.0;
                wear(&mut l, "Gradient");
                wear(&mut l, &e.id);
                for (id, value) in crate::follow_tests::sliders(e) {
                    set(&mut l, &e.id, &id, value);
                }
                l.effect_order = ["Gradient", &e.id].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
                (e.id.clone(), l)
            })
            .collect(),
    };
    let near: f64 = std::env::var("WAVY_NEAR").ok().and_then(|v| v.parse().ok()).unwrap_or(6.0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let all = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|t| {
        for _ in 0..8 {
            t.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((name, l)) = worn.get(k) else { break };
                let told = [48.5, 97.0, 194.0, 388.0].map(|radius| off(&before_a_lens(l.clone(), near, radius), &packs));
                all.lock().unwrap().push((name.clone(), told));
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|(_, told)| std::cmp::Reverse(told.iter().map(|t| t.0).max()));
    for (name, told) in &all {
        println!("{name:28} {}", told.map(|(far, mean, [a, b])| format!("{far:3} ({mean:.2}) {:5.2}->{:4.2}MPx", a as f64 / 1e6, b as f64 / 1e6)).join(" | "));
    }
    for k in 0..4 {
        println!("{k}: {} of {} more than 2 apart", all.iter().filter(|(_, t)| t[k].0 > 2).count(), all.len());
    }
}
