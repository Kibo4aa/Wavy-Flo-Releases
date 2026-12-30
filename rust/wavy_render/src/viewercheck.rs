//! An effect as the viewer meets it (`--check-effect`, and Edit Effect's
//! Check): the program keeps every picture an effect makes, by the effect and
//! its values, and shows the last one while the next is made. That is true to
//! the effect only where the same values give the same picture, and where one
//! that moves with time says so. Both are tried here, and what a drag on a
//! layer wearing it is measured.

use std::sync::Arc;
use std::time::Instant;

use wavy_core::project::{slot, Color, Json, Layer, Object, Scene};

use crate::packs::{self, PackEffect, Packs};
use crate::{Pictures, Renderer};

pub(crate) struct Found {
    /// What an author must put right.
    pub problems: Vec<String>,
    /// What a drag costs, said for the report.
    pub note: String,
}

/// A Main of 1920 by 1080 with one rectangle in it, a gradient down it and an
/// edge that is not straight on the pixels, wearing `e` at its first settings.
fn worn(e: &PackEffect) -> Scene {
    let mut l = Layer::new();
    l.id = "worn".into();
    l.kind = "rect".into();
    l.name = "Worn".into();
    l.color = Color::rgba8(0xE0, 0x70, 0x30, 255);
    l.duration = 300.0;
    l.p[slot::POSITION_X].base = 960.0;
    l.p[slot::POSITION_Y].base = 540.0;
    l.p[slot::SHAPE_WIDTH].base = 1400.0;
    l.p[slot::SHAPE_HEIGHT].base = 800.0;
    l.p[slot::ROTATION].base = 7.0;
    l.applied_effects.insert(&e.id, Json::Bool(true));
    l.surface_effects.insert(&e.id, Json::Object(Object::new()));
    let mut s = Scene::default();
    (s.width, s.height, s.fps, s.frames) = (1920, 1080, 30, 300);
    s.background = Color::BLACK;
    s.motion_blur = false;
    s.layers = vec![Arc::new(l)];
    s
}

pub(crate) fn in_the_viewer(e: &Arc<PackEffect>) -> Found {
    let packs = Arc::new(Packs::of(e.clone()));
    let fresh = || {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r
    };
    let mut s = worn(e);
    let at = |frame: f64| fresh().render(&s, frame, 960, 540);
    let mut problems = Vec::new();
    let first = at(12.0);
    if at(12.0).data() != first.data() {
        problems.push(
            "the same values give another picture each time. The program keeps an effect's pictures by its values: draw from wavyFrame/wavySeconds (the context's frame and seconds) and a seed, never from chance or what was drawn before".into(),
        );
    } else {
        let frames = wavy_core::project::frame::Frames::new(&s);
        let says = |frame: f64| packs::moves_alone(e, &packs::values(&s.layers[0], e, &frames, 0, frame));
        if !says(12.0) && !says(47.0) && at(47.0).data() != first.data() {
            problems.push("its picture moves with time and it does not say so (\"movesAlone\", WFX_MOVES_ALONE, or a \"varies\" that answers yes): the program would keep one frame's picture for all of them".into());
        }
    }
    let kept = Pictures::new();
    let viewer = || {
        let mut r = fresh();
        r.share_pictures(&kept);
        r.set_interactive(true);
        r
    };
    let (mut here, mut beside) = (viewer(), viewer());
    let draw = |r: &mut Renderer, s: &Scene| {
        let began = Instant::now();
        let _ = r.render(s, 12.0, 1920, 1080);
        began.elapsed().as_secs_f64() * 1000.0
    };
    let _ = draw(&mut beside, &s);
    let id = s.layers[0].id.clone();
    here.set_quick(true);
    // As the viewer does it: a step answered at once from what is kept, the
    // exact picture made beside it.
    let mut drag = |s: &mut Scene, change: &dyn Fn(&mut Layer, f64), moved: bool| {
        let (mut wait, mut exact) = (0f64, 0f64);
        for r in [&mut here, &mut beside] {
            r.set_dragged(if moved { vec![id.clone()] } else { Vec::new() });
            r.set_changing(if moved { Vec::new() } else { vec![id.clone()] });
        }
        for k in 1..=6 {
            change(Arc::make_mut(&mut s.layers[0]), f64::from(k));
            here.set_quick(true);
            wait = wait.max(draw(&mut here, s));
            exact = exact.max(draw(&mut beside, s));
        }
        (wait, exact)
    };
    let moved = drag(&mut s, &|l, k| l.p[slot::POSITION_X].base = 960.0 + 37.3 * k, true);
    let mut note = format!("in the viewer, on a layer of 1400x800: moved, a step waits {:.1} ms (the exact picture {:.1} ms)", moved.0, moved.1);
    let slider = packs::parameters(&e.api).iter().find(|p| p.kind == wavy_sdk::WFX_FLOAT && !p.id.is_null() && p.maximum > p.minimum);
    if let Some(p) = slider {
        let (name, from, step) = (packs::text(p.id), f64::from(p.initial), f64::from(p.maximum - p.minimum) / 50.0);
        let up = p.initial + (p.maximum - p.minimum) * 0.2 <= p.maximum;
        let slid = drag(
            &mut s,
            &|l, k| {
                let mut settings = Object::new();
                settings.insert(&name, Json::Double(from + if up { step * k } else { -step * k }));
                l.surface_effects.insert(&e.id, Json::Object(settings));
            },
            false,
        );
        note += &format!("; its first slider moved, {:.1} ms (exact {:.1} ms)", slid.0, slid.1);
    }
    Found { problems, note }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(more: &str, body: &str) -> Arc<PackEffect> {
        let text = format!(
            "/* Wavy-Flo effect\n{{\"id\": \"Tried\", \"parameters\": [{{\"id\": \"amount\", \"min\": 0, \"max\": 100, \"default\": 50}}]{more}}}\n*/\nvec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{ {body} }}\n"
        );
        Arc::new(crate::wfxs::read_text_effect(text.as_bytes(), std::path::Path::new("tried.wfxs")).unwrap_or_else(|e| panic!("read: {e}")))
    }

    /// Every effect the program comes with holds to it (WAVY_FLO_EFFECTS the
    /// packs' folder).
    #[test]
    #[ignore]
    fn every_effect_is_as_the_viewer_needs_it() {
        let Some(folder) = std::env::var_os("WAVY_FLO_EFFECTS") else { return };
        let packs = packs::program_packs(Some(std::path::Path::new(&folder)));
        let mut bad = Vec::new();
        for e in &packs.effects {
            let found = in_the_viewer(e);
            eprintln!("{:<28} {}", e.id, found.note);
            bad.extend(found.problems.into_iter().map(|p| format!("{}: {p}", e.id)));
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn an_effect_that_moves_and_does_not_say_so_is_found() {
        let still = "return vec4(colour.rgb * param_amount / 100.0, colour.a);";
        let moving = "return vec4(colour.rgb * fract(wavyFrame * 0.37), colour.a);";
        assert_eq!(in_the_viewer(&effect("", still)).problems, Vec::<String>::new());
        assert_eq!(in_the_viewer(&effect("", moving)).problems.len(), 1);
        assert_eq!(in_the_viewer(&effect(", \"movesAlone\": true", moving)).problems, Vec::<String>::new());
    }
}
