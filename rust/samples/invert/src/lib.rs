//! The sample plugin "Invert" (plugins/invert.cpp), moved term for term. It
//! keeps the C++ sample's name, which projects save, and shows the three ways
//! a plugin can work: an effect graph (the host's own operation, preferred),
//! its own pixels at 16 and 32 bits, and at 8. Pointwise, so it may be cut
//! into bands across the cores.

use std::ffi::c_void;
use std::ptr::null;

use wavy_sdk::plugin::{Graph, Operation, Parallel, Request, Sink, V1, V2, WAVY_INVERT};
use wavy_sdk::Shared;

unsafe extern "C" fn available() -> i32 {
    1
}

unsafe extern "C" fn describe(request: *const Request, sink: *const Sink) -> i32 {
    let (Some(request), Some(sink)) = (request.as_ref(), sink.as_ref()) else { return 1 };
    let Some(append) = sink.append else { return 1 };
    if request.abi_version != 3 {
        return 1;
    }
    let mut operation = Operation::new(WAVY_INVERT);
    operation.values[0] = request.amount.clamp(0.0, 1.0);
    append(sink.context, &operation)
}

unsafe extern "C" fn process(rgba: *mut u8, width: i32, height: i32, stride: i32, amount: f32) -> i32 {
    if rgba.is_null() || width < 1 || height < 1 || stride < width.saturating_mul(4) {
        return 1;
    }
    let amount = amount.clamp(0.0, 1.0);
    for y in 0..height as usize {
        let row = rgba.add(y * stride as usize);
        for x in 0..width as usize {
            for c in 0..3 {
                let v = row.add(x * 4 + c);
                let value = i32::from(*v);
                *v = (value as f32 * (1.0 - amount) + (255 - value) as f32 * amount + 0.5) as u8;
            }
        }
    }
    0
}

unsafe extern "C" fn process_precision(pixels: *mut c_void, width: i32, height: i32, stride: i32, depth: i32, amount: f32) -> i32 {
    if pixels.is_null() || width < 1 || height < 1 || (depth != 16 && depth != 32) || stride < width.saturating_mul(if depth == 16 { 8 } else { 16 }) {
        return 1;
    }
    let amount = amount.clamp(0.0, 1.0);
    for y in 0..height as usize {
        let row = pixels.cast::<u8>().add(y * stride as usize);
        for x in 0..width as usize {
            for c in 0..3 {
                if depth == 16 {
                    let v = row.cast::<u16>().add(x * 4 + c);
                    let value = i32::from(*v);
                    *v = (value as f32 * (1.0 - amount) + (65535 - value) as f32 * amount + 0.5) as u16;
                } else {
                    let v = row.cast::<f32>().add(x * 4 + c);
                    *v = *v * (1.0 - amount) + (1.0 - *v) * amount;
                }
            }
        }
    }
    0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectV1() -> *const V1 {
    static API: Shared<V1> = Shared(V1 { abi_version: 1, name: c"Invert (sample C++ plugin)".as_ptr(), available: Some(available), process: Some(process) });
    &API.0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectV2() -> *const V2 {
    static API: Shared<V2> = Shared(V2 { abi_version: 2, supported_depths: 6, process: Some(process_precision) });
    &API.0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectGraphV3() -> *const Graph {
    static API: Shared<Graph> = Shared(Graph { struct_size: std::mem::size_of::<Graph>() as u32, abi_version: 3, describe: Some(describe), name: null() });
    &API.0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetParallelV1() -> *const Parallel {
    static API: Shared<Parallel> = Shared(Parallel { struct_size: std::mem::size_of::<Parallel>() as u32, abi_version: 1, reentrant: 1, row_reach: 0 });
    &API.0
}
