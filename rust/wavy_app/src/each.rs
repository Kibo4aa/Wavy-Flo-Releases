//! Every effect there is over the same picture (`--each <file>`), a line for
//! each: its id and a number of what it drew at two moments, at rest and at
//! other settings. The files of two machines beside each other say which
//! effect one of them draws otherwise. (`--out <folder>`: the pictures too.)

use std::path::Path;
use std::sync::Arc;

use wavy_core::project::{slot, Color, Json, Layer, Scene, Wtf8};
use wavy_render::packs::{PackEffect, Packs};
use wavy_render::Renderer;
use wavy_sdk::{WFX_FLOAT, WFX_LAYER};

const WIDE: u32 = 320;
const HIGH: u32 = 180;
const COLOURS: &str = "fourColorGradient";

fn shape(kind: &str, at: (f64, f64), size: (f64, f64), colour: [u8; 4]) -> Layer {
    let mut l = Layer::new();
    l.id = kind.into();
    l.name = kind.into();
    l.kind = "shape".into();
    l.shape_kind = kind.into();
    l.duration = 90.0;
    l.color = Color::rgba8(colour[0], colour[1], colour[2], colour[3]);
    l.p[slot::POSITION_X].base = at.0;
    l.p[slot::POSITION_Y].base = at.1;
    l.p[slot::SHAPE_WIDTH].base = size.0;
    l.p[slot::SHAPE_HEIGHT].base = size.1;
    l
}

/// A star of four colours that turns and goes along, not on whole pixels, and
/// wears the effect; over a ground of another colour.
fn scene(e: &PackEffect, other: bool) -> Scene {
    let mut star = shape("star", (163.3, 88.6), (150.4, 150.7), [230, 120, 40, 235]);
    (star.p[slot::OUTER_RADIUS].base, star.p[slot::INNER_RADIUS].base) = (80.4, 47.0);
    for (at, from, to) in [(slot::POSITION_X, 120.3, 200.8), (slot::ROTATION, 7.0, 64.0)] {
        star.p[at].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, from);
            wavy_core::keys::set(k, 60.0, to);
        });
    }
    let name = |id: *const std::ffi::c_char| {
        // SAFETY: a parameter's id is text for as long as its pack is there.
        unsafe { std::ffi::CStr::from_ptr(id) }.to_string_lossy().into_owned()
    };
    let mut settings = wavy_core::project::Object::default();
    for p in wavy_render::packs::parameters(&e.api) {
        if p.kind == WFX_LAYER {
            settings.insert(&name(p.id), Json::Double(1.0));
        } else if other && p.kind == WFX_FLOAT {
            let value = (f64::from(p.minimum) + (f64::from(p.maximum) - f64::from(p.minimum)) * 0.37).clamp(-120.0, 120.0);
            // (Of the oldest effects some settings are the layer's own.)
            match wavy_render::packs::legacy_property(&e.id, &name(p.id)) {
                Some(at) => star.p[at].base = value,
                None => settings.insert(&name(p.id), Json::Double(value)),
            }
        }
    }
    for id in [COLOURS, &e.id] {
        star.applied_effects.insert(id, Json::Bool(true));
        star.surface_effects.insert(id, Json::Object(Default::default()));
    }
    star.surface_effects.insert(&e.id, Json::Object(settings));
    star.effect_order = [COLOURS, &e.id].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    let ground = shape("circle", (120.0, 100.0), (260.0, 150.0), [50, 90, 190, 255]);
    let mut s = Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, ..Scene::default() };
    s.layers = [star, ground].into_iter().map(Arc::new).collect();
    s
}

/// `--each <file> [--effects <folder>] [--out <folder>]`, done; its exit code.
pub fn asked(args: &[std::ffi::OsString]) -> Option<i32> {
    let after = |name: &str| args.iter().position(|a| a == name).map(|i| args.get(i + 1).map(std::path::PathBuf::from));
    let Some(file) = after("--each")? else { return Some(2) };
    let packs = wavy_render::packs::program_packs(after("--effects").flatten().as_deref());
    let out = after("--out").flatten();
    if let Some(out) = &out {
        let _ = std::fs::create_dir_all(out);
    }
    let mut lines = String::new();
    let done = drawn(&packs, out.as_deref(), |line| {
        lines += line;
        lines.push('\n');
    });
    match done.and_then(|()| std::fs::write(&file, &lines).map_err(|why| format!("{}: {why}", file.display()))) {
        Ok(()) => println!("{} effects: {}", lines.lines().count(), file.display()),
        Err(why) => {
            eprintln!("{why}");
            return Some(4);
        }
    }
    Some(0)
}

fn drawn(packs: &Arc<Packs>, out: Option<&Path>, mut say: impl FnMut(&str)) -> Result<(), String> {
    let mut effects = packs.effects.clone();
    effects.sort_by(|a, b| a.id.cmp(&b.id));
    for e in &effects {
        let mut line = format!("{:<28}", e.id);
        for (which, other) in [("rest", false), ("set", true)] {
            for frame in [0, 41] {
                let mut renderer = Renderer::new();
                renderer.set_packs(packs.clone());
                let picture = renderer.render(&scene(e, other), f64::from(frame), WIDE, HIGH);
                // (FNV: the same bytes, the same number.)
                let number = picture.data().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
                line += &format!(" {number:016x}");
                if let Some(out) = out {
                    let file = out.join(format!("{}-{which}-{frame}.png", e.id.replace(|c: char| !c.is_ascii_alphanumeric(), "_")));
                    picture.save_png(file).map_err(|why| format!("{}: {why}", e.id))?;
                }
            }
        }
        say(&line);
    }
    Ok(())
}
