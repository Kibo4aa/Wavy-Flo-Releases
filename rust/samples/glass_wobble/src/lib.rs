//! Glass Wobble (sdk/examples/glass_wobble.cpp), moved term for term: an
//! effect pack whose effect is a shader and nothing else. The host runs the
//! shader on the graphics card and, compiled from the same text, on every core
//! where there is none. What is left in code is what the host asks about the
//! values without drawing: whether it does anything (inert), whether it moves
//! with time (varies), how far past the layer it draws (reach) and how far from
//! a pixel it reads (reads).

use std::ffi::c_char;

use wavy_sdk::{export_effects, number, reads_like, toggle, Effect, Parameter, Shared, WFX_MOVES_ALONE, WFX_PARAM_STILL};

/// A control that is not keyframed.
const fn still(mut p: Parameter) -> Parameter {
    p.flags = WFX_PARAM_STILL;
    p
}

static PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 12.0, 0.5, Some(c" px"), None),
    number(c"size", c"Size", 4.0, 400.0, 60.0, 1.0, Some(c" px"), None),
    number(c"speed", c"Speed", 0.0, 10.0, 1.0, 0.1, None, None),
    still(number(c"seed", c"Seed", 0.0, 1000.0, 1.0, 1.0, None, None)),
    toggle(c"edges", c"Hold Edges", true, None),
]);

static HELP: Shared<[*const c_char; 5]> = Shared([
    c"How far the glass pushes the picture, in layer pixels.".as_ptr(),
    c"How big the ripples in the glass are.".as_ptr(),
    c"How fast the glass moves. 0 holds it still.".as_ptr(),
    c"Another seed, another sheet of glass.".as_ptr(),
    c"Repeat the layer's edge where the glass looks past it, instead of leaving it clear.".as_ptr(),
]);

// The parameters reach the shader by name (param_amount, ...), and
// wavyNoise/wavySample are the host's: they give the same numbers on every
// card and on the processor.
const SHADER: &std::ffi::CStr = cr#"
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  float cell = max(param_size * wavyScale, 1.0);
  float time = wavySeconds * param_speed;
  // Counted from the layer's corner, not the picture's: that may be of a part
  // of the layer only.
  vec2 p = (coord - wavyBox.xy) / cell + vec2(time * 0.37, time * 0.21);
  // Two noises a little apart give the push across and down.
  vec2 push = vec2(wavyNoise(p, param_seed), wavyNoise(p + vec2(17.3, 5.1), param_seed)) - 0.5;
  vec2 from = coord + push * 2.0 * param_amount * wavyScale;
  return param_edges ? wavySampleEdge(from) : wavySample(from);
}
"#;

unsafe extern "C" fn inert(values: *const f32, count: i32) -> i32 {
    i32::from(count < 1 || *values <= 0.0)
}

unsafe extern "C" fn varies(values: *const f32, count: i32) -> i32 {
    i32::from(count > 2 && *values.add(2) > 0.0)
}

unsafe extern "C" fn reach(values: *const f32, count: i32, scale: f64) -> f64 {
    // Rounded up to whole tens, so dragging Amount does not resize the layer's
    // raster every step.
    let amount = if count > 0 { f64::from(*values) * scale } else { 0.0 };
    if amount <= 0.0 {
        0.0
    } else {
        f64::from(10 * ((amount / 10.0) as i32 + 1))
    }
}

static EFFECTS: Shared<[Effect; 1]> = Shared([Effect {
    inert: Some(inert),
    varies: Some(varies),
    reach: Some(reach),
    reads: Some(reads_like!(reach)),
    shader: SHADER.as_ptr(),
    help: HELP.0.as_ptr(),
    ..Effect::new(c"Glass Wobble", c"Glass Wobble", c"Noise & Distort", 4, WFX_MOVES_ALONE, &PARAMETERS.0).at_any_size().halves()
}]);

export_effects!(EFFECTS);
