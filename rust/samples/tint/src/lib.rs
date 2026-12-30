//! The sample plugin "Tint (SDK controls sample)" (plugins/tint.cpp), moved
//! term for term: controls the host draws and remembers (SDK 4), the V1 entry
//! it is found by, the same maths as a shader for the graphics card, and
//! pointwise, so it may be cut into bands across the cores.

use std::ffi::c_void;
use std::ptr::null;

use wavy_sdk::plugin::{Parallel, Param, Shader, V1, V4, WAVY_BOOL, WAVY_CHOICE, WAVY_COLOR, WAVY_FLOAT};
use wavy_sdk::Shared;

const fn control(kind: u32, id: &std::ffi::CStr, label: &std::ffi::CStr, maximum: f32, initial: f32, step: f32) -> Param {
    Param {
        struct_size: std::mem::size_of::<Param>() as u32,
        kind,
        id: id.as_ptr(),
        label: label.as_ptr(),
        minimum: 0.0,
        maximum,
        initial,
        step,
        choices: null(),
    }
}

static PARAMETERS: Shared<[Param; 4]> = Shared([
    control(WAVY_COLOR, c"tint", c"Tint", 1.0, 1.0, 0.0),
    control(WAVY_FLOAT, c"amount", c"Amount", 1.0, 0.5, 0.01),
    Param { choices: c"Mix\nMultiply\nScreen".as_ptr(), ..control(WAVY_CHOICE, c"mode", c"Mode", 2.0, 0.0, 1.0) },
    control(WAVY_BOOL, c"preserveLuma", c"Keep brightness", 1.0, 1.0, 1.0),
]);

unsafe extern "C" fn available() -> i32 {
    1
}

// Straight alpha, so the colour channels stand on their own and nothing has to
// be divided out first.
fn blend(source: f32, tint: f32, mode: i32) -> f32 {
    match mode {
        1 => source * tint,
        2 => 1.0 - (1.0 - source) * (1.0 - tint),
        _ => tint,
    }
}

unsafe extern "C" fn process(pixels: *mut c_void, width: i32, height: i32, stride: i32, depth: i32, values: *const f32, value_count: i32) -> i32 {
    if pixels.is_null() || width < 1 || height < 1 || values.is_null() || value_count < 7 {
        return 1;
    }
    let values = std::slice::from_raw_parts(values, 7);
    let tint = [values[0].clamp(0.0, 1.0), values[1].clamp(0.0, 1.0), values[2].clamp(0.0, 1.0)];
    let strength = (values[3] * values[4]).clamp(0.0, 1.0); // alpha * amount
    let mode = (values[5] + 0.5) as i32;
    let keep_luma = values[6] >= 0.5;
    let bytes = if depth == 8 { 1 } else if depth == 16 { 2 } else { 4 };
    if stride < width.saturating_mul(4 * bytes) {
        return 1;
    }
    for y in 0..height as usize {
        let row = pixels.cast::<u8>().add(y * stride as usize);
        for x in 0..width as usize {
            let mut channel = [0.0f32; 3];
            for (c, v) in channel.iter_mut().enumerate() {
                *v = if depth == 8 {
                    f32::from(*row.add(x * 4 + c)) / 255.0
                } else if depth == 16 {
                    f32::from(*row.cast::<u16>().add(x * 4 + c)) / 65535.0
                } else {
                    *row.cast::<f32>().add(x * 4 + c)
                };
            }
            let before = 0.2126 * channel[0] + 0.7152 * channel[1] + 0.0722 * channel[2];
            for (v, t) in channel.iter_mut().zip(tint) {
                *v = *v * (1.0 - strength) + blend(*v, t, mode) * strength;
            }
            if keep_luma {
                let after = 0.2126 * channel[0] + 0.7152 * channel[1] + 0.0722 * channel[2];
                if after > 1e-5 {
                    for v in &mut channel {
                        *v *= before / after;
                    }
                }
            }
            for (c, v) in channel.into_iter().enumerate() {
                // Only the 32-bit path may exceed one: the others have nowhere to put it.
                if depth == 8 {
                    *row.add(x * 4 + c) = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                } else if depth == 16 {
                    *row.cast::<u16>().add(x * 4 + c) = (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
                } else {
                    *row.cast::<f32>().add(x * 4 + c) = v.max(0.0);
                }
            }
        }
    }
    0
}

// V1 is still what the host discovers a plugin by, and what an older host would
// call. It runs the same code at the values the plugin was born with.
unsafe extern "C" fn process_v1(rgba: *mut u8, width: i32, height: i32, stride: i32, amount: f32) -> i32 {
    let fallback: [f32; 7] = [1.0, 1.0, 1.0, 1.0, amount.clamp(0.0, 1.0) * 0.5, 0.0, 1.0];
    process(rgba.cast(), width, height, stride, 8, fallback.as_ptr(), 7)
}

// The same maths again, for the card, line for line with process() above: the
// host checks the two agree before it trusts it.
const SHADER: &std::ffi::CStr = cr#"
vec3 blendAt(vec3 source, vec3 tint, int mode) {
  if (mode == 1) return source * tint;
  if (mode == 2) return vec3(1.0) - (vec3(1.0) - source) * (vec3(1.0) - tint);
  return tint;
}
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  vec3 tint = clamp(vec3(values[0], values[1], values[2]), 0.0, 1.0);
  float strength = clamp(values[3] * values[4], 0.0, 1.0);
  int mode = int(values[5] + 0.5);
  bool keepLuma = values[6] >= 0.5;
  vec3 channel = colour.rgb;
  float before = dot(channel, vec3(0.2126, 0.7152, 0.0722));
  channel = mix(channel, blendAt(channel, tint, mode), strength);
  if (keepLuma) {
    float after = dot(channel, vec3(0.2126, 0.7152, 0.0722));
    if (after > 1e-5) channel *= before / after;
  }
  return vec4(processingDepth == 32 ? max(channel, vec3(0.0))
                                    : clamp(channel, 0.0, 1.0), colour.a);
}
"#;

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectV4() -> *const V4 {
    static API: Shared<V4> = Shared(V4 {
        struct_size: std::mem::size_of::<V4>() as u32,
        abi_version: 4,
        supported_depths: 1 | 2 | 4,
        parameter_count: 4,
        parameters: PARAMETERS.0.as_ptr(),
        process: Some(process),
    });
    &API.0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectV1() -> *const V1 {
    static API: Shared<V1> = Shared(V1 { abi_version: 1, name: c"Tint (SDK controls sample)".as_ptr(), available: Some(available), process: Some(process_v1) });
    &API.0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetShaderV1() -> *const Shader {
    static API: Shared<Shader> = Shared(Shader { struct_size: std::mem::size_of::<Shader>() as u32, abi_version: 1, source: SHADER.as_ptr() });
    &API.0
}

// Pointwise and holding nothing between calls, so the host spreads it across
// every core -- if it measures that doing so is worth it.
#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetParallelV1() -> *const Parallel {
    static API: Shared<Parallel> = Shared(Parallel { struct_size: std::mem::size_of::<Parallel>() as u32, abi_version: 1, reentrant: 1, row_reach: 0 });
    &API.0
}
