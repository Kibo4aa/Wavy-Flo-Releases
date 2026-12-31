//! LUT Look keeps its table in the project, not in its values: each way an effect
//! is run has to hand it over. Where it stood first on a layer, among the grades
//! run over the 8-bit pixels themselves, it was not, and the look was not worn.

use std::sync::Arc;

use wavy_core::project::{slot, Color, Json, Layer, Object, Scene};

use crate::packs::Packs;
use crate::Renderer;

const TURNED: [u8; 3] = [15, 95, 215];

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let word = three.iter().fold(0u32, |w, &b| w << 8 | u32::from(b)) << (8 * (3 - three.len()));
        out.extend((0..=three.len()).map(|i| LETTERS[(word >> (18 - 6 * i) & 63) as usize] as char));
    }
    out
}

/// A look of two points a side that turns every colour into its opposite.
fn opposite() -> Object {
    let mut kept = b"WLUT".to_vec();
    for word in [1u32, 3, 2] {
        kept.extend(word.to_le_bytes());
    }
    for float in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        kept.extend(float.to_le_bytes());
    }
    kept.extend(0u32.to_le_bytes());
    for at in 0..8 {
        for channel in 0..3 {
            kept.extend((1.0 - (at >> channel & 1) as f32).to_le_bytes());
        }
    }
    let mut settings = Object::new();
    settings.insert("lut", Json::String(base64(&kept).as_str().into()));
    settings
}

fn layer(kind: &str, effects: &[&str]) -> Arc<Layer> {
    let mut l = Layer::new();
    l.id = kind.into();
    l.kind = kind.into();
    l.shape_kind = "rect".into();
    l.duration = 90.0;
    l.color = Color::rgba8(240, 160, 40, 255);
    for (at, value) in [(slot::POSITION_X, 32.0), (slot::POSITION_Y, 32.0), (slot::SHAPE_WIDTH, 64.0), (slot::SHAPE_HEIGHT, 64.0)] {
        l.p[at].base = value;
    }
    for e in effects {
        l.applied_effects.insert(e, Json::Bool(true));
        if *e == "LUT Look" {
            l.surface_effects.insert(e, Json::Object(opposite()));
        }
    }
    l.effect_order = effects.iter().map(|&e| Json::String(e.into())).collect();
    Arc::new(l)
}

/// First or later among a layer's effects, or on an Effect Layer over it: the
/// look is worn, and alike.
#[test]
fn a_look_is_worn_wherever_it_stands() {
    let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
    let packs = Arc::new(Packs::load(&folder));
    if packs.is_empty() {
        return;
    }
    let ways: [(&str, Vec<Arc<Layer>>); 5] = [
        ("alone", vec![layer("shape", &["LUT Look"])]),
        ("after a grade", vec![layer("shape", &["Exposure", "LUT Look"])]),
        ("before a grade", vec![layer("shape", &["LUT Look", "Exposure"])]),
        ("after one that is no grade", vec![layer("shape", &["Mirror", "LUT Look"])]),
        ("on an Effect Layer", vec![layer("effect", &["LUT Look"]), layer("shape", &[])]),
    ];
    for (way, layers) in ways {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        let scene = Scene { width: 64, height: 64, fps: 30, frames: 90, layers, ..Scene::default() };
        let drawn = r.render(&scene, 0.0, 64, 64);
        let p = drawn.pixel(20, 32).expect("inside");
        let far = [p.red(), p.green(), p.blue()].iter().zip(TURNED).map(|(&is, wanted)| is.abs_diff(wanted)).max();
        assert!(far <= Some(1), "{way}: {:?}, not {TURNED:?}", (p.red(), p.green(), p.blue(), p.alpha()));
    }
}
