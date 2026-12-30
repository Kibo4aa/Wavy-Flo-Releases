//! 3D Extrude (scene3d.cpp's drawExtrudeWalls): a 3D layer's outline given
//! depth. Every outline ring is pushed out along a bevel profile and back to
//! the depth; each stretch between one ring and the next is a quad seen
//! through the camera, dropped where it faces away, painted far to near in
//! the layer's side colour -- shaded by one light from above left, or lit
//! by the scene's lights -- each grown by three quarters of a pixel so
//! neighbours meet; from behind, the back is capped.
//!
//! The outline is the layer's as layerExtrudeOutline makes it: a shape's
//! filled outline, a text's letters (each where its animation puts it), the
//! box of anything else. A shape's stroke edge is not added to it yet.

use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, PathSegment, Pixmap, Transform as Sk};
use wavy_core::lights::{self as core, V3};
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::{slot, Color as QColor, Layer, Scene};

/// layerExtrudeDepth.
pub fn depth(l: &Layer, frames: &Frames, li: usize, t: f64) -> f64 {
    if !l.three_d {
        return 0.0;
    }
    frames.value(li, slot::EXTRUDE_DEPTH as i32, t).clamp(0.0, 100000.0)
}

/// A piece of outline, in the layer's space after its main transform, and
/// how solid it is.
pub struct Piece {
    pub path: Path,
    pub opacity: f64,
}

/// A path's contours as rings of points, curves cut into steps about a
/// pixel or two long at `seen` pixels a unit (toSubpathPolygons).
pub fn rings_of(path: &Path, seen: f64) -> Vec<Vec<(f64, f64)>> {
    let mut rings = Vec::new();
    let mut ring: Vec<(f64, f64)> = Vec::new();
    let mut last = (0.0, 0.0);
    let steps = |len: f64| ((len * seen / 2.0).ceil() as usize).clamp(1, 64);
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                if ring.len() > 1 {
                    rings.push(std::mem::take(&mut ring));
                }
                ring.clear();
                last = (f64::from(p.x), f64::from(p.y));
                ring.push(last);
            }
            PathSegment::LineTo(p) => {
                last = (f64::from(p.x), f64::from(p.y));
                ring.push(last);
            }
            PathSegment::QuadTo(c, p) => {
                let (c, e) = ((f64::from(c.x), f64::from(c.y)), (f64::from(p.x), f64::from(p.y)));
                let n = steps((c.0 - last.0).hypot(c.1 - last.1) + (e.0 - c.0).hypot(e.1 - c.1));
                for k in 1..=n {
                    let u = k as f64 / n as f64;
                    let v = 1.0 - u;
                    ring.push((v * v * last.0 + 2.0 * v * u * c.0 + u * u * e.0, v * v * last.1 + 2.0 * v * u * c.1 + u * u * e.1));
                }
                last = e;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let (a, b, e) = ((f64::from(c1.x), f64::from(c1.y)), (f64::from(c2.x), f64::from(c2.y)), (f64::from(p.x), f64::from(p.y)));
                let n = steps((a.0 - last.0).hypot(a.1 - last.1) + (b.0 - a.0).hypot(b.1 - a.1) + (e.0 - b.0).hypot(e.1 - b.1));
                for k in 1..=n {
                    let u = k as f64 / n as f64;
                    let v = 1.0 - u;
                    let w = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
                    ring.push((w.0 * last.0 + w.1 * a.0 + w.2 * b.0 + w.3 * e.0, w.0 * last.1 + w.1 * a.1 + w.2 * b.1 + w.3 * e.1));
                }
                last = e;
            }
            PathSegment::Close => {
                if ring.len() > 1 {
                    rings.push(std::mem::take(&mut ring));
                }
                ring.clear();
            }
        }
    }
    if ring.len() > 1 {
        rings.push(ring);
    }
    rings
}

/// textStrokeEdge's colour, the stroke a face is seen to end at; or
/// layerExtrudeSideColour's other answers.
pub fn side_colour(l: &Layer) -> [f32; 4] {
    if l.kind == "text" {
        if let Some(c) = crate::text::stroke_edge(l).map(|(_, _, c): (f64, i32, QColor)| c).filter(|c| c.valid) {
            return c.rgba_f();
        }
    } else if (l.kind == "shape" || crate::shapes::parametric(l)) && l.stroke_width > 0.0 && l.stroke_color.alpha >> 8 > 0 && !(l.shape_closed && l.stroke_mode == 0) {
        return l.stroke_color.rgba_f();
    }
    if l.color.valid {
        l.color.rgba_f()
    } else {
        [1.0; 4]
    }
}

fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

/// The inverse transpose of a matrix's upper 3x3 (normalMatrix), rows.
fn normal_matrix(m: &Matrix4) -> [[f64; 3]; 3] {
    let a = |r: usize, c: usize| f64::from(m.m[c][r]);
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(2, 1) * a(1, 2)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let d = 1.0 / det;
    // The cofactors over the determinant: the inverse, transposed.
    [
        [(a(1, 1) * a(2, 2) - a(2, 1) * a(1, 2)) * d, -(a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) * d, (a(1, 0) * a(2, 1) - a(2, 0) * a(1, 1)) * d],
        [-(a(0, 1) * a(2, 2) - a(0, 2) * a(2, 1)) * d, (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * d, -(a(0, 0) * a(2, 1) - a(2, 0) * a(0, 1)) * d],
        [(a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * d, -(a(0, 0) * a(1, 2) - a(1, 0) * a(0, 2)) * d, (a(0, 0) * a(1, 1) - a(1, 0) * a(0, 1)) * d],
    ]
}

fn apply(n: &[[f64; 3]; 3], v: (f64, f64, f64)) -> (f64, f64, f64) {
    (
        n[0][0] * v.0 + n[0][1] * v.1 + n[0][2] * v.2,
        n[1][0] * v.0 + n[1][1] * v.1 + n[1][2] * v.2,
        n[2][0] * v.0 + n[2][1] * v.1 + n[2][2] * v.2,
    )
}

fn unit(v: (f64, f64, f64)) -> (f64, f64, f64) {
    let len = (v.0 * v.0 + v.1 * v.1 + v.2 * v.2).sqrt();
    if len < 1e-12 {
        v
    } else {
        (v.0 / len, v.1 / len, v.2 / len)
    }
}

/// extrudeFrontFacesCamera: the face is toward the camera.
pub fn front_faces_camera(frames: &Frames, model: &Matrix4, frame: f64, centre: (f64, f64)) -> bool {
    let (view, _) = frames.camera_view(frame);
    let m = view.mul(model);
    let c = m.map([centre.0 as f32, centre.1 as f32, 0.0]);
    let d = m.map([centre.0 as f32, centre.1 as f32, 1.0]);
    (d[0] - c[0]) * c[0] + (d[1] - c[1]) * c[1] + (d[2] - c[2]) * c[2] > 0.0
}

/// What the walls need besides the outline.
pub struct Walls<'a> {
    pub l: &'a Layer,
    pub s: &'a Scene,
    pub frames: &'a Frames<'a>,
    pub li: usize,
    pub frame: f64,
    /// The copy's plane in the scene (repeaterCopyWorldMatrix).
    pub model: Matrix4,
    pub depth: f64,
    /// The Main's pixels: `view`, and how many a Main unit is.
    pub view: Sk,
    pub opacity: f64,
    pub back_cap: bool,
    pub centre: (f64, f64),
}

/// drawExtrudeWalls.
pub fn draw_walls(onto: &mut Pixmap, w: &Walls, pieces: &[Piece], lighting: Option<&crate::lights::SceneLighting>) {
    let (l, frames, li) = (w.l, w.frames, w.li);
    let t = w.frame - l.start;
    let depth = w.depth;
    if depth <= 0.0 || pieces.is_empty() {
        return;
    }
    let at = |index: usize| frames.value(li, index as i32, t);
    let shine = (at(slot::SURFACE_SHINE).clamp(0.0, 100.0) / 100.0) as f32;
    let gloss = (at(slot::SURFACE_GLOSS).clamp(0.0, 100.0) / 100.0) as f32;
    let (view, zoom) = frames.camera_view(w.frame);
    let m = view.mul(&w.model);
    let normals = normal_matrix(&m);
    let world_normals = normal_matrix(&w.model);
    let (cx, cy) = (f64::from(w.s.width) / 2.0, f64::from(w.s.height) / 2.0);
    let base = side_colour(l);
    let darkest = at(slot::EXTRUDE_SHADE).clamp(0.0, 100.0) / 100.0;
    let to_light = unit((-0.5, -0.7, -0.6));
    let bevel = at(slot::EXTRUDE_BEVEL).clamp(0.0, depth / 2.0);
    let round = at(slot::EXTRUDE_BEVEL_ROUND).clamp(0.0, 100.0) / 100.0;
    let origin = m.map([0.0, 0.0, 0.0]);
    let seen = if origin[2] > 1.0 {
        (zoom / f64::from(origin[2]) * at(slot::SCALE_X).abs().max(at(slot::SCALE_Y).abs())).clamp(0.25, 16.0)
    } else {
        1.0
    };
    // The bevel's profile: out and back, straight on, and in again.
    let mut profile: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    if bevel > 0.0 {
        let steps = if round > 0.0 { ((bevel * seen / 3.0) as i32).clamp(4, 24) } else { 1 };
        for k in 1..=steps {
            let u = f64::from(k) / f64::from(steps);
            let angle = u * std::f64::consts::PI / 2.0;
            profile.push(((1.0 - round) * u * bevel + round * bevel * angle.sin(), (1.0 - round) * u * bevel + round * bevel * (1.0 - angle.cos())));
        }
    }
    let leaning = profile.len();
    if profile.last().expect("one or more").1 < depth - bevel {
        let out = profile.last().expect("one or more").0;
        profile.push((out, depth - bevel));
    }
    for k in (0..leaning - 1).rev() {
        profile.push((profile[k].0, depth - profile[k].1));
    }
    let project = |v: [f32; 3]| (cx + zoom * f64::from(v[0]) / f64::from(v[2]), cy + zoom * f64::from(v[1]) / f64::from(v[2]));
    let mut light_view = lighting.map(|x| x.view());
    let own = li as i32;
    let colour_of = |normal_view: (f64, f64, f64), local: (f64, f64, f64), centre: [f32; 3], lv: &mut Option<core::Lighting>| -> [f32; 4] {
        if let Some(lighting) = lv.as_ref() {
            let wn = unit(apply(&world_normals, local));
            let p = w.model.map(centre);
            let amount = core::light_at(lighting, v3(p[0], p[1], p[2]), v3(wn.0 as f32, wn.1 as f32, wn.2 as f32), shine, gloss, own, 0.0);
            let ch = |c: f32, mul: f32, add: f32| (f64::from(c) * f64::from(mul) + f64::from(add)).clamp(0.0, 1.0) as f32;
            [
                ch(base[0], amount.multiply.x, amount.add.x),
                ch(base[1], amount.multiply.y, amount.add.y),
                ch(base[2], amount.multiply.z, amount.add.z),
                base[3],
            ]
        } else {
            let lightness = (normal_view.0 * to_light.0 + normal_view.1 * to_light.1 + normal_view.2 * to_light.2).max(0.0);
            let keep = 1.0 - darkest * (1.0 - lightness);
            [(f64::from(base[0]) * keep) as f32, (f64::from(base[1]) * keep) as f32, (f64::from(base[2]) * keep) as f32, base[3]]
        }
    };
    struct Wall {
        quad: [(f64, f64); 4],
        depth: f64,
        colour: [f32; 4],
    }
    let mut walls: Vec<Wall> = Vec::new();
    let mut caps: Vec<(PathBuilder, f64)> = Vec::new();
    for piece in pieces {
        for raw in &rings_of(&piece.path, seen) {
            let mut ring = raw.clone();
            if ring.len() > 1 {
                let (a, b) = (ring[0], ring[ring.len() - 1]);
                if (a.0 - b.0).hypot(a.1 - b.1) < 1e-9 {
                    ring.pop();
                }
            }
            let count = ring.len();
            if count < 3 {
                continue;
            }
            let mut area = 0.0;
            for i in 0..count {
                let (a, b) = (ring[i], ring[(i + 1) % count]);
                area += a.0 * b.1 - b.0 * a.1;
            }
            if area.abs() < 1e-9 {
                continue;
            }
            let orientation = if area > 0.0 { 1.0 } else { -1.0 };
            let outward = |e: (f64, f64)| {
                let len = e.0.hypot(e.1);
                if len < 1e-9 {
                    (0.0, 0.0)
                } else {
                    (e.1 * orientation / len, -e.0 * orientation / len)
                }
            };
            let push: Vec<(f64, f64)> = (0..count)
                .map(|i| {
                    let before = (ring[i].0 - ring[(i + count - 1) % count].0, ring[i].1 - ring[(i + count - 1) % count].1);
                    let after = (ring[(i + 1) % count].0 - ring[i].0, ring[(i + 1) % count].1 - ring[i].1);
                    let (n0, n1) = (outward(before), outward(after));
                    let sum = (n0.0 + n1.0, n0.1 + n1.1);
                    let len = sum.0.hypot(sum.1);
                    if len < 1e-6 {
                        return n1;
                    }
                    let sum = (sum.0 / len, sum.1 / len);
                    let cosine = 0.5f64.max(sum.0 * n1.0 + sum.1 * n1.1);
                    (sum.0 / cosine, sum.1 / cosine)
                })
                .collect();
            let point3 = |i: usize, step: (f64, f64)| {
                let (p, d) = (ring[i % count], push[i % count]);
                [(p.0 + d.0 * step.0) as f32, (p.1 + d.1 * step.0) as f32, step.1 as f32]
            };
            if w.back_cap {
                let mut whole = true;
                let mut projected = Vec::with_capacity(count);
                for i in 0..count {
                    let v = m.map(point3(i, *profile.last().expect("one or more")));
                    if v[2] <= 1.0 {
                        whole = false;
                        break;
                    }
                    projected.push(project(v));
                }
                if whole {
                    if caps.last().map_or(true, |c| c.1 != piece.opacity) {
                        caps.push((PathBuilder::new(), piece.opacity));
                    }
                    let pb = &mut caps.last_mut().expect("just made").0;
                    for (k, p) in projected.iter().enumerate() {
                        if k == 0 {
                            pb.move_to(p.0 as f32, p.1 as f32);
                        } else {
                            pb.line_to(p.0 as f32, p.1 as f32);
                        }
                    }
                    pb.close();
                }
            }
            for k in 0..profile.len() - 1 {
                for i in 0..count {
                    let (r0, r1) = (ring[i], ring[(i + 1) % count]);
                    if (r1.0 - r0.0).hypot(r1.1 - r0.1) < 1e-6 {
                        continue;
                    }
                    let (a0, b0, a1, b1) = (point3(i, profile[k]), point3(i + 1, profile[k]), point3(i, profile[k + 1]), point3(i + 1, profile[k + 1]));
                    let v = [m.map(a0), m.map(b0), m.map(b1), m.map(a1)];
                    if v.iter().any(|p| p[2] <= 1.0) {
                        continue;
                    }
                    // Outward along the edge, then down its slope.
                    let e1 = (f64::from(b0[0] - a0[0]), f64::from(b0[1] - a0[1]), f64::from(b0[2] - a0[2]));
                    let e2 = (f64::from(a1[0] - a0[0]), f64::from(a1[1] - a0[1]), f64::from(a1[2] - a0[2]));
                    let local = (
                        (e1.1 * e2.2 - e1.2 * e2.1) * orientation,
                        (e1.2 * e2.0 - e1.0 * e2.2) * orientation,
                        (e1.0 * e2.1 - e1.1 * e2.0) * orientation,
                    );
                    let n = apply(&normals, local);
                    if n.0 * n.0 + n.1 * n.1 + n.2 * n.2 < 1e-12 {
                        continue;
                    }
                    let n = unit(n);
                    if n.0 * -f64::from(v[0][0]) + n.1 * -f64::from(v[0][1]) + n.2 * -f64::from(v[0][2]) <= 0.0 {
                        continue;
                    }
                    let centre = [(a0[0] + b0[0] + a1[0] + b1[0]) / 4.0, (a0[1] + b0[1] + a1[1] + b1[1]) / 4.0, (a0[2] + b0[2] + a1[2] + b1[2]) / 4.0];
                    let mut colour = colour_of(n, local, centre, &mut light_view);
                    if piece.opacity < 1.0 {
                        colour[3] = (f64::from(colour[3]) * piece.opacity) as f32;
                    }
                    walls.push(Wall {
                        quad: [project(v[0]), project(v[1]), project(v[2]), project(v[3])],
                        depth: (f64::from(v[0][2]) + f64::from(v[1][2]) + f64::from(v[2][2]) + f64::from(v[3][2])) / 4.0,
                        colour,
                    });
                }
            }
        }
    }
    if walls.is_empty() && caps.is_empty() {
        return;
    }
    walls.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
    // The back's colour: lit as a wall facing straight back would be.
    let cap_colour = if caps.is_empty() {
        base
    } else {
        let n = unit((normals[0][2], normals[1][2], normals[2][2]));
        colour_of(n, (0.0, 0.0, 1.0), [w.centre.0 as f32, w.centre.1 as f32, depth as f32], &mut light_view)
    };
    let opacity = w.opacity.clamp(0.0, 1.0) as f32;
    let det = f64::from((w.view.sx * w.view.sy - w.view.kx * w.view.ky).abs()).sqrt();
    let grow = 0.75 / det.max(1e-6);
    let paint_of = |c: [f32; 4]| {
        let mut p = Paint { anti_alias: true, ..Paint::default() };
        p.set_color(Color::from_rgba(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), (c[3] * opacity).clamp(0.0, 1.0)).unwrap_or(Color::BLACK));
        p
    };
    for wall in &walls {
        let q = wall.quad;
        let mut area = 0.0;
        for i in 0..4 {
            area += q[i].0 * q[(i + 1) % 4].1 - q[(i + 1) % 4].0 * q[i].1;
        }
        if area.abs() < 1e-12 {
            continue;
        }
        let side = if area > 0.0 { 1.0 } else { -1.0 };
        let outward = |e: (f64, f64)| {
            let len = e.0.hypot(e.1);
            if len < 1e-12 {
                (0.0, 0.0)
            } else {
                (e.1 * side / len, -e.0 * side / len)
            }
        };
        let mut pb = PathBuilder::new();
        for i in 0..4 {
            let n0 = outward((q[i].0 - q[(i + 3) % 4].0, q[i].1 - q[(i + 3) % 4].1));
            let n1 = outward((q[(i + 1) % 4].0 - q[i].0, q[(i + 1) % 4].1 - q[i].1));
            let dot = n0.0 * n1.0 + n0.1 * n1.1;
            let k = grow / 0.25f64.max(1.0 + dot);
            let (x, y) = ((q[i].0 + (n0.0 + n1.0) * k) as f32, (q[i].1 + (n0.1 + n1.1) * k) as f32);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            onto.fill_path(&path, &paint_of(wall.colour), FillRule::Winding, w.view, None);
        }
    }
    for (pb, piece_opacity) in caps {
        let mut c = cap_colour;
        c[3] = (f64::from(c[3]) * piece_opacity) as f32;
        if let Some(path) = pb.finish() {
            onto.fill_path(&path, &paint_of(c), FillRule::Winding, w.view, None);
        }
    }
}
