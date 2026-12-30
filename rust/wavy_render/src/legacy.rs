//! The older single-effect plugins (sdk/wavy_plugin.h, wavy_graph.h), loaded
//! beside the packs as the Qt program loads them (Editor::loadPlugins) and
//! kept as pack effects, so their controls, keyframes and place in a layer's
//! chain work as a pack's do. Listed under "Plugins". One is run as the Qt
//! program runs it (hostEffects.apply): the graph of host operations it
//! describes (SDK 3), else its function with controls (SDK 4), else 16 or 32
//! bits a channel (SDK 2), else 8 bits (SDK 1), on straight-alpha pixels and
//! cut into bands across the cores when it says that is safe. A shader given
//! beside SDK 4 is not used: the plugin's own function draws the picture.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rayon::prelude::*;
use wavy_core::project::{Color, Json, Layer, Object, Wtf8};
use wavy_sdk::plugin::{
    Describe, Graph, Operation, Parallel, Param, ProcessV1, ProcessV2, ProcessV4, Request, Sink, V1, V2, V4, WAVY_BLUR as BLUR, WAVY_EXPOSURE as EXPOSURE, WAVY_FILL as FILL, WAVY_GRADIENT as GRADIENT,
    WAVY_HALO as HALO, WAVY_INVERT as INVERT, WAVY_RGB_AFFINE as RGB_AFFINE, WAVY_STROKE as STROKE,
};
use wavy_sdk::{Effect, Parameter, WFX_ABI_VERSION, WFX_BUTTON, WFX_CHOICE, WFX_COLOR, WFX_GROUP, WFX_GROUP_END};

use crate::effects::Floats;
use crate::packs::PackEffect;
use crate::pixels::{Format, Image, Store};

/// The heading these are listed under.
pub const CATEGORY: &str = "Plugins";

/// What one plugin offers, its entry points as far as they were sound.
pub struct Legacy {
    v1: Option<ProcessV1>,
    v2: Option<(u32, ProcessV2)>,
    graph: Option<Describe>,
    /// The depths its controls' function takes, how many floats it is
    /// handed, and the function.
    v4: Option<(u32, usize, ProcessV4)>,
    /// Safe on several threads at once, and the rows it reads either side.
    reentrant: bool,
    reach: i32,
    /// What it took a pixel the last time it ran whole, in nanoseconds.
    cost: AtomicU64,
}

/// A plugin that may not run on two threads at once runs one call at a time,
/// whichever one it is (Editor's serialCalls).
static SERIAL: Mutex<()> = Mutex::new(());

fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a C string of the library's, which stays loaded.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The plugin a library holds as a pack effect, or None where it holds none
/// (or one that says it is not available); the library stays loaded.
pub fn load(path: &Path) -> Option<PackEffect> {
    let library = crate::library::Library::open(path)?;
    // pluginEntry: "wavyGet...", else the old name "anjimGet...".
    let entry = |name: &str| -> Option<*mut c_void> {
        ["wavy", "anjim"].into_iter().find_map(|prefix| {
            let full = CString::new(format!("{prefix}{name}")).ok()?;
            let found = library.find(&full);
            (!found.is_null()).then_some(found)
        })
    };
    /// What the entry point `found` hands out, or null.
    ///
    /// # Safety
    /// `found` is one of the SDK's getters.
    unsafe fn ask<T>(found: Option<*mut c_void>) -> *const T {
        found.map_or(std::ptr::null(), |p| {
            let get: unsafe extern "C" fn() -> *const T = std::mem::transmute(p);
            get()
        })
    }
    // SAFETY: each getter by its declared type, each description read only as
    // far as it says it is what was asked for.
    unsafe {
        let v1: *const V1 = ask(entry("GetEffectV1"));
        let graph: *const Graph = ask(entry("GetEffectGraphV3"));
        let graph = graph.as_ref().filter(|g| g.struct_size as usize == std::mem::size_of::<Graph>() && g.abi_version == 3 && g.describe.is_some());
        // A plugin of SDK 3 alone is known by the name its graph gives.
        let (name, v1_process) = match v1.as_ref() {
            Some(v1) => {
                if v1.abi_version != 1 || v1.name.is_null() || v1.process.is_none() || v1.available.is_none_or(|a| a() == 0) {
                    return None;
                }
                (v1.name, v1.process)
            }
            None => {
                let graph = graph.filter(|g| !g.name.is_null() && *g.name != 0)?;
                (graph.name, None)
            }
        };
        let v2: *const V2 = ask(entry("GetEffectV2"));
        let v2 = v2.as_ref().filter(|v| v.abi_version == 2).and_then(|v| v.process.map(|f| (v.supported_depths, f)));
        let v4: *const V4 = ask(entry("GetEffectV4"));
        let v4 = v4.as_ref().filter(|v| sound(v));
        let parallel: *const Parallel = ask(entry("GetParallelV1"));
        let parallel = parallel
            .as_ref()
            .filter(|p| p.struct_size as usize == std::mem::size_of::<Parallel>() && p.abi_version == 1 && p.reentrant != 0 && (0..=4096).contains(&p.row_reach));
        let parameters: Vec<Parameter> = v4.map_or_else(Vec::new, |v4| (0..v4.parameter_count.max(0) as usize).map(|i| parameter(&*v4.parameters.add(i))).collect());
        let legacy = Legacy {
            v1: v1_process,
            v2,
            graph: graph.and_then(|g| g.describe),
            v4: v4.and_then(|v4| v4.process.map(|f| (v4.supported_depths, parameters.iter().map(crate::packs::parameter_floats).sum(), f))),
            reentrant: parallel.is_some(),
            reach: parallel.map_or(0, |p| p.row_reach),
            cost: AtomicU64::new(0),
        };
        Some(keep(CStr::from_ptr(name), parameters, legacy, path))
    }
}

/// Checked rather than trusted: a malformed description would be read as
/// pointers, and refusing it costs only the controls.
///
/// # Safety
/// `v4` is what wavyGetEffectV4 handed out.
unsafe fn sound(v4: &V4) -> bool {
    if v4.struct_size as usize != std::mem::size_of::<V4>() || v4.abi_version != 4 || v4.process.is_none() || !(0..=64).contains(&v4.parameter_count) || (v4.parameter_count > 0 && v4.parameters.is_null()) {
        return false;
    }
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for i in 0..v4.parameter_count as usize {
        let p = &*v4.parameters.add(i);
        let fine = p.struct_size as usize == std::mem::size_of::<Param>()
            && !p.id.is_null()
            && *p.id != 0
            && !p.label.is_null()
            && (1..=4).contains(&p.kind)
            && p.minimum.is_finite()
            && p.maximum.is_finite()
            && p.initial.is_finite()
            && p.minimum <= p.maximum
            && (p.kind != WFX_CHOICE || (!p.choices.is_null() && *p.choices != 0));
        if !fine {
            return false;
        }
        let id = CStr::from_ptr(p.id).to_bytes().to_vec();
        if seen.contains(&id) {
            return false;
        }
        seen.push(id);
    }
    true
}

/// A plugin's control as a pack effect's: the kinds are numbered alike, a
/// colour starts at the grey its `initial` stands for (defaultPluginColour).
fn parameter(p: &Param) -> Parameter {
    let grey = (p.initial.clamp(0.0, 1.0) * 65535.0).round() / 65535.0;
    Parameter {
        struct_size: std::mem::size_of::<Parameter>() as u32,
        kind: p.kind,
        id: p.id,
        label: p.label,
        minimum: p.minimum,
        maximum: p.maximum,
        initial: p.initial,
        step: p.step,
        choices: p.choices,
        unit: std::ptr::null(),
        section: std::ptr::null(),
        flags: 0,
        initial_color: if p.kind == WFX_COLOR { [grey, grey, grey, 1.0] } else { [0.0; 4] },
    }
}

/// The plugin as the program keeps a pack's effect, named by its V1 name.
fn keep(name: &'static CStr, parameters: Vec<Parameter>, legacy: Legacy, path: &Path) -> PackEffect {
    let parameters: &'static [Parameter] = Box::leak(parameters.into_boxed_slice());
    let api = Effect {
        abi_version: WFX_ABI_VERSION,
        ..Effect::new(name, name, c"Plugins", 1 | 2 | 4, 0, parameters)
    };
    let mut offsets = Vec::new();
    let mut value_count = 0;
    for p in parameters {
        offsets.push(value_count);
        value_count += crate::packs::parameter_floats(p);
    }
    let name = name.to_string_lossy().into_owned();
    PackEffect {
        api,
        id: name.clone(),
        name,
        category: CATEGORY.to_string(),
        file: path.to_path_buf(),
        offsets,
        value_count,
        data_ids: Vec::new(),
        shader: "".into(),
        program: None,
        card: None,
        text: None,
        revision: 0,
        legacy: Some(Arc::new(legacy)),
        by_the_picture: false,
        serial: crate::packs::Serial::default(),
        own: None,
        next: Default::default(),
    }
}

fn argb(c: [f32; 4]) -> Json {
    let to16 = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let colour = Color { valid: true, red: to16(c[0]), green: to16(c[1]), blue: to16(c[2]), alpha: to16(c[3]) };
    Json::String(Wtf8::from(colour.name_argb().as_str()))
}

/// A value as a plugin's control starts, as the Qt program writes it: a
/// colour as #aarrggbb, a switch and a list as numbers like the rest.
pub fn initial_value(p: &Parameter) -> Option<Json> {
    if matches!(p.kind, WFX_BUTTON | WFX_GROUP | WFX_GROUP_END) {
        return None;
    }
    Some(if p.kind == WFX_COLOR { argb(p.initial_color) } else { Json::Double(f64::from(p.initial)) })
}

/// Putting one on a layer records what it is run with (applyEffect): every
/// control's starting value that the layer does not hold yet.
pub fn fill_defaults(e: &PackEffect, l: &mut Layer) {
    let mut settings = l.surface_effects.get(&e.id).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    for p in crate::packs::parameters(&e.api) {
        let id = text(p.id);
        if settings.get(&id).is_none() {
            if let Some(value) = initial_value(p) {
                settings.insert(&id, value);
            }
        }
    }
    l.surface_effects.insert(&e.id, Json::Object(settings));
}

/// The plugin run over the raster at these values: on straight pixels at the
/// raster's depth; what it cannot take or fails on leaves them as they were.
pub fn run(image: &mut Image, legacy: &Legacy, values: &[f32]) {
    let wanted = image.format;
    let (depth, straight) = if wanted.is_float() { (32, Format::F32) } else { (8, Format::Straight8) };
    let taken = std::mem::replace(image, Image::new(0, 0, Format::Pm8));
    let mut working = taken.into_format(straight);
    legacy.process(&mut working, depth, values);
    *image = working.into_format(wanted);
}

impl Legacy {
    fn process(&self, image: &mut Image, depth: i32, values: &[f32]) {
        if let Some(describe) = self.graph {
            run_graph(describe, image);
            return;
        }
        let bit = match depth {
            8 => 1,
            16 => 2,
            _ => 4,
        };
        if let Some((depths, floats, f)) = self.v4 {
            if depths & bit != 0 {
                if floats == values.len() {
                    // SAFETY: the plugin's own function, its values counted.
                    self.run_whole_or_banded(image, &|p, w, h, stride| unsafe { f(p, w, h, stride, depth, values.as_ptr(), values.len() as i32) });
                }
                return;
            }
        }
        if let Some((depths, f)) = self.v2 {
            if depth != 8 && depths & bit != 0 {
                // SAFETY: the plugin's own function.
                self.run_whole_or_banded(image, &|p, w, h, stride| unsafe { f(p, w, h, stride, depth, 1.0) });
                return;
            }
        }
        if depth != 8 {
            return;
        }
        if let Some(f) = self.v1 {
            // SAFETY: the plugin's own function.
            self.run_whole_or_banded(image, &|p, w, h, stride| unsafe { f(p.cast(), w, h, stride, 1.0) });
        }
    }

    /// The call on a copy kept only when it succeeds, whole or in bands
    /// (PluginRuntime, runPluginAcrossCores).
    fn run_whole_or_banded(&self, image: &mut Image, call: &(dyn Fn(*mut c_void, i32, i32, i32) -> i32 + Sync)) {
        let mut working = image.clone();
        let done = {
            let _one_at_a_time = (!self.reentrant).then(|| SERIAL.lock().unwrap_or_else(|e| e.into_inner()));
            self.across_cores(&mut working, call)
        };
        if done == 0 {
            *image = working;
        }
    }

    fn across_cores(&self, image: &mut Image, call: &(dyn Fn(*mut c_void, i32, i32, i32) -> i32 + Sync)) -> i32 {
        let (width, height) = (image.width, image.height);
        if width < 1 || height < 1 {
            return 1;
        }
        let (base, stride) = image.raw();
        let pixels = f64::from(width) * f64::from(height);
        let cost = f64::from_bits(self.cost.load(Ordering::Relaxed));
        let bands = (rayon::current_num_threads() as i32).min(height / 64.max(4 * self.reach));
        // The first run is whole and timed; only one that proved dear is
        // spread over the cores after that.
        if !self.reentrant || cost <= 0.0 || cost * pixels < 4e6 || bands <= 1 {
            let started = Instant::now();
            let result = call(base, width, height, stride);
            self.cost.store((started.elapsed().as_nanos() as f64 / pixels).max(f64::MIN_POSITIVE).to_bits(), Ordering::Relaxed);
            return result;
        }
        let stride_bytes = stride as usize;
        let total = stride_bytes * height as usize;
        // SAFETY: the picture's bytes, `stride` a row.
        let all = unsafe { std::slice::from_raw_parts_mut(base.cast::<u8>(), total) };
        let reach = self.reach;
        // A plugin that reads its neighbours reads them as they were.
        let source = (reach > 0).then(|| all.to_vec());
        let bounds: Vec<(i32, i32)> = (0..bands).map(|b| ((i64::from(height) * i64::from(b) / i64::from(bands)) as i32, (i64::from(height) * i64::from(b + 1) / i64::from(bands)) as i32)).filter(|(a, b)| a < b).collect();
        let mut parts: Vec<(i32, i32, &mut [u8])> = Vec::with_capacity(bounds.len());
        let mut rest = all;
        for &(begin, end) in &bounds {
            let (part, after) = rest.split_at_mut((end - begin) as usize * stride_bytes);
            parts.push((begin, end, part));
            rest = after;
        }
        let failed = parts
            .into_par_iter()
            .map(|(begin, end, part)| match &source {
                None => call(part.as_mut_ptr().cast(), width, end - begin, stride),
                Some(source) => {
                    let (top, bottom) = ((begin - reach).max(0), (end + reach).min(height));
                    // Kept aligned as the picture is: floats as floats.
                    let mut window = vec![0u32; (bottom - top) as usize * stride_bytes / 4];
                    // SAFETY: the window is as many bytes as the rows it takes.
                    let window = unsafe { std::slice::from_raw_parts_mut(window.as_mut_ptr().cast::<u8>(), window.len() * 4) };
                    window.copy_from_slice(&source[top as usize * stride_bytes..bottom as usize * stride_bytes]);
                    let result = call(window.as_mut_ptr().cast(), width, bottom - top, stride);
                    if result == 0 {
                        let from = (begin - top) as usize * stride_bytes;
                        part.copy_from_slice(&window[from..from + part.len()]);
                    }
                    result
                }
            })
            .find_any(|&result| result != 0);
        failed.unwrap_or(0)
    }
}

/// What a plugin's graph asked for so far.
struct Plan {
    ops: Vec<Operation>,
    invalid: bool,
}

unsafe extern "C" fn append(context: *mut c_void, op: *const Operation) -> i32 {
    // SAFETY: the Plan run_graph handed the plugin, alive for the call.
    let plan = &mut *context.cast::<Plan>();
    let checked = op.as_ref().filter(|op| op.struct_size as usize == std::mem::size_of::<Operation>() && plan.ops.len() < 256 && valid(op));
    match checked {
        Some(op) => {
            plan.ops.push(*op);
            0
        }
        None => {
            plan.invalid = true;
            1
        }
    }
}

fn valid(op: &Operation) -> bool {
    let v = &op.values;
    let unit = |x: f32| (0.0..=1.0).contains(&x);
    if !(RGB_AFFINE..=GRADIENT).contains(&op.code) || v.iter().any(|x| !x.is_finite()) {
        return false;
    }
    match op.code {
        EXPOSURE => v[0].abs() <= 32.0,
        INVERT => unit(v[0]),
        BLUR => (0.0..=8192.0).contains(&v[0]),
        HALO => (0.0..=8192.0).contains(&v[0]) && (1..5).all(|i| unit(v[i])) && v[5].abs() <= 8192.0 && v[6].abs() <= 8192.0 && v[5].floor() == v[5] && v[6].floor() == v[6],
        STROKE => (0.0..=200.0).contains(&v[0]) && (0.0..=2.0).contains(&v[1]) && v[1].floor() == v[1] && (2..6).all(|i| unit(v[i])),
        FILL => (0..4).all(|i| unit(v[i])),
        GRADIENT => {
            (0..7).all(|i| unit(v[i])) && (v[8] == 0.0 || v[8] == 1.0) && v[11] > 0.0 && v[12] > 0.0 && v[11] <= 1e7 && v[12] <= 1e7 && v[7].abs() <= 360.0 && v[9].abs() <= 1e7 && v[10].abs() <= 1e7
        }
        _ => true,
    }
}

/// A point operation's gain and bias on a colour channel.
fn affine(op: &Operation, c: usize) -> (f32, f32) {
    match op.code {
        RGB_AFFINE => (op.values[c], op.values[c + 3]),
        EXPOSURE => (op.values[0].exp2(), 0.0),
        _ => (1.0 - 2.0 * op.values[0], op.values[0]),
    }
}

/// executeEffectGraph: the operations in order, the point ones fused, on the
/// picture straight at its depth. A graph refused leaves it as it was.
fn run_graph(describe: Describe, image: &mut Image) -> bool {
    let depth = if image.format.is_float() { 32 } else { 8 };
    let mut plan = Plan { ops: Vec::new(), invalid: false };
    let request = Request { struct_size: std::mem::size_of::<Request>() as u32, abi_version: 3, width: image.width, height: image.height, depth, amount: 1.0 };
    let sink = Sink { struct_size: std::mem::size_of::<Sink>() as u32, context: (&mut plan as *mut Plan).cast(), append: Some(append) };
    // SAFETY: the plugin's description function, the request and sink alive.
    if unsafe { describe(&request, &sink) } != 0 || plan.invalid {
        return false;
    }
    let mut ops: Vec<Operation> = Vec::new();
    for op in plan.ops {
        if op.code > INVERT {
            ops.push(op);
            continue;
        }
        let mut next = Operation { struct_size: op.struct_size, code: RGB_AFFINE, values: [0.0; 16] };
        for c in 0..3 {
            (next.values[c], next.values[c + 3]) = affine(&op, c);
        }
        match ops.last_mut().filter(|last| last.code == RGB_AFFINE) {
            Some(last) => {
                for c in 0..3 {
                    last.values[c] *= next.values[c];
                    last.values[c + 3] = last.values[c + 3] * next.values[c] + next.values[c + 3];
                    if !last.values[c].is_finite() || !last.values[c + 3].is_finite() {
                        return false;
                    }
                }
            }
            None => ops.push(next),
        }
    }
    let original = image.format;
    if ops.iter().all(|op| op.code < BLUR) {
        let (mut gain, mut bias) = ([1f32; 3], [0f32; 3]);
        for op in &ops {
            for c in 0..3 {
                let (a, b) = affine(op, c);
                gain[c] *= a;
                bias[c] = bias[c] * a + b;
                if !gain[c].is_finite() || !bias[c].is_finite() {
                    return false;
                }
            }
        }
        if ops.is_empty() || (gain == [1.0; 3] && bias == [0.0; 3]) {
            return true;
        }
        let mut working = std::mem::replace(image, Image::new(0, 0, Format::Pm8)).into_format(Format::F32);
        working.floats_mut().par_chunks_exact_mut(4).with_min_len(4096).for_each(|p| {
            for c in 0..3 {
                p[c] = p[c] * gain[c] + bias[c];
            }
        });
        *image = working.into_format(original);
        return true;
    }
    let mut result = image.clone().into_format(Format::F32);
    for op in &ops {
        let v = op.values;
        match op.code {
            BLUR => result = blurred(result, f64::from(v[0])),
            HALO => result = halo(result, &v),
            STROKE => {
                result = result.into_format(Format::F32);
                crate::surface::stroke_pass(&mut result, &stroke_layer(&v), 1.0);
            }
            _ => {
                result = result.into_format(Format::F32);
                point_pass(&mut result, op);
            }
        }
    }
    *image = result.into_format(original);
    true
}

/// fullResolutionBlur: premultiplied float blurred by the three box passes at
/// its own size; a blur of nothing hands the picture back as it was.
fn blurred(image: Image, radius: f64) -> Image {
    if radius <= 0.0 {
        return image;
    }
    let premultiplied = image.into_format(Format::F32Pm);
    let (width, height) = (premultiplied.width, premultiplied.height);
    let Store::Floats(px) = premultiplied.store else { unreachable!("F32Pm holds floats") };
    let soft = crate::effects::soften_full(Floats { width, height, px }, radius);
    Image { width, height, format: Format::F32Pm, store: Store::Floats(soft.px) }
}

/// The blurred picture, tinted, moved by a whole number of pixels and laid
/// under the picture.
fn halo(image: Image, v: &[f32; 16]) -> Image {
    let mut result = image.into_format(Format::F32Pm);
    let halo = blurred(result.clone(), f64::from(v[0]));
    let (width, height) = (result.width, result.height);
    let (ox, oy) = (v[5] as i32, v[6] as i32);
    let from = halo.floats();
    let row = width.max(0) as usize * 4;
    if row > 0 {
        result.floats_mut().par_chunks_exact_mut(row).enumerate().for_each(|(y, line)| {
            let sy = y as i32 - oy;
            for (x, p) in line.chunks_exact_mut(4).enumerate() {
                let sx = x as i32 - ox;
                let mut a = if sx >= 0 && sy >= 0 && sx < width && sy < height { from[sy as usize * row + sx as usize * 4 + 3] * v[4] } else { 0.0 };
                a *= 1.0 - p[3];
                for c in 0..3 {
                    p[c] += v[c + 1] * a;
                }
                p[3] += a;
            }
        });
    }
    result
}

/// The Stroke the graph asks for, as the built-in effect's settings.
fn stroke_layer(v: &[f32; 16]) -> Layer {
    let mut settings = Object::new();
    settings.insert("width", Json::Double(f64::from(v[0])));
    settings.insert("mode", Json::Integer(v[1] as i64));
    settings.insert("color", argb([v[2], v[3], v[4], v[5]]));
    let mut l = Layer::new();
    l.surface_effects.insert("Stroke", Json::Object(settings));
    l
}

/// Fill, gradient and the fused gain and bias, on straight float.
fn point_pass(image: &mut Image, op: &Operation) {
    let v = op.values;
    let code = op.code;
    let width = image.width.max(0) as usize;
    if width == 0 {
        return;
    }
    let angle = f64::from(v[7]) * 3.141592653589793 / 180.0;
    let (ax, ay) = (angle.cos(), angle.sin());
    let span = 1f64.max(ax.abs() * f64::from(v[11]) + ay.abs() * f64::from(v[12]));
    let extent = 1f64.max(f64::from(v[11].max(v[12])) * 0.5);
    let gains: [(f32, f32); 3] = [affine(op, 0), affine(op, 1), affine(op, 2)];
    image.floats_mut().par_chunks_exact_mut(width * 4).enumerate().for_each(|(y, line)| {
        for (x, p) in line.chunks_exact_mut(4).enumerate() {
            match code {
                FILL => {
                    p[..3].copy_from_slice(&v[..3]);
                    p[3] *= v[3];
                }
                GRADIENT => {
                    let (dx, dy) = (x as f64 + 0.5 - f64::from(v[9]), y as f64 + 0.5 - f64::from(v[10]));
                    let t = if v[8] != 0.0 { dx.hypot(dy) / extent } else { 0.5 + (dx * ax + dy * ay) / span };
                    let t = t.clamp(0.0, 1.0);
                    for c in 0..3 {
                        p[c] = (f64::from(p[c] * (1.0 - v[6])) + (f64::from(v[c]) * (1.0 - t) + f64::from(v[c + 3]) * t) * f64::from(v[6])) as f32;
                    }
                }
                _ => {
                    for c in 0..3 {
                        p[c] = p[c] * gains[c].0 + gains[c].1;
                    }
                }
            }
        }
    });
}
