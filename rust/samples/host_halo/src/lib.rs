//! The sample plugin "Host Halo (SDK V3 sample)" (plugins/host_halo.cpp),
//! moved term for term: no pixel loops, no threading, no graphics code, only
//! the host's own operations described -- a fill, then a halo.

use wavy_sdk::plugin::{Graph, Operation, Request, Sink, WAVY_FILL, WAVY_HALO};
use wavy_sdk::Shared;

unsafe extern "C" fn describe(request: *const Request, sink: *const Sink) -> i32 {
    let (Some(request), Some(sink)) = (request.as_ref(), sink.as_ref()) else { return 1 };
    let Some(append) = sink.append else { return 1 };
    if request.abi_version != 3 {
        return 1;
    }
    let mut operation = Operation::new(WAVY_FILL);
    operation.values[..4].copy_from_slice(&[0.15, 0.5, 1.0, 1.0]);
    if append(sink.context, &operation) != 0 {
        return 1;
    }
    let mut operation = Operation::new(WAVY_HALO);
    operation.values[..5].copy_from_slice(&[12.0, 0.15, 0.5, 1.0, 0.7]);
    append(sink.context, &operation)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectGraphV3() -> *const Graph {
    static API: Shared<Graph> = Shared(Graph {
        struct_size: std::mem::size_of::<Graph>() as u32,
        abi_version: 3,
        describe: Some(describe),
        name: c"Host Halo (SDK V3 sample)".as_ptr(),
    });
    &API.0
}
