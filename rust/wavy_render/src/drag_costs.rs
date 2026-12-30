//! What a drag costs, step by step: a layer's value changed a little at a
//! time (not keyed: as a person drags it in the viewer, the Timeline or the
//! panel), the frame drawn again each time by one renderer, as the preview's
//! worker draws it. Measured, not asserted: `cargo test --release -p
//! wavy_render --lib drag_costs -- --ignored --nocapture`, WAVY_DRAG_PICTURE a
//! large picture (a 4K one) for the footage cases.

use std::time::Instant;

use wavy_core::project::{slot, Color, Layer, Scene};

use crate::Renderer;

fn main_of(layers: Vec<Layer>) -> Scene {
    let mut s = Scene::default();
    s.width = 1920;
    s.height = 1080;
    s.fps = 30;
    s.frames = 300;
    s.background = Color::BLACK;
    s.motion_blur = false;
    s.layers = layers.into_iter().map(std::sync::Arc::new).collect();
    s
}

fn text(scale: f64, glow: f64) -> Layer {
    let mut l = Layer::new();
    l.id = "dragged".into();
    l.kind = "text".into();
    l.name = "Title".into();
    l.text = "WAVY FLO".into();
    l.font_size = 160.0;
    l.font = "Arial".into();
    l.duration = 300.0;
    l.glow = glow;
    l.p[slot::POSITION_X].base = 960.0;
    l.p[slot::POSITION_Y].base = 540.0;
    l.p[slot::SCALE_X].base = scale;
    l.p[slot::SCALE_Y].base = scale;
    l
}

/// Each step's milliseconds as `change` makes step `k` of the layer: drawn
/// as a frame of its own, then as a drag's step (Renderer::set_dragged), and
/// what letting go costs.
fn steps(name: &str, layer: Layer, change: impl Fn(&mut Layer, usize)) {
    for dragged in [false, true] {
        let mut s = main_of(vec![layer.clone()]);
        let mut r = Renderer::new();
        // The first, with its fonts and pictures to be found, apart.
        let _ = r.render(&s, 0.0, 1920, 1080);
        let mut each = Vec::new();
        for k in 1..=30 {
            change(std::sync::Arc::make_mut(&mut s.layers[0]), k);
            let ids = if dragged { vec![s.layers[0].id.clone()] } else { Vec::new() };
            r.set_sized(ids.clone());
            r.set_dragged(ids);
            let began = Instant::now();
            let _ = r.render(&s, 0.0, 1920, 1080);
            each.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        r.set_dragged(Vec::new());
        let began = Instant::now();
        let _ = r.render(&s, 0.0, 1920, 1080);
        let let_go = began.elapsed().as_secs_f64() * 1000.0;
        each.sort_by(f64::total_cmp);
        let mean = each.iter().sum::<f64>() / each.len() as f64;
        let how = if dragged { "dragged" } else { "frames " };
        eprintln!("{name:<32} {how} | a step: mean {mean:6.1}, median {:6.1}, worst {:6.1} ms | let go {let_go:6.1} ms", each[each.len() / 2], each[each.len() - 1]);
    }
}

/// A drag's steps drawn at the steps of size keep the dragged layer's
/// picture from one to the next; let go, the frame is the one a renderer that
/// never saw the drag draws.
#[test]
fn a_drag_keeps_its_picture_and_lets_go_exactly() {
    let mut s = main_of(vec![text(3.0, 30.0)]);
    let mut r = Renderer::new();
    let _ = r.render(&s, 0.0, 480, 270);
    let id = s.layers[0].id.clone();
    let (_, made_before) = r.picture_counts();
    for k in 1..=6 {
        let v = 3.0 * (1.0 + 0.004 * f64::from(k));
        let l = std::sync::Arc::make_mut(&mut s.layers[0]);
        l.p[slot::SCALE_X].base = v;
        l.p[slot::SCALE_Y].base = v;
        r.set_dragged(vec![id.clone()]);
        r.set_sized(vec![id.clone()]);
        let _ = r.render(&s, 0.0, 480, 270);
    }
    let (_, made_during) = r.picture_counts();
    assert!(made_during - made_before <= 2, "a picture made at most once a step of size: {}", made_during - made_before);
    r.set_dragged(Vec::new());
    let let_go = r.render(&s, 0.0, 480, 270);
    let fresh = Renderer::new().render(&s, 0.0, 480, 270);
    assert!(let_go.data() == fresh.data(), "let go, the frame is drawn at its own size");
}

#[test]
#[ignore]
fn what_a_drag_costs() {
    let grow = |from: f64| move |l: &mut Layer, k: usize| {
        let v = from * (1.0 + 0.004 * k as f64);
        l.p[slot::SCALE_X].base = v;
        l.p[slot::SCALE_Y].base = v;
    };
    let slide = |l: &mut Layer, k: usize| l.p[slot::POSITION_X].base = 960.0 + 4.0 * k as f64;
    steps("text, glow, 100%, scaled", text(1.0, 40.0), grow(1.0));
    steps("text, glow, 300%, scaled", text(3.0, 40.0), grow(3.0));
    steps("text, glow, 800%, scaled", text(8.0, 40.0), grow(8.0));
    steps("text, no effect, 800%, scaled", text(8.0, 0.0), grow(8.0));
    steps("text, glow, 800%, moved", text(8.0, 40.0), slide);
    if let Some(picture) = std::env::var_os("WAVY_DRAG_PICTURE") {
        let footage = |blur: f64, glow: f64| {
            let mut l = Layer::new();
            l.id = "dragged".into();
            l.kind = "image".into();
            l.name = "Footage".into();
            l.path = picture.to_string_lossy().as_ref().into();
            l.duration = 300.0;
            l.blur = blur;
            l.glow = glow;
            l.p[slot::POSITION_X].base = 960.0;
            l.p[slot::POSITION_Y].base = 540.0;
            l.p[slot::SCALE_X].base = 0.5;
            l.p[slot::SCALE_Y].base = 0.5;
            l
        };
        steps("4K picture, blur, 50%, scaled", footage(20.0, 0.0), grow(0.5));
        steps("4K picture, blur, 50%, moved", footage(20.0, 0.0), slide);
        steps("4K picture, glow, 50%, scaled", footage(0.0, 30.0), grow(0.5));
        steps("4K picture, none, 50%, scaled", footage(0.0, 0.0), grow(0.5));
        steps("4K picture, blur, 100%, scaled", { let mut l = footage(20.0, 0.0); l.p[slot::SCALE_X].base = 1.0; l.p[slot::SCALE_Y].base = 1.0; l }, grow(1.0));
    }
}

/// Where a blurred picture's time goes: the blur alone, at the size a 4K
/// picture shown at half its size is worked at.
#[test]
#[ignore]
fn what_a_blur_costs() {
    let (w, h) = (2112, 1272);
    let mut source = tiny_skia::Pixmap::new(w, h).unwrap();
    source.fill(tiny_skia::Color::from_rgba8(40, 80, 160, 255));
    let floats = crate::effects::Floats::from_pixmap(&source);
    for radius in [10.0, 20.0, 40.0] {
        let mut times = Vec::new();
        let mut copies = Vec::new();
        let mut fresh = Vec::new();
        for _ in 0..8 {
            let began = Instant::now();
            let copy = floats.clone();
            copies.push(began.elapsed().as_secs_f64() * 1000.0);
            let began = Instant::now();
            let room = crate::effects::Floats::new(w as i32, h as i32);
            fresh.push(began.elapsed().as_secs_f64() * 1000.0);
            drop(room);
            let began = Instant::now();
            let _ = crate::effects::soften(copy, radius);
            times.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        copies.sort_by(f64::total_cmp);
        fresh.sort_by(f64::total_cmp);
        eprintln!("  a copy of the picture {:5.1} ms, a new one {:5.1} ms", copies[4], fresh[4]);
        let began = Instant::now();
        let back = crate::effects::Floats::from_pixmap(&source);
        let to_floats = began.elapsed().as_secs_f64() * 1000.0;
        let began = Instant::now();
        let _ = back.to_pixmap();
        let to_bytes = began.elapsed().as_secs_f64() * 1000.0;
        eprintln!("blur {radius:5.1} on {w}x{h}: median {:6.1} ms (best {:6.1}); to floats {to_floats:5.1} ms, back {to_bytes:5.1} ms", times[4], times[0]);
    }
}

/// What drawing only the part a zoomed-in viewer shows saves: a frame of a
/// glowing title and (WAVY_DRAG_PICTURE) a blurred 4K picture, drawn whole
/// and in parts -- a fresh renderer each time (every picture made), and one
/// that keeps its pictures, the title's scale changing a hair each frame.
#[test]
#[ignore]
fn what_a_part_costs() {
    let mut layers = vec![text(3.0, 40.0)];
    if let Some(picture) = std::env::var_os("WAVY_DRAG_PICTURE") {
        let mut l = Layer::new();
        l.id = "footage".into();
        l.kind = "image".into();
        l.path = picture.to_string_lossy().as_ref().into();
        l.duration = 300.0;
        l.blur = 20.0;
        l.p[slot::POSITION_X].base = 960.0;
        l.p[slot::POSITION_Y].base = 540.0;
        // At its own size: more than a picture kept whole may hold, so drawn
        // through one of what shows.
        l.p[slot::SCALE_X].base = 1.0;
        l.p[slot::SCALE_Y].base = 1.0;
        layers.push(l);
    }
    let s = main_of(layers);
    for (name, part) in [("whole", None), ("a quarter (zoomed in 2x)", Some([480, 270, 960, 540])), ("a sixteenth (zoomed in 4x)", Some([720, 405, 480, 270]))] {
        let draw = |r: &mut Renderer, s: &Scene| match part {
            Some(p) => r.render_region(s, 0.0, 1920, 1080, p),
            None => r.render(s, 0.0, 1920, 1080),
        };
        // The files read once; every picture made again each frame, its
        // effect a hair different (an effect keyed to change, or footage).
        let mut cold = Vec::new();
        let mut r = Renderer::new();
        let mut changing = s.clone();
        let _ = draw(&mut r, &changing);
        for k in 1..=5 {
            for l in changing.layers.iter_mut() {
                let l = std::sync::Arc::make_mut(l);
                l.glow += if l.glow > 0.0 { 0.01 } else { 0.0 };
                l.blur += if l.blur > 0.0 { 0.01 } else { 0.0 };
            }
            let _ = k;
            let began = Instant::now();
            let _ = draw(&mut r, &changing);
            cold.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        let mut r = Renderer::new();
        let mut moving = s.clone();
        let _ = draw(&mut r, &moving);
        let mut warm = Vec::new();
        for k in 1..=8 {
            let l = std::sync::Arc::make_mut(&mut moving.layers[0]);
            l.p[slot::POSITION_X].base = 960.0 + f64::from(k) * 3.0;
            let began = Instant::now();
            let _ = draw(&mut r, &moving);
            warm.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        cold.sort_by(f64::total_cmp);
        warm.sort_by(f64::total_cmp);
        eprintln!("{name:<28} every picture made again {:7.1} ms | pictures kept, title moving {:6.1} ms", cold[2], warm[4]);
    }
}

/// What each effect of a stack of them costs on one layer, made afresh each
/// frame (effects that move with time): WAVY_FLO_EFFECTS the packs' folder.
#[test]
#[ignore]
fn what_a_stack_of_effects_costs() {
    use wavy_core::project::Json;
    let Some(folder) = std::env::var_os("WAVY_FLO_EFFECTS") else { return };
    let packs = crate::packs::program_packs(Some(std::path::Path::new(&folder)));
    let stack = ["Tint", "RGB Split", "Inner Glow", "Bevel Edges", "Satin", "Light Sweep", "Noise", "Turbulent Noise", "Vignette", "Scanlines"];
    let mut l = text(1.0, 25.0);
    l.shadow = 12.0;
    l.blur = 1.5;
    for name in stack {
        l.applied_effects.insert(name, Json::Bool(true));
        l.surface_effects.insert(name, Json::Object(Default::default()));
    }
    let s = main_of(vec![l]);
    let mut r = Renderer::new();
    r.set_packs(packs);
    let began = Instant::now();
    for f in 0..20 {
        let _ = r.render(&s, f64::from(f), 1920, 1080);
    }
    eprintln!("a frame: {:.1} ms", began.elapsed().as_secs_f64() * 1000.0 / 20.0);
    let mut costs: Vec<(String, f64)> = stack.iter().chain(&["Glow", "Drop Shadow", "Gaussian Blur"]).filter_map(|n| crate::timing::cost("dragged", n).map(|c| (n.to_string(), c.usual))).collect();
    costs.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (name, ms) in costs {
        eprintln!("  {name:<16} {ms:6.2} ms");
    }
}

/// What a drag costs with each effect there is on the layer: every effect of
/// the packs (WAVY_FLO_EFFECTS their folder) at its own first settings, alone,
/// on a large picture (WAVY_DRAG_PICTURE) or a title -- the layer moved a few
/// pixels a step and let go, then one of the effect's sliders moved. As the
/// viewer does it: each step answered at once (Renderer::set_quick), what is
/// lacking made beside it. "The wait" is the longest a step took to answer;
/// what is made beside is what makes the picture exact, not what is waited
/// for. The table goes to WAVY_DRAG_TABLE too.
#[test]
#[ignore]
fn what_each_effect_costs() {
    use wavy_core::project::Json;
    let Some(folder) = std::env::var_os("WAVY_FLO_EFFECTS") else { return };
    crate::card::set_enabled(std::env::var_os("WAVY_DRAG_CARD").is_some());
    let packs = crate::packs::program_packs(Some(std::path::Path::new(&folder)));
    let only = std::env::var("WAVY_DRAG_ONLY").ok();
    let mut table = Vec::new();
    for effect in &packs.effects {
        if only.as_ref().is_some_and(|o| !o.split(',').any(|n| n == effect.id)) {
            continue;
        }
        for large in [true, false] {
            let mut l = if large {
                let Some(picture) = std::env::var_os("WAVY_DRAG_PICTURE") else { continue };
                let mut l = Layer::new();
                l.id = "dragged".into();
                l.kind = "image".into();
                l.path = picture.to_string_lossy().as_ref().into();
                l.duration = 300.0;
                l.p[slot::POSITION_X].base = 960.0;
                l.p[slot::POSITION_Y].base = 540.0;
                l
            } else {
                text(2.0, 0.0)
            };
            l.applied_effects.insert(&effect.id, Json::Bool(true));
            l.surface_effects.insert(&effect.id, Json::Object(Default::default()));
            let mut s = main_of(vec![l]);
            let kept = crate::Pictures::new();
            let [mut here, mut beside] = [(); 2].map(|_| {
                let mut r = Renderer::new();
                r.share_pictures(&kept);
                r.set_packs(packs.clone());
                r.set_interactive(true);
                r
            });
            let draw = |r: &mut Renderer, s: &Scene| {
                let began = Instant::now();
                let _ = r.render(s, 12.0, 1920, 1080);
                began.elapsed().as_secs_f64() * 1000.0
            };
            let first = draw(&mut beside, &s);
            let mut steps = Vec::new();
            let (mut made, mut making, mut blank) = (0, 0.0, 0);
            for k in 1..=12 {
                let l = std::sync::Arc::make_mut(&mut s.layers[0]);
                l.p[slot::POSITION_X].base = 960.0 + 47.3 * f64::from(k);
                l.p[slot::POSITION_Y].base = 540.0 - 9.1 * f64::from(k);
                let id = s.layers[0].id.clone();
                here.set_dragged(vec![id.clone()]);
                here.set_quick(true);
                steps.push(draw(&mut here, &s));
                blank += u32::from(here.gave_up());
                if here.lacked() || here.gave_up() {
                    beside.set_dragged(vec![id]);
                    making += draw(&mut beside, &s);
                    beside.set_dragged(Vec::new());
                    made += 1;
                }
            }
            let let_go = draw(&mut beside, &s);
            steps.sort_by(f64::total_cmp);
            table.push((effect.id.clone(), large, first, steps[6], steps[11], blank, made, making, let_go, effect.api.flags));
        }
    }
    table.sort_by(|a, b| b.4.total_cmp(&a.4));
    let mut out = String::from("effect\tlayer\tfirst frame\ta step\tthe wait\tsteps not shown\tmade beside\ttaking\tlet go, beside\tflags\n");
    for (id, large, first, step, wait, blank, made, making, let_go, flags) in &table {
        out += &format!("{id}\t{}\t{first:.1}\t{step:.1}\t{wait:.1}\t{blank}\t{made}\t{making:.1}\t{let_go:.1}\t{flags}\n", if *large { "4K" } else { "title" });
    }
    eprintln!("{out}");
    if let Some(file) = std::env::var_os("WAVY_DRAG_TABLE") {
        std::fs::write(file, out).expect("the table written");
    }
}
