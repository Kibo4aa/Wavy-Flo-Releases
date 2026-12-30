//! The picture's mesh: an even lattice of near-equilateral triangles kept
//! wherever the picture, grown by a few pixels, has coverage (plugins/sway/
//! mesh.cpp). Even triangles keep the as-rigid-as-possible solve well
//! conditioned; the picture's own alpha gives the soft edge.

use super::clamp;
use super::vec::{cross, dot, length2, lerp, Vec2};

/// Straight RGBA, rows `width * 4` bytes, top row first (wp::Image).
#[derive(Clone, Copy)]
pub struct Image<'a> {
    pub width: i32,
    pub height: i32,
    pub rgba: &'a [u8],
}

impl Image<'_> {
    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0 || self.rgba.is_empty()
    }
    fn alpha(&self, x: i32, y: i32) -> u8 {
        self.rgba[(y as usize * self.width as usize + x as usize) * 4 + 3]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MeshSettings {
    /// Triangle side in layer pixels; 0 works it out.
    pub spacing: f64,
    /// Pixels grown round the opaque area.
    pub padding: i32,
    /// Alpha above this (0..255) counts as picture.
    pub alpha_threshold: i32,
}

impl Default for MeshSettings {
    fn default() -> Self {
        MeshSettings { spacing: 0.0, padding: 6, alpha_threshold: 10 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Vertex positions, layer pixels.
    pub rest: Vec<Vec2>,
    pub tris: Vec<[i32; 3]>,
    /// Per vertex: the connected piece it belongs to.
    pub island: Vec<i32>,
    pub island_count: i32,
    pub spacing: f64,
}

impl Mesh {
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }
}

/// sqrt(3)/4: the area of a unit equilateral triangle.
const TRI_AREA: f64 = 0.4330127018922193;
const TARGET_TRIANGLES: f64 = 2200.0;

fn find_root(parent: &mut [i32], mut a: i32) -> i32 {
    while parent[a as usize] != a {
        parent[a as usize] = parent[parent[a as usize] as usize];
        a = parent[a as usize];
    }
    a
}

pub fn auto_mesh_spacing(img: &Image, threshold: i32) -> f64 {
    if img.is_empty() {
        return 20.0;
    }
    let n = img.width as usize * img.height as usize;
    let opaque = img.rgba[..n * 4].chunks_exact(4).filter(|p| i32::from(p[3]) > threshold).count();
    if opaque == 0 {
        return 20.0;
    }
    clamp((opaque as f64 / (TRI_AREA * TARGET_TRIANGLES)).sqrt(), 5.0, 400.0)
}

// std::min({..}) and std::max({..}) of three: the first of the smallest (largest).
fn min3(a: f64, b: f64, c: f64) -> f64 {
    let mut m = a;
    if b < m {
        m = b;
    }
    if c < m {
        m = c;
    }
    m
}
fn max3(a: f64, b: f64, c: f64) -> f64 {
    let mut m = a;
    if m < b {
        m = b;
    }
    if m < c {
        m = c;
    }
    m
}

pub fn build_mesh(img: &Image, settings: &MeshSettings) -> Mesh {
    let mut m = Mesh::default();
    if img.is_empty() {
        return m;
    }
    let (w, h) = (img.width, img.height);
    let pad = settings.padding.clamp(0, 64);
    let thr = settings.alpha_threshold.clamp(0, 254);
    let mut s = if settings.spacing > 0.0 { settings.spacing } else { auto_mesh_spacing(img, thr) };
    s = clamp(s, 3.0, 4000.0);

    // Coverage grown by `pad`, on a domain `pad` larger than the picture all round.
    let (ew, eh) = (w + 2 * pad, h + 2 * pad);
    let stride = ew as usize;
    let mut base = vec![0u8; stride * eh as usize];
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if i32::from(img.alpha(x, y)) > thr {
                base[(y + pad) as usize * stride + (x + pad) as usize] = 1;
                any = true;
            }
        }
    }
    if !any {
        return m;
    }
    let mask = if pad > 0 {
        let mut tmp = vec![0u8; base.len()];
        let mut mask = vec![0u8; base.len()];
        let mut pre = vec![0i32; stride.max(eh as usize) + 1];
        for y in 0..eh as usize {
            pre[0] = 0;
            for x in 0..stride {
                pre[x + 1] = pre[x] + i32::from(base[y * stride + x]);
            }
            for x in 0..ew {
                let (lo, hi) = (0.max(x - pad) as usize, (ew - 1).min(x + pad) as usize);
                tmp[y * stride + x as usize] = u8::from(pre[hi + 1] - pre[lo] > 0);
            }
        }
        for x in 0..stride {
            pre[0] = 0;
            for y in 0..eh as usize {
                pre[y + 1] = pre[y] + i32::from(tmp[y * stride + x]);
            }
            for y in 0..eh {
                let (lo, hi) = (0.max(y - pad) as usize, (eh - 1).min(y + pad) as usize);
                mask[y as usize * stride + x] = u8::from(pre[hi + 1] - pre[lo] > 0);
            }
        }
        mask
    } else {
        base
    };

    // An integral image, so a triangle over nothing is passed over quickly.
    let istride = stride + 1;
    let mut integral = vec![0i32; istride * (eh as usize + 1)];
    for y in 0..eh as usize {
        let mut row = 0i32;
        for x in 0..stride {
            row += i32::from(mask[y * stride + x]);
            integral[(y + 1) * istride + x + 1] = integral[y * istride + x + 1] + row;
        }
    }
    // [x0, x1) x [y0, y1), in the mask's coordinates.
    let rect_sum = |x0: i32, y0: i32, x1: i32, y1: i32| -> i32 {
        let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
        integral[y1 * istride + x1] - integral[y0 * istride + x1] - integral[y1 * istride + x0] + integral[y0 * istride + x0]
    };

    let (mut bx0, mut by0, mut bx1, mut by1) = (ew, eh, -1, -1);
    for y in 0..eh {
        for x in 0..ew {
            if mask[y as usize * stride + x as usize] != 0 {
                bx0 = bx0.min(x);
                bx1 = bx1.max(x);
                by0 = by0.min(y);
                by1 = by1.max(y);
            }
        }
    }

    // Keep the lattice to a sane size.
    loop {
        let dy = s * 3f64.sqrt() / 2.0;
        let cells = (f64::from(bx1 - bx0 + 1) / s + 3.0) * (f64::from(by1 - by0 + 1) / dy + 3.0) * 2.0;
        if cells <= 120000.0 {
            break;
        }
        s *= 1.25;
    }
    let dy = s * 3f64.sqrt() / 2.0;
    // The lattice's origin, in layer pixels.
    let ox = f64::from(bx0 - pad) - s;
    let oy = f64::from(by0 - pad) - dy;
    let nx = ((f64::from(bx1 + 1 - pad) - ox) / s).ceil() as i32 + 2;
    let ny = ((f64::from(by1 + 1 - pad) - oy) / dy).ceil() as i32 + 2;

    let lattice = |i: i32, j: i32| {
        Vec2::new(ox + f64::from(i) * s + (if (j & 1) != 0 { s * 0.5 } else { 0.0 }), oy + f64::from(j) * dy)
    };
    let mut vid = vec![-1i32; (nx as usize + 1) * (ny as usize + 1)];
    let padf = f64::from(pad);

    let covered = |a: Vec2, b: Vec2, c: Vec2| -> bool {
        let (minx, maxx) = (min3(a.x, b.x, c.x) + padf, max3(a.x, b.x, c.x) + padf);
        let (miny, maxy) = (min3(a.y, b.y, c.y) + padf, max3(a.y, b.y, c.y) + padf);
        let (x0, x1) = (0.max(minx.floor() as i32), ew.min(maxx.ceil() as i32 + 1));
        let (y0, y1) = (0.max(miny.floor() as i32), eh.min(maxy.ceil() as i32 + 1));
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        if rect_sum(x0, y0, x1, y1) == 0 {
            return false;
        }
        let area = cross(b - a, c - a);
        for py in y0..y1 {
            let row = &mask[py as usize * stride..(py as usize + 1) * stride];
            for px in x0..x1 {
                if row[px as usize] == 0 {
                    continue;
                }
                let p = Vec2::new(f64::from(px) + 0.5 - padf, f64::from(py) + 0.5 - padf);
                let (w0, w1, w2) = (cross(b - p, c - p), cross(c - p, a - p), cross(a - p, b - p));
                if if area > 0.0 { w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 } else { w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0 } {
                    return true;
                }
            }
        }
        false
    };

    let mut try_tri = |ia: i32, ja: i32, ib: i32, jb: i32, ic: i32, jc: i32| {
        let (a, b, c) = (lattice(ia, ja), lattice(ib, jb), lattice(ic, jc));
        if !covered(a, b, c) {
            return;
        }
        let mut vertex = |i: i32, j: i32| {
            let slot = &mut vid[j as usize * (nx as usize + 1) + i as usize];
            if *slot < 0 {
                *slot = m.rest.len() as i32;
                m.rest.push(lattice(i, j));
            }
            *slot
        };
        let va = vertex(ia, ja);
        let mut vb = vertex(ib, jb);
        let mut vc = vertex(ic, jc);
        if cross(b - a, c - a) < 0.0 {
            std::mem::swap(&mut vb, &mut vc);
        }
        m.tris.push([va, vb, vc]);
    };
    for j in 0..ny {
        for i in 0..nx {
            if (j & 1) == 0 {
                try_tri(i, j, i + 1, j, i, j + 1);
                try_tri(i + 1, j, i + 1, j + 1, i, j + 1);
            } else {
                try_tri(i, j, i + 1, j + 1, i, j + 1);
                try_tri(i, j, i + 1, j, i + 1, j + 1);
            }
        }
    }

    // Islands: the pieces joined through shared vertices.
    let nv = m.rest.len();
    let mut parent: Vec<i32> = (0..nv as i32).collect();
    for t in &m.tris {
        let r0 = find_root(&mut parent, t[0]);
        let r1 = find_root(&mut parent, t[1]);
        let r2 = find_root(&mut parent, t[2]);
        parent[r1 as usize] = r0;
        let r = find_root(&mut parent, r2);
        parent[r as usize] = r0;
    }
    let mut label = vec![-1i32; nv];
    m.island = vec![0; nv];
    let mut count = 0;
    for v in 0..nv {
        let r = find_root(&mut parent, v as i32) as usize;
        if label[r] < 0 {
            label[r] = count;
            count += 1;
        }
        m.island[v] = label[r];
    }
    m.island_count = count;
    m.spacing = s;
    m
}

/// Barycentric weights of `p` in triangle (a, b, c); none for a degenerate triangle.
pub fn barycentric(a: Vec2, b: Vec2, c: Vec2, p: Vec2) -> Option<[f64; 3]> {
    let d = cross(b - a, c - a);
    if d.abs() < 1e-12 {
        return None;
    }
    let s = cross(p - a, c - a) / d;
    let t = cross(b - a, p - a) / d;
    Some([1.0 - s - t, s, t])
}

/// The closest point to `p` on segment ab, as a share of the way from a.
fn segment_param(a: Vec2, b: Vec2, p: Vec2) -> f64 {
    let d = b - a;
    let l2 = length2(d);
    if l2 < 1e-18 {
        return 0.0;
    }
    super::vec::clampd(dot(p - a, d) / l2, 0.0, 1.0)
}

/// The triangle with the point nearest `p`, and that point's barycentric
/// weights in it -- unchanged from `bary` when there is no triangle.
pub fn nearest_triangle(pos: &[Vec2], tris: &[[i32; 3]], p: Vec2, bary: &mut [f64; 3]) -> i32 {
    let mut best = -1;
    let mut best_d = 1e300;
    for (i, t) in tris.iter().enumerate() {
        let v = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
        if let Some(w) = barycentric(v[0], v[1], v[2], p) {
            if w[0] >= 0.0 && w[1] >= 0.0 && w[2] >= 0.0 {
                *bary = w;
                return i as i32;
            }
        }
        for e in 0..3 {
            let (ia, ib) = (e, (e + 1) % 3);
            let s = segment_param(v[ia], v[ib], p);
            let q = lerp(v[ia], v[ib], s);
            let d = length2(q - p);
            if d < best_d {
                best_d = d;
                best = i as i32;
                let mut ww = [0.0; 3];
                ww[ia] = 1.0 - s;
                ww[ib] = s;
                *bary = ww;
            }
        }
    }
    best
}

pub fn bary_point(pos: &[Vec2], t: &[i32; 3], b: &[f64; 3]) -> Vec2 {
    pos[t[0] as usize] * b[0] + pos[t[1] as usize] * b[1] + pos[t[2] as usize] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(size: i32, radius: f64) -> Vec<u8> {
        let mut px = vec![0u8; (size * size * 4) as usize];
        for y in 0..size {
            for x in 0..size {
                let (dx, dy) = (f64::from(x) - f64::from(size) / 2.0, f64::from(y) - f64::from(size) / 2.0);
                if dx * dx + dy * dy < radius * radius {
                    px[((y * size + x) * 4 + 3) as usize] = 255;
                }
            }
        }
        px
    }

    #[test]
    fn a_disc_becomes_one_island_of_even_triangles() {
        let px = disc(120, 50.0);
        let mesh = build_mesh(&Image { width: 120, height: 120, rgba: &px }, &MeshSettings::default());
        assert!(mesh.tris.len() > 200, "{}", mesh.tris.len());
        assert_eq!(mesh.island_count, 1);
        for t in &mesh.tris {
            let (a, b, c) = (mesh.rest[t[0] as usize], mesh.rest[t[1] as usize], mesh.rest[t[2] as usize]);
            assert!(cross(b - a, c - a) > 0.0, "every triangle turns the same way");
        }
    }

    #[test]
    fn nothing_opaque_is_no_mesh() {
        let px = vec![0u8; 16 * 16 * 4];
        assert!(build_mesh(&Image { width: 16, height: 16, rgba: &px }, &MeshSettings::default()).is_empty());
    }
}
