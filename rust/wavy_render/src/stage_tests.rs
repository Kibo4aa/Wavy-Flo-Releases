//! A frame put together on the graphics card (staged.rs) held against the same
//! one put together here. Nothing is checked where there is no card.

use std::sync::Arc;

use tiny_skia::{FilterQuality, Pixmap, Transform as Sk};
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Color, Layer, Scene};

use crate::follow_tests::shape;
use crate::places::{Place, Thing};
use crate::raster::Way;
use crate::staged::{self, Act, Cut};
use crate::{blend, lay, Renderer, Still};

const WIDE: u32 = 320;
const HIGH: u32 = 200;

/// Done on the card by this thread as long as it is held.
struct There;
impl There {
    fn new() -> Option<There> {
        wavy_gpu::card()?;
        staged::THERE.with(|t| t.set(true));
        Some(There)
    }
}
impl Drop for There {
    fn drop(&mut self) {
        staged::THERE.with(|t| t.set(false));
    }
}

/// Colours that change smoothly, hard edges, clear and half-clear parts.
fn picture(w: u32, h: u32, seed: u32) -> Arc<Still> {
    let mut p = Pixmap::new(w, h).unwrap();
    for (k, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (k as u32 % w, k as u32 / w);
        let a = match (x / 9 + y / 7 + seed) % 5 {
            0 => 0,
            1 => 90 + (x + y) % 100,
            _ => 255,
        };
        let v = [x * 255 / w, y * 255 / h, (x * 3 + y * 5 + seed * 40) % 256];
        for (to, v) in c.iter_mut().zip(v) {
            *to = (v * a / 255) as u8;
        }
        c[3] = a as u8;
    }
    Arc::new(p.into())
}

fn put(picture: &Arc<Still>, way: Way, quality: FilterQuality) -> Place {
    Place { thing: Thing::Picture { picture: picture.clone(), way, quality }, dress: None, fade: 255 }
}

/// The acts done here and on the card: how far apart the frames are at most.
fn apart(make: &dyn Fn() -> Vec<Act>) -> Option<u8> {
    let mut here = Pixmap::new(WIDE, HIGH).unwrap();
    staged::perform(&mut here, make(), false);
    let there = {
        let _there = There::new()?;
        let before = staged::frames();
        let mut canvas = Pixmap::new(WIDE, HIGH).unwrap();
        staged::perform(&mut canvas, make(), false);
        assert!(staged::frames() > before, "on the card: {:?}", staged::failure());
        canvas
    };
    let far = most(&here, &there);
    if far > 2 {
        let k = here.data().iter().zip(there.data()).position(|(a, b)| a.abs_diff(*b) == far).unwrap() / 4;
        let at = |p: &Pixmap| <[u8; 4]>::try_from(&p.data()[k * 4..k * 4 + 4]).unwrap();
        println!("{far} apart at ({}, {}): {:?} here, {:?} there", k as u32 % WIDE, k as u32 / WIDE, at(&here), at(&there));
    }
    Some(far)
}

fn most(a: &Pixmap, b: &Pixmap) -> u8 {
    a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
}

#[test]
fn pictures_lie_on_the_card_as_they_lie_here() {
    let (own, small) = (picture(120, 90, 1), picture(33, 21, 2));
    let turned = Sk::from_row(0.9, 0.4, -0.4, 0.9, 90.0, 40.0);
    let seen = Transform::affine(1.6, 0.2, -0.3, 1.4, 60.0, 20.0).then(&Transform::projective(1.0, 0.0, 0.0012, 0.0, 1.0, -0.0009, 0.0, 0.0, 1.0));
    let places = || {
        vec![
            put(&own, Way::Put(-20, 130), FilterQuality::Nearest),
            put(&own, Way::Read(turned), FilterQuality::Bilinear),
            // (Never read from the very border of two of its pixels.)
            put(&small, Way::Read(Sk::from_scale(3.31, 2.69).post_translate(170.37, 8.61)), FilterQuality::Nearest),
            put(&small, Way::Read(Sk::from_translate(40.4, 60.6)), FilterQuality::Bilinear),
            Place { dress: Some(lay::Dress::new(None, 0.45)), ..put(&own, Way::Through(seen.clone()), FilterQuality::Bilinear) },
        ]
    };
    let one = |moments, samples| vec![Act::new(moments, samples, blend::NORMAL)];
    for k in 0..places().len() {
        let Some(alone) = apart(&|| one(vec![vec![places().swap_remove(k)]], 1)) else { return };
        println!("picture {k} alone: {alone} apart");
        assert!(alone <= 2, "picture {k} alone: {alone}");
    }
    // (Here each of the five is rounded as it is laid.)
    let laid = apart(&|| one(vec![places()], 1)).unwrap();
    assert!(laid <= 3, "over one another: {laid}");
    // Moments of one picture, each at an opacity of its own, some clear; and of
    // several over one another. (No pixel's middle on a picture's very edge.)
    let moment = |k: usize| {
        let way = Way::Read(Sk::from_row(1.0, 0.05 * k as f32, -0.05 * k as f32, 1.0, 30.37 + 9.3 * k as f32, 30.21));
        vec![Place { fade: 200 - 10 * k as u32, ..put(&own, way, FilterQuality::Bilinear) }]
    };
    let mean = apart(&|| one((0..12).map(moment).collect(), 16)).unwrap();
    assert!(mean <= 2, "a mean: {mean}");
    let together = apart(&|| one((0..5).map(|k| moment(k).into_iter().chain(places()).collect()).collect(), 5)).unwrap();
    assert!(together <= 3, "a mean of several: {together}");
}

/// Moments cut by a track matte: each by its own, all by the mean of its, by
/// what it is and by what it is not, laid and blended.
#[test]
fn a_matte_cuts_on_the_card_as_it_cuts_here() {
    let (under, own, matte) = (picture(WIDE, HIGH, 3), picture(200, 150, 4), picture(150, 160, 5));
    let moment = |picture: &Arc<Still>, k: usize, step: i32| vec![put(picture, Way::Put(30 + step * k as i32, 14 + 3 * k as i32), FilterQuality::Nearest)];
    let mut worst = 0;
    for (moments, cuts, pairs) in [(1, 1, false), (6, 1, false), (1, 6, false), (6, 6, true), (4, 2, true)] {
        for inverted in [false, true] {
            for mode in ["", "multiply", "difference", "revealBelow"] {
                let mode = blend::of(mode.as_bytes());
                let make = || {
                    let mut by: Vec<Vec<Place>> = (0..cuts).map(|k| moment(&matte, k, -5)).collect();
                    // (One of several things, one of nothing.)
                    by[0].extend(moment(&own, 9, 4));
                    if cuts > 2 {
                        by[2].clear();
                    }
                    let cut = Cut { by, samples: if pairs { 0 } else { cuts }, inverted };
                    let act = Act { cut: Some(std::sync::Arc::new(cut)), ..Act::new((0..moments).map(|k| moment(&own, k, 11)).collect(), moments, mode) };
                    vec![Act::one(put(&under, Way::Put(0, 0), FilterQuality::Nearest), blend::NORMAL), act, Act::one(put(&own, Way::Put(180, 90), FilterQuality::Nearest), blend::NORMAL)]
                };
                let Some(far) = apart(&make) else { return };
                assert!(far <= 4, "{moments} moments cut by {cuts}, inverted {inverted}, {mode:?}: {far}");
                worst = worst.max(far);
            }
        }
    }
    println!("cut by a matte: at most {worst} apart");
}

#[test]
fn every_blend_mode_is_the_same_on_the_card() {
    let names = "add multiply screen overlay darken lighten colorDodge colorBurn hardLight softLight difference exclusion clipToBelow revealBelow cutOutBelow linearBurn darkerColor lighterColor linearLight vividLight pinLight hardMix subtract divide hue saturation color luminosity";
    let (under, over) = (picture(WIDE, HIGH, 3), picture(200, 150, 4));
    for name in names.split(' ') {
        let mode = blend::of(name.as_bytes());
        assert_ne!(mode, blend::NORMAL, "{name}");
        let acts = |moments: usize, samples: usize| {
            let beneath = Act::one(put(&under, Way::Put(0, 0), FilterQuality::Nearest), blend::NORMAL);
            let moment = |k: usize| vec![Place { dress: Some(lay::Dress::new(None, 0.8)), ..put(&over, Way::Put(40 + 13 * k as i32, 20), FilterQuality::Nearest) }];
            vec![beneath, Act::new((0..moments).map(moment).collect(), samples, mode)]
        };
        let Some(once) = apart(&|| acts(1, 1)) else { return };
        // The eight-bit sums here lose a step or two of colours seen through a
        // thin alpha, and hard ones turn on a step: how many pixels, not how far.
        let far = |moments, samples| {
            let mut here = Pixmap::new(WIDE, HIGH).unwrap();
            staged::perform(&mut here, acts(moments, samples), false);
            let _there = There::new();
            let mut there = Pixmap::new(WIDE, HIGH).unwrap();
            staged::perform(&mut there, acts(moments, samples), false);
            let off = here.data().chunks_exact(4).zip(there.data().chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 3)).count();
            off as f64 / f64::from(WIDE * HIGH)
        };
        println!("{name:<12} at most {once} apart, {:.3} % of the pixels by more than three, {:.3} % in the mean of six", far(1, 1) * 100.0, far(6, 8) * 100.0);
        // (One that takes the one colour or the other turns on less than a step
        // where they are as bright.)
        let few = if matches!(name, "darkerColor" | "lighterColor" | "hardMix") { 0.03 } else { 0.004 };
        assert!(far(1, 1) < few, "{name}: {once}");
        assert!(far(6, 8) < few, "{name}, six moments of eight");
    }
}

/// A frame at `scale` times the size, averaged down to it.
fn finely(s: &Scene, frame: f64, scale: u32) -> Pixmap {
    let large = Renderer::new().render(s, frame, WIDE * scale, HIGH * scale);
    let mut out = Pixmap::new(WIDE, HIGH).unwrap();
    let row = (WIDE * scale * 4) as usize;
    for (k, c) in out.data_mut().iter_mut().enumerate() {
        let (x, y, c4) = (k / 4 % WIDE as usize, k / 4 / WIDE as usize, k % 4);
        let n = scale as usize;
        let sum: u32 = (0..n * n).map(|j| u32::from(large.data()[(y * n + j / n) * row + (x * n + j % n) * 4 + c4])).sum();
        *c = ((sum + (scale * scale) / 2) / (scale * scale)) as u8;
    }
    out
}

fn scene(layers: Vec<Layer>) -> Scene {
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
}

/// The mean and the largest step two frames are apart.
fn off(a: &Pixmap, b: &Pixmap) -> (f64, u8) {
    let sum: u64 = a.data().iter().zip(b.data()).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    (sum as f64 / a.data().len() as f64, most(a, b))
}

#[test]
fn a_shapes_edges_are_nearer_the_truth_on_the_card() {
    let mut layers = Vec::new();
    for (k, kind) in ["star", "circle", "rect", "polygon"].iter().enumerate() {
        for mode in 0..3 {
            let mut l = shape(&format!("{kind} {mode}"), kind, (40.0 + 78.0 * k as f64, 36.0 + 62.0 * f64::from(mode)), 40.0, [230, 120, 40, 255]);
            l.p[slot::OUTER_RADIUS].base = 26.0;
            l.p[slot::INNER_RADIUS].base = 11.0;
            l.p[slot::ROTATION].base = 17.0 * f64::from(mode + 1);
            l.stroke_width = 3.0 + 2.0 * f64::from(mode);
            l.stroke_color = Color::rgba8(20, 60, 210, 200);
            l.stroke_mode = mode;
            l.shape_fill = k != 2 || mode != 1;
            l.p[slot::OPACITY].base = if k == 1 { 0.6 } else { 1.0 };
            if k == 3 {
                l.three_d = true;
                l.p[slot::ROTATION_Y].base = 40.0;
            }
            if k == 0 {
                l.applied_effects.insert("Gradient", wavy_core::project::Json::Bool(true));
            }
            layers.push(l);
        }
    }
    // Each on its own first, to be told which.
    for l in &layers {
        let s = scene(vec![l.clone()]);
        let (truth, here) = (finely(&s, 0.0, 8), Renderer::new().render(&s, 0.0, WIDE, HIGH));
        let Some(_there) = There::new() else { return };
        println!("{:?}: the card {:?}, here {:?}", l.name, off(&Renderer::new().render(&s, 0.0, WIDE, HIGH), &truth), off(&here, &truth));
    }
    let s = scene(layers);
    let truth = finely(&s, 0.0, 8);
    let here = Renderer::new().render(&s, 0.0, WIDE, HIGH);
    let Some(_there) = There::new() else { return };
    let before = staged::frames();
    let there = Renderer::new().render(&s, 0.0, WIDE, HIGH);
    assert!(staged::frames() > before, "on the card: {:?}", staged::failure());
    let (ours, theirs) = (off(&there, &truth), off(&here, &truth));
    println!("the card {ours:?} from the truth, here {theirs:?}");
    // (Both blend in eight bits what the large frame averages in more.)
    assert!(ours.0 < theirs.0, "the card {ours:?} from the truth, here {theirs:?}");
}

/// Rings that stand close to the eye, turned well away from it: their edges lie in the
/// same places drawn here and on the card, which cuts them into lines before it looks at
/// them. (By their curves' own points put through the plane they lay a pixel off here, and
/// a line along them was half as wide as it is: perspective.rs.)
#[test]
fn what_is_round_lies_in_the_same_place_seen_from_close_by() {
    let ring = |turn: (f64, f64), near: f64, mode: i32| {
        let mut l = shape("ring", "circle", (160.0, 100.0), 150.0, [230, 160, 60, 255]);
        l.three_d = true;
        (l.p[slot::ROTATION_X].base, l.p[slot::ROTATION_Y].base, l.p[slot::POSITION_Z].base) = (turn.0, turn.1, near);
        (l.stroke_width, l.stroke_mode, l.stroke_color) = (2.0, mode, Color::rgba8(40, 20, 160, 255));
        l
    };
    let mut worst = 0.0f64;
    for (turn, near) in [((0.0, 72.0), -120.0), ((65.0, 0.0), -140.0), ((40.0, 60.0), -90.0), ((0.0, 0.0), -100.0)] {
        for mode in 0..3 {
            let s = scene(vec![ring(turn, near, mode)]);
            let here = Renderer::new().render(&s, 0.0, WIDE, HIGH);
            let Some(_there) = There::new() else { return };
            let before = staged::frames();
            let there = Renderer::new().render(&s, 0.0, WIDE, HIGH);
            assert!(staged::frames() > before, "on the card: {:?}", staged::failure());
            // How much of its rim is elsewhere: of what is lit at all by either on an edge.
            let lit = here.data().chunks_exact(4).zip(there.data().chunks_exact(4)).filter(|(a, b)| a[3] > 0 || b[3] > 0).count();
            let elsewhere = here.data().chunks_exact(4).zip(there.data().chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 100)).count();
            println!("turned {turn:?}, {near} near, stroke {mode}: {:?} apart, {elsewhere} of {lit} pixels far", off(&here, &there));
            worst = worst.max(elsewhere as f64 / (lit as f64).sqrt());
        }
    }
    assert!(worst < 0.05, "{worst}");
}

/// A stroke of less than a pixel is as wide as its layer is near, drawn here and on the
/// card: what it covers in all is what lies between its two edges.
#[test]
fn a_hairline_is_as_wide_as_it_is_seen() {
    for (turn, near) in [((0.0, 0.0), 0.0), ((0.0, 0.0), -100.0), ((0.0, 0.0), -210.0), ((0.0, 0.0), 700.0), ((0.0, 55.0), -200.0), ((50.0, 20.0), 100.0)] {
        // (Far off only the one on the line: half a line within one pixel is cut there by how
        // much of that pixel the shape covers, not by where.)
        for (mode, width) in [(2, 0.8), (0, 0.45), (1, 0.45)].into_iter().take(if near > 500.0 { 1 } else { 3 }) {
            let mut l = shape("hair", "rect", (160.0, 100.0), 60.0, [255, 255, 255, 255]);
            (l.three_d, l.shape_fill) = (true, false);
            (l.p[slot::ROTATION_X].base, l.p[slot::ROTATION_Y].base, l.p[slot::POSITION_Z].base) = (turn.0, turn.1, near);
            (l.stroke_width, l.stroke_mode, l.stroke_color) = (width, mode, Color::rgba8(255, 255, 255, 255));
            let s = scene(vec![l]);
            let world = wavy_core::project::frame::Frames::new(&s).world_transform(0, 0.0);
            let area = |half: f64| {
                let c = [(-half, -half), (half, -half), (half, half), (-half, half)].map(|(x, y)| world.map(x, y));
                (0..4).map(|k| c[k].0 * c[(k + 1) % 4].1 - c[(k + 1) % 4].0 * c[k].1).sum::<f64>().abs() / 2.0
            };
            let (outer, inner) = [(30.0, 30.0 - width), (30.0 + width, 30.0), (30.0 + width / 2.0, 30.0 - width / 2.0)][mode as usize];
            let wanted = area(outer) - area(inner);
            let covers = |p: &Pixmap| p.data().chunks_exact(4).map(|c| f64::from(c[3])).sum::<f64>() / 255.0 / wanted;
            let here = covers(&Renderer::new().render(&s, 0.0, WIDE, HIGH));
            let there = There::new().map_or(1.0, |_there| covers(&Renderer::new().render(&s, 0.0, WIDE, HIGH)));
            println!("turned {turn:?}, {near} near, stroke {mode}: covers {here:.3} here, {there:.3} on the card, of the {wanted:.1} pixels it should");
            // (An edge that runs straight down or across lies on a quarter of a pixel here, seen
            // in space or not.)
            assert!((here - 1.0).abs() < 0.25 && (there - 1.0).abs() < 0.05, "turned {turn:?}, {near} near, stroke {mode}: {here}, {there}");
        }
    }
}

/// Everything a Main lays, one over the other, some of it on the move.
#[test]
fn a_whole_main_is_the_same_on_the_card() {
    let moving = |mut l: Layer, far: f64| {
        l.motion_blur = true;
        let x = l.p[slot::POSITION_X].base;
        l.p[slot::POSITION_X].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, x - far * 10.0);
            wavy_core::keys::set(k, 30.0, x + far * 20.0);
        });
        l
    };
    let blended = |mut l: Layer, mode: &str| {
        l.blend_mode = mode.into();
        l
    };
    let ground = shape("ground", "rect", (160.0, 100.0), 400.0, [40, 70, 90, 255]);
    let mut soft = shape("soft", "circle", (90.0, 70.0), 90.0, [240, 90, 60, 255]);
    soft.blur = 6.0;
    let mut glowing = shape("glowing", "star", (230.0, 60.0), 60.0, [250, 220, 80, 255]);
    glowing.glow = 9.0;
    let mut matte = shape("matte", "circle", (160.0, 130.0), 80.0, [255, 255, 255, 255]);
    matte.visible = false;
    let mut cut = shape("cut", "rect", (160.0, 130.0), 110.0, [90, 220, 130, 255]);
    cut.track_matte_id = matte.id.clone();
    let mut words = Layer::new();
    words.id = "words".into();
    words.kind = "text".into();
    words.text = "Wavy".into();
    words.duration = 90.0;
    words.p[slot::POSITION_X].base = 160.0;
    words.p[slot::POSITION_Y].base = 100.0;
    let mut effect = Layer::new();
    effect.id = "effect".into();
    effect.kind = "effect".into();
    effect.duration = 90.0;
    effect.blur = 1.5;
    // The topmost first.
    let layers = vec![
        blended(moving(shape("streak", "rect", (70.0, 160.0), 30.0, [255, 255, 255, 255]), 30.0), "add"),
        words,
        matte,
        moving(cut, 9.0),
        blended(shape("multiplied", "circle", (200.0, 120.0), 120.0, [200, 120, 220, 255]), "multiply"),
        effect,
        blended(glowing, "screen"),
        moving(shape("fast", "polygon", (150.0, 60.0), 50.0, [60, 200, 240, 220]), 40.0),
        moving(soft, 22.0),
        ground,
    ];
    let s = scene(layers);
    let here = Renderer::new().render(&s, 10.0, WIDE, HIGH);
    let Some(_there) = There::new() else { return };
    let before = staged::frames();
    let there = Renderer::new().render(&s, 10.0, WIDE, HIGH);
    assert!(staged::frames() > before, "on the card: {:?}", staged::failure());
    let far = here.data().chunks_exact(4).zip(there.data().chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 20)).count();
    let apart = off(&here, &there);
    println!("{apart:?} apart, {far} pixels by more than twenty");
    assert!(apart.0 < 0.35 && far * 500 < (WIDE * HIGH) as usize, "{apart:?} apart, {far} pixels by more than twenty");
}

/// Moments most of which is drawn here are told the card only where it lays a good
/// deal besides, and all of them hold no more than they may; never where it puts no
/// frames together.
#[test]
fn moments_drawn_here_are_told_where_the_card_lays_the_rest() {
    use crate::places::worth_noting;
    let frame = (WIDE, HIGH);
    let part = |w: u32, h: u32| Place::part(Pixmap::new(w, h).unwrap(), (0, 0));
    let laid = |w: f32, h: f32| put(&picture(40, 40, 3), Way::Read(Sk::from_scale(w / 40.0, h / 40.0)), FilterQuality::Bilinear);
    let whole = (WIDE * HIGH * 4) as usize;
    let small = [part(80, 50)];
    assert!(worth_noting(&small, whole / 16, frame, 16), "a small part, card or none");
    let much = [part(WIDE, HIGH), laid(300.0, 150.0)];
    assert!(!worth_noting(&much, whole, frame, 16), "summed here where there is no card");
    let Some(_there) = There::new() else { return };
    assert!(worth_noting(&much, whole, frame, 16));
    assert!(!worth_noting(&much[..1], whole, frame, 16), "nothing besides");
    assert!(!worth_noting(&[part(WIDE, HIGH), laid(30.0, 20.0)], whole, frame, 16), "little besides");
    assert!(!worth_noting(&much, whole, frame, 400), "more than they may hold");
}
