//! A layer far larger than the frame is made only as far as it shows, and as
//! much round that as its effects read (needs.rs): each then draws what it draws
//! of the whole layer, whoever wrote it. And so is what lies beneath an
//! Effect Layer over a part of the frame given to its effects.

use std::cell::Cell;
use std::sync::Arc;

use rayon::prelude::*;
use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer, Object, Scene, Wtf8};

use crate::cutcheck::given_a_part;
use crate::follow_tests::{set, shape, wear};
use crate::packs::{PackEffect, Packs};
use crate::raster::{Rect, ALL_OF_IT, BENEATH, LARGEST, MADE, WHOLE, WHOLE_AT};
use crate::Renderer;

/// The packs of the folder WAVY_FLO_EFFECTS names, or as built (sh build.sh).
pub(crate) fn packs() -> Option<Arc<Packs>> {
    match std::env::var_os("WAVY_FLO_EFFECTS") {
        Some(folder) => Some(Arc::new(Packs::load(std::path::Path::new(&folder)))).filter(|p| !p.is_empty()),
        None => crate::follow_tests::packs(),
    }
}

/// Every effect the program comes with. (By hand: `WAVY_THROWS` more settings
/// of each, `WAVY_ONLY` those of these ids, a comma between them; a line for each
/// is printed.)
#[test]
fn every_effect_draws_of_a_part_what_it_draws_of_the_whole() {
    let Some(packs) = packs() else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(6);
    let only = std::env::var("WAVY_ONLY").ok();
    let looked: Vec<_> = packs
        .effects
        .par_iter()
        .filter(|e| only.as_ref().is_none_or(|ids| ids.split(',').any(|id| id == e.id)))
        .map(|e| {
            let began = std::time::Instant::now();
            (e.clone(), given_a_part(e, throws), began.elapsed().as_secs_f64())
        })
        .collect();
    let mut wrong = Vec::new();
    for (e, looked, seconds) in &looked {
        // One given all there is asks for it: none is so for want of a word. (An
        // older plugin has none to say it with.)
        if looked.far.is_infinite() && !crate::packs::says_what_it_reads(e) && e.legacy.is_none() {
            wrong.push(format!("{}: does not say how far from a pixel it reads (\"reads\", Effect::reads)", e.id));
        }
        let how = if looked.far.is_infinite() { "all" } else if crate::packs::takes_the_layer(e) { "layer" } else { "part" };
        println!("{:<24} {how:<5} {:>7.1} px  {:>3} looked at, {:>3} of them whole, {:>3} wrong  {seconds:.2} s", e.id, looked.far, looked.at, looked.whole, looked.wrong.len());
        if let Some(worst) = looked.worst() {
            wrong.push(format!("{}: {} of {} wrong, the worst {:.0} of 255 apart, {:.2} % of it another: {}", e.id, looked.wrong.len(), looked.at, worst.apart, worst.share * 100.0, worst.what));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// How far an effect does read where it reads further than it says: the pixels
/// of the picture round a part of it that are enough, beside those it is given.
#[test]
#[ignore = "run by hand: WAVY_ONLY an effect's id"]
fn how_far_it_does_read() {
    let (Some(packs), Ok(only)) = (packs(), std::env::var("WAVY_ONLY")) else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(12);
    let e = packs.effect(&only).expect("an effect of that id");
    for look in crate::cutcheck::looks(e, throws) {
        let needs = look.needs(e);
        let part = crate::cutcheck::part_given(&needs, look.scale, look.shown);
        let first = look.apart(e, part);
        if first.0 <= 2.5 {
            continue;
        }
        let round = |far: i32| {
            let [x, y, w, h] = look.shown;
            [(x - far).max(0), (y - far).max(0), (x + w + far).min(crate::cutcheck::WIDE as i32), (y + h + far).min(crate::cutcheck::HIGH as i32)]
        };
        let tries: Vec<String> = [0, 2, 4, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512].iter().map(|&far| format!("{far}:{:.1}", look.apart(e, round(far)).0)).collect();
        println!(
            "{} at {}, frame {}, of {:?}: given {:.1} units and {} steps ({part:?}), {:.1} apart, {:.2} %\n   {:?}\n   {}",
            look.what, look.scale, look.frame, look.shown, needs.far, needs.steps, first.0, first.1 * 100.0, look.values, tries.join(" ")
        );
    }
}

// ---- in the program's frames ------------------------------------------------

const WIDE: u32 = 320;
const HIGH: u32 = 180;

/// A layer eleven times as large as the frame, chequered, wearing `e` over that
/// at rest or, `set_so`, at other settings.
pub(crate) fn large(e: &PackEffect, set_so: bool) -> Layer {
    let mut l = shape("large", "rect", (170.0, 80.0), 0.0, [230, 120, 40, 255]);
    // (Of no whole pixels: its edges would lie just between two of the quarters of
    // one that a shape is filled by, and be rounded to either.)
    l.p[slot::SHAPE_WIDTH].base = 900.4;
    l.p[slot::SHAPE_HEIGHT].base = 699.7;
    for name in ["checkerboard", &e.id] {
        wear(&mut l, name);
    }
    l.effect_order = ["checkerboard", &e.id].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    if set_so {
        // (No length of more than 120, which are 720 next to a frame in full HD: a
        // softer shadow than any there is made not quite to its end.)
        for (id, value) in crate::follow_tests::sliders(e) {
            set(&mut l, &e.id, &id, value.clamp(-120.0, 120.0));
        }
    }
    l
}

fn keyed(l: &mut Layer, at: usize, from: f64, to: f64) {
    l.p[at].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, from);
        wavy_core::keys::set(k, 30.0, to);
    });
}

/// How it lies on the frame, and what is done with it.
pub(crate) type Put = (&'static str, fn(&mut Scene, &mut Renderer));

pub(crate) const PUT: [Put; 10] = [
    ("its middle", |_, _| {}),
    ("its corner", |s, _| {
        let l = Arc::make_mut(&mut s.layers[0]);
        (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (520.3, 410.6);
    }),
    // (More of what lies past the layer than of the layer: what an effect draws
    // there goes on past the frame, further out than there is room for.)
    ("past its side", |s, _| Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_X].base = 590.3),
    ("past its corner", |s, _| {
        let l = Arc::make_mut(&mut s.layers[0]);
        (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (-370.4, -240.7);
    }),
    ("going by", |s, _| keyed(Arc::make_mut(&mut s.layers[0]), slot::POSITION_X, 480.0, 330.0)),
    ("blurred as it goes", |s, _| {
        s.motion_blur = true;
        let l = Arc::make_mut(&mut s.layers[0]);
        l.motion_blur = true;
        keyed(l, slot::POSITION_X, 480.0, 330.0);
    }),
    ("dragged", |s, r| {
        r.set_interactive(true);
        r.set_dragged(vec![s.layers[0].id.clone()]);
    }),
    ("turned", |s, _| Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION].base = 17.0),
    ("growing", |s, _| {
        let l = Arc::make_mut(&mut s.layers[0]);
        keyed(l, slot::SCALE_X, 0.9, 1.4);
        keyed(l, slot::SCALE_Y, 0.9, 1.4);
    }),
    ("seen from aside", |s, _| {
        let l = Arc::make_mut(&mut s.layers[0]);
        l.three_d = true;
        l.p[slot::ROTATION_Y].base = 35.0;
    }),
];

/// The frame with the layer cut to what shows of it, or with `all` of it made;
/// and the pixels of the largest picture made for it.
fn in_the_frame(packs: &Arc<Packs>, l: &Layer, put: &Put, all: bool) -> (Pixmap, i64) {
    WHOLE_AT.with(|w| w.set(40_000.0));
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: false, layers: vec![Arc::new(l.clone())], ..Scene::default() };
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    r.lanes_from = f64::INFINITY;
    r.set_sample_lanes(false);
    put.1(&mut s, &mut r);
    ALL_OF_IT.with(|a| a.set(all));
    LARGEST.with(|n| n.set(0));
    let drawn = r.render(&s, 10.0, WIDE, HIGH);
    ALL_OF_IT.with(|a| a.set(false));
    WHOLE_AT.with(|w| w.set(WHOLE));
    (drawn, LARGEST.with(Cell::get))
}

/// Both.
pub(crate) fn cut_and_whole(packs: &Arc<Packs>, l: &Layer, put: &Put) -> [(Pixmap, i64); 2] {
    [false, true].map(|all| in_the_frame(packs, l, put, all))
}

/// The most a channel lies apart, and the share of the pixels that do by more
/// than 3 of 255.
pub(crate) fn apart(a: &Pixmap, b: &Pixmap) -> (u8, f64) {
    let mut most = 0;
    let mut others = 0usize;
    for (a, b) in a.data().chunks_exact(4).zip(b.data().chunks_exact(4)) {
        let d = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        most = most.max(d);
        others += usize::from(d > 3);
    }
    (most, others as f64 * 4.0 / a.data().len() as f64)
}

/// `work` done of each of `items` on threads of their own, what it gives in
/// their order. (Not rayon's: a worker of those takes up another item while it
/// waits in the middle of one, and what `cut_and_whole` sets for a thread would
/// be another's.)
pub(crate) fn on_threads<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len().max(1));
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let each: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(at) else { return mine };
                        mine.push((at, work(item)));
                    }
                })
            })
            .collect();
        each.into_iter().flat_map(|t| t.join().expect("a thread of the test")).collect()
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Every effect on a layer as the program draws it: lying still, moving, turned,
/// dragged or seen from aside, cut to what shows as one far larger is, and whole.
/// Two of those ways for each, by turns. (By hand: `WAVY_WAYS` all of them with
/// that in their names, at rest and at other settings, `WAVY_ONLY` the effect of
/// that id; a line for each is printed.)
#[test]
fn every_effect_is_the_same_on_a_layer_cut_to_the_frame() {
    let Some((all, cut)) = each_on_a_large_layer(false) else { return };
    // And it is worth it: most are made of no more than a part.
    assert!(cut * 5 > all * 2, "{cut} of {all} cut");
}

/// The same where none of them says anything of what it reads, as another's may
/// not: given all there is, the picture is right.
#[test]
fn every_effect_is_the_same_where_it_says_nothing() {
    each_on_a_large_layer(true);
}

/// Every effect -- or, of `silent` ones, those that do say something -- on such a
/// layer, cut and whole. How many looks there were, and how many of a part.
fn each_on_a_large_layer(silent: bool) -> Option<(usize, usize)> {
    let packs = packs()?;
    let only = std::env::var("WAVY_ONLY").ok();
    let ways = std::env::var("WAVY_WAYS").ok();
    let mut cases = Vec::new();
    let looked_at = |e: &PackEffect| only.as_ref().is_none_or(|id| *id == e.id) && (!silent || crate::packs::says_what_it_reads(e));
    for (n, e) in packs.effects.iter().enumerate().filter(|(_, e)| looked_at(e)) {
        for (k, put) in PUT.iter().enumerate() {
            for set_so in [false, true] {
                if ways.as_ref().map_or((n + if set_so { 3 } else { 0 }) % PUT.len() == k, |ways| put.0.contains(ways.as_str())) {
                    cases.push((e.clone(), set_so, put));
                }
            }
        }
    }
    let looked = on_threads(&cases, |(e, set_so, put)| {
        crate::packs::SILENT.with(|s| s.set(silent));
        let [(cut, part), (whole, full)] = cut_and_whole(&packs, &large(e, *set_so), put);
        let (most, share) = apart(&cut, &whole);
        println!("{most:>3} {:>6.2} %  {:<24} {} {:<20} {part} of {full}", share * 100.0, e.id, if *set_so { "set    " } else { "at rest" }, put.0);
        (most, share, part < full)
    });
    let wrong: Vec<String> = cases
        .iter()
        .zip(&looked)
        .filter(|(_, (most, ..))| *most > 3)
        .map(|((e, set_so, put), (most, share, _))| format!("{} ({}, {}): {most} of 255 apart, {:.2} % of the frame another", e.id, if *set_so { "set" } else { "at rest" }, put.0, share * 100.0))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // (Of some of them alone nothing is counted.)
    let cut = looked.iter().filter(|(.., cut)| *cut).count();
    (only.is_none() && ways.is_none()).then_some((looked.len(), cut))
}

/// Effects one after another, each reading what the one before made of the
/// layer: what they need of it adds up, and one that takes all of the layer is
/// given as much as those before it draw round that.
#[test]
fn a_chain_of_effects_is_the_same_on_a_layer_cut_to_the_frame() {
    let Some(packs) = packs() else { return };
    const CHAINS: [&[&str]; 7] = [
        &["Wave Warp", "Channel Blur", "RGB Split"],
        &["Glow", "Inner Shadow"],
        &["Glow", "Channel Blur", "Satin", "Glitch"],
        &["Drop Shadow", "Lamp Shadow", "Twirl"],
        &["longShadow", "Glass", "lensBlur"],
        &["Gaussian Blur", "neonSign", "Light Rays"],
        &["Deep Glow", "gridWarp", "Sharpen"],
    ];
    let mut cases = Vec::new();
    for chain in CHAINS {
        for name in chain.iter().filter(|n| !["Glow", "Drop Shadow", "Gaussian Blur"].contains(*n)) {
            assert!(packs.effect(name).is_some(), "{name}");
        }
        for (at, put) in PUT.iter().enumerate() {
            cases.push((chain, at % 2 == 1, put));
        }
    }
    let looked = on_threads(&cases, |(chain, set_so, put)| {
        let mut l = shape("large", "rect", (170.0, 80.0), 0.0, [230, 120, 40, 255]);
        l.p[slot::SHAPE_WIDTH].base = 900.0;
        l.p[slot::SHAPE_HEIGHT].base = 700.0;
        wear(&mut l, "checkerboard");
        for name in *chain {
            match *name {
                "Glow" => l.glow = 24.0,
                "Drop Shadow" => l.shadow = 16.0,
                "Gaussian Blur" => l.blur = 9.0,
                _ => {}
            }
            wear(&mut l, name);
            if let Some(e) = packs.effect(name).filter(|_| *set_so) {
                for (id, value) in crate::follow_tests::sliders(e) {
                    set(&mut l, name, &id, value);
                }
            }
        }
        l.effect_order = std::iter::once(&"checkerboard").chain(chain.iter()).map(|n| Json::String(Wtf8::from(*n))).collect();
        let [(cut, part), (whole, full)] = cut_and_whole(&packs, &l, put);
        let (most, share) = apart(&cut, &whole);
        println!("{most:>3} {:>6.2} %  {} {:<20} {part} of {full}  {chain:?}", share * 100.0, if *set_so { "set    " } else { "at rest" }, put.0);
        (most, share)
    });
    let wrong: Vec<String> = cases.iter().zip(&looked).filter(|(_, (most, _))| *most > 3).map(|((chain, _, put), (most, share))| format!("{chain:?} ({}): {most} of 255 apart, {:.2} % of the frame another", put.0, share * 100.0)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- an Effect Layer over a part of the frame ---------------------------------

/// Where an Effect Layer lies, and what of the frame it covers.
const OVER: [(&str, fn(&mut Layer)); 6] = [
    ("in the middle", |l| lies(l, (190.0, 95.0), (0.45, 0.5), 0.0)),
    ("past the frame's corner", |l| lies(l, (24.3, 11.6), (0.4, 0.45), 0.0)),
    ("turned", |l| lies(l, (170.0, 92.0), (0.5, 0.3), 17.0)),
    ("a strip across", |l| lies(l, (160.0, 118.0), (1.4, 0.2), 0.0)),
    ("within a mask", |l| {
        lies(l, (160.0, 90.0), (1.0, 1.0), 0.0);
        let node = |at: (f64, f64)| {
            let mut node = Object::new();
            for (key, to) in [("p", at), ("in", (0.0, 0.0)), ("out", (0.0, 0.0))] {
                node.insert(key, crate::maskshapes::pair(to));
            }
            Json::Object(node)
        };
        let mut mask = Object::new();
        mask.insert("points", Json::Array([(-71.0, -38.0), (58.0, -55.0), (83.0, 41.0), (-44.0, 57.0)].map(node).to_vec()));
        mask.insert("closed", Json::Bool(true));
        mask.insert("mode", Json::String("Add".into()));
        l.masks = vec![Json::Object(mask)];
    }),
    ("half seen", |l| {
        lies(l, (112.0, 81.0), (0.5, 0.55), 0.0);
        l.p[slot::OPACITY].base = 0.5;
    }),
];

fn lies(l: &mut Layer, at: (f64, f64), scale: (f64, f64), turned: f64) {
    for (slot, value) in [(slot::POSITION_X, at.0), (slot::POSITION_Y, at.1), (slot::SCALE_X, scale.0), (slot::SCALE_Y, scale.1), (slot::ROTATION, turned)] {
        l.p[slot].base = value;
    }
}

/// An Effect Layer that wears these, one after another, at rest or `set_so`.
fn over(packs: &Packs, names: &[&str], set_so: bool) -> Layer {
    let mut l = shape("over", "rect", (0.0, 0.0), 0.0, [0; 4]);
    l.kind = "effect".into();
    for name in names {
        wear(&mut l, name);
        for (id, value) in packs.effect(name).filter(|_| set_so).map(|e| crate::follow_tests::sliders(e)).unwrap_or_default() {
            set(&mut l, name, &id, value);
        }
    }
    l.effect_order = names.iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    l
}

/// The effect's settings on a layer that wears it: its numbers, choices and
/// switches, points and colours, as `values` has them.
fn settled(l: &mut Layer, e: &PackEffect, values: &[f32]) {
    let mut settings = l.surface_effects.get(&e.id).and_then(Json::as_object).cloned().unwrap_or_default();
    let mut at = 0;
    for p in crate::packs::parameters(&e.api) {
        let of = &values[at..at + crate::packs::parameter_floats(p)];
        at += of.len();
        let kept = match (p.kind, of) {
            (wavy_sdk::WFX_COLOR, _) => {
                let [r, g, b, a] = std::array::from_fn(|k| (of[k] * 255.0).round() as u8);
                Json::String(Wtf8::from(format!("#{a:02x}{r:02x}{g:02x}{b:02x}").as_str()))
            }
            (wavy_sdk::WFX_POINT | wavy_sdk::WFX_POINT_3D, _) => Json::Array(of.iter().map(|&v| Json::Double(f64::from(v))).collect()),
            (_, &[v]) => Json::Double(f64::from(v)),
            _ => continue,
        };
        settings.insert(crate::packs::text(p.id).as_str(), kept);
    }
    l.surface_effects.insert(&*e.id, Json::Object(settings));
}

/// The frame with that Effect Layer over a picture nowhere like itself --
/// chequers a little turned, shapes in other colours, one half clear, and all
/// clear along the frame's sides --, drawn `times` as large, its effects given what
/// they need of it or, `all`, the whole of it; and how many pixels that was.
fn over_a_picture(packs: &Arc<Packs>, over: &Layer, times: u32, all: bool) -> (Pixmap, u32) {
    let mut chequers = shape("chequers", "rect", (150.0, 80.0), 262.0, [230, 120, 40, 255]);
    chequers.p[slot::SHAPE_HEIGHT].base = 128.0;
    chequers.p[slot::ROTATION].base = 5.0;
    wear(&mut chequers, "checkerboard");
    let layers = vec![
        over.clone(),
        shape("disc", "ellipse", (108.0, 62.0), 46.0, [30, 90, 220, 255]),
        shape("square", "rect", (258.0, 47.0), 34.0, [20, 190, 90, 255]),
        shape("haze", "ellipse", (92.0, 138.0), 74.0, [240, 40, 120, 130]),
        shape("dot", "ellipse", (271.0, 137.0), 25.0, [250, 230, 60, 255]),
        chequers,
    ];
    let s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: false, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() };
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    ALL_OF_IT.with(|a| a.set(all));
    BENEATH.with(|b| b.set((0, 0)));
    let drawn = r.render(&s, 10.0, WIDE * times, HIGH * times);
    ALL_OF_IT.with(|a| a.set(false));
    let (wide, high) = BENEATH.with(Cell::get);
    assert!(wide > 0, "the Effect Layer acts on a part of the frame");
    (drawn, wide * high)
}

/// How far apart the two are, the share of the frame that is another, and
/// whether a part of the frame was enough.
fn beneath_and_all(packs: &Arc<Packs>, over: &Layer, times: u32) -> (u8, f64, bool) {
    let ((cut, part), (whole, _)) = (over_a_picture(packs, over, times, false), over_a_picture(packs, over, times, true));
    let (most, share) = apart(&cut, &whole);
    (most, share, part < WIDE * HIGH * times * times)
}

/// An Effect Layer over a part of the frame: its effects are given what lies
/// beneath that part, and as much round it as they read. Every effect, at rest and
/// at other settings, on two such layers each, by turns. (By hand: `WAVY_WAYS`
/// those with that in their names, `WAVY_ONLY` the effect of that id, `WAVY_TIMES`
/// a frame so many times as large; a line for each is printed.)
///
/// (One that goes by its layer's box, `packs::goes_by_the_box`, is given that and
/// what it draws round it, whatever more of the frame there is to be had.)
#[test]
fn an_effect_layer_over_a_part_of_the_frame_reads_what_lies_round_it() {
    let Some(packs) = packs() else { return };
    let only = std::env::var("WAVY_ONLY").ok();
    let ways = std::env::var("WAVY_WAYS").ok();
    let times = std::env::var("WAVY_TIMES").ok().and_then(|t| t.parse().ok()).unwrap_or(1);
    let mut cases = Vec::new();
    for (n, e) in packs.effects.iter().enumerate().filter(|(_, e)| only.as_ref().is_none_or(|id| *id == e.id)) {
        for (k, put) in OVER.iter().enumerate() {
            for set_so in [false, true] {
                let turn = (n + if set_so { 2 } else { 0 }) % (OVER.len() / 2) == k % (OVER.len() / 2);
                if ways.as_ref().map_or(turn, |ways| put.0.contains(ways.as_str())) {
                    cases.push((e.clone(), set_so, put));
                }
            }
        }
    }
    let boxed = crate::packs::goes_by_the_box;
    let looked = on_threads(&cases, |(e, set_so, put)| {
        let mut l = over(&packs, &[&e.id], *set_so);
        put.1(&mut l);
        let (most, share, part) = beneath_and_all(&packs, &l, times);
        println!("{most:>3} {:>6.2} %  {:<24} {} {:<24} {}{}", share * 100.0, e.id, if *set_so { "set    " } else { "at rest" }, put.0, if part { "a part" } else { "all" }, if boxed(e) { ", by its box" } else { "" });
        (most, share, part)
    });
    let told = || cases.iter().zip(&looked);
    let wrong: Vec<String> = told()
        .filter(|(_, (most, ..))| *most > 3)
        .map(|((e, set_so, put), (most, share, _))| format!("{} ({}, {}): {most} of 255 apart, {:.2} % of the frame another", e.id, if *set_so { "set" } else { "at rest" }, put.0, share * 100.0))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // And no more than they need: most are given no more than a part.
    if only.is_none() && ways.is_none() {
        let (all, part) = (told().count(), told().filter(|(_, (.., part))| *part).count());
        assert!(part * 3 > all * 2, "{part} of {all} given a part");
    }
}

/// One that takes all of its layer and moves its pixels about -- a mirror, a spin,
/// a shake -- takes them from beneath the Effect Layer round it, as far off as it
/// says (`Effect::reads_beneath`): there is no hole at its edge, and as much of the
/// frame is made for it as it takes that from. (By hand: `WAVY_THROWS` settings more
/// of each, `WAVY_ONLY` those of these ids; the worst of each is printed.)
#[test]
fn those_that_read_beneath_an_effect_layer_say_how_far() {
    let Some(packs) = packs() else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(10);
    let only = std::env::var("WAVY_ONLY").ok();
    let say: Vec<_> = packs.effects.iter().filter(|e| crate::packs::says_what_it_reads_beneath(e)).cloned().collect();
    let mut ids: Vec<&str> = say.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    let known = ["Mirror", "Shadows & Lights", "Shake", "Twister", "cornerPin", "gridWarp", "lensDirt", "lensDistortion", "oilPaint", "spherize", "spinBlur", "transform"];
    assert_eq!(ids, known);
    let told = on_threads(&say, |e| crate::cutcheck::on_an_effect_layer(e).expect("it takes all of its layer").problems);
    assert_eq!(told.concat(), Vec::<String>::new());
    let mut cases = Vec::new();
    for e in say.iter().filter(|e| only.as_ref().is_none_or(|ids| ids.split(',').any(|id| id == e.id))) {
        let sets = crate::cutcheck::settings_of(e, &mut crate::cutcheck::Dice(20_261_224), throws).into_iter().chain(crate::cutcheck::at_their_most(e));
        cases.extend(sets.filter(|(_, values)| !crate::packs::inert(e, values)).enumerate().map(|(n, set)| (e.clone(), set, &OVER[n % OVER.len()])));
    }
    let looked = on_threads(&cases, |(e, (_, values), put)| {
        let mut l = over(&packs, &[&e.id], false);
        settled(&mut l, e, values);
        put.1(&mut l);
        beneath_and_all(&packs, &l, 1)
    });
    let mut wrong = Vec::new();
    for e in &say {
        let of: Vec<_> = cases.iter().zip(&looked).filter(|((of, ..), _)| of.id == e.id).collect();
        let Some(((_, (what, values), put), (most, share, _))) = of.iter().max_by(|a, b| a.1 .1.total_cmp(&b.1 .1).then(a.1 .0.cmp(&b.1 .0))) else { continue };
        let (bad, part) = (of.iter().filter(|(_, (most, ..))| *most > 3).count(), of.iter().filter(|(_, (.., part))| *part).count());
        println!("{:<18} {:>3} looked at, {part:>3} given a part, {bad:>3} wrong, at the worst {most:>3} of 255 apart over {:>5.2} %: {what}, {}", e.id, of.len(), share * 100.0, put.0);
        if bad > 0 {
            wrong.push(format!("{}: {bad} of {} wrong, the worst {most} of 255 apart over {:.2} % of the frame: {what} ({}), {values:?}", e.id, of.len(), share * 100.0, put.0));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Among such effects one that draws along the edges of what it is given, and says so,
/// has the box as ever: a shadow within the edges lies along them, after a mirror that
/// was given half the frame too. And the others have what they read, on either side
/// of it.
#[test]
fn one_that_draws_along_the_edges_has_the_box_among_those_that_read_beneath() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    // (As one draws along the edges of what it is given, 12 pixels wide.)
    const EDGED: &str = "vec2 far = min(coord, size - coord); return min(far.x, far.y) < 12.0 ? vec4(1.0, 0.0, 1.0, 1.0) : colour;";
    let push = written_as("Push", r#", "wholeLayer": true, "readsBeneath": "param_amount""#, PUSH);
    let edged = written_as("Edged", r#", "wholeLayer": true, "alongEdges": true"#, EDGED);
    let packs = Arc::new(Packs::of(push).with(edged));
    let drawn = |names: &[&str]| {
        let mut l = over(&packs, names, false);
        // (Its box in whole pixels: 144 of them by 90, from (118, 50) on.)
        lies(&mut l, (190.0, 95.0), (0.45, 0.5), 0.0);
        over_a_picture(&packs, &l, 1, false).0.data().chunks_exact(4).map(<[u8]>::to_vec).collect::<Vec<_>>()
    };
    let (pushed, edged, chained, turned) = (drawn(&["Push"]), drawn(&["Edged"]), drawn(&["Push", "Edged"]), drawn(&["Edged", "Push"]));
    let line = vec![255, 0, 255, 255];
    // Eight pixels of the line lie within the box, four of it without.
    assert_eq!(edged.iter().filter(|p| **p == line).count(), 144 * 90 - 128 * 74);
    for (at, (chained, turned)) in chained.iter().zip(&turned).enumerate() {
        assert_eq!(chained, if edged[at] == line { &line } else { &pushed[at] }, "pixel {at}");
        // The other way about the line is pushed as well, 30 to the left (half a pixel
        // to a unit): its right side lies within the box, and right of that what lies
        // beneath past it.
        let (x, y) = (at % WIDE as usize, at / WIDE as usize);
        let within = (118..262).contains(&x) && (50..140).contains(&y);
        let from = if within { x + 30 } else { x };
        let lined = within && from < 266 && (from >= 254 || !(58..132).contains(&y));
        // (What lies beneath is seen where nothing was done to it: outside the box.)
        if lined {
            assert_eq!(turned, &line, "pixel {x}, {y}");
        } else if !(118..262).contains(&from) || !within {
            assert_eq!(turned, &edged[y * WIDE as usize + from], "pixel {x}, {y}");
        }
    }
}

/// Any other that goes by its layer's box, and says nothing of the kind, is given as
/// much round that as the one after it reads: nothing of what that brings into the
/// box, or blurs into it, comes from where it was not given anything.
#[test]
fn one_that_goes_by_the_box_makes_as_much_as_the_next_one_reads() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    const INVERTS: &str = "return vec4(1.0 - colour.rgb, colour.a);";
    let drawn = |says: &str, next: &[&str], put: fn(&mut Layer)| {
        let packs = Packs::of(written_as("Inverts", says, INVERTS));
        let packs = Arc::new(packs.with(written_as("Push", r#", "wholeLayer": true, "readsBeneath": "param_amount""#, PUSH)).with(written_as("Far", r#", "reads": "param_amount""#, PUSH)));
        let mut l = over(&packs, &[&["Inverts"], next].concat(), false);
        set(&mut l, "Stroke", "width", 50.0);
        set(&mut l, "Drop Shadow", "distance", 60.0);
        (l.blur, l.shadow) = (if next.contains(&"Gaussian Blur") { 9.0 } else { 0.0 }, if next.contains(&"Drop Shadow") { 6.0 } else { 0.0 });
        put(&mut l);
        over_a_picture(&packs, &l, 1, false).0
    };
    for next in [&["Push"][..], &["Far"], &["Push", "Far"], &["Drop Shadow"], &["Stroke"], &["Gaussian Blur", "Push"]] {
        for (name, put) in &OVER {
            // (Pixel by pixel it is given all there is of the picture there.)
            let (boxed, alone) = (drawn(r#", "wholeLayer": true"#, next, *put), drawn(r#", "reads": "0.0""#, next, *put));
            assert!(apart(&boxed, &alone).0 <= 1, "before {next:?}, {name}: {:?}", apart(&boxed, &alone));
        }
    }
}

/// The effects that draw along their layer's edges, within them.
const ALONG_EDGES: [&str; 7] = ["Bevel Edges", "Glass", "Inner Glow", "Inner Shadow", "Ragged Edges", "Satin", "chrome"];

/// One that draws within its layer's edges, along them -- a shadow, a bevel, a
/// ragged rim -- does so along the part an Effect Layer covers, whatever else that
/// wears: beside an effect that says it draws and reads far round, and changes
/// nothing, it comes out just as it does alone, after that and before it. (By hand:
/// `WAVY_THROWS` settings more of each, `WAVY_ONLY` those of these ids; a line for
/// each is printed.)
#[test]
fn one_that_draws_along_the_edges_does_so_beside_any_other() {
    let Some(packs) = packs() else { return };
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(5);
    let only = std::env::var("WAVY_ONLY").ok();
    let far = written_as("Far", r#", "reach": "param_amount", "reads": "param_amount""#, "return wavySample(coord);");
    let packs = Arc::new(packs.effects.iter().cloned().fold(Packs::of(far), Packs::with));
    let mut cases = Vec::new();
    for id in ALONG_EDGES.into_iter().filter(|id| only.as_ref().is_none_or(|ids| ids.split(',').any(|of| of == *id))) {
        let e = packs.effect(id).unwrap_or_else(|| panic!("{id}"));
        let sets = crate::cutcheck::settings_of(e, &mut crate::cutcheck::Dice(20_261_224), throws);
        cases.extend(sets.into_iter().filter(|(_, values)| !crate::packs::inert(e, values)).enumerate().map(|(n, set)| (e, set, &OVER[n % OVER.len()])));
    }
    let looked = on_threads(&cases, |(e, (_, values), put)| {
        let drawn = |names: &[&str]| {
            let mut l = over(&packs, names, false);
            settled(&mut l, e, values);
            put.1(&mut l);
            over_a_picture(&packs, &l, 1, false).0
        };
        let alone = drawn(&[&e.id]);
        [&["Far", e.id.as_str()], &[e.id.as_str(), "Far"]].map(|names| apart(&drawn(names), &alone))
    });
    let mut wrong = Vec::new();
    for id in ALONG_EDGES {
        for (k, way) in ["after another", "before another"].into_iter().enumerate() {
            let of: Vec<_> = cases.iter().zip(&looked).filter(|((e, ..), _)| e.id == id).map(|((_, (what, _), put), both)| (what, put.0, both[k])).collect();
            let Some((what, put, (most, share))) = of.iter().max_by(|a, b| a.2 .1.total_cmp(&b.2 .1)) else { continue };
            let bad = of.iter().filter(|(.., (most, _))| *most > 1).count();
            println!("{id:<13} {way:<14} {:>2} looked at, {bad:>2} another than alone, at the worst {most:>3} of 255 over {:>5.2} % of the frame: {what}, {put}", of.len(), share * 100.0);
            if bad > 0 {
                wrong.push(format!("{id} {way}: {bad} of {} another than alone, the worst {most} of 255 apart over {:.2} % of the frame: {what} ({put})", of.len(), share * 100.0));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same of the program's own: each such chain is what it is with all of the
/// frame given to those that read beneath, and a shadow within the edges is as much
/// of the picture after a mirror as it is alone.
#[test]
fn a_mixed_chain_on_an_effect_layer_is_right() {
    let Some(packs) = packs() else { return };
    let share = |with: &Layer, without: &Layer| {
        let [with, without] = [with, without].map(|l| over_a_picture(&packs, l, 2, false).0);
        apart(&with, &without).1
    };
    let mirrored = |names: &[&str]| {
        let mut l = over(&packs, names, false);
        set(&mut l, "Mirror", "x", 30.0);
        lies(&mut l, (165.0, 88.0), (0.5, 0.5), 0.0);
        l
    };
    for edge in ["Inner Shadow", "Inner Glow", "Bevel Edges", "Ragged Edges"] {
        let (alone, after) = (share(&mirrored(&[edge]), &mirrored(&["Exposure"])), share(&mirrored(&["Mirror", edge]), &mirrored(&["Mirror"])));
        println!("{edge:<14} {:.2} % of the frame alone, {:.2} % after a mirror", alone * 100.0, after * 100.0);
        assert!(alone > 0.002 && after > alone * 0.6, "{edge}: {alone} alone, {after} after a mirror");
    }
    type Wants = fn(&mut Layer);
    let chains: [(&[&str], Wants); 10] = [
        (&["Mirror", "Inner Shadow"], |l| set(l, "Mirror", "x", 30.0)),
        (&["Inner Shadow", "Mirror"], |l| set(l, "Mirror", "x", 30.0)),
        (&["Shake", "Ragged Edges"], |_| {}),
        (&["transform", "Bevel Edges", "Gaussian Blur"], |l| set(l, "transform", "rotation", 25.0)),
        (&["Gaussian Blur", "spinBlur", "Inner Glow"], |_| {}),
        (&["Twirl", "Inner Shadow"], |_| {}),
        (&["Bulge", "Card Flip", "Shake", "Pixelate"], |_| {}),
        (&["Shake", "Drop Shadow", "Glass", "lensDistortion", "Stroke"], |_| {}),
        (&["Mirror", "Glow", "Satin", "cornerPin"], |l| set(l, "Mirror", "mode", 4.0)),
        (&["spherize", "Tile Jumble", "oilPaint"], |_| {}),
    ];
    let cases: Vec<_> = chains.iter().flat_map(|(chain, wants)| OVER.iter().enumerate().map(move |(at, put)| (chain, wants, at % 2 == 1, put))).collect();
    let looked = on_threads(&cases, |(chain, wants, set_so, put)| {
        let mut l = over(&packs, chain, *set_so);
        let has = |name: &str| chain.contains(&name);
        (l.blur, l.glow, l.shadow) = (if has("Gaussian Blur") { 7.0 } else { 0.0 }, if has("Glow") { 9.0 } else { 0.0 }, if has("Drop Shadow") { 6.0 } else { 0.0 });
        wants(&mut l);
        put.1(&mut l);
        let (most, share, part) = beneath_and_all(&packs, &l, 1);
        println!("{most:>3} {:>6.2} %  {} {:<24} {:<6} {chain:?}", share * 100.0, if *set_so { "set    " } else { "at rest" }, put.0, if part { "a part" } else { "all" });
        most
    });
    let wrong: Vec<String> = cases.iter().zip(&looked).filter(|(_, most)| **most > 3).map(|((chain, _, set_so, put), most)| format!("{chain:?} ({}, {}): {most} of 255 apart", if *set_so { "set" } else { "at rest" }, put.0)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The program's own effects, and some after one another, each reading what the
/// one before made of what lies beneath.
#[test]
fn a_chain_on_an_effect_layer_reads_what_lies_round_it() {
    let Some(packs) = packs() else { return };
    type Wants = fn(&mut Layer);
    let plain: Wants = |_| {};
    let shadow: Wants = |l| {
        set(l, "Drop Shadow", "distance", 60.0);
        set(l, "Drop Shadow", "direction", 300.0);
    };
    let alone: Wants = |l| {
        set(l, "Drop Shadow", "distance", 45.0);
        let mut settings = l.surface_effects.get("Drop Shadow").and_then(Json::as_object).cloned().unwrap_or_default();
        settings.insert("shadowOnly", Json::Bool(true));
        l.surface_effects.insert("Drop Shadow", Json::Object(settings));
    };
    let wide: Wants = |l| set(l, "Stroke", "width", 50.0);
    let chains: [(&[&str], Wants); 14] = [
        (&["Gaussian Blur"], plain),
        (&["Glow"], plain),
        (&["Drop Shadow"], plain),
        (&["Drop Shadow"], shadow),
        (&["Drop Shadow"], alone),
        // (Hard: it lies further off than it is soft.)
        (&["Drop Shadow"], |l| l.shadow = 0.5),
        (&["Stroke"], wide),
        (&["Stroke"], |l| {
            set(l, "Stroke", "width", 50.0);
            set(l, "Stroke", "mode", 0.0);
        }),
        (&["Stroke"], |l| {
            set(l, "Stroke", "width", 50.0);
            set(l, "Stroke", "mode", 2.0);
        }),
        (&["Gaussian Blur", "Turbulent Displace"], plain),
        (&["Twirl", "Channel Blur"], plain),
        (&["Bulge", "Drop Shadow"], shadow),
        (&["Drop Shadow", "Glow", "Polar Coordinates"], shadow),
        (&["Wave Warp", "Turbulent Displace", "Stroke"], wide),
    ];
    let mut cases = Vec::new();
    for (chain, wants) in chains {
        for name in chain.iter().filter(|n| !["Glow", "Drop Shadow", "Gaussian Blur", "Stroke"].contains(*n)) {
            let e = packs.effect(name).unwrap_or_else(|| panic!("{name}"));
            assert!(e.api.flags & wavy_sdk::WFX_WHOLE_LAYER == 0, "{name} goes by its box");
        }
        cases.extend(OVER.iter().enumerate().map(|(at, put)| (chain, wants, at % 2 == 1, put)));
    }
    let looked = on_threads(&cases, |(chain, wants, set_so, put)| {
        let mut l = over(&packs, chain, *set_so);
        let has = |name: &str| chain.contains(&name);
        (l.blur, l.glow, l.shadow) = (if has("Gaussian Blur") { 11.0 } else { 0.0 }, if has("Glow") { 17.0 } else { 0.0 }, if has("Drop Shadow") { 9.0 } else { 0.0 });
        wants(&mut l);
        put.1(&mut l);
        let (most, share, part) = beneath_and_all(&packs, &l, 2);
        println!("{most:>3} {:>6.2} %  {} {:<24} {:<6} {chain:?}", share * 100.0, if *set_so { "set    " } else { "at rest" }, put.0, if part { "a part" } else { "all" });
        most
    });
    let wrong: Vec<String> = cases.iter().zip(&looked).filter(|(_, most)| **most > 3).map(|((chain, _, _, put), most)| format!("{chain:?} ({}): {most} of 255 apart", put.0)).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Another's effect there: given the frame where it says nothing of how far it
/// reads, that far where it does -- and so drawn otherwise where it says too little.
/// One that takes all of its layer is given the box, and what it draws round it.
#[test]
fn anothers_effect_on_an_effect_layer_reads_as_far_as_it_says() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    // (As many make a wide blur: out of a copy some times smaller, laid from the
    // corner of the picture they are given.)
    const COPY: &str = "return wavySample((floor(coord / 16.0) + 0.5) * 16.0);";
    let looked = |says: &str, does: &str| {
        let e = written(says, does);
        let packs = Arc::new(Packs::of(e.clone()));
        let seen: Vec<(u8, bool)> = OVER
            .iter()
            .map(|put| {
                let mut l = over(&packs, &[&e.id], false);
                put.1(&mut l);
                let (most, _, part) = beneath_and_all(&packs, &l, 1);
                (most, part)
            })
            .collect();
        (seen.iter().all(|(most, _)| *most <= 3), seen.iter().any(|(_, part)| *part))
    };
    assert_eq!(looked("", PUSH), (true, false));
    assert_eq!(looked(", \"reads\": \"param_amount\"", PUSH), (true, true));
    assert_eq!(looked(", \"reads\": \"param_amount * 0.25\"", PUSH), (false, true));
    assert_eq!(looked(", \"reads\": \"16\"", COPY), (true, true));
    // One that takes all of its layer, and says how far round what it is to make it
    // takes what lies beneath: the same of it.
    let beneath = |far: &str, does: &str| looked(&format!(", \"wholeLayer\": true, \"readsBeneath\": \"{far}\""), does);
    assert_eq!(beneath("WAVY_ALL", PUSH), (true, false));
    assert_eq!(beneath("param_amount", PUSH), (true, true));
    assert_eq!(beneath("param_amount * 0.25", PUSH), (false, true));
    assert_eq!(beneath("16", COPY), (true, true));
    // It is told what it is to make: twice as much as its box here, about its middle.
    const HALVED: &str = "return wavySample((coord - wavyBox.xy) * 2.0 + wavyBox.xy - wavyBox.zw * 0.5);";
    assert_eq!(beneath("max(wavyBox.z, wavyBox.w) * 0.5 + wavyBox.x", HALVED), (true, true));

    let given = |says: &str| {
        let e = written(says, PUSH);
        let mut l = over(&Packs::default(), &[&e.id], false);
        // (Its box in whole pixels: 144 of them by 90.)
        lies(&mut l, (190.0, 95.0), (0.45, 0.5), 0.0);
        over_a_picture(&Arc::new(Packs::of(e)), &l, 1, false).1
    };
    assert_eq!(given(", \"wholeLayer\": true"), (144 + 2 * 4) * (90 + 2 * 4));
    assert_eq!(given(", \"wholeLayer\": true, \"reads\": \"0\", \"reach\": \"16\""), (144 + 2 * 12) * (90 + 2 * 12));
    // As far as it says it reads, half a pixel to a unit, and, reading at all, four
    // pixels besides; from a whole number of sixteen on (100 and 32: 96 and 32).
    assert_eq!(given(", \"wholeLayer\": true, \"readsBeneath\": \"0\""), (144 + 2 * 4) * (90 + 2 * 4));
    assert_eq!(given(", \"wholeLayer\": true, \"readsBeneath\": \"20\""), (262 + 18 - 96) * (140 + 18 - 32));
    assert_eq!(given(", \"wholeLayer\": true, \"readsBeneath\": \"WAVY_ALL\""), WIDE * HIGH);
}

// ---- effects of others --------------------------------------------------------

/// A text effect of another's, what it says of itself and what it does.
fn written(says: &str, body: &str) -> Arc<PackEffect> {
    written_as("Another's", says, body)
}

fn written_as(id: &str, says: &str, body: &str) -> Arc<PackEffect> {
    let text = format!(
        "/* Wavy-Flo effect\n{{\"id\": \"{id}\", \"parameters\": [{{\"id\": \"amount\", \"min\": 0, \"max\": 200, \"default\": 60}}]{says}}}\n*/\nvec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{ {body} }}\n"
    );
    Arc::new(crate::wfxs::read_text_effect(text.as_bytes(), std::path::Path::new("anothers.wfxs")).unwrap_or_else(|e| panic!("read: {e}")))
}

/// Whether the effect comes out the same of a part as of the whole, and whether
/// a part is what it is given.
fn right_and_cut(e: &PackEffect) -> (bool, bool) {
    let looked = given_a_part(e, 12);
    assert!(looked.at > 8, "{}: {} looked at", e.id, looked.at);
    (looked.wrong.is_empty(), looked.whole * 2 < looked.at)
}

/// The program with that effect alone, and a plain layer far larger than its
/// frames that wears it (and no larger than an effect that needs all of it may be
/// given it as sharp as it shows).
fn on_a_plain_layer(e: &Arc<PackEffect>) -> (Arc<Packs>, Layer) {
    let mut l = shape("large", "rect", (170.0, 80.0), 0.0, [230, 120, 40, 255]);
    l.p[slot::SHAPE_WIDTH].base = 760.0;
    l.p[slot::SHAPE_HEIGHT].base = 580.0;
    wear(&mut l, &e.id);
    (Arc::new(Packs::of(e.clone())), l)
}

/// The same in the program's own frames, on such a layer: right, and a part of it
/// (of the clear room round it at the least, that being more than there is room
/// for).
fn right_and_cut_in_the_frame(e: &Arc<PackEffect>) -> (bool, bool) {
    let (packs, l) = on_a_plain_layer(e);
    let looked: Vec<(u8, bool)> = PUT
        .iter()
        .map(|put| {
            let [(cut, part), (whole, full)] = cut_and_whole(&packs, &l, put);
            (apart(&cut, &whole).0, part < full)
        })
        .collect();
    (looked.iter().all(|(most, _)| *most <= 3), looked.iter().any(|(_, cut)| *cut))
}

/// One that pushes the picture aside. Saying nothing, it is given all of the
/// layer; saying how far it reads, that; saying too little it draws otherwise on
/// a large layer, and the check of an effect tells its author.
#[test]
fn an_effect_that_reads_further_than_it_says_is_found() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    let mute = written("", PUSH);
    let right = written(", \"reads\": \"param_amount\"", PUSH);
    let short = written(", \"reads\": \"param_amount * 0.25\"", PUSH);
    assert_eq!((right_and_cut(&mute), right_and_cut_in_the_frame(&mute)), ((true, false), (true, false)));
    assert_eq!((right_and_cut(&right), right_and_cut_in_the_frame(&right)), ((true, true), (true, true)));
    assert_eq!((right_and_cut(&short), right_and_cut_in_the_frame(&short)), ((false, true), (false, true)));

    let said = |e: &PackEffect| crate::cutcheck::on_a_large_layer(e);
    assert!(said(&mute).problems.is_empty() && said(&mute).note.contains("does not say how far"), "{}", said(&mute).note);
    assert!(said(&right).problems.is_empty() && said(&right).note.contains("round what shows"), "{}", said(&right).note);
    assert!(matches!(&said(&short).problems[..], [one] if one.contains("reads further from a pixel than it says")), "{:?}", said(&short).problems);
}

/// The same on an Effect Layer: the check tells the author of one that takes all of
/// its layer whether it says enough of how far it takes pixels from beneath -- where
/// an effect after it takes what it makes from round the box too --, and of one that
/// says nothing, what it is given there. Any other is told nothing more.
#[test]
fn one_that_takes_more_from_beneath_than_it_says_is_found() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    // (A picture half as large: at so far from its box the half of that is added.)
    const HALVED: &str = "return wavySample((coord - wavyBox.xy) * 2.0 + wavyBox.xy - wavyBox.zw * 0.5);";
    let whole = |says: &str, body: &str| written(&format!(", \"wholeLayer\": true{says}"), body);
    let said = |e: &PackEffect| crate::cutcheck::on_an_effect_layer(e).map(|found| (found.problems, found.note));
    let right = |e: &PackEffect, notes: &str| {
        let (problems, note) = said(e).expect("it takes all of its layer");
        assert!(problems.is_empty() && note.contains(notes), "{problems:?}, {note}");
    };
    let wrong = |e: &PackEffect| {
        let (problems, _) = said(e).expect("it takes all of its layer");
        assert!(matches!(&problems[..], [one] if one.contains("takes pixels from further off than it says")), "{problems:?}");
    };
    right(&whole(", \"readsBeneath\": \"param_amount\"", PUSH), "200 px of the picture round it");
    right(&whole(", \"readsBeneath\": \"WAVY_ALL\"", PUSH), "all of the picture beneath");
    right(&whole(", \"readsBeneath\": \"max(wavyBox.z, wavyBox.w) * 0.5 + wavyBox.x\"", HALVED), "px of the picture round it");
    right(&whole("", PUSH), "given that part as its layer");
    wrong(&whole(", \"readsBeneath\": \"param_amount * 0.25\"", PUSH));
    wrong(&whole(", \"readsBeneath\": \"max(wavyBox.z, wavyBox.w) * 0.5\"", HALVED));
    assert!(said(&written(", \"reads\": \"param_amount\"", PUSH)).is_none());
}

/// And the author of one that draws along the edges of what it is given is told how to
/// say so, by its picture: nobody who does something else in the box, or draws nothing
/// there of a plain picture; and all of the program's own are right about it.
#[test]
fn one_that_draws_along_the_edges_and_does_not_say_so_is_told() {
    const EDGED: &str = "vec2 far = min(coord, size - coord); return min(far.x, far.y) < 12.0 * wavyScale ? vec4(1.0, 0.0, 1.0, 1.0) : colour;";
    let told = |says: &str, body: &str| {
        let found = crate::cutcheck::on_an_effect_layer(&written(&format!(", \"wholeLayer\": true{says}"), body)).expect("it takes all of its layer");
        assert_eq!(found.problems, Vec::<String>::new());
        (found.note.contains("alongEdges"), found.note.contains("as it says"))
    };
    assert_eq!(told("", EDGED), (true, false));
    assert_eq!(told(", \"alongEdges\": true", EDGED), (false, true));
    assert_eq!(told("", "return vec4(1.0 - colour.rgb, colour.a);"), (false, false));
    assert_eq!(told("", "return colour;"), (false, false));
    // (Only at one of its choices, not the first.)
    let at_times = format!(
        "/* Wavy-Flo effect\n{{\"id\": \"At times\", \"wholeLayer\": true, \"parameters\": [{{\"id\": \"way\", \"kind\": \"choice\", \"choices\": [\"None\", \"Edged\"], \"default\": 0}}]}}\n*/\nvec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{ if (param_way < 1) return colour; {EDGED} }}\n"
    );
    let at_times = crate::wfxs::read_text_effect(at_times.as_bytes(), std::path::Path::new("at_times.wfxs")).unwrap_or_else(|e| panic!("read: {e}"));
    assert!(crate::cutcheck::on_an_effect_layer(&at_times).is_some_and(|found| found.note.contains("alongEdges")));

    let Some(packs) = packs() else { return };
    let mut say: Vec<&str> = packs.effects.iter().filter(|e| crate::packs::draws_along_the_edges(e)).map(|e| e.id.as_str()).collect();
    say.sort_unstable();
    assert_eq!(say, ALONG_EDGES);
    // (Of a plain picture what a bend and a cloth in cards leave clear lies at its edges
    // as well: they move their pixels, along no edge.)
    let silent: Vec<_> = packs.effects.iter().filter(|e| crate::packs::goes_by_the_box(e) && !say.contains(&e.id.as_str())).cloned().collect();
    let gone = on_threads(&silent, |e| crate::cutcheck::for_the_edges_alone(e));
    let as_if: Vec<&str> = silent.iter().zip(gone).filter(|(_, gone)| *gone > 0.5).map(|(e, _)| e.id.as_str()).collect();
    assert_eq!(as_if, ["bend", "cardWave"]);
}

/// A pack's effect that paints a line along its picture's first row, and one that
/// takes the rows of any for lying end to end.
unsafe extern "C" fn lined(pixels: *mut std::ffi::c_void, width: i32, _: i32, stride: i32, _: *const f32, _: i32, _: *const wavy_sdk::Context) -> i32 {
    wavy_sdk::Pixels::new(pixels, stride).floats(0, width as usize * 4).fill(1.0);
    0
}
unsafe extern "C" fn end_to_end(pixels: *mut std::ffi::c_void, width: i32, height: i32, _: i32, v: *const f32, n: i32, context: *const wavy_sdk::Context) -> i32 {
    lined(pixels.cast::<f32>().add((width * (height - 1)) as usize * 4).cast(), width, 1, width * 16, v, n, context)
}

/// One that says that it draws along the edges of what it is given is handed that
/// where it lies in the picture, and its author told where it does not mind how far
/// apart the rows are; one that says nothing is handed it by itself, and draws right.
#[test]
fn one_that_takes_its_rows_for_lying_end_to_end_is_found() {
    static NONE: wavy_sdk::Shared<[wavy_sdk::Parameter; 0]> = wavy_sdk::Shared([]);
    let found = |process: wavy_sdk::Process, says: u32| {
        let e = wavy_sdk::Effect { process: Some(process), ..wavy_sdk::Effect::new(c"Line", c"Line", c"Another's", 4, wavy_sdk::WFX_WHOLE_LAYER | says, &NONE.0) };
        let e = crate::packs::make(&e, std::path::Path::new("line.wfx")).unwrap_or_else(|why| panic!("{why}"));
        let found = crate::cutcheck::on_an_effect_layer(&e).expect("it takes all of its layer");
        found.problems.iter().map(|problem| problem.contains("`stride`")).collect::<Vec<_>>()
    };
    for says in [0, wavy_sdk::WFX_ALONG_EDGES] {
        assert_eq!(found(lined, says), Vec::<bool>::new());
    }
    assert_eq!((found(end_to_end, 0), found(end_to_end, wavy_sdk::WFX_ALONG_EDGES)), (vec![], vec![true]));
    let Some(packs) = packs() else { return };
    let mine: Vec<_> = packs.effects.iter().filter(|e| crate::packs::takes_a_part_in_place(e)).cloned().collect();
    assert_eq!(mine.len(), ALONG_EDGES.len());
    for (e, found) in mine.iter().zip(on_threads(&mine, |e| crate::cutcheck::on_an_effect_layer(e))) {
        assert_eq!(found.map(|found| found.problems), Some(vec![]), "{}", e.id);
    }
}

/// One that lays a pattern out from the picture's corner or its size, which on a
/// large layer are not the layer's: found by its own words where it says nothing
/// of the layer's box, and given all; caught by the check where it names the box
/// and does not go by it.
#[test]
fn a_pattern_laid_from_the_pictures_corner_is_found() {
    let ramp = written("", "return vec4(vec3(coord.x / size.x), colour.a);");
    let stripes = |from: &str| written("", &format!("return vec4(vec3(step(0.5, fract((coord.x{from}) / (37.0 * wavyScale)))) * step(0.0, wavyBox.z), colour.a);"));
    assert!(ramp.by_the_picture && !stripes("").by_the_picture);
    assert_eq!((right_and_cut(&ramp), right_and_cut_in_the_frame(&ramp)), ((true, false), (true, false)));
    assert_eq!(right_and_cut(&stripes(" - wavyBox.x")), (true, true));
    assert_eq!(right_and_cut(&stripes("")), (false, true));
    assert_eq!(crate::cutcheck::on_a_large_layer(&stripes("")).problems.len(), 1);
}

/// One that takes all of its layer: given the layer's box where it says that is
/// enough, and all there is where it does not say. One that goes by the picture
/// and says the box is enough is caught.
#[test]
fn an_effect_that_takes_all_of_its_layer_is_given_it() {
    const MIRROR: &str = "return wavySample(vec2(2.0 * wavyBox.x + wavyBox.z - coord.x, coord.y));";
    const BY_SIZE: &str = "return wavySample(vec2(size.x - coord.x, coord.y));";
    let mute = written(", \"wholeLayer\": true", MIRROR);
    let told = written(", \"wholeLayer\": true, \"reads\": \"0\"", MIRROR);
    assert_eq!((right_and_cut(&mute), right_and_cut_in_the_frame(&mute).0), ((true, false), true));
    assert_eq!((right_and_cut(&told), right_and_cut_in_the_frame(&told).0), ((true, true), true));
    assert_eq!(right_and_cut(&written(", \"wholeLayer\": true", BY_SIZE)), (true, false));
    assert_eq!(right_and_cut(&written(", \"wholeLayer\": true, \"reads\": \"0\"", BY_SIZE)), (false, true));
    assert_eq!(right_and_cut(&written(", \"reads\": \"WAVY_ALL\"", BY_SIZE)), (true, false));
}

/// A pack's effect that pushes the picture aside, on the processor.
unsafe extern "C" fn pushed(pixels: *mut std::ffi::c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const wavy_sdk::Context) -> i32 {
    let Some(context) = wavy_sdk::Context::read(context) else { return 1 };
    let by = (push_reach(v, n, 1.0) * context.scale) as usize * 4;
    let rows = wavy_sdk::Pixels::new(pixels, stride);
    for y in 0..height {
        let row = rows.floats(y, width as usize * 4);
        for x in 0..row.len() {
            row[x] = row.get(x + by).copied().unwrap_or(0.0);
        }
    }
    0
}
unsafe extern "C" fn push_reach(v: *const f32, n: i32, _: f64) -> f64 {
    f64::from(wavy_sdk::value(wavy_sdk::values(v, n), 0, 60.0))
}

/// A pack made before an effect could say how far it reads, as large as its
/// description was then, is read as ever and given all of the layer; one that
/// says it is given that.
#[test]
fn a_pack_older_than_reads_is_given_all_of_the_layer() {
    static BY: wavy_sdk::Shared<[wavy_sdk::Parameter; 1]> = wavy_sdk::Shared([wavy_sdk::number(c"by", c"By", 0.0, 200.0, 60.0, 1.0, None, None)]);
    let now = wavy_sdk::Effect { process: Some(pushed), reach: Some(push_reach), ..wavy_sdk::Effect::new(c"Push", c"Push", c"Another's", 4, 0, &BY.0) }.reading(wavy_sdk::reads_like!(push_reach));
    let now = now.reading_beneath(wavy_sdk::reads_like!(push_reach));
    let before = wavy_sdk::Effect { struct_size: std::mem::offset_of!(wavy_sdk::Effect, reads) as u32, ..now };
    // (And one of the SDK in which it could say that, but not yet how far round an
    // Effect Layer.)
    let between = wavy_sdk::Effect { struct_size: std::mem::offset_of!(wavy_sdk::Effect, reads_beneath) as u32, ..now };
    let made = |e: &wavy_sdk::Effect| Arc::new(crate::packs::make(e, std::path::Path::new("push.wfx")).unwrap_or_else(|why| panic!("{why}")));
    let (now, before, between) = (made(&now), made(&before), made(&between));
    let says = |e: &PackEffect| (crate::packs::says_what_it_reads(e), crate::packs::says_what_it_reads_beneath(e));
    assert_eq!([&now, &between, &before].map(|e| says(e)), [(true, true), (true, false), (false, false)]);
    assert_eq!((right_and_cut(&now), right_and_cut_in_the_frame(&now)), ((true, true), (true, true)));
    assert_eq!((right_and_cut(&before), right_and_cut_in_the_frame(&before).0), ((true, false), true));
}

/// A pack's effect that lays a broad band round its layer, and then blurs that
/// across: what it reads out there is its own.
unsafe extern "C" fn banded(pixels: *mut std::ffi::c_void, width: i32, height: i32, stride: i32, _: *const f32, _: i32, context: *const wavy_sdk::Context) -> i32 {
    let Some(context) = wavy_sdk::Context::read(context) else { return 1 };
    let (wide, by) = (300.0 * context.scale, (40.0 * context.scale) as usize);
    let within = |at: i32, from: f64, size: f64| (from - wide..from + size + wide).contains(&(f64::from(at) + 0.5));
    let rows = wavy_sdk::Pixels::new(pixels, stride);
    for y in 0..height {
        let row = rows.floats(y, width as usize * 4);
        let mut sums = vec![0u32];
        for x in 0..width {
            let band = within(x, context.box_x, context.box_width) && within(y, context.box_y, context.box_height);
            sums.push(sums[x as usize] + u32::from(band));
        }
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let sum = sums[(x + by + 1).min(width as usize)] - sums[x.saturating_sub(by)];
            p.fill(sum as f32 / (2 * by + 1) as f32);
        }
    }
    0
}
unsafe extern "C" fn band_reach(_: *const f32, _: i32, _: f64) -> f64 {
    340.0
}
unsafe extern "C" fn band_reads(_: *const f32, _: i32, _: f64, _: *const wavy_sdk::Context) -> f64 {
    40.0
}

/// What an effect draws past its layer and reads again is there where the frame
/// ends in the midst of it, however little clear room there is to give round a
/// layer so large; to one that says how far it reads, and to one that does not.
#[test]
fn an_effect_that_reads_what_it_drew_past_the_layer_finds_it() {
    static NONE: wavy_sdk::Shared<[wavy_sdk::Parameter; 0]> = wavy_sdk::Shared([]);
    for flags in [0, wavy_sdk::WFX_WHOLE_LAYER] {
        let mute = wavy_sdk::Effect { process: Some(banded), reach: Some(band_reach), ..wavy_sdk::Effect::new(c"Band", c"Band", c"Another's", 4, flags, &NONE.0) };
        for e in [mute, mute.reading(band_reads)] {
            let e = Arc::new(crate::packs::make(&e, std::path::Path::new("band.wfx")).unwrap_or_else(|why| panic!("{why}")));
            assert_eq!(right_and_cut_in_the_frame(&e), (true, true), "flags {flags}, says {}", crate::packs::says_what_it_reads(&e));
        }
    }
}

/// An effect that draws far past its layer -- here so far that a picture of it all
/// would be of eighty million pixels -- is given no more of the clear room round
/// the layer than a picture may well have, whether it says how far it reads or
/// not; and the layer is as sharp as without it.
#[test]
fn the_clear_room_given_round_a_layer_has_a_bound() {
    const PUSH: &str = "return wavySample(coord + vec2(param_amount * wavyScale, 0.0));";
    let near = written(", \"reach\": \"param_amount\", \"reads\": \"param_amount\"", PUSH);
    for says in ["", ", \"reads\": \"3000\"", ", \"reads\": \"3000\", \"clearBeyond\": true"] {
        let far = written(&format!(", \"reach\": \"4000\"{says}"), PUSH);
        for put in &PUT {
            let drawn = |e: &Arc<PackEffect>| {
                let (packs, l) = on_a_plain_layer(e);
                in_the_frame(&packs, &l, put, false)
            };
            let ((far, pixels), (near, _)) = (drawn(&far), drawn(&near));
            // (Twice the eight, and the steps it is cut at: wide next to this small
            // frame, and wider than it of one that is dragged.)
            let frames = if put.0 == "dragged" { 64 } else { 24 };
            assert!(pixels <= i64::from(WIDE * HIGH) * frames, "{says}, {}: {pixels} pixels", put.0);
            assert!(apart(&far, &near).0 <= 3, "{says}, {}: another picture", put.0);
        }
    }
}

/// What effects need of a layer, one after another.
#[test]
fn what_a_chain_needs_adds_up() {
    use crate::needs::Needs;
    use wavy_sdk::{WFX_CLEAR_BEYOND, WFX_SEES_LAYERS, WFX_WHOLE_LAYER};
    let mut n = Needs::default();
    let (b, whole) = (Rect::new(0.0, 0.0, 1000.0, 500.0), Rect::new(-900.0, -900.0, 2800.0, 2300.0));
    assert_eq!((n.margin(2.0), n.taken(b, &whole, 2.0, 1e9), n.step(2.0)), (0.0, None, 16.0));
    for (far, drawn) in [(30.0, 0.0), (12.0, 7.0), (0.0, 90.0)] {
        n.takes(far, (drawn, 50.0), WFX_CLEAR_BEYOND);
    }
    // (Of a picture twice as fine as the layer, four of its pixels are two units;
    // half of 42 of them, 84 pixels, is less than 64.)
    assert_eq!((n.margin(2.0), n.taken(b, &whole, 2.0, 1e9), n.step(2.0)), (46.0, None, 64.0));
    // The second of them reads what the first drew 7 past the layer's box, and
    // two of its units are the four pixels: past that all is clear to them, and
    // nothing is made but what shows.
    let read = |n: &Needs, x: f64, most: f64| n.read(Rect::new(x, 100.0, 200.0, 100.0), b, &whole, 2.0, most);
    assert_eq!(read(&n, 400.0, 1e9), Rect::new(354.0, 54.0, 292.0, 192.0));
    assert_eq!(read(&n, 800.0, 1e9), Rect::new(754.0, 54.0, 255.0, 192.0));
    assert_eq!(read(&n, 1100.0, 1e9), Rect::new(1100.0, 100.0, 200.0, 100.0));
    // To one that does not say so it is given as far as it reads: what it draws
    // there itself goes on past what shows. That is, as much of it as leaves a
    // picture of so many pixels, but always what there is of the layer.
    let mut minds = n;
    minds.takes(1.0, (0.0, 0.0), 0);
    assert_eq!(read(&minds, 800.0, 1e9), Rect::new(751.0, 51.0, 298.0, 198.0));
    assert_eq!(read(&minds, 1100.0, 1e9), Rect::new(1051.0, 51.0, 298.0, 198.0));
    let some = read(&minds, 1100.0, 480.0 * 280.0);
    assert!((some.x - 1080.0).abs() < 1e-3 && (some.right() - 1320.0).abs() < 1e-3 && (some.y - 80.0).abs() < 1e-3, "{some:?}");
    assert_eq!(read(&minds, 800.0, 0.0), Rect::new(751.0, 51.0, 258.0, 198.0));
    // All of the layer, and round it what an effect before draws there; all there
    // is room for, to one that says nothing.
    let round = |n: &Needs, most: f64| n.taken(b, &whole, 1.0, most).map(|taken| -taken.x.round());
    n.takes(5.0, (18.0, 50.0), WFX_WHOLE_LAYER);
    assert_eq!((n.margin(1.0), round(&n, 1e9)), (59.0, Some(22.0)));
    n.takes(f64::INFINITY, (0.0, 0.0), WFX_CLEAR_BEYOND);
    assert_eq!((n.margin(1.0), round(&n, 1e9)), (59.0, Some(22.0)));
    n.takes(f64::INFINITY, (0.0, 0.0), 0);
    assert_eq!((n.margin(1.0), round(&n, 1e9), round(&n, 1180.0 * 680.0), round(&n, 0.0)), (59.0, Some(900.0), Some(90.0), Some(22.0)));
    // And round what shows, as far as it draws past the layer: it may read that. In
    // all no more than twice as much.
    n.takes(f64::INFINITY, (0.0, 30.0), 0);
    assert_eq!((n.margin(1.0), round(&n, 1180.0 * 680.0)), (93.0, Some(90.0)));
    let past = |most: f64| -n.read(Rect::new(-400.0, 100.0, 200.0, 100.0), b, &whole, 1.0, most).x.round();
    assert_eq!((past(1180.0 * 680.0), past(400_000.0), past(0.0)), (493.0, 449.0, 400.0));
    // One that is shown other layers takes all of its own too.
    let mut n = Needs::default();
    n.takes(7.0, (0.0, 0.0), WFX_SEES_LAYERS);
    assert_eq!((n.margin(1.0), n.all), (11.0, Some(0.0)));
    // One that takes the layer and all there is round it: as sharp as its box lets
    // it be, not the room besides.
    let mut n = Needs { far: 9000.0, steps: 1, ..Needs::default() };
    assert_eq!(n.step(1.0), 256.0);
    n.takes(f64::NAN, (18.0, 0.0), WFX_WHOLE_LAYER);
    assert_eq!((round(&n, 1180.0 * 680.0), n.all), (Some(90.0), Some(18.0)));
}

/// What an Effect Layer's effects are given of what lies beneath it: each of them
/// as far round as those after it take what it makes from, and one that goes by its
/// layer's box no less than what they all draw round that -- or, where it draws along
/// the edges of what it is given, what it draws round it itself, and no more.
#[test]
fn what_an_effect_layers_effects_are_given_adds_up() {
    use crate::needs::{beneath, Beneath};
    let says = |id: &str, says: &str| written_as(id, says, "return colour;");
    let packs = Packs::of(says("Reads 30", r#", "reads": "30.0""#))
        .with(says("Reads 10", r#", "reads": "10.0""#))
        .with(says("Alone", r#", "reads": "0.0""#))
        .with(written_as("Unsaid", "", "return wavySample(coord);"))
        .with(says("Boxed", r#", "wholeLayer": true, "reach": "10.0""#))
        .with(says("Edged", r#", "wholeLayer": true, "alongEdges": true, "reach": "10.0""#))
        // (As one that folds 60 past its box over into it takes it from there.)
        .with(says("Folds", r#", "wholeLayer": true, "readsBeneath": "max(60.0 - wavyBox.x, 0.0)""#))
        .with(says("Anywhere", r#", "wholeLayer": true, "readsBeneath": "WAVY_ALL""#));
    let given = |names: &[&str], blur: f64, draws: f64| {
        let mut l = over(&packs, names, false);
        l.blur = blur;
        if names.contains(&"Drop Shadow") {
            // One that falls 30 further than what they draw takes in.
            l.shadow = 4.0;
            set(&mut l, "Drop Shadow", "direction", 90.0);
            set(&mut l, "Drop Shadow", "distance", 37.0);
        }
        let s = Scene { width: 1920, height: 1080, fps: 30, frames: 90, layers: vec![Arc::new(l)], ..Scene::default() };
        // Two of the frame's pixels to a unit.
        let Beneath { round, boxed, step } = beneath(&s.layers[0], &packs, None, &Frames::new(&s), 0, (10.0, 30), (Rect::new(0.0, 0.0, 960.0, 540.0), Rect::new(50.0, 40.0, 100.0, 80.0)), 2.0, draws, 1000);
        // (What those that go by the box are given, in the order they are worn.)
        (round, boxed.iter().rev().map(|&(_, given)| given).collect::<Vec<_>>(), step)
    };
    let none: Vec<i64> = Vec::new();
    // What they draw round it and four pixels, at the least; four more round what is
    // read, from a whole number of so many on as no copy made for that is smaller.
    assert_eq!(given(&["Alone"], 0.0, 0.0), (4, none.clone(), 1));
    assert_eq!(given(&["Reads 30"], 0.0, 0.0), (68, none.clone(), 32));
    assert_eq!(given(&["Reads 30", "Alone", "Reads 10"], 0.0, 0.0), (92, none.clone(), 64));
    assert_eq!(given(&["Reads 30", "Gaussian Blur"], 14.0, 42.0), (152, none.clone(), 32));
    assert_eq!(given(&["Gaussian Blur"], 14.0, 42.0), (88, none.clone(), 1));
    // By the box: that, and nothing else for its sake.
    assert_eq!(given(&["Boxed"], 0.0, 10.0), (24, vec![24], 1));
    assert_eq!(given(&["Alone", "Boxed"], 0.0, 10.0), (24, vec![24], 1));
    // That still, among those that read no further than they draw.
    assert_eq!(given(&["Gaussian Blur", "Boxed"], 14.0, 52.0), (108, vec![108], 1));
    assert_eq!(given(&["Boxed", "Gaussian Blur"], 14.0, 52.0), (108, vec![108], 1));
    // Else what one before it makes is right as far as it is given that, and what it
    // makes itself as far as one after it reads.
    assert_eq!(given(&["Drop Shadow", "Boxed"], 0.0, 22.0), (150, vec![48], 1));
    assert_eq!(given(&["Boxed", "Drop Shadow"], 0.0, 22.0), (102, vec![102], 1));
    assert_eq!(given(&["Reads 30", "Boxed"], 0.0, 10.0), (92, vec![24], 32));
    assert_eq!(given(&["Boxed", "Reads 30"], 0.0, 10.0), (68, vec![68], 32));
    // One that draws along the edges is given what it is alone, among any others.
    assert_eq!(given(&["Edged"], 0.0, 10.0), (24, vec![24], 1));
    assert_eq!(given(&["Gaussian Blur", "Edged"], 14.0, 52.0), (112, vec![24], 1));
    assert_eq!(given(&["Edged", "Gaussian Blur"], 14.0, 52.0), (108, vec![24], 1));
    assert_eq!(given(&["Edged", "Reads 30"], 0.0, 10.0), (68, vec![24], 32));
    assert_eq!(given(&["Boxed", "Edged", "Reads 30"], 0.0, 10.0), (68, vec![68, 24], 32));
    // As far as one says that reads beneath, for what it is to make.
    assert_eq!(given(&["Folds"], 0.0, 0.0), (128, none.clone(), 16));
    assert_eq!(given(&["Folds", "Reads 30"], 0.0, 0.0), (128, none.clone(), 32));
    assert_eq!(given(&["Reads 30", "Folds"], 0.0, 0.0), (192, none.clone(), 32));
    assert_eq!(given(&["Folds", "Boxed"], 0.0, 10.0), (128, vec![24], 16));
    // All of the frame.
    assert_eq!(given(&["Anywhere"], 0.0, 0.0), (1004, none, 16));
    assert_eq!(given(&["Folds", "Anywhere", "Boxed"], 0.0, 10.0), (1004, vec![24], 16));
    assert_eq!(given(&["Boxed", "Edged", "Anywhere"], 0.0, 10.0), (1004, vec![1004, 24], 16));
    assert_eq!(given(&["Unsaid", "Boxed"], 0.0, 10.0), (1004, vec![24], 256));
}

/// An effect that says how far past the layer's box it draws has room enough all the way
/// along its keys: at each of them, and halfway, it draws what it draws where that is
/// simply its setting. (By hand: `WAVY_ONLY` as above; a line for each is printed.)
#[test]
fn no_effect_is_cut_off_on_the_way_from_key_to_key() {
    let Some(packs) = packs() else { return };
    let only = std::env::var("WAVY_ONLY").ok();
    let these: Vec<_> = packs.effects.iter().filter(|e| e.api.reach_with_data.is_some() && only.as_ref().is_none_or(|ids| ids.split(',').any(|id| id == e.id))).cloned().collect();
    let seen = |l: Layer, t: f64| {
        let s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: false, layers: vec![Arc::new(l)], ..Scene::default() };
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.lanes_from = f64::INFINITY;
        r.set_sample_lanes(false);
        r.render(&s, t, WIDE, HIGH)
    };
    let looked = on_threads(&these, |e| {
        let mut worst = (0u8, 0.0, String::new());
        let numbers = crate::packs::parameters(&e.api).iter().filter(|p| p.kind == wavy_sdk::WFX_FLOAT && p.maximum > p.minimum);
        for p in numbers {
            // SAFETY: a parameter's id, its pack's own.
            let id = unsafe { std::ffi::CStr::from_ptr(p.id) }.to_string_lossy().into_owned();
            let from = f64::from(p.initial);
            // The farther end of the slider from where it stands, within reason.
            let end = if f64::from(p.maximum) - from >= from - f64::from(p.minimum) { p.maximum } else { p.minimum };
            let to = f64::from(end).clamp(from - 90.0, from + 90.0);
            let mut plain = shape("small", "rect", (160.0, 90.0), 0.0, [230, 120, 40, 255]);
            (plain.p[slot::SHAPE_WIDTH].base, plain.p[slot::SHAPE_HEIGHT].base) = (60.4, 41.7);
            wear(&mut plain, &e.id);
            let mut moving = plain.clone();
            crate::follow_tests::keyed(&mut moving, &format!("{}/{id}", e.id), from, to);
            for (t, value) in [(30.0, to), (15.0, from + (to - from) * 0.5)] {
                set(&mut plain, &e.id, &id, value);
                let (most, share) = apart(&seen(moving.clone(), t), &seen(plain.clone(), t));
                if most > worst.0 {
                    worst = (most, share, format!("{id} from {from} to {to}, at {t}"));
                }
            }
        }
        worst
    });
    let mut wrong = Vec::new();
    for (e, (most, share, what)) in these.iter().zip(&looked) {
        println!("{:<24} {most:>3} of 255 apart, {:.3} %  {what}", e.id, share * 100.0);
        if *share > 0.0 {
            wrong.push(format!("{}: {most} of 255 apart, {:.3} % of the frame another: {what}", e.id, share * 100.0));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A hosted effect (an OpenFX plug-in) is given all of the layer unless its host
/// can tell how far it reads.
#[test]
fn a_hosted_effect_is_given_all_of_the_layer() {
    struct Hosted(bool);
    impl crate::host::HostEffects for Hosted {
        fn has(&self, name: &str) -> bool {
            name == "Hosted"
        }
        fn reach(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, _: (f64, f64)) -> f64 {
            9.0
        }
        fn reads(&self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, name: &str, content: (f64, f64)) -> f64 {
            if self.0 { 25.0 } else { Untold.reads(l, frames, li, t, fps, name, content) }
        }
        fn apply(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, _: &mut [u8], _: u32, _: u32, _: crate::raster::Rect, _: f64, _: &crate::host::HostRender) {}
    }
    /// One that says no more than it must.
    struct Untold;
    impl crate::host::HostEffects for Untold {
        fn has(&self, _: &str) -> bool {
            true
        }
        fn reach(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, _: (f64, f64)) -> f64 {
            0.0
        }
        fn apply(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, _: &mut [u8], _: u32, _: u32, _: crate::raster::Rect, _: f64, _: &crate::host::HostRender) {}
    }
    let mut l = shape("large", "rect", (170.0, 80.0), 900.0, [230, 120, 40, 255]);
    wear(&mut l, "Hosted");
    let s = Scene { layers: vec![Arc::new(l)], ..Scene::default() };
    let needs = |tells: bool| crate::needs::of(&s.layers[0], &Packs::default(), Some(&Hosted(tells)), &Frames::new(&s), 0, (10.0, 30), Rect::new(-450.0, -450.0, 900.0, 900.0), 0.0);
    assert_eq!((needs(false).picture, needs(false).far, needs(false).all), (true, 9.0, Some(0.0)));
    assert_eq!((needs(true).picture, needs(true).far, needs(true).all), (false, 25.0, None));
    // Beneath an Effect Layer, the frame unless it can.
    let beneath = |tells: bool| crate::needs::beneath(&s.layers[0], &Packs::default(), Some(&Hosted(tells)), &Frames::new(&s), 0, (10.0, 30), (Rect::new(0.0, 0.0, 90.0, 90.0), Rect::new(0.0, 0.0, 90.0, 90.0)), 2.0, 0.0, 1000).round;
    assert_eq!((beneath(false), beneath(true)), (1004, 58));
}

/// A pack's effect that draws a disc by itself, whatever it is given, or cuts the layer
/// to it: at three tenths across the layer's box, a tenth of its width large.
unsafe extern "C" fn disc(pixels: *mut std::ffi::c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const wavy_sdk::Context) -> i32 {
    let Some(c) = wavy_sdk::Context::read(context) else { return 1 };
    let (x0, y0, r) = the_disc(&c);
    let cuts = wavy_sdk::value(wavy_sdk::values(v, n), 0, 0.0) > 0.5;
    let rows = wavy_sdk::Pixels::new(pixels, stride);
    for y in 0..height {
        for (x, p) in rows.floats(y, width as usize * 4).chunks_exact_mut(4).enumerate() {
            let within = (r + 0.5 - (x as f64 + 0.5 - x0).hypot(f64::from(y) + 0.5 - y0)).clamp(0.0, 1.0) as f32;
            let of = if cuts { [p[0], p[1], p[2], p[3]] } else { [0.9, 0.5, 0.1, 1.0] };
            p.copy_from_slice(&of.map(|c| c * within));
        }
    }
    0
}
fn the_disc(c: &wavy_sdk::Context) -> (f64, f64, f64) {
    (c.box_x + 0.3 * c.box_width, c.box_y + 0.4 * c.box_height, 0.1 * c.box_width)
}
/// Where it lies; and as told by one that takes it for smaller than it is.
unsafe extern "C" fn the_disc_lies(v: *const f32, n: i32, context: *const wavy_sdk::Context, out: *mut f64) -> i32 {
    let Some(c) = wavy_sdk::Context::read(context) else { return wavy_sdk::LIES_ANYWHERE };
    let (x, y, r) = the_disc(&c);
    let r = r + 1.0;
    std::slice::from_raw_parts_mut(out, 4).copy_from_slice(&[x - r, y - r, x + r, y + r]);
    if wavy_sdk::value(wavy_sdk::values(v, n), 0, 0.0) > 0.5 { wavy_sdk::LIES_AS_CUT } else { wavy_sdk::LIES_BY_ITSELF }
}
unsafe extern "C" fn it_lies_closer(v: *const f32, n: i32, context: *const wavy_sdk::Context, out: *mut f64) -> i32 {
    let how = the_disc_lies(v, n, context, out);
    *out += 12.0;
    how
}
unsafe extern "C" fn it_never_looks(v: *const f32, n: i32, context: *const wavy_sdk::Context, out: *mut f64) -> i32 {
    the_disc_lies(v, n, context, out);
    wavy_sdk::LIES_BY_ITSELF
}

/// A layer's picture is made no larger than the box all lies in that its effect leaves,
/// where that tells it: the same frame, still, turning, blurred and from aside; and as
/// large as ever where another effect follows, or comes before one that cuts the layer.
/// The check of an effect finds one that tells of too small a box, and one that says it
/// never looks at the picture and does.
#[test]
fn a_picture_is_no_larger_than_what_lies_in_it() {
    static CUTS: wavy_sdk::Shared<[wavy_sdk::Parameter; 1]> = wavy_sdk::Shared([wavy_sdk::toggle(c"cuts", c"Cuts", false, None)]);
    let whole = wavy_sdk::WFX_WHOLE_LAYER | wavy_sdk::WFX_PREMULTIPLIED;
    let mute = wavy_sdk::Effect { process: Some(disc), ..wavy_sdk::Effect::new(c"Disc", c"Disc", c"Another's", 4, whole, &CUTS.0) };
    let made = |e: &wavy_sdk::Effect| Arc::new(crate::packs::make(e, std::path::Path::new("disc.wfx")).unwrap_or_else(|why| panic!("{why}")));
    let tells = mute.lying(the_disc_lies);
    let other = written_as("Dimmer", ", \"reads\": \"0\"", "return wavySample(coord) * (1.0 - param_amount * 0.002);");
    let packs = |e: &wavy_sdk::Effect| Arc::new(Packs::of(made(e)).with(other.clone()));
    let layer = |cuts: bool, more: Option<bool>| {
        let mut l = shape("large", "rect", (170.0, 80.0), 0.0, [230, 120, 40, 255]);
        (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base) = (300.0, 220.0);
        wear(&mut l, "Disc");
        set(&mut l, "Disc", "cuts", f64::from(u8::from(cuts)));
        let order: &[&str] = match more {
            None => &["Disc"],
            Some(true) => &["Dimmer", "Disc"],
            Some(false) => &["Disc", "Dimmer"],
        };
        more.is_some().then(|| wear(&mut l, "Dimmer"));
        l.effect_order = order.iter().map(|n| Json::String(Wtf8::from(*n))).collect();
        l
    };
    // (Whether the picture made is smaller, for each: by itself, with another before it,
    // with another after it.)
    for (cuts, more, less) in [(false, None, true), (true, None, true), (false, Some(true), true), (true, Some(true), false), (false, Some(false), false), (true, Some(false), false)] {
        let l = layer(cuts, more);
        for put in &PUT {
            let [(by_all, all), (told, part)] = [&mute, &tells].map(|e| {
                MADE.with(|n| n.set(0));
                (in_the_frame(&packs(e), &l, put, false).0, MADE.with(Cell::get))
            });
            let (most, share) = apart(&by_all, &told);
            assert!(most <= 2, "{}, cuts {cuts}, another before {more:?}: {most} apart over {:.2} %", put.0, share * 100.0);
            assert!(by_all.data().iter().any(|v| *v > 90) || !matches!(put.0, "its middle" | "turned"), "{}: nothing there", put.0);
            assert_eq!(part < all, less && all > 0, "{}, cuts {cuts}, another before {more:?}: {part} of {all} pixels", put.0);
        }
    }
    let said = |e: &wavy_sdk::Effect| crate::cutcheck::told_where(&made(e)).map(|found| found.problems.len());
    assert_eq!([mute, tells, mute.lying(it_lies_closer), mute.lying(it_never_looks)].map(|e| said(&e)), [None, Some(0), Some(1), Some(1)]);
    // One of an SDK that had no such thing yet is read as ever.
    let before = wavy_sdk::Effect { struct_size: std::mem::offset_of!(wavy_sdk::Effect, lies) as u32, ..tells };
    assert_eq!(said(&before), None);
}
