//! Picture Projection (scene3d.cpp's layerPictureProjection and
//! projectPictureOntoImage): a picture cast onto a 3D layer's face from a
//! camera, as a projector would cast it. Each pixel of the face shows what
//! the camera's ray through that point of the layer's plane carries --
//! nothing behind the camera or beyond the picture's edges.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;
use wavy_core::project::Layer;
use wavy_gpu::Still;

/// layerCanBeProjected: what a picture can be cast from, a layer that draws
/// one of its own.
pub fn can_be_projected(l: &Layer) -> bool {
    !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty" | b"effect" | b"group" | b"model" | b"particles") && !l.is_structure()
}

/// layerCanShowProjection: what a picture can be cast onto -- a 3D layer
/// that is one flat face, as Depth Fog falls on.
pub fn can_show(l: &Layer) -> bool {
    crate::fog::can_take(l)
}

/// What a layer showing a cast picture needs to draw it at a frame.
pub struct Cast {
    /// The picture's layer on its own, premultiplied.
    pub picture: Arc<Still>,
    /// Where a point of the camera's frame lies on it.
    pub frame_to_picture: Transform,
    /// The camera as it stood: the Main to it, x right, y down, z ahead.
    pub view: Matrix4,
    pub zoom: f64,
    pub centre: (f64, f64),
    pub opacity: f32,
    /// The layer's own picture stays where none is cast.
    pub keep_own: bool,
}

/// The cast picture's premultiplied colour at (x, y) of its pixels, 0..1,
/// read between the four nearest: nothing beyond its edges, so they come in
/// soft.
fn colour_at(picture: &[u8], wide: i64, tall: i64, x: f64, y: f64) -> [f32; 4] {
    let mut colour = [0.0f32; 4];
    let (sx, sy) = (x - 0.5, y - 0.5);
    if !(sx > -1.0) || !(sy > -1.0) || !(sx < wide as f64) || !(sy < tall as f64) {
        return colour;
    }
    let (x0, y0) = (sx.floor() as i64, sy.floor() as i64);
    let (fx, fy) = ((sx - x0 as f64) as f32, (sy - y0 as f64) as f32);
    let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    for (k, weight) in weights.into_iter().enumerate() {
        let (px, py) = (x0 + (k as i64 & 1), y0 + (k as i64 >> 1));
        if px < 0 || py < 0 || px >= wide || py >= tall || !(weight > 0.0) {
            continue;
        }
        let at = ((py * wide + px) * 4) as usize;
        for c in 0..4 {
            colour[c] += weight * f32::from(picture[at + c]);
        }
    }
    colour.map(|v| v / 255.0)
}

/// projectPictureOntoImage: the cast picture laid on a layer's face, drawn
/// into `face` as `local_to_device` places the layer's plane and `world`
/// stands it in the Main -- as solid as the face is there, over the face's
/// own picture or in its place.
pub fn cast_onto(face: &mut Pixmap, local_to_device: &Transform, world: &Matrix4, cast: &Cast) {
    let Some(m) = local_to_device.inverted() else {
        // Seen edge on: no point of it to cast onto.
        if !cast.keep_own {
            face.fill(tiny_skia::Color::TRANSPARENT);
        }
        return;
    };
    let seen = cast.view.mul(world);
    let mut a = [[0.0f64; 3]; 3];
    for (row, out) in a.iter_mut().enumerate() {
        *out = [f64::from(seen.at(row, 0)), f64::from(seen.at(row, 1)), f64::from(seen.at(row, 3))];
    }
    let f = &cast.frame_to_picture;
    let (wide, tall) = (i64::from(cast.picture.width()), i64::from(cast.picture.height()));
    let picture = cast.picture.data();
    let stride = face.width() as usize * 4;
    let (m11, m12, m13, m21, m22, m23, dx, dy, m33) = (m.m11(), m.m12(), m.m13(), m.m21(), m.m22(), m.m23(), m.dx(), m.dy(), m.m33());
    let (f11, f12, f13, f21, f22, f23, fdx, fdy, f33) = (f.m11(), f.m12(), f.m13(), f.m21(), f.m22(), f.m23(), f.dx(), f.dy(), f.m33());
    let (centre, zoom, opacity, keep_own) = (cast.centre, cast.zoom, cast.opacity, cast.keep_own);
    crate::share::each_row(face.data_mut(), stride, stride / 4, |y, row| {
        let yc = y as f64 + 0.5;
        let (wy, uy, vy) = (m23 * yc + m33, m21 * yc + dx, m22 * yc + dy);
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let solid = f32::from(p[3]);
            if solid <= 0.0 {
                continue;
            }
            let xc = x as f64 + 0.5;
            let (u, v, w) = (m11 * xc + uy, m12 * xc + vy, m13 * xc + wy);
            let mut colour = [0.0f32; 4];
            if w.abs() > 1e-12 {
                let cx = a[0][0] * u + a[0][1] * v + a[0][2] * w;
                let cy = a[1][0] * u + a[1][1] * v + a[1][2] * w;
                let cz = a[2][0] * u + a[2][1] * v + a[2][2] * w;
                // Ahead of the camera, as a point it frames is.
                if cz / w > 1.0 {
                    let (px, py) = (centre.0 + zoom * cx / cz, centre.1 + zoom * cy / cz);
                    let pw = f13 * px + f23 * py + f33;
                    if pw.abs() > 1e-12 {
                        colour = colour_at(picture, wide, tall, (f11 * px + f21 * py + fdx) / pw, (f12 * px + f22 * py + fdy) / pw);
                    }
                }
            }
            let cover = colour[3] * opacity;
            let keep = if keep_own { 1.0 - cover } else { 0.0 };
            let alpha = if keep_own { solid } else { solid * cover };
            let mixed: [f32; 3] = std::array::from_fn(|c| colour[c] * opacity * solid + f32::from(p[c]) * keep);
            let held = (alpha.clamp(0.0, 255.0) + 0.5) as u8;
            let most = f32::from(held);
            for c in 0..3 {
                p[c] = (mixed[c].clamp(0.0, most) + 0.5) as u8;
            }
            p[3] = held;
        }
    });
}
