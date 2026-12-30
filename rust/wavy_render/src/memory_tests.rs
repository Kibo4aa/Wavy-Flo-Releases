//! Whether the effects keep to the memory they were given, and read of it only what they
//! wrote: what one draws is the same whatever lay there before.

use crate::cut_tests::packs;
use crate::cutcheck::{at_their_most, picture, settings_of, Dice};
use crate::packs::{default_values, parameter_floats, parameters, run_in_place, PackEffect, When};
use crate::pixels::{Format, Image};
use crate::raster::Rect;
use crate::shader_check::fingerprint;
use wavy_core::project::Layer;

/// Numbers people type. At half a turn and at a whole one a sine is a rounding away from
/// nought: neither level nor leaning.
const TYPED: [f32; 20] =
    [0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 10.0, 16.0, 25.0, 45.0, 50.0, 90.0, 100.0, 180.0, 200.0, 270.0, 360.0, 720.0];

/// And of those the turns, with the ends of most angles.
const TURNS: [f32; 2] = [90.0, 180.0];

/// The settings an effect is asked for here: at rest, at each of its choices, each number
/// by itself at both its ends and at the `TURNS`, and `throws` more. `all`: at all those
/// `TYPED`, by themselves and thrown together, and at numbers from far outside and none
/// at all, as an expression may give.
fn asked_of(e: &PackEffect, throws: usize, seed: u64, all: bool) -> Vec<(String, Vec<f32>)> {
    let mut dice = Dice(seed);
    let mut sets = settings_of(e, &mut dice, throws);
    sets.extend(at_their_most(e));
    let rest = default_values(e);
    let mut ends = Vec::new();
    let mut at = 0;
    for p in parameters(&e.api) {
        let floats = parameter_floats(p);
        for k in 0..floats {
            ends.push(if floats == 1 { (at, p.minimum, p.maximum) } else { (at + k, -250.0, 350.0) });
        }
        at += floats;
    }
    let with = |at: usize, v: f32| {
        let mut one = rest.clone();
        one[at] = v;
        (format!("number {at} at {v}"), one)
    };
    let typed: &[f32] = if all { &TYPED } else { &TURNS };
    let (mut least, mut most) = (rest.clone(), rest.clone());
    for &(at, low, high) in &ends {
        (least[at], most[at]) = (low, high);
        sets.extend([with(at, low), with(at, high)]);
        sets.extend(typed.iter().flat_map(|&v| [v, -v]).filter(|&v| v > low && v < high).map(|v| with(at, v)));
        if all {
            sets.extend([f32::NAN, f32::INFINITY, -1e30, 1e9, -high - 1.0, high * 8.0 + 3.5].map(|v| with(at, v)));
        }
    }
    for n in 0..if all { throws * 2 } else { 0 } {
        let mut one = rest.clone();
        for &(at, low, high) in &ends {
            let v = TYPED[(dice.roll() * TYPED.len() as f64) as usize] * if dice.roll() < 0.3 { -1.0 } else { 1.0 };
            if dice.roll() < 0.5 && v >= low && v <= high {
                one[at] = v;
            }
        }
        sets.push((format!("typed {n}"), one));
    }
    sets.push(("all at their least".into(), least));
    sets.push(("all at their most".into(), most));
    sets
}

/// What the `n`th of an effect's settings draws over a picture: the layer all of it, a
/// part of it, or larger.
fn drawn(e: &PackEffect, values: &[f32], given: &Image, n: usize) -> u64 {
    let (w, h) = (f64::from(given.width), f64::from(given.height));
    let b = match n % 4 {
        0 | 1 => Rect::new(0.0, 0.0, w, h),
        2 => Rect::new(w * 0.3, h * 0.2, w * 0.5, h * 0.6),
        _ => Rect::new(-13.5, -7.25, w + 30.0, h + 11.0),
    };
    let (scale, frame) = ([1.0, 0.45, 1.7][n % 3], [41.0, 0.0, 237.0, 1.0, 1290.0][n % 5]);
    let mut image = given.clone();
    run_in_place(&mut image, &Layer::default(), e, values, When { b, scale, seconds: frame / 30.0, frame });
    assert_eq!((image.width, image.height), (given.width, given.height), "{}", e.id);
    fingerprint(&image.into_format(Format::Pm8).into_format(Format::F32))
}

/// Every effect the program comes with draws the same with its memory full of noughts and
/// full of ones. (The pieces that are filled are those of 64 KB and more: the picture is
/// as large as makes a plane of one float a pixel such a piece.)
#[test]
fn no_effect_reads_what_it_did_not_write() {
    let Some(packs) = packs() else { return };
    let given = picture(151, 113).into_format(Format::Pm8);
    let lanes = std::thread::available_parallelism().map_or(4, |n| n.get());
    let all = |full_of: u8| -> Vec<Vec<(String, u64)>> {
        wavy_sdk::memory::spoil(Some(full_of));
        let lane = |k: usize| {
            let mut lines = Vec::new();
            for e in packs.effects.iter().skip(k).step_by(lanes) {
                for (n, (what, values)) in asked_of(e, 2, 20_261_225, false).iter().enumerate() {
                    lines.push((format!("{}: {what}", e.id), drawn(e, values, &given, n)));
                }
            }
            lines
        };
        std::thread::scope(|scope| (0..lanes).map(|k| scope.spawn(move || lane(k))).collect::<Vec<_>>().into_iter().map(|l| l.join().unwrap()).collect())
    };
    let (noughts, ones) = (all(0), all(0xff));
    wavy_sdk::memory::spoil(None);
    let apart: Vec<&str> = noughts.iter().flatten().zip(ones.iter().flatten()).filter(|(a, b)| a != b).map(|(a, _)| a.0.as_str()).collect();
    assert!(noughts.iter().flatten().count() > packs.effects.len() * 10);
    assert!(apart.is_empty(), "drawn by what lay in their memory: {apart:#?}");
}

/// Every pack of ours works in the memory the program lends it. One that does not asks the
/// system for every picture it works in, of every frame, and no test here sees what it does
/// with that memory: both went unseen for a pack that exported its effects by hand.
#[test]
fn every_pack_works_in_the_programs_memory() {
    let Some(packs) = packs() else { return };
    let files: std::collections::BTreeSet<_> = packs.effects.iter().map(|e| e.file.clone()).filter(|f| f.extension().is_some_and(|x| x == "wfx")).collect();
    let ours = files.iter().filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Wavy-")));
    let mut looked = 0;
    for file in ours {
        let library = crate::library::Library::open(file).expect("loaded a moment ago");
        assert!(!library.find(c"wfxMemory").is_null(), "{} has a memory of its own: export_effects! hands its effects over", file.display());
        looked += 1;
    }
    assert!(looked >= 10, "{looked} packs");
}

/// The same effects over rasters small and odd, with numbers from outside of their
/// ranges besides: for a build that watches memory (tools/uji-memori/uji.sh), a line for
/// each before it is drawn and what came of it after. `WAVY_ONLY=Twirl,Fur`: these alone;
/// `WAVY_PART=2/8`: a share of them; `WAVY_THROWS` settings thrown for each (12),
/// `WAVY_SEED` others; `WAVY_LARGE=1`: larger pictures.
#[test]
#[ignore = "run by hand"]
fn packs_keep_to_their_memory() {
    const SMALL: [(usize, usize); 19] = [
        (1, 1), (1, 2), (2, 1), (1, 40), (40, 1), (3, 3), (5, 4), (7, 9), (8, 8), (9, 17), (15, 2), (16, 31), (17, 16), (31, 33), (64, 9),
        (33, 65), (129, 70), (2, 300), (300, 3),
    ];
    const LARGE: [(usize, usize); 4] = [(331, 187), (120, 333), (257, 64), (641, 361)];
    let packs = packs().expect("WAVY_FLO_EFFECTS names their folder");
    let told = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let number = |name: &str, otherwise: u64| told(name).map_or(otherwise, |v| v.parse().expect("a number"));
    let only: Option<Vec<String>> = told("WAVY_ONLY").map(|v| v.split(',').map(|id| id.trim().to_string()).collect());
    let (part, parts) = told("WAVY_PART").and_then(|s| s.split_once('/').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()))).unwrap_or((1usize, 1usize));
    let sizes: &[(usize, usize)] = if told("WAVY_LARGE").is_some() { &LARGE } else { &SMALL };
    let pictures: Vec<Image> = sizes.iter().map(|&(w, h)| picture(w, h).into_format(Format::Pm8)).collect();
    let mut runs = 0;
    for e in packs.effects.iter().skip(part - 1).step_by(parts).filter(|e| only.as_ref().is_none_or(|only| only.contains(&e.id))) {
        let sets = asked_of(e, number("WAVY_THROWS", 12) as usize, number("WAVY_SEED", 20_261_225), true);
        for (n, (what, values)) in sets.iter().enumerate() {
            for (k, given) in pictures.iter().enumerate().filter(|(k, _)| n == 0 || (k + n) % 4 == 0) {
                println!("{} | {what} | {}x{} | {}", e.id, given.width, given.height, n + k);
                println!("    {:016x}", drawn(e, values, given, n + k));
                runs += 1;
            }
        }
    }
    println!("{runs} pictures drawn");
}
