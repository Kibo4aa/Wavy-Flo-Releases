//! Another of an effect Wavy-Flo draws itself, on a layer that has one.
//!
//! The first Glow of a layer is known by its name in some twenty places: its strength is
//! a number of the layer's own, and how large a picture it wants, what a kept one hangs
//! on, how far round a part of the frame it reads are each worked out where that is
//! asked. Another ("Glow#2", settings.rs) is told to the program as a pack's effect is
//! instead: its settings are parameters, and it says of itself how far it draws and how
//! far it reads. So whatever has to do with effects of any kind -- the parts a large
//! layer is made in, the pictures kept, the keys in the Timeline, a third-party one
//! before or after it -- has to do with it already and need know nothing of it. What
//! draws it in the end is what draws the first: a layer made up for it alone, that wears
//! the one effect at the values of the moment.

use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::LazyLock;

use wavy_core::project::settings::{self, Kind, Setting, EFFECTS};
use wavy_core::project::{Color, Json, Layer};
use wavy_sdk::{Effect, Parameter, WFX_BOOL, WFX_CHOICE, WFX_COLOR, WFX_PARAM_ANGLE};

use crate::packs::{parameter_floats, parameters, text, PackEffect, When};
use crate::pixels::Image;
use crate::{effects, surface};

/// The effects drawn here as a pack's would be told, in the order of `EFFECTS`.
static TOLD: LazyLock<[PackEffect; EFFECTS.len()]> = LazyLock::new(|| [told::<0>(), told::<1>(), told::<2>(), told::<3>(), told::<4>(), told::<5>()]);

/// The effect `name` of those drawn here, as it is told where it is not the layer's
/// first.
pub(crate) fn told_of(name: &str) -> Option<&'static PackEffect> {
    EFFECTS.iter().position(|e| *e == name).map(|k| &TOLD[k])
}

/// All of them, the second on their layer.
#[cfg(test)]
pub(crate) fn seconds() -> impl Iterator<Item = &'static PackEffect> {
    TOLD.iter().map(|e| e.nth(2))
}

/// A text for as long as the program runs, as a description points at it.
fn kept(t: &str) -> &'static CStr {
    let text = std::ffi::CString::new(t).unwrap_or_default();
    Box::leak(text.into_boxed_c_str())
}

fn told<const K: usize>() -> PackEffect {
    let name = EFFECTS[K];
    let parameters: Vec<Parameter> = settings::of(name).iter().map(parameter).collect();
    let mut offsets = Vec::new();
    let mut value_count = 0;
    for p in &parameters {
        offsets.push(value_count);
        value_count += parameter_floats(p);
    }
    let called = kept(name);
    let mut api = Effect::new(called, called, c"Wavy-Flo", 1 | 2 | 4, 0, Box::leak(parameters.into_boxed_slice())).reading(reads::<K>);
    api.reach = Some(draws::<K>);
    api.inert = Some(at_rest::<K>);
    PackEffect {
        api,
        id: name.into(),
        name: name.into(),
        category: "Wavy-Flo".into(),
        file: PathBuf::new(),
        offsets,
        value_count,
        data_ids: Vec::new(),
        shader: "".into(),
        program: None,
        card: None,
        text: None,
        revision: 0,
        legacy: None,
        by_the_picture: false,
        serial: Default::default(),
        own: Some(name),
        next: Default::default(),
    }
}

fn parameter(set: &Setting) -> Parameter {
    let (id, label, start) = (kept(set.id), kept(set.label), set.start.number() as f32);
    match set.kind {
        Kind::Strength(most) => wavy_sdk::number(id, label, 0.0, most as f32, start, 0.5, Some(c" px"), None),
        // (An angle turns as often as it is told to.)
        Kind::Number(_, unit @ "\u{00B0}") => Parameter { flags: WFX_PARAM_ANGLE, ..wavy_sdk::number(id, label, -36000.0, 36000.0, start, 0.1, Some(kept(unit)), None) },
        Kind::Number(most, unit) => wavy_sdk::number(id, label, 0.0, most as f32, start, 0.1, Some(kept(unit)), None),
        Kind::Choice(options) => wavy_sdk::choice(id, label, kept(&options.join("\n")), options.len() as i32, set.start.number() as i32),
        Kind::Switch => wavy_sdk::toggle(id, label, start != 0.0, None),
        Kind::Colour => {
            let [r, g, b, a] = match set.start.json() {
                Json::String(name) => Color::from_name(&name.utf16()).rgba_f(),
                _ => [0.0, 0.0, 0.0, 1.0],
            };
            wavy_sdk::color(id, label, r, g, b, a)
        }
    }
}

/// A layer of the kind `kind` that wears the one effect, set to `values`: what stands as
/// it starts is left out, as a layer never set keeps nothing of it either.
fn alone(e: &PackEffect, values: &[f32], kind: &wavy_core::project::Wtf8) -> Layer {
    let mut l = Layer { kind: kind.clone(), ..Layer::new() };
    let Some(name) = e.own else { return l };
    for (p, &at) in parameters(&e.api).iter().zip(&e.offsets) {
        let starts = if p.kind == WFX_COLOR { &p.initial_color[..] } else { std::slice::from_ref(&p.initial) };
        let Some(v) = values.get(at..at + starts.len()).filter(|v| *v != starts) else { continue };
        let value = match p.kind {
            WFX_COLOR => Json::Array(v.iter().map(|&v| Json::Double(f64::from(v))).collect()),
            WFX_CHOICE => Json::Integer(v[0].round() as i64),
            WFX_BOOL => Json::Bool(v[0] >= 0.5),
            _ => Json::Double(f64::from(v[0])),
        };
        settings::keep(&mut l, name, &text(p.id), value);
    }
    l
}

/// The same for the effect's own word of itself, asked with its values alone.
///
/// # Safety
/// `values` are `count` of them.
unsafe fn worn<const K: usize>(values: *const f32, count: i32) -> Layer {
    alone(&TOLD[K], std::slice::from_raw_parts(values, count.max(0) as usize), &Default::default())
}

/// How far past the layer it draws: as much as its first does (needs.rs).
unsafe extern "C" fn draws<const K: usize>(values: *const f32, count: i32, scale: f64) -> f64 {
    let l = worn::<K>(values, count);
    let stroke = if EFFECTS[K] == "Stroke" { surface::stroke_outward_reach(&l) } else { 0.0 };
    ((l.blur + l.glow + l.shadow) * 1.5 + effects::shadow_beyond(&l) + stroke) * scale
}

/// How far from a pixel it reads, the same.
unsafe extern "C" fn reads<const K: usize>(values: *const f32, count: i32, scale: f64, _: *const wavy_sdk::Context) -> f64 {
    let l = worn::<K>(values, count);
    let shadow = if l.shadow > 0.0 { 7.0 + effects::shadow_beyond(&l) } else { 0.0 };
    let stroke = if EFFECTS[K] == "Stroke" { surface::stroke_reads(&l) } else { 0.0 };
    ((l.blur + l.glow + l.shadow) * 3.0 + shadow + stroke) * scale
}

/// Whether it does nothing: one with a strength, at none.
unsafe extern "C" fn at_rest<const K: usize>(values: *const f32, count: i32) -> i32 {
    i32::from(settings::strength(&worn::<K>(values, count), EFFECTS[K]) == Some(0.0))
}

/// The effect over a picture on the processor, as the first of its kind is run.
pub(crate) fn run(image: &mut Image, l: &Layer, e: &PackEffect, values: &[f32], w: When, linear: bool) {
    if let Some(name) = e.own {
        effects::run_own(image, &alone(e, values, &l.kind), name, w, linear);
    }
}

/// The same told to the card, where that may do it.
pub(crate) fn on_card(l: &Layer, e: &PackEffect, values: &[f32], scale: f64, linear: bool, size: (i32, i32)) -> Option<crate::card::Drawing> {
    effects::own_drawing(&alone(e, values, &l.kind), e.own?, scale, linear, size)
}
