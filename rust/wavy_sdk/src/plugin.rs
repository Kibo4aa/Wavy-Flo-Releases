//! The older single-effect plugin ABI (sdk/wavy_plugin.h and wavy_graph.h),
//! laid out as C lays it out: what such a plugin exports and what the host
//! hands it. The host (wavy_render::legacy) and the sample plugins
//! (rust/samples) use these same definitions.
//!
//! A plugin exports `wavyGetEffectV1` (how it is found, 8 bits a channel),
//! and any of `wavyGetEffectV2` (16 and 32 bits), `wavyGetEffectGraphV3`
//! (host operations instead of pixels; a graph with a name needs no V1),
//! `wavyGetEffectV4` (controls), `wavyGetParallelV1` (bands across the
//! cores) and `wavyGetShaderV1` (the same maths for the graphics card).

use std::ffi::{c_char, c_void};

// Control kinds (WavyParameterKind); numbered as the pack SDK's.
pub const WAVY_FLOAT: u32 = 1;
pub const WAVY_BOOL: u32 = 2;
pub const WAVY_CHOICE: u32 = 3;
pub const WAVY_COLOR: u32 = 4;

// Effect graph operations (WavyOperationCode).
pub const WAVY_RGB_AFFINE: u32 = 1;
pub const WAVY_EXPOSURE: u32 = 2;
pub const WAVY_INVERT: u32 = 3;
pub const WAVY_BLUR: u32 = 4;
pub const WAVY_HALO: u32 = 5;
pub const WAVY_STROKE: u32 = 6;
pub const WAVY_FILL: u32 = 7;
pub const WAVY_GRADIENT: u32 = 8;

pub type Available = unsafe extern "C" fn() -> i32;
/// ABI 1: RGBA8, straight alpha, in place; 0 on success.
pub type ProcessV1 = unsafe extern "C" fn(rgba: *mut u8, width: i32, height: i32, stride: i32, amount: f32) -> i32;
/// ABI 2: 16-bit integers or 32-bit floats a channel.
pub type ProcessV2 = unsafe extern "C" fn(rgba: *mut c_void, width: i32, height: i32, stride: i32, depth: i32, amount: f32) -> i32;
/// ABI 4: with the controls' values.
pub type ProcessV4 = unsafe extern "C" fn(pixels: *mut c_void, width: i32, height: i32, stride: i32, depth: i32, values: *const f32, value_count: i32) -> i32;
pub type Describe = unsafe extern "C" fn(request: *const Request, sink: *const Sink) -> i32;
pub type Append = unsafe extern "C" fn(context: *mut c_void, operation: *const Operation) -> i32;

/// WavyEffectV1.
#[repr(C)]
pub struct V1 {
    pub abi_version: u32,
    pub name: *const c_char,
    pub available: Option<Available>,
    pub process: Option<ProcessV1>,
}

/// WavyEffectV2: supported_depths bit 2 = RGBA16, bit 4 = RGBA32F.
#[repr(C)]
pub struct V2 {
    pub abi_version: u32,
    pub supported_depths: u32,
    pub process: Option<ProcessV2>,
}

/// WavyEffectGraphV3.
#[repr(C)]
pub struct Graph {
    pub struct_size: u32,
    pub abi_version: u32,
    pub describe: Option<Describe>,
    pub name: *const c_char,
}

/// WavyParameter.
#[repr(C)]
pub struct Param {
    pub struct_size: u32,
    pub kind: u32,
    pub id: *const c_char,
    pub label: *const c_char,
    pub minimum: f32,
    pub maximum: f32,
    pub initial: f32,
    pub step: f32,
    pub choices: *const c_char,
}

/// WavyEffectV4.
#[repr(C)]
pub struct V4 {
    pub struct_size: u32,
    pub abi_version: u32,
    pub supported_depths: u32,
    pub parameter_count: i32,
    pub parameters: *const Param,
    pub process: Option<ProcessV4>,
}

/// WavyParallelV1.
#[repr(C)]
pub struct Parallel {
    pub struct_size: u32,
    pub abi_version: u32,
    /// Nonzero: safe on several threads at once.
    pub reentrant: i32,
    /// Rows above and below a written row that are read.
    pub row_reach: i32,
}

/// WavyShaderV1.
#[repr(C)]
pub struct Shader {
    pub struct_size: u32,
    pub abi_version: u32,
    pub source: *const c_char,
}

/// WavyGraphRequest.
#[repr(C)]
pub struct Request {
    pub struct_size: u32,
    pub abi_version: u32,
    pub width: i32,
    pub height: i32,
    pub depth: i32,
    pub amount: f32,
}

/// WavyGraphSink.
#[repr(C)]
pub struct Sink {
    pub struct_size: u32,
    pub context: *mut c_void,
    /// The host copies the operation at once; nonzero: stop.
    pub append: Option<Append>,
}

/// One operation of an effect graph (WavyOperation).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Operation {
    pub struct_size: u32,
    pub code: u32,
    pub values: [f32; 16],
}

impl Operation {
    /// An operation of `code` with every value 0.
    pub const fn new(code: u32) -> Operation {
        Operation { struct_size: std::mem::size_of::<Operation>() as u32, code, values: [0.0; 16] }
    }
}
