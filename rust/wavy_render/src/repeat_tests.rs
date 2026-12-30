//! A Repeater's rows and the time its copies run late, held against what they
//! stand for: a layer of its own for every copy, placed by hand and moved in time.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};

use crate::follow_tests::{keyed, packs, set, shape, wear};
use crate::{staged, Renderer};

const WIDE: u32 = 360;
const HIGH: u32 = 240;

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

fn scene(layers: Vec<Layer>) -> Scene {
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 120, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
}

/// So many copies across and down, so far from one another, each so many frames
/// behind the one before it and the one above.
fn repeated(mut l: Layer, (across, rows): (i32, i32), (x, y): (f64, f64), (late, row_late, round): (f64, f64, f64)) -> Layer {
    l.repeater_enabled = true;
    (l.repeater_copies, l.repeater_rows) = (across, rows);
    (l.repeater_position_x, l.repeater_position_y) = (x, 0.0);
    (l.repeater_row_x, l.repeater_row_y) = (0.0, y);
    (l.repeater_time_offset, l.repeater_row_time_offset, l.repeater_time_loop) = (late, row_late, round);
    l
}

/// Every copy a layer of its own, the first of them the lowest, so much later on the
/// timeline and moved to its place: along the layer's own axes, by its anchor; or, as
/// whoever does it by hand would, by its position.
fn by_hand(s: &Scene, frame: f64) -> Scene {
    let mut out = s.clone();
    out.layers.clear();
    for l in &s.layers {
        if !l.repeater_enabled {
            out.layers.push(l.clone());
            continue;
        }
        let (across, rows) = l.repeated();
        let mut copies = Vec::new();
        for (row, column) in (0..rows).flat_map(|r| (0..across).map(move |c| (r, c))) {
            let Some(mut late) = l.lateness(column, row, frame - l.start) else { continue };
            // (One that goes round while the shutter is open is begun a round before:
            // the same for all that comes back to where it was.)
            if frame - l.start - late < 1.0 {
                late -= l.repeater_time_loop;
            }
            let mut own = Layer::clone(l);
            own.id = Wtf8::from(format!("{} {row} {column}", l.id));
            own.repeater_enabled = false;
            own.start += late;
            let ((x, y), z, angle, scale) = crate::repeater_copy(l, row * across + column);
            assert!(angle == 0.0 && scale == 1.0, "a copy that is only moved");
            let flat = l.p[slot::ROTATION].at_rest(l.duration) == 0.0 && l.p[slot::SCALE_X].at_rest(l.duration) == 1.0;
            if l.repeater_runs_late() && flat {
                // (Lying on the ground, a step down its own way goes into the depth.)
                let (y, z) = if l.p[slot::ROTATION_X].base == 90.0 { (-z, y) } else { (y, z) };
                for (which, by) in [(slot::POSITION_X, x), (slot::POSITION_Y, y), (slot::POSITION_Z, z)] {
                    own.p[which].base += by;
                    own.p[which].keys.edit(|keys| keys.keys_mut().iter_mut().for_each(|key| key.value += by));
                }
            } else {
                for (which, by) in [(slot::ANCHOR_X, x), (slot::ANCHOR_Y, y), (slot::ANCHOR_Z, z)] {
                    own.p[which].base -= by;
                }
            }
            copies.push(Arc::new(own));
        }
        copies.reverse();
        out.layers.append(&mut copies);
    }
    out
}

/// How far two frames are apart: in the mean, at most, and how many values in a
/// thousand by more than eight.
fn apart(a: &Pixmap, b: &Pixmap) -> (f64, u8, f64) {
    let each = || a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b));
    let many = a.data().len() as f64;
    (each().map(f64::from).sum::<f64>() / many, each().max().unwrap_or(0), each().filter(|v| *v > 8).count() as f64 * 1000.0 / many)
}

fn drawn(s: &Scene, frame: f64) -> Pixmap {
    let mut r = Renderer::new();
    if let Some(packs) = packs() {
        r.packs = packs;
    }
    r.motion_blur = true;
    r.render(s, frame, WIDE, HIGH)
}

/// The two put into the folder WAVY_REPEAT_PICTURES names, to be looked at.
fn keep(name: &str, own: &Pixmap, hand: &Pixmap) {
    if let Some(folder) = std::env::var_os("WAVY_REPEAT_PICTURES") {
        let file = |what: &str| std::path::Path::new(&folder).join(format!("{name} {what}.png"));
        own.save_png(file("own")).unwrap();
        hand.save_png(file("by hand")).unwrap();
    }
}

/// The Repeater against the layers made by hand, here and on the card: no further
/// apart than so.
fn hold(name: &str, s: &Scene, frames: &[f64], (mean, many): (f64, f64)) {
    let mut worst = [(0.0f64, 0u8, 0.0f64); 2];
    for there in [false, true] {
        let _there = if there { There::new() } else { None };
        if there && _there.is_none() {
            continue;
        }
        for &frame in frames {
            let (own, hand) = (drawn(s, frame), drawn(&by_hand(s, frame), frame));
            assert!(hand.data().iter().any(|v| *v > 60), "{name}: something to be seen at {frame}");
            let far = apart(&own, &hand);
            keep(&format!("{name} {frame} {}", if there { "card" } else { "here" }), &own, &hand);
            let w = &mut worst[usize::from(there)];
            *w = (w.0.max(far.0), w.1.max(far.1), w.2.max(far.2));
            assert!(far.0 <= mean && far.2 <= many, "{name} at {frame}, {}: {far:?} apart", if there { "on the card" } else { "here" });
        }
    }
    println!("{name}: here {:?}, on the card {:?}", worst[0], worst[1]);
}

/// Keys at 0 and 30 frames.
fn moves(l: &mut Layer, which: usize, from: f64, to: f64) {
    l.p[which].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, from);
        wavy_core::keys::set(k, 30.0, to);
    });
}

fn dot() -> Layer {
    let mut l = shape("dots", "circle", (40.0, 36.0), 36.0, [240, 120, 60, 255]);
    l.duration = 110.0;
    l.motion_blur = true;
    moves(&mut l, slot::SCALE_X, 0.0, 1.0);
    moves(&mut l, slot::SCALE_Y, 0.0, 1.0);
    moves(&mut l, slot::OPACITY, 0.2, 1.0);
    l
}

/// The Main seen through a camera, its layer lying on the ground.
fn on_the_ground(mut l: Layer) -> Vec<Layer> {
    let mut eye = Layer::new();
    eye.id = "eye".into();
    eye.kind = "camera".into();
    eye.duration = 120.0;
    eye.three_d = true;
    eye.p[slot::POSITION_X].base = 180.0;
    eye.p[slot::POSITION_Y].base = 60.0;
    eye.p[slot::CAMERA_ZOOM].base = 340.0;
    eye.p[slot::ROTATION_X].base = -14.0;
    eye.p[slot::POSITION_Z].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, -340.0);
        wavy_core::keys::set(k, 60.0, 260.0);
    });
    l.three_d = true;
    l.p[slot::POSITION_Y].base = 190.0;
    l.p[slot::ROTATION_X].base = 90.0;
    vec![eye, l]
}

#[test]
fn rows_are_layers_placed_by_hand() {
    let mut l = shape("grid", "star", (50.0, 40.0), 40.0, [90, 200, 240, 255]);
    l.p[slot::OUTER_RADIUS].base = 20.0;
    l.p[slot::INNER_RADIUS].base = 9.0;
    hold("rows", &scene(vec![repeated(l.clone(), (6, 4), (50.0, 52.0), (0.0, 0.0, 0.0))]), &[5.0], (0.01, 0.0));
    let mut glowing = l.clone();
    glowing.glow = 6.0;
    hold("rows that glow", &scene(vec![repeated(glowing, (6, 4), (50.0, 52.0), (0.0, 0.0, 0.0))]), &[5.0], (0.02, 0.0));
    hold("rows on the ground", &scene(on_the_ground(repeated(l, (6, 9), (56.0, 60.0), (0.0, 0.0, 0.0)))), &[5.0, 33.0], (0.02, 0.2));
}

#[test]
fn copies_that_run_late_are_layers_moved_in_time() {
    let dots = repeated(dot(), (7, 5), (46.0, 42.0), (1.5, 2.0, 0.0));
    hold("dots", &scene(vec![dots]), &[3.0, 9.0, 20.0, 34.0], (0.02, 0.1));
    // Letters, and the time a duplicate begins and ends.
    let mut words = Layer::new();
    words.id = "words".into();
    words.kind = "text".into();
    words.text = "wave".into();
    words.duration = 24.0;
    words.motion_blur = true;
    words.p[slot::POSITION_Y].base = 40.0;
    moves(&mut words, slot::POSITION_X, 60.0, 110.0);
    moves(&mut words, slot::OPACITY, 0.0, 1.0);
    let words = repeated(words, (3, 4), (90.0, 50.0), (3.0, 4.0, 0.0));
    hold("words", &scene(vec![words]), &[6.0, 14.0, 23.0], (0.05, 0.3));
}

/// Effects with keys, effects that move by themselves, an opacity and a blend.
#[test]
fn what_runs_late_wears_the_effects_of_then() {
    if packs().is_none() {
        return;
    }
    let mut l = shape("worn", "rect", (60.0, 60.0), 60.0, [250, 210, 80, 255]);
    l.motion_blur = true;
    l.duration = 100.0;
    wear(&mut l, "Wave Warp");
    set(&mut l, "Wave Warp", "height", 9.0);
    let l = repeated(l, (4, 3), (76.0, 70.0), (3.0, 5.0, 0.0));
    hold("an effect that moves by itself", &scene(vec![l.clone()]), &[4.0, 21.0], (0.05, 0.3));
    let mut keyed_one = l.clone();
    keyed_one.applied_effects = Default::default();
    keyed_one.surface_effects = Default::default();
    wear(&mut keyed_one, "Twirl");
    keyed(&mut keyed_one, "Twirl/angle", 0.0, 260.0);
    hold("an effect with keys", &scene(vec![keyed_one]), &[12.0, 28.0], (0.05, 0.3));
    let mut blended = l;
    blended.blend_mode = "add".into();
    blended.p[slot::OPACITY].base = 0.6;
    let ground = shape("ground", "rect", (180.0, 120.0), 500.0, [40, 60, 120, 255]);
    hold("blended", &scene(vec![blended, ground]), &[16.0], (0.1, 0.5));
}

#[test]
fn a_field_on_the_ground_is_layers_moved_in_time() {
    if packs().is_none() {
        return;
    }
    let mut bird = shape("birds", "rect", (60.0, 0.0), 90.0, [0, 0, 0, 0]);
    bird.motion_blur = true;
    bird.duration = 110.0;
    wear(&mut bird, "Bird");
    set(&mut bird, "Bird", "size", 34.0);
    set(&mut bird, "Bird", "speed", 2.5);
    set(&mut bird, "Bird", "beat", 1.0);
    let s = scene(on_the_ground(repeated(bird, (5, 7), (80.0, 70.0), (2.0, 3.0, 12.0))));
    // Each is a picture seen from far or near, and smaller from top to bottom than
    // across: held against what is there. The layers by hand are drawn from the outlines
    // the bird tells, and are nearer to that than any picture of it.
    for there in [false, true] {
        let _there = if there { There::new() } else { None };
        if there && _there.is_none() {
            continue;
        }
        for frame in [2.0, 31.0] {
            let hand = by_hand(&s, frame);
            let (own, layers, truth) = (drawn(&s, frame), drawn(&hand, frame), as_it_is(&hand, frame));
            keep(&format!("birds {frame} {}", if there { "card" } else { "here" }), &own, &layers);
            keep(&format!("birds {frame} truth"), &truth, &truth);
            let (own, layers) = (apart(&own, &truth), apart(&layers, &truth));
            println!("birds at {frame}: {own:?} from what is there, layers by hand {layers:?}");
            assert!(own.0 < 0.2 && own.1 <= 30 && own.2 < 2.6, "at {frame}: {own:?}");
            // (The mean of spells of the shutter, each in whole numbers, is some hundredths off.)
            assert!(layers.0 <= own.0 + 0.03 && layers.1 <= 16, "layers by hand at {frame}: {layers:?}, those repeated {own:?}");
        }
    }
}

/// A frame drawn four times as large each way, and made as small as it is to be.
fn as_it_is(s: &Scene, frame: f64) -> Pixmap {
    const BY: u32 = 4;
    let mut r = Renderer::new();
    if let Some(packs) = packs() {
        r.packs = packs;
    }
    r.motion_blur = true;
    let large = r.render(s, frame, WIDE * BY, HIGH * BY);
    let mut out = Pixmap::new(WIDE, HIGH).unwrap();
    for (k, v) in out.data_mut().iter_mut().enumerate() {
        let (x, y, c) = (k as u32 / 4 % WIDE, k as u32 / 4 / WIDE, k as u32 % 4);
        let under = (0..BY * BY).map(|n| u32::from(large.data()[(((y * BY + n / BY) * WIDE * BY + x * BY + n % BY) * 4 + c) as usize]));
        *v = ((under.sum::<u32>() + BY * BY / 2) / (BY * BY)) as u8;
    }
    out
}

/// Copies a whole round apart show the same moment, and none is missing before the
/// layer has run that long.
#[test]
fn a_loop_has_every_copy_there_from_the_first_frame() {
    let mut l = dot();
    l.motion_blur = false;
    let s = scene(vec![repeated(l, (6, 1), (50.0, 0.0), (5.0, 0.0, 15.0))]);
    for frame in [0.0, 7.0, 40.0] {
        let made = drawn(&s, frame);
        keep(&format!("a loop {frame}"), &made, &made);
        let cell = |k: u32| -> Vec<u8> {
            let left = (15 + 50 * k) as usize * 4;
            (0..80).flat_map(|y| made.data()[y * WIDE as usize * 4 + left..][..50 * 4].to_vec()).collect()
        };
        for k in 0..3 {
            assert_eq!(cell(k), cell(k + 3), "copies {k} and {} at {frame}", k + 3);
        }
        assert!((1..3).all(|k| cell(k).iter().any(|v| *v > 0)), "all there at {frame}");
    }
    hold("a loop with its shutter open", &scene(vec![repeated(dot(), (6, 3), (50.0, 60.0), (5.0, 2.0, 15.0))]), &[8.0, 40.0], (0.05, 0.3));
    // What comes back to where it was goes round without a jump, the shutter being
    // open as well.
    let mut l = shape("turns", "rect", (40.0, 36.0), 30.0, [240, 120, 60, 255]);
    (l.motion_blur, l.duration) = (true, 110.0);
    l.p[slot::ROTATION].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 0.0);
        wavy_core::keys::set(k, 110.0, 110.0 * 24.0);
    });
    hold("a loop of a whole turn", &scene(vec![repeated(l, (6, 3), (50.0, 60.0), (5.0, 2.0, 15.0))]), &[0.0, 7.0, 10.0], (0.05, 0.3));
}

/// A group is moved in time with all that is in it, and what hangs from the layer
/// or looks at it finds it where it lies.
#[test]
fn a_group_runs_late_with_all_that_is_in_it() {
    let mut group = Layer::new();
    group.id = "group".into();
    group.kind = "group".into();
    group.duration = 100.0;
    group.group_box = [20.0, 20.0, 60.0, 50.0];
    group.group_fitted = true;
    let group = repeated(group, (4, 3), (84.0, 70.0), (4.0, 3.0, 0.0));
    let mut inside = dot();
    inside.group_id = "group".into();
    inside.motion_blur = false;
    let mut second = shape("second", "rect", (62.0, 40.0), 18.0, [80, 160, 250, 255]);
    second.group_id = "group".into();
    second.duration = 100.0;
    moves(&mut second, slot::ROTATION, 0.0, 180.0);
    let s = scene(vec![group, inside, second]);
    let made = |s: &Scene| drawn(s, 17.0);
    // By hand: a group and what is in it for each.
    let mut hand = s.clone();
    hand.layers.clear();
    let l = &s.layers[0];
    for (row, column) in (0..3).flat_map(|r| (0..4).map(move |c| (r, c))).collect::<Vec<_>>().into_iter().rev() {
        let Some(late) = l.lateness(column, row, 17.0) else { continue };
        let ((x, y), ..) = crate::repeater_copy(l, row * 4 + column);
        for k in 0..3 {
            let mut own = Layer::clone(&s.layers[k]);
            own.id = Wtf8::from(format!("{} {row} {column}", own.id));
            own.start += late;
            if k == 0 {
                own.repeater_enabled = false;
                own.p[slot::POSITION_X].base += x;
                own.p[slot::POSITION_Y].base += y;
            } else {
                own.group_id = Wtf8::from(format!("group {row} {column}"));
            }
            hand.layers.push(Arc::new(own));
        }
    }
    let (own, hand) = (made(&s), made(&hand));
    keep("a group", &own, &hand);
    let far = apart(&own, &hand);
    println!("a group: {far:?} apart");
    assert!(far.0 < 0.05 && far.2 < 0.5, "{far:?} apart");
}

/// Words that an expression writes are those it wrote then, though it goes by the
/// Main's own time.
#[test]
fn an_expression_sees_the_time_its_copy_shows() {
    let mut words = Layer::new();
    words.id = "clock".into();
    words.kind = "text".into();
    words.text = "0".into();
    words.duration = 100.0;
    words.start = 2.0;
    words.p[slot::POSITION_X].base = 40.0;
    words.p[slot::POSITION_Y].base = 60.0;
    let typed = repeated(words, (4, 2), (80.0, 90.0), (3.0, 10.0, 0.0));
    let mut clock = typed.clone();
    clock.extra.insert("textExpression", Json::String("Math.round(time * 30)".into()));
    for frame in [9.0, 25.0] {
        let own = drawn(&scene(vec![clock.clone()]), frame);
        let mut hand = by_hand(&scene(vec![typed.clone()]), frame);
        for l in &mut hand.layers {
            let l = Arc::make_mut(l);
            l.text = Wtf8::from(format!("{}", frame - (l.start - 2.0)));
        }
        let hand = drawn(&hand, frame);
        keep(&format!("words by an expression {frame}"), &own, &hand);
        let far = apart(&own, &hand);
        assert!(hand.data().iter().any(|v| *v > 60) && far.0 < 0.02, "{far:?} apart at {frame}");
    }
}

/// A layer that stands still, turned and scaled, has its copies where they are with
/// no time between them.
#[test]
fn copies_stand_where_they_stood_before_they_ran_late() {
    let mut l = shape("turned", "rect", (150.0, 90.0), 30.0, [120, 220, 140, 255]);
    l.p[slot::ROTATION].base = 25.0;
    (l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (0.8, 1.3);
    let still = repeated(l, (3, 3), (60.0, 40.0), (0.0, 0.0, 0.0));
    let mut late = still.clone();
    late.repeater_time_offset = 0.5;
    for three_d in [false, true] {
        let made = |l: &Layer| {
            let mut l = l.clone();
            (l.three_d, l.p[slot::ROTATION_Y].base, l.repeater_row_z) = (three_d, 30.0, 25.0);
            drawn(&scene(vec![l]), 20.0)
        };
        let (own, hand) = (made(&late), made(&still));
        keep(&format!("as they stood, {}", if three_d { "3D" } else { "2D" }), &own, &hand);
        let far = apart(&own, &hand);
        assert!(far.0 < 0.05 && far.1 < 40, "{far:?} apart, 3D {three_d}");
    }
}
