//! Wavy-Sway.wfx: Sway -- pins put on a layer make it move by itself: a lock
//! of hair, a ribbon, a tail, a sleeve (plugins/pack_sway.cpp, moved term for
//! term). Put the pins with the Pin tool in the viewer and choose which of
//! them sway; or put none and the effect finds the strand in the picture
//! itself, root at one end, and sways it.
//!
//! The picture is laid on a mesh of triangles made from where it is not
//! clear; pins move, and the mesh follows them keeping every triangle as near
//! to its own shape as it can -- the core's sway module, called here straight,
//! where the C++ called it through plugins/sway/core.cpp.

use std::ffi::{c_char, c_void, CStr};
use std::sync::{Arc, Mutex};

use wavy_core::sway::autopin::auto_strand_pins;
use wavy_core::sway::chain::{Physics, Wind};
use wavy_core::sway::mesh::{build_mesh, Image, Mesh, MeshSettings};
use wavy_core::sway::pins::{self, StoredPin};
use wavy_core::sway::rig::Rig;
use wavy_core::sway::strands::{Motion, Pin, PoseKey, Poses, Strands, STYLE_PHYSICS};
use wavy_core::sway::vec::{cross, length, Vec2};
use wavy_sdk::{
    angle, choice, clamp, export_effects, for_rows, group, group_end, lround, lround_f64, max, min, number, raster_place, toggle,
    trunc_f64_i32, trunc_i32, values, Context, Effect, Parameter, Pixels, Press, Scratch, Shared, Shared32, WFX_BUTTON,
    WFX_CONTROL_DIMMED, WFX_CONTROL_HIDDEN, WFX_DATA, WFX_GROUP, WFX_MOVES_ALONE, WFX_PARAM_STILL, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

/// Cells along the longer side of the grid the picture is read on.
const GRID_MOST: i32 = 384;
/// Of 255: a cell fuller than this is picture, and gets mesh.
const PICTURE_ALPHA: i32 = 10;
/// And this full to count when the strand's middle is looked for.
const STRAND_ALPHA: i32 = 24;
/// About how many triangles the mesh is made of.
const TRIANGLES: f64 = 1200.0;

// ---- what the sliders say (plugins/sway/sway_values.h) -------------------------------
const V_DISTANCE: usize = 0;
const V_SPEED: usize = 1;
const V_PIN_DELAY: usize = 2;
const V_STYLE: usize = 3;
const V_DIRECTION: usize = 4;
const V_FOLLOW: usize = 5;
const V_RANDOM: usize = 6;
const V_VARY: usize = 7;
const V_OFFSET: usize = 8;
const V_SEED: usize = 9;
const V_PIN_COUNT: usize = 10;
const V_ROOT: usize = 11;
const V_LOOP: usize = 12;
const V_HOLD: usize = 13;
// Physics and Wind came later and are declared last, so a Wavy-Flo from before
// them still finds every value it knows where it was.
const V_STIFFNESS: usize = 14;
const V_BOUNCE: usize = 15;
const V_DRAG: usize = 16;
const V_TIP: usize = 17;
const V_STRETCH: usize = 18;
const V_WIND_RESPONSE: usize = 19;
const V_WIND: usize = 20;
const V_WIND_DIRECTION: usize = 21;
const V_GUSTS: usize = 22;
const V_TURBULENCE: usize = 23;
const V_GUST_SPEED: usize = 24;
const V_STEADY: usize = 25;
const V_WIND_SEED: usize = 26;
const V_WIND_DELAY: usize = 27;
struct Settings {
    motion: Motion,
    pin_count: i32,
    root: i32,
    hold: bool,
    seed: u32,
}
fn settings_of(v: &[f32]) -> Settings {
    let value = |index: usize, fallback: f32| wavy_sdk::value(v, index, fallback);
    let whole = |index: usize, fallback: i32| lround(value(index, fallback as f32));
    let held = |index: usize, fallback: f32, lo: f64, hi: f64| clamp(f64::from(value(index, fallback)), lo, hi);
    let physics = Physics {
        stiffness: held(V_STIFFNESS, 45.0, 0.0, 100.0),
        bounce: held(V_BOUNCE, 55.0, 0.0, 100.0),
        drag: held(V_DRAG, 30.0, 0.0, 100.0),
        tip: held(V_TIP, 50.0, 0.0, 100.0),
        stretch: held(V_STRETCH, 0.0, 0.0, 100.0),
        wind_response: held(V_WIND_RESPONSE, 100.0, 0.0, 300.0),
    };
    let wind = Wind {
        strength: held(V_WIND, 20.0, 0.0, 100.0),
        direction: f64::from(value(V_WIND_DIRECTION, 0.0)),
        gusts: held(V_GUSTS, 50.0, 0.0, 100.0),
        turbulence: held(V_TURBULENCE, 35.0, 0.0, 100.0),
        speed: held(V_GUST_SPEED, 0.6, 0.02, 10.0),
        steady: held(V_STEADY, 30.0, 0.0, 100.0),
        seed: clamp(whole(V_WIND_SEED, 7), 0, 99999) as u32,
        delay: held(V_WIND_DELAY, 0.0, -60.0, 60.0),
        ..Wind::default()
    };
    let motion = Motion {
        distance: clamp(f64::from(value(V_DISTANCE, 30.0)), 0.0, 4000.0),
        speed: clamp(f64::from(value(V_SPEED, 0.5)), 0.0, 20.0),
        pin_delay: clamp(f64::from(value(V_PIN_DELAY, 0.12)), 0.0, 5.0),
        style: clamp(whole(V_STYLE, 0), 0, 3),
        direction: f64::from(value(V_DIRECTION, 0.0)),
        follow: clamp(f64::from(value(V_FOLLOW, 30.0)), 0.0, 100.0),
        random: clamp(f64::from(value(V_RANDOM, 30.0)), 0.0, 100.0),
        vary: clamp(f64::from(value(V_VARY, 35.0)), 0.0, 100.0),
        offset: clamp(f64::from(value(V_OFFSET, 0.0)), -3600.0, 3600.0),
        loop_seconds: clamp(f64::from(value(V_LOOP, 0.0)), 0.0, 3600.0),
        physics,
        wind,
        ..Motion::default()
    };
    Settings {
        motion,
        seed: clamp(whole(V_SEED, 0), 0, 99999) as u32,
        pin_count: clamp(whole(V_PIN_COUNT, 5), 2, 12),
        root: clamp(whole(V_ROOT, 0), 0, 3),
        hold: value(V_HOLD, 0.0) > 0.5,
    }
}
/// How much farther than Distance the follow-through can carry a pin: a
/// spring driven near its own pace swings wider than what drives it.
fn follow_gain(follow: f64) -> f64 {
    let a = clamp(follow, 0.0, 100.0) / 100.0;
    let zeta = 0.9 - 0.65 * a;
    if a <= 0.0 || zeta >= 0.7071 {
        1.0
    } else {
        1.0 / (2.0 * zeta * (1.0 - zeta * zeta).sqrt())
    }
}
/// One number for a layer's own randomness, the same at every size it is
/// drawn at: from how big the layer is (in its own pixels), and its Seed.
fn layer_seed(seed: u32, layer_w: f64, layer_h: f64) -> u32 {
    let cut = |v: f64| {
        // SAFETY: SSE2 is part of x86-64; (int64_t) as MSVC converts.
        unsafe { wavy_lanes::_mm_cvttsd_si64(wavy_lanes::_mm_set_sd(v)) }
    };
    let size = [cut((layer_w + 0.5078125).floor()), cut((layer_h + 0.5078125).floor())];
    let mut h = 0x9E3779B97F4A7C15u64;
    for b in size.iter().flat_map(|s| s.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(1099511628211);
    }
    ((h ^ (h >> 32)) as u32).wrapping_mul(2654435761).wrapping_add(seed.wrapping_mul(40503)).wrapping_add(1)
}

/// Whether Physics feels any wind at these values.
fn wind_blows(s: &Settings) -> bool {
    s.motion.wind.strength * s.motion.physics.wind_response > 1e-6
}
/// Whether, at these values, the effect leaves the picture as it is (its pins'
/// poses aside). Physics moves with the wind alone, Distance 0 or not.
fn rests_at(s: &Settings) -> bool {
    if s.hold {
        return true;
    }
    if s.motion.style == STYLE_PHYSICS {
        return s.motion.distance < 1e-6 && !wind_blows(s);
    }
    s.motion.distance < 1e-6
}
unsafe extern "C" fn sway_inert(v: *const f32, n: i32) -> i32 {
    i32::from(rests_at(&settings_of(values(v, n))))
}
unsafe extern "C" fn sway_varies(v: *const f32, n: i32) -> i32 {
    let s = settings_of(values(v, n));
    if s.hold {
        return 0;
    }
    let rocks = s.motion.distance >= 1e-6 && s.motion.speed > 1e-6;
    i32::from(rocks || (s.motion.style == STYLE_PHYSICS && wind_blows(&s)))
}
/// The farthest pin goes Distance each way; the picture past it a little
/// more, the irregular part and the follow-through more again.
fn reach_of(v: &[f32]) -> f64 {
    let s = settings_of(v);
    if s.hold || s.motion.distance < 1e-6 {
        return 0.0;
    }
    let random = 1.0 + 0.35 * s.motion.random / 100.0;
    let far = s.motion.distance * 1.25 * random * follow_gain(s.motion.follow) + 8.0;
    (far / 16.0).ceil() * 16.0
}
unsafe extern "C" fn sway_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    reach_of(values(v, n))
}

// ---- the picture, read on a grid -----------------------------------------------------
/// At most GRID_MOST cells along its longer side, each as full as the fullest
/// pixel in it, so a thin tip is not lost: what the mesh is made on and the
/// strand is found in.
struct Grid {
    w: i32,
    h: i32,
    /// Layer pixels to a cell.
    cell: f64,
    /// The box in cells: its last cells may reach a little past it.
    across: f64,
    down: f64,
    /// Coverage in every cell's fourth byte.
    alpha: Vec<u8>,
    /// Of what the mesh and the strand depend on.
    key: u64,
}
impl Grid {
    fn image(&self) -> Image<'_> {
        Image { width: self.w, height: self.h, rgba: &self.alpha }
    }
}
/// `pixels` rows `stride` bytes apart; `box_*` the layer's box in the
/// buffer's own pixels; `scale` buffer pixels to a layer pixel. Beyond the
/// buffer is clear.
fn read_grid(
    context: &Context,
    pixels: Pixels,
    width: i32,
    height: i32,
    box_x: f64,
    box_y: f64,
    box_w: f64,
    box_h: f64,
    scale: f64,
) -> Grid {
    let mut g = Grid { w: 0, h: 0, cell: 1.0, across: 0.0, down: 0.0, alpha: Vec::new(), key: 0 };
    let (layer_w, layer_h) = (box_w / scale, box_h / scale);
    if !(layer_w >= 1.0 && layer_h >= 1.0) || width <= 0 || height <= 0 {
        return g;
    }
    g.cell = max(1.0, max(layer_w, layer_h) / f64::from(GRID_MOST));
    g.w = clamp(trunc_f64_i32((layer_w / g.cell - 1e-6).ceil()), 1, GRID_MOST + 1);
    g.h = clamp(trunc_f64_i32((layer_h / g.cell - 1e-6).ceil()), 1, GRID_MOST + 1);
    g.across = layer_w / g.cell;
    g.down = layer_h / g.cell;
    g.alpha = vec![0u8; g.w as usize * g.h as usize * 4];
    let step = g.cell * scale; // buffer pixels to a cell
    // The pixels whose centres lie in a cell; the one nearest its middle when it holds none.
    let span = |origin: f64, index: i32, limit: i32| -> (i32, i32) {
        let low = origin + f64::from(index) * step;
        let high = low + step;
        let (mut from, mut to) = (trunc_f64_i32((low - 0.5).ceil()), trunc_f64_i32((high - 0.5).ceil()));
        if to <= from {
            from = trunc_f64_i32(((low + high) * 0.5).floor());
            to = from.wrapping_add(1);
        }
        (max(from, 0), min(to, limit))
    };
    let xs: Vec<(i32, i32)> = (0..g.w).map(|i| span(box_x, i, width)).collect();
    let (gw, xs) = (g.w as usize, &xs);
    let cells = Shared32(g.alpha.as_mut_ptr() as *mut f32);
    for_rows(context, g.h, #[inline(always)] |begin, end| {
        for j in begin..end {
            let (y0, y1) = span(box_y, j, height);
            for (i, &(x0, x1)) in xs.iter().enumerate() {
                let mut most = 0.0f32;
                for y in y0..y1 {
                    // SAFETY: row y is one of the buffer's (span holds it to
                    // the height), x0 to x1 inside it (and to the width).
                    unsafe {
                        let line = pixels.row_ptr(y) as *const f32;
                        for x in x0..x1 {
                            most = max(most, *line.add(x as usize * 4 + 3));
                        }
                    }
                }
                let at = (j as usize * gw + i) * 4 + 3;
                // SAFETY: row j of the grid is this worker's alone.
                unsafe { *(cells.at(0) as *mut u8).add(at) = clamp(lround_f64(f64::from(most) * 255.0), 0, 255) as u8 };
            }
        }
    });
    // What is made from it only asks whether a cell is over one mark or the other.
    let mut h = 1469598103934665603u64;
    let mut mix = |value: u64| h = (h ^ value).wrapping_mul(1099511628211);
    mix(g.w as u64);
    mix(g.h as u64);
    for cell in g.alpha.chunks_exact(4) {
        let a = i32::from(cell[3]);
        mix(if a > STRAND_ALPHA {
            2
        } else if a > PICTURE_ALPHA {
            1
        } else {
            0
        });
    }
    g.key = h;
    g
}

// ---- the pins the layer keeps -------------------------------------------------------
/// The bytes the layer keeps its pins in, or none.
fn pins_data(context: &Context) -> Option<&[u8]> {
    if context.data.is_null() {
        return None;
    }
    for i in 0..context.data_count.max(0) as usize {
        // SAFETY: the host's list of `data_count` entries, for the call.
        let data = unsafe { &*context.data.add(i) };
        if !data.id.is_null() && unsafe { CStr::from_ptr(data.id) } == c"pins" {
            if data.bytes.is_null() || data.size <= 0 {
                return Some(&[]);
            }
            // SAFETY: `size` bytes, the host's for the call.
            return Some(unsafe { std::slice::from_raw_parts(data.bytes, data.size as usize) });
        }
    }
    None
}
fn stored_pins(context: &Context) -> Vec<StoredPin> {
    pins_data(context).filter(|b| !b.is_empty()).and_then(pins::decode).unwrap_or_default()
}
fn hash_bytes(bytes: &[u8], basis: u64) -> u64 {
    bytes.iter().fold(basis, |h, &b| (h ^ u64::from(b)).wrapping_mul(1099511628211))
}

// ---- meshes and rigs, kept ----------------------------------------------------------
/// The last several meshes (by the picture's grid) and rigs (by that and
/// their pins): making them takes far longer than drawing a frame with them.
struct Kept<T> {
    entries: Vec<(u64, u64, u64, Arc<T>)>,
    clock: u64,
}
impl<T> Kept<T> {
    const MOST: usize = 96;
    const fn new() -> Kept<T> {
        Kept { entries: Vec::new(), clock: 0 }
    }
    fn find(&mut self, a: u64, b: u64) -> Option<Arc<T>> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.iter_mut().find(|e| e.0 == a && e.1 == b)?;
        entry.2 = clock;
        Some(entry.3.clone())
    }
    fn keep(&mut self, a: u64, b: u64, value: Arc<T>) {
        self.clock += 1;
        if let Some(entry) = self.entries.iter_mut().find(|e| e.0 == a && e.1 == b) {
            entry.2 = self.clock;
            return;
        }
        if self.entries.len() >= Self::MOST {
            let mut oldest = 0;
            for (i, e) in self.entries.iter().enumerate() {
                if e.2 < self.entries[oldest].2 {
                    oldest = i;
                }
            }
            self.entries.remove(oldest);
        }
        self.entries.push((a, b, self.clock, value));
    }
}
static MESHES: Mutex<Kept<Mesh>> = Mutex::new(Kept::new());
static RIGS: Mutex<Kept<Rig>> = Mutex::new(Kept::new());
fn lock<T>(kept: &Mutex<Kept<T>>) -> std::sync::MutexGuard<'_, Kept<T>> {
    kept.lock().unwrap_or_else(|e| e.into_inner())
}

fn mesh_for(grid: &Grid) -> Arc<Mesh> {
    if let Some(found) = lock(&MESHES).find(grid.key, 0) {
        return found;
    }
    let filled = grid.alpha.chunks_exact(4).filter(|c| i32::from(c[3]) > PICTURE_ALPHA).count();
    // A margin of about six layer pixels, two cells at least: the picture's
    // soft edge lies inside the mesh, not on its border.
    let settings = MeshSettings {
        alpha_threshold: PICTURE_ALPHA,
        padding: clamp(lround_f64(6.0 / grid.cell), 2, 6),
        spacing: clamp((max(filled, 1) as f64 / (0.4330127 * TRIANGLES)).sqrt(), 3.0, 400.0),
    };
    let image = grid.image();
    let mesh = Arc::new(if image.is_empty() { Mesh::default() } else { build_mesh(&image, &settings) });
    lock(&MESHES).keep(grid.key, 0, mesh.clone());
    mesh
}
/// The pins Sway finds for a picture that has none of its own, in cells of
/// the grid: down the middle of the strand from its root end, the first of
/// them holding and the rest one strand; and, where the root end is wide, two
/// more that hold near its corners.
fn found_pins(grid: &Grid, s: &Settings) -> Vec<Pin> {
    let image = grid.image();
    if image.is_empty() {
        return Vec::new();
    }
    let mut edge = Vec::new();
    let mut path = auto_strand_pins(&image, s.pin_count, s.root, STRAND_ALPHA, Some(&mut edge));
    // As much as the C++ face had room for.
    path.truncate(40);
    edge.truncate(2);
    if path.len() < 2 {
        return Vec::new();
    }
    let pin = |at: Vec2, strand: i32| Pin { at, strand, reserved: 0 };
    let mut pins = vec![pin(path[0], 0)];
    pins.extend(edge.iter().map(|&at| pin(at, 0)));
    pins.extend(path[1..].iter().map(|&at| pin(at, 1)));
    pins
}
/// The pins as the rig takes them, in cells of the grid: the layer's own, or
/// with none kept, the ones found in the picture.
fn rig_pins(grid: &Grid, stored: &[StoredPin], s: &Settings) -> Vec<Pin> {
    if !stored.is_empty() {
        // A pin is kept as a fraction of the box, which is not quite the grid.
        return stored
            .iter()
            .map(|p| Pin { at: Vec2 { x: f64::from(p.x) * grid.across, y: f64::from(p.y) * grid.down }, strand: i32::from(p.strand), reserved: 0 })
            .collect();
    }
    found_pins(grid, s)
}
/// A rig as the core's face made it: a mesh that does not hold together (an
/// island for every vertex, triangles of one island) is taken as none.
fn build_rig(mesh: &Mesh, pins: &[Pin]) -> Rig {
    let n = mesh.rest.len();
    let whole = mesh.island.len() == n
        && mesh.island_count >= 0
        && mesh.island.iter().all(|&i| i >= 0 && i < mesh.island_count)
        && mesh.tris.iter().all(|t| {
            t.iter().all(|&v| v >= 0 && (v as usize) < n)
                && mesh.island[t[0] as usize] == mesh.island[t[1] as usize]
                && mesh.island[t[0] as usize] == mesh.island[t[2] as usize]
        });
    let mesh = if whole {
        Mesh { spacing: 0.0, ..mesh.clone() }
    } else {
        Mesh::default()
    };
    Rig::build(mesh, pins)
}
fn rig_for(grid: &Grid, context: &Context, s: &Settings) -> Arc<Rig> {
    let stored = stored_pins(context);
    let key = if !stored.is_empty() {
        // The pins alone: their puppet keys pose the rig, they do not make another.
        let bytes = pins_data(context).unwrap_or(&[]);
        let length = if bytes.is_empty() { 0 } else { pins::pins_byte_length(bytes).max(0) as usize };
        hash_bytes(&bytes[..length.min(bytes.len())], 1469598103934665603)
    } else {
        let found = [s.pin_count.to_le_bytes(), s.root.to_le_bytes()].concat();
        hash_bytes(&found, 0x5357415955)
    };
    if let Some(found) = lock(&RIGS).find(grid.key, key) {
        return found;
    }
    let rig = Arc::new(build_rig(&mesh_for(grid), &rig_pins(grid, &stored, s)));
    lock(&RIGS).keep(grid.key, key, rig.clone());
    rig
}

// ---- drawing the mesh ----------------------------------------------------------------
/// Every triangle of the mesh drawn where it has moved to, filled with the
/// picture from where it rests.
struct Triangle {
    /// The rows it can touch, bottom not included.
    top: i32,
    bottom: i32,
    /// A pixel centre (x, y) is inside where edge[i] . (x, y, 1) >= 0 for all three.
    edge: [[f64; 3]; 3],
    /// Where in the picture that centre's colour comes from.
    sx: [f64; 3],
    sy: [f64; 3],
}
fn place_triangles(mesh: &Mesh, moved: &[Vec2], origin_x: f64, origin_y: f64, per_cell: f64, height: i32) -> Vec<Triangle> {
    let at = |p: Vec2| Vec2 { x: origin_x + p.x * per_cell, y: origin_y + p.y * per_cell };
    let mut placed = Vec::with_capacity(mesh.tris.len());
    for t in &mesh.tris {
        let d = [at(moved[t[0] as usize]), at(moved[t[1] as usize]), at(moved[t[2] as usize])];
        let r = [at(mesh.rest[t[0] as usize]), at(mesh.rest[t[1] as usize]), at(mesh.rest[t[2] as usize])];
        let area = cross(d[1] - d[0], d[2] - d[0]);
        if !(area.abs() > 1e-9) {
            continue; // squashed flat: nothing of it shows
        }
        let low = min(min(d[0].y, d[1].y), d[2].y);
        let high = max(max(d[0].y, d[1].y), d[2].y);
        let top = max(0, trunc_f64_i32((low - 0.5 - 1e-4).ceil()));
        let bottom = min(height, trunc_f64_i32((high - 0.5 + 1e-4).floor()).wrapping_add(1));
        if bottom <= top {
            continue;
        }
        let turn = if area > 0.0 { 1.0 } else { -1.0 };
        let mut edge = [[0.0f64; 3]; 3];
        for (e, side) in edge.iter_mut().enumerate() {
            let (a, b) = (d[e], d[(e + 1) % 3]);
            let len = max(1e-12, length(b - a));
            // How far inside the edge a point is, in pixels.
            side[0] = -turn * (b.y - a.y) / len;
            side[1] = turn * (b.x - a.x) / len;
            side[2] = -(side[0] * a.x + side[1] * a.y);
        }
        // The picture's place for a point of the moved triangle: the one
        // straight map that carries its three corners back to where they rest.
        let (u, w, ru, rw) = (d[1] - d[0], d[2] - d[0], r[1] - r[0], r[2] - r[0]);
        let m00 = (ru.x * w.y - rw.x * u.y) / area;
        let m01 = (rw.x * u.x - ru.x * w.x) / area;
        let m10 = (ru.y * w.y - rw.y * u.y) / area;
        let m11 = (rw.y * u.x - ru.y * w.x) / area;
        placed.push(Triangle {
            top,
            bottom,
            edge,
            sx: [m00, m01, r[0].x - m00 * d[0].x - m01 * d[0].y],
            sy: [m10, m11, r[0].y - m10 * d[0].x - m11 * d[0].y],
        });
    }
    placed
}
/// floorf, to the bit, without a call into the library: what has no fraction
/// (whole numbers, -0, the infinities, all from 2^23 on) and what is no
/// number come back as they are; the rest is cut toward nought by the
/// processor and taken one lower below nought.
#[inline(always)]
fn floor_f32(v: f32) -> f32 {
    if !(v.abs() < 8388608.0) {
        return v;
    }
    let cut = trunc_i32(v) as f32;
    if cut == v {
        v
    } else if cut > v {
        cut - 1.0
    } else {
        cut
    }
}
fn draw_triangles(rows: Pixels, width: i32, height: i32, source: &[f32], triangles: &[Triangle], context: &Context) {
    let w = width as usize;
    let texel = |x: i32, y: i32, c: usize| -> f32 {
        if x < 0 || y < 0 || x >= width || y >= height {
            return 0.0;
        }
        source[(y as usize * w + x as usize) * 4 + c]
    };
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            unsafe { rows.floats(y, w * 4) }.fill(0.0);
        }
        for tri in triangles {
            let (from, to) = (max(tri.top, begin), min(tri.bottom, end));
            for y in from..to {
                let cy = f64::from(y) + 0.5;
                // The stretch of this row inside all three edges.
                let (mut low, mut high) = (-1e30f64, 1e30f64);
                let mut none = false;
                for e in &tri.edge {
                    if none {
                        break;
                    }
                    let (a, rest) = (e[0], e[1] * cy + e[2] + 1e-4);
                    if a > 1e-12 {
                        low = max(low, -rest / a);
                    } else if a < -1e-12 {
                        high = min(high, -rest / a);
                    } else if rest < 0.0 {
                        none = true;
                    }
                }
                if none || high < low {
                    continue;
                }
                let first = clamp((low - 0.5).ceil(), 0.0, f64::from(width)) as i32;
                let last = clamp((high - 0.5).floor(), -1.0, f64::from(width) - 1.0) as i32;
                // SAFETY: row y of the host's picture, this worker's alone.
                let dest = unsafe { rows.floats(y, w * 4) };
                for x in first..=last {
                    let cx = f64::from(x) + 0.5;
                    let px = (tri.sx[0] * cx + tri.sx[1] * cy + tri.sx[2] - 0.5) as f32;
                    let py = (tri.sy[0] * cx + tri.sy[1] * cy + tri.sy[2] - 0.5) as f32;
                    let (x0, y0) = (trunc_i32(floor_f32(px)), trunc_i32(floor_f32(py)));
                    let (fx, fy) = (px - x0 as f32, py - y0 as f32);
                    let d = &mut dest[x as usize * 4..x as usize * 4 + 4];
                    let (x1, y1) = (x0.wrapping_add(1), y0.wrapping_add(1));
                    if x0 >= 0 && y0 >= 0 && x1 < width && y1 < height {
                        let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
                        // SAFETY: the pixel, the one beside it and the two below
                        // are inside the copy (just tested); SSE is part of
                        // x86-64. The four channels at once, each summed in the
                        // C++'s order.
                        unsafe {
                            use wavy_lanes::*;
                            let r0 = source.as_ptr().add((y0 as usize * w + x0 as usize) * 4);
                            let r1 = r0.add(w * 4);
                            let sum = _mm_add_ps(
                                _mm_add_ps(
                                    _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(r0), _mm_set1_ps(w00)), _mm_mul_ps(_mm_loadu_ps(r0.add(4)), _mm_set1_ps(w10))),
                                    _mm_mul_ps(_mm_loadu_ps(r1), _mm_set1_ps(w01)),
                                ),
                                _mm_mul_ps(_mm_loadu_ps(r1.add(4)), _mm_set1_ps(w11)),
                            );
                            _mm_storeu_ps(d.as_mut_ptr(), sum);
                        }
                    } else {
                        for c in 0..4 {
                            d[c] = (texel(x0, y0, c) * (1.0 - fx) + texel(x1, y0, c) * fx) * (1.0 - fy)
                                + (texel(x0, y1, c) * (1.0 - fx) + texel(x1, y1, c) * fx) * fy;
                        }
                    }
                }
            }
        }
    });
}

// ---- the effect ---------------------------------------------------------------------
// ---- how far Physics carries the picture ---------------------------------------------
/// A chain can swing anywhere round its root, so its reach is not Distance:
/// the chains are run for a while (a loop's one round) and the farthest any
/// pin goes is taken, with room to spare -- never more than a strand could
/// reach turned right round. Kept, as the host asks often and it takes a
/// moment to work out. `pins` are in layer pixels; the box is the layer's size.
fn physics_reach(s: &Settings, pins: &[Pin], box_w: f64, box_h: f64) -> f64 {
    if pins.len() < 2 {
        return 0.0;
    }
    let mut key = 0x5048595349435321u64;
    for p in pins {
        key = hash_bytes(&p.at.x.to_le_bytes(), key);
        key = hash_bytes(&p.at.y.to_le_bytes(), key);
        key = hash_bytes(&p.strand.to_le_bytes(), key);
    }
    let m = &s.motion;
    for value in [
        m.distance, m.speed, m.random, m.loop_seconds, m.physics.stiffness, m.physics.bounce, m.physics.drag, m.physics.tip,
        m.physics.stretch, m.physics.wind_response, m.wind.strength, m.wind.direction, m.wind.gusts, m.wind.turbulence, m.wind.speed,
        m.wind.steady, f64::from(m.wind.seed), m.wind.delay, box_w, box_h,
    ] {
        key = hash_bytes(&value.to_le_bytes(), key);
    }
    static REACHES: Mutex<Kept<f64>> = Mutex::new(Kept::new());
    if let Some(found) = lock(&REACHES).find(key, 0) {
        return *found;
    }
    let strands = Strands::build(pins);
    let mut far = 0.0f64;
    if strands.swaying() > 0 {
        let mut motion = *m;
        motion.seed = layer_seed(s.seed, box_w, box_h);
        let span = if motion.loop_seconds > 0.0 { motion.loop_seconds } else { 20.0 };
        let samples = 400;
        let mut now = Vec::new();
        for i in 0..=samples {
            strands.pins_at(&motion, span * f64::from(i) / f64::from(samples), &mut now);
            for (n, p) in now.iter().zip(pins) {
                if n.x.is_finite() && n.y.is_finite() {
                    far = max(far, length(*n - p.at));
                }
            }
        }
        // Turned right round, a strand's tip is twice its length from where it was.
        let (mut left, mut top, mut right, mut bottom) = (1e300f64, 1e300f64, -1e300f64, -1e300f64);
        for p in pins {
            (left, right) = (min(left, p.at.x), max(right, p.at.x));
            (top, bottom) = (min(top, p.at.y), max(bottom, p.at.y));
        }
        let most = 2.0 * hypot(right - left, bottom - top);
        far = min(far * 1.4 + 8.0, most + 8.0);
    }
    let reach = (max(0.0, far) / 16.0).ceil() * 16.0;
    lock(&REACHES).keep(key, 0, Arc::new(reach));
    reach
}
/// The pins a layer without pins of its own gets from its picture, as near as
/// can be told without it: down the middle from the root side.
fn pins_like_found(s: &Settings, box_w: f64, box_h: f64) -> Vec<Pin> {
    let count = max(2, s.pin_count);
    (0..count)
        .map(|i| {
            let t = f64::from(i) / f64::from(count - 1);
            let (x, y) = match s.root {
                1 => (box_w * 0.5, box_h * (1.0 - t)),
                2 => (box_w * t, box_h * 0.5),
                3 => (box_w * (1.0 - t), box_h * 0.5),
                _ => (box_w * 0.5, box_h * t),
            };
            Pin { at: Vec2 { x, y }, strand: i32::from(i != 0), reserved: 0 }
        })
        .collect()
}

/// As far as Sway carries the picture, and farther by the farthest a pin is
/// posed (its puppet keys), so a part dragged out of the box is not cut off.
unsafe extern "C" fn sway_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let mut reach = reach_of(values(v, n));
    let Some(context) = Context::read(context) else { return reach };
    let s = settings_of(values(v, n));
    if s.motion.style == STYLE_PHYSICS && !s.hold && context.box_width > 0.0 && context.box_height > 0.0 {
        let mut pins: Vec<Pin> = stored_pins(&context)
            .iter()
            .map(|p| Pin { at: Vec2 { x: f64::from(p.x) * context.box_width, y: f64::from(p.y) * context.box_height }, strand: i32::from(p.strand), reserved: 0 })
            .collect();
        if pins.is_empty() {
            pins = pins_like_found(&s, context.box_width, context.box_height);
        }
        reach = physics_reach(&s, &pins, context.box_width, context.box_height);
    }
    let mut far = 0.0f64;
    for p in stored_pins(&context) {
        for key in &p.keys {
            far = max(far, hypot(f64::from(key.dx) * context.box_width, f64::from(key.dy) * context.box_height));
        }
    }
    if far <= 0.0 {
        return reach;
    }
    ((reach + far * 1.15 + 8.0) / 16.0).ceil() * 16.0
}
extern "C" {
    // The C library's own, as the C++ called it.
    #[link_name = "hypot"]
    fn hypot_c(x: f64, y: f64) -> f64;
}
fn hypot(x: f64, y: f64) -> f64 {
    // SAFETY: a pure function of two numbers.
    unsafe { hypot_c(x, y) }
}

unsafe extern "C" fn sway_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let s = settings_of(values(v, n));
    if width <= 0 || height <= 0 {
        return 0;
    }
    // It sways, and it is posed: the pins' puppet keys move them as After
    // Effects' Puppet Pin tool does, Hold Still or not. Under Physics a posed
    // root swings its strand even with no Distance and no wind.
    let physics = s.motion.style == STYLE_PHYSICS;
    let stored = stored_pins(&context);
    let keyed = stored.iter().any(|p| !p.keys.is_empty());
    let sway_on = !s.hold && (!rests_at(&s) || (physics && keyed));
    if !sway_on && !keyed {
        return 0;
    }
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    // The box lies in the whole raster; the pixels handed over may be a part of it.
    let place = raster_place(&context, width, height);
    let (box_x, box_y) = (context.box_x - f64::from(place.x), context.box_y - f64::from(place.y));
    if !(context.box_width >= 2.0 && context.box_height >= 2.0) {
        return 0;
    }
    if pixels.is_null() {
        return 0; // no picture: no grid, as the C++ read it
    }
    let rows = Pixels::new(pixels, stride);
    let grid = read_grid(&context, rows, width, height, box_x, box_y, context.box_width, context.box_height, scale);
    if grid.w <= 0 {
        return 0;
    }
    let rig = rig_for(&grid, &context, &s);
    if !rig.usable() {
        return 0;
    }
    // Each pin's pose at this moment, in the rig's cells; and, for Physics,
    // every pose over time, which carries the strands' roots.
    let mut offsets = Vec::new();
    let mut poses = Poses::default();
    if keyed {
        offsets = stored
            .iter()
            .map(|p| match pins::offset_at(&p.keys, context.seconds) {
                Some((dx, dy)) => Vec2 { x: f64::from(dx) * grid.across, y: f64::from(dy) * grid.down },
                None => Vec2::default(),
            })
            .collect();
        if physics {
            poses.pins = stored
                .iter()
                .map(|p| {
                    p.keys
                        .iter()
                        .map(|k| PoseKey {
                            seconds: f64::from(k.seconds),
                            offset: Vec2 { x: f64::from(k.dx) * grid.across, y: f64::from(k.dy) * grid.down },
                            hold: k.flags & 1 != 0,
                        })
                        .collect()
                })
                .collect();
        }
    }
    if !(sway_on && rig.moves()) && !keyed {
        return 0; // nothing moves: the picture as it is
    }
    let mut motion = s.motion;
    motion.distance /= grid.cell; // the rig is in cells
    motion.seed = layer_seed(s.seed, context.box_width / scale, context.box_height / scale);
    let mut moved = Vec::new();
    if !rig.pose(&motion, context.seconds, &offsets, sway_on, &mut moved, Some(&poses).filter(|_| physics && keyed)) {
        return 0;
    }
    if moved.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return 0;
    }
    let triangles = place_triangles(rig.mesh(), &moved, box_x, box_y, grid.cell * scale, height);
    let line = width as usize * 4;
    let mut kept = Scratch::new(line * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture and of the copy, this worker's alone.
            std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * line), line);
        }
    });
    draw_triangles(rows, width, height, kept.as_slice(), &triangles, &context);
    0
}

/// Auto Pins: the pins the effect would find by itself, written down as the
/// layer's own so they show in the viewer and can be moved. Remove Pins: back
/// to finding them by itself.
unsafe extern "C" fn sway_pressed(button: *const c_char, press: *const Press) -> i32 {
    if button.is_null() || press.is_null() {
        return 1;
    }
    let press = &*press;
    let Some(set_data) = press.set_data else { return 1 };
    let say = |text: &CStr| {
        if let Some(message) = press.message {
            message(press.host, text.as_ptr());
        }
    };
    let button = CStr::from_ptr(button);
    if button == c"removePins" {
        set_data(press.host, c"pins".as_ptr(), std::ptr::null(), 0);
        say(c"Pins removed: Sway finds the strand by itself again.");
        return 0;
    }
    if button != c"placePins" {
        return 1;
    }
    if press.picture.is_null() || press.picture_width < 2 || press.picture_height < 2 {
        say(c"No picture to put pins on. Put the playhead where the layer is showing, then press Auto Pins again.");
        return 1;
    }
    let s = settings_of(values(press.values, press.value_count));
    let context = Context::read(press.context).unwrap_or_else(|| std::mem::zeroed());
    let rows = Pixels::new(press.picture as *mut c_void, press.picture_stride);
    let (pw, ph) = (press.picture_width, press.picture_height);
    let grid = read_grid(&context, rows, pw, ph, 0.0, 0.0, f64::from(pw), f64::from(ph), 1.0);
    let found = if grid.w > 0 { found_pins(&grid, &s) } else { Vec::new() };
    if found.len() < 2 {
        say(c"Nothing found in the picture to put pins on.");
        return 1;
    }
    let mut stored = Vec::with_capacity(found.len());
    let mut swaying = 0;
    for one in &found {
        stored.push(StoredPin {
            x: clamp(one.at.x / grid.across, 0.0, 1.0) as f32,
            y: clamp(one.at.y / grid.down, 0.0, 1.0) as f32,
            strand: one.strand as u16,
            ..StoredPin::default()
        });
        swaying += i32::from(one.strand > 0);
    }
    let bytes = pins::encode(&stored);
    set_data(press.host, c"pins".as_ptr(), bytes.as_ptr(), bytes.len() as i32);
    let text = format!(
        "{} pins put on: the ones at the root hold, the {} down the middle sway. Move them with the Pin tool.",
        stored.len(),
        swaying
    );
    let mut said = text.into_bytes();
    said.truncate(159);
    said.push(0);
    say(CStr::from_bytes_until_nul(&said).unwrap_or(c""));
    0
}
/// A line about the layer's pins, under the effect's name.
unsafe extern "C" fn sway_describe(context: *const Context, text: *mut c_char, capacity: i32) -> i32 {
    if text.is_null() || capacity <= 0 {
        return 0;
    }
    let pins = match Context::read(context) {
        Some(context) => stored_pins(&context),
        None => Vec::new(),
    };
    let line = if pins.is_empty() {
        String::from(concat!(
            "No pins of its own: Sway finds the strand and sways it. ",
            "Put your own with the Pin tool, or press Auto Pins in the Sway panel."
        ))
    } else {
        let swaying = pins.iter().filter(|p| p.strand > 0).count();
        let posed = pins.iter().filter(|p| !p.keys.is_empty()).count();
        format!(
            "{} pin{}, {} in a strand that sways, {} posed. Pin tool: click to add, drag a pin to pose it (a key at this time, as After Effects' Puppet Pin tool); Apply Sway in the Sway panel makes the chosen pins sway.",
            pins.len(),
            if pins.len() == 1 { "" } else { "s" },
            swaying,
            posed
        )
    };
    // As snprintf writes it: as much as there is room for, ended; the length
    // it would have been, held to the room.
    let bytes = line.as_bytes();
    let written = bytes.len().min(capacity as usize - 1);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), text as *mut u8, written);
    *text.add(written) = 0;
    clamp(bytes.len() as i64, 0, i64::from(capacity) - 1) as i32
}

const fn still(mut p: Parameter) -> Parameter {
    p.flags |= WFX_PARAM_STILL;
    p
}
/// What the layer keeps for the effect, set by its buttons and the Pin tool:
/// no value, no unit.
const fn data(id: &'static CStr, label: &'static CStr) -> Parameter {
    let mut p = number(id, label, 0.0, 0.0, 0.0, 0.0, None, None);
    p.kind = WFX_DATA;
    p.flags = WFX_PARAM_STILL;
    p
}
const fn button(id: &'static CStr, label: &'static CStr) -> Parameter {
    let mut p = data(id, label);
    p.kind = WFX_BUTTON;
    p
}
static SWAY_PARAMETERS: Shared<[Parameter; 39]> = Shared([
    data(c"pins", c"Pins"),
    number(c"distance", c"Distance", 0.0, 2000.0, 30.0, 1.0, Some(c" px"), None),
    still(number(c"speed", c"Speed", 0.0, 10.0, 0.5, 0.05, Some(c" /s"), None)),
    still(number(c"pinDelay", c"Pin Delay", 0.0, 2.0, 0.12, 0.01, Some(c" s"), None)),
    choice(c"style", c"Style", c"Swing\nSlide\nFloat\nPhysics", 4, 0),
    angle(c"direction", c"Direction", 0.0, None),
    group(c"Feel", false),
    number(c"follow", c"Follow-through", 0.0, 100.0, 30.0, 1.0, None, None),
    number(c"random", c"Randomness", 0.0, 100.0, 30.0, 1.0, None, None),
    still(number(c"vary", c"Vary Timing", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None)),
    still(number(c"offset", c"Offset", -60.0, 60.0, 0.0, 0.01, Some(c" s"), None)),
    still(number(c"seed", c"Seed", 0.0, 9999.0, 0.0, 1.0, None, None)),
    group_end(),
    group(c"Find Pins", false),
    still(number(c"pinCount", c"Pins", 2.0, 12.0, 5.0, 1.0, None, None)),
    still(choice(c"root", c"Root At", c"Top\nBottom\nLeft\nRight", 4, 0)),
    button(c"placePins", c"Auto Pins"),
    button(c"removePins", c"Remove Pins"),
    group_end(),
    still(number(c"loop", c"Loop Every", 0.0, 600.0, 0.0, 0.1, Some(c" s"), None)),
    toggle(c"hold", c"Hold Still", false, None),
    group(c"Physics", false),
    still(number(c"stiffness", c"Stiffness", 0.0, 100.0, 45.0, 1.0, None, None)),
    still(number(c"bounce", c"Bounce", 0.0, 100.0, 55.0, 1.0, None, None)),
    still(number(c"drag", c"Drag", 0.0, 100.0, 30.0, 1.0, None, None)),
    still(number(c"tip", c"Softer Tip", 0.0, 100.0, 50.0, 1.0, None, None)),
    still(number(c"stretch", c"Stretch", 0.0, 100.0, 0.0, 1.0, None, None)),
    still(number(c"windResponse", c"Wind Response", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None)),
    group_end(),
    group(c"Wind", false),
    still(number(c"wind", c"Wind", 0.0, 100.0, 20.0, 1.0, None, None)),
    still(angle(c"windDirection", c"Wind Direction", 0.0, None)),
    still(number(c"gusts", c"Gusts", 0.0, 100.0, 50.0, 1.0, None, None)),
    still(number(c"turbulence", c"Turbulence", 0.0, 100.0, 35.0, 1.0, None, None)),
    still(number(c"gustSpeed", c"Gust Speed", 0.05, 5.0, 0.6, 0.05, Some(c" /s"), None)),
    still(number(c"steady", c"Steady", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None)),
    still(number(c"windSeed", c"Wind Seed", 0.0, 9999.0, 7.0, 1.0, None, None)),
    still(number(c"windDelay", c"Gust Delay", -10.0, 10.0, 0.0, 0.01, Some(c" s"), None)),
    group_end(),
]);
static SWAY_HELP: Shared<[*const c_char; 39]> = Shared([
    c"The pins put on this layer with the Pin tool in the viewer".as_ptr(),
    c"How far the tip of a strand goes each way, in layer pixels".as_ptr(),
    c"How many swings a second".as_ptr(),
    c"How long each next pin starts after the one before it: the wave that runs down the strand".as_ptr(),
    c"Swing turns around the root; Slide goes back and forth; Float draws a figure of eight; Physics makes each strand a chain that is simulated: its root rocks as Swing does, the rest lags, whips and settles, and the Wind blows it".as_ptr(),
    c"Which way Slide and Float go: 0 is left and right, 90 up and down".as_ptr(),
    std::ptr::null(),
    c"Springy lag and overshoot behind the swing".as_ptr(),
    c"Irregular, like wind, instead of an even swing".as_ptr(),
    c"How far this layer's swing starts from other layers' that have the same settings".as_ptr(),
    c"Starts the whole motion later or earlier".as_ptr(),
    c"Another roll of the irregular part".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many pins Sway puts down the strand when the layer has none of its own".as_ptr(),
    c"Which end of the picture stays still".as_ptr(),
    c"Writes the pins Sway finds onto the layer, to see and move them with the Pin tool".as_ptr(),
    c"Takes the layer's own pins away: Sway finds the strand by itself again".as_ptr(),
    std::ptr::null(),
    c"Repeats the motion exactly every so many seconds, for a loop (0 is no loop)".as_ptr(),
    c"Stops the motion and shows the picture at rest".as_ptr(),
    c"How the chain moves under Physics".as_ptr(),
    c"How firmly it springs back to its drawn shape: low floats, high springs".as_ptr(),
    c"How much it overshoots and wobbles before it settles".as_ptr(),
    c"Air resistance: more drag, more lag and a softer follow-through".as_ptr(),
    c"Makes the tip softer than the root, so it whips".as_ptr(),
    c"Lets segments stretch a little (jelly, ribbons)".as_ptr(),
    c"How strongly the Wind moves this layer: light hair more, a stiff tail less".as_ptr(),
    std::ptr::null(),
    c"The wind blowing through the picture (Physics only). Copy Wind in the Sway panel gives it to other layers, so one wind blows through them all".as_ptr(),
    c"How hard it blows".as_ptr(),
    c"Which way it blows: 0 to the right, 90 down, -90 up, 180 to the left".as_ptr(),
    c"An even breeze at 0; calm moments and sudden gusts at 100".as_ptr(),
    c"Sideways flutter, strongest at the tips".as_ptr(),
    c"How quickly gusts come and go".as_ptr(),
    c"The share of the wind that blows all the time".as_ptr(),
    c"Which gusts: layers with the same Wind Seed are blown by the same gusts at the same moments".as_ptr(),
    c"How much later the gusts reach this layer. Copy Wind sets it from where each layer is in the Main, so a gust sweeps through them from the side the wind comes from".as_ptr(),
    std::ptr::null(),
]);
/// Physics and its Wind show only under Physics; what Physics does not use is
/// greyed out there (the chain lags and follows through by itself).
unsafe extern "C" fn sway_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    let Some(p) = usize::try_from(parameter).ok().and_then(|i| SWAY_PARAMETERS.0.get(i)) else { return 0 };
    let physics = settings_of(values(v, n)).motion.style == STYLE_PHYSICS;
    // SAFETY: the parameters' own names, 'static.
    let named = |text: *const c_char, what: &CStr| !text.is_null() && unsafe { CStr::from_ptr(text) } == what;
    if p.kind == WFX_GROUP && (named(p.label, c"Physics") || named(p.label, c"Wind")) {
        return if physics { 0 } else { WFX_CONTROL_HIDDEN };
    }
    if physics && (named(p.id, c"pinDelay") || named(p.id, c"direction") || named(p.id, c"follow")) {
        return WFX_CONTROL_DIMMED;
    }
    0
}
static EFFECTS: Shared<[Effect; 1]> = Shared(wavy_sdk::going_by_the_box([Effect {
    process: Some(sway_process),
    inert: Some(sway_inert),
    varies: Some(sway_varies),
    reach: Some(sway_reach),
    reach_with_data: Some(sway_reach_with_data),
    pressed: Some(sway_pressed),
    describe: Some(sway_describe),
    help: SWAY_HELP.0.as_ptr(),
    control_state: Some(sway_control_state),
    ..Effect::new(c"Sway", c"Sway", c"Noise & Distort", 4, WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER, &SWAY_PARAMETERS.0)
}]));

export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strand_sways_by_itself() {
        // A vertical bar on a clear picture: the strand found, rooted at the top.
        let (w, h) = (48, 96);
        let mut picture = vec![0.0f32; w * h * 4];
        for y in 4..92 {
            for x in 20..28 {
                picture[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[0.5, 0.4, 0.3, 1.0]);
            }
        }
        let mut context: Context = unsafe { std::mem::zeroed() };
        context.struct_size = std::mem::size_of::<Context>() as u32;
        context.depth = 32;
        context.scale = 1.0;
        context.seconds = 0.4;
        context.box_width = w as f64;
        context.box_height = h as f64;
        let before = picture.clone();
        let e = unsafe { &*wfxEffectAt(0) };
        let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, std::ptr::null(), 0, &context) };
        assert_eq!(said, 0);
        assert!(picture.iter().all(|v| v.is_finite()));
        assert_ne!(picture, before, "the strand moved");
        let mut text = [0 as c_char; 64];
        let length = unsafe { (e.describe.unwrap())(&context, text.as_mut_ptr(), 64) };
        assert_eq!(length, 63);
        assert_eq!(unsafe { CStr::from_ptr(text.as_ptr()) }.to_bytes().len(), 63);
    }

    /// Physics and its Wind: the values after all Sway had before, the groups
    /// shown only under Physics, a strand bent downwind, room asked for it.
    #[test]
    fn physics_in_a_wind() {
        let valued: Vec<&CStr> = SWAY_PARAMETERS
            .0
            .iter()
            .filter(|p| !matches!(p.kind, WFX_DATA | WFX_BUTTON | WFX_GROUP | wavy_sdk::WFX_GROUP_END))
            .map(|p| unsafe { CStr::from_ptr(p.id) })
            .collect();
        assert_eq!(valued.len(), V_WIND_DELAY + 1);
        assert_eq!((valued[V_HOLD], valued[V_STIFFNESS], valued[V_WIND_SEED]), (c"hold", c"stiffness", c"windSeed"));
        let values = |style: f32, distance: f32, wind: f32| {
            vec![
                distance, 0.5, 0.12, style, 0.0, 30.0, 30.0, 35.0, 0.0, 0.0, 5.0, 0.0, 0.0, 0.0, 45.0, 55.0, 30.0, 50.0, 0.0, 100.0, wind, 0.0,
                0.0, 0.0, 0.6, 100.0, 7.0, 0.0,
            ]
        };
        let (swing, physics) = (values(0.0, 30.0, 20.0), values(3.0, 0.0, 70.0));
        let state = |v: &[f32], i: usize| unsafe { sway_control_state(v.as_ptr(), v.len() as i32, i as i32) };
        let at = |id: &CStr, label: &CStr| SWAY_PARAMETERS.0.iter().position(|p| (!p.id.is_null() && unsafe { CStr::from_ptr(p.id) } == id) || (p.kind == WFX_GROUP && unsafe { CStr::from_ptr(p.label) } == label)).unwrap();
        let (stiffness, wind, delay) = (at(c"", c"Physics"), at(c"", c"Wind"), at(c"pinDelay", c""));
        assert_eq!((state(&swing, stiffness), state(&swing, wind), state(&swing, delay)), (WFX_CONTROL_HIDDEN, WFX_CONTROL_HIDDEN, 0));
        assert_eq!((state(&physics, stiffness), state(&physics, wind), state(&physics, delay)), (0, 0, WFX_CONTROL_DIMMED));
        // Still without wind or Distance; any wind moves it.
        let e = unsafe { &*wfxEffectAt(0) };
        let inert = |v: &[f32]| unsafe { (e.inert.unwrap())(v.as_ptr(), v.len() as i32) };
        assert_eq!((inert(&values(3.0, 0.0, 0.0)), inert(&physics)), (1, 0));

        // A bar hanging from the top, a steady wind to the right: its tip goes right.
        let (w, h) = (64usize, 96usize);
        let mut picture = vec![0.0f32; w * h * 4];
        for y in 4..92 {
            for x in 28..36 {
                picture[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[0.5, 0.4, 0.3, 1.0]);
            }
        }
        let tip = |p: &[f32]| {
            let (mut mass, mut x) = (0.0, 0.0);
            for row in 70..96 {
                for col in 0..w {
                    let a = f64::from(p[(row * w + col) * 4 + 3]);
                    mass += a;
                    x += a * col as f64;
                }
            }
            x / mass
        };
        let mut context: Context = unsafe { std::mem::zeroed() };
        context.struct_size = std::mem::size_of::<Context>() as u32;
        context.depth = 32;
        context.scale = 1.0;
        context.seconds = 4.0;
        context.box_width = w as f64;
        context.box_height = h as f64;
        let before = tip(&picture);
        let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, physics.as_ptr(), physics.len() as i32, &context) };
        assert_eq!(said, 0);
        assert!(tip(&picture) - before > 3.0, "{} {before}", tip(&picture));
        // Room asked for: the chain can go farther than Distance says.
        let reach = unsafe { (e.reach_with_data.unwrap())(physics.as_ptr(), physics.len() as i32, 1.0, &context) };
        assert!(reach >= 16.0, "{reach}");
    }

    #[test]
    fn floor_is_the_librarys_to_the_bit() {
        let mut s = 0x9e3779b97f4a7c15u64;
        let mut values = vec![0.0f32, -0.0, 0.5, -0.5, 1.0, -1.0, 8388607.5, -8388607.5, 8388608.0, f32::INFINITY, f32::NEG_INFINITY, 1e-45, -1e-45];
        for k in 0..400_000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            values.push(if k % 2 == 0 { f32::from_bits(s as u32) } else { ((s >> 11) as f64 / (1u64 << 53) as f64 * 4000.0 - 2000.0) as f32 });
        }
        for v in values {
            let (ours, library) = (floor_f32(v), v.floor());
            assert!(ours.to_bits() == library.to_bits() || (ours.is_nan() && library.is_nan()), "{v:e}");
        }
    }
}
