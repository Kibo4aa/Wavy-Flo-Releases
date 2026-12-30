//! The effect graph (effect_graph.cpp's executeEffectGraph): what a plugin
//! says it does, as a list of operations its `describe` hands the host one at
//! a time -- each one checked as it comes (every value a number, each in its
//! range, no more than 256) and the list refused whole if one is not -- then
//! the runs of colour operations fused into one, and the processor's passes
//! for the operations that work pixel by pixel: Fill, Gradient, a colour
//! affine, a halo laid behind, and the whole list as one gain and bias when
//! nothing in it reaches past its own pixel. Each term in the C++'s order of
//! operations (`--precision-self-test` holds the core to the C++ it replaced,
//! kept in src/rust_reference_graph.inl). The C++ calls the plugin, chooses
//! the card or the processor, makes the card's passes, blurs and strokes, and
//! keeps the pictures.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

extern "C" {
    // The C runtime's, as the C++'s std::exp2(float), std::hypot, std::cos
    // and std::sin call them.
    fn exp2f(x: f32) -> f32;
    #[cfg_attr(not(windows), link_name = "hypot")]
    fn _hypot(x: f64, y: f64) -> f64;
    fn cos(x: f64) -> f64;
    fn sin(x: f64) -> f64;
}

/// One operation, as the SDK lays it out (sdk/wavy_graph.h WavyOperation).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operation {
    pub struct_size: u32,
    pub code: u32,
    pub values: [f32; 16],
}
const SIZE: u32 = std::mem::size_of::<Operation>() as u32;

pub const RGB_AFFINE: u32 = 1;
pub const EXPOSURE: u32 = 2;
pub const INVERT: u32 = 3;
pub const BLUR: u32 = 4;
pub const HALO: u32 = 5;
pub const STROKE: u32 = 6;
pub const FILL: u32 = 7;
pub const GRADIENT: u32 = 8;

/// The most operations a plugin's list holds.
const MOST: usize = 256;

/// A plugin's list as it is handed over, then fused.
#[derive(Default)]
pub struct Plan {
    pub ops: Vec<Operation>,
    pub invalid: bool,
}

#[inline(always)]
fn unit(v: f32) -> bool {
    (0.0..=1.0).contains(&v)
}

/// `std::floor(v) == v` for a float that is a number.
#[inline(always)]
fn whole(v: f32) -> bool {
    v.floor() == v
}

impl Plan {
    /// An operation handed over (the sink's append): 0 taken, 1 refused --
    /// and the plan with it.
    pub fn append(&mut self, op: Option<&Operation>) -> i32 {
        let Some(op) = op else {
            self.invalid = true;
            return 1;
        };
        if op.struct_size != SIZE || self.ops.len() >= MOST || op.code < RGB_AFFINE || op.code > GRADIENT {
            self.invalid = true;
            return 1;
        }
        if op.values.iter().any(|v| !v.is_finite()) {
            self.invalid = true;
            return 1;
        }
        let v = &op.values;
        if (op.code == EXPOSURE && v[0].abs() > 32.0) || (op.code == INVERT && (v[0] < 0.0 || v[0] > 1.0)) {
            self.invalid = true;
            return 1;
        }
        let mut valid = true;
        if op.code == BLUR || op.code == HALO {
            valid = v[0] >= 0.0 && v[0] <= 8192.0;
        }
        if op.code == HALO {
            valid = valid
                && unit(v[1])
                && unit(v[2])
                && unit(v[3])
                && unit(v[4])
                && v[5].abs() <= 8192.0
                && v[6].abs() <= 8192.0
                && whole(v[5])
                && whole(v[6]);
        }
        if op.code == STROKE {
            valid = v[0] >= 0.0
                && v[0] <= 200.0
                && v[1] >= 0.0
                && v[1] <= 2.0
                && whole(v[1])
                && unit(v[2])
                && unit(v[3])
                && unit(v[4])
                && unit(v[5]);
        }
        if op.code == FILL {
            for &x in &v[..4] {
                valid = valid && unit(x);
            }
        }
        if op.code == GRADIENT {
            for &x in &v[..7] {
                valid = valid && unit(x);
            }
            valid = valid
                && (v[8] == 0.0 || v[8] == 1.0)
                && v[11] > 0.0
                && v[12] > 0.0
                && f64::from(v[11]) <= 1e7
                && f64::from(v[12]) <= 1e7
                && v[7].abs() <= 360.0
                && f64::from(v[9].abs()) <= 1e7
                && f64::from(v[10].abs()) <= 1e7;
        }
        if !valid {
            self.invalid = true;
            return 1;
        }
        self.ops.push(*op);
        0
    }

    /// The list made ready: refused if anything handed over was, else every
    /// run of colour operations fused into one affine. False when refused or
    /// when a fused factor or offset is no longer a finite number.
    pub fn finish(&mut self) -> bool {
        if self.invalid {
            return false;
        }
        let mut optimized: Vec<Operation> = Vec::with_capacity(self.ops.len());
        for op in &self.ops {
            if op.code <= INVERT {
                let mut affine = Operation { struct_size: SIZE, code: RGB_AFFINE, values: [0.0; 16] };
                for c in 0..3 {
                    affine.values[c] = if op.code == RGB_AFFINE {
                        op.values[c]
                    } else if op.code == EXPOSURE {
                        // SAFETY: the C runtime's.
                        unsafe { exp2f(op.values[0]) }
                    } else {
                        1.0 - 2.0 * op.values[0]
                    };
                    affine.values[c + 3] = if op.code == RGB_AFFINE {
                        op.values[c + 3]
                    } else if op.code == INVERT {
                        op.values[0]
                    } else {
                        0.0
                    };
                }
                match optimized.last_mut() {
                    Some(last) if last.code == RGB_AFFINE => {
                        for c in 0..3 {
                            last.values[c] *= affine.values[c];
                            last.values[c + 3] = last.values[c + 3] * affine.values[c] + affine.values[c + 3];
                            if !last.values[c].is_finite() || !last.values[c + 3].is_finite() {
                                return false;
                            }
                        }
                    }
                    _ => optimized.push(affine),
                }
            } else {
                optimized.push(*op);
            }
        }
        self.ops = optimized;
        true
    }

    /// The whole list as one gain and one offset a colour, for a list with
    /// nothing in it that reaches past its own pixel: None when either is no
    /// longer a finite number.
    pub fn gain(&self) -> Option<([f32; 3], [f32; 3])> {
        let (mut gain, mut bias) = ([1.0f32; 3], [0.0f32; 3]);
        for op in &self.ops {
            for c in 0..3 {
                let (a, b) = if op.code == RGB_AFFINE {
                    (op.values[c], op.values[c + 3])
                } else if op.code == EXPOSURE {
                    // SAFETY: the C runtime's.
                    (unsafe { exp2f(op.values[0]) }, 0.0)
                } else {
                    (1.0 - 2.0 * op.values[0], op.values[0])
                };
                gain[c] *= a;
                bias[c] = bias[c] * a + b;
                if !gain[c].is_finite() || !bias[c].is_finite() {
                    return None;
                }
            }
        }
        Some((gain, bias))
    }
}

/// `std::clamp` as MSVC has it: the upper bound looked at first.
#[inline(always)]
fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// `std::max` as MSVC has it: the first unless the second is greater.
#[inline(always)]
fn max_f64(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

/// A Fill, Gradient or colour affine over straight RGBA32F pixels (rows of
/// `stride` floats), as the processor's way of the spatial list did it.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn point(pixels: *mut f32, stride: isize, width: i32, height: i32, op: &Operation, rows: Parallel) {
    if width <= 0 {
        return;
    }
    let v = op.values;
    let angle = f64::from(v[7]) * 3.141592653589793 / 180.0;
    let (dx_axis, dy_axis) = (cos(angle), sin(angle));
    let gradient_span = max_f64(1.0, dx_axis.abs() * f64::from(v[11]) + dy_axis.abs() * f64::from(v[12]));
    let longest = if v[11] < v[12] { v[12] } else { v[11] };
    let radial_extent = max_f64(1.0, f64::from(longest) * 0.5);
    let (mut gain, mut bias) = ([0.0f32; 3], [0.0f32; 3]);
    for c in 0..3 {
        gain[c] = if op.code == RGB_AFFINE {
            v[c]
        } else if op.code == EXPOSURE {
            exp2f(v[0])
        } else {
            1.0 - 2.0 * v[0]
        };
        bias[c] = if op.code == RGB_AFFINE {
            v[c + 3]
        } else if op.code == INVERT {
            v[0]
        } else {
            0.0
        };
    }
    let px = Out(pixels);
    let code = op.code;
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's, whole pixels of four floats.
            let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(y as isize * stride) as *mut [f32; 4], width as usize) };
            if code == FILL {
                for p in row.iter_mut() {
                    p[0] = v[0];
                    p[1] = v[1];
                    p[2] = v[2];
                    p[3] *= v[3];
                }
            } else if code == GRADIENT {
                for (x, p) in row.iter_mut().enumerate() {
                    let dx = x as f64 + 0.5 - f64::from(v[9]);
                    let dy = y as f64 + 0.5 - f64::from(v[10]);
                    let t = if v[8] != 0.0 {
                        // SAFETY: the C runtime's.
                        (unsafe { _hypot(dx, dy) }) / radial_extent
                    } else {
                        0.5 + (dx * dx_axis + dy * dy_axis) / gradient_span
                    };
                    let t = clamp_f64(t, 0.0, 1.0);
                    let amount = v[6];
                    for c in 0..3 {
                        let kept = p[c] * (1.0f32 - amount);
                        let toward = (f64::from(v[c]) * (1.0 - t) + f64::from(v[c + 3]) * t) * f64::from(amount);
                        p[c] = (f64::from(kept) + toward) as f32;
                    }
                }
            } else {
                affine_row(row, gain, bias);
            }
        }
    });
}

/// A halo laid behind premultiplied RGBA32F pixels: the blurred picture's
/// alpha (`halo`, rows of `halo_stride` floats) moved by the operation's
/// whole offset, times its alpha, coloured, under what is there.
///
/// # Safety
/// Both pictures hold what they say; `halo` is not `pixels`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn halo(
    pixels: *mut f32, stride: isize, width: i32, height: i32, halo: *const f32, halo_stride: isize, halo_width: i32, halo_height: i32,
    op: &Operation, rows: Parallel,
) {
    if width <= 0 {
        return;
    }
    let v = op.values;
    // int(v[5]), int(v[6]): whole numbers within 8,192 (append checked).
    let (ox, oy) = (v[5] as i32, v[6] as i32);
    let (px, under) = (Out(pixels), In(halo));
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(y as isize * stride) as *mut [f32; 4], width as usize) };
            let sy = y - oy;
            for (x, p) in row.iter_mut().enumerate() {
                let sx = x as i32 - ox;
                let mut a = if sx >= 0 && sy >= 0 && sx < halo_width && sy < halo_height {
                    // SAFETY: a pixel of the halo.
                    unsafe { *under.at().offset(sy as isize * halo_stride + sx as isize * 4 + 3) * v[4] }
                } else {
                    0.0
                };
                a *= 1.0 - p[3];
                for c in 0..3 {
                    p[c] += v[c + 1] * a;
                }
                p[3] += a;
            }
        }
    });
}

/// Every colour times its gain plus its offset, over straight RGBA32F pixels:
/// the whole list in one pass when nothing in it reaches past its own pixel.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn affine(pixels: *mut f32, stride: isize, width: i32, height: i32, gain: [f32; 3], bias: [f32; 3], rows: Parallel) {
    if width <= 0 {
        return;
    }
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(y as isize * stride) as *mut [f32; 4], width as usize) };
            affine_row(row, gain, bias);
        }
    });
}

/// Each colour of a row times its gain plus its offset, alpha left as it is:
/// on x86-64 a pixel at a time in one SSE register (the same multiply and add
/// each colour had one at a time, so the same numbers), its alpha put back
/// bit for bit.
#[inline(always)]
fn affine_row(row: &mut [[f32; 4]], gain: [f32; 3], bias: [f32; 3]) {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // SAFETY: SSE2 is every x86-64 processor's; each pixel is four floats.
        unsafe {
            let g = _mm_setr_ps(gain[0], gain[1], gain[2], 1.0);
            let b = _mm_setr_ps(bias[0], bias[1], bias[2], 0.0);
            let colours = _mm_castsi128_ps(_mm_setr_epi32(-1, -1, -1, 0));
            for p in row.iter_mut() {
                let v = _mm_loadu_ps(p.as_ptr());
                let worked = _mm_add_ps(_mm_mul_ps(v, g), b);
                _mm_storeu_ps(p.as_mut_ptr(), _mm_or_ps(_mm_and_ps(colours, worked), _mm_andnot_ps(colours, v)));
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    for p in row.iter_mut() {
        for c in 0..3 {
            p[c] = p[c] * gain[c] + bias[c];
        }
    }
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;
    use std::ffi::c_void;

    /// A plan for a plugin's list, the core's until wavy_graph_plan_free.
    #[no_mangle]
    pub extern "C" fn wavy_graph_plan_new() -> *mut Plan {
        Box::into_raw(Box::default())
    }

    /// # Safety
    /// `plan` from wavy_graph_plan_new, or null.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_plan_free(plan: *mut Plan) {
        if !plan.is_null() {
            drop(Box::from_raw(plan));
        }
    }

    /// The sink's append (WavyGraphSink::append, context the plan): 0 when
    /// the operation is taken, 1 when it is refused, and the plan with it.
    /// The operation's size is read first and the rest only when it is an
    /// operation's.
    ///
    /// # Safety
    /// `plan` from wavy_graph_plan_new; `op` null or readable for its size.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_append(plan: *mut c_void, op: *const Operation) -> i32 {
        let Some(plan) = (plan as *mut Plan).as_mut() else { return 1 };
        if op.is_null() || (op as *const u32).read_unaligned() != SIZE {
            plan.invalid = true;
            return 1;
        }
        let op = op.read_unaligned();
        plan.append(Some(&op))
    }

    /// The list made ready (fused): 0, or 1 when it is refused.
    ///
    /// # Safety
    /// `plan` from wavy_graph_plan_new.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_plan_finish(plan: *mut Plan) -> i32 {
        match plan.as_mut() {
            Some(plan) => i32::from(!plan.finish()),
            None => 1,
        }
    }

    /// The plan's operations, until it is changed or freed.
    ///
    /// # Safety
    /// `plan` from wavy_graph_plan_new; `ops` writable.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_plan_ops(plan: *const Plan, ops: *mut *const Operation) -> usize {
        let Some(plan) = plan.as_ref() else { return 0 };
        if !ops.is_null() {
            *ops = plan.ops.as_ptr();
        }
        plan.ops.len()
    }

    /// The whole list as one gain and offset a colour (three floats each):
    /// 1 when one of them is no longer a finite number.
    ///
    /// # Safety
    /// `plan` from wavy_graph_plan_new; `gain` and `bias` three floats each.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_plan_gain(plan: *const Plan, gain: *mut f32, bias: *mut f32) -> i32 {
        let Some(plan) = plan.as_ref() else { return 1 };
        match plan.gain() {
            Some((g, b)) => {
                std::ptr::copy_nonoverlapping(g.as_ptr(), gain, 3);
                std::ptr::copy_nonoverlapping(b.as_ptr(), bias, 3);
                0
            }
            None => 1,
        }
    }

    /// A Fill, Gradient or colour affine (`op`) over straight RGBA32F pixels.
    ///
    /// # Safety
    /// The picture holds what it says; `op` an operation.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_point(
        pixels: *mut f32, stride: i64, width: i32, height: i32, op: *const Operation, rows: Option<ParallelFor>, host: *mut c_void,
    ) {
        let (Some(rows), Some(op)) = (rows, op.as_ref()) else { return };
        if pixels.is_null() {
            return;
        }
        point(pixels, stride as isize, width, height, op, Parallel { run: rows, host });
    }

    /// A halo (`op`) laid behind premultiplied RGBA32F pixels from the
    /// blurred picture `halo`.
    ///
    /// # Safety
    /// The pictures hold what they say; `op` an operation.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_halo(
        pixels: *mut f32, stride: i64, width: i32, height: i32, halo: *const f32, halo_stride: i64, halo_width: i32, halo_height: i32,
        op: *const Operation, rows: Option<ParallelFor>, host: *mut c_void,
    ) {
        let (Some(rows), Some(op)) = (rows, op.as_ref()) else { return };
        if pixels.is_null() || (halo.is_null() && halo_width > 0 && halo_height > 0) {
            return;
        }
        super::halo(pixels, stride as isize, width, height, halo, halo_stride as isize, halo_width, halo_height, op, Parallel { run: rows, host });
    }

    /// The whole list's gain and offset (three floats each) over straight
    /// RGBA32F pixels.
    ///
    /// # Safety
    /// The picture holds what it says; `gain` and `bias` three floats each.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_graph_affine(
        pixels: *mut f32, stride: i64, width: i32, height: i32, gain: *const f32, bias: *const f32, rows: Option<ParallelFor>,
        host: *mut c_void,
    ) {
        let Some(rows) = rows else { return };
        if pixels.is_null() || gain.is_null() || bias.is_null() {
            return;
        }
        let gain = *(gain as *const [f32; 3]);
        let bias = *(bias as *const [f32; 3]);
        affine(pixels, stride as isize, width, height, gain, bias, Parallel { run: rows, host });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(code: u32, values: &[f32]) -> Operation {
        let mut o = Operation { struct_size: SIZE, code, values: [0.0; 16] };
        o.values[..values.len()].copy_from_slice(values);
        o
    }

    #[test]
    fn the_affine_four_at_once_is_one_at_a_time() {
        let alphas = [1.0f32, -0.0, 0.0, f32::NAN, f32::from_bits(0x7f80_0001), f32::INFINITY, 0.5];
        let colours = [0.25f32, -3.0, f32::NAN, f32::NEG_INFINITY, 1e30, -0.0, 7.5];
        let (gain, bias) = ([1.5f32, -2.0, 0.0], [0.125f32, 3.0, -0.0]);
        let mut row: Vec<[f32; 4]> = alphas.iter().zip(colours.iter()).map(|(&a, &c)| [c, c * 0.5, -c, a]).collect();
        let want: Vec<[u32; 4]> = row
            .iter()
            .map(|p| {
                let mut q = *p;
                for c in 0..3 {
                    q[c] = q[c] * gain[c] + bias[c];
                }
                [q[0].to_bits(), q[1].to_bits(), q[2].to_bits(), q[3].to_bits()]
            })
            .collect();
        affine_row(&mut row, gain, bias);
        for (got, want) in row.iter().zip(&want) {
            for c in 0..4 {
                let (g, w) = (got[c], f32::from_bits(want[c]));
                assert!(g.to_bits() == want[c] || (g.is_nan() && w.is_nan() && c < 3), "{got:?}");
            }
        }
    }

    #[test]
    fn an_operation_is_72_bytes() {
        assert_eq!(SIZE, 72);
    }

    #[test]
    fn colour_runs_fuse_and_bad_ones_refuse() {
        let mut plan = Plan::default();
        assert_eq!(plan.append(Some(&op(EXPOSURE, &[1.0]))), 0);
        assert_eq!(plan.append(Some(&op(INVERT, &[1.0]))), 0);
        assert!(plan.finish());
        assert_eq!(plan.ops.len(), 1);
        // 2x, then 1 - x: -2x + 1.
        assert_eq!(&plan.ops[0].values[..6], &[-2.0, -2.0, -2.0, 1.0, 1.0, 1.0]);
        let mut bad = Plan::default();
        assert_eq!(bad.append(Some(&op(BLUR, &[-1.0]))), 1);
        assert!(!bad.finish());
        let mut nan = Plan::default();
        assert_eq!(nan.append(Some(&op(FILL, &[f32::NAN]))), 1);
        let mut many = Plan::default();
        for _ in 0..256 {
            assert_eq!(many.append(Some(&op(INVERT, &[0.5]))), 0);
        }
        assert_eq!(many.append(Some(&op(INVERT, &[0.5]))), 1);
    }
}
