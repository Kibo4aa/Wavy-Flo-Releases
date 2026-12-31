//! Wavy-Flo's core, moving from C++ to Rust a part at a time (RUST.md).
//!
//! What the C++ program calls is in `ffi`, behind a plain C interface
//! (`src/wavy_core.h` on the C++ side). Each part keeps the C++ it replaces as
//! a reference in the self-tests, and comes out the same bit for bit.

pub mod attacks;
pub mod beats;
pub mod composite;
pub mod edit;
pub mod essential;
pub mod speedramp;
pub mod depth;
pub mod camera;
pub mod camera_follow;
pub mod camera_solve;
pub mod chan;
pub mod cameratool;
pub mod expressionerrors;
pub mod furigana;
pub mod lipsync;
pub mod mmdcamera;
pub mod cuttransition;
pub mod view3d;
pub mod feather;
pub mod fields;
pub mod eval;
pub mod expr;
pub mod flat_psd;
pub mod frame_pack;
pub mod grade;
pub mod grade_rows;
pub mod graph;
pub mod json;
pub mod jsxbin;
pub mod keyframes;
pub mod keys;
pub mod levels;
pub mod lights;
pub mod matte;
pub mod motion_path;
pub mod orientation;
pub mod property_expression;
pub mod text_pose;
pub mod text_stroke;
pub mod line;
pub mod lyrics;
pub mod particles;
pub mod place;
pub(crate) mod pool;
pub mod project;
pub mod psd;
pub mod qchar;
pub mod sha256;
pub mod shader;
pub mod soften;
pub mod surface;
pub mod stroke;
pub mod straight;
pub mod stretches;
pub mod subtitles;
pub mod sung;
pub mod sway;
pub mod tga;
pub mod tracker;

use std::ffi::c_char;

/// The keyframe maths, for C++ (wavy_core.h).
pub mod ffi {
    use super::keyframes::{eased, segment_value, WavyKey};

    /// The share of the way from `key` to the next one at `t` (0..1 of the time
    /// between them). A missing key is a linear one.
    #[no_mangle]
    pub extern "C" fn wavy_eased(t: f64, key: *const WavyKey) -> f64 {
        // SAFETY: C++ passes the address of a WavyKey it owns for the call, or null.
        match unsafe { key.as_ref() } {
            Some(key) => eased(t, key),
            None => eased(t, &WavyKey::default()),
        }
    }

    /// The value at `frame` on the segment from key `a` to key `b`, `frame`
    /// between their frames. 0 when either key is missing.
    #[no_mangle]
    pub extern "C" fn wavy_segment_value(a: *const WavyKey, b: *const WavyKey, frame: f64) -> f64 {
        // SAFETY: as above, two keys C++ owns for the call.
        match unsafe { (a.as_ref(), b.as_ref()) } {
            (Some(a), Some(b)) => segment_value(a, b, frame),
            _ => 0.0,
        }
    }
}

/// "wavy_core 0.1.0": which Rust core the program carries.
#[no_mangle]
pub extern "C" fn wavy_core_version() -> *const c_char {
    concat!("wavy_core ", env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Beat detection, for C++ (wavy_core.h). What `wavy_detect_beats` gives is
/// the Rust core's until `wavy_beats_free` hands it back.
pub struct WavyBeats {
    found: beats::BeatAnalysis,
    // The tempos as pairs laid flat: bpm, fit, bpm, fit ...
    tempos: Vec<f64>,
}

/// A look at what was found, valid until it is freed.
#[repr(C)]
pub struct WavyBeatsView {
    pub bpm: f64,
    pub beats: *const f64,
    pub strengths: *const f64,
    pub beat_count: usize,
    pub tempos: *const f64,
    pub tempo_count: usize,
}

/// The beat of `count` levels of whole-band and bass loudness (200 a second).
#[no_mangle]
pub extern "C" fn wavy_detect_beats(energy: *const f32, bass: *const f32, count: usize, tempo_hint: f64) -> *mut WavyBeats {
    let (energy, bass): (&[f32], &[f32]) = if energy.is_null() || bass.is_null() || count == 0 {
        (&[], &[])
    } else {
        // SAFETY: C++ hands over two arrays of at least `count` levels it keeps for the call.
        unsafe { (std::slice::from_raw_parts(energy, count), std::slice::from_raw_parts(bass, count)) }
    };
    let found = beats::detect_beats(energy, bass, tempo_hint);
    let tempos = found.tempos.iter().flat_map(|&(bpm, fit)| [bpm, fit]).collect();
    Box::into_raw(Box::new(WavyBeats { found, tempos }))
}

#[no_mangle]
pub extern "C" fn wavy_beats_view(found: *const WavyBeats) -> WavyBeatsView {
    // SAFETY: a pointer wavy_detect_beats gave and wavy_beats_free has not taken back, or null.
    match unsafe { found.as_ref() } {
        Some(f) => WavyBeatsView {
            bpm: f.found.bpm,
            beats: f.found.beats.as_ptr(),
            strengths: f.found.strengths.as_ptr(),
            beat_count: f.found.beats.len(),
            tempos: f.tempos.as_ptr(),
            tempo_count: f.found.tempos.len(),
        },
        None => WavyBeatsView {
            bpm: 0.0,
            beats: std::ptr::null(),
            strengths: std::ptr::null(),
            beat_count: 0,
            tempos: std::ptr::null(),
            tempo_count: 0,
        },
    }
}

#[no_mangle]
pub extern "C" fn wavy_beats_free(found: *mut WavyBeats) {
    if !found.is_null() {
        // SAFETY: given by wavy_detect_beats, freed once.
        drop(unsafe { Box::from_raw(found) });
    }
}

/// A grey frame C++ hands over for the call: empty when it is not there.
///
/// # Safety
/// `pixels` is null or points at `width * height` bytes that outlive the call.
unsafe fn luma<'a>(pixels: *const u8, width: i32, height: i32) -> tracker::Luma<'a> {
    if pixels.is_null() || width <= 0 || height <= 0 {
        return tracker::Luma { width: 0, height: 0, pixels: &[] };
    }
    tracker::Luma { width, height, pixels: std::slice::from_raw_parts(pixels, width as usize * height as usize) }
}

/// The motion tracker's matcher, for C++ (wavy_core.h): where the patch of
/// `reference` centred on (from_x, from_y) is found in `next`, looked for
/// within `search` around (guess_x, guess_y).
#[no_mangle]
pub extern "C" fn wavy_match_patch(
    reference: *const u8, reference_width: i32, reference_height: i32, from_x: f64, from_y: f64, feature: i32,
    next: *const u8, next_width: i32, next_height: i32, guess_x: f64, guess_y: f64, search: i32,
    parallel: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) -> tracker::PatchMatch {
    // SAFETY: two frames C++ owns for the call, each width * height bytes.
    let (a, b) = unsafe { (luma(reference, reference_width, reference_height), luma(next, next_width, next_height)) };
    let parallel = parallel.map(|run| tracker::Parallel { run, host });
    tracker::match_patch(&a, (from_x, from_y), feature, &b, (guess_x, guess_y), search, parallel)
}

/// Levels from decoded sound, for C++ (wavy_core.h): made, written to as the
/// sound is decoded, finished, looked at, freed.
#[no_mangle]
pub extern "C" fn wavy_levels_new() -> *mut levels::LevelSink {
    Box::into_raw(Box::new(levels::LevelSink::new()))
}

#[no_mangle]
pub extern "C" fn wavy_levels_write(sink: *mut levels::LevelSink, data: *const u8, size: usize) {
    // SAFETY: a sink wavy_levels_new made and C++ has not freed; `size` bytes at `data`.
    if let Some(sink) = unsafe { sink.as_mut() } {
        if !data.is_null() && size > 0 {
            sink.write(unsafe { std::slice::from_raw_parts(data, size) });
        }
    }
}

/// The levels, valid until the sink is written to or freed.
#[repr(C)]
pub struct WavyLevelsView {
    pub peak: *const u8,
    pub rms: *const u8,
    pub energy: *const f32,
    pub bass: *const f32,
    pub count: usize,
}

#[no_mangle]
pub extern "C" fn wavy_levels_finish(sink: *mut levels::LevelSink) -> WavyLevelsView {
    // SAFETY: as above.
    match unsafe { sink.as_mut() } {
        Some(sink) => {
            sink.finish();
            WavyLevelsView {
                peak: sink.peak.as_ptr(),
                rms: sink.rms.as_ptr(),
                energy: sink.energy.as_ptr(),
                bass: sink.bass.as_ptr(),
                count: sink.peak.len(),
            }
        }
        None => WavyLevelsView {
            peak: std::ptr::null(),
            rms: std::ptr::null(),
            energy: std::ptr::null(),
            bass: std::ptr::null(),
            count: 0,
        },
    }
}

#[no_mangle]
pub extern "C" fn wavy_levels_free(sink: *mut levels::LevelSink) {
    if !sink.is_null() {
        // SAFETY: made by wavy_levels_new, freed once.
        drop(unsafe { Box::from_raw(sink) });
    }
}

/// An expression read from text, for C++ (wavy_core.h): the tree, or why there
/// is none, the Rust core's until `wavy_expression_free` hands it back.
pub struct WavyExpression {
    program: expr::Program,
    error: Vec<u16>,
}

impl WavyExpression {
    /// The tree read, for the project's own runs (project/frame.rs).
    pub(crate) fn program(&self) -> &expr::Program {
        &self.program
    }

    /// Why it did not read; empty when it did.
    pub(crate) fn error(&self) -> &[u16] {
        &self.error
    }
}

/// `source` read as an expression: its tree, or why there is none.
pub(crate) fn read_expression(source: &[u16]) -> WavyExpression {
    match expr::compile(source) {
        Ok(program) => WavyExpression { program, error: Vec::new() },
        Err(error) => WavyExpression { program: expr::Program::default(), error },
    }
}

/// A look at what was read, valid until it is freed.
#[repr(C)]
pub struct WavyExpressionView {
    pub nodes: *const expr::Node,
    pub node_count: usize,
    pub text: *const u16,
    pub text_length: usize,
    pub kids: *const i32,
    pub kid_count: usize,
    pub statements: *const i32,
    pub statement_count: usize,
    pub error: *const u16,
    pub error_length: usize,
    pub locals: i32,
    pub uses_random: u32,
}

/// Reads `length` UTF-16 units at `text` (expr.rs).
#[no_mangle]
pub extern "C" fn wavy_expression_compile(text: *const u16, length: usize) -> *mut WavyExpression {
    let source: &[u16] = if text.is_null() || length == 0 {
        &[]
    } else {
        // SAFETY: C++ hands over a string of `length` units it keeps for the call.
        unsafe { std::slice::from_raw_parts(text, length) }
    };
    Box::into_raw(Box::new(read_expression(source)))
}

#[no_mangle]
pub extern "C" fn wavy_expression_view(read: *const WavyExpression) -> WavyExpressionView {
    // SAFETY: a pointer wavy_expression_compile gave and wavy_expression_free has not taken back, or null.
    let empty = expr::Program::default();
    let (p, error): (&expr::Program, &[u16]) = match unsafe { read.as_ref() } {
        Some(r) => (&r.program, &r.error),
        None => (&empty, &[]),
    };
    WavyExpressionView {
        nodes: p.nodes.as_ptr(),
        node_count: p.nodes.len(),
        text: p.text.as_ptr(),
        text_length: p.text.len(),
        kids: p.kids.as_ptr(),
        kid_count: p.kids.len(),
        statements: p.statements.as_ptr(),
        statement_count: p.statements.len(),
        error: error.as_ptr(),
        error_length: error.len(),
        locals: p.locals,
        uses_random: u32::from(p.uses_random),
    }
}

#[no_mangle]
pub extern "C" fn wavy_expression_free(read: *mut WavyExpression) {
    if !read.is_null() {
        // SAFETY: given by wavy_expression_compile, freed once.
        drop(unsafe { Box::from_raw(read) });
    }
}

/// The word at `index` a node's text may be (expr.rs `word`): Latin-1, not
/// terminated, its length in `length`; null past the last.
#[no_mangle]
pub extern "C" fn wavy_expression_word(index: usize, length: *mut usize) -> *const c_char {
    let word = expr::word(index);
    // SAFETY: C++ passes the address of a size_t of its own, or null.
    if let Some(length) = unsafe { length.as_mut() } {
        *length = word.map_or(0, str::len);
    }
    word.map_or(std::ptr::null(), |w| w.as_ptr().cast())
}

/// How Qt sorts a UTF-16 unit, as the core has it (qchar.rs): 1 space, 2
/// digit, 4 letter, 8 letter or number. For the self-test, which asks Qt.
#[no_mangle]
pub extern "C" fn wavy_qchar_class(unit: u16) -> u32 {
    u32::from(qchar::is_space(unit))
        | u32::from(qchar::is_digit(unit)) << 1
        | u32::from(qchar::is_letter(unit)) << 2
        | u32::from(qchar::is_letter_or_number(unit)) << 3
}

/// A Photoshop file read as its layers, for C++ (wavy_core.h): the Rust core's
/// until `wavy_psd_free` hands it back.
pub struct WavyPsd {
    read: psd::Read,
    layers: Vec<WavyPsdLayer>,
}

/// One layer: its pixels straight RGBA, width x height x 4 bytes.
#[repr(C)]
pub struct WavyPsdLayer {
    pub name: *const u8,
    pub name_length: usize,
    pub pixels: *const u8,
    pub blend: *const u8,
    pub blend_length: usize,
    pub opacity: f64,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub visible: u32,
    pub reserved: u32,
}

/// A look at what was read, valid until it is freed.
#[repr(C)]
pub struct WavyPsdView {
    pub width: i32,
    pub height: i32,
    pub layers: *const WavyPsdLayer,
    pub layer_count: usize,
    pub warning_count: usize,
    pub error: *const u8,
    pub error_length: usize,
}

/// Reads `size` bytes of a .psd (psd.rs); `pixel_budget` 0 reads anything.
#[no_mangle]
pub extern "C" fn wavy_psd_read(data: *const u8, size: usize, pixel_budget: usize) -> *mut WavyPsd {
    let bytes: &[u8] = if data.is_null() || size == 0 {
        &[]
    } else {
        // SAFETY: C++ hands over `size` bytes it keeps for the call.
        unsafe { std::slice::from_raw_parts(data, size) }
    };
    let read = psd::read(bytes, pixel_budget);
    let layers = read
        .file
        .layers
        .iter()
        .map(|l| WavyPsdLayer {
            name: l.name.as_ptr(),
            name_length: l.name.len(),
            pixels: l.pixels.as_ptr(),
            blend: l.blend.as_ptr(),
            blend_length: l.blend.len(),
            opacity: l.opacity,
            left: l.left,
            top: l.top,
            width: l.width,
            height: l.height,
            visible: u32::from(l.visible),
            reserved: 0,
        })
        .collect();
    // The layers' buffers stay where they are as `read` moves into the box.
    Box::into_raw(Box::new(WavyPsd { read, layers }))
}

#[no_mangle]
pub extern "C" fn wavy_psd_view(psd: *const WavyPsd) -> WavyPsdView {
    // SAFETY: a pointer wavy_psd_read gave and wavy_psd_free has not taken back, or null.
    match unsafe { psd.as_ref() } {
        Some(p) => {
            let error = p.read.error.as_deref().unwrap_or(&[]);
            WavyPsdView {
                width: p.read.file.width,
                height: p.read.file.height,
                layers: p.layers.as_ptr(),
                layer_count: p.layers.len(),
                warning_count: p.read.file.warnings.len(),
                error: error.as_ptr(),
                error_length: error.len(),
            }
        }
        None => WavyPsdView {
            width: 0,
            height: 0,
            layers: std::ptr::null(),
            layer_count: 0,
            warning_count: 0,
            error: std::ptr::null(),
            error_length: 0,
        },
    }
}

/// Warning `index` (UTF-8, not terminated, its length in `length`); null past the last.
#[no_mangle]
pub extern "C" fn wavy_psd_warning(psd: *const WavyPsd, index: usize, length: *mut usize) -> *const u8 {
    // SAFETY: as above; `length` is C++'s own size_t, or null.
    let warning = unsafe { psd.as_ref() }.and_then(|p| p.read.file.warnings.get(index));
    if let Some(length) = unsafe { length.as_mut() } {
        *length = warning.map_or(0, Vec::len);
    }
    warning.map_or(std::ptr::null(), |w| w.as_ptr())
}

/// Lets go of layer `index`'s pixels once C++ has its own picture of them, so
/// a big file is not held twice; its view's pixels are null from then on.
#[no_mangle]
pub extern "C" fn wavy_psd_release_pixels(psd: *mut WavyPsd, index: usize) {
    // SAFETY: as above, and C++ reads nothing of this layer's pixels again.
    if let Some(p) = unsafe { psd.as_mut() } {
        if let (Some(layer), Some(view)) = (p.read.file.layers.get_mut(index), p.layers.get_mut(index)) {
            layer.pixels = Vec::new();
            view.pixels = std::ptr::null();
        }
    }
}

#[no_mangle]
pub extern "C" fn wavy_psd_free(psd: *mut WavyPsd) {
    if !psd.is_null() {
        // SAFETY: given by wavy_psd_read, freed once.
        drop(unsafe { Box::from_raw(psd) });
    }
}

// ---- Sway (sway/), for C++ (wavy_core.h) ---------------------------------------

use sway::strands::{Motion as SwayMotion, Pin as SwayPin};
use sway::vec::Vec2 as SwayPoint;

/// The most pixels a picture handed to Sway may have: more is refused (no mesh,
/// no pins), never read past.
const SWAY_MOST_PIXELS: usize = 1 << 28;

/// A picture C++ hands over for the call: empty when it is not all there.
///
/// # Safety
/// `rgba` is null or points at `width * height * 4` bytes that outlive the call.
unsafe fn sway_image<'a>(rgba: *const u8, width: i32, height: i32) -> sway::mesh::Image<'a> {
    let empty = sway::mesh::Image { width: 0, height: 0, rgba: &[] };
    if rgba.is_null() || width <= 0 || height <= 0 || width > 1 << 16 || height > 1 << 16 {
        return empty;
    }
    let pixels = width as usize * height as usize;
    if pixels > SWAY_MOST_PIXELS {
        return empty;
    }
    sway::mesh::Image { width, height, rgba: std::slice::from_raw_parts(rgba, pixels * 4) }
}

/// `count` items at `items`, or none.
///
/// # Safety
/// `items` is null or points at `count` of them that outlive the call.
unsafe fn items<'a, T>(items: *const T, count: usize) -> &'a [T] {
    if items.is_null() || count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(items, count)
    }
}

/// Writes `from` into C++'s buffer of `capacity`; how many went in.
///
/// # Safety
/// `to` is null or has room for `capacity` of them.
unsafe fn hand_over<T: Copy>(from: &[T], to: *mut T, capacity: usize) -> usize {
    let n = from.len().min(capacity);
    if !to.is_null() && n > 0 {
        std::ptr::copy_nonoverlapping(from.as_ptr(), to, n);
    }
    if to.is_null() {
        0
    } else {
        n
    }
}

pub struct WavySwayMesh {
    mesh: sway::mesh::Mesh,
}

#[repr(C)]
pub struct WavySwayMeshView {
    pub rest: *const SwayPoint,
    pub vertex_count: usize,
    /// Three vertex numbers a triangle.
    pub tris: *const i32,
    pub tri_count: usize,
    /// One island a vertex.
    pub island: *const i32,
    pub island_count: i32,
    pub reserved: i32,
    pub spacing: f64,
}

/// A picture's mesh (sway/mesh.rs), from its straight RGBA pixels.
#[no_mangle]
pub extern "C" fn wavy_sway_mesh_build(
    rgba: *const u8, width: i32, height: i32, spacing: f64, padding: i32, alpha_threshold: i32,
) -> *mut WavySwayMesh {
    // SAFETY: C++ hands over width x height x 4 bytes it keeps for the call.
    let image = unsafe { sway_image(rgba, width, height) };
    let settings = sway::mesh::MeshSettings { spacing, padding, alpha_threshold };
    Box::into_raw(Box::new(WavySwayMesh { mesh: sway::mesh::build_mesh(&image, &settings) }))
}

#[no_mangle]
pub extern "C" fn wavy_sway_mesh_view(mesh: *const WavySwayMesh) -> WavySwayMeshView {
    // SAFETY: a pointer wavy_sway_mesh_build gave and wavy_sway_mesh_free has not taken back, or null.
    let empty = sway::mesh::Mesh::default();
    let m = unsafe { mesh.as_ref() }.map_or(&empty, |m| &m.mesh);
    WavySwayMeshView {
        rest: m.rest.as_ptr(),
        vertex_count: m.rest.len(),
        tris: m.tris.as_ptr().cast(),
        tri_count: m.tris.len(),
        island: m.island.as_ptr(),
        island_count: m.island_count,
        reserved: 0,
        spacing: m.spacing,
    }
}

#[no_mangle]
pub extern "C" fn wavy_sway_mesh_free(mesh: *mut WavySwayMesh) {
    if !mesh.is_null() {
        // SAFETY: given by wavy_sway_mesh_build, freed once.
        drop(unsafe { Box::from_raw(mesh) });
    }
}

pub struct WavySwayRig {
    rig: sway::rig::Rig,
}

/// A rig (sway/rig.rs): the mesh as C++ keeps it -- checked: a corner that is
/// not a vertex, an island past the count or not shared by a triangle's three
/// corners leaves a rig that does not move -- and the pins on it.
#[no_mangle]
pub extern "C" fn wavy_sway_rig_build(
    rest: *const SwayPoint, vertex_count: usize, tris: *const i32, tri_count: usize, island: *const i32,
    island_count: i32, pins: *const SwayPin, pin_count: usize,
) -> *mut WavySwayRig {
    // SAFETY: C++ hands over arrays of the counts given, kept for the call.
    let (rest, tris, island, pins) = unsafe {
        (items(rest, vertex_count), items(tris, tri_count.saturating_mul(3)), items(island, vertex_count), items(pins, pin_count))
    };
    let mut mesh = sway::mesh::Mesh {
        rest: rest.to_vec(),
        tris: tris.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
        island: island.to_vec(),
        island_count,
        spacing: 0.0,
    };
    let n = mesh.rest.len();
    let whole = mesh.island.len() == n
        && island_count >= 0
        && mesh.island.iter().all(|&i| i >= 0 && i < island_count)
        && mesh.tris.iter().all(|t| {
            t.iter().all(|&v| v >= 0 && (v as usize) < n)
                && mesh.island[t[0] as usize] == mesh.island[t[1] as usize]
                && mesh.island[t[0] as usize] == mesh.island[t[2] as usize]
        });
    if !whole {
        mesh = sway::mesh::Mesh::default();
    }
    Box::into_raw(Box::new(WavySwayRig { rig: sway::rig::Rig::build(mesh, pins) }))
}

#[repr(C)]
pub struct WavySwayRigInfo {
    pub usable: u32,
    pub moves: u32,
    pub pin_count: u32,
    pub swaying: u32,
}

#[no_mangle]
pub extern "C" fn wavy_sway_rig_info(rig: *const WavySwayRig) -> WavySwayRigInfo {
    // SAFETY: a pointer wavy_sway_rig_build gave and wavy_sway_rig_free has not taken back, or null.
    match unsafe { rig.as_ref() } {
        Some(r) => WavySwayRigInfo {
            usable: u32::from(r.rig.usable()),
            moves: u32::from(r.rig.moves()),
            pin_count: r.rig.strands().pin_count() as u32,
            swaying: r.rig.strands().swaying() as u32,
        },
        None => WavySwayRigInfo { usable: 0, moves: 0, pin_count: 0, swaying: 0 },
    }
}

/// Every vertex at `seconds` into `vertices` (room for `capacity`), each pin
/// moved on by its offset; how many went in through `count`. 1 when anything
/// moved.
#[no_mangle]
pub extern "C" fn wavy_sway_rig_pose(
    rig: *const WavySwayRig, motion: *const SwayMotion, seconds: f64, offsets: *const SwayPoint, offset_count: usize,
    sway: u32, vertices: *mut SwayPoint, capacity: usize, count: *mut usize,
) -> u32 {
    // SAFETY: as above; `motion` is C++'s for the call, or null; `vertices`
    // has room for `capacity`; `count` is C++'s own size_t, or null.
    let (rig, motion, offsets) = unsafe { (rig.as_ref(), motion.as_ref(), items(offsets, offset_count)) };
    let mut placed = Vec::new();
    let moved = match (rig, motion) {
        (Some(r), Some(m)) => r.rig.pose(m, seconds, offsets, sway != 0, &mut placed, None),
        _ => false,
    };
    let written = unsafe { hand_over(&placed, vertices, capacity) };
    if let Some(count) = unsafe { count.as_mut() } {
        *count = written;
    }
    u32::from(moved)
}

#[no_mangle]
pub extern "C" fn wavy_sway_rig_free(rig: *mut WavySwayRig) {
    if !rig.is_null() {
        // SAFETY: given by wavy_sway_rig_build, freed once.
        drop(unsafe { Box::from_raw(rig) });
    }
}

pub struct WavySwayStrands {
    strands: sway::strands::Strands,
}

/// The pins' strands alone (sway/strands.rs), for drawing them where they are.
#[no_mangle]
pub extern "C" fn wavy_sway_strands_build(pins: *const SwayPin, count: usize) -> *mut WavySwayStrands {
    // SAFETY: `count` pins C++ keeps for the call.
    let pins = unsafe { items(pins, count) };
    Box::into_raw(Box::new(WavySwayStrands { strands: sway::strands::Strands::build(pins) }))
}

#[no_mangle]
pub extern "C" fn wavy_sway_strands_swaying(strands: *const WavySwayStrands) -> u32 {
    // SAFETY: a pointer wavy_sway_strands_build gave and wavy_sway_strands_free has not taken back, or null.
    unsafe { strands.as_ref() }.map_or(0, |s| s.strands.swaying() as u32)
}

#[no_mangle]
pub extern "C" fn wavy_sway_strands_stays(strands: *const WavySwayStrands, pin: i32) -> u32 {
    // SAFETY: as above.
    unsafe { strands.as_ref() }.map_or(1, |s| u32::from(s.strands.stays(pin)))
}

/// Every pin at `seconds` into `out` (room for `capacity`); how many went in.
#[no_mangle]
pub extern "C" fn wavy_sway_strands_pins_at(
    strands: *const WavySwayStrands, motion: *const SwayMotion, seconds: f64, out: *mut SwayPoint, capacity: usize,
) -> usize {
    // SAFETY: as above; `motion` C++'s for the call; `out` has room for `capacity`.
    let (strands, motion) = unsafe { (strands.as_ref(), motion.as_ref()) };
    let mut placed = Vec::new();
    if let (Some(s), Some(m)) = (strands, motion) {
        s.strands.pins_at(m, seconds, &mut placed);
    }
    unsafe { hand_over(&placed, out, capacity) }
}

#[no_mangle]
pub extern "C" fn wavy_sway_strands_free(strands: *mut WavySwayStrands) {
    if !strands.is_null() {
        // SAFETY: given by wavy_sway_strands_build, freed once.
        drop(unsafe { Box::from_raw(strands) });
    }
}

/// Pins put along a strand-shaped picture (sway/autopin.rs): the path's into
/// `path` (room for `capacity`, 40 is always enough), how many as the result;
/// with `edge` (room for 2) the root end's two, how many through `edge_count`.
#[no_mangle]
pub extern "C" fn wavy_sway_auto_pins(
    rgba: *const u8, width: i32, height: i32, count: i32, root: i32, alpha_threshold: i32, path: *mut SwayPoint,
    capacity: usize, edge: *mut SwayPoint, edge_count: *mut usize,
) -> usize {
    // SAFETY: as wavy_sway_mesh_build; the buffers have the room said.
    let image = unsafe { sway_image(rgba, width, height) };
    let mut ends = Vec::new();
    let found = sway::autopin::auto_strand_pins(&image, count, root, alpha_threshold, (!edge.is_null()).then_some(&mut ends));
    let ends_written = unsafe { hand_over(&ends, edge, 2) };
    if let Some(n) = unsafe { edge_count.as_mut() } {
        *n = ends_written;
    }
    unsafe { hand_over(&found, path, capacity) }
}

/// A pin as C++ keeps it, its keys apart (sway::StoredPin).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WavySwayStoredPin {
    pub x: f32,
    pub y: f32,
    pub strand: u16,
    pub flags: u16,
    pub key_count: u32,
}

/// Sway's pins as bytes, or the bytes as pins (sway/pins.rs).
pub struct WavySwayPins {
    pins: Vec<WavySwayStoredPin>,
    keys: Vec<sway::pins::PinKey>,
    bytes: Vec<u8>,
    ok: bool,
}

#[repr(C)]
pub struct WavySwayPinsView {
    pub pins: *const WavySwayStoredPin,
    pub pin_count: usize,
    /// Every pin's keys, one pin's after another's.
    pub keys: *const sway::pins::PinKey,
    pub key_count: usize,
    pub bytes: *const u8,
    pub byte_count: usize,
    /// 0 when what was read is not a list of pins.
    pub ok: u32,
}

fn flat_pins(pins: Vec<sway::pins::StoredPin>, ok: bool) -> WavySwayPins {
    let mut flat = WavySwayPins { pins: Vec::with_capacity(pins.len()), keys: Vec::new(), bytes: Vec::new(), ok };
    for pin in pins {
        flat.pins.push(WavySwayStoredPin { x: pin.x, y: pin.y, strand: pin.strand, flags: pin.flags, key_count: pin.keys.len() as u32 });
        flat.keys.extend_from_slice(&pin.keys);
    }
    flat
}

#[no_mangle]
pub extern "C" fn wavy_sway_pins_decode(bytes: *const u8, size: usize) -> *mut WavySwayPins {
    // SAFETY: `size` bytes C++ keeps for the call, or null.
    let bytes = unsafe { items(bytes, size) };
    let read = match sway::pins::decode(bytes) {
        Some(pins) => flat_pins(pins, true),
        None => flat_pins(Vec::new(), false),
    };
    Box::into_raw(Box::new(read))
}

/// `count` pins and, one pin's after another's, `key_total` keys -- as many
/// as the pins' key counts say, or the keys are left out.
#[no_mangle]
pub extern "C" fn wavy_sway_pins_encode(
    pins: *const WavySwayStoredPin, count: usize, keys: *const sway::pins::PinKey, key_total: usize,
) -> *mut WavySwayPins {
    // SAFETY: arrays of the counts given, C++'s for the call.
    let (flat, keys) = unsafe { (items(pins, count), items(keys, key_total)) };
    let wanted: u64 = flat.iter().map(|p| u64::from(p.key_count)).sum();
    let keyed = wanted == key_total as u64;
    let mut at = 0usize;
    let pins: Vec<sway::pins::StoredPin> = flat
        .iter()
        .map(|p| {
            let own = if keyed { &keys[at..at + p.key_count as usize] } else { &[][..] };
            if keyed {
                at += p.key_count as usize;
            }
            sway::pins::StoredPin { x: p.x, y: p.y, strand: p.strand, flags: p.flags, keys: own.to_vec() }
        })
        .collect();
    let mut made = flat_pins(Vec::new(), true);
    made.bytes = sway::pins::encode(&pins);
    Box::into_raw(Box::new(made))
}

#[no_mangle]
pub extern "C" fn wavy_sway_pins_view(pins: *const WavySwayPins) -> WavySwayPinsView {
    // SAFETY: a pointer wavy_sway_pins_decode or _encode gave and wavy_sway_pins_free has not taken back, or null.
    match unsafe { pins.as_ref() } {
        Some(p) => WavySwayPinsView {
            pins: p.pins.as_ptr(),
            pin_count: p.pins.len(),
            keys: p.keys.as_ptr(),
            key_count: p.keys.len(),
            bytes: p.bytes.as_ptr(),
            byte_count: p.bytes.len(),
            ok: u32::from(p.ok),
        },
        None => WavySwayPinsView {
            pins: std::ptr::null(),
            pin_count: 0,
            keys: std::ptr::null(),
            key_count: 0,
            bytes: std::ptr::null(),
            byte_count: 0,
            ok: 0,
        },
    }
}

#[no_mangle]
pub extern "C" fn wavy_sway_pins_free(pins: *mut WavySwayPins) {
    if !pins.is_null() {
        // SAFETY: given by wavy_sway_pins_decode or _encode, freed once.
        drop(unsafe { Box::from_raw(pins) });
    }
}

#[no_mangle]
pub extern "C" fn wavy_sway_pins_byte_length(bytes: *const u8, size: usize) -> i32 {
    // SAFETY: as wavy_sway_pins_decode.
    sway::pins::pins_byte_length(unsafe { items(bytes, size) })
}

/// Where `count` keys put a pin at `seconds`; 0, and no offset, without keys.
#[no_mangle]
pub extern "C" fn wavy_sway_pin_offset_at(
    keys: *const sway::pins::PinKey, count: usize, seconds: f64, dx: *mut f32, dy: *mut f32,
) -> u32 {
    // SAFETY: `count` keys C++ keeps for the call; dx and dy C++'s own, or null.
    let (offset, found) = match sway::pins::offset_at(unsafe { items(keys, count) }, seconds) {
        Some(o) => (o, true),
        None => ((0.0, 0.0), false),
    };
    unsafe {
        if let Some(dx) = dx.as_mut() {
            *dx = offset.0;
        }
        if let Some(dy) = dy.as_mut() {
            *dy = offset.1;
        }
    }
    u32::from(found)
}

/// A Targa picture read (tga.rs), for C++ (wavy_core.h).
pub struct WavyTga {
    read: Result<tga::Tga, &'static str>,
}

#[repr(C)]
pub struct WavyTgaInfo {
    pub width: i32,
    pub height: i32,
    pub alpha: u32,
    /// Why it cannot be read, terminated; null when it can.
    pub error: *const c_char,
}

#[no_mangle]
pub extern "C" fn wavy_tga_decode(data: *const u8, size: usize, most_pixels: i64) -> *mut WavyTga {
    // SAFETY: `size` bytes C++ keeps for the call, or null.
    let bytes = unsafe { items(data, size) };
    Box::into_raw(Box::new(WavyTga { read: tga::decode(bytes, most_pixels) }))
}

#[no_mangle]
pub extern "C" fn wavy_tga_info(tga: *const WavyTga) -> WavyTgaInfo {
    // SAFETY: a pointer wavy_tga_decode gave and wavy_tga_free has not taken back, or null.
    match unsafe { tga.as_ref() }.map(|t| &t.read) {
        Some(Ok(t)) => WavyTgaInfo { width: t.width, height: t.height, alpha: u32::from(t.alpha), error: std::ptr::null() },
        Some(Err(why)) => WavyTgaInfo { width: 0, height: 0, alpha: 0, error: why.as_ptr().cast() },
        None => WavyTgaInfo { width: 0, height: 0, alpha: 0, error: tga::NOT_TARGA.as_ptr().cast() },
    }
}

/// The picture into `pixels`: QImage's ARGB32, `height` rows of `stride`
/// bytes (at least width x 4). Nothing for a picture that was not read.
#[no_mangle]
pub extern "C" fn wavy_tga_write(tga: *const WavyTga, pixels: *mut u8, stride: usize) {
    // SAFETY: as above; `pixels` is C++'s, height x stride bytes.
    if let Some(Ok(t)) = unsafe { tga.as_ref() }.map(|t| &t.read) {
        if pixels.is_null() || stride < t.width as usize * 4 {
            return;
        }
        let out = unsafe { std::slice::from_raw_parts_mut(pixels, stride * t.height as usize) };
        t.write_argb32(out, stride);
    }
}

#[no_mangle]
pub extern "C" fn wavy_tga_free(tga: *mut WavyTga) {
    if !tga.is_null() {
        // SAFETY: given by wavy_tga_decode, freed once.
        drop(unsafe { Box::from_raw(tga) });
    }
}

/// zlib data into all of `out`, by the host's own zlib; 1 when exactly
/// `expected` bytes came out.
pub type FlatPsdInflate =
    unsafe extern "C" fn(host: *mut std::ffi::c_void, zipped: *const u8, size: usize, out: *mut u8, expected: usize) -> u32;
/// The picture's pixels, made by the host: `height` rows of `*stride` bytes;
/// null when there is no memory for them.
pub type FlatPsdAllocate =
    unsafe extern "C" fn(host: *mut std::ffi::c_void, width: u32, height: u32, depth: i32, stride: *mut usize) -> *mut u8;

/// A Photoshop file's flattened picture (flat_psd.rs): written into the
/// pixels `allocate` gives. Null when it was read; otherwise why not.
#[no_mangle]
pub extern "C" fn wavy_flat_psd_decode(
    data: *const u8, size: usize, inflate: Option<FlatPsdInflate>, allocate: Option<FlatPsdAllocate>,
    host: *mut std::ffi::c_void,
) -> *const c_char {
    // SAFETY: `size` bytes C++ keeps for the call; the calls are C++'s, given `host` back.
    let bytes = unsafe { items(data, size) };
    let result = flat_psd::decode(
        bytes,
        |zipped, out| match inflate {
            Some(f) => unsafe { f(host, zipped.as_ptr(), zipped.len(), out.as_mut_ptr(), out.len()) != 0 },
            None => false,
        },
        |shape| {
            let f = allocate?;
            let mut stride = 0usize;
            let pixels = unsafe { f(host, shape.width, shape.height, shape.depth, &mut stride) };
            let pixel = match shape.depth {
                8 => 4,
                16 => 8,
                _ => 16,
            };
            if pixels.is_null() || stride < shape.width as usize * pixel {
                return None;
            }
            // SAFETY: the host made `height` rows of `stride` bytes for us.
            Some((unsafe { std::slice::from_raw_parts_mut(pixels, stride * shape.height as usize) }, stride))
        },
    );
    match result {
        Ok(()) => std::ptr::null(),
        Err(why) => why.as_ptr().cast(),
    }
}

// ---- expressions, the evaluating (eval.rs), for C++ (wavy_core.h) -----------------------

/// A value crossing between the evaluator and the project (expressions.cpp XValue).
#[repr(C)]
pub struct WavyValue {
    pub kind: i32,
    pub size: i32,
    pub n: f64,
    pub a: [f64; 4],
    pub layer: i32,
    pub slot_count: i32,
    pub parts: [i32; 4],
    /// UTF-16; valid for the call it crosses in, and copied by whoever keeps it.
    pub text: *const u16,
    pub text_length: usize,
}

impl WavyValue {
    /// `v` for C++, its text a piece of `program`'s or its own.
    fn of(v: &eval::Value, program: &expr::Program) -> WavyValue {
        let text = v.text(program);
        WavyValue {
            kind: v.kind,
            size: v.size,
            n: v.n,
            a: v.a,
            layer: v.layer,
            slot_count: v.slot_count,
            parts: v.parts,
            text: text.as_ptr(),
            text_length: text.len(),
        }
    }
    fn empty() -> WavyValue {
        WavyValue {
            kind: eval::UNDEFINED,
            size: 0,
            n: 0.0,
            a: [0.0; 4],
            layer: -1,
            slot_count: 0,
            parts: [-1; 4],
            text: std::ptr::null(),
            text_length: 0,
        }
    }
    /// # Safety
    /// `text` points at `text_length` units, or is null.
    unsafe fn value(&self) -> eval::Value {
        let text = items(self.text, self.text_length);
        eval::Value {
            kind: self.kind,
            n: self.n,
            a: self.a,
            size: self.size.clamp(0, 4),
            text: if text.is_empty() { eval::Str::Empty } else { eval::Str::Owned(text.into()) },
            layer: self.layer,
            parts: self.parts,
            slot_count: self.slot_count,
        }
    }
}

type Why = *mut *const u16;

/// The project's side of an evaluation: C++'s calls, given `host` back.
#[repr(C)]
pub struct WavyExpressionHost {
    pub host: *mut std::ffi::c_void,
    pub own_value: unsafe extern "C" fn(*mut std::ffi::c_void, f64, *mut WavyValue),
    pub read_property: unsafe extern "C" fn(*mut std::ffi::c_void, *const WavyValue, f64, *mut WavyValue),
    /// 1 a value, 0 not one of theirs, -1 why not (through the last two).
    pub member:
        unsafe extern "C" fn(*mut std::ffi::c_void, *const WavyValue, *const u16, usize, *mut WavyValue, Why, *mut usize) -> i32,
    /// 1 a value, -1 why not.
    pub comp_layer: unsafe extern "C" fn(*mut std::ffi::c_void, *const WavyValue, usize, *mut WavyValue, Why, *mut usize) -> i32,
    pub effect_parameter: unsafe extern "C" fn(
        *mut std::ffi::c_void, *const WavyValue, *const WavyValue, usize, *mut WavyValue, Why, *mut usize,
    ) -> i32,
    pub loop_value: unsafe extern "C" fn(*mut std::ffi::c_void, *const u16, usize, i32, u32) -> f64,
    /// The owning layer's number for its randomness; asked only when needed.
    pub owner_seed: unsafe extern "C" fn(*mut std::ffi::c_void) -> u32,
    /// Why the expression has no number, when it has none.
    pub report: unsafe extern "C" fn(*mut std::ffi::c_void, *const u16, usize),
}

struct CppHost<'a> {
    calls: &'a WavyExpressionHost,
    program: &'a expr::Program,
}

impl CppHost<'_> {
    fn answer(&self, got: i32, out: &WavyValue, why: *const u16, why_length: usize) -> Result<Option<eval::Value>, Vec<u16>> {
        // SAFETY: what C++ wrote is valid until its next call.
        unsafe {
            match got {
                1 => Ok(Some(out.value())),
                0 => Ok(None),
                _ => Err(items(why, why_length).to_vec()),
            }
        }
    }
    fn many(&self, values: &[eval::Value]) -> Vec<WavyValue> {
        values.iter().map(|v| WavyValue::of(v, self.program)).collect()
    }
}

impl eval::Host for CppHost<'_> {
    fn own_value(&mut self, frame: f64) -> eval::Value {
        let mut out = WavyValue::empty();
        // SAFETY: C++'s call, writing `out`.
        unsafe {
            (self.calls.own_value)(self.calls.host, frame, &mut out);
            out.value()
        }
    }
    fn read_property(&mut self, reference: &eval::Value, comp_frame: f64) -> eval::Value {
        let mut out = WavyValue::empty();
        let reference = WavyValue::of(reference, self.program);
        unsafe {
            (self.calls.read_property)(self.calls.host, &reference, comp_frame, &mut out);
            out.value()
        }
    }
    fn member(&mut self, object: &eval::Value, name: &[u16]) -> Result<Option<eval::Value>, Vec<u16>> {
        let (mut out, mut why, mut why_length) = (WavyValue::empty(), std::ptr::null(), 0usize);
        let object = WavyValue::of(object, self.program);
        let got = unsafe {
            (self.calls.member)(self.calls.host, &object, name.as_ptr(), name.len(), &mut out, &mut why, &mut why_length)
        };
        self.answer(got, &out, why, why_length)
    }
    fn comp_layer(&mut self, args: &[eval::Value]) -> Result<eval::Value, Vec<u16>> {
        let (mut out, mut why, mut why_length) = (WavyValue::empty(), std::ptr::null(), 0usize);
        let args = self.many(args);
        let got =
            unsafe { (self.calls.comp_layer)(self.calls.host, args.as_ptr(), args.len(), &mut out, &mut why, &mut why_length) };
        self.answer(if got == 0 { -1 } else { got }, &out, why, why_length).map(Option::unwrap_or_default)
    }
    fn effect_parameter(&mut self, effect: &eval::Value, args: &[eval::Value]) -> Result<eval::Value, Vec<u16>> {
        let (mut out, mut why, mut why_length) = (WavyValue::empty(), std::ptr::null(), 0usize);
        let effect = WavyValue::of(effect, self.program);
        let args = self.many(args);
        let got = unsafe {
            (self.calls.effect_parameter)(self.calls.host, &effect, args.as_ptr(), args.len(), &mut out, &mut why, &mut why_length)
        };
        self.answer(if got == 0 { -1 } else { got }, &out, why, why_length).map(Option::unwrap_or_default)
    }
    fn loop_value(&mut self, kind: &[u16], count: i32, out: bool) -> f64 {
        unsafe { (self.calls.loop_value)(self.calls.host, kind.as_ptr(), kind.len(), count, u32::from(out)) }
    }
    fn owner_seed(&mut self) -> u32 {
        unsafe { (self.calls.owner_seed)(self.calls.host) }
    }
}

/// Works a read expression out (eval.rs): 1 and the number in `result` (not
/// yet in the property's own units), or 0 and why through `host.report`.
#[no_mangle]
pub extern "C" fn wavy_expression_evaluate(
    read: *const WavyExpression, facts: *const eval::Facts, host: *const WavyExpressionHost, result: *mut f64,
) -> u32 {
    // SAFETY: a program wavy_expression_compile gave and C++ keeps; the facts,
    // the host's calls and `result` are C++'s for the call.
    let (Some(read), Some(facts), Some(calls)) = (unsafe { read.as_ref() }, unsafe { facts.as_ref() }, unsafe { host.as_ref() })
    else {
        return 0;
    };
    let mut host = CppHost { calls, program: &read.program };
    match eval::run(&read.program, *facts, &mut host) {
        Ok(number) => {
            if let Some(result) = unsafe { result.as_mut() } {
                *result = number;
            }
            1
        }
        Err(why) => {
            unsafe { (calls.report)(calls.host, why.as_ptr(), why.len()) };
            0
        }
    }
}

/// A compiled script read back into JavaScript (jsxbin.rs), for C++ (wavy_core.h).
pub struct WavyJsxbin {
    script: jsxbin::Script,
}

#[repr(C)]
pub struct WavyJsxbinView {
    pub code: *const u16,
    pub code_length: usize,
    /// For each line of the code, the line of the original script it comes from (0: none).
    pub lines: *const i32,
    pub line_count: usize,
    /// Empty when it was read.
    pub error: *const u16,
    pub error_length: usize,
}

#[no_mangle]
pub extern "C" fn wavy_jsxbin_decode(text: *const u16, length: usize) -> *mut WavyJsxbin {
    // SAFETY: `length` units C++ keeps for the call, or null.
    let text = unsafe { items(text, length) };
    Box::into_raw(Box::new(WavyJsxbin { script: jsxbin::decode(text) }))
}

#[no_mangle]
pub extern "C" fn wavy_jsxbin_view(read: *const WavyJsxbin) -> WavyJsxbinView {
    // SAFETY: a pointer wavy_jsxbin_decode gave and wavy_jsxbin_free has not taken back, or null.
    let empty = jsxbin::Script::default();
    let s = unsafe { read.as_ref() }.map_or(&empty, |r| &r.script);
    WavyJsxbinView {
        code: s.code.as_ptr(),
        code_length: s.code.len(),
        lines: s.lines.as_ptr(),
        line_count: s.lines.len(),
        error: s.error.as_ptr(),
        error_length: s.error.len(),
    }
}

#[no_mangle]
pub extern "C" fn wavy_jsxbin_free(read: *mut WavyJsxbin) {
    if !read.is_null() {
        // SAFETY: given by wavy_jsxbin_decode, freed once.
        drop(unsafe { Box::from_raw(read) });
    }
}

/// 1 when `text` is a compiled script (spaces and a byte-order mark before it allowed).
#[no_mangle]
pub extern "C" fn wavy_jsxbin_is(text: *const u16, length: usize) -> u32 {
    // SAFETY: as wavy_jsxbin_decode.
    u32::from(jsxbin::is_jsxbin(unsafe { items(text, length) }))
}

// ---- particles ---------------------------------------------------------------------

/// A frame of a particle layer, as the C++ worked it out from the project.
#[repr(C)]
pub struct WavyParticleFrame {
    pub tau: f64,
    pub fps: f64,
    pub longest: f64,
    pub world_scale: f64,
    pub area_left: f64,
    pub area_top: f64,
    pub area_width: f64,
    pub area_height: f64,
    pub rate: f64,
    pub step: f64,
    pub table: *const f64,
    pub table_length: usize,
    /// The sliders' values where bit `slot` of `constant_mask` says the value
    /// is the same at every frame.
    pub constants: [f64; particles::SLOTS],
    pub inverse: particles::Transform,
    pub constant_mask: u32,
    pub world: u32,
    pub steady: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct WavyParticleHost {
    pub host: *mut std::ffi::c_void,
    pub value: unsafe extern "C" fn(*mut std::ffi::c_void, i32, f64) -> f64,
    pub birth_transform: unsafe extern "C" fn(*mut std::ffi::c_void, i64, *mut particles::Transform),
    pub reserve: unsafe extern "C" fn(*mut std::ffi::c_void, usize),
    pub push: unsafe extern "C" fn(*mut std::ffi::c_void, *const particles::Particle),
}

impl particles::Host for &WavyParticleHost {
    fn value(&mut self, slot: usize, frame: f64) -> f64 {
        // SAFETY: C++'s call.
        unsafe { (self.value)(self.host, slot as i32, frame) }
    }
    fn birth_transform(&mut self, quarter: i64) -> particles::Transform {
        let mut out = particles::Transform::default();
        // SAFETY: C++'s call, writing `out`.
        unsafe { (self.birth_transform)(self.host, quarter, &mut out) };
        out
    }
    fn reserve(&mut self, count: usize) {
        // SAFETY: C++'s call.
        unsafe { (self.reserve)(self.host, count) }
    }
    fn push(&mut self, particle: &particles::Particle) {
        // SAFETY: C++'s call; the particle is read during it.
        unsafe { (self.push)(self.host, particle) }
    }
}

/// Every particle of a layer alive at a frame, pushed to the host in the
/// order they are drawn.
#[no_mangle]
pub extern "C" fn wavy_particles_simulate(
    settings: *const particles::Settings,
    frame: *const WavyParticleFrame,
    host: *const WavyParticleHost,
) {
    // SAFETY: C++ passes what it owns for the call; the table holds
    // `table_length` numbers.
    let (Some(settings), Some(frame), Some(host)) = (unsafe { settings.as_ref() }, unsafe { frame.as_ref() }, unsafe { host.as_ref() })
    else {
        return;
    };
    let table = unsafe { items(frame.table, frame.table_length) };
    let mut constants = [None; particles::SLOTS];
    for (slot, constant) in constants.iter_mut().enumerate() {
        if frame.constant_mask & (1 << slot) != 0 {
            *constant = Some(frame.constants[slot]);
        }
    }
    let input = particles::Input {
        settings: *settings,
        tau: frame.tau,
        fps: frame.fps,
        longest: frame.longest,
        emission: particles::Emission { steady: frame.steady != 0, rate: frame.rate, step: frame.step, table },
        world: (frame.world != 0).then_some((frame.inverse, frame.world_scale)),
        area: [frame.area_left, frame.area_top, frame.area_width, frame.area_height],
        constants,
    };
    particles::simulate(&input, &mut { host });
}

const _: () = assert!(
    std::mem::size_of::<particles::Settings>() == 152
        && std::mem::size_of::<particles::Transform>() == 80
        && std::mem::size_of::<particles::Particle>() == 96
        && std::mem::size_of::<WavyParticleFrame>() == 264
);

/// Writes particles' marks into rows `from_row..to_row` of a picture of
/// `width` x `height` pixels (ARGB32, premultiplied), `stride` pixels a row.
/// Bands of rows may be written at once on different threads.
#[no_mangle]
pub extern "C" fn wavy_particles_write_marks(
    pixels: *mut u32,
    stride: usize,
    width: i32,
    height: i32,
    from_row: i32,
    to_row: i32,
    marks: *const particles::Mark,
    count: usize,
    shape: i32,
    add: u32,
) {
    let from = from_row.clamp(0, height.max(0));
    let to = to_row.clamp(from, height.max(0));
    if pixels.is_null() || to <= from || width <= 0 || stride < width as usize {
        return;
    }
    // SAFETY: C++'s picture holds `height` rows of `stride` pixels; this call
    // touches only its own rows, which no other call is given.
    let band = unsafe { std::slice::from_raw_parts_mut(pixels.add(from as usize * stride), (to - from) as usize * stride) };
    let marks = unsafe { items(marks, count) };
    particles::write_marks(band, stride, width, from, to - from, marks, shape, add != 0);
}

const _: () = assert!(std::mem::size_of::<particles::Mark>() == 80);

/// A run of pixels of the particles' line rasterizer: x, length, row, level.
pub type WavySpan = unsafe extern "C" fn(x: i32, len: i32, y: i32, level: i32, user: *mut std::ffi::c_void);
/// Qt's line rasterizer's levels (line.rs) for the line from (ax, ay) to
/// (bx, by), `width` its thickness over its length, inside the clip
/// `left`..`right`, `top`..`bottom` (QRect's: the last pixels in): each run
/// handed to `span` with `user`.
#[no_mangle]
pub extern "C" fn wavy_line_levels(
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    width: f64,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    span: Option<WavySpan>,
    user: *mut std::ffi::c_void,
) {
    let Some(span) = span else { return };
    line::levels((ax, ay), (bx, by), width, line::Clip { left, top, right, bottom }, |x, len, y, level| {
        // SAFETY: C++'s callback and its own `user`, for the call.
        unsafe { span(x, len, y, level, user) }
    });
}

// ---- shaders on the processor -------------------------------------------------------

/// A compiled shader, or why it could not be: what wavy_shader_compile gives.
pub struct WavyShader {
    program: Option<shader::Program>,
    problem: Vec<u8>,
}

fn bytes<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if data.is_null() || length == 0 {
        &[]
    } else {
        // SAFETY: C++ hands over `length` bytes it keeps for the call.
        unsafe { std::slice::from_raw_parts(data, length) }
    }
}

/// Compiles a fragment shader (UTF-8, as QString::toStdString gives it) with
/// `entry` as shader_cpu.h's compile() does. Always a shader to free; its
/// problem is empty when it compiled.
#[no_mangle]
pub extern "C" fn wavy_shader_compile(source: *const u8, length: usize, entry: *const u8, entry_length: usize) -> *mut WavyShader {
    let made = match shader::compile(bytes(source, length), bytes(entry, entry_length)) {
        Ok(program) => WavyShader { program: Some(program), problem: Vec::new() },
        Err(problem) => WavyShader { program: None, problem },
    };
    Box::into_raw(Box::new(made))
}

/// Why it did not compile ("line N: what", UTF-8), `length` bytes; empty when it did.
///
/// # Safety
/// `s` is a shader wavy_shader_compile gave and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_problem(s: *const WavyShader, length: *mut usize) -> *const u8 {
    let problem: &[u8] = s.as_ref().map_or(&[], |s| s.problem.as_slice());
    if !length.is_null() {
        *length = problem.len();
    }
    problem.as_ptr()
}

/// # Safety
/// `s` is a shader wavy_shader_compile gave, or null; not used again.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_free(s: *mut WavyShader) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}

/// One pass of a `main` program, rows spread by `parallel` (as for the tracker).
/// 0 when it has no main.
///
/// # Safety
/// `s` is a compiled shader; the pictures hold what they say for the call, the
/// target no other; `inputs` points at cpu_shader::Inputs.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_run(
    s: *const WavyShader, pictures: *const shader::Pictures, inputs: *const shader::Inputs, origin_x: i32, origin_y: i32,
    raster_width: i32, raster_height: i32, parallel: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) -> i32 {
    let (Some(s), Some(pictures), Some(inputs), Some(run)) = (s.as_ref(), pictures.as_ref(), inputs.as_ref(), parallel) else {
        return 0;
    };
    let Some(program) = &s.program else { return 0 };
    let parallel = tracker::Parallel { run, host };
    i32::from(shader::run(program, pictures, inputs, (origin_x, origin_y), (raster_width, raster_height), parallel))
}

/// The value of a program compiled with a value-returning entry; NaN otherwise.
///
/// # Safety
/// `s` is a compiled shader; `inputs` points at cpu_shader::Inputs.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_evaluate(s: *const WavyShader, inputs: *const shader::Inputs) -> f64 {
    match (s.as_ref().and_then(|s| s.program.as_ref()), inputs.as_ref()) {
        (Some(program), Some(inputs)) => shader::evaluate(program, inputs),
        _ => f64::NAN,
    }
}

/// Registers and instructions in a compiled program (0 for none).
///
/// # Safety
/// `s` is a shader wavy_shader_compile gave, or null.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_size(s: *const WavyShader, registers: *mut i32, instructions: *mut i32) {
    let (r, i) = s.as_ref().and_then(|s| s.program.as_ref()).map_or((0, 0), |p| (p.regs, p.instructions));
    if !registers.is_null() {
        *registers = r;
    }
    if !instructions.is_null() {
        *instructions = i;
    }
}

/// The program as numbers (shader::dump), for the checks against the C++'s:
/// how many there are; the first `capacity` of them written to `out`.
///
/// # Safety
/// `out` holds `capacity` numbers, or is null.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_dump(s: *const WavyShader, out: *mut i32, capacity: usize) -> usize {
    let Some(program) = s.as_ref().and_then(|s| s.program.as_ref()) else { return 0 };
    let numbers = shader::dump(program);
    if !out.is_null() {
        std::ptr::copy_nonoverlapping(numbers.as_ptr(), out, numbers.len().min(capacity));
    }
    numbers.len()
}

/// The four-lane functions on their own (shader::lanes), for the checks.
///
/// # Safety
/// Each pointer holds four floats.
#[no_mangle]
pub unsafe extern "C" fn wavy_shader_lanes(which: i32, x: *const f32, y: *const f32, out: *mut f32) {
    if x.is_null() || y.is_null() || out.is_null() {
        return;
    }
    let (a, b) = (*(x as *const [f32; 4]), *(y as *const [f32; 4]));
    *(out as *mut [f32; 4]) = shader::lanes(which, a, b);
}

const _: () = assert!(std::mem::size_of::<shader::Inputs>() == 64);
const _: () = assert!(std::mem::size_of::<shader::Pictures>() == 64);

// ---- distance fields ---------------------------------------------------------------------

/// surface_effects.cpp's distanceField, the processor's part (fields.rs):
/// `rgba` RGBA32F rows of `stride` floats; `out` width * height distances.
///
/// # Safety
/// The picture and `out` hold what they say; `rows` shares rows out, `each`
/// hands them out one at a time (as renderParallel and renderParallelEach).
#[no_mangle]
pub unsafe extern "C" fn wavy_distance_field(
    rgba: *const f32, stride: i64, width: i32, height: i32, inside: i32, out: *mut f32, rows: Option<tracker::ParallelFor>,
    each: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) {
    let (Some(rows), Some(each)) = (rows, each) else { return };
    if rgba.is_null() || out.is_null() {
        return;
    }
    let (rows, each) = (tracker::Parallel { run: rows, host }, tracker::Parallel { run: each, host });
    fields::distance_field(rgba, stride as isize, width, height, inside != 0, out, rows, each);
}

/// surface_effects.cpp's nearestLetterLabels, the processor's part.
///
/// # Safety
/// As wavy_distance_field; `labels` and `nearest` hold width * height ints.
#[no_mangle]
pub unsafe extern "C" fn wavy_nearest_labels(
    rgba: *const f32, stride: i64, width: i32, height: i32, labels: *const i32, nearest: *mut i32, rows: Option<tracker::ParallelFor>,
    host: *mut std::ffi::c_void,
) {
    let Some(rows) = rows else { return };
    if rgba.is_null() || labels.is_null() || nearest.is_null() {
        return;
    }
    fields::nearest_labels(rgba, stride as isize, width, height, labels, nearest, tracker::Parallel { run: rows, host });
}

/// surface_effects.cpp's siteField: a part's distances and, when `site` is
/// not null, the pixel each measured to.
///
/// # Safety
/// `inside` holds width * height bytes; `distance` (and `site`) part_width *
/// part_height; the part lies within the picture.
#[no_mangle]
pub unsafe extern "C" fn wavy_site_field(
    inside: *const u8, width: i32, height: i32, towards: i32, left: i32, top: i32, part_width: i32, part_height: i32, distance: *mut f32,
    site: *mut i32, rows: Option<tracker::ParallelFor>, each: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) {
    let (Some(rows), Some(each)) = (rows, each) else { return };
    if inside.is_null() || distance.is_null() {
        return;
    }
    let (rows, each) = (tracker::Parallel { run: rows, host }, tracker::Parallel { run: each, host });
    fields::site_field(inside, width, height, towards != 0, left, top, part_width, part_height, distance, site, rows, each);
}

// ---- mask feathering ----------------------------------------------------------------------

/// engine.cpp's fastMaskBlurFeather (feather.rs): the feathered matte of
/// `src`'s alpha into `out`, both `width` by `height` 32-bit pixels.
///
/// # Safety
/// Both pictures hold what they say; `rows` shares rows out (renderParallel).
#[no_mangle]
pub unsafe extern "C" fn wavy_mask_feather(
    src: *const u8, src_stride: i64, width: i32, height: i32, feather: f64, inverted: i32, scrubbing: i32, out: *mut u8, out_stride: i64,
    rows: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) {
    let Some(rows) = rows else { return };
    if src.is_null() || out.is_null() {
        return;
    }
    let rows = tracker::Parallel { run: rows, host };
    feather::mask_feather(src, src_stride as isize, width, height, feather, inverted != 0, scrubbing != 0, out, out_stride as isize, rows);
}

// ---- the Stroke effect's blend --------------------------------------------------------

/// surface_effects.cpp's strokePass on the processor (stroke.rs): the stroke
/// over RGBA32F straight `pixels` from the fields into and out of the
/// letters (either may be null), `color` straight RGBA.
///
/// # Safety
/// The picture and the fields hold what they say; `color` four floats.
#[no_mangle]
pub unsafe extern "C" fn wavy_stroke_blend(
    pixels: *mut f32, stride: i64, width: i32, height: i32, inside: *const f32, outside: *const f32, reach: f32, color: *const f32,
    only: i32, rows: Option<tracker::ParallelFor>, host: *mut std::ffi::c_void,
) {
    let Some(rows) = rows else { return };
    if pixels.is_null() || color.is_null() {
        return;
    }
    let color = *(color as *const [f32; 4]);
    stroke::blend(pixels, stride as isize, width, height, inside, outside, reach, color, only != 0, tracker::Parallel { run: rows, host });
}
