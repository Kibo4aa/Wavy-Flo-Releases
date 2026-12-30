//! The sample plugin "Vertical Blur (SDK reach sample)"
//! (plugins/vertical_blur.cpp), moved term for term. It reads outside the row
//! it writes, which is the case the host cannot split blindly: it declares how
//! far it reaches, the host gives each band those extra rows from an untouched
//! copy and takes back only the rows the band owns, so the picture is the same
//! on one core or twenty.

use wavy_sdk::plugin::{Parallel, V1};
use wavy_sdk::Shared;

const REACH: i32 = 8;

unsafe extern "C" fn available() -> i32 {
    1
}

unsafe extern "C" fn process(rgba: *mut u8, width: i32, height: i32, stride: i32, amount: f32) -> i32 {
    if rgba.is_null() || width < 1 || height < 1 || stride < width.saturating_mul(4) {
        return 1;
    }
    let amount = amount.clamp(0.0, 1.0);
    let reach = ((REACH as f32 * amount + 0.5) as i32).max(1);
    // The obligation that comes with declaring a reach: read from a copy, so a
    // row already written never changes what is read next.
    let (w, h, stride) = (width as usize, height as usize, stride as usize);
    let mut source = vec![0u8; h * w * 4];
    for y in 0..h {
        std::ptr::copy_nonoverlapping(rgba.add(y * stride), source.as_mut_ptr().add(y * w * 4), w * 4);
    }
    for y in 0..h {
        let out = rgba.add(y * stride);
        for x in 0..w {
            for c in 0..4 {
                let (mut total, mut taken) = (0i32, 0i32);
                for dy in -reach..=reach {
                    let at = y as i32 + dy;
                    if at < 0 || at >= height {
                        continue;
                    }
                    total += i32::from(source[(at as usize * w + x) * 4 + c]);
                    taken += 1;
                }
                *out.add(x * 4 + c) = (total / taken.max(1)) as u8;
            }
        }
    }
    0
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetEffectV1() -> *const V1 {
    static API: Shared<V1> = Shared(V1 { abi_version: 1, name: c"Vertical Blur (SDK reach sample)".as_ptr(), available: Some(available), process: Some(process) });
    &API.0
}

// Reentrant, and reading up to REACH rows either side of the row it writes.
#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn wavyGetParallelV1() -> *const Parallel {
    static API: Shared<Parallel> = Shared(Parallel { struct_size: std::mem::size_of::<Parallel>() as u32, abi_version: 1, reentrant: 1, row_reach: REACH });
    &API.0
}
