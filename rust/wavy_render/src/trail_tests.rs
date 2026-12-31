//! Time Trails on a layer with a track matte: its trail was left out altogether.
//! It is cut as the layer is, by the matte as it stands now.

use std::sync::Arc;

use wavy_core::project::{slot, Json, Layer, Scene};

use crate::follow_tests::shape;
use crate::packs::Packs;
use crate::{staged, Renderer};

fn moves(l: &mut Layer, which: usize, from: f64, to: f64) {
    l.p[which].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, from);
        wavy_core::keys::set(k, 10.0, to);
    });
}

/// How much there is above and below the middle of the frame, where the square
/// that crosses it was a few frames ago.
fn trail(packs: &Arc<Packs>, matte: Option<Layer>, inverted: bool, blurs: bool) -> (u8, u8) {
    let mut square = shape("square", "rect", (54.0, 32.0), 12.0, [240, 160, 40, 255]);
    moves(&mut square, slot::POSITION_X, 10.0, 54.0);
    square.applied_effects.insert("Time Trails", Json::Bool(true));
    square.motion_blur = blurs;
    let mut s = Scene { width: 64, height: 64, fps: 30, frames: 90, ..Scene::default() };
    if let Some(mut matte) = matte {
        matte.motion_blur = blurs;
        (square.track_matte_id, square.track_matte_inverted) = (matte.id.clone(), inverted);
        s.layers.push(Arc::new(matte));
    }
    s.layers.push(Arc::new(square));
    let mut renderer = Renderer::new();
    renderer.set_packs(packs.clone());
    renderer.set_motion_blur(blurs);
    let p = renderer.render(&s, 10.0, 64, 64);
    let at = |y| p.pixel(31, y).map_or(0, |c| c.alpha());
    (at(28), at(36))
}

#[test]
fn a_trail_is_cut_by_the_matte_of_its_layer() {
    let packs = Arc::new(Packs::load(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects")));
    if packs.is_empty() {
        return;
    }
    // The lower half of the frame.
    let lower = || {
        let mut l = shape("lower", "rect", (32.0, 48.0), 64.0, [255, 255, 255, 255]);
        l.p[slot::SHAPE_HEIGHT].base = 32.0;
        l
    };
    // The same, that was the upper half when the trail was laid.
    let sunk = || {
        let mut l = lower();
        moves(&mut l, slot::POSITION_Y, -40.0, 48.0);
        l
    };
    for card in [false, true] {
        if card && wavy_gpu::card().is_none() {
            return;
        }
        staged::THERE.with(|t| t.set(card));
        for blurs in [false, true] {
            let whole = trail(&packs, None, false, blurs);
            let ways = [("cut", lower(), false), ("cut the other way", lower(), true), ("cut by one on the move", sunk(), false)];
            let found = ways.map(|(way, matte, inverted)| (way, inverted, trail(&packs, Some(matte), inverted, blurs)));
            println!("card {card}, blurred {blurs}: {whole:?} whole, {found:?}");
            assert!(whole.0 > 20 && whole.0.abs_diff(whole.1) <= 1, "card {card}, blurred {blurs}: no trail to cut, {whole:?}");
            for (way, inverted, (above, below)) in found {
                let (kept, lost) = if inverted { (above, below) } else { (below, above) };
                assert!(kept.abs_diff(whole.0) <= 1 && lost == 0, "{way}, card {card}, blurred {blurs}: {kept} kept of {}, {lost} left", whole.0);
            }
        }
        staged::THERE.with(|t| t.set(false));
    }
}
