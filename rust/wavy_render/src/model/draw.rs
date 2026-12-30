//! drawModelLayer and modelShadowCaster (model3d.cpp): a model's triangles
//! seen through the camera, the nearer covering the farther, lit by the
//! Main's lamps or by a light of its own, drawn in strips on every core; and
//! how near a lamp its surfaces stand, for the shadows it throws.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use rayon::prelude::*;
use tiny_skia::Pixmap;
use wavy_core::lights::{self as core, Lighting};
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;
use wavy_core::project::slot;

use super::math::{map3, v3, Mat4, V3};
use super::{
    fit, model_mesh, outline_colour, part_index, part_matte, parts_shown, pose, rim_colour, rim_power, setting, text_setting, tint, Material, Mesh,
    Picture, Triangle,
};
use crate::fog::DepthFog;
use crate::lights::SceneLighting;
use crate::share;

// ---- Matcaps -------------------------------------------------------------------

/// The built-in matcaps.
pub const MATCAP_LOOKS: [&str; 5] = ["clay", "chrome", "gold", "pearl", "toon"];

/// A built-in matcap: a ball 256 across, lit its own way from up and to the
/// left in front. Past its rim the rim goes on, so reading between pixels near
/// it stays on the ball.
fn made_matcap(look: &str) -> Picture {
    const SIDE: usize = 256;
    let to_light = v3(-0.45, 0.55, 0.7).normalized();
    let (sky, horizon, ground, band) = (v3(0.42, 0.55, 0.74), v3(0.86, 0.89, 0.93), v3(0.42, 0.38, 0.34), v3(0.07, 0.07, 0.08));
    let mut data = vec![0u8; SIDE * SIDE * 4];
    for y in 0..SIDE {
        for x in 0..SIDE {
            // Its normal here: x right, y up, z toward the eye.
            let mut nx = (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let mut ny = 1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0;
            let across = (nx * nx + ny * ny).sqrt();
            if across > 0.999 {
                nx *= 0.999 / across;
                ny *= 0.999 / across;
            }
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let n = v3(nx, ny, nz);
            let lit = n.dot(to_light).max(0.0);
            // The eye's view bounced off it, for the shiny looks.
            let bounce = v3(2.0 * nz * nx, 2.0 * nz * ny, 2.0 * nz * nz - 1.0);
            let spot = bounce.dot(to_light).max(0.0);
            let c = match look {
                "clay" => v3(0.8, 0.74, 0.68) * (0.28 + 0.72 * lit) + v3(0.06, 0.06, 0.07) * (1.0 - nz),
                "chrome" | "gold" => {
                    let up = bounce.y;
                    let mut c = if up >= 0.0 { horizon + (sky - horizon) * up.sqrt() } else { band + (ground - band) * (-up).sqrt() };
                    c += V3::ONE * spot.powf(80.0);
                    if look == "gold" {
                        c = c.scaled(v3(1.0, 0.8, 0.38));
                    }
                    c
                }
                "pearl" => {
                    let (face, rim) = (v3(0.97, 0.94, 1.0), v3(0.72, 0.84, 1.0));
                    (face + (rim - face) * (1.0 - nz)) * (0.6 + 0.4 * lit) + v3(1.0, 0.96, 0.92) * (0.45 * spot.powf(24.0))
                }
                // toon: two steps, a hard shine and a dark rim
                _ => {
                    let mut c = if lit > 0.45 { v3(0.96, 0.93, 0.9) } else { v3(0.52, 0.52, 0.64) };
                    if spot > 0.96 {
                        c = V3::ONE;
                    }
                    if nz < 0.22 {
                        c = v3(0.3, 0.3, 0.4);
                    }
                    c
                }
            };
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            data[(y * SIDE + x) * 4..(y * SIDE + x) * 4 + 4].copy_from_slice(&[byte(c.x), byte(c.y), byte(c.z), 255]);
        }
    }
    Picture { width: SIDE as u32, height: SIDE as u32, data }
}

type KeptMatcaps = HashMap<String, Option<Arc<Picture>>>;
static MATCAPS: Mutex<Option<KeptMatcaps>> = Mutex::new(None);

/// modelMatcapPicture: the built-in ball of that name, or the picture in that
/// file, made opaque; each made or read once, a few kept.
pub fn matcap_picture(look: &str) -> Option<Arc<Picture>> {
    if look.is_empty() {
        return None;
    }
    let built_in = MATCAP_LOOKS.contains(&look);
    let mut key = look.to_string();
    if !built_in {
        let meta = std::fs::metadata(look).ok().filter(|m| m.is_file())?;
        let changed = meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        key = format!("{look}|{changed}");
    }
    let mut kept = MATCAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let kept = kept.get_or_insert_with(HashMap::new);
    if let Some(known) = kept.get(&key) {
        return known.clone();
    }
    let read = if built_in {
        Some(Arc::new(made_matcap(look)))
    } else {
        std::fs::read(look).ok().and_then(|bytes| image::load_from_memory(&bytes).ok()).map(|picture| {
            let rgb = picture.to_rgb8();
            let (width, height) = rgb.dimensions();
            let data = rgb.into_raw().chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            Arc::new(Picture { width, height, data })
        })
    };
    if kept.len() >= 16 {
        kept.clear();
    }
    kept.insert(key, read.clone());
    read
}

// ---- A triangle on the screen --------------------------------------------------

/// A corner as the camera sees it, before it is put on the screen.
#[derive(Clone, Copy)]
struct Shaded {
    /// The camera's space: z the distance in front of it.
    at: V3,
    u: f32,
    v: f32,
    multiply: V3,
    add: V3,
    /// Toon: the light, apart from the colour it falls on.
    light: V3,
    /// The light round its edges, laid over the rest.
    rim: V3,
    /// Where its normal reads a matcap.
    mu: f32,
    mv: f32,
    /// A material's matcap: its colour, as lit as it asks.
    matcap_light: V3,
    /// Wireframe: whether the side to the next corner is the face's own.
    real_next: bool,
}

impl Default for Shaded {
    fn default() -> Shaded {
        Shaded { at: V3::ZERO, u: 0.0, v: 0.0, multiply: V3::ZERO, add: V3::ZERO, light: V3::ZERO, rim: V3::ZERO, mu: 0.0, mv: 0.0, matcap_light: V3::ZERO, real_next: true }
    }
}

fn mixed(a: &Shaded, b: &Shaded, f: f32) -> Shaded {
    let mix = |x: f32, y: f32| x + (y - x) * f;
    Shaded {
        at: a.at.lerp(b.at, f),
        u: mix(a.u, b.u),
        v: mix(a.v, b.v),
        multiply: a.multiply.lerp(b.multiply, f),
        add: a.add.lerp(b.add, f),
        light: a.light.lerp(b.light, f),
        rim: a.rim.lerp(b.rim, f),
        mu: mix(a.mu, b.mu),
        mv: mix(a.mv, b.mv),
        matcap_light: a.matcap_light.lerp(b.matcap_light, f),
        real_next: true,
    }
}

/// Toon: the light put in steps over the light every side has, the shine a
/// hard spot.
#[derive(Clone, Copy)]
struct ToonLook {
    /// Toon: the light in steps; else as it falls (a material's shadow colour
    /// alone).
    steps: bool,
    /// Steps from no light to full.
    bands: i32,
    /// The light every side has, left as it is.
    ambient: V3,
    /// A full step's light.
    unit: f32,
    shine_edge: f32,
    shine_peak: f32,
}

fn most(v: V3) -> f32 {
    v.x.max(v.y).max(v.z)
}

fn toon_light(look: &ToonLook, light: V3) -> V3 {
    if !look.steps {
        return light;
    }
    let direct = light - look.ambient;
    let top = most(direct);
    if !(top > 1e-6) || !(look.unit > 1e-6) {
        return light;
    }
    let steps = (look.bands - 1) as f32;
    let stepped = (top / look.unit * steps).round() / steps;
    look.ambient + direct * (stepped * look.unit / top)
}

/// How far a point is from its shadow colour to its own, 0..1: its share of
/// the light past what every side has -- in steps for toon.
fn toon_level(look: &ToonLook, light: V3) -> f32 {
    let top = most(light - look.ambient);
    if !(top > 1e-6) || !(look.unit > 1e-6) {
        return 0.0;
    }
    let mut level = (top / look.unit).min(1.0);
    if look.steps {
        let steps = (look.bands - 1) as f32;
        level = (level * steps).round() / steps;
    }
    level
}

fn toon_shine(look: &ToonLook, add: V3) -> V3 {
    let top = most(add);
    if top > 1e-6 && top > look.shine_edge {
        add * (look.shine_peak / top)
    } else {
        V3::ZERO
    }
}

/// Where a normal (the camera's space: x right, y down, z ahead) reads a
/// matcap seen from `point`: across and up the camera's view of that point, as
/// MToon has it, 0.495 of the way out from the middle, v up.
fn matcap_uv(normal: V3, point: V3) -> [f32; 2] {
    let distance = point.length();
    let to_eye = if distance > 1e-6 { -point / distance } else { v3(0.0, 0.0, -1.0) };
    let mut up = v3(0.0, -1.0, 0.0) + to_eye * to_eye.y;
    let length = up.length();
    up = if length > 1e-6 { up / length } else { v3(0.0, -1.0, 0.0) };
    let across = up.cross(to_eye);
    [0.5 + 0.495 * across.dot(normal), 0.5 + 0.495 * up.dot(normal)]
}

/// A place in a picture moved as VRM MToon moves it: scrolled, and turned
/// counter-clockwise about the middle (v up), the scroll first or last.
fn moved_uv(scroll: [f32; 2], turn: f32, scroll_first: bool, u: &mut f32, v: &mut f32) {
    if scroll_first {
        *u += scroll[0];
        *v += scroll[1];
    }
    if turn != 0.0 {
        let (sine, cosine) = turn.sin_cos();
        let (du, dv) = (*u - 0.5, *v - 0.5);
        *u = 0.5 + cosine * du - sine * dv;
        *v = 0.5 + sine * du + cosine * dv;
    }
    if !scroll_first {
        *u += scroll[0];
        *v += scroll[1];
    }
}

/// A triangle on the screen. Its corners in device pixels, and what it carries
/// divided by depth, to be read back true to perspective; then, set up for the
/// pixels it is drawn in, each corner's share as a plane over the samples.
#[derive(Clone, Copy)]
struct OnScreen<'a> {
    x: [f32; 3],
    y: [f32; 3],
    iz: [f32; 3],
    uz: [f32; 3],
    vz: [f32; 3],
    mz: [V3; 3],
    az: [V3; 3],
    lz: [V3; 3],
    /// The light round its edges, by depth.
    rz: [V3; 3],
    /// Any light round its edges at all.
    rimmed: bool,
    /// Its light carried apart: toon, or a material's shadow colour.
    toon: Option<&'a ToonLook>,
    /// Its material has a shadow colour (VRM MToon), times the tint.
    shaded: bool,
    shade_colour: V3,
    /// Wireframe: half its lines' width, in samples; 0: not one.
    wire: f32,
    /// Wireframe: its own sides (bit 0: corner 0 to 1, 1: 1 to 2, 2: 2 to 0).
    edges: u8,
    /// A sample's distance from the side across from each corner, by its share.
    edge_scale: [f32; 3],
    picture: Option<&'a Picture>,
    /// It gives off light itself (emissive)...
    glows: bool,
    /// ...this much...
    glow: V3,
    /// ...times its emissive picture, where it has one.
    glow_picture: Option<&'a Picture>,
    /// Where its normal reads a matcap, by depth.
    muz: [f32; 3],
    mvz: [f32; 3],
    /// A material's matcap: its colour, as lit as it asks, by depth.
    kz: [V3; 3],
    /// The material's matcap (VRM MToon), added round it.
    add_matcap: Option<&'a Picture>,
    /// The layer's Matcap, standing in for the light...
    light_matcap: Option<&'a Picture>,
    /// ...this much.
    light_matcap_amount: f32,
    /// VRM MToon: how far each part of its pictures moves; none: moved at its
    /// corners.
    uv_mask: Option<&'a Picture>,
    uv_mask_channel: usize,
    /// Their movement now, all the way.
    uv_scroll_now: [f32; 2],
    uv_turn_now: f32,
    uv_scroll_first: bool,
    alpha: f32,
    /// Its picture is solid where more than this much there.
    cutoff: f32,
    /// Its middle's, to sort the see-through ones far to near.
    depth: f32,
    /// The camera's Depth Fog over it, where it reaches that far.
    fog: Option<&'a DepthFog>,
    ea: [f64; 3],
    eb: [f64; 3],
    ec: [f64; 3],
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl OnScreen<'_> {
    fn new() -> Self {
        OnScreen {
            x: [0.0; 3],
            y: [0.0; 3],
            iz: [0.0; 3],
            uz: [0.0; 3],
            vz: [0.0; 3],
            mz: [V3::ZERO; 3],
            az: [V3::ZERO; 3],
            lz: [V3::ZERO; 3],
            rz: [V3::ZERO; 3],
            rimmed: false,
            toon: None,
            shaded: false,
            shade_colour: V3::ZERO,
            wire: 0.0,
            edges: 7,
            edge_scale: [0.0; 3],
            picture: None,
            glows: false,
            glow: V3::ZERO,
            glow_picture: None,
            muz: [0.0; 3],
            mvz: [0.0; 3],
            kz: [V3::ZERO; 3],
            add_matcap: None,
            light_matcap: None,
            light_matcap_amount: 0.0,
            uv_mask: None,
            uv_mask_channel: 2,
            uv_scroll_now: [0.0; 2],
            uv_turn_now: 0.0,
            uv_scroll_first: false,
            alpha: 1.0,
            cutoff: 0.5,
            depth: 0.0,
            fog: None,
            ea: [0.0; 3],
            eb: [0.0; 3],
            ec: [0.0; 3],
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        }
    }
}

/// A picture, premultiplied, between its four nearest texels, repeated past
/// its edges: red, green, blue, alpha, 0..1.
fn texel_at(picture: &Picture, u: f32, v: f32) -> [f32; 4] {
    let (w, h) = (picture.width as i32, picture.height as i32);
    if w <= 0 || h <= 0 {
        return [0.0; 4];
    }
    let x = (u - u.floor()) * w as f32 - 0.5;
    let y = (1.0 - (v - v.floor())) * h as f32 - 0.5;
    let (fx0, fy0) = (x.floor(), y.floor());
    let (fx, fy) = (x - fx0, y - fy0);
    let (mut x0, mut y0) = (fx0 as i32, fy0 as i32);
    let (mut x1, mut y1) = (x0.saturating_add(1), y0.saturating_add(1));
    if x0 < 0 {
        x0 += w;
    }
    if y0 < 0 {
        y0 += h;
    }
    if x1 >= w {
        x1 -= w;
    }
    if y1 >= h {
        y1 -= h;
    }
    x0 = x0.clamp(0, w - 1);
    x1 = x1.clamp(0, w - 1);
    y0 = y0.clamp(0, h - 1);
    y1 = y1.clamp(0, h - 1);
    let at = |px: i32, py: i32| {
        let i = (py as usize * w as usize + px as usize) * 4;
        &picture.data[i..i + 4]
    };
    let (p00, p10, p01, p11) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
    let mut out = [0.0; 4];
    for k in 0..4 {
        out[k] = (f32::from(p00[k]) * w00 + f32::from(p10[k]) * w10 + f32::from(p01[k]) * w01 + f32::from(p11[k]) * w11) * (1.0 / 255.0);
    }
    out
}

/// std::clamp: no panic whatever the numbers.
fn clamped(v: f32, low: f32, high: f32) -> f32 {
    if v < low {
        low
    } else if high < v {
        high
    } else {
        v
    }
}

/// Sets a triangle up over the region (top left `origin`, `ss` samples a pixel
/// each way): false when it has no area there.
fn set_up(f: &mut OnScreen, origin: (i32, i32), ss: i32) -> bool {
    let mut px = [0.0f64; 3];
    let mut py = [0.0f64; 3];
    for k in 0..3 {
        px[k] = (f64::from(f.x[k]) - f64::from(origin.0)) * f64::from(ss);
        py[k] = (f64::from(f.y[k]) - f64::from(origin.1)) * f64::from(ss);
    }
    let area = (px[1] - px[0]) * (py[2] - py[0]) - (py[1] - py[0]) * (px[2] - px[0]);
    if !(area.abs() > 1e-9) {
        return false;
    }
    // Corner k's share: the edge across from it, i to j, measured at a sample.
    let mut plane = |i: usize, j: usize, k: usize| {
        f.ea[k] = -(py[j] - py[i]) / area;
        f.eb[k] = (px[j] - px[i]) / area;
        f.ec[k] = ((py[j] - py[i]) * px[i] - (px[j] - px[i]) * py[i]) / area;
    };
    plane(1, 2, 0);
    plane(2, 0, 1);
    plane(0, 1, 2);
    for k in 0..3 {
        let change = f.ea[k].hypot(f.eb[k]);
        f.edge_scale[k] = if change > 0.0 { (1.0 / change) as f32 } else { 0.0 };
    }
    f.left = px[0].min(px[1]).min(px[2]) as f32;
    f.right = px[0].max(px[1]).max(px[2]) as f32;
    f.top = py[0].min(py[1]).min(py[2]) as f32;
    f.bottom = py[0].max(py[1]).max(py[2]) as f32;
    true
}

/// What a triangle is drawn as: the model's own surface, solid (keeping the
/// nearest, and saying how near) or see-through (laid over what is there,
/// behind nothing nearer); a face left out, only saying how near it is, for
/// the outline not to show through it; or the outline, its colour alone,
/// behind the surface and the faces left out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Solid,
    Clear,
    Hidden,
    Ink,
}

/// A strip's samples.
struct Samples<'a> {
    /// The strip's first sample row, and past its last.
    from: i32,
    to: i32,
    width: i32,
    colour: &'a mut [f32],
    depth: &'a mut [f32],
    /// How near the faces left out are; empty when the strip has none.
    hidden: &'a mut [f32],
}

/// Draws a triangle's samples in the strip's rows.
fn rasterise(f: &OnScreen, s: &mut Samples, pass: Pass) {
    let y0 = s.from.max((f.top - 0.5).max(-1.0).ceil() as i32);
    let y1 = s.to.min(((f.bottom - 0.5).min(1e8).floor() as i32).saturating_add(1));
    let xa = 0.max((f.left - 0.5).max(-1.0).ceil() as i32);
    let xb = s.width.min(((f.right - 0.5).min(1e8).floor() as i32).saturating_add(1));
    if y0 >= y1 || xa >= xb {
        return;
    }
    let step = [f.ea[0] as f32, f.ea[1] as f32, f.ea[2] as f32];
    for y in y0..y1 {
        let py = f64::from(y) + 0.5;
        let (mut lo, mut hi) = (f64::from(xa), f64::from(xb));
        let mut r = [0.0f64; 3];
        let mut none = false;
        for k in 0..3 {
            r[k] = f.eb[k] * py + f.ec[k];
            let a = f.ea[k];
            if a > 1e-15 {
                lo = lo.max((-r[k] / a - 0.5 - 1e-3).ceil());
            } else if a < -1e-15 {
                hi = hi.min((-r[k] / a - 0.5 + 1e-3).floor() + 1.0);
            } else if r[k] < -1e-9 {
                none = true;
                break;
            }
        }
        if none || !(lo < hi) {
            continue;
        }
        let (x0, x1) = (lo as i32, hi as i32);
        let mut b = [0.0f32; 3];
        for k in 0..3 {
            b[k] = (f.ea[k] * (f64::from(x0) + 0.5) + r[k]) as f32;
        }
        let row = (y - s.from) as usize * s.width as usize;
        for x in x0..x1 {
            let (bx, stepped) = (b, [b[0] + step[0], b[1] + step[1], b[2] + step[2]]);
            b = stepped;
            let at = row + x as usize;
            let (b0, b1, b2) = (bx[0].max(0.0), bx[1].max(0.0), bx[2].max(0.0));
            let iz = b0 * f.iz[0] + b1 * f.iz[1] + b2 * f.iz[2];
            if pass == Pass::Hidden {
                if iz > s.hidden[at] {
                    s.hidden[at] = iz;
                }
                continue;
            }
            if !(iz > s.depth[at]) {
                continue; // something nearer is already there
            }
            if pass == Pass::Ink && !s.hidden.is_empty() && !(iz > s.hidden[at]) {
                continue; // behind a face left out
            }
            if f.wire > 0.0 {
                // Wireframe: the face's own sides drawn; the rest clear,
                // hiding what is behind it.
                let mut side = 1e30f32;
                if f.edges & 2 != 0 {
                    side = side.min(b0 * f.edge_scale[0]);
                }
                if f.edges & 4 != 0 {
                    side = side.min(b1 * f.edge_scale[1]);
                }
                if f.edges & 1 != 0 {
                    side = side.min(b2 * f.edge_scale[2]);
                }
                if !(side < f.wire) {
                    if pass != Pass::Clear {
                        s.colour[at * 4..at * 4 + 4].fill(0.0);
                        s.depth[at] = iz;
                    }
                    continue;
                }
            }
            let w = 1.0 / iz;
            let carried = |v: &[V3; 3]| (v[0] * b0 + v[1] * b1 + v[2] * b2) * w;
            let number = |v: &[f32; 3]| (v[0] * b0 + v[1] * b1 + v[2] * b2) * w;
            // Where its normal reads its matcaps, when it has any.
            let balled = f.light_matcap.is_some() || f.add_matcap.is_some();
            let (mu, mv) = if balled { (number(&f.muz), number(&f.mvz)) } else { (0.0, 0.0) };
            let mut multiply = carried(&f.mz);
            let mut add = V3::ZERO;
            if pass != Pass::Ink {
                add = carried(&f.az);
                if let Some(toon) = f.toon {
                    let mut light = carried(&f.lz);
                    // The layer's Matcap stands in for the light, as much as
                    // it asks; the shine goes as far.
                    if let Some(matcap) = f.light_matcap {
                        let ball = texel_at(matcap, mu, mv);
                        light += (v3(ball[0], ball[1], ball[2]) - light) * f.light_matcap_amount;
                        add *= 1.0 - f.light_matcap_amount;
                    }
                    if f.shaded {
                        multiply = f.shade_colour + (multiply - f.shade_colour) * toon_level(toon, light);
                    } else {
                        multiply = multiply.scaled(toon_light(toon, light));
                    }
                    if toon.steps {
                        add = toon_shine(toon, add);
                    }
                }
            }
            let (mut red, mut green, mut blue, mut alpha) = (multiply.x + add.x, multiply.y + add.y, multiply.z + add.z, 1.0f32);
            // Where in its pictures the sample is, when it has any.
            let mapped = f.picture.is_some() || f.glow_picture.is_some();
            let (mut u, mut v) = if mapped { (number(&f.uz), number(&f.vz)) } else { (0.0, 0.0) };
            // VRM MToon's moving pictures, where a mask says how far each
            // part goes.
            if let (true, Some(mask)) = (mapped, f.uv_mask) {
                let share = texel_at(mask, u, v)[f.uv_mask_channel.min(3)];
                let scroll = [f.uv_scroll_now[0] * share, f.uv_scroll_now[1] * share];
                moved_uv(scroll, f.uv_turn_now * share, f.uv_scroll_first, &mut u, &mut v);
            }
            if let Some(picture) = f.picture {
                let texel = texel_at(picture, u, v);
                // A cut-out picture (leaves, hair) is solid where it is more
                // than half there; its outline follows it.
                if pass != Pass::Clear && texel[3] < f.cutoff {
                    continue;
                }
                if pass != Pass::Ink {
                    alpha = texel[3];
                    red = texel[0] * multiply.x + alpha * add.x;
                    green = texel[1] * multiply.y + alpha * add.y;
                    blue = texel[2] * multiply.z + alpha * add.z;
                }
            }
            // The light round its edges and the light it gives off itself,
            // laid over the rest as far as the sample is there.
            if f.rimmed {
                let rim = carried(&f.rz);
                red += alpha * rim.x;
                green += alpha * rim.y;
                blue += alpha * rim.z;
            }
            if let Some(matcap) = f.add_matcap {
                let ball = texel_at(matcap, mu, mv);
                let strength = carried(&f.kz);
                red += alpha * ball[0] * strength.x;
                green += alpha * ball[1] * strength.y;
                blue += alpha * ball[2] * strength.z;
            }
            if f.glows {
                let mut glow = f.glow;
                if let Some(picture) = f.glow_picture {
                    let lit = texel_at(picture, u, v);
                    glow = glow.scaled(v3(lit[0], lit[1], lit[2]));
                }
                red += alpha * glow.x;
                green += alpha * glow.y;
                blue += alpha * glow.z;
            }
            // Premultiplied: no channel brighter than the sample is solid.
            red = clamped(red, 0.0, alpha);
            green = clamped(green, 0.0, alpha);
            blue = clamped(blue, 0.0, alpha);
            // In the camera's Depth Fog, after all the light on it, as a
            // plane's pixels are: toward the fog's colour as far as the point
            // is ahead of the lens.
            if let Some(fog) = f.fog {
                let thick = fog.thickness(w);
                if thick > 0.0 {
                    let keep = 1.0 - thick;
                    red = red * keep + fog.colour[0] * alpha * thick;
                    green = green * keep + fog.colour[1] * alpha * thick;
                    blue = blue * keep + fog.colour[2] * alpha * thick;
                }
            }
            let c = &mut s.colour[at * 4..at * 4 + 4];
            if pass != Pass::Clear {
                c.copy_from_slice(&[red, green, blue, alpha]);
                s.depth[at] = iz;
            } else {
                let a = alpha * f.alpha;
                let keep = 1.0 - a;
                c[0] = red * f.alpha + c[0] * keep;
                c[1] = green * f.alpha + c[1] * keep;
                c[2] = blue * f.alpha + c[2] * keep;
                c[3] = a + c[3] * keep;
            }
        }
    }
}

// ---- Drawing -------------------------------------------------------------------

/// A matrix of the scene's (column by column) as the models' (row by row).
pub(crate) fn mat4(m: &Matrix4) -> Mat4 {
    let mut out = Mat4::IDENTITY;
    for r in 0..4 {
        for c in 0..4 {
            out.m[r][c] = m.m[c][r];
        }
    }
    out
}

/// The layer's mesh fitted to it: scaled to its size, its middle on the
/// anchor.
fn fitted(l: &wavy_core::project::Layer, mesh: &Mesh) -> Matrix4 {
    let (middle, scale) = fit(l, mesh);
    let mut out = Matrix4::identity();
    out.scale(scale, scale, scale);
    out.translate(-middle.x, -middle.y, -middle.z);
    out
}

/// A direction made one long; one of no length is left.
fn unit_length(v: V3) -> V3 {
    let length = v.length();
    if length > 0.0 && length.is_finite() {
        v / length
    } else {
        v
    }
}

fn core_v3(v: V3) -> core::V3 {
    core::V3 { x: v.x, y: v.y, z: v.z }
}

fn own_v3(v: core::V3) -> V3 {
    v3(v.x, v.y, v.z)
}

fn rgb(c: [u8; 3]) -> V3 {
    v3(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0)
}

/// drawModelLayer: model layer `li` at its frame `t` onto `onto`, `to_device`
/// taking the Main to its pixels, lit by `lighting` (the Main's lamps) or,
/// with none, by its own light. The box of pixels drawn, when any was.
pub fn draw(onto: &mut Pixmap, f: &Frames, li: usize, t: f64, to_device: &Transform, lighting: Option<&SceneLighting>) -> Option<[u32; 4]> {
    let l = f.scene.layers.get(li)?;
    let mesh = model_mesh(&l.path.to_str());
    if mesh.triangles.is_empty() {
        return None;
    }
    // Parts as Matte: the parts it shows drawn as they are, unlit and with no
    // outline or wire, then all they cover made plain white -- their coverage,
    // for another layer to use as a matte.
    if part_matte(l) {
        let mut matte = Pixmap::new(onto.width(), onto.height())?;
        let region = draw_mesh(&mut matte, f, li, t, to_device, None, &mesh, true)?;
        for p in matte.data_mut().chunks_exact_mut(4) {
            let a = p[3];
            p.copy_from_slice(&[a, a, a, a]);
        }
        over(onto, matte.data(), matte.width() as usize, region);
        return Some(region);
    }
    draw_mesh(onto, f, li, t, to_device, lighting, &mesh, false)
}

/// `source` (rows of `width` pixels) over `onto` in the box `b`.
fn over(onto: &mut Pixmap, source: &[u8], width: usize, b: [u32; 4]) {
    let stride = onto.width() as usize * 4;
    let data = onto.data_mut();
    for y in b[1] as usize..b[3] as usize {
        for x in b[0] as usize..b[2] as usize {
            let s = &source[(y * width + x) * 4..(y * width + x) * 4 + 4];
            let d = &mut data[y * stride + x * 4..y * stride + x * 4 + 4];
            blend(d, s);
        }
    }
}

/// A premultiplied pixel over another, as Qt blends bytes.
fn blend(d: &mut [u8], s: &[u8]) {
    match s[3] {
        255 => d.copy_from_slice(s),
        0 => {}
        a => {
            let keep = 255 - u32::from(a);
            for k in 0..4 {
                let t = u32::from(d[k]) * keep;
                d[k] = (u32::from(s[k]) + ((t + (t >> 8) + 0x80) >> 8)).min(255) as u8;
            }
        }
    }
}

/// The lit (position, normal) pairs: the light on them, how squarely they face
/// the camera, and where they read a matcap.
#[derive(Clone, Copy, Default)]
struct Pair {
    multiply: V3,
    add: V3,
    facing: f32,
    ball: [f32; 2],
}

/// The triangles put on the screen, each in its pass's list, and the box round
/// them.
struct Placer<'a, 'v> {
    to_device: &'v Transform,
    cx: f64,
    cy: f64,
    zoom: f64,
    size: (f64, f64),
    solid: Vec<OnScreen<'a>>,
    clear: Vec<OnScreen<'a>>,
    hidden: Vec<OnScreen<'a>>,
    ink: Vec<OnScreen<'a>>,
    bounds: [f64; 4],
    toon: bool,
    toon_look: &'a ToonLook,
    tint: V3,
    matcapped: bool,
    matcap_amount: f32,
    layer_matcap: Option<&'a Picture>,
    uv_seconds: f64,
    fog: &'a DepthFog,
    wire_half: f32,
}

/// Nothing nearer the camera than this is drawn.
const NEAREST: f32 = 1.0;

impl<'a> Placer<'a, '_> {
    /// A triangle's corners cut at the near plane -- three corners, or four
    /// where one or two were behind it -- and put on the screen as one or two.
    fn place(&mut self, corner: &[Shaded; 3], material: &'a Material, has_uvs: bool, pass: Pass) {
        let mut cut = [Shaded::default(); 4];
        let mut count = 0;
        for k in 0..3 {
            let (here, next) = (&corner[k], &corner[(k + 1) % 3]);
            let (here_in, next_in) = (here.at.z >= NEAREST, next.at.z >= NEAREST);
            if here_in {
                cut[count] = *here;
                count += 1;
            }
            if here_in != next_in {
                cut[count] = mixed(here, next, (NEAREST - here.at.z) / (next.at.z - here.at.z));
                // Going out, the next side runs along the cut; coming in,
                // along the face's own.
                cut[count].real_next = if here_in { false } else { here.real_next };
                count += 1;
            }
        }
        let mut fan = 1;
        while fan + 1 < count {
            let mut f = OnScreen::new();
            f.edges = u8::from(fan == 1 && cut[0].real_next) | (u8::from(cut[fan].real_next) << 1) | (u8::from(fan + 2 == count && cut[count - 1].real_next) << 2);
            let three = [cut[0], cut[fan], cut[fan + 1]];
            fan += 1;
            let mut usable = true;
            let (mut depth_sum, mut farthest) = (0.0f32, 0.0f32);
            for (k, v) in three.iter().enumerate() {
                let z = f64::from(v.at.z);
                let (x, y) = self.to_device.map(self.cx + self.zoom * f64::from(v.at.x) / z, self.cy + self.zoom * f64::from(v.at.y) / z);
                (f.x[k], f.y[k]) = (x as f32, y as f32);
                if !f.x[k].is_finite() || !f.y[k].is_finite() || f.x[k].abs() > 1e7 || f.y[k].abs() > 1e7 {
                    usable = false;
                }
                let iz = (1.0 / z) as f32;
                f.iz[k] = iz;
                f.uz[k] = v.u * iz;
                f.vz[k] = v.v * iz;
                f.mz[k] = v.multiply * iz;
                f.az[k] = v.add * iz;
                f.lz[k] = v.light * iz;
                f.rz[k] = v.rim * iz;
                if v.rim != V3::ZERO {
                    f.rimmed = true;
                }
                f.muz[k] = v.mu * iz;
                f.mvz[k] = v.mv * iz;
                f.kz[k] = v.matcap_light * iz;
                depth_sum += z as f32;
                farthest = farthest.max(z as f32);
            }
            if !usable {
                continue;
            }
            let (left, right) = (f.x[0].min(f.x[1]).min(f.x[2]), f.x[0].max(f.x[1]).max(f.x[2]));
            let (top, bottom) = (f.y[0].min(f.y[1]).min(f.y[2]), f.y[0].max(f.y[1]).max(f.y[2]));
            if f64::from(right) < 0.0 || f64::from(left) > self.size.0 || f64::from(bottom) < 0.0 || f64::from(top) > self.size.1 {
                continue;
            }
            if pass != Pass::Hidden {
                // What draws nothing sets no bounds.
                let b = &mut self.bounds;
                *b = [b[0].min(f64::from(left)), b[1].min(f64::from(top)), b[2].max(f64::from(right)), b[3].max(f64::from(bottom))];
            }
            if has_uvs {
                f.picture = material.picture.as_deref();
            }
            // The light it gives off itself, on its own faces only.
            if pass == Pass::Solid && material.glow != V3::ZERO {
                f.glows = true;
                f.glow = material.glow;
                if has_uvs {
                    f.glow_picture = material.glow_picture.as_deref();
                }
            }
            // Its matcaps, on its own faces only: the material's added round
            // it, the layer's standing in for the light.
            if pass == Pass::Solid && self.matcapped {
                f.add_matcap = material.matcap.as_deref();
                if self.matcap_amount > 0.0 {
                    f.light_matcap = self.layer_matcap;
                    f.light_matcap_amount = self.matcap_amount;
                }
            }
            // Its moving pictures, where a mask says how far each part goes
            // (with none, its corners were moved already).
            if pass != Pass::Hidden && has_uvs && (material.uv_scroll != [0.0, 0.0] || material.uv_turn != 0.0) {
                if let Some(mask) = material.uv_mask.as_deref() {
                    f.uv_mask = Some(mask);
                    f.uv_mask_channel = material.uv_mask_channel;
                    let seconds = self.uv_seconds as f32;
                    f.uv_scroll_now = [material.uv_scroll[0] * seconds, material.uv_scroll[1] * seconds];
                    f.uv_turn_now = (f64::from(material.uv_turn) * self.uv_seconds) as f32;
                    f.uv_scroll_first = material.uv_scroll_first;
                }
            }
            f.alpha = if pass == Pass::Solid { material.opacity } else { 1.0 };
            f.cutoff = material.cutoff;
            f.depth = depth_sum / 3.0;
            // In the fog where any of it is past Fog Start: none of a triangle
            // is farther than its farthest corner.
            if self.fog.any() && pass != Pass::Hidden && farthest >= self.fog.start() {
                f.fog = Some(self.fog);
            }
            if pass == Pass::Solid && (self.toon || material.shade.x >= 0.0 || self.matcap_amount > 0.0) {
                f.toon = Some(self.toon_look);
                if material.shade.x >= 0.0 {
                    f.shaded = true;
                    f.shade_colour = material.shade.scaled(self.tint);
                }
            }
            if pass == Pass::Solid {
                f.wire = self.wire_half;
            }
            let list = match pass {
                Pass::Hidden => &mut self.hidden,
                Pass::Ink => &mut self.ink,
                _ if f.alpha < 0.999 || material.see_through => &mut self.clear,
                _ => &mut self.solid,
            };
            list.push(f);
        }
    }
}

/// Each list's triangles by the strips of rows they reach, those set up.
fn bucket(list: &mut [OnScreen], origin: (i32, i32), ss: i32, size: (i32, i32), strips: usize) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); strips];
    let strips_f = strips as i64;
    for (i, f) in list.iter_mut().enumerate() {
        if !set_up(f, origin, ss) {
            continue;
        }
        if f.bottom < 0.0 || f.top > (size.1 * ss) as f32 || f.right < 0.0 || f.left > (size.0 * ss) as f32 {
            continue;
        }
        let first = (((f.top / ss as f32 - 0.5) / STRIP_ROWS as f32).floor() as i64).clamp(0, strips_f - 1);
        let last = (((f.bottom / ss as f32 + 0.5) / STRIP_ROWS as f32).floor() as i64).clamp(0, strips_f - 1);
        for strip in first..=last {
            out[strip as usize].push(i);
        }
    }
    out
}

const STRIP_ROWS: i32 = 16;

#[allow(clippy::too_many_arguments)]
fn draw_mesh(
    onto: &mut Pixmap,
    f: &Frames,
    li: usize,
    t: f64,
    to_device: &Transform,
    lighting: Option<&SceneLighting>,
    mesh: &Mesh,
    // Drawn as the matte's parts: no outline, no toon, flat or wire.
    plain_look: bool,
) -> Option<[u32; 4]> {
    let s = f.scene;
    let l = &s.layers[li];
    let (width, height) = (onto.width(), onto.height());
    if width == 0 || height == 0 {
        return None;
    }
    let shown = parts_shown(l, mesh);

    let at = l.start + t;
    let placed = fitted(l, mesh);
    let (view, zoom) = f.camera_view(at);
    let camera = mat4(&view.mul(&f.world_matrix(li, at)).mul(&placed));
    let camera_normals = camera.normal_matrix();
    // The Main's lamps, when any is on.
    let lit: Option<(Lighting, V3)> = lighting.filter(|x| x.any()).map(|x| (x.view(), own_v3(x.ambient())));
    let scene_lit = lit.is_some();
    // The camera's Depth Fog over it, sample by sample as it is drawn.
    let fog = if wavy_core::camera::can_take_depth_fog(l) { crate::fog::scene_depth_fog(s, f, at) } else { DepthFog::default() };
    let world = if scene_lit { mat4(&f.world_matrix(li, at).mul(&placed)) } else { Mat4::IDENTITY };
    let world_normals = world.normal_matrix();
    let (cx, cy) = (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0);
    let percent = |index: usize| (f.value(li, index as i32, t).clamp(0.0, 100.0) / 100.0) as f32;
    let shine = percent(slot::SURFACE_SHINE);
    let gloss = percent(slot::SURFACE_GLOSS);
    let darkest = (setting(l, "shade").clamp(0.0, 100.0) / 100.0) as f32;
    let shading = if plain_look { 0 } else { (setting(l, "shading").round() as i64).clamp(0, 3) };
    let (flat, toon, wireframe) = (shading == 1, shading == 2, shading == 3);
    let outline = if plain_look { 0.0 } else { setting(l, "outline").clamp(0.0, 1000.0) };
    let back_faces = setting(l, "backFaces") >= 0.5;
    let edges = (setting(l, "edges").round() as i64).clamp(0, 2);
    let ss: i32 = [1, 2, 4][edges as usize];
    let tint = rgb(tint(l));
    // Its own light, while the Main has none: from above and to the left, as
    // an extruded layer's sides are lit, with the layer's Shine.
    let to_light = v3(-0.5, -0.7, -0.6).normalized();
    let exponent = 2.0 + gloss * gloss * 254.0;
    let own_light = |n: V3, point: V3| -> (V3, V3) {
        let length = point.length();
        let to_eye = if length > 1e-6 { -point / length } else { v3(0.0, 0.0, -1.0) };
        let n = if n.dot(to_eye) < 0.0 { -n } else { n }; // the side the camera sees
        let lightness = n.dot(to_light).max(0.0);
        let keep = 1.0 - darkest * (1.0 - lightness);
        let mut add = V3::ZERO;
        if shine > 0.0 && lightness > 0.0 {
            let h = (to_light + to_eye).normalized();
            let nh = n.dot(h);
            if nh > 0.0 {
                add = V3::splat(shine * nh.powf(exponent));
            }
        }
        (V3::splat(keep), add)
    };

    // Toon: the light in steps over what every side has -- the Main's ambient
    // lights, or its own light's shade -- the shine a hard spot.
    let toon_look = ToonLook {
        steps: toon,
        bands: (setting(l, "bands").round() as i64).clamp(2, 8) as i32,
        ambient: lit.as_ref().map_or(V3::splat(1.0 - darkest), |(_, ambient)| *ambient),
        unit: if scene_lit { 1.0 } else { darkest },
        shine_edge: 0.5 * shine,
        shine_peak: shine,
    };

    // The light round its edges: its materials' own (VRM MToon), and the
    // layer's Rim Light -- how much, its colour, how far in from the edges.
    let rim_amount = (setting(l, "rim").clamp(0.0, 100.0) / 100.0) as f32;
    let layer_rim = rgb(rim_colour(l)) * rim_amount;
    let layer_rim_power = rim_power(setting(l, "rimWidth"));
    let rimmed = rim_amount > 0.0 || mesh.materials.iter().any(|m| m.rim != V3::ZERO);

    // Matcaps: the materials' own (added round them) and the layer's, a
    // picture of a lit ball standing in for the light by its Matcap Amount.
    let layer_matcap = matcap_picture(&text_setting(l, "matcap"));
    let matcap_amount = if layer_matcap.is_none() { 0.0 } else { (setting(l, "matcapAmount").clamp(0.0, 100.0) / 100.0) as f32 };
    let matcapped = matcap_amount > 0.0 || mesh.materials.iter().any(|m| m.matcap.is_some());
    // VRM MToon's moving pictures: seconds into the layer, and where a
    // corner's place has gone with no mask.
    let uv_seconds = if s.fps > 0 { t / f64::from(s.fps) } else { 0.0 };
    let moved_corner = |m: &Material, u: &mut f32, v: &mut f32| {
        if m.uv_mask.is_some() || (m.uv_scroll == [0.0, 0.0] && m.uv_turn == 0.0) {
            return;
        }
        let turned = (f64::from(m.uv_turn) * uv_seconds) % (2.0 * std::f64::consts::PI);
        let mut scroll_u = f64::from(m.uv_scroll[0]) * uv_seconds;
        let mut scroll_v = f64::from(m.uv_scroll[1]) * uv_seconds;
        if !m.uv_scroll_first || turned == 0.0 {
            scroll_u %= 1.0;
            scroll_v %= 1.0;
        }
        moved_uv([scroll_u as f32, scroll_v as f32], turned as f32, m.uv_scroll_first, u, v);
    };

    // Its animation or its Motion, its shapes as that and the layer's sliders
    // have them, its bones as its Angle Controls turn them. The box it is
    // fitted by stays the file's own.
    let posed = pose::pose_layer(f, li, mesh, t);
    let positions: &[V3] = posed.as_ref().map_or(&mesh.positions, |p| &p.positions);
    let normals: &[V3] = posed.as_ref().map_or(&mesh.normals, |p| &p.normals);
    let rounded: &[V3] = posed.as_ref().map_or(&mesh.rounded, |p| &p.rounded);

    // Every point where the camera sees it, and in the Main for the lights.
    let seen: Vec<V3> = positions.par_iter().map(|&p| if p.finite() { camera.map(p) } else { v3(0.0, 0.0, -1.0) }).collect();
    let in_main: Vec<V3> = if scene_lit { positions.par_iter().map(|&p| if p.finite() { world.map(p) } else { V3::ZERO }).collect() } else { Vec::new() };
    let lamps = |point: V3, normal: V3| -> (V3, V3) {
        let Some((view, _)) = lit.as_ref() else { return (V3::ONE, V3::ZERO) };
        let amount = core::light_at(view, core_v3(point), core_v3(normal), shine, gloss, li as i32, 0.0);
        (own_v3(amount.multiply), own_v3(amount.add))
    };
    // Smooth: each (point, normal) pair lit once.
    let pairs: Vec<Pair> = if flat {
        Vec::new()
    } else {
        mesh.lit
            .par_iter()
            .map(|&(point, normal)| {
                let (point, normal) = (point as usize, normals.get(normal as usize).copied().unwrap_or_default());
                let (multiply, add) = if scene_lit { lamps(in_main[point], unit_length(map3(&world_normals, normal))) } else { own_light(unit_length(map3(&camera_normals, normal)), seen[point]) };
                let mut pair = Pair { multiply, add, facing: 0.0, ball: [0.0; 2] };
                if rimmed || matcapped {
                    let camera_normal = unit_length(map3(&camera_normals, normal));
                    let from = seen[point];
                    if rimmed {
                        let distance = from.length();
                        let eye = if distance > 1e-6 { -from / distance } else { v3(0.0, 0.0, -1.0) };
                        pair.facing = camera_normal.dot(eye);
                    }
                    if matcapped {
                        pair.ball = matcap_uv(camera_normal, from);
                    }
                }
                pair
            })
            .collect()
    };

    let plain = Material::default();
    let material_of = |triangle: &Triangle| -> &Material {
        usize::try_from(triangle.material).ok().and_then(|i| mesh.materials.get(i)).unwrap_or(&plain)
    };
    let device_scale = (to_device.m11() * to_device.m22() - to_device.m12() * to_device.m21()).abs().sqrt();
    let wire_half = if wireframe { (setting(l, "wire").clamp(0.1, 50.0) * device_scale.max(1e-6) * f64::from(ss) / 2.0) as f32 } else { 0.0 };
    let mut placer = Placer {
        to_device,
        cx,
        cy,
        zoom,
        size: (f64::from(width), f64::from(height)),
        solid: Vec::new(),
        clear: Vec::new(),
        hidden: Vec::new(),
        ink: Vec::new(),
        bounds: [1e30, 1e30, -1e30, -1e30],
        toon,
        toon_look: &toon_look,
        tint,
        matcapped,
        matcap_amount,
        layer_matcap: layer_matcap.as_deref(),
        uv_seconds,
        fog: &fog,
        wire_half,
    };
    let outlined = outline > 0.0;
    let point_of = |i: i32| i as usize;
    for triangle in &mesh.triangles {
        if !shown[part_index(mesh, triangle)] {
            continue;
        }
        let corners = &triangle.corners;
        let (a, b, c) = (seen[point_of(corners[0].position)], seen[point_of(corners[1].position)], seen[point_of(corners[2].position)]);
        if a.z < NEAREST && b.z < NEAREST && c.z < NEAREST {
            continue;
        }
        let material = material_of(triangle);
        if material.opacity <= 0.0 {
            continue;
        }
        let facing = (b - a).cross(c - a);
        // The camera looks out from its own middle: a triangle faces it when
        // its front (counter-clockwise) points back toward there.
        if !back_faces && facing.dot(-a) <= 0.0 {
            // Left out; but an outline behind it is not to show through it.
            if outlined && material.opacity >= 0.999 && !material.see_through {
                let mut corner = [Shaded::default(); 3];
                for k in 0..3 {
                    corner[k].at = seen[point_of(corners[k].position)];
                }
                placer.place(&corner, material, false, Pass::Hidden);
            }
            continue;
        }
        let (mut face_multiply, mut face_add) = (V3::ZERO, V3::ZERO);
        if flat {
            if scene_lit {
                let (wa, wb, wc) = (in_main[point_of(corners[0].position)], in_main[point_of(corners[1].position)], in_main[point_of(corners[2].position)]);
                (face_multiply, face_add) = lamps((wa + wb + wc) / 3.0, unit_length((wb - wa).cross(wc - wa)));
            } else {
                (face_multiply, face_add) = own_light(unit_length(facing), (a + b + c) / 3.0);
            }
        }
        // Its side toward the camera (MToon turns a face seen from behind
        // round) and, shaded flat, how squarely that faces the camera.
        let front_side = facing.dot(-a) > 0.0;
        let mut face_faces_eye = 1.0;
        if flat && rimmed {
            let middle = (a + b + c) / 3.0;
            let distance = middle.length();
            if distance > 1e-6 {
                face_faces_eye = unit_length(facing).dot(-middle / distance);
            }
        }
        let face_normal = if flat && matcapped { unit_length(facing) } else { V3::ZERO };
        let mut corner = [Shaded::default(); 3];
        let apart = toon || material.shade.x >= 0.0 || matcap_amount > 0.0;
        for k in 0..3 {
            let from = &corners[k];
            let shaded = &mut corner[k];
            shaded.at = seen[point_of(from.position)];
            shaded.real_next = (triangle.edges >> k) & 1 != 0;
            if let Some(uv) = usize::try_from(from.uv).ok().and_then(|i| mesh.uvs.get(i)) {
                (shaded.u, shaded.v) = (uv[0], uv[1]);
                moved_corner(material, &mut shaded.u, &mut shaded.v);
            }
            let mut base = material.colour.scaled(tint);
            if let Some(&colour) = mesh.colours.get(point_of(from.position)) {
                base = base.scaled(colour);
            }
            let pair = if flat { Pair::default() } else { pairs[point_of(from.lit)] };
            let light = if flat { face_multiply } else { pair.multiply };
            if apart {
                // The colour and its light apart, met pixel by pixel.
                shaded.multiply = base;
                shaded.light = light;
            } else {
                shaded.multiply = base.scaled(light);
            }
            shaded.add = if flat { face_add } else { pair.add };
            if rimmed {
                let mut facing_eye = if flat { face_faces_eye } else { pair.facing };
                if !front_side {
                    facing_eye = -facing_eye;
                }
                if material.rim != V3::ZERO {
                    // MToon: (1 - N.V + lift) to its power, as lit as its mix
                    // asks.
                    let edge = (1.0 - facing_eye + material.rim_lift).clamp(0.0, 1.0).powf(material.rim_power.max(1e-5));
                    let mix = material.rim_light_mix.clamp(0.0, 1.0);
                    shaded.rim += (material.rim * edge).scaled(V3::ONE * (1.0 - mix) + light * mix);
                }
                if rim_amount > 0.0 {
                    shaded.rim += layer_rim * (1.0 - facing_eye).clamp(0.0, 1.0).powf(layer_rim_power);
                }
            }
            if matcapped {
                // Where its normal reads the matcaps; a face seen from behind
                // turned round, as for the light round its edges.
                let mut ball = if flat { matcap_uv(face_normal, shaded.at) } else { pair.ball };
                if !front_side {
                    ball = [1.0 - ball[0], 1.0 - ball[1]];
                }
                (shaded.mu, shaded.mv) = (ball[0], ball[1]);
                if material.matcap.is_some() {
                    let mix = material.matcap_light_mix;
                    shaded.matcap_light = material.matcap_colour.scaled(V3::ONE * (1.0 - mix) + light * mix);
                }
            }
        }
        placer.place(&corner, material, corners[0].uv >= 0, Pass::Solid);
    }
    // The outline: the model again, each point pushed out round it by the
    // outline's width in the Main's pixels, only its far side drawn, behind
    // the model. See-through materials have none.
    if outlined {
        let per_depth = (outline / zoom.max(1e-9)) as f32;
        let grown: Vec<V3> = seen
            .par_iter()
            .enumerate()
            .map(|(i, &p)| {
                let out = rounded.get(i).map_or(V3::ZERO, |&n| unit_length(map3(&camera_normals, n)));
                p + out * (per_depth * p.z.max(NEAREST))
            })
            .collect();
        let ink = rgb(outline_colour(l));
        for triangle in &mesh.triangles {
            let material = material_of(triangle);
            if material.opacity < 0.999 || material.see_through || !shown[part_index(mesh, triangle)] {
                continue;
            }
            let corners = &triangle.corners;
            let (a, b, c) = (grown[point_of(corners[0].position)], grown[point_of(corners[1].position)], grown[point_of(corners[2].position)]);
            if a.z < NEAREST && b.z < NEAREST && c.z < NEAREST {
                continue;
            }
            if (b - a).cross(c - a).dot(-a) > 0.0 {
                continue; // its near side
            }
            let mut corner = [Shaded::default(); 3];
            for k in 0..3 {
                corner[k].at = grown[point_of(corners[k].position)];
                if let Some(uv) = usize::try_from(corners[k].uv).ok().and_then(|i| mesh.uvs.get(i)) {
                    (corner[k].u, corner[k].v) = (uv[0], uv[1]);
                    moved_corner(material, &mut corner[k].u, &mut corner[k].v);
                }
                corner[k].multiply = ink;
            }
            placer.place(&corner, material, corners[0].uv >= 0, Pass::Ink);
        }
    }
    let Placer { mut solid, mut clear, mut hidden, mut ink, bounds, .. } = placer;
    if solid.is_empty() && clear.is_empty() && ink.is_empty() {
        return None;
    }
    let region = [
        (bounds[0].floor().max(0.0) as i64).min(i64::from(width)) as i32,
        (bounds[1].floor().max(0.0) as i64).min(i64::from(height)) as i32,
        ((bounds[2].ceil() as i64).saturating_add(1)).clamp(0, i64::from(width)) as i32,
        ((bounds[3].ceil() as i64).saturating_add(1)).clamp(0, i64::from(height)) as i32,
    ];
    let (rw, rh) = (region[2] - region[0], region[3] - region[1]);
    if rw <= 0 || rh <= 0 {
        return None;
    }
    // See-through ones far to near, each laid over those behind it.
    clear.sort_by(|x, y| y.depth.partial_cmp(&x.depth).unwrap_or(std::cmp::Ordering::Equal));

    // In strips of rows, each strip its own samples, on every core.
    let strips = ((rh + STRIP_ROWS - 1) / STRIP_ROWS) as usize;
    let origin = (region[0], region[1]);
    let solid_in = bucket(&mut solid, origin, ss, (rw, rh), strips);
    let clear_in = bucket(&mut clear, origin, ss, (rw, rh), strips);
    let hidden_in = bucket(&mut hidden, origin, ss, (rw, rh), strips);
    let ink_in = bucket(&mut ink, origin, ss, (rw, rh), strips);

    let mut picture = vec![0u8; rw as usize * rh as usize * 4];
    let samples_wide = rw * ss;
    share::chunks_with(
        &mut picture,
        (STRIP_ROWS * rw) as usize * 4,
        || (Vec::new(), Vec::new(), Vec::new()),
        |(colour, depth, behind): &mut (Vec<f32>, Vec<f32>, Vec<f32>), strip, out| {
            let first_row = strip as i32 * STRIP_ROWS;
            let rows = STRIP_ROWS.min(rh - first_row);
            let count = samples_wide as usize * (rows * ss) as usize;
            colour.clear();
            colour.resize(count * 4, 0.0);
            depth.clear();
            depth.resize(count, 0.0);
            behind.clear();
            if !hidden_in[strip].is_empty() {
                behind.resize(count, 0.0);
            }
            let mut samples = Samples { from: first_row * ss, to: (first_row + rows) * ss, width: samples_wide, colour, depth, hidden: behind };
            for &k in &solid_in[strip] {
                rasterise(&solid[k], &mut samples, Pass::Solid);
            }
            for &k in &hidden_in[strip] {
                rasterise(&hidden[k], &mut samples, Pass::Hidden);
            }
            for &k in &ink_in[strip] {
                rasterise(&ink[k], &mut samples, Pass::Ink);
            }
            for &k in &clear_in[strip] {
                rasterise(&clear[k], &mut samples, Pass::Clear);
            }
            // Each pixel the mean of its samples.
            let share = 1.0 / (ss * ss) as f32;
            for row in 0..rows as usize {
                let line = &mut out[row * rw as usize * 4..(row + 1) * rw as usize * 4];
                for x in 0..rw as usize {
                    let mut sum = [0.0f32; 4];
                    for sy in 0..ss as usize {
                        let from = ((row * ss as usize + sy) * samples_wide as usize + x * ss as usize) * 4;
                        for c in samples.colour[from..from + ss as usize * 4].chunks_exact(4) {
                            for k in 0..4 {
                                sum[k] += c[k];
                            }
                        }
                    }
                    let alpha = clamped(sum[3] * share, 0.0, 1.0);
                    let byte = |v: f32| (v * 255.0 + 0.5) as u8;
                    line[x * 4..x * 4 + 4].copy_from_slice(&[
                        byte(clamped(sum[0] * share, 0.0, alpha)),
                        byte(clamped(sum[1] * share, 0.0, alpha)),
                        byte(clamped(sum[2] * share, 0.0, alpha)),
                        byte(alpha),
                    ]);
                }
            }
        },
    );
    let stride = width as usize * 4;
    let data = onto.data_mut();
    for y in 0..rh as usize {
        let from = &picture[y * rw as usize * 4..(y + 1) * rw as usize * 4];
        let start = (region[1] as usize + y) * stride + region[0] as usize * 4;
        for (d, s) in data[start..start + rw as usize * 4].chunks_exact_mut(4).zip(from.chunks_exact(4)) {
            blend(d, s);
        }
    }
    Some(region.map(|v| v as u32))
}

// ---- Shadows -------------------------------------------------------------------

/// How near a lamp a model's surfaces stand, seen from the lamp.
#[derive(Clone, Debug)]
pub struct Shadow {
    /// `size` by `size` depths along `ahead`, infinite where it is not.
    pub depth: Arc<Vec<f32>>,
    pub size: i32,
    pub parallel: bool,
    pub eye: V3,
    pub ahead: V3,
    pub right: V3,
    pub up: V3,
    pub focal: f32,
    pub middle: f32,
    pub spread: f32,
    pub bias: f32,
}

/// The depths kept, by a digest of where every point fell in the map: a frame
/// drawn in bands, or drawn again, makes each once.
struct KeptDepth {
    key: u64,
    used: u64,
    depth: Arc<Vec<f32>>,
}

static DEPTHS: Mutex<(u64, Vec<KeptDepth>)> = Mutex::new((0, Vec::new()));

/// Every kept depth and matcap let go.
pub fn forget() {
    DEPTHS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1.clear();
    *MATCAPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// A quick 64-bit digest of the words, on from `hash`.
fn digest(words: impl Iterator<Item = u64>, mut hash: u64) -> u64 {
    for word in words {
        hash = (hash ^ word).wrapping_mul(1_099_511_628_211);
        hash ^= hash >> 29;
    }
    hash
}

/// modelShadowCaster: model layer `li` at Main `frame` as a lamp (`kind`, at
/// `position`, shining along `direction`) sees it, its soft edge reaching
/// `softness` of the Main's pixels. None for Ambient, or a model that stands
/// nowhere in its light.
pub fn shadow_caster(f: &Frames, li: usize, frame: f64, kind: i32, position: V3, direction: V3, softness: f64) -> Option<Shadow> {
    if kind == core::AMBIENT {
        return None;
    }
    let l = f.scene.layers.get(li)?;
    let mesh = model_mesh(&l.path.to_str());
    if mesh.triangles.is_empty() || mesh.positions.is_empty() {
        return None;
    }
    // Only the parts it shows stand in the light's way.
    let shown = parts_shown(l, &mesh);
    if !mesh.triangles.iter().any(|t| shown[part_index(&mesh, t)]) {
        return None;
    }
    // The model as it is drawn then, in the Main.
    let posed = pose::pose_layer(f, li, &mesh, frame - l.start);
    let positions: &[V3] = posed.as_ref().map_or(&mesh.positions, |p| &p.positions);
    let world = mat4(&f.world_matrix(li, frame).mul(&fitted(l, &mesh)));
    let in_main: Vec<V3> = positions.par_iter().map(|&p| world.map(p)).collect();
    // The ball round it.
    let (mut low, mut high) = (V3::splat(1e30), V3::splat(-1e30));
    for p in in_main.iter().filter(|p| p.finite()) {
        low = low.min(*p);
        high = high.max(*p);
    }
    if !(low.x <= high.x) {
        return None;
    }
    let centre = (low + high) / 2.0;
    let radius = in_main.iter().filter(|p| p.finite()).fold(0.0f32, |r, &p| r.max((p - centre).length()));
    // Seen from the lamp toward it, or along the sun's light.
    let parallel = kind == core::SUN;
    let mut at_middle = 1.0f32;
    let (ahead, eye) = if parallel {
        let ahead = direction.normalized();
        (ahead, centre - ahead * (radius + 1.0))
    } else {
        let to_centre = centre - position;
        at_middle = to_centre.length();
        if !(at_middle > radius * 1.02 + 1e-3) {
            return None; // the lamp inside it, or at its skin
        }
        (to_centre / at_middle, position)
    };
    if !ahead.finite() || ahead.length_squared() < 0.5 {
        return None;
    }
    let helper = if ahead.y.abs() < 0.9 { V3::Y } else { V3::X };
    let right = helper.cross(ahead).normalized();
    let up = ahead.cross(right);
    // How far across it stands, in the Main's pixels at its middle's depth.
    let mut half = 0.0f32;
    for p in in_main.iter().filter(|p| p.finite()) {
        let q = *p - eye;
        let off = q.dot(right).abs().max(q.dot(up).abs());
        if parallel {
            half = half.max(off);
            continue;
        }
        let z = q.dot(ahead);
        if !(z > 1e-3) {
            return None;
        }
        half = half.max(off / z * at_middle);
    }
    // No finer than its softness lets a shadow show: a soft edge reaches a
    // texel and a half each way; a sharp one has 1024 texels across.
    let soft = softness.clamp(0.0, 2000.0) as f32;
    let wide = 2.0 * (half + 1.5 * soft + 1.0);
    let texel = (wide / 1024.0).max(soft / 1.5);
    let size = ((wide / texel.max(1e-6)).ceil() as i64).clamp(16, 1024) as i32;
    let texel = wide / size as f32;
    let middle = size as f32 / 2.0;
    let focal = if parallel { 1.0 / texel } else { at_middle / texel };
    let bias = (0.25 * texel).max(0.5) / if parallel { 1.0 } else { at_middle };
    let spread = soft / texel;
    // Every point in the map: across, in its pixels, and its depth.
    let mapped: Vec<V3> = in_main
        .par_iter()
        .map(|&p| {
            let q = p - eye;
            let z = q.dot(ahead);
            let scale = if parallel { focal } else { focal / z };
            v3(middle + scale * q.dot(right), middle + scale * q.dot(up), z)
        })
        .collect();
    let words = mapped.iter().flat_map(|p| [u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32), u64::from(p.z.to_bits())]);
    let mut key = digest(words, 1_469_598_103_934_665_603);
    let drawn_from = [Arc::as_ptr(&mesh) as u64, mesh.triangles.len() as u64, size as u64 * 2 + u64::from(parallel)];
    key = digest(drawn_from.into_iter(), key);
    key = digest(shown.iter().map(|&b| u64::from(b)), key); // which parts stand in the way
    let shadow = |depth: Arc<Vec<f32>>| Shadow { depth, size, parallel, eye, ahead, right, up, focal, middle, spread, bias };
    {
        let mut kept = DEPTHS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.0 += 1;
        let now = kept.0;
        if let Some(known) = kept.1.iter_mut().find(|k| k.key == key) {
            known.used = now;
            return Some(shadow(known.depth.clone()));
        }
    }
    // The nearest surface at each texel's middle: every triangle, both sides,
    // its depth carried across it as the lamp sees it.
    let side = size as usize;
    let mut depth = vec![f32::INFINITY; side * side];
    let bands = if rayon::current_num_threads() < 2 { 1 } else { 2 * share::processors() };
    let band = side.div_ceil(bands);
    share::chunks(&mut depth, band * side, |k, rows| {
        let row_from = (k * band) as i32;
        let row_to = row_from + (rows.len() / side) as i32;
        for triangle in &mesh.triangles {
            if !shown[part_index(&mesh, triangle)] {
                continue;
            }
            let [a, b, c] = triangle.corners.map(|corner| mapped[corner.position as usize]);
            if !a.finite() || !b.finite() || !c.finite() || (!parallel && !(a.z > 0.0 && b.z > 0.0 && c.z > 0.0)) {
                continue;
            }
            let (above, below) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
            let y0 = row_from.max((above - 0.5).max(-1.0).ceil() as i32);
            let y1 = (row_to - 1).min((below - 0.5).min(size as f32).floor() as i32);
            if y0 > y1 {
                continue;
            }
            let (leftmost, rightmost) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
            let x0 = 0.max((leftmost - 0.5).max(-1.0).ceil() as i32);
            let x1 = (size - 1).min((rightmost - 0.5).min(size as f32).floor() as i32);
            if x0 > x1 {
                continue;
            }
            let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            if !(area.abs() > 1e-12) {
                continue;
            }
            let inverse = 1.0 / area;
            let (da, db, dc) = if parallel { (a.z, b.z, c.z) } else { (1.0 / a.z, 1.0 / b.z, 1.0 / c.z) };
            for y in y0..=y1 {
                let py = y as f32 + 0.5;
                let row = &mut rows[(y - row_from) as usize * side..(y - row_from) as usize * side + side];
                for x in x0..=x1 {
                    let px = x as f32 + 0.5;
                    let wa = ((b.x - px) * (c.y - py) - (b.y - py) * (c.x - px)) * inverse;
                    let wb = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) * inverse;
                    let wc = 1.0 - wa - wb;
                    if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                        continue;
                    }
                    let carried = wa * da + wb * db + wc * dc;
                    let z = if parallel { carried } else { 1.0 / carried };
                    let cell = &mut row[x as usize];
                    if z < *cell {
                        *cell = z;
                    }
                }
            }
        }
    });
    let depth = Arc::new(depth);
    let mut kept = DEPTHS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.1.len() >= 8 {
        if let Some(oldest) = kept.1.iter().enumerate().min_by_key(|(_, k)| k.used).map(|(i, _)| i) {
            kept.1.remove(oldest);
        }
    }
    kept.0 += 1;
    let used = kept.0;
    kept.1.push(KeptDepth { key, used, depth: depth.clone() });
    Some(shadow(depth))
}
