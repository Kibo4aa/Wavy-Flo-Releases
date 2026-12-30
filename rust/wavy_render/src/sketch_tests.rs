//! What an effect tells that it draws (`Effect::draws`), drawn as outlines at every
//! moment at once (sketch.rs), held against the slow way to the same: a great many
//! places within each pixel, each moment by itself, and the picture its process() makes.

use std::f64::consts::TAU;
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};
use wavy_sdk::{Context, Drawing, Effect};

use crate::cutcheck::{apart_from_told, settings_of, told_drawn, Dice};
use crate::follow_tests::{packs, set, shape, wear};
use crate::packs::{self, PackEffect, Packs};
use crate::repeat::Plane;
use crate::sketch::{self, Bench, Moment, Paint, Sketch, Told};
use crate::Renderer;

const WIDE: u32 = 360;
const HIGH: u32 = 240;

type Outline = Vec<[f64; 2]>;

fn blade((x, y): (f64, f64), (long, wide): (f64, f64), turn: f64, many: usize) -> Outline {
    let (sin, cos) = turn.sin_cos();
    (0..many)
        .map(|k| {
            let (v, u) = (TAU * k as f64 / many as f64).sin_cos();
            [x + long * u * cos - wide * v * sin, y + long * u * sin + wide * v * cos]
        })
        .collect()
}

/// Five blades over one another, and one that is cut out of them all.
fn leaves() -> (Vec<Outline>, Outline) {
    let all = (0..5).map(|k| blade((100.0 + 9.0 * f64::from(k), 80.0 - 4.0 * f64::from(k)), (46.0, 11.0), 0.3 + 0.35 * f64::from(k), 40)).collect();
    (all, blade((112.0, 74.0), (15.0, 5.0), 1.1, 24))
}

fn told(softness: [f64; 2], halo: (f64, f64)) -> Sketch {
    told_with(true, softness, halo)
}

/// The same, with what is cut out of them or without.
fn told_with(cuts: bool, softness: [f64; 2], halo: (f64, f64)) -> Sketch {
    let (all, cut) = leaves();
    let mut told = Told::new((100.0, 80.0), 1.0);
    all.iter().for_each(|one| told.take(one, false));
    if cuts {
        told.take(&cut, true);
    }
    let colours = [[0.9, 0.35, 0.1, 0.95], [0.1, 0.5, 0.8, 0.7]];
    told.done((100.0, 80.0), Paint { near: (60.0, 60.0), far: (150.0, 90.0), colours, softness, halo })
}

/// Seen flat, from aside in depth, small, and so close that much of it is past the frame.
fn planes() -> [(&'static str, Plane); 4] {
    [
        ("flat", Plane { x: [1.3, 0.2, 0.0], y: [-0.25, 1.2, 0.0], at: [20.0, 15.0, 1.0] }),
        ("in depth", Plane { x: [1.1, 0.3, 0.0011], y: [-0.35, 0.8, 0.0024], at: [70.0, 30.0, 1.0] }),
        ("small", Plane { x: [0.21, 0.02, 0.0001], y: [-0.03, 0.12, 0.0004], at: [110.0, 60.0, 1.0] }),
        ("close", Plane { x: [4.6, 0.4, 0.002], y: [-0.6, 5.2, 0.003], at: [-260.0, -270.0, 1.0] }),
    ]
}

/// As large as the frame.
fn in_the_frame(moments: &[Moment], frame: (u32, u32)) -> Vec<f64> {
    let mut all = vec![0.0; (frame.0 * frame.1 * 4) as usize];
    if let Some(drawn) = sketch::drawn(moments, frame, &mut Bench::default()) {
        let wide = drawn.picture.width() as usize;
        for (y, row) in drawn.picture.data().chunks_exact(wide * 4).enumerate() {
            let at = ((drawn.at.1 as usize + y) * frame.0 as usize + drawn.at.0 as usize) * 4;
            all[at..at + wide * 4].iter_mut().zip(row).for_each(|(into, v)| *into = f64::from(*v));
        }
    }
    all
}

/// How far they are apart where either has anything: on the mean, and at the most.
fn apart(a: &[f64], b: &[f64]) -> (f64, f64) {
    let (apart, many) = how_far(a, b);
    assert!(many > 100.0, "nothing there");
    apart
}

/// The same, and how many pixels have anything.
fn how_far(a: &[f64], b: &[f64]) -> ((f64, f64), f64) {
    let (mut sum, mut many, mut most) = (0.0, 0.0, 0.0f64);
    for (a, b) in a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a[3] > 0.0 || b[3] > 0.0) {
        let d = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        (sum, many, most) = (sum + d, many + 1.0, most.max(d));
    }
    ((sum / many, most), many)
}

fn within(outline: &Outline, (x, y): (f64, f64)) -> bool {
    outline.iter().zip(outline.iter().cycle().skip(1)).filter(|(a, b)| (a[1] <= y) != (b[1] <= y) && a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) > x).count() % 2 == 1
}

/// However many outlines lie over one another, and wherever the camera looks from, a
/// pixel has as much of them as lies within it.
#[test]
fn a_pixel_has_as_much_as_lies_within_it() {
    let ((all, cut), sketch) = (leaves(), told([0.0; 2], (0.0, 0.0)));
    const PARTS: usize = 24;
    for (what, plane) in planes() {
        let [a, b, c] = [plane.x, plane.y, plane.at];
        // The frame's place to the layer's.
        let back = |x: f64, y: f64| {
            let (p, q) = ([a[0] - x * a[2], a[1] - y * a[2]], [b[0] - x * b[2], b[1] - y * b[2]]);
            let (r, d) = ([x * c[2] - c[0], y * c[2] - c[1]], p[0] * q[1] - q[0] * p[1]);
            ((r[0] * q[1] - q[0] * r[1]) / d, (p[0] * r[1] - r[0] * p[1]) / d)
        };
        let drawn = in_the_frame(&[Moment { sketch: &sketch, plane, weight: 1.0 }], (WIDE, HIGH));
        let (near, far) = (sketch.paint.near, sketch.paint.far);
        let way = (far.0 - near.0, far.1 - near.1);
        let mut by_hand = Vec::with_capacity(drawn.len());
        for (x, y) in (0..HIGH).flat_map(|y| (0..WIDE).map(move |x| (f64::from(x), f64::from(y)))) {
            let covered = (0..PARTS * PARTS).filter(|k| {
                let at = back(x + ((k % PARTS) as f64 + 0.5) / PARTS as f64, y + ((k / PARTS) as f64 + 0.5) / PARTS as f64);
                all.iter().any(|one| within(one, at)) && !within(&cut, at)
            });
            let covered = covered.count() as f64 / (PARTS * PARTS) as f64;
            let at = back(x + 0.5, y + 0.5);
            let t = (((at.0 - near.0) * way.0 + (at.1 - near.1) * way.1) / (way.0 * way.0 + way.1 * way.1)).clamp(0.0, 1.0);
            let [from, to] = sketch.paint.colours.map(|c| c.map(f64::from));
            let colour: [f64; 4] = std::array::from_fn(|k| from[k] + (to[k] - from[k]) * t);
            by_hand.extend([0, 1, 2, 3].map(|k| if k < 3 { colour[k] } else { 1.0 } * colour[3] * covered * 255.0));
        }
        let (mean, most) = apart(&drawn, &by_hand);
        println!("{what}: {mean:.3} on the mean, {most:.1} at the most");
        assert!(mean < 0.8 && most < 9.0, "{what}: {mean:.3} on the mean, {most:.1} at the most");
    }
}

/// As soft all over, and softer at one end than at the other; and with a faint shade.
const SOFT: [([f64; 2], (f64, f64)); 8] = [
    ([0.0; 2], (0.0, 0.0)),
    ([1.4; 2], (0.0, 0.0)),
    ([0.6; 2], (0.5, 7.0)),
    ([3.0; 2], (0.8, 12.0)),
    ([0.3; 2], (0.46, 4.5)),
    ([0.9, 1.2], (0.26, 7.0)),
    ([5.0, 0.5], (0.0, 0.0)),
    ([0.0, 4.0], (0.6, 6.0)),
];

/// Soft, and with a faint shade round it, it is what it is drawn four times as fine and
/// made as small as this after.
#[test]
fn soft_edges_and_the_shade_are_those_drawn_finer() {
    for (softness, halo) in SOFT {
        let sketch = told(softness, halo);
        for (what, plane) in planes() {
            let drawn = in_the_frame(&[Moment { sketch: &sketch, plane, weight: 1.0 }], (WIDE, HIGH));
            let by = |way: [f64; 3]| [way[0] * 4.0, way[1] * 4.0, way[2]];
            let finer = Plane { x: by(plane.x), y: by(plane.y), at: by(plane.at) };
            let fine = in_the_frame(&[Moment { sketch: &sketch, plane: finer, weight: 1.0 }], (WIDE * 4, HIGH * 4));
            let (mean, most) = apart(&drawn, &made_smaller(&fine, 4));
            println!("soft {softness:?}, shade {halo:?}, {what}: {mean:.3} on the mean, {most:.1} at the most");
            // (An edge that lies on the border of two pixels, blurred after it was told in
            // pixels, is a little less soft than one through the middle of one. And one that
            // softens along its way is read between levels each twice as soft as the last, as
            // the packs' own is: other ones where it is drawn finer.)
            let (on_the_mean, at_most) = if softness[0] == softness[1] { (2.0, 16.0) } else { (4.0, 24.0) };
            assert!(mean < on_the_mean && most < at_most, "soft {softness:?}, shade {halo:?}, {what}: {mean:.3} on the mean, {most:.1} at the most");
        }
    }
}

/// All the moments the shutter is open drawn at once are the mean of each by itself.
#[test]
fn all_moments_at_once_are_the_mean_of_each() {
    let of = |softness: [f64; 2]| planes().map(|(what, plane)| (format!("{what}, soft {softness:?}"), plane, [(); 2].map(|()| told(softness, (0.5, 8.0)))));
    for (what, plane, [one, other]) in of([0.8; 2]).into_iter().chain(of([0.5, 1.6])) {
        for many in [1, 2, 5, 8, 16, 23, 48] {
            let moments: Vec<Moment> = (0..many)
                // (As far as so many are taken for: some four pixels from one to the next.)
                .map(|m| Moment { sketch: if m % 2 == 0 { &one } else { &other }, plane: going(&plane, m, many), weight: 1.0 / many as f32 })
                .collect();
            let at_once = in_the_frame(&moments, (WIDE, HIGH));
            let mut mean = vec![0.0; at_once.len()];
            for m in &moments {
                let alone = in_the_frame(&[Moment { weight: 1.0, ..*m }], (WIDE, HIGH));
                mean.iter_mut().zip(alone).for_each(|(into, v)| *into += v / f64::from(many));
            }
            let (on_the_mean, most) = apart(&at_once, &mean);
            println!("{what}, {many} moments: {on_the_mean:.3} on the mean, {most:.1} at the most");
            assert!(on_the_mean < 1.5 && most < 7.0, "{what}, {many} moments: {on_the_mean:.3} on the mean, {most:.1} at the most");
        }
    }
}

/// A step over the frame while the shutter is open, as far as so many moments are taken for,
/// it lying nearer and turning meanwhile.
/// The same seen from so many pixels farther left and higher up.
fn aside(plane: &Plane, (x, y): (f64, f64)) -> Plane {
    let by = |way: [f64; 3]| [way[0] + x * way[2], way[1] + y * way[2], way[2]];
    Plane { x: by(plane.x), y: by(plane.y), at: by(plane.at) }
}

/// Wherever it lies past the frame's sides, near them and far, going nearer to the camera
/// that way or the other: what shows of it in the frame is what a larger frame has there,
/// and nothing is where not even what is soft of it reaches in.
#[test]
fn past_the_frame_it_shows_as_far_as_it_reaches() {
    let mut dice = Dice(20_261_228);
    let mut bench = Bench::default();
    let (mut some, mut worst, mut sum) = ([0; 2], 0, 0.0);
    const MANY: usize = 640;
    for n in 0..MANY {
        let (sketch, plane, what) = thrown(&mut dice, n, false, true);
        let own = in_a_frame(&sketch, plane, (WIDE, HIGH), (0, 0), &mut bench);
        let larger = in_a_frame(&sketch, aside(&plane, (f64::from(WIDE), f64::from(HIGH))), (3 * WIDE, 3 * HIGH), (WIDE, HIGH), &mut bench);
        let most = own.iter().zip(&larger).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        some[usize::from(larger.iter().any(|v| *v > 0))] += 1;
        (worst, sum) = (worst.max(most), sum + f64::from(most));
        assert!(most <= 16, "{n}: {most} apart, {what}");
    }
    println!("{some:?} nothing and something; {worst} at the most, {:.2} on the mean of the most of each", sum / MANY as f64);
    assert!(some[0] > MANY / 5 && some[1] > MANY / 5 && sum / (MANY as f64) < 2.0, "{some:?}, {:.2}", sum / MANY as f64);
}

/// And flying through the camera as soft as may be it takes no more to draw than some
/// frames' worth of pixels, for a drawing seen so to be no harm to the program.
#[test]
fn close_to_the_camera_it_takes_no_more_than_some_frames() {
    let mut dice = Dice(20_261_229);
    let mut bench = Bench::default();
    let mut most = 0.0f64;
    for n in 0..160 {
        let (sketch, plane, what) = thrown(&mut dice, n, true, true);
        let worked = sketch::worked_on(&[Moment { sketch: &sketch, plane, weight: 1.0 }], (WIDE, HIGH)) as f64 / f64::from(WIDE * HIGH);
        most = most.max(worked);
        assert!(worked < 20.0, "{n}: {worked:.0} frames' worth, {what}");
        in_a_frame(&sketch, plane, (WIDE, HIGH), (0, 0), &mut bench);
    }
    println!("{most:.1} frames' worth of pixels at the most");
}

/// A drawing about somewhere in the frame or past one of its sides, turned, and leaning so
/// that one end of it lies nearer than the other: twice at the most, or, `wild`, many
/// times, larger and softer.
fn thrown(dice: &mut Dice, n: usize, wild: bool, cuts: bool) -> (Sketch, Plane, String) {
    let mut roll = |low: f64, high: f64| low + (high - low) * dice.roll();
    let (leans, larger, softer) = if wild { (0.011, 3.0, 6.0) } else { (0.004, 1.4, 1.6) };
    let (softness, halo) = SOFT[n % SOFT.len()];
    let (softness, halo) = (softness.map(|soft| soft * roll(0.5, softer / 2.0 + 0.5)), (halo.0, halo.1 * roll(0.5, softer)));
    let (sin, cos) = roll(0.0, TAU).sin_cos();
    let (large, lean) = (roll(0.3, larger), (roll(-leans, leans), roll(-leans, leans)));
    let (x, y) = ([large * cos, large * sin, lean.0], [-large * sin, large * cos, lean.1]);
    let (past, along) = (roll(-60.0, 700.0 * larger / 3.0), roll(-0.2, 1.2));
    let (wide, high) = (f64::from(WIDE), f64::from(HIGH));
    let place = [(-past, along * high), (wide + past, along * high), (along * wide, -past), (along * wide, high + past)][n / SOFT.len() % 4];
    let middle = Plane { x, y, at: std::array::from_fn(|k| [0.0, 0.0, 1.0][k] - 110.0 * x[k] - 75.0 * y[k]) };
    let what = format!("{softness:.1?} {halo:.1?} soft, {large:.2} large, leaning {lean:.4?}, {past:.0} past");
    (told_with(cuts, softness, halo), aside(&middle, place), what)
}

/// What of it a frame so large has from that place on, as much as a frame of these tests.
fn in_a_frame(sketch: &Sketch, plane: Plane, frame: (u32, u32), (left, top): (u32, u32), bench: &mut Bench) -> Vec<u8> {
    let mut all = vec![0u8; (WIDE * HIGH * 4) as usize];
    let Some(drawn) = sketch::drawn(&[Moment { sketch, plane, weight: 1.0 }], frame, bench) else { return all };
    let across = drawn.picture.width() as usize;
    for (y, row) in drawn.picture.data().chunks_exact(across * 4).enumerate() {
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            let (x, y) = ((drawn.at.0 + x as u32).wrapping_sub(left), (drawn.at.1 + y as u32).wrapping_sub(top));
            if x < WIDE && y < HIGH {
                all[((y * WIDE + x) * 4) as usize..][..4].copy_from_slice(pixel);
            }
        }
    }
    all
}

fn going(plane: &Plane, m: u32, many: u32) -> Plane {
    let t = (f64::from(m) / f64::from(many) - 0.5) * (f64::from(many) / 8.0).min(1.0);
    Plane { x: [plane.x[0], plane.x[1] + 0.3 * t, plane.x[2]], at: [plane.at[0] + 30.0 * t, plane.at[1] - 14.0 * t, 1.0 + 0.1 * t], ..*plane }
}

/// The card draws what the processor does, wherever the camera looks from, however soft it
/// is, and at however many moments; all of them side by side, and none in another's way.
#[test]
fn the_card_draws_what_the_processor_does() {
    let Some(card) = wavy_gpu::card() else { return };
    assert!(card.sketches(true), "the card draws no outlines");
    let sketches: Vec<(String, Sketch)> = SOFT.iter().map(|&(softness, halo)| (format!("soft {softness:?}, shade {halo:?}"), told_with(false, softness, halo))).collect();
    // (Turned round where its middle is.)
    let behind = |p: &Plane| Plane { x: p.x.map(|v| -v), y: p.y, at: std::array::from_fn(|k| p.at[k] + 200.0 * p.x[k]) };
    let mut cases = Vec::new();
    for (how, sketch) in &sketches {
        for (what, plane) in planes().into_iter().flat_map(|(what, plane)| [(what.to_string(), plane), (format!("{what}, from behind"), behind(&plane))]) {
            for many in [1, 2, 8, 23, 48] {
                let moments: Vec<Moment> = (0..many).map(|m| Moment { sketch, plane: going(&plane, m, many), weight: 1.0 / many as f32 }).collect();
                cases.push((format!("{what}, {how}, {many} moments"), moments));
            }
        }
    }
    let worst = against_the_card(card, &cases);
    assert_eq!(worst.len(), cases.len(), "not all of them are for the card");
    for (most, mean, what) in worst.iter().take(12) {
        println!("{what}: {mean:.4} on the mean, {most} at the most");
    }
    let (most, mean, what) = worst[0];
    assert!(most <= 2.0 && worst.iter().all(|w| w.1 < 0.1), "{what}: {mean:.4} on the mean, {most} at the most");
}

/// So it does past the frame's sides, and where one end lies far nearer to the camera than
/// the other: each of its pictures has nothing but what is its own.
#[test]
fn the_card_draws_the_same_past_the_frame() {
    let Some(card) = wavy_gpu::card() else { return };
    assert!(card.sketches(true), "the card draws no outlines");
    let mut dice = Dice(20_261_230);
    let thrown: Vec<(Sketch, Plane, String)> = (0..400).map(|n| thrown(&mut dice, n, n % 5 == 0, false)).collect();
    let cases: Vec<(String, Vec<Moment>)> = thrown
        .iter()
        .enumerate()
        .map(|(n, (sketch, plane, what))| {
            let many = [1, 3, 8][n % 3];
            (format!("{n}: {what}, {many} moments"), (0..many).map(|m| Moment { sketch, plane: going(plane, m, many), weight: 1.0 / many as f32 }).collect())
        })
        .collect();
    let worst = against_the_card(card, &cases);
    let some = worst.iter().filter(|(_, mean, _)| *mean >= 0.0).count();
    for (most, mean, what) in worst.iter().take(6) {
        println!("{what}: {mean:.4} on the mean, {most} at the most");
    }
    println!("{} of {} for the card, {some} of them seen", worst.len(), cases.len());
    assert!(worst.len() * 10 > cases.len() * 9 && some > 80, "{} of {}, {some} seen", worst.len(), cases.len());
    let (most, mean, what) = worst[0];
    assert!(most <= 3.0 && worst.iter().all(|(_, mean, _)| *mean < 0.3), "{what}: {mean:.4} on the mean, {most} at the most");
}

/// Each of these as the card draws it, all of them side by side, against the processor: how
/// far apart they are at the most and on the mean (less than nought where neither has any of
/// it), the farthest first. What is not for the card is left out.
fn against_the_card<'a>(card: &wavy_gpu::Card, cases: &'a [(String, Vec<Moment>)]) -> Vec<(f64, f64, &'a str)> {
    let frame = (WIDE, HIGH);
    let told: Vec<_> = cases.iter().filter_map(|(what, moments)| Some((what, moments, sketch::for_the_card(moments, frame).ok()?))).filter(|(_, _, drawing)| drawing.as_ref().is_none_or(|(drawing, _)| drawing.can_be_drawn(card.limit()))).collect();
    let mut made = Vec::new();
    for part in wavy_gpu::sketches::parted(told.iter().filter_map(|(_, _, drawing)| Some(drawing.as_ref()?.0.clone())).collect()) {
        let (say, took) = std::sync::mpsc::channel();
        let (picture, places) = card.sketched(&part, Box::new(move |ms| say.send(ms).expect("waited for"))).expect("the card takes them");
        let took = took.recv().expect("an answer");
        assert_ne!(took, wavy_gpu::sketches::Drew::Not);
        println!("{} of them in {} x {}: {took:?}", part.len(), picture.width(), picture.height());
        assert!(!picture.lost());
        made.extend(places.into_iter().zip(part).map(|(at, drawing)| (picture.clone(), at, drawing.size)));
    }
    let mut made = made.into_iter();
    let mut all = Vec::new();
    for (what, moments, drawing) in &told {
        let here = in_the_frame(moments, frame);
        let mut there = vec![0.0; here.len()];
        if let Some((_, at)) = drawing {
            let (picture, from, size) = made.next().expect("as many");
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let p = picture.pixel(from.0 + x, from.1 + y).expect("within it");
                    let to = ((at.1 + y) * WIDE + at.0 + x) as usize * 4;
                    there[to..to + 4].copy_from_slice(&[p.red(), p.green(), p.blue(), p.alpha()].map(f64::from));
                }
            }
        }
        let none = here.iter().zip(&there).all(|(a, b)| *a == 0.0 && *b == 0.0);
        let (mean, most) = if none { (-1.0, 0.0) } else { how_far(&there, &here).0 };
        all.push((most, mean, what.as_str()));
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
    all
}

/// A pack's effect that draws by itself a disc with a hole or without, that goes round in its
/// layer's box as time goes. (The card is not asked for one with a hole.)
unsafe extern "C" fn ring(pixels: *mut std::ffi::c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some(c) = Context::read(context) else { return 1 };
    let ((x0, y0), r) = the_ring(&c, wavy_sdk::value(wavy_sdk::values(v, n), 0, 0.0));
    let hole = f32::from(wavy_sdk::value(wavy_sdk::values(v, n), 1, 1.0) > 0.5);
    let rows = wavy_sdk::Pixels::new(pixels, stride);
    for y in 0..height {
        for (x, p) in rows.floats(y, width as usize * 4).chunks_exact_mut(4).enumerate() {
            let from = (x as f64 + 0.5 - x0).hypot(f64::from(y) + 0.5 - y0);
            let covered = |r: f64| (r + 0.5 - from).clamp(0.0, 1.0) as f32;
            let within = covered(r) * (1.0 - covered(r * 0.4) * hole);
            p.copy_from_slice(&[0.9, 0.5, 0.1, 1.0].map(|c| c * within));
        }
    }
    0
}
fn the_ring(c: &Context, speed: f32) -> ((f64, f64), f64) {
    let a = c.seconds * f64::from(speed);
    ((c.box_x + (0.5 + 0.25 * a.cos()) * c.box_width, c.box_y + (0.5 + 0.25 * a.sin()) * c.box_height), 0.16 * c.box_width)
}
unsafe fn tell(v: *const f32, n: i32, context: *const Context, drawing: *mut Drawing, larger: f64) -> i32 {
    let Some((c, drawing)) = Context::read(context).zip(drawing.as_mut()) else { return 0 };
    let ((x, y), r) = the_ring(&c, wavy_sdk::value(wavy_sdk::values(v, n), 0, 0.0));
    let Some(outline) = drawing.outline else { return 0 };
    let hole = wavy_sdk::value(wavy_sdk::values(v, n), 1, 1.0) > 0.5;
    for (r, cuts) in [(r * larger, 0), (r * 0.4, 1)].into_iter().take(1 + usize::from(hole)) {
        let corners = blade((x, y), (r, r), 0.0, 160);
        outline(drawing.host, corners.as_ptr().cast(), corners.len() as i32, cuts);
    }
    (drawing.near_colour, drawing.far_colour) = ([0.9, 0.5, 0.1, 1.0], [0.9, 0.5, 0.1, 1.0]);
    1
}
unsafe extern "C" fn the_ring_tells(v: *const f32, n: i32, context: *const Context, drawing: *mut Drawing) -> i32 {
    tell(v, n, context, drawing, 1.0)
}
unsafe extern "C" fn it_tells_a_larger_one(v: *const f32, n: i32, context: *const Context, drawing: *mut Drawing) -> i32 {
    tell(v, n, context, drawing, 1.2)
}

/// One that tells nothing, one that tells what it draws, and one that tells another thing.
fn rings() -> [Arc<PackEffect>; 3] {
    rings_that(wavy_sdk::WFX_MOVES_ALONE)
}
fn rings_that(also: u32) -> [Arc<PackEffect>; 3] {
    static ASKED: wavy_sdk::Shared<[wavy_sdk::Parameter; 2]> = wavy_sdk::Shared([
        wavy_sdk::number(c"speed", c"Speed", 0.0, 60.0, 0.0, 0.1, None, None),
        wavy_sdk::number(c"hole", c"Hole", 0.0, 1.0, 1.0, 1.0, None, None),
    ]);
    let flags = wavy_sdk::WFX_WHOLE_LAYER | wavy_sdk::WFX_PREMULTIPLIED | also;
    let mute = Effect { process: Some(ring), ..Effect::new(c"Ring", c"Ring", c"Another's", 4, flags, &ASKED.0) };
    [mute, mute.drawing(the_ring_tells), mute.drawing(it_tells_a_larger_one)]
        .map(|e| Arc::new(packs::make(&e, std::path::Path::new("ring.wfx")).unwrap_or_else(|why| panic!("{why}"))))
}

/// The frame `finer` times as large as it is.
fn seen(e: &Arc<PackEffect>, layers: &[Layer], frame: f64, finer: u32) -> Vec<f64> {
    let s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.iter().cloned().map(Arc::new).collect(), ..Scene::default() };
    let mut r = Renderer::new();
    r.packs = Arc::new(Packs::of(e.clone()));
    r.motion_blur = true;
    let drawn: Pixmap = r.render(&s, frame, WIDE * finer, HIGH * finer);
    made_smaller(&drawn.data().iter().map(|v| f64::from(*v)).collect::<Vec<f64>>(), finer)
}

/// A picture `by` times as large as the frame made as large as that.
fn made_smaller(fine: &[f64], by: u32) -> Vec<f64> {
    let (by, wide) = (by as usize, WIDE as usize);
    let mut small = vec![0.0; (WIDE * HIGH * 4) as usize];
    for (k, v) in fine.iter().enumerate() {
        let (x, y) = (k / 4 % (wide * by) / by, k / 4 / (wide * by) / by);
        small[(y * wide + x) * 4 + k % 4] += v / (by * by) as f64;
    }
    small
}

/// A layer of 200 by 150 in the middle of the frame that wears it.
fn worn(speed: f64) -> Layer {
    let mut l = shape("worn", "rect", (180.0, 120.0), 0.0, [40, 90, 200, 255]);
    (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base) = (200.0, 150.0);
    l.motion_blur = true;
    wear(&mut l, "Ring");
    set(&mut l, "Ring", "speed", speed);
    l.effect_order = vec![Json::String(Wtf8::from("Ring"))];
    l
}

fn moves(l: &mut Layer, which: usize, from: f64, to: f64) {
    l.p[which].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, from);
        wavy_core::keys::set(k, 40.0, to);
    });
}

fn eye(from: f64, to: f64, fog: bool) -> Layer {
    let mut eye = Layer { id: "eye".into(), kind: "camera".into(), three_d: true, duration: 90.0, ..Layer::new() };
    (eye.p[slot::POSITION_X].base, eye.p[slot::POSITION_Y].base) = (180.0, 120.0);
    eye.p[slot::CAMERA_ZOOM].base = 400.0;
    moves(&mut eye, slot::POSITION_Z, from, to);
    if fog {
        (eye.fog_enabled, eye.fog_start, eye.fog_end, eye.fog_amount) = (true, 200.0, 700.0, 70.0);
    }
    eye
}

/// What a layer's effect tells is drawn as its picture is, and is no further than that from
/// what it is drawn three times as large: still and moving, flat and in depth, faint, in
/// fog, repeated, over another and blended with it.
#[test]
fn a_layer_drawn_from_what_it_tells_is_its_picture() {
    let [mute, tells, _] = rings();
    let deep = |speed: f64, change: &dyn Fn(&mut Layer)| {
        let mut l = worn(speed);
        l.three_d = true;
        (l.p[slot::ROTATION_X].base, l.p[slot::ROTATION_Y].base) = (35.0, -25.0);
        change(&mut l);
        l
    };
    let ground = || shape("ground", "rect", (170.0, 130.0), 190.0, [90, 160, 60, 255]);
    let (here, past) = (|| eye(-400.0, -400.0, false), || eye(-700.0, -90.0, false));
    let as_is = |_: &mut Layer| {};
    let going = |speed: f64| {
        let mut l = worn(speed);
        moves(&mut l, slot::POSITION_X, 60.0, 300.0);
        l
    };
    // (And whether it is drawn another way, telling what it draws.)
    let cases: Vec<(&str, Vec<Layer>, bool)> = vec![
        ("flat and still", vec![worn(0.0)], false),
        ("flat, going, and what it shows too", vec![going(9.0), ground()], true),
        ("in depth and still", vec![deep(0.0, &as_is), here()], true),
        ("in depth, what it shows moving", vec![deep(9.0, &as_is), here()], true),
        ("in depth, turning", vec![deep(3.0, &|l| moves(l, slot::ROTATION_Y, -60.0, 60.0)), here()], true),
        ("flown past", vec![deep(5.0, &as_is), past()], true),
        ("in fog", vec![deep(5.0, &as_is), eye(-700.0, -300.0, true)], true),
        ("faint, over another", vec![deep(9.0, &|l| l.p[slot::OPACITY].base = 0.5), here(), ground()], true),
        ("multiplied", vec![deep(9.0, &|l| l.blend_mode = "multiply".into()), here(), ground()], true),
        ("coming in", vec![deep(9.0, &|l| moves(l, slot::OPACITY, 0.0, 1.0)), here(), ground()], true),
        (
            "repeated, each later than the last",
            vec![
                deep(5.0, &|l| {
                    (l.repeater_enabled, l.repeater_copies, l.repeater_rows) = (true, 3, 2);
                    (l.repeater_position_x, l.repeater_position_y, l.repeater_row_x, l.repeater_row_y) = (90.0, 0.0, 0.0, 80.0);
                    (l.repeater_time_offset, l.repeater_row_time_offset) = (4.0, 7.0);
                }),
                past(),
            ],
            true,
        ),
    ];
    for (what, layers, another_way) in cases {
        for frame in [17.0, 34.0] {
            let [by_picture, by_telling] = [&mute, &tells].map(|e| seen(e, &layers, frame, 1));
            let fine = seen(&mute, &layers, frame, 3);
            let (between, picture, telling) = (apart(&by_picture, &by_telling), apart(&by_picture, &fine), apart(&by_telling, &fine));
            println!("{what}, frame {frame}: {:.2} and {:.0} at the most; from the finer one the picture {:.2} and {:.0}, what it tells {:.2} and {:.0}", between.0, between.1, picture.0, picture.1, telling.0, telling.1);
            if let Some(folder) = std::env::var_os("WAVY_SKETCH_PICTURES") {
                for (which, p) in [("gambar", &by_picture), ("cerita", &by_telling), ("halus", &fine)] {
                    let p = Pixmap::from_vec(p.iter().map(|v| (v + 0.5) as u8).collect(), tiny_skia::IntSize::from_wh(WIDE, HIGH).unwrap()).unwrap();
                    let _ = p.save_png(std::path::Path::new(&folder).join(format!("{} {frame} {which}.png", what.replace(',', ""))));
                }
            }
            assert_eq!(between.0 > 0.0, another_way, "{what}, frame {frame}: {between:?} apart");
            // (The finer one is no truth to the last digit: its moments lie on whole pixels
            // of its own.)
            assert!(telling.0 < picture.0 + 0.6 && telling.1 < picture.1 + 8.0, "{what}, frame {frame}: {telling:?} from the finer one, its picture {picture:?}");
        }
    }
}

/// One that is drawn through a picture of its own whatever its effect tells -- blended with
/// what lies there moment by moment, cut by another, cutting one -- is drawn as one that
/// tells nothing is: its picture made no more often than that one's.
#[test]
fn one_that_needs_its_picture_is_as_if_nothing_were_told() {
    let [mute, tells, _] = rings();
    let ground = |cut_by: &str| Layer { track_matte_id: cut_by.into(), ..shape("ground", "rect", (170.0, 130.0), 190.0, [90, 160, 60, 255]) };
    let worn_so = |speed: f64, deep: bool, mode: &str, cut_by: &str| {
        let mut l = worn(speed);
        moves(&mut l, slot::POSITION_X, 60.0, 300.0);
        (l.three_d, l.blend_mode, l.track_matte_id) = (deep, mode.into(), cut_by.into());
        l
    };
    for (speed, deep) in [(0.4, false), (0.4, true), (9.0, false), (9.0, true)] {
        let cases = [
            ("darkened", vec![worn_so(speed, deep, "darken", ""), ground("")]),
            ("cut by another", vec![worn_so(speed, deep, "", "ground"), ground("")]),
            ("cutting another", vec![worn_so(speed, deep, "", ""), ground("worn")]),
        ];
        for (what, layers) in cases {
            let [by_picture, by_telling] = [&mute, &tells].map(|e| seen(e, &layers, 17.0, 1));
            let between = apart(&by_picture, &by_telling);
            println!("{what}, {speed} a second, {}: {between:?} apart", if deep { "in depth" } else { "flat" });
            assert_eq!(between.1, 0.0, "{what}, {speed} a second, in depth {deep}");
            assert!(by_picture.iter().any(|&v| v > 0.0), "{what}: nothing there");
        }
    }
}

/// Which are drawn from what they tell: all in depth, and of the flat ones those that show
/// another thing while the shutter is open, by what their effect does or by the box it goes
/// by. One that tells nothing never is.
#[test]
fn the_flat_ones_that_show_the_same_are_left_to_their_pictures() {
    let (by_itself, by_its_box) = (rings(), rings_that(0));
    let going = |change: &dyn Fn(&mut Layer)| {
        let mut l = worn(9.0);
        moves(&mut l, slot::POSITION_X, 60.0, 300.0);
        change(&mut l);
        l
    };
    let as_is = |_: &mut Layer| {};
    let cases = [
        ("flat and still", worn(0.0), &by_itself, false),
        ("flat, going, showing the same", going(&as_is), &by_its_box, false),
        ("flat, going, what it shows moving", going(&as_is), &by_itself, true),
        ("flat, going, its box growing", going(&|l| moves(l, slot::SHAPE_WIDTH, 100.0, 300.0)), &by_its_box, true),
        ("in depth, going, showing the same", going(&|l| l.three_d = true), &by_its_box, true),
        ("in depth and still", Layer { three_d: true, ..worn(0.0) }, &by_itself, true),
    ];
    for (what, layer, [mute, tells, _], from_it) in cases {
        let s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: [Arc::new(layer)].into_iter().collect(), ..Scene::default() };
        for (e, expected) in [(tells, from_it), (mute, false)] {
            let mut r = Renderer::new();
            r.packs = Arc::new(Packs::of(e.clone()));
            r.motion_blur = true;
            assert_eq!(r.told_alone(&s, 0, 17.0, (WIDE, HIGH)), expected, "{what}");
        }
    }
}

/// The frame drawn without blur at so many moments of its shutter, on the mean: what it
/// shows with it.
fn at_moments(e: &Arc<PackEffect>, layers: &[Layer], frame: f64, many: usize) -> Vec<f64> {
    let s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.iter().cloned().map(Arc::new).collect(), ..Scene::default() };
    let mut r = Renderer::new();
    r.packs = Arc::new(Packs::of(e.clone()));
    r.motion_blur = false;
    let mut mean = vec![0.0; (WIDE * HIGH * 4) as usize];
    for k in 0..many {
        let drawn = r.render(&s, s.shutter_moment(frame, k, many), WIDE, HIGH);
        mean.iter_mut().zip(drawn.data()).for_each(|(mean, v)| *mean += f64::from(*v) / many as f64);
    }
    mean
}

/// Some that tell what they draw and go by one another while the shutter is open are seen as
/// they are meanwhile -- where one has gone as another comes, one of them is there all the
/// time --, by the processor and by the card; whatever else there is out of sight.
#[test]
fn those_that_go_by_one_another_are_seen_so() {
    let [mute, tells, _] = rings();
    // (So many pixels a frame, at that place at the frame looked at.)
    let flies = |k: usize, (x, y): (f64, f64), by: f64, deep: bool| {
        let mut l = worn(3.0 + k as f64);
        l.id = format!("flies {k}").as_str().into();
        moves(&mut l, slot::POSITION_X, x - 20.0 * by, x + 20.0 * by);
        l.p[slot::POSITION_Y].base = y;
        l.three_d = deep;
        l
    };
    let after = |by: f64, deep: bool| (0..6).map(|k| flies(k, (40.0 + 52.0 * k as f64, 90.0 + 30.0 * (k % 3) as f64), by, deep)).collect::<Vec<Layer>>();
    let against = || (0..6).map(|k| flies(k, (90.0 + 34.0 * k as f64, 120.0), [84.0, -84.0][k % 2], false)).collect::<Vec<Layer>>();
    // (Drawn at fewer moments than those it lies between.)
    let slow = || {
        let between = |k: usize| {
            let mut l = flies(10 + k, (66.0 + 52.0 * k as f64, 60.0 + 30.0 * (k % 3) as f64), 1.0, false);
            set(&mut l, "Ring", "speed", 0.0);
            l
        };
        after(84.0, false).into_iter().enumerate().flat_map(|(k, l)| [l, between(k)]).collect::<Vec<Layer>>()
    };
    let eye = || eye(-400.0, -400.0, false);
    let cases: Vec<(&str, Vec<Layer>)> = vec![
        ("after one another", after(84.0, false)),
        ("slow ones between", slow()),
        ("against one another", against()),
        ("in depth", after(60.0, true)),
        ("not far", after(14.0, false)),
    ];
    for (what, all) in cases {
        let ground = shape("ground", "rect", (170.0, 130.0), 230.0, [30, 60, 190, 255]);
        // Those next to one another; one between them that goes by out of sight; and each by
        // itself, with a speck between it and the next.
        let speck = |k: usize| shape(&format!("speck {k}"), "rect", (4.0, 4.0), 4.0, [255, 255, 255, 255]);
        let with = |between: &dyn Fn(usize) -> Option<Layer>, last: Option<Layer>| -> Vec<Layer> {
            all.iter().enumerate().flat_map(|(k, l)| [Some(l.clone()), between(k)]).flatten().chain(last).chain([ground.clone(), eye()]).collect()
        };
        let next = with(&|_| None, Some(speck(0)));
        let unseen = with(&|k| (k % 2 == 0).then(|| flies(20 + k, (100.0, 4000.0), 84.0, false)), Some(speck(0)));
        let parted = with(&|k| Some(speck(k)), None);
        let truth = at_moments(&mute, &next, 20.0, 64);
        let [drawn, alone, as_before] = [(&tells, &next), (&tells, &parted), (&mute, &next)].map(|(e, layers)| seen(e, layers, 20.0, 1));
        let [off, off_alone, off_before] = [&drawn, &alone, &as_before].map(|drawn| apart(drawn, &truth));
        println!("{what}: {:.2} and {:.0} at the most; each by itself {:.2} and {:.0}; drawn at each moment {:.2} and {:.0}", off.0, off.1, off_alone.0, off_alone.1, off_before.0, off_before.1);
        assert!(off.0 < off_before.0 + 0.2 && off.1 < off_before.1 + 12.0, "{what}: {off:?} from what it is, {off_before:?} drawn at each moment");
        if what != "not far" {
            assert!(off.0 < 0.6 * off_alone.0 && off.1 < 0.5 * off_alone.1, "{what}: {off:?}, each by itself {off_alone:?}");
        }
        assert_eq!(seen(&tells, &unseen, 20.0, 1), drawn, "{what}: one out of sight parts them");
        if wavy_gpu::card().is_some() {
            let on = |on: bool| {
                crate::card::THERE.with(|t| t.set(on));
                crate::staged::THERE.with(|t| t.set(on));
            };
            // (Without the hole, which the card is not asked for.)
            let mut next = next;
            next.iter_mut().filter(|l| l.applied_effects.contains("Ring")).for_each(|l| set(l, "Ring", "hole", 0.0));
            let drawn = seen(&tells, &next, 20.0, 1);
            crate::flock::ASKED.with(|asked| asked.set(0));
            on(true);
            let there = seen(&tells, &next, 20.0, 1);
            on(false);
            let off = apart(&there, &drawn);
            println!("{what}, by the card: {:.3} and {:.0} at the most", off.0, off.1);
            assert_eq!(crate::flock::ASKED.with(std::cell::Cell::get), 1, "{what}: it was not asked at once");
            assert!(off.0 < 0.6 && off.1 <= 4.0, "{what}: the card's {off:?} from the processor's");
        }
    }
}

/// Whatever lies between those that are told, the card draws them all at once, and what it
/// draws is no other for it: those next to one another and those by themselves, laid as they are
/// or multiplied with what is beneath, in a group and out of it. What is not seen is not asked
/// for.
#[test]
fn what_lies_apart_the_card_draws_at_once() {
    // (Waited for: what it draws them by is made ready meanwhile.)
    if !wavy_gpu::card().is_some_and(|card| card.sketches(true)) {
        return;
    }
    let [_, tells, _] = rings();
    let speck = |k: usize| shape(&format!("speck {k}"), "rect", (30.0 + 9.0 * k as f64, 60.0), 6.0, [255, 200, 90, 40]);
    // (So many pixels in the forty frames.)
    let told = |k: usize, speed: f64, by: f64| {
        let mut l = worn(speed);
        set(&mut l, "Ring", "hole", 0.0);
        l.id = format!("told {k}").as_str().into();
        let from = 60.0 + 34.0 * k as f64;
        moves(&mut l, slot::POSITION_X, from, from + by);
        l
    };
    let but = |mut l: Layer, change: &dyn Fn(&mut Layer)| {
        change(&mut l);
        l
    };
    let within = |l: Layer| but(l, &|l| l.group_id = "group".into());
    let group = Layer { id: "group".into(), kind: "group".into(), duration: 90.0, ..Layer::new() };
    let layers = vec![
        told(0, 9.0, 400.0),
        told(1, 7.0, -300.0),
        speck(0),
        but(told(2, 9.0, 80.0), &|l| l.blend_mode = "multiply".into()),
        speck(1),
        but(told(3, 5.0, 60.0), &|l| l.visible = false),
        but(told(4, 5.0, 60.0), &|l| l.p[slot::OPACITY].base = 0.0),
        but(told(5, 5.0, 60.0), &|l| l.start = 60.0),
        told(6, 6.0, 90.0),
        within(told(7, 8.0, 120.0)),
        within(speck(2)),
        within(told(3, 8.0, 260.0)),
        group,
        shape("ground", "rect", (170.0, 130.0), 230.0, [255, 230, 190, 60]),
    ];
    let on = |on: bool| {
        crate::card::THERE.with(|t| t.set(on));
        crate::staged::THERE.with(|t| t.set(on));
    };
    let drawn = |alone: bool| {
        crate::flock::ONE_BY_ONE.with(|one| one.set(alone));
        crate::flock::ASKED.with(|asked| asked.set(0));
        let seen = seen(&tells, &layers, 20.0, 1);
        crate::flock::ONE_BY_ONE.with(|one| one.set(false));
        (seen, crate::flock::ASKED.with(std::cell::Cell::get))
    };
    let here = seen(&tells, &layers, 20.0, 1);
    on(true);
    let [(at_once, few), (one_by_one, many)] = [false, true].map(drawn);
    on(false);
    assert_eq!((few, many), (2, 5), "a flock of the frame's own and one of the group's");
    assert!(at_once == one_by_one, "{:?} apart", apart(&at_once, &one_by_one));
    let off = apart(&at_once, &here);
    assert!(off.0 < 0.6 && off.1 <= 4.0, "{off:?} from the processor's");
}

/// The birds and plants the program comes with draw what they tell, at whatever settings.
#[test]
fn the_shadow_play_draws_what_it_tells() {
    let Some(built) = packs() else { return };
    let mut bench = Bench::default();
    for id in ["Bird", "Plant"] {
        let Some(e) = built.effects.iter().find(|e| e.id == id) else { continue };
        let mut dice = Dice(20_261_225);
        let mut told = 0;
        for (n, (what, values)) in settings_of(e, &mut dice, 20).into_iter().enumerate() {
            let when = ([1.0, 0.5, 1.7, 0.25][n % 4], [41.0, 0.0, 237.0][n % 3]);
            let Some((mean, plainly)) = apart_from_told(e, &values, when, &mut bench) else { continue };
            told += 1;
            println!("{id} {what} at {when:?}: {mean:.3} on the mean, {:.3} % plainly", plainly * 100.0);
            assert!(mean < 2.0 && plainly < 0.02, "{id} {what} at {when:?}: {mean:.2} on the mean, {:.2} % plainly", plainly * 100.0);
        }
        assert!(told > 15, "{id}: {told} told");
    }
}

/// The check of an effect finds one that tells of something else than it draws.
#[test]
fn the_check_finds_one_that_tells_another_thing() {
    let [mute, tells, another] = rings();
    let said = |e: &PackEffect| told_drawn(e).map(|found| found.problems.len());
    assert_eq!([&mute, &tells, &another].map(|e| said(e)), [None, Some(0), Some(1)]);
}
