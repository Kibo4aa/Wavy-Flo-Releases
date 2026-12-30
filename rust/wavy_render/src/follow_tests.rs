//! What is kept (follow.rs) is what would have been made: every effect there
//! is, its layer, its settings, the layers round it and the moment changed in
//! turn, each frame by a renderer that has kept what it could against one that
//! has kept nothing. And every effect is kept while its layer is moved: a new
//! one that is not makes a drag wait, and is told of here.

use std::sync::Arc;

use wavy_core::project::settings::OPACITY;
use wavy_core::project::{slot, Color, Json, Layer, Scene, Wtf8};
use wavy_sdk::{WFX_FLOAT, WFX_LAYER};

use crate::packs::{PackEffect, Packs};
use crate::Renderer;

/// The packs as built (sh build.sh), or None where they are not.
pub(crate) fn packs() -> Option<Arc<Packs>> {
    let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
    let packs = Arc::new(Packs::load(&folder));
    (!packs.is_empty()).then_some(packs)
}

const BEFORE: &str = "Directional Blur";
const AFTER: &str = "Tint";

pub(crate) fn shape(id: &str, kind: &str, at: (f64, f64), side: f64, colour: [u8; 4]) -> Layer {
    let mut l = Layer::new();
    l.id = id.into();
    l.name = id.into();
    l.kind = "shape".into();
    l.shape_kind = kind.into();
    l.duration = 90.0;
    l.color = Color::rgba8(colour[0], colour[1], colour[2], colour[3]);
    l.p[slot::POSITION_X].base = at.0;
    l.p[slot::POSITION_Y].base = at.1;
    l.p[slot::SHAPE_WIDTH].base = side;
    l.p[slot::SHAPE_HEIGHT].base = side;
    l
}

pub(crate) fn wear(l: &mut Layer, effect: &str) {
    l.applied_effects.insert(effect, Json::Bool(true));
    if !l.surface_effects.contains(effect) {
        l.surface_effects.insert(effect, Json::Object(Default::default()));
    }
}

pub(crate) fn set(l: &mut Layer, effect: &str, parameter: &str, value: f64) {
    let mut settings = l.surface_effects.get(effect).and_then(Json::as_object).cloned().unwrap_or_default();
    settings.insert(parameter, Json::Double(value));
    l.surface_effects.insert(effect, Json::Object(settings));
}

/// A star wearing `e` between two others and a glow, over a turning square and
/// a ground.
fn stack(e: &PackEffect) -> Scene {
    let mut star = shape("star", "star", (110.0, 80.0), 90.0, [240, 180, 60, 230]);
    star.p[slot::OUTER_RADIUS].base = 46.0;
    star.p[slot::INNER_RADIUS].base = 22.0;
    star.glow = 4.0;
    let order = [BEFORE, &e.id, AFTER, "Glow"];
    star.effect_order = order.iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    for name in &order[..3] {
        wear(&mut star, name);
    }
    set(&mut star, BEFORE, "length", 6.0);
    let mut square = shape("square", "rect", (120.0, 90.0), 60.0, [40, 120, 230, 255]);
    square.p[slot::ROTATION].base = 20.0;
    square.p[slot::SHAPE_WIDTH].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 50.0);
        wavy_core::keys::set(k, 40.0, 90.0);
    });
    let ground = shape("ground", "rect", (100.0, 75.0), 260.0, [50, 40, 70, 255]);
    let mut s = Scene { width: 200, height: 150, fps: 30, frames: 90, frame: 10.0, ..Scene::default() };
    s.layers = [star, square, ground].into_iter().map(Arc::new).collect();
    // Shown the square, where it can be shown a layer.
    let star = Arc::make_mut(&mut s.layers[0]);
    for p in crate::packs::parameters(&e.api).iter().filter(|p| p.kind == WFX_LAYER) {
        set(star, &e.id, &text(p.id), 1.0);
    }
    s
}

fn text(p: *const std::ffi::c_char) -> String {
    // SAFETY: an effect's own name for one of its parameters.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The effect's first sliders, and a value of each apart from where it stands.
pub(crate) fn sliders(e: &PackEffect) -> Vec<(String, f64)> {
    let mid = |a: f32, b: f32, share: f64| f64::from(a) + (f64::from(b) - f64::from(a)) * share;
    crate::packs::parameters(&e.api).iter().filter(|p| p.kind == WFX_FLOAT).take(2).map(|p| (text(p.id), mid(p.minimum, p.maximum, 0.37))).collect()
}

pub(crate) fn keyed(l: &mut Layer, id: &str, from: f64, to: f64) {
    let at = l.add_extra(&Wtf8::from(id), from);
    if let Some(p) = l.at_mut(at) {
        p.keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, from);
            wavy_core::keys::set(k, 30.0, to);
        });
    }
}

type Change<'a> = (&'a str, Box<dyn Fn(&mut Scene) + 'a>);

fn changes(e: &PackEffect) -> Vec<Change<'_>> {
    fn star(s: &mut Scene) -> &mut Layer {
        Arc::make_mut(&mut s.layers[0])
    }
    fn square(s: &mut Scene) -> &mut Layer {
        Arc::make_mut(&mut s.layers[1])
    }
    let mut all: Vec<Change> = vec![
        ("as it is", Box::new(|_| {})),
        ("moved", Box::new(|s| star(s).p[slot::POSITION_X].base += 13.0)),
        ("moved by part of a pixel", Box::new(|s| star(s).p[slot::POSITION_Y].base += 5.4)),
        ("the square coloured", Box::new(|s| square(s).color = Color::rgba8(30, 200, 90, 255))),
        ("the square moved", Box::new(|s| square(s).p[slot::POSITION_X].base -= 17.0)),
        ("a later frame", Box::new(|s| s.frame = 13.0)),
        ("the frame before", Box::new(|s| s.frame = 10.0)),
    ];
    for (id, value) in sliders(e) {
        let again = id.clone();
        all.push(("a slider", Box::new(move |s| set(star(s), &e.id, &id, value))));
        all.push(("the slider on", Box::new(move |s| set(star(s), &e.id, &again, value * 1.07 + 0.01))));
    }
    all.extend::<Vec<Change>>(vec![
        ("the glow", Box::new(|s| star(s).glow = 6.0)),
        ("the glow on", Box::new(|s| star(s).glow = 7.0)),
        ("the glow on again", Box::new(|s| star(s).glow = 9.0)),
        ("the blur before", Box::new(|s| set(star(s), BEFORE, "length", 9.0))),
        ("the blur before on", Box::new(|s| set(star(s), BEFORE, "length", 12.0))),
        ("the glow out", Box::new(|s| star(s).glow = 0.0)),
        ("let through in part", Box::new(|s| set(star(s), &e.id, OPACITY, 40.0))),
        ("let through less", Box::new(|s| set(star(s), &e.id, OPACITY, 30.0))),
        ("the one before keyed in how much it is let through", Box::new(|s| keyed(star(s), &format!("{BEFORE}/{OPACITY}"), 0.0, 100.0))),
        ("the glow keyed", Box::new(|s| keyed(star(s), "Glow/radius", 1.0, 20.0))),
        ("later, with keys", Box::new(|s| s.frame = 14.0)),
        ("back, with keys", Box::new(|s| s.frame = 10.0)),
        ("the keys gone", Box::new(|s| {
            let l = star(s);
            for id in l.extra_curve_ids.clone() {
                l.remove_extra(&id);
            }
        })),
        ("let through whole", Box::new(|s| set(star(s), &e.id, OPACITY, 100.0))),
        ("the one after hidden", Box::new(|s| star(s).hidden_effects.insert(AFTER, Json::Bool(true)))),
        ("shown", Box::new(|s| star(s).hidden_effects.insert(AFTER, Json::Bool(false)))),
        ("the star coloured", Box::new(|s| star(s).color = Color::rgba8(200, 60, 160, 255))),
        ("hidden", Box::new(|s| star(s).hidden_effects.insert(&e.id, Json::Bool(true)))),
        ("shown again", Box::new(|s| star(s).hidden_effects.insert(&e.id, Json::Bool(false)))),
        ("the order turned", Box::new(|s| star(s).effect_order.reverse())),
        ("the square gone", Box::new(|s| square(s).visible = false)),
    ]);
    all
}

fn differ(a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap) -> usize {
    a.pixels().iter().zip(b.pixels()).filter(|(a, b)| a != b).count()
}

pub(crate) fn kept_is_made(packs: &Arc<Packs>, effects: &[&PackEffect]) {
    let mut wrong = Vec::new();
    for e in effects {
        let mut s = stack(e);
        let mut keeps = Renderer::new();
        keeps.set_packs(packs.clone());
        keeps.set_interactive(true);
        for (what, change) in changes(e) {
            change(&mut s);
            for dragged in [false, true] {
                let ids = if dragged { vec![s.layers[0].id.clone()] } else { Vec::new() };
                keeps.set_dragged(ids.clone());
                let kept = keeps.render(&s, s.frame, 200, 150);
                let mut fresh = Renderer::new();
                fresh.set_packs(packs.clone());
                fresh.set_dragged(ids);
                let made = fresh.render(&s, s.frame, 200, 150);
                let n = differ(&kept, &made);
                if n > 0 {
                    wrong.push(format!("{} ({what}{}): {n} pixels", e.id, if dragged { ", dragged" } else { "" }));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} kept pictures are not what would be made:\n{}", wrong.len(), wrong.join("\n"));
}

/// The effects that ask for more than their picture, and one in twelve of the
/// others; all of them: `every_effect_kept_is_as_made`.
#[test]
fn effects_kept_are_as_made() {
    let Some(packs) = packs() else { return };
    let asks = |e: &PackEffect| e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES | wavy_sdk::WFX_HEARS_SOUND) != 0;
    let some: Vec<&PackEffect> = packs.effects.iter().enumerate().filter(|(i, e)| asks(e) || i % 12 == 0).map(|(_, e)| &**e).collect();
    kept_is_made(&packs, &some);
}

#[test]
#[ignore]
fn every_effect_kept_is_as_made() {
    let packs = packs().expect("the packs built (sh build.sh)");
    kept_is_made(&packs, &packs.effects.iter().map(|e| &**e).collect::<Vec<_>>());
}

/// Moved about, a layer's picture is not made again, whatever effect it wears:
/// a drag is laying the one it has. Not so only for an effect shown another
/// layer where that lies, which does change as this one moves.
#[test]
fn a_layer_moved_keeps_its_picture_whatever_it_wears() {
    let Some(packs) = packs() else { return };
    let mut again = Vec::new();
    for e in &packs.effects {
        let mut s = stack(e);
        for p in crate::packs::parameters(&e.api).iter().filter(|p| p.kind == WFX_LAYER) {
            set(Arc::make_mut(&mut s.layers[0]), &e.id, &text(p.id), -1.0);
        }
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.set_interactive(true);
        r.set_dragged(vec![s.layers[0].id.clone()]);
        let _ = r.render(&s, 10.0, 200, 150);
        let (_, made) = r.picture_counts();
        for k in 1..=4 {
            Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_X].base += 7.3 * f64::from(k);
            let _ = r.render(&s, 10.0, 200, 150);
        }
        if r.picture_counts().1 != made {
            again.push(e.id.clone());
        }
    }
    assert!(again.is_empty(), "made again as their layer moves: {again:?}");
}

/// While a film plays, the effects at the beginning of a chain that stand still are
/// run once, not at every frame for those after them that move; and what is shown is
/// what each frame makes alone, whichever effect it is that moves.
#[test]
fn a_still_beginning_is_run_once_while_the_film_plays() {
    let Some(packs) = packs() else { return };
    crate::follow::KEEP_ALL.with(|k| k.set(true));
    let (mut wrong, mut again) = (Vec::new(), Vec::new());
    let moving = packs.effects.iter().filter(|e| e.api.flags & wavy_sdk::WFX_MOVES_ALONE != 0 && e.id != BEFORE);
    let mut tried = 0;
    for e in moving.step_by(3) {
        let id = format!("plays {}", e.id);
        let mut l = shape(&id, "star", (100.0, 75.0), 90.0, [240, 180, 60, 230]);
        l.effect_order = [BEFORE, &e.id, AFTER].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
        for effect in [BEFORE, &e.id, AFTER] {
            wear(&mut l, effect);
        }
        let mut s = Scene { width: 200, height: 150, fps: 30, frames: 90, ..Scene::default() };
        s.layers = vec![Arc::new(l)];
        let mut plays = Renderer::new();
        plays.set_packs(packs.clone());
        let mut runs = 0;
        for k in 0..6 {
            let at = 10.0 + f64::from(k);
            let before = crate::timing::cost(&id, BEFORE).map_or(0, |c| c.runs);
            let shown = plays.render(&s, at, 200, 150);
            runs += crate::timing::cost(&id, BEFORE).map_or(0, |c| c.runs) - before;
            let mut alone = Renderer::new();
            alone.set_packs(packs.clone());
            let n = differ(&shown, &alone.render(&s, at, 200, 150));
            if n > 0 {
                wrong.push(format!("{} at {at}: {n} pixels", e.id));
            }
        }
        // Once for the first frame, once for the one that shows what moves -- and once
        // for what one that looks at other moments is shown of them.
        let looks = e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0;
        if runs > if looks { 3 } else { 2 } {
            again.push(format!("{} ({runs})", e.id));
        }
        tried += 1;
    }
    crate::follow::KEEP_ALL.with(|k| k.set(false));
    assert!(tried > 5, "{tried} effects that move");
    assert!(wrong.is_empty(), "not what the frame makes alone: {wrong:?}");
    assert!(again.is_empty(), "the effect before was run again: {again:?}");
}

/// An effect being changed runs from what reaches it: those before it, which
/// may be anyone's and slow, are not run again.
#[test]
fn a_slider_runs_its_effect_and_not_those_before() {
    let Some(packs) = packs() else { return };
    let mut l = shape("slid", "rect", (960.0, 540.0), 900.0, [200, 90, 40, 255]);
    l.effect_order = ["Zoom Blur", "Tint", "Glow"].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    wear(&mut l, "Zoom Blur");
    set(&mut l, "Zoom Blur", "amount", 40.0);
    l.glow = 5.0;
    let mut s = Scene { width: 1920, height: 1080, fps: 30, frames: 90, ..Scene::default() };
    s.layers = vec![Arc::new(l)];
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    r.set_interactive(true);
    let runs = || crate::timing::cost("slid", "Zoom Blur").map_or(0, |c| c.runs);
    for k in 0..6 {
        // A glow that grows: its picture would grow with it.
        Arc::make_mut(&mut s.layers[0]).glow = 5.0 + f64::from(k);
        r.set_changing(if k > 0 { vec!["slid".into()] } else { Vec::new() });
        let _ = r.render(&s, 0.0, 1920, 1080);
    }
    // Once for the first frame, once for the change that shows which effect
    // is being changed.
    assert_eq!(runs(), 2, "the effect before ran again for each step");
    // Let go, the frame is the frame.
    r.set_changing(Vec::new());
    let let_go = r.render(&s, 0.0, 1920, 1080);
    let mut fresh = Renderer::new();
    fresh.set_packs(packs.clone());
    assert_eq!(differ(&let_go, &fresh.render(&s, 0.0, 1920, 1080)), 0);
}

/// A picture to be made is not waited for in a drag: the layer is laid by its
/// last, sharp, where it is now -- and once made, by its own.
#[test]
fn a_drag_does_not_wait_for_a_picture() {
    let mut l = shape("held", "rect", (960.0, 540.0), 3000.0, [90, 160, 220, 255]);
    // (Not so much that it is drawn smaller for it: softer.rs.)
    l.blur = 17.0;
    let mut s = Scene { width: 1920, height: 1080, fps: 30, frames: 90, ..Scene::default() };
    s.layers = vec![Arc::new(l)];
    let kept = crate::Pictures::new();
    let [mut here, mut beside] = [(); 2].map(|_| {
        let mut r = Renderer::new();
        r.share_pictures(&kept);
        r.set_interactive(true);
        r
    });
    let id = s.layers[0].id.clone();
    let _ = beside.render(&s, 0.0, 1920, 1080);
    assert!(beside.drawn_in_part(&id), "a layer larger than the frame, at rest, cut to it");
    Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_X].base += 400.0;
    for r in [&mut here, &mut beside] {
        r.set_dragged(vec![id.clone()]);
    }
    here.set_quick(true);
    let first = here.render(&s, 0.0, 1920, 1080);
    assert!(here.lacked() && !here.gave_up());
    let whole = beside.render(&s, 0.0, 1920, 1080);
    // What it shows is what it will show, but for the edge come into view.
    assert_eq!(first.pixel(1200, 500), whole.pixel(1200, 500));
    here.set_quick(true);
    let then = here.render(&s, 0.0, 1920, 1080);
    assert!(!here.lacked());
    assert_eq!(differ(&then, &whole), 0);
    // And moved anywhere else, the same picture.
    for k in 1..=5 {
        Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_X].base -= 310.0 * f64::from(k);
        here.set_quick(true);
        let _ = here.render(&s, 0.0, 1920, 1080);
        assert!(!here.lacked(), "step {k}");
    }
    // A frame no longer wanted is given up.
    beside.set_stop(Some(Arc::new(true.into())));
    Arc::make_mut(&mut s.layers[0]).blur = 30.0;
    let _ = beside.render(&s, 0.0, 1920, 1080);
    assert!(beside.gave_up());
    beside.set_stop(None);
    beside.set_dragged(Vec::new());
    let done = beside.render(&s, 0.0, 1920, 1080);
    assert!(!beside.gave_up());
    assert_eq!(differ(&done, &Renderer::new().render(&s, 0.0, 1920, 1080)), 0);
}

/// A picture two renderers want at once is made by one of them, the other
/// waiting for it; so are the moments of a frame's motion blur, however many
/// threads draw them, and a frame no longer wanted is let go of.
#[test]
fn a_picture_wanted_twice_is_made_once() {
    let mut big = shape("big", "rect", (960.0, 540.0), 1500.0, [240, 180, 60, 255]);
    big.blur = 40.0;
    let mut s = Scene { width: 1920, height: 1080, fps: 30, frames: 90, ..Scene::default() };
    s.layers = vec![Arc::new(big)];
    let pictures = crate::Pictures::new();
    let draw = |s: &Scene| {
        let mut r = Renderer::new();
        r.share_pictures(&pictures);
        let p = r.render(s, 0.0, 1920, 1080);
        (p, r.picture_counts().1)
    };
    let (a, b) = std::thread::scope(|scope| {
        let one = scope.spawn(|| draw(&s));
        let two = scope.spawn(|| draw(&s));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_eq!(differ(&a.0, &b.0), 0);
    assert_eq!(a.1 + b.1, 1, "made {} and {} times", a.1, b.1);
    // No longer wanted before it began: nothing is made, and another may.
    Arc::make_mut(&mut s.layers[0]).blur = 41.0;
    let mut r = Renderer::new();
    r.share_pictures(&pictures);
    r.set_stop(Some(Arc::new(std::sync::atomic::AtomicBool::new(true))));
    let _ = r.render(&s, 0.0, 1920, 1080);
    assert!(r.gave_up() && r.picture_counts().1 == 0);
    r.set_stop(None);
    assert_eq!(differ(&r.render(&s, 0.0, 1920, 1080), &Renderer::new().render(&s, 0.0, 1920, 1080)), 0);
}

/// A drag's step with the whole frame blurred by its motion is drawn at once
/// as well: the lanes the moments are drawn on are told of it.
#[test]
fn a_blurred_drag_does_not_wait_either() {
    let mut s = Scene { width: 1280, height: 720, fps: 30, frames: 90, frame: 4.0, motion_blur: true, ..Scene::default() };
    let mut group = shape("inside", "rect", (640.0, 360.0), 700.0, [240, 180, 60, 255]);
    // (Not so much that it is drawn smaller for it, and at once: softer.rs.)
    group.blur = 14.0;
    group.motion_blur = true;
    let mut parent = Layer::new();
    parent.id = "parent".into();
    parent.kind = "empty".into();
    parent.duration = 90.0;
    parent.motion_blur = true;
    parent.p[slot::POSITION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 0.0);
        wavy_core::keys::set(k, 30.0, 900.0);
    });
    group.parent_id = parent.id.clone();
    s.layers = vec![Arc::new(parent), Arc::new(group)];
    let pictures = crate::Pictures::new();
    let mut here = Renderer::new();
    here.share_pictures(&pictures);
    here.set_interactive(true);
    let _ = here.render(&s, 4.0, 1280, 720);
    // Another blur: its picture is to be made anew.
    Arc::make_mut(&mut s.layers[1]).blur = 17.0;
    here.set_quick(true);
    let _ = here.render(&s, 4.0, 1280, 720);
    assert!(here.lacked() && !here.gave_up());
    here.set_quick(false);
    let mut fresh = Renderer::new();
    assert_eq!(differ(&here.render(&s, 4.0, 1280, 720), &fresh.render(&s, 4.0, 1280, 720)), 0);
}
