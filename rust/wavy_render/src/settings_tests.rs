//! The settings every effect has alike (wavy_core's settings.rs), as they draw:
//! keyed, they are at each frame what the same number kept still is; an effect
//! let through in part lies between what it was given and what it makes; a blur
//! goes the way it is told and is solid to its edge when it is to be.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::settings::{self, channel_curve, curve, keep, OPACITY};
use wavy_core::project::{slot, Color, Json, Layer, Scene, Wtf8};

use crate::packs::Packs;
use crate::Renderer;

const W: u32 = 160;
const H: u32 = 120;

fn packs() -> Option<Arc<Packs>> {
    let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
    let packs = Arc::new(Packs::load(&folder));
    (!packs.is_empty()).then_some(packs)
}

fn layer(kind: &str) -> Layer {
    let mut l = Layer::new();
    l.id = kind.into();
    l.kind = if kind == "fill" { "fill" } else { "shape" }.into();
    l.shape_kind = "star".into();
    l.duration = 90.0;
    l.color = Color::rgba8(240, 160, 40, 255);
    l.p[slot::POSITION_X].base = 80.0;
    l.p[slot::POSITION_Y].base = 60.0;
    l.p[slot::OUTER_RADIUS].base = 40.0;
    l.p[slot::INNER_RADIUS].base = 18.0;
    l
}

fn scene(l: Layer) -> Scene {
    Scene { width: W as i32, height: H as i32, fps: 30, frames: 90, layers: vec![Arc::new(l)], ..Scene::default() }
}

fn drawn(l: &Layer, frame: f64, packs: Option<&Arc<Packs>>) -> Pixmap {
    let mut r = Renderer::new();
    if let Some(p) = packs {
        r.set_packs(p.clone());
    }
    r.render(&scene(l.clone()), frame, W, H)
}

fn key(l: &mut Layer, id: &Wtf8, keys: &[(f64, f64)]) {
    let at = l.add_extra(id, keys[0].1);
    l.at_mut(at).expect("made").keys.edit(|list| {
        for &(t, v) in keys {
            wavy_core::keys::set(list, t, v);
        }
    });
}

/// Every setting of every effect drawn here, keyed, draws each frame what its
/// value there draws when it is kept still.
#[test]
fn a_keyed_setting_draws_what_a_still_one_does() {
    for effect in settings::EFFECTS {
        for s in settings::of(effect) {
            let mut l = layer("star");
            l.applied_effects.insert(effect, Json::Bool(true));
            if settings::strength(&l, effect).is_some() {
                settings::set_strength(&mut l, effect, 5.0);
            }
            let (from, to, still): (f64, f64, fn(f64) -> Json) = match s.kind {
                settings::Kind::Strength(_) => (2.0, 14.0, Json::Double),
                settings::Kind::Number(most, _) => (most * 0.02, most * 0.4, Json::Double),
                settings::Kind::Choice(of) => (0.0, (of.len() - 1) as f64, |v| Json::Integer(v.round() as i64)),
                settings::Kind::Switch => (0.0, 1.0, |v| Json::Bool(v >= 0.5)),
                settings::Kind::Colour => (0.0, 1.0, Json::Double),
            };
            let mut keyed = l.clone();
            if s.kind == settings::Kind::Colour {
                for k in 0..4 {
                    key(&mut keyed, &channel_curve(effect, s.id, k), &[(0.0, 1.0), (20.0, if k == 1 { 0.2 } else { 1.0 })]);
                }
            } else {
                key(&mut keyed, &curve(effect, s.id), &[(0.0, from), (20.0, to)]);
            }
            for frame in [0.0, 20.0, 40.0] {
                let mut fixed = l.clone();
                let v = if frame == 0.0 { from } else { to };
                if s.kind == settings::Kind::Colour {
                    let g = if frame == 0.0 { "ff" } else { "33" };
                    keep(&mut fixed, effect, s.id, Json::String(Wtf8::from(format!("#ff{g}ff"))));
                } else {
                    keep(&mut fixed, effect, s.id, still(v));
                }
                let (a, b) = (drawn(&keyed, frame, None), drawn(&fixed, frame, None));
                assert!(a.data() == b.data(), "{effect}/{} at {frame}", s.id);
            }
            // And it moves between them.
            if matches!(s.kind, settings::Kind::Strength(_)) {
                assert!(drawn(&keyed, 10.0, None).data() != drawn(&keyed, 0.0, None).data(), "{effect}/{}", s.id);
            }
        }
    }
}

/// Let through not at all, an effect might as well not be there; in part, each
/// pixel lies that far between what it was given and what it makes -- a pack's
/// as the program's own, and one keyed as one kept still.
#[test]
fn an_effect_is_let_through_as_far_as_its_opacity() {
    let packs = packs();
    let mut worn: Vec<(&str, Option<&Arc<Packs>>)> = vec![("Gaussian Blur", None), ("Glow", None), ("Drop Shadow", None), ("Fill", None), ("Gradient", None), ("Stroke", None)];
    if let Some(p) = &packs {
        worn.extend(["Tint", "HSL", "Twirl", "Film Grain", "Directional Blur"].map(|n| (n, Some(p))));
    }
    for (effect, packs) in worn {
        let bare = layer("star");
        let mut l = bare.clone();
        l.applied_effects.insert(effect, Json::Bool(true));
        settings::set_strength(&mut l, effect, 9.0);
        match effect {
            "Fill" => keep(&mut l, effect, "color", Json::String(Wtf8::from("#2040ff"))),
            "HSL" => keep(&mut l, effect, "hue", Json::Double(90.0)),
            _ => {}
        }
        let at = |v: f64| {
            let mut l = l.clone();
            keep(&mut l, effect, OPACITY, Json::Double(v));
            drawn(&l, 5.0, packs)
        };
        let (none, whole) = (drawn(&bare, 5.0, packs), drawn(&l, 5.0, packs));
        assert!(none.data() != whole.data(), "{effect} does nothing here");
        assert!(at(100.0).data() == whole.data(), "{effect} whole");
        let worst = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(&a, &b)| a.abs_diff(b)).max().unwrap_or(0);
        assert!(worst(&at(0.0), &none) <= 1, "{effect} not let through: {}", worst(&at(0.0), &none));
        let half = at(50.0);
        // (A fill, a gradient or a stroke drawn as part of a shape is drawn
        // over its pixels instead: its edge may differ a little.)
        let off = none.data().iter().zip(whole.data()).zip(half.data()).map(|((&a, &b), &h)| (f64::from(a) * 0.5 + f64::from(b) * 0.5 - f64::from(h)).abs()).fold(0.0, f64::max);
        assert!(off <= if matches!(effect, "Fill" | "Gradient" | "Stroke") { 40.0 } else { 2.0 }, "{effect} half: {off}");
        let mut keyed = l.clone();
        key(&mut keyed, &curve(effect, OPACITY), &[(0.0, 0.0), (5.0, 50.0), (9.0, 100.0)]);
        assert!(drawn(&keyed, 5.0, packs).data() == half.data(), "{effect} keyed");
    }
}

/// Horizontal leaves what is above and below as it was; Repeat Edge Pixels keeps
/// a picture that fills its box whole to the edge, and cut there.
#[test]
fn a_blur_goes_the_way_it_is_told() {
    let alpha = |p: &Pixmap, x: u32, y: u32| p.pixel(x, y).expect("in it").alpha();
    let mut l = layer("star");
    l.shape_kind = "rect".into();
    l.p[slot::SHAPE_WIDTH].base = 60.0;
    l.p[slot::SHAPE_HEIGHT].base = 40.0;
    l.blur = 12.0;
    let plain = drawn(&l, 0.0, None);
    assert!(alpha(&plain, 80, 37) > 0 && alpha(&plain, 47, 60) > 0);
    for (way, above, beside) in [(1, false, true), (2, true, false)] {
        let mut l = l.clone();
        keep(&mut l, "Gaussian Blur", "dimensions", Json::Integer(way));
        let p = drawn(&l, 0.0, None);
        assert_eq!((alpha(&p, 80, 37) > 0, alpha(&p, 47, 60) > 0), (above, beside), "{way}");
        assert_eq!(alpha(&p, 80, 60), 255, "the middle whole");
    }
    // A fill as large as the frame, blurred: solid at the frame's corner.
    for blur in [6.0, 90.0] {
        let mut l = layer("fill");
        l.blur = blur;
        assert!(alpha(&drawn(&l, 0.0, None), 0, 0) < 200, "it fades there without");
        keep(&mut l, "Gaussian Blur", "repeatEdge", Json::Bool(true));
        let p = drawn(&l, 0.0, None);
        let least = p.pixels().iter().map(|p| p.alpha()).min();
        assert!(least >= Some(254), "{least:?}");
        // Smaller than the frame, it is cut at its edge.
        l.p[slot::SCALE_X].base = 0.5;
        l.p[slot::SCALE_Y].base = 0.5;
        let p = drawn(&l, 0.0, None);
        assert!(alpha(&p, 80, 60) >= 254 && alpha(&p, 42, 32) >= 254, "{} {}", alpha(&p, 80, 60), alpha(&p, 42, 32));
        assert_eq!((alpha(&p, 36, 60), alpha(&p, 80, 27)), (0, 0));
    }
}
