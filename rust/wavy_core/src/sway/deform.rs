//! Pins that carry a mesh (plugins/sway/deform.cpp): pinned points reach their
//! targets while every triangle stays as close to rigid as it can.
//!
//! First (Igarashi, Moscovich and Hughes 2005) a linear energy that turns
//! triangles right but may scale them; then a few as-rigid-as-possible rounds
//! -- a rotation fitted to each triangle, the edge Laplacian solved -- take the
//! scaling out. Both matrices hang only on the mesh and on which points are
//! pinned, so they are factorised once, and a frame is a few substitutions.
//! A piece of the mesh with no pin stays put, one with one pin follows it, one
//! with two or more is solved.

use super::mesh::Mesh;
use super::sparse::{rcm_order, EnvelopeCholesky, SymSparse};
use super::vec::{cross, dot, length, length2, perp, rotate_cs, Vec2};

const PIN_WEIGHT: f64 = 1e4;
const REGULAR: f64 = 1e-9;

/// A pin bound to the rest mesh: its triangle, its weights in it, the point.
#[derive(Clone, Copy, Debug, Default)]
pub struct PinBind {
    pub tri: i32,
    pub b: [f64; 3],
    pub rest: Vec2,
}

impl PinBind {
    pub fn valid(&self) -> bool {
        self.tri >= 0
    }
}

#[derive(Clone, Default)]
pub struct Deformer {
    built: bool,
    solvable: bool,
    iterations: i32,
    rest: Vec<Vec2>,
    tris: Vec<[i32; 3]>,
    island: Vec<i32>,
    pins: Vec<PinBind>,
    /// Per island: 0 at rest, 1 following one pin, 2 solved.
    mode: Vec<i32>,
    /// Per island: the pin it follows, in mode 1.
    island_pin: Vec<i32>,
    /// Vertex to unknown, -1 when not solved.
    local: Vec<i32>,
    n_local: usize,
    solve_tris: Vec<usize>,
    solve_pins: Vec<usize>,
    g: EnvelopeCholesky,
    h: EnvelopeCholesky,
}

impl Deformer {
    pub fn is_built(&self) -> bool {
        self.built
    }

    pub fn build(&mut self, mesh: &Mesh, pins: &[PinBind], iterations: i32) {
        *self = Deformer::default();
        self.iterations = iterations.max(0);
        self.rest = mesh.rest.clone();
        self.tris = mesh.tris.clone();
        self.island = mesh.island.clone();
        self.pins = pins.to_vec();
        self.built = true;
        let nv = self.rest.len();
        let ni = mesh.island_count.max(0) as usize;
        self.mode = vec![0; ni];
        self.island_pin = vec![-1; ni];

        let usable = |p: &PinBind, tris: &[[i32; 3]]| p.valid() && (p.tri as usize) < tris.len();
        let mut per_island: Vec<Vec<usize>> = vec![Vec::new(); ni];
        for (p, pin) in self.pins.iter().enumerate() {
            if !usable(pin, &self.tris) {
                continue;
            }
            let isl = self.island[self.tris[pin.tri as usize][0] as usize];
            if isl >= 0 && (isl as usize) < ni {
                per_island[isl as usize].push(p);
            }
        }
        for (i, ps) in per_island.iter().enumerate() {
            if ps.is_empty() {
                continue;
            }
            self.island_pin[i] = ps[0] as i32;
            self.mode[i] = 1;
            let mut a = 0;
            while a < ps.len() && self.mode[i] == 1 {
                for b in a + 1..ps.len() {
                    if length(self.pins[ps[a]].rest - self.pins[ps[b]].rest) > 0.5 {
                        self.mode[i] = 2;
                        break;
                    }
                }
                a += 1;
            }
        }

        self.local = vec![-1; nv];
        for v in 0..nv {
            if self.mode[self.island[v] as usize] == 2 {
                self.local[v] = self.n_local as i32;
                self.n_local += 1;
            }
        }
        for (t, tri) in self.tris.iter().enumerate() {
            if self.local[tri[0] as usize] >= 0 {
                self.solve_tris.push(t);
            }
        }
        for (p, pin) in self.pins.iter().enumerate() {
            if usable(pin, &self.tris) && self.local[self.tris[pin.tri as usize][0] as usize] >= 0 {
                self.solve_pins.push(p);
            }
        }
        if self.n_local == 0 {
            return;
        }
        let n = self.n_local;
        let local = |v: i32| self.local[v as usize];

        // The order, from the vertices' graph; the coupled x and y keep together.
        let mut adj: Vec<Vec<i32>> = vec![Vec::new(); n];
        for &t in &self.solve_tris {
            let tr = self.tris[t];
            for a in 0..3 {
                for b in 0..3 {
                    if a != b {
                        adj[local(tr[a]) as usize].push(local(tr[b]));
                    }
                }
            }
        }
        for a in adj.iter_mut() {
            a.sort_unstable();
            a.dedup();
        }
        let vorder = rcm_order(&adj);
        let gperm: Vec<i32> = vorder.iter().flat_map(|&v| [2 * v, 2 * v + 1]).collect();

        let mut g = SymSparse::new(2 * n);
        let mut h = SymSparse::new(n);
        // First: each triangle's third vertex keeps its place in the frame of
        // the opposite edge (x01 along it, y01 across it), for all three edges.
        for &t in &self.solve_tris {
            let tr = self.tris[t];
            for r in 0..3 {
                let (vi, vj, vk) = (tr[r] as usize, tr[(r + 1) % 3] as usize, tr[(r + 2) % 3] as usize);
                let e = self.rest[vj] - self.rest[vi];
                let d = self.rest[vk] - self.rest[vi];
                let l2 = length2(e);
                if l2 < 1e-18 {
                    continue;
                }
                let x01 = dot(d, e) / l2;
                let y01 = dot(d, perp(e)) / l2;
                // residual = v_k + Ai v_i + Aj v_j, perp as the matrix [[0, -1], [1, 0]]
                let ai = [[x01 - 1.0, -y01], [y01, x01 - 1.0]];
                let aj = [[-x01, y01], [-y01, -x01]];
                let ak = [[1.0, 0.0], [0.0, 1.0]];
                let m = [ai, aj, ak];
                let li = [self.local[vi], self.local[vj], self.local[vk]];
                for p in 0..3 {
                    for q in 0..3 {
                        for a in 0..2 {
                            for b in 0..2 {
                                let s = m[p][0][a] * m[q][0][b] + m[p][1][a] * m[q][1][b];
                                if s != 0.0 {
                                    g.add(2 * li[p] + a as i32, 2 * li[q] + b as i32, s);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Rigidity: the edge Laplacian.
        for &t in &self.solve_tris {
            let tr = self.tris[t];
            for r in 0..3 {
                let (a, b) = (local(tr[r]), local(tr[(r + 1) % 3]));
                h.add(a, a, 1.0);
                h.add(b, b, 1.0);
                h.add(a, b, -1.0);
                h.add(b, a, -1.0);
            }
        }
        // The pins, stiff soft constraints on barycentric points.
        for &p in &self.solve_pins {
            let pb = self.pins[p];
            let tr = self.tris[pb.tri as usize];
            for a in 0..3 {
                for b in 0..3 {
                    let w = PIN_WEIGHT * pb.b[a] * pb.b[b];
                    if w == 0.0 {
                        continue;
                    }
                    let (la, lb) = (local(tr[a]), local(tr[b]));
                    g.add(2 * la, 2 * lb, w);
                    g.add(2 * la + 1, 2 * lb + 1, w);
                    h.add(la, lb, w);
                }
            }
        }
        for i in 0..2 * n as i32 {
            g.add(i, i, REGULAR);
        }
        for i in 0..n as i32 {
            h.add(i, i, REGULAR);
        }
        let mut gf = EnvelopeCholesky::default();
        let mut hf = EnvelopeCholesky::default();
        self.solvable = gf.factor(&g, &gperm) && hf.factor(&h, &vorder);
        self.g = gf;
        self.h = hf;
    }

    /// `targets[i]` is where pin i should go; every vertex comes out in `out`.
    pub fn solve(&self, targets: &[Vec2], out: &mut Vec<Vec2>) {
        out.clear();
        out.extend_from_slice(&self.rest);
        if !self.built {
            return;
        }
        let target_of =
            |p: usize| -> Vec2 { if p < targets.len() { targets[p] } else { self.pins[p].rest } };

        // Islands that follow one pin (or could not be factorised).
        let mut shift = vec![Vec2::default(); self.mode.len()];
        let mut follow = vec![false; self.mode.len()];
        for i in 0..self.mode.len() {
            if self.mode[i] == 1 || (self.mode[i] == 2 && !self.solvable) {
                let p = self.island_pin[i];
                if p >= 0 {
                    shift[i] = target_of(p as usize) - self.pins[p as usize].rest;
                    follow[i] = true;
                }
            }
        }
        for (v, place) in out.iter_mut().enumerate() {
            let isl = self.island[v];
            if isl >= 0 && (isl as usize) < follow.len() && follow[isl as usize] {
                *place = self.rest[v] + shift[isl as usize];
            }
        }
        if self.n_local == 0 || !self.solvable {
            return;
        }

        let n = self.n_local;
        let mut g = vec![0.0f64; 2 * n];
        for &p in &self.solve_pins {
            let pb = &self.pins[p];
            let tr = self.tris[pb.tri as usize];
            let tg = target_of(p);
            for a in 0..3 {
                let li = self.local[tr[a] as usize] as usize;
                g[2 * li] += PIN_WEIGHT * pb.b[a] * tg.x;
                g[2 * li + 1] += PIN_WEIGHT * pb.b[a] * tg.y;
            }
        }
        // The tiny regularisation pulls towards the rest pose, not the origin.
        for (v, rest) in self.rest.iter().enumerate() {
            let l = self.local[v];
            if l >= 0 {
                g[2 * l as usize] += REGULAR * rest.x;
                g[2 * l as usize + 1] += REGULAR * rest.y;
            }
        }
        self.g.solve(&mut g);
        let mut cur: Vec<Vec2> = (0..n).map(|i| Vec2::new(g[2 * i], g[2 * i + 1])).collect();

        let mut rx = vec![0.0f64; n];
        let mut ry = vec![0.0f64; n];
        for _ in 0..self.iterations {
            rx.fill(0.0);
            ry.fill(0.0);
            for &t in &self.solve_tris {
                let tr = self.tris[t];
                let l = [self.local[tr[0] as usize] as usize, self.local[tr[1] as usize] as usize, self.local[tr[2] as usize] as usize];
                let r = [self.rest[tr[0] as usize], self.rest[tr[1] as usize], self.rest[tr[2] as usize]];
                let c = [cur[l[0]], cur[l[1]], cur[l[2]]];
                let rc = (r[0] + r[1] + r[2]) / 3.0;
                let cc = (c[0] + c[1] + c[2]) / 3.0;
                let (mut sd, mut sc) = (0.0f64, 0.0f64);
                for k in 0..3 {
                    let (a, b) = (r[k] - rc, c[k] - cc);
                    sd += dot(a, b);
                    sc += cross(a, b);
                }
                let norm = (sd * sd + sc * sc).sqrt();
                let (mut cs, mut sn) = (1.0, 0.0);
                if norm > 1e-18 {
                    cs = sd / norm;
                    sn = sc / norm;
                }
                for k in 0..3 {
                    let (i, j) = (l[k], l[(k + 1) % 3]);
                    let e = rotate_cs(r[(k + 1) % 3] - r[k], cs, sn);
                    rx[j] += e.x;
                    ry[j] += e.y;
                    rx[i] -= e.x;
                    ry[i] -= e.y;
                }
            }
            for &p in &self.solve_pins {
                let pb = &self.pins[p];
                let tr = self.tris[pb.tri as usize];
                let tg = target_of(p);
                for a in 0..3 {
                    let li = self.local[tr[a] as usize] as usize;
                    rx[li] += PIN_WEIGHT * pb.b[a] * tg.x;
                    ry[li] += PIN_WEIGHT * pb.b[a] * tg.y;
                }
            }
            for (v, rest) in self.rest.iter().enumerate() {
                let l = self.local[v];
                if l >= 0 {
                    rx[l as usize] += REGULAR * rest.x;
                    ry[l as usize] += REGULAR * rest.y;
                }
            }
            self.h.solve_pair(&mut rx, &mut ry);
            for (i, c) in cur.iter_mut().enumerate() {
                *c = Vec2::new(rx[i], ry[i]);
            }
        }
        for (v, place) in out.iter_mut().enumerate() {
            let l = self.local[v];
            if l >= 0 {
                *place = cur[l as usize];
            }
        }
    }
}
