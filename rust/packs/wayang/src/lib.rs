//! Wavy-Wayang.wfx: the cast of a shadow play. Bird, Plant and Feather are drawn from
//! outlines worked out anew at every moment, so that wings beat, leaves unfold and stems
//! sway without a key; Solid is an egg, a ball or a cone standing in the light. What
//! throws a shadow is seen by it: sharp where it stands, softer and lighter the farther
//! it reaches.

use std::ffi::{c_char, c_void, CStr};
use std::f64::consts::PI;

use wavy_sdk::{
    angle, choice, clamp, color, export_effects, for_rows, group, group_end, lround, max, min, number, point, raster_place, toggle, trunc_f64_i32,
    value, values, Context, Drawing, Effect, Parameter, Pixels, Scratch, Shared, Shared32, LIES_ANYWHERE, LIES_AS_CUT, LIES_BY_ITSELF, WFX_CONTROL_DIMMED,
    WFX_CONTROL_HIDDEN, WFX_MOVES_ALONE, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

mod bird;
mod cover;
mod feather;
mod outline;
mod plant;
mod solid;
use bird::*;
use feather::*;
use plant::*;
use solid::*;
use outline::Shape;

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
/// The layer's box in raster pixels; the whole raster where the host gives none.
fn box_of(context: &Context, width: i32, height: i32) -> Rect {
    if context.box_width > 0.0 && context.box_height > 0.0 {
        return Rect { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    }
    let place = raster_place(context, width, height);
    Rect { x: 0.0, y: 0.0, w: f64::from(place.width), h: f64::from(place.height) }
}
/// The scale the effects size by: the host's, or 1 where it gives none.
fn scale_of(context: &Context) -> f64 {
    if context.scale > 0.0 { context.scale } else { 1.0 }
}
fn whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}
#[inline(always)]
fn smooth01(t: f32) -> f32 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// # Safety
/// `v` holds `n` floats and `context` is the host's.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}
/// The farthest `shape` goes past `area`, or `far` where that is more.
fn past(shape: &Shape, area: &Rect, far: f64) -> f64 {
    let Some(b) = shape.bounds else { return far };
    [area.x - b[0], area.y - b[1], b[2] - area.x - area.w, b[3] - area.y - area.h].into_iter().fold(far, f64::max)
}
/// That and `room` for its soft edge, in steps, so that a hair's more is the same.
fn reach_with(far: f64, room: f64) -> f64 {
    if far + room <= 0.0 {
        return 0.0;
    }
    (min(far + room, 4096.0) / 8.0).ceil() * 8.0
}

/// The box all lies in that one of the cast leaves, handed to the program
/// (`Effect::lies`).
fn lies_in(all: Option<([f64; 4], i32)>, out: *mut f64) -> i32 {
    let Some((b, how)) = all.filter(|_| !out.is_null()) else { return LIES_ANYWHERE };
    // SAFETY: the host's room for four numbers.
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), out, 4) };
    how
}

/// The id of a parameter by its number, for what shows or dims it.
fn named(parameters: &'static [Parameter], which: i32) -> &'static CStr {
    let id = parameters.get(which.max(0) as usize).map_or(std::ptr::null(), |p| p.id);
    // SAFETY: an id is one of the pack's own strings, or null.
    if id.is_null() { c"" } else { unsafe { CStr::from_ptr(id) } }
}

/// What every one of the cast is painted with (`cover::Look`).
const LOOK: [Parameter; 12] = [
    group(c"Shadow", false),
    color(c"nearColor", c"Near Colour", cover::NEAR[0], cover::NEAR[1], cover::NEAR[2], 1.0),
    color(c"farColor", c"Far Colour", cover::FAR[0], cover::FAR[1], cover::FAR[2], 1.0),
    point(c"near", c"Near", 50.0, 100.0, None),
    point(c"far", c"Far", 50.0, 0.0, None),
    number(c"nearSoft", c"Softness Near", 0.0, 1000.0, 1.0, 0.5, Some(c" px"), None),
    number(c"farSoft", c"Softness Far", 0.0, 1000.0, 6.0, 0.5, Some(c" px"), None),
    number(c"halo", c"Halo", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"haloSoft", c"Halo Softness", 0.0, 1000.0, 40.0, 1.0, Some(c" px"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"show", c"Show", c"Alone\nOver the Layer\nThe Layer Cut to It", 3, 0),
    group_end(),
];
const LOOK_HELP: [*const c_char; 12] = [
    std::ptr::null(),
    c"The shadow's colour at Near, where it is darkest".as_ptr(),
    c"The shadow's colour at Far: what light gets into it on the way there lightens it".as_ptr(),
    c"Where the shadow is nearest to what throws it: it is sharp there".as_ptr(),
    c"Where the shadow is farthest from what throws it: it is soft there".as_ptr(),
    c"How soft the shadow's edge is at Near, in layer pixels".as_ptr(),
    c"How soft the shadow's edge is at Far, in layer pixels".as_ptr(),
    c"The faint shade round it that a broad lamp leaves: how strong".as_ptr(),
    c"How soft that faint shade is, in layer pixels".as_ptr(),
    c"How strongly it shows".as_ptr(),
    c"It alone, it over the layer, or the layer only where it is".as_ptr(),
    std::ptr::null(),
];

// ---- the pack ---------------------------------------------------------------
type Drawn = unsafe extern "C" fn(*const f32, i32) -> i32;
/// One of the cast: drawn over its whole layer, its layer's own picture none of its
/// business but where it is laid over it or cuts it out.
const fn one(id: &'static CStr, parameters: &'static [Parameter], help: *const *const c_char, process: wavy_sdk::Process, inert: Drawn, varies: Option<Drawn>, reach: wavy_sdk::ReachWithData, controls: wavy_sdk::ControlState) -> Effect {
    // (Only what beats, sways or breathes moves by itself.)
    let moves = if varies.is_some() { WFX_MOVES_ALONE } else { 0 };
    let mut e = Effect::new(id, id, c"Shadow Play", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | moves, parameters);
    e.process = Some(process);
    e.inert = Some(inert);
    e.varies = varies;
    e.reach_with_data = Some(reach);
    e.control_state = Some(controls);
    e.help = help;
    e
}
static EFFECTS: Shared<[Effect; 4]> = Shared(wavy_sdk::going_by_the_box([
    one(c"Bird", &BIRD_PARAMETERS.0, BIRD_HELP.0.as_ptr(), bird_process, bird_inert, Some(bird_varies), bird_reach, bird_controls).at_any_size().covering(bird_ready, cover::ready_covers, cover::ready_release).lying(bird_lies).drawing(bird_draws),
    one(c"Plant", &PLANT_PARAMETERS.0, PLANT_HELP.0.as_ptr(), plant_process, plant_inert, Some(plant_varies), plant_reach, plant_controls).at_any_size().covering(plant_ready, cover::ready_covers, cover::ready_release).lying(plant_lies).drawing(plant_draws),
    one(c"Feather", &FEATHER_PARAMETERS.0, FEATHER_HELP.0.as_ptr(), feather_process, feather_inert, None, feather_reach, feather_controls).at_any_size().lying(feather_lies),
    one(c"Solid", &SOLID_PARAMETERS.0, SOLID_HELP.0.as_ptr(), solid_process, solid_inert, None, solid_reach, solid_controls).at_any_size().lying(solid_lies),
]));
export_effects!(EFFECTS);

#[cfg(test)]
mod tests;
