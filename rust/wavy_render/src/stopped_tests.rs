//! A frame no longer wanted is given up at one of the places where the renderer asks
//! whether it still is (`Renderer::stopped`): the playhead moved on, or a drag did. At
//! whichever of them that is, nothing of it is left that the next frame would show, and
//! nothing that ends the program. (0.58.1 closed itself where that was while the effects
//! of a layer in the camera's fog were being looked at: the box the layer had drawn in on
//! its own picture was taken for one on a smaller.)

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::{slot, Layer, Scene};

use crate::follow_tests::{keyed, packs, shape, wear};
use crate::packs::Packs;
use crate::{lay, Renderer};

const WIDE: u32 = 320;
const HIGH: u32 = 180;
const FRAME: f64 = 10.0;
/// The places a scene's frame is given up at, at most: every one of them, or so many
/// spread over all.
const PLACES: usize = 120;

thread_local! {
    /// How often this thread's renderers have asked, and the flag that is set as they
    /// ask for the so-manieth time.
    static ASKED: Cell<usize> = const { Cell::new(0) };
    static STOP: RefCell<Option<(usize, Arc<AtomicBool>)>> = const { RefCell::new(None) };
}

/// One asks whether its frame is still wanted.
pub(crate) fn asked() {
    ASKED.set(ASKED.get() + 1);
    STOP.with_borrow(|stop| {
        if let Some((_, stop)) = stop.as_ref().filter(|(at, _)| *at == ASKED.get()) {
            stop.store(true, Ordering::Relaxed);
        }
    });
}

fn renderer(packs: &Arc<Packs>) -> Renderer {
    let mut r = Renderer::new();
    r.set_packs(packs.clone());
    // All of it on this thread, to be counted.
    r.set_sample_lanes(false);
    r
}

fn scene(layers: Vec<Layer>) -> Scene {
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
}

/// A square going by whose effect turns it about as it goes: whether that shows while the
/// shutter is open is looked at, on pictures a quarter as large as the frame.
fn turning(id: &str, side: f64) -> Layer {
    let mut l = shape(id, "rect", (150.0, 90.0), side, [230, 120, 40, 255]);
    l.motion_blur = true;
    l.p[slot::POSITION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 60.0);
        wavy_core::keys::set(k, 30.0, 260.0);
    });
    wear(&mut l, "Twirl");
    keyed(&mut l, "Twirl/angle", 0.0, 900.0);
    l
}

/// A camera, its fog in all there is before it.
fn in_fog() -> Layer {
    let mut camera = Layer::new();
    camera.id = "camera".into();
    camera.kind = "camera".into();
    camera.three_d = true;
    camera.duration = 90.0;
    camera.p[slot::POSITION_X].base = f64::from(WIDE) / 2.0;
    camera.p[slot::POSITION_Y].base = f64::from(HIGH) / 2.0;
    camera.p[slot::POSITION_Z].base = -600.0;
    camera.p[slot::CAMERA_ZOOM].base = 600.0;
    camera.dof_enabled = false;
    camera.fog_enabled = true;
    (camera.fog_start, camera.fog_end, camera.fog_amount) = (100.0, 1400.0, 70.0);
    camera
}

fn deep(mut l: Layer) -> Layer {
    l.three_d = true;
    l
}

fn scenes() -> Vec<(&'static str, Scene)> {
    let ground = || shape("ground", "rect", (150.0, 100.0), 400.0, [40, 70, 160, 255]);
    // Higher than the frame, and so than the small pictures it is looked at on.
    let high = || deep(turning("high", 290.0));
    let mut glows = deep(shape("glows", "circle", (170.0, 90.0), 260.0, [250, 220, 90, 255]));
    glows.glow = 24.0;
    glows.motion_blur = true;
    glows.p[slot::POSITION_Y].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, 20.0);
        wavy_core::keys::set(k, 30.0, 190.0);
    });
    let mut copies = turning("copies", 200.0);
    copies.repeater_enabled = true;
    copies.repeater_copies = 4;
    copies.repeater_position_x = 21.0;
    copies.repeater_rotation = 11.0;
    let mut far = deep(copies.clone());
    far.id = "far".into();
    let mut cut = turning("cut", 230.0);
    cut.track_matte_id = "matte".into();
    let mut matte = turning("matte", 200.0);
    matte.kind = "text".into();
    matte.text = "Arus".into();
    matte.font_size = 90.0;
    let mut blended = turning("blended", 240.0);
    blended.blend_mode = "multiply".into();
    let mut trails = turning("trails", 210.0);
    wear(&mut trails, "Time Trails");
    let mut group = Layer::new();
    group.id = "group".into();
    group.kind = "group".into();
    group.duration = 90.0;
    group.blur = 9.0;
    let mut inside = turning("inside", 220.0);
    inside.group_id = "group".into();
    vec![
        ("in the fog", scene(vec![in_fog(), high(), ground()])),
        ("with a light round it", scene(vec![in_fog(), glows, ground()])),
        ("repeated", scene(vec![copies, ground()])),
        ("repeated in the fog", scene(vec![in_fog(), far, ground()])),
        ("cut by another", scene(vec![matte, cut, ground()])),
        ("blended", scene(vec![blended, ground()])),
        ("with its trails", scene(vec![trails, ground()])),
        ("in a group", scene(vec![group, inside, ground()])),
    ]
}

#[test]
fn a_frame_given_up_anywhere_leaves_nothing_behind() {
    let Some(packs) = packs() else { return };
    for (what, s) in scenes() {
        ASKED.set(0);
        let whole = renderer(&packs).render(&s, FRAME, WIDE, HIGH);
        let places = ASKED.get();
        println!("{what}: asked {places} times");
        let mut given_up = 0;
        for at in (1..=places).step_by(places.div_ceil(PLACES)) {
            let (mut r, stop) = (renderer(&packs), Arc::new(AtomicBool::new(false)));
            r.set_stop(Some(stop.clone()));
            ASKED.set(0);
            STOP.set(Some((at, stop)));
            r.render(&s, FRAME, WIDE, HIGH);
            STOP.set(None);
            // (One that waits for another picture asks as often as it looks for it.)
            given_up += usize::from(r.gave_up());
            r.set_stop(None);
            assert!(r.render(&s, FRAME, WIDE, HIGH).data() == whole.data(), "{what}: the frame after one given up at {at} of {places}");
        }
        assert!(given_up > 10, "{what}: given up {given_up} times");
    }
}

/// A box that says more than there is of a picture is held to it, by all that go by one.
#[test]
fn a_box_past_the_picture_is_held_to_it() {
    let full = || {
        let mut p = Pixmap::new(48, 27).unwrap();
        p.data_mut().fill(200);
        p
    };
    let bytes = full().data().len();
    for (past, on) in [([1, 1, 60, 28], [1, 1, 48, 27]), ([40, 20, 48, 900], [40, 20, 48, 27]), ([50, 30, 60, 40], [48, 27, 48, 27])] {
        type Way = fn(&mut Pixmap, &mut Vec<u16>, [u32; 4]);
        let ways: [(&str, Way); 9] = [
            ("cleared", |p, _, b| lay::clear_box(p, b)),
            ("cut out", |p, _, b| drop(lay::cut_box(p, b))),
            ("faded", |p, _, b| lay::fade_box(p, b, 0.5, None)),
            ("summed", |p, sums, b| lay::add_and_clear_box(sums, p, b)),
            ("summed faded", |p, sums, b| lay::add_faded_and_clear_box(sums, p, b, 90)),
            ("summed so often", |p, sums, b| lay::add_times_box(sums, p, 3, b)),
            ("averaged", |p, sums, b| lay::average_box(sums, 2, p, b)),
            ("averaged and cleared", |p, sums, b| lay::average_and_clear_box(sums, 2, p, b)),
            ("copied", |p, _, b| lay::copy_box(p, &Pixmap::new(48, 27).unwrap(), b)),
        ];
        for (what, way) in ways {
            let (mut one, mut other) = ((full(), vec![7u16; bytes]), (full(), vec![7u16; bytes]));
            way(&mut one.0, &mut one.1, past);
            way(&mut other.0, &mut other.1, on);
            assert!(one.0.data() == other.0.data() && one.1 == other.1, "{what}, {past:?}");
        }
    }
}
