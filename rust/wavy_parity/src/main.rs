//! Holds a Rust effect pack to the C++ pack it replaces.
//!
//!     wavy_parity --cpp <C++ pack.wfx> --rust <Rust pack.wfx> [--effect <id>] [--runs N] [--seed S] [--file <path>] [--list]
//!
//! Both packs are loaded as the host loads them (LoadLibrary, `wfxEffectCount`,
//! `wfxEffectAt`) and every effect they share by id is held to the other's:
//! its description (kind, ids, labels, limits, choices, flags, shader text,
//! which entry points it has, help lines), then, over random pictures and
//! random values, what `process` returns and writes, `inert`, `varies`,
//! `reach`, `controlState`, `shaderPasses`, and `prepare` + `span` on float
//! pixels -- every float compared by its bits. An effect that only one pack has
//! is reported, not failed.
//!
//! The context handed over is the whole ABI 10 context the C++ header ends at
//! (160 bytes: parallelFor, sound(), layerPicture(), layerPictureAt(),
//! framesPerSecond), its callbacks answering from hashes, so the same call gives
//! both packs the same input and effects that hear or see other layers are held
//! to each other too. Exit code 0 only when nothing differs.
//!
//! With `--file <path>` (a .cube file, say), WAVY_LUT_FILE is set to it and every
//! effect that has buttons is pressed: each button on each pack against a host
//! that keeps what `setData` is given and says what `message` is told, and the
//! return values, messages and kept bytes are held to each other. What the C++
//! pack kept is then handed to both packs as the project's data for most of the
//! trials (now and then at an address that is not a float's), and `describe` is
//! held to itself with and without it.

use std::ffi::{c_char, c_void, CStr, CString};
use std::os::windows::ffi::OsStrExt;
use std::process::ExitCode;

use wavy_sdk::{
    Data, Effect, Job, Parameter, Press, Pressed, WFX_BOOL, WFX_BUTTON, WFX_CHOICE, WFX_COLOR, WFX_CURVE, WFX_FLOAT, WFX_LAYER, WFX_MASK, WFX_POINT, WFX_POINT_3D,
};

// Flags added to the C++ header after ABI 10 (the Rust SDK does not name them yet).
const HEARS_SOUND: u32 = 16;
const SEES_LAYERS: u32 = 32;
const SEES_TIMES: u32 = 64;

// ---- Windows' loader, called directly (no crate) --------------------------------------------------------------

extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
}
const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 8;

type CountFn = unsafe extern "C" fn() -> i32;
type AtFn = unsafe extern "C" fn(i32) -> *const Effect;

struct Pack {
    path: String,
    effects: Vec<*const Effect>,
}

fn load(path: &str) -> Result<Pack, String> {
    let wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(Some(0)).collect();
    // SAFETY: a NUL-ended path; the module is never unloaded.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if module.is_null() {
        return Err(format!("{path}: cannot be loaded (error {})", unsafe { GetLastError() }));
    }
    // SAFETY: the two exports the SDK names, of these types.
    unsafe {
        let count = GetProcAddress(module, c"wfxEffectCount".as_ptr().cast());
        let at = GetProcAddress(module, c"wfxEffectAt".as_ptr().cast());
        if count.is_null() || at.is_null() {
            return Err(format!("{path}: no wfxEffectCount / wfxEffectAt"));
        }
        let count: CountFn = std::mem::transmute(count);
        let at: AtFn = std::mem::transmute(at);
        let mut effects = Vec::new();
        for i in 0..count() {
            let e = at(i);
            if e.is_null() {
                return Err(format!("{path}: effect {i} is null"));
            }
            effects.push(e);
        }
        Ok(Pack { path: path.to_string(), effects })
    }
}

fn cs(p: *const c_char) -> String {
    if p.is_null() {
        "<null>".into()
    } else {
        // SAFETY: a C string the pack holds for as long as it is loaded.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

fn effect_id(e: &Effect) -> String {
    cs(e.id)
}

// ---- The context both packs are handed ---------------------------------------------------------------------------

#[repr(C)]
struct SoundRequest {
    struct_size: u32,
    kind: i32,
    layer: i32,
    reserved: i32,
    offset: f64,
    span: f64,
    low_hz: f32,
    high_hz: f32,
    range: f32,
    tilt: f32,
    fall: f32,
}

#[repr(C)]
struct Ctx {
    struct_size: u32,
    depth: i32,
    seconds: f64,
    frame: f64,
    scale: f64,
    box_x: f64,
    box_y: f64,
    box_width: f64,
    box_height: f64,
    parallel_for: Option<unsafe extern "C" fn(i32, Option<Job>, *mut c_void)>,
    data_count: i32,
    data: *const c_void,
    origin_x: i32,
    origin_y: i32,
    raster_width: i32,
    raster_height: i32,
    sound: Option<unsafe extern "C" fn(*const Ctx, *const SoundRequest, *mut f32, i32) -> i32>,
    sound_host: *const c_void,
    layer_picture: Option<unsafe extern "C" fn(*const Ctx, i32, i32, *mut c_void, i32) -> i32>,
    layer_host: *const c_void,
    layer_picture_at: Option<unsafe extern "C" fn(*const Ctx, f64, *mut c_void, i32) -> i32>,
    times_host: *const c_void,
    frames_per_second: f64,
}
const _: () = assert!(std::mem::size_of::<Ctx>() == 160 && std::mem::size_of::<SoundRequest>() == 56);

unsafe extern "C" fn serial_for(count: i32, job: Option<Job>, user: *mut c_void) {
    if let Some(job) = job {
        if count > 0 {
            job(0, count, user);
        }
    }
}

fn hash(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ceb9fe1a85ec53);
    x ^ (x >> 33)
}
fn unit(x: u64) -> f32 {
    (hash(x) >> 40) as f32 / (1u64 << 24) as f32
}

unsafe extern "C" fn sound(_: *const Ctx, r: *const SoundRequest, out: *mut f32, count: i32) -> i32 {
    let r = &*r;
    for i in 0..count.max(0) {
        // Every field of the request tells, so one built wrongly gives itself away.
        let mut key = (r.kind as u64) << 48 ^ ((r.layer as i64 as u64) & 0xffff) << 32 ^ (i as u64) ^ r.offset.to_bits().rotate_left(7);
        key ^= r.span.to_bits().rotate_left(11) ^ u64::from(r.struct_size).rotate_left(51) ^ u64::from(r.reserved as u32).rotate_left(3);
        for (at, field) in [r.low_hz, r.high_hz, r.range, r.tilt, r.fall].into_iter().enumerate() {
            key ^= u64::from(field.to_bits()).rotate_left(13 + 9 * at as u32);
        }
        let v = unit(key);
        *out.add(i as usize) = if r.kind == 1 { v * 2.0 - 1.0 } else { v };
    }
    count.max(0)
}

/// A picture for `layer` (or the moment `frames` away): the same hash of where it is, whoever asks.
unsafe fn fill(ctx: &Ctx, salt: u64, out: *mut c_void, stride: i32) {
    let (w, h) = (ctx.raster_width.max(0) as usize, ctx.raster_height.max(0) as usize);
    // Some pictures are filmed footage, as a grain measurement needs: whole (alpha 1), a soft ramp of
    // colour with noise laid over it, a little of it clipped to black or white.
    let footage = unit(salt ^ 0x77) < 0.4;
    let deep = 0.01 + 0.15 * unit(salt ^ 0x78);
    for y in 0..h {
        let row = (out as *mut u8).add(y * stride as usize) as *mut f32;
        for x in 0..w {
            let k = salt ^ ((y as u64) << 20) ^ (x as u64);
            if footage {
                let ramp = 0.15 + 0.7 * (x as f32 + y as f32) / (w + h).max(1) as f32;
                for c in 0..3 {
                    let v = ramp + (unit(k ^ (0x91 + c as u64)) - 0.5) * 2.0 * deep;
                    *row.add(x * 4 + c) = if unit(k ^ 0x95) < 0.02 { 0.0 } else { v.max(0.0) };
                }
                *row.add(x * 4 + 3) = 1.0;
                continue;
            }
            let a = if unit(k ^ 0x51) < 0.15 { 0.0 } else if unit(k ^ 0x52) < 0.5 { 1.0 } else { unit(k ^ 0x53) };
            *row.add(x * 4) = unit(k ^ 1) * a;
            *row.add(x * 4 + 1) = unit(k ^ 2) * a;
            *row.add(x * 4 + 2) = unit(k ^ 3) * a;
            *row.add(x * 4 + 3) = a;
        }
    }
}
unsafe extern "C" fn layer_picture(ctx: *const Ctx, layer: i32, placed: i32, out: *mut c_void, stride: i32) -> i32 {
    let ctx = &*ctx;
    if layer < 0 {
        for y in 0..ctx.raster_height.max(0) as usize {
            std::ptr::write_bytes((out as *mut u8).add(y * stride as usize), 0, ctx.raster_width.max(0) as usize * 16);
        }
        return 0;
    }
    fill(ctx, 0x1000_0000 ^ ((layer as u64) << 8) ^ placed as u64, out, stride);
    1
}
/// The picture of the trial under way, so that some moments can be the same
/// scene under another light (what an effect holding frames to each other needs
/// to do anything at all).
static NOW: std::sync::Mutex<Vec<f32>> = std::sync::Mutex::new(Vec::new());

/// While walking a sequence, every moment is a picture of one made-up piece of
/// footage, the same whenever it is asked for (what an effect that keeps what
/// it built from frame to frame needs): its salt, or 0 when not walking.
static WALKING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The footage at `frame`: a textured scene sliding and shaking, cut to another every 13 frames.
fn footage_at(frame: f64, w: usize, h: usize, salt: u64) -> Vec<f32> {
    let shot = (frame / 13.0).floor();
    let kind = hash(salt ^ (shot as i64 as u64).wrapping_mul(0x9e37_79b9));
    let (ox, oy) = ((frame * 0.9).sin() * 3.0 + frame * 0.5, (frame * 0.7).cos() * 2.0);
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x as f64 + ox, y as f64 + oy);
            let (ix, iy) = (sx.floor(), sy.floor());
            let (tx, ty) = ((sx - ix) as f32, (sy - iy) as f32);
            let at = |dx: i64, dy: i64, c: u64| {
                unit(kind ^ ((((ix as i64 + dx) / 3) as u64) << 24) ^ (((iy as i64 + dy) / 3) as u64) << 4 ^ c)
            };
            for c in 0..3u64 {
                let top = at(0, 0, c) * (1.0 - tx) + at(1, 0, c) * tx;
                let low = at(0, 1, c) * (1.0 - tx) + at(1, 1, c) * tx;
                v.push(0.05 + 0.85 * (top * (1.0 - ty) + low * ty));
            }
            v.push(1.0);
        }
    }
    v
}

unsafe extern "C" fn layer_picture_at(ctx: *const Ctx, frames: f64, out: *mut c_void, stride: i32) -> i32 {
    let ctx = &*ctx;
    let (w, h) = (ctx.raster_width.max(0) as usize, ctx.raster_height.max(0) as usize);
    let walking = WALKING.load(std::sync::atomic::Ordering::Relaxed);
    if walking != 0 {
        let picture = footage_at(ctx.frame + frames, w, h, walking);
        for y in 0..h {
            let row = (out as *mut u8).add(y * stride as usize) as *mut f32;
            std::ptr::copy_nonoverlapping(picture[y * w * 4..].as_ptr(), row, w * 4);
        }
        return 1;
    }
    let salt = 0x2000_0000 ^ frames.to_bits();
    let now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    if now.len() == w * h * 4 && w * h > 0 && unit(salt ^ now[0].to_bits() as u64 ^ 0x79) < 0.6 {
        let light = 2f32.powf(unit(salt ^ 0x7a) * 2.0 - 1.0);
        let shift = (unit(salt ^ 0x7b) * 3.0) as usize;
        for y in 0..h {
            let row = (out as *mut u8).add(y * stride as usize) as *mut f32;
            for x in 0..w {
                // Shifted across a little, as if something moved.
                let from = (y * w + (x + shift).min(w - 1)) * 4;
                let a = now[from + 3];
                for c in 0..3 {
                    let grain = 1.0 + (unit(salt ^ ((y * w + x) as u64) << 8 ^ c as u64) - 0.5) * 0.02;
                    *row.add(x * 4 + c) = (now[from + c] * light * grain).min(a.max(0.0));
                }
                *row.add(x * 4 + 3) = a;
            }
        }
        return 1;
    }
    fill(ctx, salt, out, stride);
    1
}

/// The smallest picture a trial may use (--min-size).
static MIN_SIZE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

// ---- Random inputs -----------------------------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        hash(self.0)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.f()
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn clamp_f(v: f32, low: f32, high: f32) -> f32 {
    if v < low {
        low
    } else if v > high {
        high
    } else {
        v
    }
}

fn params(e: &Effect) -> &[Parameter] {
    if e.parameters.is_null() || e.parameter_count <= 0 {
        &[]
    } else {
        // SAFETY: the pack's own table.
        unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) }
    }
}

/// The values as the panel starts them (`initial`), or at random within each control's limits.
fn values_for(e: &Effect, rng: &mut Rng, random: bool) -> Vec<f32> {
    let mut v = Vec::new();
    // Half the time every point stays near where the panel puts it, as a person
    // would set them (a grid of points thrown anywhere folds over itself and
    // never takes the ordinary path).
    let near = random && rng.below(2) == 0;
    for p in params(e) {
        match p.kind {
            WFX_FLOAT => v.push(if !random {
                p.initial
            } else {
                match rng.below(10) {
                    0 => p.minimum,
                    1 => p.maximum,
                    2 => p.initial,
                    // Near where the panel starts it: what a person would set, so the effect does something to a small picture.
                    3..=6 => {
                        let spread = (p.maximum - p.minimum) * 0.08;
                        clamp_f(p.initial + rng.range(-spread, spread), p.minimum, p.maximum)
                    }
                    _ => rng.range(p.minimum, p.maximum),
                }
            }),
            WFX_BOOL => v.push(if random { rng.below(2) as f32 } else { p.initial }),
            WFX_CHOICE => v.push(if random { rng.below(p.maximum as usize + 1) as f32 } else { p.initial }),
            WFX_COLOR => {
                if random {
                    for _ in 0..3 {
                        v.push(rng.f());
                    }
                    v.push(if rng.below(3) == 0 { rng.f() } else { 1.0 });
                } else {
                    v.extend_from_slice(&p.initial_color);
                }
            }
            WFX_CURVE => {
                for i in 0..5 {
                    let line = i as f32 / 4.0;
                    v.push(if random && rng.below(2) == 0 { rng.range(0.0, 1.0) } else { line });
                }
            }
            WFX_POINT => {
                for i in 0..2 {
                    let home = p.initial_color[i];
                    v.push(if !random {
                        home
                    } else if near {
                        if rng.below(3) == 0 { home } else { home + rng.range(-8.0, 8.0) }
                    } else {
                        rng.range(-10.0, 110.0)
                    });
                }
            }
            WFX_POINT_3D => {
                for i in 0..3 {
                    v.push(if random { rng.range(-10.0, 110.0) } else if i < 2 { 50.0 } else { 0.0 });
                }
            }
            wavy_sdk::WFX_GRADIENT => v.extend_from_slice(&wavy_sdk::gradient_values(&wavy_sdk::PLAIN_GRADIENT)),
            WFX_LAYER => v.push(if random && rng.below(3) != 0 { rng.below(4) as f32 } else { -1.0 }),
            WFX_MASK => v.push(-1.0),
            _ => {}
        }
    }
    v
}

fn make_picture(rng: &mut Rng, w: usize, h: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(w * h * 4);
    let style = rng.below(4);
    for y in 0..h {
        for x in 0..w {
            let a = match style {
                0 => 1.0,
                1 => {
                    if rng.below(6) == 0 {
                        0.0
                    } else {
                        1.0
                    }
                }
                2 => rng.f(),
                _ => {
                    // a soft-edged disc, as a layer's picture often is
                    let (dx, dy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
                    ((w.min(h) as f32 / 2.0 - (dx * dx + dy * dy).sqrt()) / 3.0).clamp(0.0, 1.0)
                }
            };
            for _ in 0..3 {
                v.push(rng.f() * a);
            }
            v.push(a);
        }
    }
    v
}

// ---- Comparing ---------------------------------------------------------------------------------------------------

fn same_bits(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// None when alike, else what first differs and how far apart they are at most.
fn compare_pixels(a: &[f32], b: &[f32], w: usize) -> Option<String> {
    let mut first = None;
    let (mut count, mut worst) = (0usize, 0f32);
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if !same_bits(*x, *y) {
            count += 1;
            if x.is_finite() && y.is_finite() {
                worst = worst.max((x - y).abs());
            }
            first.get_or_insert((i, *x, *y));
        }
    }
    first.map(|(i, x, y)| {
        let p = i / 4;
        format!(
            "{count} of {} floats differ (largest gap {worst}); first at x={} y={} channel {}: C++ {x:?} ({:#010x}), Rust {y:?} ({:#010x})",
            a.len(),
            p % w,
            p / w,
            i % 4,
            x.to_bits(),
            y.to_bits()
        )
    })
}

struct Report {
    problems: Vec<String>,
}
impl Report {
    fn note(&mut self, id: &str, what: String) {
        if self.problems.len() < 200 {
            self.problems.push(format!("  {id}: {what}"));
        }
    }
}

fn same_text(rep: &mut Report, id: &str, what: &str, a: *const c_char, b: *const c_char) {
    let (a, b) = (cs(a), cs(b));
    if a != b {
        let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
        let show = |s: &str| s.chars().skip(at.saturating_sub(20)).take(60).collect::<String>().escape_debug().to_string();
        rep.note(id, format!("{what} differs from byte {at}: C++ ...{}...  Rust ...{}...", show(&a), show(&b)));
    }
}

fn compare_description(rep: &mut Report, id: &str, c: &Effect, r: &Effect) {
    same_text(rep, id, "name", c.name, r.name);
    same_text(rep, id, "category", c.category, r.category);
    if c.supported_depths != r.supported_depths {
        rep.note(id, format!("supported depths {} vs {}", c.supported_depths, r.supported_depths));
    }
    // (That the card may draw it is the Rust program's own.)
    let flags = r.flags & !wavy_sdk::WFX_CARD;
    if c.flags != flags {
        rep.note(id, format!("flags {:#x} vs {flags:#x}", c.flags));
    }
    let has = |n: &str, a: bool, b: bool, rep: &mut Report| {
        if a != b {
            rep.note(id, format!("entry point {n}: C++ {}, Rust {}", if a { "has it" } else { "none" }, if b { "has it" } else { "none" }));
        }
    };
    has("process", c.process.is_some(), r.process.is_some(), rep);
    has("inert", c.inert.is_some(), r.inert.is_some(), rep);
    has("varies", c.varies.is_some(), r.varies.is_some(), rep);
    has("reach", c.reach.is_some(), r.reach.is_some(), rep);
    has("prepare", c.prepare.is_some(), r.prepare.is_some(), rep);
    has("span", c.span.is_some(), r.span.is_some(), rep);
    has("release", c.release.is_some(), r.release.is_some(), rep);
    has("reachWithData", c.reach_with_data.is_some(), r.reach_with_data.is_some(), rep);
    has("pressed", c.pressed.is_some(), r.pressed.is_some(), rep);
    has("describe", c.describe.is_some(), r.describe.is_some(), rep);
    has("controlState", c.control_state.is_some(), r.control_state.is_some(), rep);
    has("shaderPasses", c.shader_passes.is_some(), r.shader_passes.is_some(), rep);
    has("shader", !c.shader.is_null(), !r.shader.is_null(), rep);
    has("help", !c.help.is_null(), !r.help.is_null(), rep);
    if !c.shader.is_null() && !r.shader.is_null() {
        same_text(rep, id, "shader", c.shader, r.shader);
    }
    let (pc, pr) = (params(c), params(r));
    if pc.len() != pr.len() {
        rep.note(id, format!("{} parameters in C++, {} in Rust", pc.len(), pr.len()));
        return;
    }
    for (i, (a, b)) in pc.iter().zip(pr).enumerate() {
        let at = format!("parameter {i} ({})", cs(a.id));
        if a.kind != b.kind {
            rep.note(id, format!("{at}: kind {} vs {}", a.kind, b.kind));
        }
        same_text(rep, id, &format!("{at} id"), a.id, b.id);
        same_text(rep, id, &format!("{at} label"), a.label, b.label);
        same_text(rep, id, &format!("{at} choices"), a.choices, b.choices);
        same_text(rep, id, &format!("{at} unit"), a.unit, b.unit);
        same_text(rep, id, &format!("{at} section"), a.section, b.section);
        for (n, x, y) in [("minimum", a.minimum, b.minimum), ("maximum", a.maximum, b.maximum), ("initial", a.initial, b.initial), ("step", a.step, b.step)] {
            if !same_bits(x, y) {
                rep.note(id, format!("{at}: {n} {x} vs {y}"));
            }
        }
        if a.flags != b.flags {
            rep.note(id, format!("{at}: flags {} vs {}", a.flags, b.flags));
        }
        if a.initial_color.iter().zip(&b.initial_color).any(|(x, y)| !same_bits(*x, *y)) {
            rep.note(id, format!("{at}: initial colour {:?} vs {:?}", a.initial_color, b.initial_color));
        }
        if !c.help.is_null() && !r.help.is_null() {
            // SAFETY: help has one entry for each parameter.
            let (ha, hb) = unsafe { (*c.help.add(i), *r.help.add(i)) };
            same_text(rep, id, &format!("{at} help"), ha, hb);
        }
    }
}

// ---- Buttons and the project's data ---------------------------------------------------------------------------

/// What a host keeps for a pack's buttons: the data `setData` was given, and the lines `message` was told.
#[derive(Default)]
struct Host {
    data: Vec<(String, Vec<u8>)>,
    said: Vec<String>,
}
unsafe extern "C" fn host_set_data(host: *mut c_void, id: *const c_char, bytes: *const u8, size: i32) {
    let host = &mut *(host as *mut Host);
    let id = cs(id);
    host.data.retain(|(kept, _)| *kept != id);
    if !bytes.is_null() && size > 0 {
        host.data.push((id, std::slice::from_raw_parts(bytes, size as usize).to_vec()));
    }
}
unsafe extern "C" fn host_message(host: *mut c_void, text: *const c_char) {
    (*(host as *mut Host)).said.push(cs(text));
}

/// A project's data as a context lists it; `misaligned` puts every one's bytes at an odd address.
struct DataSet {
    _ids: Vec<CString>,
    _owned: Vec<Vec<u8>>,
    entries: Vec<Data>,
}
impl DataSet {
    fn new(store: &[(String, Vec<u8>)], misaligned: bool) -> DataSet {
        let ids: Vec<CString> = store.iter().map(|(id, _)| CString::new(id.as_str()).unwrap_or_default()).collect();
        let owned: Vec<Vec<u8>> = store
            .iter()
            .map(|(_, bytes)| {
                let mut v = Vec::with_capacity(bytes.len() + 16);
                if misaligned {
                    v.push(0);
                }
                v.extend_from_slice(bytes);
                v
            })
            .collect();
        let entries = ids
            .iter()
            .zip(&owned)
            .map(|(id, bytes)| Data {
                id: id.as_ptr(),
                // SAFETY: one byte in, when there is one to skip.
                bytes: unsafe { bytes.as_ptr().add(usize::from(misaligned)) },
                size: (bytes.len() - usize::from(misaligned)) as i32,
            })
            .collect();
        DataSet { _ids: ids, _owned: owned, entries }
    }
    fn lend(&self, ctx: &mut Ctx) {
        ctx.data_count = self.entries.len() as i32;
        ctx.data = if self.entries.is_empty() { std::ptr::null() } else { self.entries.as_ptr().cast() };
    }
}

/// What a project would keep for an effect that no button can make: a warp
/// painted over the largest box a trial uses.
fn seeded_data(id: &str, rng: &mut Rng) -> Vec<(String, Vec<u8>)> {
    if id == "datamosh" {
        // "DMSH", how many, then each marked frame: spread over the trials' frames.
        let frames: Vec<i32> = (0..12).map(|i| i * 8 + rng.below(8) as i32).collect();
        let mut bytes = b"DMSH".to_vec();
        bytes.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        for f in frames {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        return vec![("moshes".to_string(), bytes)];
    }
    if id != "liquify" {
        return Vec::new();
    }
    use wavy_sdk::warp_mesh::{dab, encode, fitted, Tool};
    let mut mesh = fitted(64.0, 64.0);
    const TOOLS: [Tool; 5] = [Tool::Push, Tool::TwirlClockwise, Tool::TwirlCounterclockwise, Tool::Pinch, Tool::Bloat];
    for _ in 0..12 {
        let tool = TOOLS[rng.below(TOOLS.len())];
        let (x, y) = (f64::from(rng.range(0.0, 64.0)), f64::from(rng.range(0.0, 64.0)));
        let moved = (f64::from(rng.range(-12.0, 12.0)), f64::from(rng.range(-12.0, 12.0)));
        dab(&mut mesh, tool, x, y, f64::from(rng.range(4.0, 40.0)), 1.0, moved);
    }
    vec![("mesh".to_string(), encode(&mesh))]
}

/// One button pressed in one pack: its return value (the host's store and messages are changed as the pack asks).
unsafe fn press_one(f: Pressed, name: &CStr, host: &mut Host, ctx: &mut Ctx, values: &[f32]) -> i32 {
    let set = DataSet::new(&host.data, false);
    set.lend(ctx);
    let press = Press {
        struct_size: std::mem::size_of::<Press>() as u32,
        context: (ctx as *const Ctx).cast(),
        values: values.as_ptr(),
        value_count: values.len() as i32,
        picture: std::ptr::null(),
        picture_width: 0,
        picture_height: 0,
        picture_stride: 0,
        picture_note: std::ptr::null(),
        host: (host as *mut Host).cast(),
        set_data: Some(host_set_data),
        message: Some(host_message),
    };
    let ret = f(name.as_ptr(), &press);
    ctx.data = std::ptr::null();
    ctx.data_count = 0;
    ret
}

/// Presses every button of the effect in both packs, holds what came of it to each other, and gives back what the C++ pack kept.
fn press_phase(rep: &mut Report, id: &str, c: &Effect, r: &Effect, rng: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let (Some(pc), Some(pr)) = (c.pressed, r.pressed) else { return Vec::new() };
    let values = values_for(c, rng, false);
    let (mut hc, mut hr) = (Host::default(), Host::default());
    let mut ctx = context(32, 24, 32, rng);
    let mut names: Vec<String> = params(c).iter().filter(|p| p.kind == WFX_BUTTON).map(|p| cs(p.id)).collect();
    // A button neither pack has, and a button pressed twice (a second load over the first, a remove over nothing).
    names.push("nonsense".to_string());
    let again = names.clone();
    names.extend(again);
    let mut last = Vec::new();
    for name in names {
        let cname = CString::new(name.as_str()).unwrap_or_default();
        // SAFETY: a press that is valid for the whole call, with callbacks that answer for the host.
        let (a, b) = unsafe { (press_one(pc, &cname, &mut hc, &mut ctx, &values), press_one(pr, &cname, &mut hr, &mut ctx, &values)) };
        if a != b {
            rep.note(id, format!("press {name}: returned {a} in C++, {b} in Rust"));
        }
        if hc.said != hr.said {
            rep.note(id, format!("press {name}: said {:?} in C++, {:?} in Rust", hc.said, hr.said));
        }
        if hc.data != hr.data {
            let lens = |h: &Host| h.data.iter().map(|(i, b)| format!("{i}:{}", b.len())).collect::<Vec<_>>().join(",");
            let first = hc.data.iter().zip(&hr.data).find(|(x, y)| x != y).map(|(x, y)| x.1.iter().zip(&y.1).position(|(p, q)| p != q).unwrap_or(x.1.len().min(y.1.len())));
            rep.note(id, format!("press {name}: kept data differs (C++ [{}], Rust [{}], first byte {first:?})", lens(&hc), lens(&hr)));
        }
        println!("  {id}: press {name}: returned {a}; said {:?}; keeps {} bytes", hc.said.last().map(String::as_str).unwrap_or(""), hc.data.iter().map(|(_, b)| b.len()).sum::<usize>());
        hc.said.clear();
        hr.said.clear();
        if !hc.data.is_empty() {
            last = hc.data.clone();
        }
    }
    // The cube file's bytes, or whatever else the buttons left: what the C++ pack last kept.
    last
}

/// What `describe` writes into a buffer of the given room, and what it returns.
unsafe fn describe_into(f: wavy_sdk::Describe, ctx: *const wavy_sdk::Context, capacity: i32) -> (i32, Vec<u8>) {
    let mut buffer = vec![0x7fu8; capacity.max(1) as usize + 4];
    let ret = f(ctx, buffer.as_mut_ptr().cast(), capacity);
    (ret, buffer)
}

fn context(w: i32, h: i32, depth: i32, rng: &mut Rng) -> Ctx {
    let box_whole = rng.below(3) != 0;
    let (bx, by, bw, bh) = if box_whole {
        (0.0, 0.0, w as f64, h as f64)
    } else {
        let (x, y) = (rng.below((w as usize / 3).max(1)) as f64, rng.below((h as usize / 3).max(1)) as f64);
        (x, y, (w as f64 - 2.0 * x).max(1.0), (h as f64 - 2.0 * y).max(1.0))
    };
    let frame = (rng.below(400) as f64) / 4.0;
    Ctx {
        struct_size: std::mem::size_of::<Ctx>() as u32,
        depth,
        seconds: frame / 30.0,
        frame,
        scale: if rng.below(4) == 0 { 0.5 } else { 1.0 },
        box_x: bx,
        box_y: by,
        box_width: bw,
        box_height: bh,
        parallel_for: Some(serial_for),
        data_count: 0,
        data: std::ptr::null(),
        origin_x: 0,
        origin_y: 0,
        raster_width: w,
        raster_height: h,
        sound: Some(sound),
        sound_host: std::ptr::null(),
        layer_picture: Some(layer_picture),
        layer_host: std::ptr::null(),
        layer_picture_at: Some(layer_picture_at),
        times_host: std::ptr::null(),
        frames_per_second: 30.0,
    }
}

/// An effect that reads other moments, walked through its footage: frame after
/// frame, then back, again on the same frame, ahead and between two -- what it
/// keeps from one call to the next must be kept the same way. How many calls
/// changed the picture, and how many were made.
fn walk(rep: &mut Report, id: &str, c: &Effect, r: &Effect, rng: &mut Rng, runs: usize, data: &DataSet) -> (usize, usize) {
    let (mut active, mut calls) = (0, 0);
    let (Some(pc), Some(pr)) = (c.process, r.process) else { return (0, 0) };
    for n in 0..runs {
        let (w, h) = ([24, 40, 64, 96][rng.below(4)], [18, 32, 48, 70][rng.below(4)]);
        let values = values_for(c, rng, n > 0);
        let salt = rng.next() | 1;
        WALKING.store(salt, std::sync::atomic::Ordering::Relaxed);
        let mut base = context(w as i32, h as i32, 32, rng);
        data.lend(&mut base);
        let mut frames: Vec<f64> = (0..24).map(f64::from).collect();
        frames.extend([5.0, 5.0, 6.0, 30.0, 31.0, 18.5, 19.5, 19.0, 2.0, 44.0, 45.0, 46.0, 45.0]);
        for frame in frames {
            let mut ctx = Ctx { frame, seconds: frame / 30.0, ..base };
            data.lend(&mut ctx);
            let pic = footage_at(frame, w, h, salt);
            let (mut a, mut b) = (pic.clone(), pic.clone());
            let cp = &ctx as *const Ctx as *const wavy_sdk::Context;
            // SAFETY: both packs are handed buffers and a context valid for the call.
            let (ra, rb) = unsafe {
                (
                    pc(a.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, values.as_ptr(), values.len() as i32, cp),
                    pr(b.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, values.as_ptr(), values.len() as i32, cp),
                )
            };
            calls += 1;
            active += usize::from(a.iter().zip(&pic).any(|(x, y)| !same_bits(*x, *y)));
            let at = |what: &str| format!("walk {n} frame {frame} ({w}x{h}, values {values:?}): {what}");
            if ra != rb {
                rep.note(id, at(&format!("process returned {ra} in C++, {rb} in Rust")));
            } else if let Some(d) = compare_pixels(&a, &b, w) {
                rep.note(id, at(&d));
            }
        }
        if rep.problems.len() >= 12 {
            break;
        }
    }
    WALKING.store(0, std::sync::atomic::Ordering::Relaxed);
    (active, calls)
}

/// Runs one trial; true when the C++ pack changed the picture (a trial where
/// nothing is drawn proves little, so how many did is told).
fn trial(rep: &mut Report, id: &str, c: &Effect, r: &Effect, rng: &mut Rng, random: bool, number: usize, data: &DataSet) -> bool {
    let mut active = false;
    const SIZES: [usize; 9] = [1, 2, 3, 5, 8, 17, 32, 41, 64];
    // --min-size N: no picture smaller than N across (a grain measurement, say, needs blocks of 16).
    let least = MIN_SIZE.load(std::sync::atomic::Ordering::Relaxed);
    let sizes: Vec<usize> = SIZES.iter().copied().filter(|&s| s >= least).collect();
    let sizes = if sizes.is_empty() { vec![least] } else { sizes };
    let (w, h) = if random { (sizes[rng.below(sizes.len())], sizes[rng.below(sizes.len())]) } else { (32.max(least), 24.max(least)) };
    let values = values_for(c, rng, random);
    let mut ctx = context(w as i32, h as i32, 32, rng);
    data.lend(&mut ctx);
    let pic = make_picture(rng, w, h);
    let at = |what: &str| format!("trial {number} ({w}x{h}, values {values:?}): {what}");

    // SAFETY: both packs are handed buffers and a context that are valid for the whole call.
    unsafe {
        let cp = &ctx as *const Ctx as *const wavy_sdk::Context;
        let (n, vp) = (values.len() as i32, values.as_ptr());

        if let (Some(pc), Some(pr)) = (c.process, r.process) {
            NOW.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&pic);
            let (mut a, mut b) = (pic.clone(), pic.clone());
            let ra = pc(a.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, vp, n, cp);
            let rb = pr(b.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, vp, n, cp);
            active = a.iter().zip(&pic).any(|(x, y)| !same_bits(*x, *y));
            if ra != rb {
                rep.note(id, at(&format!("process returned {ra} in C++, {rb} in Rust")));
            } else if let Some(d) = compare_pixels(&a, &b, w) {
                rep.note(id, at(&d));
            }
            // The other depths: what each answers (the 8-bit buffer is left as it was handed in by both).
            for depth in [8, 16] {
                let mut ctx = Ctx { depth, ..context(w as i32, h as i32, depth, rng) };
                data.lend(&mut ctx);
                let cp = &ctx as *const Ctx as *const wavy_sdk::Context;
                // Room for a whole float picture whatever the depth says: an effect that
                // does not look at the depth (the host never hands one a depth it did not
                // list) reads its rows by the stride it is given, and a short buffer would
                // only make the C++ pack read past the end of it.
                let mut bytes_a = vec![0x5au8; w * h * 16];
                let mut bytes_b = bytes_a.clone();
                let stride = (w * if depth == 8 { 4 } else { 8 }) as i32;
                let ra = pc(bytes_a.as_mut_ptr().cast(), w as i32, h as i32, stride, vp, n, cp);
                let rb = pr(bytes_b.as_mut_ptr().cast(), w as i32, h as i32, stride, vp, n, cp);
                if ra != rb || bytes_a != bytes_b {
                    rep.note(id, at(&format!("at depth {depth}: process returned {ra} / {rb}, buffers {}", if bytes_a == bytes_b { "alike" } else { "differ" })));
                }
            }
        }
        if let (Some(f), Some(g)) = (c.inert, r.inert) {
            let (a, b) = (f(vp, n), g(vp, n));
            if (a != 0) != (b != 0) {
                rep.note(id, at(&format!("inert {a} vs {b}")));
            }
        }
        if let (Some(f), Some(g)) = (c.varies, r.varies) {
            let (a, b) = (f(vp, n), g(vp, n));
            if (a != 0) != (b != 0) {
                rep.note(id, at(&format!("varies {a} vs {b}")));
            }
        }
        if let (Some(f), Some(g)) = (c.reach, r.reach) {
            for scale in [0.25, 1.0, 2.0] {
                let (a, b) = (f(vp, n, scale), g(vp, n, scale));
                if a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()) {
                    rep.note(id, at(&format!("reach at scale {scale}: {a} vs {b}")));
                }
            }
        }
        if let (Some(f), Some(g)) = (c.reach_with_data, r.reach_with_data) {
            let (a, b) = (f(vp, n, 1.0, cp), g(vp, n, 1.0, cp));
            if a.to_bits() != b.to_bits() {
                rep.note(id, at(&format!("reachWithData {a} vs {b}")));
            }
        }
        if let (Some(f), Some(g)) = (c.describe, r.describe) {
            for capacity in [200, 8, 1] {
                let ((ra, a), (rb, b)) = (describe_into(f, cp, capacity), describe_into(g, cp, capacity));
                if ra != rb || a != b {
                    rep.note(id, at(&format!("describe({capacity}): returned {ra} / {rb}, wrote {:?} / {:?}", String::from_utf8_lossy(&a), String::from_utf8_lossy(&b))));
                }
            }
        }
        if let (Some(f), Some(g)) = (c.control_state, r.control_state) {
            for i in 0..params(c).len() as i32 {
                let (a, b) = (f(vp, n, i), g(vp, n, i));
                if a != b {
                    rep.note(id, at(&format!("controlState({i}) {a} vs {b}")));
                }
            }
        }
        if let (Some(f), Some(g)) = (c.shader_passes, r.shader_passes) {
            let (a, b) = (f(vp, n, cp), g(vp, n, cp));
            if a != b {
                rep.note(id, at(&format!("shaderPasses {a} vs {b}")));
            }
        }
        if let (Some(pa), Some(pb), Some(sa), Some(sb)) = (c.prepare, r.prepare, c.span, r.span) {
            let (ha, hb) = (pa(vp, n, cp), pb(vp, n, cp));
            if ha.is_null() != hb.is_null() {
                rep.note(id, at("prepare gave a state in one pack and none in the other"));
            } else if !ha.is_null() {
                let (mut a, mut b) = (pic.clone(), pic.clone());
                sa(a.as_mut_ptr(), (w * h) as i32, ha);
                sb(b.as_mut_ptr(), (w * h) as i32, hb);
                if let Some(d) = compare_pixels(&a, &b, w) {
                    rep.note(id, at(&format!("span: {d}")));
                }
            }
            if let (Some(ra), Some(rb)) = (c.release, r.release) {
                if !ha.is_null() {
                    ra(ha);
                }
                if !hb.is_null() {
                    rb(hb);
                }
            }
        }
    }
    let _ = (HEARS_SOUND, SEES_LAYERS, SEES_TIMES);
    active
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (mut cpp, mut rust, mut only, mut runs, mut seed, mut list) = (None, None, None, 40usize, 1u64, false);
    let mut file: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cpp" => cpp = args.next(),
            "--rust" => rust = args.next(),
            "--effect" => only = args.next(),
            "--min-size" => MIN_SIZE.store(args.next().and_then(|v| v.parse().ok()).unwrap_or(1), std::sync::atomic::Ordering::Relaxed),
            "--runs" => runs = args.next().and_then(|v| v.parse().ok()).unwrap_or(runs),
            "--seed" => seed = args.next().and_then(|v| v.parse().ok()).unwrap_or(seed),
            "--list" => list = true,
            "--file" => file = args.next(),
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(cpp_path), rust_path) = (cpp, rust) else {
        eprintln!("usage: wavy_parity --cpp <pack.wfx> [--rust <pack.wfx>] [--effect <id>] [--runs N] [--seed S] [--list]");
        return ExitCode::from(2);
    };
    let cpp = match load(&cpp_path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if list || rust_path.is_none() {
        println!("{}: {} effects", cpp.path, cpp.effects.len());
        for &e in &cpp.effects {
            // SAFETY: loaded and kept.
            let e = unsafe { &*e };
            println!("  {:<24} flags {:#04x}  {} parameters  process:{} shader:{}", effect_id(e), e.flags, e.parameter_count, e.process.is_some(), !e.shader.is_null());
        }
        return ExitCode::SUCCESS;
    }
    let rust = match load(&rust_path.unwrap()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    if let Some(path) = &file {
        // SAFETY: nothing else is running yet to read the environment.
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var("WAVY_LUT_FILE", path);
        }
    }
    let mut failed = 0usize;
    let (mut checked, mut only_cpp, mut only_rust) = (0usize, Vec::new(), Vec::new());
    for &c in &cpp.effects {
        // SAFETY: loaded and kept.
        let c = unsafe { &*c };
        let id = effect_id(c);
        if only.as_deref().is_some_and(|o| o != id) {
            continue;
        }
        let Some(&r) = rust.effects.iter().find(|&&r| effect_id(unsafe { &*r }) == id) else {
            only_cpp.push(id);
            continue;
        };
        let r = unsafe { &*r };
        checked += 1;
        let mut rep = Report { problems: Vec::new() };
        compare_description(&mut rep, &id, c, r);
        let mut rng = Rng(seed ^ hash(id.bytes().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64))));
        let (mut active, mut tried) = (0usize, 0usize);
        let mut store = if file.is_some() { press_phase(&mut rep, &id, c, r, &mut rng) } else { Vec::new() };
        let seeded = seeded_data(&id, &mut rng);
        if !seeded.is_empty() {
            store = seeded;
        }
        let (nothing, kept, kept_odd) = (DataSet::new(&[], false), DataSet::new(&store, false), DataSet::new(&store, true));
        for n in 0..=runs {
            // Now without the project's data, now with it, now with it at an address that is not a float's.
            let data = if store.is_empty() || n % 4 == 0 { &nothing } else if n % 4 == 3 { &kept_odd } else { &kept };
            active += usize::from(trial(&mut rep, &id, c, r, &mut rng, n > 0, n, data));
            tried += 1;
            if rep.problems.len() >= 12 {
                break;
            }
        }
        // WFX_SEES_TIMES
        if c.flags & 64 != 0 && rep.problems.is_empty() {
            let (changed, calls) = walk(&mut rep, &id, c, r, &mut rng, 4 + runs / 50, &kept);
            println!("  {id}: walked {calls} frames, {changed} changed");
        }
        if rep.problems.is_empty() {
            // An effect that never changed a picture was held to nothing: say so.
            let note = if c.process.is_some() && active * 10 < tried { "   <-- changed the picture in few trials: weak evidence" } else { "" };
            println!("ok       {id}  (picture changed in {active} of {tried} trials){note}");
        } else {
            failed += 1;
            println!("DIFFERS  {id}");
            for p in rep.problems.iter().take(8) {
                println!("{p}");
            }
            if rep.problems.len() > 8 {
                println!("  ... and {} more", rep.problems.len() - 8);
            }
        }
    }
    for &r in &rust.effects {
        let id = effect_id(unsafe { &*r });
        if !cpp.effects.iter().any(|&c| effect_id(unsafe { &*c }) == id) {
            only_rust.push(id);
        }
    }
    // The menus list a pack's effects in its table's order, so that matters too.
    if only.is_none() {
        // SAFETY: loaded and kept.
        let names = |list: &[*const Effect], other: &[*const Effect]| -> Vec<String> {
            let there: Vec<String> = other.iter().map(|&e| effect_id(unsafe { &*e })).collect();
            list.iter().map(|&e| effect_id(unsafe { &*e })).filter(|id| there.contains(id)).collect()
        };
        let (ours, theirs) = (names(&rust.effects, &cpp.effects), names(&cpp.effects, &rust.effects));
        if let Some(at) = (0..ours.len().min(theirs.len())).find(|&i| ours[i] != theirs[i]) {
            failed += 1;
            println!("DIFFERS  order: place {at} holds {} in the Rust pack, {} in the C++ pack", ours[at], theirs[at]);
        }
    }
    println!("\n{checked} effects held to each other: {} alike, {failed} differ", checked.saturating_sub(failed));
    if !only_cpp.is_empty() {
        println!("only in the C++ pack ({}): {}", only_cpp.len(), only_cpp.join(", "));
    }
    if !only_rust.is_empty() {
        println!("only in the Rust pack ({}): {}", only_rust.len(), only_rust.join(", "));
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
