//! Another of an effect on its layer (`settings::another`), one drawn here or anyone's: it
//! draws what the first draws, set alike; one after another they draw what each makes of
//! the other's picture; and it is keyed, kept and cut to the frame as any effect is.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::settings::{self, channel_curve, curve, keep, Kind, EFFECTS, OPACITY};
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};
use wavy_sdk::WFX_LAYER;

use crate::cut_tests::{apart, cut_and_whole, large, on_threads, PUT};
use crate::follow_tests::{keyed, kept_is_made, set, shape, sliders, wear};
use crate::packs::Packs;
use crate::raster::Rect;
use crate::{effects, own, Renderer};

const W: u32 = 200;
const H: u32 = 150;

/// The effects a layer has but one of, told by their names (`wavy_core::edit`).
const ONE_OF_A_KIND: [&str; 5] = ["Sway", "liquify", "Text Along Path", "Posterize Time", "Time Trails"];

fn drawn(l: &Layer, packs: Option<&Arc<Packs>>, frame: f64, linear_light: bool) -> Pixmap {
    let mut r = Renderer::new();
    if let Some(p) = packs {
        r.set_packs(p.clone());
    }
    let mut square = shape("square", "rect", (120.0, 90.0), 60.0, [40, 120, 230, 255]);
    square.p[slot::ROTATION].base = 20.0;
    let layers = [l.clone(), square].into_iter().map(Arc::new).collect();
    r.render(&Scene { width: W as i32, height: H as i32, fps: 30, frames: 90, linear_light, layers, ..Scene::default() }, frame, W, H)
}

fn in_order(l: &mut Layer, names: &[&str]) {
    names.iter().for_each(|name| wear(l, name));
    l.effect_order = names.iter().map(|n| Json::String(Wtf8::from(*n))).collect();
}

fn star() -> Layer {
    let mut l = shape("star", "star", (100.0, 75.0), 90.0, [240, 180, 60, 230]);
    l.p[slot::OUTER_RADIUS].base = 50.0;
    l.p[slot::INNER_RADIUS].base = 22.0;
    l
}

fn fill() -> Layer {
    let mut l = shape("fill", "rect", (100.0, 75.0), 90.0, [90, 160, 240, 255]);
    l.kind = "fill".into();
    (l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (0.6, 0.6);
    l
}

/// What a setting is tried at.
fn tried(kind: Kind) -> Vec<Json> {
    match kind {
        Kind::Strength(_) => [3.0, 14.3, 60.0].map(Json::Double).to_vec(),
        Kind::Number(_, "\u{00B0}") => [30.0, 400.0].map(Json::Double).to_vec(),
        // (A shadow falls no further than there is frame to see it on.)
        Kind::Number(most, _) => [most * 0.02, most * 0.13, most * 0.4].map(|v| Json::Double(v.min(45.0))).to_vec(),
        Kind::Choice(of) => (0..of.len() as i64).map(Json::Integer).collect(),
        Kind::Switch => [false, true].map(Json::Bool).to_vec(),
        Kind::Colour => ["#ff33cc", "#8033ccff"].map(|c| Json::String(Wtf8::from(c))).to_vec(),
    }
}

/// An effect drawn here, as a layer's first and as its second, after another one: the
/// same picture, at each of its settings, in linear light too.
#[test]
fn the_second_of_an_effect_drawn_here_draws_what_the_first_does() {
    for effect in EFFECTS {
        let before = if effect == "Gaussian Blur" { "Glow" } else { "Gaussian Blur" };
        let second = settings::kept_as(effect, 2);
        for (layer, linear) in [(star(), false), (star(), true), (fill(), false)] {
            let mut bare = layer.clone();
            settings::set_strength(&mut bare, before, 2.0);
            in_order(&mut bare, &[before]);
            let as_given = drawn(&bare, None, 0.0, linear);
            for s in settings::of(effect) {
                for value in tried(s.kind) {
                    let told = |name: &str| {
                        let mut l = bare.clone();
                        in_order(&mut l, &[before, name]);
                        for strength in settings::of(effect).iter().filter(|s| matches!(s.kind, Kind::Strength(_))) {
                            keep(&mut l, name, strength.id, Json::Double(7.0));
                        }
                        keep(&mut l, name, s.id, value.clone());
                        drawn(&l, None, 0.0, linear)
                    };
                    let (first, second) = (told(effect), told(&second));
                    let (most, _) = apart(&first, &second);
                    assert!(most <= 1, "{effect}/{} at {value:?} on a {}: {most} of 255 apart", s.id, layer.id);
                    assert!(first.data() != as_given.data() || matches!(value, Json::Double(v) if v < 0.5), "{effect}/{} at {value:?} does nothing", s.id);
                }
            }
        }
    }
}

/// Keyed, each setting is at each frame what the same value kept still is.
#[test]
fn a_keyed_second_draws_what_a_still_one_does() {
    for effect in EFFECTS {
        let second = settings::kept_as(effect, 2);
        for s in settings::of(effect) {
            let mut l = star();
            in_order(&mut l, &[&second]);
            for strength in settings::of(effect).iter().filter(|s| matches!(s.kind, Kind::Strength(_))) {
                keep(&mut l, &second, strength.id, Json::Double(5.0));
            }
            let (mut moves, mut still) = (l.clone(), l.clone());
            match s.kind {
                Kind::Colour => {
                    (0..4).for_each(|k| keyed(&mut moves, &channel_curve(&second, s.id, k).to_str(), 1.0, if k == 1 { 0.2 } else { 1.0 }));
                    keep(&mut still, &second, s.id, Json::String(Wtf8::from("#ff33ff")));
                }
                kind => {
                    let to = if matches!(kind, Kind::Strength(_)) { 16.0 } else { kind.most() * 0.5 };
                    let to = if matches!(kind, Kind::Choice(_) | Kind::Switch) { kind.most() } else { to };
                    keyed(&mut moves, &curve(&second, s.id).to_str(), 0.0, to);
                    keep(&mut still, &second, s.id, Json::Double(to));
                }
            }
            let (moves_at, still) = (|t: f64| drawn(&moves, None, t, false), drawn(&still, None, 0.0, false));
            assert!(moves_at(30.0).data() == still.data(), "{effect}/{}", s.id);
            if matches!(s.kind, Kind::Strength(_)) {
                assert!(moves_at(15.0).data() != still.data(), "{effect}/{} moves", s.id);
            }
        }
    }
}

/// A pack's effect and another of it, set and keyed alike, draw the same to the byte --
/// whoever wrote it, and of a shader as of a process.
#[test]
fn the_second_of_a_packs_effect_draws_what_the_first_does() {
    let Some(packs) = crate::cut_tests::packs() else { return };
    let effects: Vec<_> = packs.effects.iter().filter(|e| !ONE_OF_A_KIND.contains(&e.id.as_str())).cloned().collect();
    assert!(effects.len() > 200, "{} effects", effects.len());
    let wrong: Vec<String> = on_threads(&effects, |e| {
        let told = |name: &str| {
            let before = if e.id == "Directional Blur" { "Channel Blur" } else { "Directional Blur" };
            let mut l = star();
            in_order(&mut l, &[before, name]);
            set(&mut l, before, "length", 6.0);
            for (k, (id, value)) in sliders(e).into_iter().enumerate() {
                // (A wipe's first keeps them among the layer's own properties.)
                if let Some(own) = crate::packs::legacy_property(name, &id) {
                    l.p[own].base = value;
                } else if k == 0 && crate::packs::legacy_property(&e.id, &id).is_none() {
                    keyed(&mut l, &curve(name, &id).to_str(), 0.0, value * 30.0 / 21.0);
                } else {
                    set(&mut l, name, &id, value);
                }
            }
            for p in crate::packs::parameters(&e.api).iter().filter(|p| p.kind == WFX_LAYER) {
                set(&mut l, name, &crate::packs::text(p.id), 1.0);
            }
            drawn(&l, Some(&packs), 21.0, false)
        };
        let (most, _) = apart(&told(&e.id), &told(&settings::kept_as(&e.id, 2)));
        (most > 0).then(|| format!("{}: {most} of 255 apart", e.id))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where a wipe's sliders start among the layer's own properties, its second's start too.
#[test]
fn a_second_wipe_starts_where_the_first_does() {
    let Some(packs) = crate::cut_tests::packs() else { return };
    let fresh = Layer::new();
    let mut looked = 0;
    for wipe in ["Linear Wipe", "Radial Wipe"] {
        for p in crate::packs::parameters(&packs.effect(wipe).expect("a wipe").api) {
            if let Some(own) = crate::packs::legacy_property(wipe, &crate::packs::text(p.id)) {
                assert_eq!(fresh.p[own].base, f64::from(p.initial), "{wipe}");
                looked += 1;
            }
        }
    }
    assert_eq!(looked, 6);
}

/// Two of one effect in a chain, set otherwise, draw what each draws of the picture the
/// other made, in the order they run: halos, fills, grades, a blur, a shader.
#[test]
fn two_of_one_effect_run_one_after_the_other() {
    let packs = crate::cut_tests::packs();
    let none = Arc::new(Packs::default());
    let mut cases: Vec<(&str, &str, Json, Json)> = vec![
        ("Glow", "radius", Json::Double(4.0), Json::Double(17.0)),
        ("Gaussian Blur", "radius", Json::Double(9.0), Json::Double(3.0)),
        ("Drop Shadow", "softness", Json::Double(3.0), Json::Double(11.0)),
        ("Stroke", "width", Json::Double(3.0), Json::Double(9.0)),
        ("Fill", "color", Json::String(Wtf8::from("#80ff0000")), Json::String(Wtf8::from("#0040ff"))),
        ("Gradient", "amount", Json::Double(60.0), Json::Double(35.0)),
    ];
    if packs.is_some() {
        cases.push(("Tint", "amount", Json::Double(70.0), Json::Double(40.0)));
        cases.push(("Directional Blur", "length", Json::Double(20.0), Json::Double(7.0)));
        cases.push(("Turbulent Displace", "amount", Json::Double(24.0), Json::Double(11.0)));
    }
    let packs = packs.as_ref().unwrap_or(&none);
    let mut plain = Renderer::new().render(&Scene { width: W as i32, height: H as i32, fps: 30, frames: 90, layers: vec![Arc::new(star())], ..Scene::default() }, 0.0, W, H);
    // (On nothing: a frame's ground is opaque.)
    plain.pixels_mut().iter_mut().enumerate().filter(|(at, _)| !(30..170).contains(&(at % W as usize)) || !(25..125).contains(&(at / W as usize))).for_each(|(_, p)| *p = tiny_skia::PremultipliedColorU8::TRANSPARENT);
    let run = |l: Layer, picture: &Pixmap| {
        let s = Scene { fps: 30, frames: 90, layers: vec![Arc::new(l)], ..Scene::default() };
        let frames = Frames::new(&s);
        let chain = effects::Chain { packs, host: None, frames: &frames, li: 0, t: 0.0, fps: 30, linear_light: false, source_at: None, other_layer: None, follow: None, read: true, boxed: &[], soft: None };
        effects::apply(&mut picture.clone(), &s.layers[0], Rect::new(30.0, 25.0, 140.0, 100.0), 1.0, &chain).expect("it runs")
    };
    for (effect, id, one, other) in cases {
        let second = settings::kept_as(effect, 2);
        let worn = |names: &[(&str, &Json)]| {
            let mut l = Layer { id: "chain".into(), kind: "group".into(), duration: 90.0, ..Layer::new() };
            in_order(&mut l, &names.iter().map(|n| n.0).collect::<Vec<_>>());
            names.iter().for_each(|(name, value)| keep(&mut l, name, id, (*value).clone()));
            l
        };
        let alone = |value: &Json, picture: &Pixmap| run(worn(&[(effect, value)]), picture);
        for (names, by_hand) in [
            ([(effect, &one), (second.as_str(), &other)], alone(&other, &alone(&one, &plain))),
            ([(second.as_str(), &other), (effect, &one)], alone(&one, &alone(&other, &plain))),
        ] {
            let both = run(worn(&names), &plain);
            let (most, _) = apart(&both, &by_hand);
            assert!(most <= 3, "{names:?}: {most} of 255 apart");
            // (A fill leaves nothing of the colours before it.)
            assert!(effect == "Fill" || both.data() != alone(&one, &plain).data() && both.data() != alone(&other, &plain).data(), "{names:?}: both show");
        }
    }
}

/// What is kept of a layer that wears another of an effect is what would be made.
#[test]
fn a_second_is_kept_as_it_is_made() {
    let Some(packs) = crate::follow_tests::packs() else { return };
    let mut some: Vec<_> = own::seconds().collect();
    let of_packs: Vec<String> = packs.effects.iter().filter(|e| !ONE_OF_A_KIND.contains(&e.id.as_str())).step_by(23).map(|e| settings::kept_as(&e.id, 2)).collect();
    some.extend(of_packs.iter().map(|id| packs.effect(id).expect("another")));
    assert!(some.len() > 12);
    kept_is_made(&packs, &some);
}

/// An effect drawn here, as the second of its kind on a layer far larger than the frame,
/// draws of the part that shows what it draws of the whole.
#[test]
fn a_second_is_the_same_on_a_layer_cut_to_the_frame() {
    let Some(packs) = crate::cut_tests::packs() else { return };
    let effects: Vec<_> = own::seconds().collect();
    for e in &effects {
        let looked = crate::cutcheck::given_a_part(e, 24);
        assert!(looked.worst().is_none() && looked.far.is_finite(), "{}: {:?}", e.id, looked.worst().map(|w| (w.apart, w.share, w.what.clone())));
    }
    let mut cases: Vec<(Layer, &crate::cut_tests::Put)> = effects.iter().flat_map(|e| PUT.iter().map(move |put| (large(e, true), put))).collect();
    // And several of one, among others.
    for put in &PUT {
        let mut l = large(effects[1], true);
        in_order(&mut l, &["checkerboard", "Glow", "Channel Blur", "Glow#2", "Gaussian Blur#2", "Drop Shadow#3"]);
        l.glow = 9.0;
        for (name, id, value) in [("Glow#2", "radius", 24.0), ("Gaussian Blur#2", "radius", 6.0), ("Drop Shadow#3", "softness", 12.0)] {
            set(&mut l, name, id, value);
        }
        cases.push((l, put));
    }
    let looked = on_threads(&cases, |(l, put)| {
        let [(cut, part), (whole, full)] = cut_and_whole(&packs, l, put);
        (apart(&cut, &whole), part < full)
    });
    let order = |l: &Layer| l.effect_order.iter().map(|v| v.to_text().to_string()).collect::<Vec<_>>();
    let wrong: Vec<String> = cases.iter().zip(&looked).filter(|(_, ((most, _), _))| *most > 3).map(|((l, put), ((most, share), _))| format!("{:?} ({}): {most} of 255 apart, {:.2} %", order(l), put.0, share * 100.0)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(looked.iter().filter(|(_, cut)| *cut).count() * 5 > looked.len() * 2, "it is cut");
}

/// Over a part of the frame, on an Effect Layer, as the first there.
#[test]
fn a_second_on_an_effect_layer_draws_what_the_first_does() {
    for effect in EFFECTS {
        let told = |name: &str| {
            let mut under = shape("over", "rect", (90.0, 70.0), 80.0, [255, 255, 255, 255]);
            under.kind = "effect".into();
            in_order(&mut under, &[name]);
            for s in settings::of(effect).iter().filter(|s| matches!(s.kind, Kind::Strength(_))) {
                keep(&mut under, name, s.id, Json::Double(8.0));
            }
            let layers = [under, star(), fill()].into_iter().map(Arc::new).collect();
            Renderer::new().render(&Scene { width: W as i32, height: H as i32, fps: 30, frames: 90, layers, ..Scene::default() }, 0.0, W, H)
        };
        let (first, second) = (told(effect), told(&settings::kept_as(effect, 2)));
        let (most, _) = apart(&first, &second);
        assert!(most <= 1, "{effect}: {most} of 255 apart");
    }
}

/// Let through in part, or off, another is so by itself.
#[test]
fn a_second_is_let_through_and_switched_off_by_itself() {
    let mut l = star();
    in_order(&mut l, &["Glow", "Glow#2"]);
    l.glow = 4.0;
    set(&mut l, "Glow#2", "radius", 20.0);
    let mut one = l.clone();
    one.applied_effects.remove("Glow#2");
    let (one, both) = (drawn(&one, None, 0.0, false), drawn(&l, None, 0.0, false));
    assert!(apart(&one, &both).0 > 8);
    let mut off = l.clone();
    off.hidden_effects.insert("Glow#2", Json::Bool(true));
    assert!(apart(&drawn(&off, None, 0.0, false), &one).0 <= 1);
    keep(&mut l, "Glow#2", OPACITY, Json::Double(0.0));
    assert!(apart(&drawn(&l, None, 0.0, false), &one).0 <= 1);
    keep(&mut l, "Glow#2", OPACITY, Json::Double(50.0));
    let half = drawn(&l, None, 0.0, false);
    let off = one.data().iter().zip(both.data()).zip(half.data()).map(|((&a, &b), &h)| ((f64::from(a) + f64::from(b)) / 2.0 - f64::from(h)).abs()).fold(0.0, f64::max);
    assert!(off <= 2.0, "{off}");
}

/// The same another of an effect is had whoever asks, each its own; and names that are
/// no effect's are none.
#[test]
fn each_of_an_effects_kind_is_one() {
    let packs = Packs::default();
    let (second, third) = (packs.effect("Glow#2").expect("the second"), packs.effect("Glow#3").expect("the third"));
    assert!(std::ptr::eq(second, packs.effect("Glow#2").unwrap()) && second.serial != third.serial);
    assert_eq!((second.id.as_str(), second.name.as_str(), third.name.as_str()), ("Glow#2", "Glow 2", "Glow 3"));
    assert!(["Glow", "Glow#1", "Glow#100", "No Such#2"].iter().all(|name| packs.effect(name).is_none()));
}
