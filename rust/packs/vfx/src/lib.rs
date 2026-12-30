//! Wavy-VFX.wfx: effects for visual effects work and titles (plugins/pack_vfx.cpp,
//! moved term for term): bolts and beams, shading inside a layer's edges,
//! sound drawn, weather, fire, smoke, water and glass.

use std::ffi::{c_char, c_void};

#[allow(unused_imports)]
use wavy_sdk::noise::{any, hashed as hashed_noise, run, whole as whole_of, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::each_row;
use wavy_sdk::{
    angle, choice, clamp, color, divided, export_effects, for_rows, group, group_end, lround, lround_f64, max,
    min, number, point, raster_place, toggle, trunc_f64_i32, trunc_i32, value, values,     Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32, Slots, SoundRequest, WFX_CONTROL_DIMMED,
    WFX_CONTROL_HIDDEN, WFX_SOUND_LEVEL, WFX_SOUND_SPECTRUM, WFX_SOUND_WAVE, WFX_HEARS_SOUND, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

mod edges;
use edges::*;
mod rings;
use rings::*;
mod visualizer;
use visualizer::*;
mod satin;
use satin::*;
mod inner;
use inner::*;
mod laser;
use laser::*;
mod bolt;
use bolt::*;
mod glass;
use glass::*;
mod reflection;
use reflection::*;
mod smoke;
use smoke::*;
mod fog;
use fog::*;
mod flames;
use flames::*;
mod lamp;
use lamp::*;
mod ripples;
use ripples::*;
mod caustics;
use caustics::*;
mod runner;
use runner::*;
mod dust;
use dust::*;
mod bubbles;
use bubbles::*;
mod stars;
use stars::*;
mod weather;
use weather::*;
mod shards;
use shards::*;
#[allow(dead_code)]
const PI: f64 = std::f64::consts::PI;
#[allow(dead_code)]
const TAU: f32 = 6.28318531;

/// The layer's box in raster pixels; the whole raster where the host gives none.
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
fn box_of(context: &Context, width: i32, height: i32) -> Rect {
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        let place = raster_place(context, width, height);
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    Rect { x: bx, y: by, w: bw, h: bh }
}
#[inline(always)]
fn scramble(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
/// A number in [0, 1) that depends only on its three inputs: the same on every
/// frame, in every strip, on every machine.
fn hashed(seed: u32, a: u32, b: u32) -> f32 {
    let h = scramble(
        seed.wrapping_mul(0x9E3779B1)
            ^ scramble(a.wrapping_mul(0x85EBCA6B).wrapping_add(0x165667B1))
            ^ scramble(b.wrapping_mul(0x27D4EB2F).wrapping_add(0x61C88647)),
    );
    (h >> 8) as f32 / 16777216.0
}
#[derive(Clone, Copy)]
struct Colour {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}
fn colour_at(v: &[f32], index: usize, fallback: Colour) -> Colour {
    Colour {
        r: clamp(value(v, index, fallback.r), 0.0, 1.0),
        g: clamp(value(v, index + 1, fallback.g), 0.0, 1.0),
        b: clamp(value(v, index + 2, fallback.b), 0.0, 1.0),
        a: clamp(value(v, index + 3, fallback.a), 0.0, 1.0),
    }
}
fn whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}
/// The scale the effects size by: the host's, or 1 where it gives none.
fn scale_of(context: &Context) -> f64 {
    if context.scale > 0.0 {
        context.scale
    } else {
        1.0
    }
}
/// The values and the context of a process call: none for a host that gave no
/// context or another depth than 32 bits.
#[allow(dead_code)]
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}

static EFFECTS: Shared<[Effect; 24]> = Shared(wavy_sdk::going_by_the_box([
    {
        let mut e = Effect::new(c"Lightning Bolt", c"Lightning Bolt", c"Generate", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &BOLT_PARAMETERS.0);
        e.process = Some(bolt_process);
        e.inert = Some(bolt_inert);
        e.varies = Some(bolt_varies);
        e.reach = Some(bolt_reach);
        e.help = BOLT_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Laser Beam", c"Laser Beam", c"Generate", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &LASER_PARAMETERS.0).at_any_size();
        e.process = Some(laser_process);
        e.inert = Some(laser_inert);
        e.varies = Some(laser_varies);
        e.reach = Some(laser_reach);
        e.help = LASER_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Inner Shadow", c"Inner Shadow", c"Stylize", 4, WFX_WHOLE_LAYER, &INNER_SHADOW_PARAMETERS.0).at_any_size().along_edges();
        e.process = Some(inner_shadow_process);
        e.inert = Some(inner_shadow_inert);
        e.reads = Some(inner_shadow_reads);
        e.help = INNER_SHADOW_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Inner Glow", c"Inner Glow", c"Stylize", 4, WFX_WHOLE_LAYER, &INNER_GLOW_PARAMETERS.0).at_any_size().along_edges();
        e.process = Some(inner_glow_process);
        e.inert = Some(inner_glow_inert);
        e.reads = Some(inner_glow_reads);
        e.help = INNER_GLOW_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Satin", c"Satin", c"Stylize", 4, WFX_WHOLE_LAYER, &SATIN_PARAMETERS.0).at_any_size().along_edges();
        e.process = Some(satin_process);
        e.inert = Some(satin_inert);
        e.help = SATIN_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Audio Visualizer", c"Audio Visualizer", c"Music Video", 4, WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_HEARS_SOUND, &VISUALIZER_PARAMETERS.0);
        e.process = Some(visualizer_process);
        e.inert = Some(visualizer_inert);
        e.varies = Some(visualizer_varies);
        e.reach = Some(visualizer_reach);
        e.reach_with_data = Some(visualizer_reach_with_data);
        // (Its marks are drawn, not read; their glow is a blur of them.)
        e.reads = Some(wavy_sdk::reads_like!(visualizer_reach));
        e.control_state = Some(visualizer_controls);
        e.help = VISUALIZER_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Pulse Rings", c"Pulse Rings", c"Music Video", 4, WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_HEARS_SOUND, &RINGS_PARAMETERS.0);
        e.process = Some(rings_process);
        e.inert = Some(rings_inert);
        e.varies = Some(rings_varies);
        e.reach = Some(rings_reach);
        e.reach_with_data = Some(rings_reach_with_data);
        e.reads = Some(wavy_sdk::reads_itself);
        e.control_state = Some(rings_controls);
        e.help = RINGS_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Ragged Edges", c"Ragged Edges", c"Stylize", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &RAGGED_PARAMETERS.0).along_edges();
        e.process = Some(ragged_process);
        e.inert = Some(ragged_inert);
        e.varies = Some(ragged_varies);
        e.control_state = Some(ragged_controls);
        e.help = RAGGED_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Bevel Edges", c"Bevel Edges", c"Stylize", 4, WFX_WHOLE_LAYER, &BEVEL_PARAMETERS.0).at_any_size_inside().along_edges();
        e.process = Some(bevel_process);
        e.inert = Some(bevel_inert);
        e.reads = Some(bevel_reads);
        e.help = BEVEL_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Shards", c"Shards", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &SHARDS_PARAMETERS.0);
        e.process = Some(shards_process);
        e.inert = Some(shards_inert);
        e.varies = Some(shards_varies);
        e.reach = Some(shards_reach);
        e.reach_with_data = Some(shards_reach_with_data);
        e.help = SHARDS_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Rain", c"Rain", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &RAIN_PARAMETERS.0).at_any_size_inside();
        e.process = Some(rain_process);
        e.inert = Some(rain_inert);
        e.varies = Some(rain_varies);
        e.help = RAIN_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Snow", c"Snow", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &SNOW_PARAMETERS.0);
        e.process = Some(snow_process);
        e.inert = Some(snow_inert);
        e.varies = Some(snow_varies);
        e.help = SNOW_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Star Field", c"Star Field", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &STAR_PARAMETERS.0);
        e.process = Some(star_process);
        e.inert = Some(star_inert);
        e.varies = Some(star_varies);
        e.help = STAR_HELP.0.as_ptr();
        e.control_state = Some(star_controls);
        e
    },
    {
        let mut e = Effect::new(c"Soap Bubbles", c"Soap Bubbles", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &BUBBLE_PARAMETERS.0);
        e.process = Some(bubble_process);
        e.inert = Some(bubble_inert);
        e.varies = Some(bubble_varies);
        e.help = BUBBLE_HELP.0.as_ptr();
        e.control_state = Some(bubble_controls);
        e
    },
    {
        let mut e = Effect::new(c"Dust Away", c"Dust Away", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &DUST_PARAMETERS.0);
        e.process = Some(dust_process);
        e.inert = Some(dust_inert);
        e.reach = Some(dust_reach);
        e.help = DUST_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Edge Runner", c"Edge Runner", c"Generate", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &RUNNER_PARAMETERS.0).at_any_size();
        e.process = Some(runner_process);
        e.inert = Some(runner_inert);
        e.varies = Some(runner_varies);
        e.reach = Some(runner_reach);
        e.help = RUNNER_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Caustics", c"Caustics", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &CAUSTICS_PARAMETERS.0).at_any_size_inside().halves();
        e.process = Some(caustics_process);
        e.inert = Some(caustics_inert);
        e.varies = Some(caustics_varies);
        e.shader = wavy_sdk::text(CAUSTICS_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = CAUSTICS_HELP.0.as_ptr();
        e.control_state = Some(caustics_controls);
        e
    },
    {
        let mut e = Effect::new(c"Rain Ripples", c"Rain Ripples", c"Simulation", 4, WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &RIPPLES_PARAMETERS.0).at_any_size().halves();
        e.process = Some(ripples_process);
        e.inert = Some(ripples_inert);
        e.varies = Some(ripples_varies);
        e.reach = Some(ripples_reach);
        e.reads = Some(ripples_reads);
        e.shader = wavy_sdk::text(RIPPLES_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = RIPPLES_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Lamp Shadow", c"Lamp Shadow", c"Stylize", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &LAMP_PARAMETERS.0).at_any_size();
        e.process = Some(lamp_process);
        e.inert = Some(lamp_inert);
        e.reach_with_data = Some(lamp_reach_with_data);
        e.reads = Some(lamp_reads);
        e.help = LAMP_HELP.0.as_ptr();
        e.control_state = Some(lamp_controls);
        e
    },
    {
        let mut e = Effect::new(c"Flames", c"Flames", c"Simulation", 4, WFX_MOVES_ALONE, &FLAMES_PARAMETERS.0).rounds_in_parts();
        e.process = Some(flames_process);
        e.inert = Some(flames_inert);
        e.varies = Some(flames_varies);
        e.reach = Some(flames_reach);
        e.reads = Some(flames_reads);
        e.shader = wavy_sdk::text(FLAMES_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = FLAMES_HELP.0.as_ptr();
        e.control_state = Some(flames_controls);
        e.shader_passes = Some(flames_shader_passes);
        e
    },
    {
        let mut e = Effect::new(c"Fog", c"Fog", c"Simulation", 4, WFX_PER_PIXEL | WFX_MOVES_ALONE, &FOG_PARAMETERS.0).at_any_size_inside().halves();
        e.process = Some(fog_process);
        e.inert = Some(fog_inert);
        e.varies = Some(fog_varies);
        e.shader = wavy_sdk::text(FOG_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = FOG_HELP.0.as_ptr();
        e.control_state = Some(fog_controls);
        e
    },
    {
        let mut e = Effect::new(c"Smoke", c"Smoke", c"Simulation", 4, WFX_MOVES_ALONE, &SMOKE_PARAMETERS.0).rounds_in_parts();
        e.process = Some(smoke_process);
        e.inert = Some(smoke_inert);
        e.varies = Some(smoke_varies);
        e.reach = Some(smoke_reach);
        e.reads = Some(smoke_reads);
        e.shader = wavy_sdk::text(SMOKE_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = SMOKE_HELP.0.as_ptr();
        e.shader_passes = Some(smoke_shader_passes);
        e
    },
    {
        let mut e = Effect::new(c"Floor Reflection", c"Floor Reflection", c"Stylize", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &REFLECTION_PARAMETERS.0);
        e.process = Some(reflection_process);
        e.inert = Some(reflection_inert);
        e.varies = Some(reflection_varies);
        e.reach = Some(reflection_reach);
        e.reads = Some(reflection_reads);
        e.help = REFLECTION_HELP.0.as_ptr();
        e.control_state = Some(reflection_controls);
        e
    },
    {
        let mut e = Effect::new(c"Rain on Glass", c"Rain on Glass", c"Simulation", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &GLASS_PARAMETERS.0).halves();
        e.process = Some(glass_process);
        e.inert = Some(glass_inert);
        e.varies = Some(glass_varies);
        e.shader = wavy_sdk::text(GLASS_SHADER);
        e.flags |= wavy_sdk::WFX_CARD;
        e.help = GLASS_HELP.0.as_ptr();
        e.control_state = Some(glass_controls);
        e.shader_passes = Some(glass_shader_passes);
        e
    },
]));
export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c
    }

    /// One colour over the whole layer.
    fn grey(_x: i32, _y: i32) -> [f32; 4] {
        [0.5, 0.5, 0.5, 1.0]
    }
    /// Upright stripes three pixels wide, for what bends the picture to show it.
    fn stripes(x: i32, _y: i32) -> [f32; 4] {
        if x.rem_euclid(6) < 3 {
            [0.9, 0.6, 0.3, 1.0]
        } else {
            [0.2, 0.3, 0.7, 1.0]
        }
    }

    /// A layer `bw` by `bh` painted by `paint` (from its box's corner), clear
    /// round it, drawn by `process` in a raster with `room` pixels round the
    /// layer's box on every side at `seconds`: the raster's pixels.
    #[allow(clippy::too_many_arguments)]
    fn drawn_on(process: wavy_sdk::Process, values: &[f32], room: i32, bw: i32, bh: i32, seconds: f64, paint: fn(i32, i32) -> [f32; 4]) -> Vec<f32> {
        let (w, h) = (bw + 2 * room, bh + 2 * room);
        let mut c = context();
        c.seconds = seconds;
        c.frame = seconds * 30.0;
        (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(bw), f64::from(bh));
        let mut picture = vec![0.0f32; (w * h * 4) as usize];
        for y in room..room + bh {
            for x in room..room + bw {
                picture[((y * w + x) * 4) as usize..][..4].copy_from_slice(&paint(x - room, y - room));
            }
        }
        let said = unsafe { process(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(said, 0);
        picture
    }
    /// The pixel of the box at (x, y) in a raster drawn with `room` round it.
    fn pixel(picture: &[f32], room: i32, bw: i32, x: i32, y: i32) -> [f32; 4] {
        let at = (((y + room) * (bw + 2 * room) + x + room) * 4) as usize;
        [picture[at], picture[at + 1], picture[at + 2], picture[at + 3]]
    }
    /// The largest difference between the box's pixels in two rasters, NaN
    /// counting as any; and whether they are the same to the bit.
    fn box_difference(a: &[f32], room_a: i32, b: &[f32], room_b: i32, bw: i32, bh: i32) -> (f32, bool) {
        let (mut most, mut same) = (0.0f32, true);
        for y in 0..bh {
            for x in 0..bw {
                let (p, q) = (pixel(a, room_a, bw, x, y), pixel(b, room_b, bw, x, y));
                for k in 0..4 {
                    same &= p[k].to_bits() == q[k].to_bits();
                    let d = (p[k] - q[k]).abs();
                    most = if d.is_nan() { f32::INFINITY } else { most.max(d) };
                }
            }
        }
        (most, same)
    }
    /// Whether the box's pixels are not all alike: something was drawn.
    fn varies(a: &[f32], room: i32, bw: i32, bh: i32) -> bool {
        let first = pixel(a, room, bw, 0, 0);
        (0..bh).any(|y| (0..bw).any(|x| pixel(a, room, bw, x, y) != first))
    }

    /// Each effect is laid out on the layer, not on its raster: the same
    /// layer with 7 more pixels round its box (a wider effect beside it, the
    /// frame clipping it elsewhere) wears the same picture inside the box --
    /// to the bit, or, where the effect reads the picture between pixels at
    /// places in the raster or places drops in it, to within rounding.
    #[test]
    fn patterns_stay_on_the_layer_whatever_its_raster() {
        // Floor Reflection: the floor 15 px up into the layer, rippled, the reflection alone.
        let reflection: Vec<f32> = vec![1.0, -15.0, 100.0, 160.0, 100.0, 0.0, 4.0, 3.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        // Flames: 20 px high, 6 px licks, alone.
        let flames: Vec<f32> = vec![
            20.0, 6.0, 60.0, 1.2, 100.0, 0.0, 0.0, 0.0, 1.0, 0.85, 0.35, 1.0, 1.0, 0.4, 0.05, 1.0, 0.6, 0.06, 0.02, 1.0, 2.0, 1.0, 100.0,
        ];
        // Smoke: 30 px high, straight up, 8 px billows, alone.
        let smoke: Vec<f32> = vec![30.0, 0.0, 8.0, 100.0, 1.0, 100.0, 0.0, 0.0, 0.62, 0.62, 0.65, 1.0, 50.0, 2.0, 1.0, 100.0];
        // Fog: banks 15 px wide, drifting, thicker toward the bottom.
        let fog: Vec<f32> = vec![100.0, 15.0, 4.0, 40.0, 90.0, 30.0, 0.2, 1.0, 60.0, 0.85, 0.88, 0.92, 1.0, 0.0, 1.0, 100.0];
        // Caustics: 12 px cells, warped, alone on deep water.
        let caustics: Vec<f32> =
            vec![12.0, 6.0, 60.0, 0.5, 50.0, 0.0, 0.0, 1.0, 2.0, 0.8, 0.97, 1.0, 1.0, 0.02, 0.18, 0.3, 1.0, 100.0, 100.0];
        // Ragged Edges: rusty bites 10 px deep.
        let ragged: Vec<f32> = vec![1.0, 0.55, 0.27, 0.1, 1.0, 10.0, 1.0, 100.0, 60.0, 3.0, 30.0, 0.0, 1.0];
        // Dust Away: 45 % gone, 3 px grains.
        let dust: Vec<f32> = vec![45.0, 0.0, 35.0, 3.0, 12.0, -30.0, 40.0, 4.0, 40.0, 1.0];
        // Rain on Glass: 3 px drops, six runners a second, misted.
        let glass: Vec<f32> = vec![
            1.0, 40.0, 3.0, 70.0, 30.0, 6.0, 30.0, 140.0, 60.0, 300.0, 45.0, 60.0, -45.0, 40.0, 2.0, 0.78, 0.82, 0.86, 1.0, 100.0, 100.0,
        ];
        // Rain Ripples: sixty drops a second, small rings.
        let ripples: Vec<f32> = vec![60.0, 1.0, 20.0, 3.0, 3.0, 3.0, 40.0, -45.0, 1.0, 1.0];
        // Name, process, values, picture, seconds, rounding allowed.
        type Case<'a> = (&'a str, wavy_sdk::Process, &'a [f32], fn(i32, i32) -> [f32; 4], f64, f32);
        let cases: [Case; 9] = [
            ("Floor Reflection", reflection_process, &reflection, stripes, 0.25, 1e-4),
            ("Flames", flames_process, &flames, grey, 0.5, 1e-4),
            ("Smoke", smoke_process, &smoke, grey, 0.5, 1e-4),
            ("Fog", fog_process, &fog, grey, 0.5, 0.0),
            ("Caustics", caustics_process, &caustics, grey, 0.5, 1e-4),
            ("Ragged Edges", ragged_process, &ragged, grey, 0.0, 0.0),
            ("Dust Away", dust_process, &dust, grey, 0.0, 0.0),
            ("Rain on Glass", glass_process, &glass, stripes, 1.2, 1e-4),
            ("Rain Ripples", ripples_process, &ripples, stripes, 0.8, 1e-4),
        ];
        let (bw, bh) = (40, 30);
        for (name, process, values, paint, seconds, rounding) in cases {
            let a = drawn_on(process, values, 0, bw, bh, seconds, paint);
            let b = drawn_on(process, values, 7, bw, bh, seconds, paint);
            assert!(varies(&a, 0, bw, bh), "{name} draws something");
            let (most, same) = box_difference(&a, 0, &b, 7, bw, bh);
            if rounding > 0.0 {
                assert!(most <= rounding, "{name}: the box differs by up to {most}");
            } else {
                assert!(same, "{name}: the box differs by up to {most}");
            }
        }
    }

    /// Every pixel at (mid + d) drawn by `small` equals the one at (mid + 2d)
    /// drawn by `large`, `mid` the box's middle pixel (the box drawn with no
    /// room round it): the pattern grows out of the layer's middle. `across`
    /// and `down` say which ways d may point.
    fn grows_from_the_middle(name: &str, small: &[f32], large: &[f32], bw: i32, bh: i32, across: bool, down: bool) {
        let (mx, my) = (bw / 2, bh / 2);
        let reach_x = if across { mx / 2 } else { 0 };
        let reach_y = if down { my / 2 } else { 0 };
        let mut alike = std::collections::HashSet::new();
        for dy in -reach_y..=reach_y {
            for dx in -reach_x..=reach_x {
                let p = pixel(small, 0, bw, mx + dx, my + dy);
                let q = pixel(large, 0, bw, mx + 2 * dx, my + 2 * dy);
                assert_eq!(p.map(f32::to_bits), q.map(f32::to_bits), "{name}: ({dx}, {dy}) from the middle");
                alike.insert(p.map(f32::to_bits));
            }
        }
        assert!(alike.len() > 1, "{name}: a pattern to compare");
    }

    /// Fog's banks grow out of the layer's middle as Size grows.
    #[test]
    fn fog_grows_from_the_layers_middle() {
        let values = |size: f32| -> Vec<f32> { vec![100.0, size, 4.0, 40.0, 90.0, 30.0, 0.2, 0.0, 60.0, 0.85, 0.88, 0.92, 1.0, 2.0, 1.0, 100.0] };
        let (bw, bh) = (41, 31);
        let small = drawn_on(fog_process, &values(10.0), 0, bw, bh, 0.0, grey);
        let large = drawn_on(fog_process, &values(20.0), 0, bw, bh, 0.0, grey);
        grows_from_the_middle("Fog", &small, &large, bw, bh, true, true);
    }

    /// Caustics' net grows out of the layer's middle as Cell Size grows (no
    /// warp: the swells' sines are laid along each row as it is drawn).
    #[test]
    fn caustics_grow_from_the_layers_middle() {
        let values = |size: f32| -> Vec<f32> {
            vec![size, 6.0, 0.0, 0.5, 50.0, 0.0, 0.0, 1.0, 2.0, 0.8, 0.97, 1.0, 1.0, 0.02, 0.18, 0.3, 1.0, 100.0, 100.0]
        };
        let (bw, bh) = (41, 31);
        let small = drawn_on(caustics_process, &values(12.0), 0, bw, bh, 0.0, grey);
        let large = drawn_on(caustics_process, &values(24.0), 0, bw, bh, 0.0, grey);
        grows_from_the_middle("Caustics", &small, &large, bw, bh, true, true);
    }

    /// Ragged Edges' bites grow out of the layer's middle as Detail Size
    /// grows: along an edge through the box's middle row, what is bitten d
    /// from the middle at one size is bitten 2d from it at twice the size.
    #[test]
    fn ragged_bites_grow_from_the_layers_middle() {
        fn upper_half(_x: i32, y: i32) -> [f32; 4] {
            if y <= 20 {
                [0.5, 0.5, 0.5, 1.0]
            } else {
                [0.0; 4]
            }
        }
        let values = |detail: f32| -> Vec<f32> { vec![1.0, 0.55, 0.27, 0.1, 1.0, 10.0, 1.0, 100.0, detail, 3.0, 30.0, 0.0, 1.0] };
        let (bw, bh) = (81, 41);
        let small = drawn_on(ragged_process, &values(60.0), 0, bw, bh, 0.0, upper_half);
        let large = drawn_on(ragged_process, &values(120.0), 0, bw, bh, 0.0, upper_half);
        grows_from_the_middle("Ragged Edges", &small, &large, bw, bh, true, false);
    }

    /// Dust Away's grains are laid from the layer's middle: half way through a
    /// sweep from the left, every grain left of the middle has lifted and every
    /// one right of it is still there, whatever Grain Size -- here 3 px, which
    /// does not go into the 20 px from the box's edge to its middle.
    #[test]
    fn dust_grains_are_laid_from_the_layers_middle() {
        // Progress so that the front stands at the middle, Life 40 %, no
        // roughness, no drift, scatter or swirl.
        let progress = (0.5 / 1.4 * 100.0) as f32;
        let values: Vec<f32> = vec![progress, 0.0, 0.0, 3.0, 0.0, -30.0, 0.0, 0.0, 40.0, 1.0];
        let (bw, bh) = (40, 30);
        let a = drawn_on(dust_process, &values, 0, bw, bh, 0.0, grey);
        for y in 0..bh {
            assert!(pixel(&a, 0, bw, 19, y)[3] < 0.99, "row {y}: the grain just left of the middle lifts");
            assert_eq!(pixel(&a, 0, bw, 20, y), [0.5, 0.5, 0.5, 1.0], "row {y}: the grain just right of it stays");
        }
    }
}
