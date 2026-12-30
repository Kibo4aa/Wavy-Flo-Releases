//! Subject Brush (subject_brush.cpp): the subject of a shot told apart from
//! what is round it, from a few strokes painted over it (and, with Alt, over
//! what is not it), and carried on from frame to frame the way the picture
//! moves.
//!
//! A frame is cut on a small copy, where the colours of the subject meet those
//! of the rest most cheaply: a mixture of colours is found for each side, each
//! pixel pays for the side its colour fits worse, and each pair of neighbours
//! set apart pays too -- less where the two differ more, so the cut runs along
//! the picture's edges (a graph cut, the way GrabCut makes one). The edge is
//! then drawn again at full size along the picture's own edges. A frame after
//! one already cut starts from that one's subject, moved along with the
//! picture: deep inside it the subject stays, far outside it the rest does,
//! and only round its edge is the cut made afresh.

use std::collections::VecDeque;

use rayon::prelude::*;

use crate::pixelmotion::{pixel_motion_flow, resized, Image};

/// A stroke painted over the picture.
#[derive(Clone, Debug)]
pub struct Stroke {
    /// Over the subject; false: over what is not it.
    pub keep: bool,
    /// In the picture's pixels.
    pub radius: f64,
    /// In the picture's pixels.
    pub points: Vec<(f64, f64)>,
}

/// A mask the picture's size: 255 the subject, 0 the rest, between the two
/// only along its edge (Format_Alpha8).
#[derive(Clone, Debug, Default)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub v: Vec<u8>,
}

impl Mask {
    pub fn new(w: usize, h: usize) -> Mask {
        Mask { w, h, v: vec![0; w * h] }
    }

    pub fn is_null(&self) -> bool {
        self.w == 0 || self.h == 0 || self.v.len() < self.w * self.h
    }

    /// The mask drawn at another size, read between its pixels.
    fn scaled(&self, w: usize, h: usize) -> Mask {
        if (self.w, self.h) == (w, h) {
            return self.clone();
        }
        let mut img = Image { w: self.w, h: self.h, rgba: vec![255; self.w * self.h * 4] };
        for (i, &a) in self.v.iter().enumerate() {
            img.rgba[i * 4] = a;
        }
        let r = resized(&img, w, h);
        Mask { w, h, v: (0..w * h).map(|i| r.rgba[i * 4]).collect() }
    }
}

/// One part of a mixture of colours.
#[derive(Clone, Debug, Default)]
pub struct Blob {
    pub weight: f64,
    pub mean: [f64; 3],
    pub inverse: [f64; 9],
    /// The log of its weight over its spread.
    pub log_scale: f64,
}

/// The colours each side was found to have: kept from one frame to the next,
/// for a side that one frame shows too little of.
#[derive(Clone, Debug, Default)]
pub struct Colours {
    pub keep: Vec<Blob>,
    pub rest: Vec<Blob>,
}

impl Colours {
    pub fn valid(&self) -> bool {
        !self.keep.is_empty() && !self.rest.is_empty()
    }
}

// ---------------------------------------------------------------------------
// The flow: two trees grown from the source and the sink until they touch,
// the path where they touch filled, and the trees mended where it cut them --
// Boykov and Kolmogorov's way, which suits a picture's graph, where every
// pixel is tied to both ends and the paths are short.
// ---------------------------------------------------------------------------

const NO_PARENT: i32 = -1; // in neither tree
const TERMINAL: i32 = -2; // tied straight to the source or the sink
const ORPHAN: i32 = -3; // cut off from its tree, looking for a way back

#[derive(Clone, Copy)]
struct Arc {
    /// Where it goes, the node's next arc, what it can still carry.
    head: i32,
    next: i32,
    room: i32,
}

#[derive(Clone, Copy)]
struct Node {
    /// Its first arc.
    first: i32,
    /// The arc to its parent in its tree, or one of the marks above.
    parent: i32,
    stamp: i32,
    depth: i32,
    /// To the source when above 0, to the sink when below.
    room: i32,
    sink: bool,
    active: bool,
}

impl Default for Node {
    fn default() -> Node {
        Node { first: -1, parent: -1, stamp: 0, depth: 0, room: 0, sink: false, active: false }
    }
}

/// The most that can flow from a source to a sink through a graph, and the
/// cut that holds it to that: what `cut` divides a frame with.
pub struct FlowGraph {
    nodes: Vec<Node>,
    arcs: Vec<Arc>,
    active: VecDeque<i32>,
    orphans: VecDeque<i32>,
    flow: i64,
    time: i32,
}

impl FlowGraph {
    pub fn new(nodes: usize) -> FlowGraph {
        FlowGraph { nodes: vec![Node::default(); nodes], arcs: Vec::with_capacity(nodes * 8), active: VecDeque::new(), orphans: VecDeque::new(), flow: 0, time: 0 }
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Node i's ties to the source and to the sink (added to what it has).
    pub fn terminals(&mut self, i: usize, mut from_source: i32, mut to_sink: i32) {
        let n = &mut self.nodes[i];
        let held = n.room;
        if held > 0 {
            from_source += held;
        } else {
            to_sink -= held;
        }
        // What can go straight from the source through the node to the sink does.
        self.flow += i64::from(from_source.min(to_sink));
        n.room = from_source - to_sink;
    }

    /// Between i and j: `forward` from i to j, `backward` from j to i.
    pub fn edge(&mut self, i: usize, j: usize, forward: i32, backward: i32) {
        let a = self.arcs.len() as i32;
        self.arcs.push(Arc { head: j as i32, next: self.nodes[i].first, room: forward });
        self.arcs.push(Arc { head: i as i32, next: self.nodes[j].first, room: backward });
        self.nodes[i].first = a;
        self.nodes[j].first = a + 1;
    }

    fn activate(&mut self, i: i32) {
        let n = &mut self.nodes[i as usize];
        if n.active {
            return;
        }
        n.active = true;
        self.active.push_back(i);
    }

    fn next_active(&mut self) -> i32 {
        while let Some(i) = self.active.pop_front() {
            self.nodes[i as usize].active = false;
            // Only a node still in a tree grows it.
            if self.nodes[i as usize].parent != NO_PARENT {
                return i;
            }
        }
        -1
    }

    fn orphan_front(&mut self, i: i32) {
        self.nodes[i as usize].parent = ORPHAN;
        self.orphans.push_front(i);
    }

    fn orphan_back(&mut self, i: i32) {
        self.nodes[i as usize].parent = ORPHAN;
        self.orphans.push_back(i);
    }

    fn arc(&self, a: i32) -> &Arc {
        &self.arcs[a as usize]
    }

    /// `middle` runs from a node of the source's tree to one of the sink's:
    /// the most the path through it can carry is pushed along it, and every
    /// node whose tie to its parent that fills is cut off.
    fn augment(&mut self, middle: i32) {
        let mut least = self.arc(middle).room;
        let mut i = self.arc(middle ^ 1).head;
        loop {
            let a = self.nodes[i as usize].parent;
            if a == TERMINAL {
                break;
            }
            least = least.min(self.arc(a ^ 1).room);
            i = self.arc(a).head;
        }
        least = least.min(self.nodes[i as usize].room);
        i = self.arc(middle).head;
        loop {
            let a = self.nodes[i as usize].parent;
            if a == TERMINAL {
                break;
            }
            least = least.min(self.arc(a).room);
            i = self.arc(a).head;
        }
        least = least.min(-self.nodes[i as usize].room);

        self.arcs[(middle ^ 1) as usize].room += least;
        self.arcs[middle as usize].room -= least;
        i = self.arc(middle ^ 1).head;
        loop {
            let a = self.nodes[i as usize].parent;
            if a == TERMINAL {
                break;
            }
            self.arcs[a as usize].room += least;
            self.arcs[(a ^ 1) as usize].room -= least;
            if self.arc(a ^ 1).room == 0 {
                self.orphan_front(i);
            }
            i = self.arc(a).head;
        }
        self.nodes[i as usize].room -= least;
        if self.nodes[i as usize].room == 0 {
            self.orphan_front(i);
        }
        i = self.arc(middle).head;
        loop {
            let a = self.nodes[i as usize].parent;
            if a == TERMINAL {
                break;
            }
            self.arcs[(a ^ 1) as usize].room += least;
            self.arcs[a as usize].room -= least;
            if self.arc(a).room == 0 {
                self.orphan_front(i);
            }
            i = self.arc(a).head;
        }
        self.nodes[i as usize].room += least;
        if self.nodes[i as usize].room == 0 {
            self.orphan_front(i);
        }
        self.flow += i64::from(least);
    }

    /// A node cut off from its tree takes a neighbour of the same tree that
    /// still reaches the tree's end as its parent -- the one nearest that end
    /// -- or, with none, leaves the tree, and the children it had are cut off
    /// in turn.
    fn adopt(&mut self, i: i32) {
        let sink_side = self.nodes[i as usize].sink;
        let mut best = -1i32;
        let mut best_depth = i32::MAX;
        let mut a0 = self.nodes[i as usize].first;
        while a0 >= 0 {
            let next_arc = self.arc(a0).next;
            // The parent sends down to it (the source's tree), or takes from it (the sink's).
            let open = if sink_side { self.arc(a0).room } else { self.arc(a0 ^ 1).room };
            if open != 0 {
                let mut j = self.arc(a0).head;
                let jn = self.nodes[j as usize];
                if jn.sink == sink_side && jn.parent != NO_PARENT {
                    // How far j is from the end, if it still reaches it.
                    let mut d = 0i32;
                    loop {
                        let up = self.nodes[j as usize];
                        if up.stamp == self.time {
                            d += up.depth;
                            break;
                        }
                        let a = up.parent;
                        d += 1;
                        if a == TERMINAL {
                            self.nodes[j as usize].stamp = self.time;
                            self.nodes[j as usize].depth = 1;
                            break;
                        }
                        if a == ORPHAN {
                            d = i32::MAX;
                            break;
                        }
                        j = self.arc(a).head;
                    }
                    if d != i32::MAX {
                        if d < best_depth {
                            best = a0;
                            best_depth = d;
                        }
                        // The way up marked, so the next look along it stops early.
                        j = self.arc(a0).head;
                        while self.nodes[j as usize].stamp != self.time {
                            self.nodes[j as usize].stamp = self.time;
                            self.nodes[j as usize].depth = d;
                            d -= 1;
                            j = self.arc(self.nodes[j as usize].parent).head;
                        }
                    }
                }
            }
            a0 = next_arc;
        }
        if best >= 0 {
            let n = &mut self.nodes[i as usize];
            n.parent = best;
            n.stamp = self.time;
            n.depth = best_depth + 1;
            return;
        }
        self.nodes[i as usize].parent = NO_PARENT;
        let mut a0 = self.nodes[i as usize].first;
        while a0 >= 0 {
            let j = self.arc(a0).head;
            let next = self.nodes[j as usize];
            let following = self.arc(a0).next;
            if next.sink == sink_side && next.parent != NO_PARENT {
                let open = if sink_side { self.arc(a0).room } else { self.arc(a0 ^ 1).room };
                if open != 0 {
                    self.activate(j);
                }
                if next.parent >= 0 && self.arc(next.parent).head == i {
                    self.orphan_back(j);
                }
            }
            a0 = following;
        }
    }

    pub fn solve(&mut self) -> i64 {
        self.active.clear();
        self.orphans.clear();
        self.time = 0;
        for i in 0..self.nodes.len() {
            let n = &mut self.nodes[i];
            n.active = false;
            n.stamp = 0;
            if n.room != 0 {
                n.sink = n.room < 0;
                n.parent = TERMINAL;
                n.depth = 1;
                self.activate(i as i32);
            } else {
                self.nodes[i].parent = NO_PARENT;
            }
        }
        let mut current = -1i32;
        loop {
            // The node that found the last path goes on growing while it is in a tree.
            let mut i = -1i32;
            if current >= 0 {
                self.nodes[current as usize].active = false;
                if self.nodes[current as usize].parent != NO_PARENT {
                    i = current;
                }
                current = -1;
            }
            if i < 0 {
                i = self.next_active();
                if i < 0 {
                    break;
                }
            }
            let mut middle = -1i32;
            let sink_tree = self.nodes[i as usize].sink;
            let mut a = self.nodes[i as usize].first;
            while a >= 0 {
                let open = if sink_tree { self.arc(a ^ 1).room } else { self.arc(a).room };
                if open != 0 {
                    let j = self.arc(a).head;
                    let n = self.nodes[j as usize];
                    let grower = self.nodes[i as usize];
                    if n.parent == NO_PARENT {
                        let n = &mut self.nodes[j as usize];
                        n.sink = sink_tree;
                        n.parent = a ^ 1;
                        n.stamp = grower.stamp;
                        n.depth = grower.depth + 1;
                        self.activate(j);
                    } else if n.sink != sink_tree {
                        middle = if sink_tree { a ^ 1 } else { a };
                        break;
                    } else if n.stamp <= grower.stamp && n.depth > grower.depth {
                        // A shorter way to the end than the one it had.
                        let n = &mut self.nodes[j as usize];
                        n.parent = a ^ 1;
                        n.stamp = grower.stamp;
                        n.depth = grower.depth + 1;
                    }
                }
                a = self.arc(a).next;
            }
            self.time += 1;
            if middle < 0 {
                continue;
            }
            self.nodes[i as usize].active = true;
            current = i;
            self.augment(middle);
            while let Some(o) = self.orphans.pop_front() {
                self.adopt(o);
            }
        }
        self.flow
    }

    /// After `solve`: whether node i stays with the source when the graph is cut.
    pub fn source_side(&self, i: usize) -> bool {
        let n = &self.nodes[i];
        // A node in neither tree could go either way; it goes with the sink.
        n.parent != NO_PARENT && !n.sink
    }
}

// ---------------------------------------------------------------------------
// The cut.
// ---------------------------------------------------------------------------

/// Squared distances along one line to the nearest place where `f` is 0 (it
/// holds 0 there and a great number elsewhere): the lowest of the parabolas
/// rooted at each place (Felzenszwalb and Huttenlocher).
fn squared_distances_along(f: &[f64], d: &mut [f64]) {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f64; n + 1];
    let mut k = 0usize;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let meet = |at: usize| ((f[q] + (q * q) as f64) - (f[v[at]] + (v[at] * v[at]) as f64)) / (2.0 * q as f64 - 2.0 * v[at] as f64);
        let mut s = meet(k);
        while s <= z[k] {
            k -= 1;
            s = meet(k);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let along = q as f64 - v[k] as f64;
        d[q] = along * along + f[v[k]];
    }
}

const FAR: f64 = 1e12;

/// How far each pixel is from the nearest one where `seed` is set, in pixels
/// (1e6 where none is).
fn distance_to(seed: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut columns = vec![0.0f64; seed.len()];
    {
        // Down each column.
        let tall: Vec<Vec<f64>> = (0..w)
            .into_par_iter()
            .map(|x| {
                let f: Vec<f64> = (0..h).map(|y| if seed[y * w + x] != 0 { 0.0 } else { FAR }).collect();
                let mut d = vec![0.0f64; h];
                squared_distances_along(&f, &mut d);
                d
            })
            .collect();
        for (x, col) in tall.iter().enumerate() {
            for y in 0..h {
                columns[y * w + x] = col[y];
            }
        }
    }
    let mut out = vec![0.0f32; seed.len()];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut d = vec![0.0f64; w];
        squared_distances_along(&columns[y * w..(y + 1) * w], &mut d);
        for x in 0..w {
            row[x] = d[x].min(1e12).sqrt() as f32;
        }
    });
    out
}

/// How far each pixel is from the nearest seed along the picture: the least,
/// over the ways there, of the steps' costs (`step_cost`: four a pixel, to the
/// right, down, down-right and down-left). Raster passes both ways, three
/// times over, settle all but the most winding ways.
fn distance_along(seed: &[u8], step_cost: &[f32], w: usize, h: usize) -> Vec<f32> {
    let endless = f32::MAX / 4.0;
    let mut d: Vec<f32> = seed.iter().map(|&s| if s != 0 { 0.0 } else { endless }).collect();
    let relax = |d: &mut Vec<f32>, p: usize, q: usize, cost: f32| {
        if d[q] + cost < d[p] {
            d[p] = d[q] + cost;
        }
    };
    for _ in 0..3 {
        for y in 0..h {
            for x in 0..w {
                let p = y * w + x;
                if x > 0 {
                    relax(&mut d, p, p - 1, step_cost[(p - 1) * 4]);
                }
                if y > 0 {
                    let up = p - w;
                    relax(&mut d, p, up, step_cost[up * 4 + 1]);
                    if x > 0 {
                        relax(&mut d, p, up - 1, step_cost[(up - 1) * 4 + 2]);
                    }
                    if x + 1 < w {
                        relax(&mut d, p, up + 1, step_cost[(up + 1) * 4 + 3]);
                    }
                }
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let p = y * w + x;
                if x + 1 < w {
                    relax(&mut d, p, p + 1, step_cost[p * 4]);
                }
                if y + 1 < h {
                    let down = p + w;
                    relax(&mut d, p, down, step_cost[p * 4 + 1]);
                    if x + 1 < w {
                        relax(&mut d, p, down + 1, step_cost[p * 4 + 2]);
                    }
                    if x > 0 {
                        relax(&mut d, p, down - 1, step_cost[p * 4 + 3]);
                    }
                }
            }
        }
    }
    d
}

/// The log of one part's weight times its bell curve at a colour (the same
/// constant left out of every one).
fn term_of(b: &Blob, c: &[f32]) -> f64 {
    let (d0, d1, d2) = (f64::from(c[0]) - b.mean[0], f64::from(c[1]) - b.mean[1], f64::from(c[2]) - b.mean[2]);
    let m = &b.inverse;
    let spread = d0 * (m[0] * d0 + m[1] * d1 + m[2] * d2) + d1 * (m[3] * d0 + m[4] * d1 + m[5] * d2) + d2 * (m[6] * d0 + m[7] * d1 + m[8] * d2);
    b.log_scale - 0.5 * spread
}

/// How well a colour fits a mixture: the log of the sum of its parts' terms.
fn fit_of(blobs: &[Blob], c: &[f32]) -> f64 {
    let mut terms = [0.0f64; 8];
    let mut count = 0;
    let mut top = f64::NEG_INFINITY;
    for b in blobs {
        if count == 8 {
            break;
        }
        terms[count] = term_of(b, c);
        top = top.max(terms[count]);
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    let sum: f64 = terms[..count].iter().map(|t| (t - top).exp()).sum();
    top + sum.ln()
}

/// One part's weight, middle and spread from the colours given to it. The
/// spread is widened by a little everywhere, so a flat patch of one colour is
/// not a part no other colour can come near.
fn blob_of(samples: &[f32], members: &[u32], weight: f64) -> Option<Blob> {
    if members.is_empty() {
        return None;
    }
    let mut mean = [0.0f64; 3];
    for &i in members {
        for c in 0..3 {
            mean[c] += f64::from(samples[i as usize * 3 + c]);
        }
    }
    for m in &mut mean {
        *m /= members.len() as f64;
    }
    let mut s = [0.0f64; 9];
    for &i in members {
        let d = [f64::from(samples[i as usize * 3]) - mean[0], f64::from(samples[i as usize * 3 + 1]) - mean[1], f64::from(samples[i as usize * 3 + 2]) - mean[2]];
        for r in 0..3 {
            for c in 0..3 {
                s[r * 3 + c] += d[r] * d[c];
            }
        }
    }
    for value in &mut s {
        *value /= members.len() as f64;
    }
    for c in 0..3 {
        s[c * 4] += 8.0;
    }
    let det = s[0] * (s[4] * s[8] - s[5] * s[7]) - s[1] * (s[3] * s[8] - s[5] * s[6]) + s[2] * (s[3] * s[7] - s[4] * s[6]);
    if !(det > 0.0) {
        return None;
    }
    let inv = 1.0 / det;
    let inverse = [
        (s[4] * s[8] - s[5] * s[7]) * inv,
        (s[2] * s[7] - s[1] * s[8]) * inv,
        (s[1] * s[5] - s[2] * s[4]) * inv,
        (s[5] * s[6] - s[3] * s[8]) * inv,
        (s[0] * s[8] - s[2] * s[6]) * inv,
        (s[2] * s[3] - s[0] * s[5]) * inv,
        (s[3] * s[7] - s[4] * s[6]) * inv,
        (s[1] * s[6] - s[0] * s[7]) * inv,
        (s[0] * s[4] - s[1] * s[3]) * inv,
    ];
    Some(Blob { weight, mean, inverse, log_scale: weight.ln() - 0.5 * det.ln() })
}

/// A mixture of up to five colours for `samples` (three floats each): grouped
/// round centres started from the darkest to the brightest, then each sample
/// given to the part it fits best, twice.
fn fit_colours(samples: &[f32]) -> Vec<Blob> {
    let mut blobs: Vec<Blob> = Vec::new();
    let n = samples.len() / 3;
    if n < 1 {
        return blobs;
    }
    let parts = 5.min((n / 60).max(1));
    let mut order: Vec<(f32, u32)> = (0..n).map(|i| (samples[i * 3] + samples[i * 3 + 1] + samples[i * 3 + 2], i as u32)).collect();
    order.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut centre = vec![0.0f64; parts * 3];
    for k in 0..parts {
        let at = order[(n - 1).min(((k as f64 + 0.5) * n as f64 / parts as f64) as usize)].1 as usize;
        for c in 0..3 {
            centre[k * 3 + c] = f64::from(samples[at * 3 + c]);
        }
    }
    let mut part = vec![0usize; n];
    for _ in 0..8 {
        let mut sums = vec![0.0f64; parts * 4];
        for i in 0..n {
            let c = &samples[i * 3..i * 3 + 3];
            let mut nearest = 0;
            let mut nearest_distance = f64::INFINITY;
            for k in 0..parts {
                let m = &centre[k * 3..k * 3 + 3];
                let d = (f64::from(c[0]) - m[0]).powi(2) + (f64::from(c[1]) - m[1]).powi(2) + (f64::from(c[2]) - m[2]).powi(2);
                if d < nearest_distance {
                    nearest_distance = d;
                    nearest = k;
                }
            }
            part[i] = nearest;
            let sum = &mut sums[nearest * 4..nearest * 4 + 4];
            sum[0] += f64::from(c[0]);
            sum[1] += f64::from(c[1]);
            sum[2] += f64::from(c[2]);
            sum[3] += 1.0;
        }
        for k in 0..parts {
            let sum = &sums[k * 4..k * 4 + 4];
            if sum[3] > 0.0 {
                for c in 0..3 {
                    centre[k * 3 + c] = sum[c] / sum[3];
                }
            }
        }
    }
    for pass in 0..3 {
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); parts];
        for i in 0..n {
            members[part[i]].push(i as u32);
        }
        let next: Vec<Blob> = (0..parts).filter_map(|k| blob_of(samples, &members[k], members[k].len() as f64 / n as f64)).collect();
        if next.is_empty() {
            break;
        }
        blobs = next;
        if pass == 2 {
            break;
        }
        // Each sample to the part it fits best (numbered as the blobs now are).
        for i in 0..n {
            let c = &samples[i * 3..i * 3 + 3];
            let mut best_part = 0;
            let mut best_fit = f64::NEG_INFINITY;
            for (k, b) in blobs.iter().enumerate() {
                let fit = term_of(b, c);
                if fit > best_fit {
                    best_fit = fit;
                    best_part = k;
                }
            }
            part[i] = best_part;
        }
    }
    blobs
}

/// The colours of the pixels marked, no more than about `most` of them, taken
/// at even steps.
fn colour_samples(colour: &[f32], marked: &[u8], most: usize) -> Vec<f32> {
    let count = marked.iter().filter(|&&m| m != 0).count();
    let step = ((count + most - 1) / most).max(1);
    let mut out = Vec::with_capacity((count / step + 1) * 3);
    let mut seen = 0usize;
    for (i, &m) in marked.iter().enumerate() {
        if m == 0 {
            continue;
        }
        let at = seen;
        seen += 1;
        if at % step != 0 {
            continue;
        }
        out.extend_from_slice(&colour[i * 3..i * 3 + 3]);
    }
    out
}

/// A side's colours: those of the pixels marked, and those of the pixels the
/// user's strokes claimed for it, counted over again until they weigh about
/// as much (eight times over at most).
fn samples_of(colour: &[f32], marked: &[u8], claimed: &[u8]) -> Vec<f32> {
    let mut out = colour_samples(colour, marked, 30000);
    let extra = colour_samples(colour, claimed, 4000);
    if extra.is_empty() {
        return out;
    }
    let times = (out.len() / extra.len()).clamp(1, 8);
    for _ in 0..times {
        out.extend_from_slice(&extra);
    }
    out
}

/// One wide bell over every colour of the picture: for a side the frame shows
/// too little of to know its colours.
fn any_colour(colour: &[f32]) -> Vec<Blob> {
    let mut mean = [0.0f64; 3];
    let n = (colour.len() / 3).max(1);
    for (i, &c) in colour.iter().enumerate() {
        mean[i % 3] += f64::from(c);
    }
    let spread = 3600.0f64;
    let mut b = Blob { weight: 1.0, log_scale: -0.5 * (spread * spread * spread).ln(), ..Default::default() };
    for c in 0..3 {
        b.mean[c] = mean[c] / n as f64;
        b.inverse[c * 4] = 1.0 / spread;
    }
    vec![b]
}

/// Each 4-connected group of pixels where `on` is set, as a list of pixels.
fn groups_of(on: &[u8], w: usize, h: usize) -> Vec<Vec<u32>> {
    let mut groups = Vec::new();
    let mut seen = vec![false; on.len()];
    let mut stack: Vec<u32> = Vec::new();
    for start in 0..on.len() {
        if on[start] == 0 || seen[start] {
            continue;
        }
        let mut group = Vec::new();
        seen[start] = true;
        stack.clear();
        stack.push(start as u32);
        while let Some(i) = stack.pop() {
            group.push(i);
            let (x, y) = ((i as usize % w) as i64, (i as usize / w) as i64);
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if on[j] != 0 && !seen[j] {
                    seen[j] = true;
                    stack.push(j as u32);
                }
            }
        }
        groups.push(group);
    }
    groups
}

/// Each plane's mean over the square `radius` pixels either way of each pixel,
/// the square cut to the plane: along the rows, then down the columns.
fn box_means(planes: &mut [&mut Vec<f32>], w: usize, h: usize, radius: usize) {
    if radius == 0 {
        return;
    }
    let mut spare = vec![0.0f32; w * h];
    for plane in planes.iter_mut() {
        let plane: &mut Vec<f32> = plane;
        {
            let inp = &*plane;
            spare.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
                let row = &inp[y * w..(y + 1) * w];
                let mut sum = 0.0f64;
                for x in 0..=radius.min(w - 1) {
                    sum += f64::from(row[x]);
                }
                for x in 0..w {
                    let (lo, hi) = (x.saturating_sub(radius), (w - 1).min(x + radius));
                    out[x] = (sum / (hi - lo + 1) as f64) as f32;
                    if x + radius + 1 < w {
                        sum += f64::from(row[x + radius + 1]);
                    }
                    if x >= radius {
                        sum -= f64::from(row[x - radius]);
                    }
                }
            });
        }
        let mut sums = vec![0.0f64; w];
        for y in 0..=radius.min(h - 1) {
            for x in 0..w {
                sums[x] += f64::from(spare[y * w + x]);
            }
        }
        for y in 0..h {
            let (lo, hi) = (y.saturating_sub(radius), (h - 1).min(y + radius));
            let inverse = 1.0 / (hi - lo + 1) as f64;
            for x in 0..w {
                plane[y * w + x] = (sums[x] * inverse) as f32;
            }
            if y + radius + 1 < h {
                for x in 0..w {
                    sums[x] += f64::from(spare[(y + radius + 1) * w + x]);
                }
            }
            if y >= radius {
                for x in 0..w {
                    sums[x] -= f64::from(spare[(y - radius) * w + x]);
                }
            }
        }
    }
}

/// The subject in `picture`: a mask the picture's size. `carried`: the
/// subject as carried to this frame from one next to it (`carry`), or none.
/// With no stroke over the subject and nothing carried the mask is empty.
/// `colours`, when given, is what a frame before found, and is left as this
/// one found it.
pub fn cut(picture: &Image, strokes: &[Stroke], carried: Option<&Mask>, mut colours: Option<&mut Colours>) -> Mask {
    if picture.is_null() {
        return Mask::default();
    }
    let (full_w, full_h) = (picture.w, picture.h);
    let mut out = Mask::new(full_w, full_h);
    let any_keep = strokes.iter().any(|s| s.keep && !s.points.is_empty());
    let prior = carried.is_some_and(|m| !m.is_null());
    if !any_keep && !prior {
        return out;
    }

    // The small copy the cut is made on.
    let shrink = (640.0 / full_w.max(full_h) as f64).min(1.0);
    let w = ((full_w as f64 * shrink).round() as usize).max(1);
    let h = ((full_h as f64 * shrink).round() as usize).max(1);
    let (sx, sy) = (w as f64 / full_w as f64, h as f64 / full_h as f64);
    let count = w * h;
    let small = resized(picture, w, h);
    let mut colour = vec![0.0f32; count * 3];
    for i in 0..count {
        for c in 0..3 {
            colour[i * 3 + c] = f32::from(small.rgba[i * 4 + c]);
        }
    }

    // Where the strokes went: 1 over the subject, 2 over the rest, a later
    // stroke over an earlier one.
    let mut painted = vec![0u8; count];
    let mut widest = 0.0f64;
    for s in strokes {
        if s.points.is_empty() {
            continue;
        }
        let r = (if s.radius.is_finite() { s.radius } else { 1.0 } * (sx * sy).sqrt()).max(0.75);
        if s.keep {
            widest = widest.max(r);
        }
        let mark = if s.keep { 1u8 } else { 2u8 };
        let mut stamp = |a: (f64, f64), b: (f64, f64)| {
            if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                return;
            }
            let x0 = ((a.0.min(b.0) - r).floor().max(0.0)) as usize;
            let x1 = (((a.0.max(b.0) + r).ceil()).min((w - 1) as f64)).max(-1.0);
            let y0 = ((a.1.min(b.1) - r).floor().max(0.0)) as usize;
            let y1 = (((a.1.max(b.1) + r).ceil()).min((h - 1) as f64)).max(-1.0);
            if x1 < 0.0 || y1 < 0.0 {
                return;
            }
            let (ax, ay) = (b.0 - a.0, b.1 - a.1);
            let length2 = ax * ax + ay * ay;
            for y in y0..=(y1 as usize) {
                for x in x0..=(x1 as usize) {
                    let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                    let t = if length2 > 0.0 { (((px - a.0) * ax + (py - a.1) * ay) / length2).clamp(0.0, 1.0) } else { 0.0 };
                    let (dx, dy) = (px - (a.0 + t * ax), py - (a.1 + t * ay));
                    if dx * dx + dy * dy <= r * r {
                        painted[y * w + x] = mark;
                    }
                }
            }
        };
        let on_small = |p: (f64, f64)| (p.0 * sx, p.1 * sy);
        stamp(on_small(s.points[0]), on_small(s.points[0]));
        for i in 1..s.points.len() {
            stamp(on_small(s.points[i - 1]), on_small(s.points[i]));
        }
    }

    // What each pair of neighbours pays to be set apart: less the more their
    // colours differ, against how much neighbours differ in this picture. And
    // what a step from one to the other is along the picture: its length, and
    // more where the colour changes by more than the picture's own grain.
    const STEP_X: [i64; 4] = [1, 0, 1, -1];
    const STEP_Y: [i64; 4] = [0, 1, 1, 1];
    let diff2 = |i: usize, nx: usize, ny: usize| -> f64 {
        let (c, o) = (&colour[i * 3..i * 3 + 3], &colour[(ny * w + nx) * 3..(ny * w + nx) * 3 + 3]);
        (f64::from(c[0] - o[0])).powi(2) + (f64::from(c[1] - o[1])).powi(2) + (f64::from(c[2] - o[2])).powi(2)
    };
    let neighbour = |x: usize, y: usize, k: usize| -> Option<(usize, usize)> {
        let (nx, ny) = (x as i64 + STEP_X[k], y as i64 + STEP_Y[k]);
        (nx >= 0 && nx < w as i64 && ny < h as i64).then_some((nx as usize, ny as usize))
    };
    let (sum_all, pairs_all) = (0..h)
        .into_par_iter()
        .map(|y| {
            let (mut sum, mut pairs) = (0.0f64, 0i64);
            for x in 0..w {
                for k in 0..4 {
                    if let Some((nx, ny)) = neighbour(x, y, k) {
                        sum += diff2(y * w + x, nx, ny);
                        pairs += 1;
                    }
                }
            }
            (sum, pairs)
        })
        .reduce(|| (0.0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let mean_change = if pairs_all > 0 { sum_all / pairs_all as f64 } else { 0.0 };
    let beta = if mean_change > 0.0 { 0.5 / mean_change } else { 0.0 };
    let grain = mean_change.sqrt();
    const UNIT: f64 = 64.0; // a nat, in the graph's whole numbers
    const TOGETHER: f64 = 50.0; // what neighbours of one colour pay to be parted, in nats
    const EDGE_STEP: f64 = 2.0; // pixels further for each step of colour change past the grain
    let mut pair_cost = vec![0i32; count * 4];
    let mut step_cost = vec![0.0f32; count * 4];
    pair_cost.par_chunks_mut(w * 4).zip(step_cost.par_chunks_mut(w * 4)).enumerate().for_each(|(y, (pc, sc))| {
        for x in 0..w {
            for k in 0..4 {
                if let Some((nx, ny)) = neighbour(x, y, k) {
                    let d2 = diff2(y * w + x, nx, ny);
                    let length = if k < 2 { 1.0 } else { 2f64.sqrt() };
                    pc[x * 4 + k] = (TOGETHER / length * (-beta * d2).exp() * UNIT).round() as i32;
                    sc[x * 4 + k] = (length + EDGE_STEP * (d2.sqrt() - 2.0 * grain).max(0.0)) as f32;
                }
            }
        }
    });

    let longer = w.max(h) as f64;
    let band = (0.03 * longer).max(4.0);
    // 1 the subject, 2 the rest: settled before the cut.
    let mut fixed_as = vec![0u8; count];
    // Toward the subject, in nats; below 0 toward the rest.
    let mut lean = vec![0.0f32; count];
    // Whose colours each side starts from.
    let mut keep_seen = vec![0u8; count];
    let mut rest_seen = vec![0u8; count];
    // The carried subject, 0 to 1.
    let mut before: Vec<f32> = Vec::new();

    // How far each pixel is from the strokes over the subject, along the
    // picture: what lies past a strong edge is far however near it is. Within
    // `reach` of them it may well be the subject; past it, it is taken for the
    // rest until the cut says otherwise.
    let keep_painted: Vec<u8> = painted.iter().map(|&p| u8::from(p == 1)).collect();
    let rest_painted: Vec<u8> = painted.iter().map(|&p| u8::from(p == 2)).collect();
    let (mut bx0, mut by0, mut bx1, mut by1) = (w as i64, h as i64, -1i64, -1i64);
    for y in 0..h {
        for x in 0..w {
            if keep_painted[y * w + x] != 0 {
                bx0 = bx0.min(x as i64);
                by0 = by0.min(y as i64);
                bx1 = bx1.max(x as i64);
                by1 = by1.max(y as i64);
            }
        }
    }
    let keep_strokes = bx1 >= 0;
    let rest_strokes = rest_painted.iter().any(|&r| r != 0);
    // The same from the strokes over the rest. Each side claims what is nearer
    // its own strokes than the other's, and near them: there the user has said
    // which it is, and its colours count for more than the rest of that side's.
    const NONE: f64 = 1e30;
    let mut along: Vec<f32> = Vec::new();
    let mut along_rest: Vec<f32> = Vec::new();
    let mut reach = 0.3 * longer;
    if keep_strokes {
        along = distance_along(&keep_painted, &step_cost, w, h);
        let spanned = ((bx1 - bx0 + 1) as f64).hypot((by1 - by0 + 1) as f64);
        reach = (3.0 * widest).max(0.5 * spanned).max(0.3 * longer);
    }
    if !keep_strokes && !prior {
        return out;
    }
    if rest_strokes {
        along_rest = distance_along(&rest_painted, &step_cost, w, h);
    }
    let gk_at = |i: usize| if keep_strokes { f64::from(along[i]) } else { NONE };
    let gr_at = |i: usize| if rest_strokes { f64::from(along_rest[i]) } else { NONE };
    let mut keep_claim = vec![0u8; count];
    let mut rest_claim = vec![0u8; count];
    for i in 0..count {
        let (gk, gr) = (gk_at(i), gr_at(i));
        keep_claim[i] = u8::from(gk < 0.15 * reach && gk < gr);
        rest_claim[i] = u8::from(gr < 0.5 * reach && gr < gk);
    }

    if prior {
        let p = carried.expect("a carried subject").scaled(w, h);
        before = p.v.iter().map(|&a| f32::from(a) / 255.0).collect();
        let inside: Vec<u8> = before.iter().map(|&b| u8::from(b >= 0.5)).collect();
        let outside: Vec<u8> = inside.iter().map(|&i| 1 - i).collect();
        let to_outside = distance_to(&outside, w, h);
        let to_inside = distance_to(&inside, w, h);
        // Deep inside the carried subject it stays, far outside it the rest
        // does, and round its edge the cut is made afresh, leaning the way it
        // went. A stroke painted on this frame opens what is near it (along
        // the picture) to the cut, leaning the stroke's way.
        for i in 0..count {
            let depth = if inside[i] != 0 { f64::from(to_outside[i]) } else { -f64::from(to_inside[i]) };
            let (gk, gr) = (gk_at(i), gr_at(i));
            let give = (gk.min(gr) / reach).min(1.0);
            let loose = give < 1.0;
            if depth > band && !loose {
                fixed_as[i] = 1;
            } else if depth < -band && !loose {
                fixed_as[i] = 2;
            } else {
                let mut leaning = 2.0 * (depth / band).clamp(-1.0, 1.0) * give;
                if loose {
                    leaning += (if gk <= gr { 1.5 } else { -1.5 }) * (1.0 - give);
                }
                lean[i] = leaning as f32;
            }
            keep_seen[i] = inside[i];
            rest_seen[i] = outside[i];
        }
    } else {
        // From the strokes alone: near those over the subject it leans that
        // way, far from them the other way, and nearer a stroke over the rest
        // than any over the subject, that way too. The subject's colours start
        // from what is nearest its strokes; the rest's from all that is past
        // the reach.
        for i in 0..count {
            let far = f64::from(along[i]) / reach;
            let mut leaning = 1.5 * (1.0 - 2.0 * far).clamp(-1.0, 1.0);
            if rest_strokes && along_rest[i] < along[i] && f64::from(along_rest[i]) < reach {
                leaning = leaning.min(-1.5 * (1.0 - f64::from(along_rest[i]) / reach));
            }
            lean[i] = leaning as f32;
            keep_seen[i] = u8::from(far < 0.15);
            rest_seen[i] = u8::from(far > 1.0);
        }
    }
    for i in 0..count {
        if keep_claim[i] != 0 || rest_claim[i] != 0 {
            keep_seen[i] = keep_claim[i];
            rest_seen[i] = rest_claim[i];
        }
        if painted[i] != 0 {
            fixed_as[i] = painted[i];
            lean[i] = 0.0;
        }
    }

    let mut subject_now = vec![0u8; count];
    let mut keep_model: Vec<Blob> = Vec::new();
    let mut rest_model: Vec<Blob> = Vec::new();
    let rounds = if prior { 2 } else { 3 };
    for round in 0..rounds {
        // The colours of each side: first from where the strokes and the
        // carried subject put them, then from the last cut.
        let mut keep_from = keep_seen.clone();
        let mut rest_from = rest_seen.clone();
        for i in 0..count {
            if round > 0 {
                keep_from[i] = subject_now[i];
                rest_from[i] = 1 - subject_now[i];
            }
            if keep_claim[i] != 0 || rest_claim[i] != 0 {
                keep_from[i] = 0;
                rest_from[i] = 0;
            }
        }
        let keep_samples = samples_of(&colour, &keep_from, &keep_claim);
        let rest_samples = samples_of(&colour, &rest_from, &rest_claim);
        const ENOUGH: usize = 40 * 3;
        keep_model = if keep_samples.len() >= ENOUGH {
            fit_colours(&keep_samples)
        } else if let Some(c) = colours.as_deref().filter(|c| !c.keep.is_empty()) {
            c.keep.clone()
        } else {
            fit_colours(&keep_samples)
        };
        rest_model = if rest_samples.len() >= ENOUGH {
            fit_colours(&rest_samples)
        } else if let Some(c) = colours.as_deref().filter(|c| !c.rest.is_empty()) {
            c.rest.clone()
        } else {
            any_colour(&colour)
        };
        if keep_model.is_empty() {
            keep_model = any_colour(&colour);
        }
        if rest_model.is_empty() {
            rest_model = any_colour(&colour);
        }

        let mut node = vec![-1i32; count];
        let mut nodes = 0usize;
        for i in 0..count {
            if fixed_as[i] == 0 {
                node[i] = nodes as i32;
                nodes += 1;
            }
        }
        if nodes == 0 {
            for i in 0..count {
                subject_now[i] = u8::from(fixed_as[i] == 1);
            }
            break;
        }
        let mut from_source = vec![0i32; nodes];
        let mut to_sink = vec![0i32; nodes];
        let scaled: Vec<i32> = (0..count)
            .into_par_iter()
            .map(|i| {
                if node[i] < 0 {
                    return 0;
                }
                let c = &colour[i * 3..i * 3 + 3];
                let leaning = (fit_of(&keep_model, c) - fit_of(&rest_model, c) + f64::from(lean[i])).clamp(-1000.0, 1000.0);
                (leaning * UNIT).round() as i32
            })
            .collect();
        for i in 0..count {
            let n = node[i];
            if n < 0 {
                continue;
            }
            if scaled[i] > 0 {
                from_source[n as usize] += scaled[i];
            } else {
                to_sink[n as usize] -= scaled[i];
            }
        }
        let mut graph = FlowGraph::new(nodes);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                for k in 0..4 {
                    let cost = pair_cost[i * 4 + k];
                    if cost <= 0 {
                        continue;
                    }
                    let j = (y as i64 + STEP_Y[k]) as usize * w + (x as i64 + STEP_X[k]) as usize;
                    let (a, b) = (node[i], node[j]);
                    if a >= 0 && b >= 0 {
                        graph.edge(a as usize, b as usize, cost, cost);
                    } else if a >= 0 {
                        // A settled neighbour: parted from it, a pays.
                        if fixed_as[j] == 1 {
                            from_source[a as usize] += cost;
                        } else {
                            to_sink[a as usize] += cost;
                        }
                    } else if b >= 0 {
                        if fixed_as[i] == 1 {
                            from_source[b as usize] += cost;
                        } else {
                            to_sink[b as usize] += cost;
                        }
                    }
                }
            }
        }
        for n in 0..nodes {
            graph.terminals(n, from_source[n], to_sink[n]);
        }
        graph.solve();
        for i in 0..count {
            subject_now[i] = if node[i] >= 0 { u8::from(graph.source_side(node[i] as usize)) } else { u8::from(fixed_as[i] == 1) };
        }
    }

    // Islands with nothing to hold them -- no stroke over the subject, little
    // of the carried subject -- go; small holes in the subject are filled.
    for group in groups_of(&subject_now, w, h) {
        let mut held = false;
        let mut carried_in = 0usize;
        for &i in &group {
            if fixed_as[i as usize] == 1 {
                held = true;
                break;
            }
            if prior && before[i as usize] >= 0.5 {
                carried_in += 1;
            }
        }
        if !held && prior && carried_in as f64 >= 0.3 * group.len() as f64 {
            held = true;
        }
        if !held {
            for &i in &group {
                subject_now[i as usize] = 0;
            }
        }
    }
    {
        let rest: Vec<u8> = subject_now.iter().map(|&s| 1 - s).collect();
        for group in groups_of(&rest, w, h) {
            if group.len() as f64 >= 0.002 * count as f64 {
                continue;
            }
            let mut open = false;
            for &i in &group {
                let (x, y) = (i as usize % w, i as usize / w);
                if fixed_as[i as usize] == 2 || x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    open = true;
                    break;
                }
            }
            if !open {
                for &i in &group {
                    subject_now[i as usize] = 1;
                }
            }
        }
    }
    if let Some(c) = colours.as_deref_mut() {
        c.keep = keep_model;
        c.rest = rest_model;
    }

    // Back to the picture's size: the small cut's edge drawn again along the
    // picture's own edges (a guided filter), in a box round it.
    let (mut ex0, mut ey0, mut ex1, mut ey1) = (w as i64, h as i64, -1i64, -1i64);
    for y in 0..h {
        for x in 0..w {
            let here = subject_now[y * w + x];
            let mut edge = false;
            'around: for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx >= 0 && ny >= 0 && nx < w as i64 && ny < h as i64 && subject_now[ny as usize * w + nx as usize] != here {
                        edge = true;
                        break 'around;
                    }
                }
            }
            if edge {
                ex0 = ex0.min(x as i64);
                ey0 = ey0.min(y as i64);
                ex1 = ex1.max(x as i64);
                ey1 = ey1.max(y as i64);
            }
        }
    }
    let small_at = |fx: f64, fy: f64| -> f64 {
        let cx = fx.clamp(0.0, (w - 1) as f64);
        let cy = fy.clamp(0.0, (h - 1) as f64);
        let (x0, y0) = (cx as usize, cy as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (cx - x0 as f64, cy - y0 as f64);
        let at = |x: usize, y: usize| f64::from(subject_now[y * w + x]);
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
        top + (bottom - top) * ty
    };
    // Outside the box every pixel is wholly one side.
    out.v.par_chunks_mut(full_w).enumerate().for_each(|(y, line)| {
        let sy0 = (((y as f64 + 0.5) * sy) as usize).min(h - 1);
        for (x, o) in line.iter_mut().enumerate() {
            let sx0 = (((x as f64 + 0.5) * sx) as usize).min(w - 1);
            *o = if subject_now[sy0 * w + sx0] != 0 { 255 } else { 0 };
        }
    });
    if ex1 < 0 {
        return out;
    }
    let radius = 2.max((1.5 / shrink).round() as i64) as usize;
    let pad = (2 * radius + 2) as i64 + (1.0 / shrink).ceil() as i64;
    let x0_full = ((((ex0 - 1) as f64) / sx).floor() as i64 - pad).max(0) as usize;
    let x1_full = (((((ex1 + 2) as f64) / sx).ceil() as i64) + pad).min(full_w as i64 - 1) as usize;
    let y0_full = ((((ey0 - 1) as f64) / sy).floor() as i64 - pad).max(0) as usize;
    let y1_full = (((((ey1 + 2) as f64) / sy).ceil() as i64) + pad).min(full_h as i64 - 1) as usize;
    let (bw, bh) = (x1_full - x0_full + 1, y1_full - y0_full + 1);
    let box_count = bw * bh;
    let mut guide = vec![0.0f32; box_count];
    let mut alpha = vec![0.0f32; box_count];
    for by in 0..bh {
        let y = y0_full + by;
        for bx in 0..bw {
            let x = x0_full + bx;
            let p = &picture.rgba[(y * full_w + x) * 4..(y * full_w + x) * 4 + 4];
            let i = by * bw + bx;
            guide[i] = ((0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])) / 255.0) as f32;
            alpha[i] = small_at((x as f64 + 0.5) * sx - 0.5, (y as f64 + 0.5) * sy - 0.5) as f32;
        }
    }
    let mut mean_guide = guide.clone();
    let mut mean_alpha = alpha.clone();
    let mut mean_both: Vec<f32> = (0..box_count).map(|i| guide[i] * alpha[i]).collect();
    let mut mean_square: Vec<f32> = (0..box_count).map(|i| guide[i] * guide[i]).collect();
    box_means(&mut [&mut mean_guide, &mut mean_alpha, &mut mean_both, &mut mean_square], bw, bh, radius);
    // How small a change of brightness the edge may follow.
    const FOLLOW: f32 = 1.5e-3;
    for i in 0..box_count {
        let spread = (mean_square[i] - mean_guide[i] * mean_guide[i]).max(0.0);
        let a = (mean_both[i] - mean_guide[i] * mean_alpha[i]) / (spread + FOLLOW);
        mean_both[i] = a;
        mean_alpha[i] -= a * mean_guide[i];
    }
    box_means(&mut [&mut mean_both, &mut mean_alpha], bw, bh, radius);
    for by in 0..bh {
        for bx in 0..bw {
            let i = by * bw + bx;
            let a = (mean_both[i] * guide[i] + mean_alpha[i]).clamp(0.0, 1.0);
            out.v[(y0_full + by) * full_w + x0_full + bx] = (a * 255.0).round() as u8;
        }
    }
    out
}

/// Polygons filled odd-even into a mask `w` x `h` (a QPainter's antialiased
/// fill): four rows to each pixel, each the exact share of the pixel it
/// covers across.
pub fn fill_even_odd(polygons: &[Vec<(f64, f64)>], w: usize, h: usize) -> Mask {
    let mut out = Mask::new(w, h);
    if w == 0 || h == 0 {
        return out;
    }
    let (mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY);
    for ring in polygons {
        for p in ring {
            if p.0.is_finite() && p.1.is_finite() {
                top = top.min(p.1);
                bottom = bottom.max(p.1);
            }
        }
    }
    if !(top <= bottom) {
        return out;
    }
    let (y0, y1) = ((top.floor().max(0.0)) as usize, (bottom.ceil().min(h as f64)) as usize);
    const ROWS: usize = 4;
    let mut across: Vec<f64> = Vec::new();
    for y in y0..y1 {
        let mut cover = vec![0.0f32; w];
        for k in 0..ROWS {
            let ys = y as f64 + (k as f64 + 0.5) / ROWS as f64;
            across.clear();
            for ring in polygons {
                let n = ring.len();
                for i in 0..n {
                    let (a, b) = (ring[i], ring[(i + 1) % n]);
                    if (a.1 <= ys && ys < b.1) || (b.1 <= ys && ys < a.1) {
                        across.push(a.0 + (ys - a.1) / (b.1 - a.1) * (b.0 - a.0));
                    }
                }
            }
            across.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in across.chunks_exact(2) {
                let (xa, xb) = (pair[0].clamp(0.0, w as f64), pair[1].clamp(0.0, w as f64));
                if xb <= xa {
                    continue;
                }
                let (ia, ib) = (xa.floor() as usize, xb.floor() as usize);
                if ia == ib {
                    cover[ia.min(w - 1)] += (xb - xa) as f32;
                } else {
                    cover[ia] += ((ia + 1) as f64 - xa) as f32;
                    for c in &mut cover[ia + 1..ib] {
                        *c += 1.0;
                    }
                    if ib < w {
                        cover[ib] += (xb - ib as f64) as f32;
                    }
                }
            }
        }
        for x in 0..w {
            out.v[y * w + x] = (cover[x] / ROWS as f32 * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// `mask`, the subject of the picture `from`, carried to the picture `to`
/// along the way the picture moves between the two.
pub fn carry(mask: &Mask, from: &Image, to: &Image) -> Mask {
    if mask.is_null() || to.is_null() {
        return Mask::default();
    }
    let held = mask.scaled(to.w, to.h);
    if from.is_null() || (from.w, from.h) != (to.w, to.h) {
        return held;
    }
    // Where each pixel of `to` was in `from`.
    let flow = pixel_motion_flow(to, from);
    let (w, h) = (to.w, to.h);
    let mut out = Mask::new(w, h);
    out.v.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
        for (x, o) in line.iter_mut().enumerate() {
            let (u, v) = flow.at(x as f64, y as f64);
            let fx = (x as f32 + u).clamp(0.0, (w - 1) as f32);
            let fy = (y as f32 + v).clamp(0.0, (h - 1) as f32);
            let (x0, y0) = (fx as usize, fy as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let at = |x: usize, y: usize| f32::from(held.v[y * w + x]);
            let upper = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
            let lower = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
            *o = (upper + (lower - upper) * ty).round().clamp(0.0, 255.0) as u8;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_cuts_a_graph_where_it_costs_least() {
        // Four in a line: the first held by the source, the last by the sink,
        // the middle pair tied to each end weakly and to each other weakly in
        // the middle -- the cheapest cut is the thin tie.
        let mut g = FlowGraph::new(4);
        g.terminals(0, 100, 0);
        g.terminals(3, 0, 100);
        g.edge(0, 1, 50, 50);
        g.edge(1, 2, 3, 3);
        g.edge(2, 3, 50, 50);
        assert_eq!(g.solve(), 3);
        assert!(g.source_side(0) && g.source_side(1));
        assert!(!g.source_side(2) && !g.source_side(3));
        // One node tied to both ends passes the smaller straight through.
        let mut g = FlowGraph::new(1);
        g.terminals(0, 40, 25);
        assert_eq!(g.solve(), 25);
        assert!(g.source_side(0));
    }

    /// A picture of a red disc on a green-grey ground with a little texture, `w` x `h`.
    fn disc(w: usize, h: usize, cx: f64, cy: f64, r: f64) -> Image {
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let inside = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt() < r;
                let n = (((x * 7 + y * 13) % 11) as f64 - 5.0) * 1.5;
                let (red, green, blue) = if inside { (200.0 + n, 40.0 + n, 40.0 + n) } else { (60.0 + n, 120.0 + n, 90.0 + n) };
                let o = (y * w + x) * 4;
                rgba[o] = red as u8;
                rgba[o + 1] = green as u8;
                rgba[o + 2] = blue as u8;
                rgba[o + 3] = 255;
            }
        }
        Image { w, h, rgba }
    }

    #[test]
    fn a_polygon_is_filled_with_a_soft_edge_and_holes_stay_open() {
        // A square 4 to 12 with a hole 7 to 9, its left edge half a pixel into a pixel.
        let square = vec![(4.5, 4.0), (12.0, 4.0), (12.0, 12.0), (4.5, 12.0)];
        let hole = vec![(7.0, 7.0), (9.0, 7.0), (9.0, 9.0), (7.0, 9.0)];
        let mask = fill_even_odd(&[square, hole], 16, 16);
        let at = |x: usize, y: usize| mask.v[y * 16 + x];
        assert_eq!(at(10, 10), 255);
        assert_eq!(at(8, 8), 0, "the hole");
        assert_eq!(at(2, 10), 0);
        assert!((i32::from(at(4, 10)) - 128).abs() <= 2, "{}", at(4, 10));
        assert_eq!(at(11, 4), 255);
        assert_eq!(at(11, 12), 0);
        assert!(fill_even_odd(&[], 4, 4).v.iter().all(|&v| v == 0));
    }

    #[test]
    fn a_stroke_over_the_subject_cuts_it_out_along_its_edge() {
        let picture = disc(160, 120, 80.0, 60.0, 30.0);
        // One stroke over the disc, none over the ground.
        let strokes = vec![Stroke { keep: true, radius: 5.0, points: vec![(70.0, 60.0), (90.0, 60.0)] }];
        let mut colours = Colours::default();
        let mask = cut(&picture, &strokes, None, Some(&mut colours));
        assert_eq!((mask.w, mask.h), (160, 120));
        assert!(colours.valid());
        let at = |x: usize, y: usize| mask.v[y * mask.w + x];
        assert_eq!(at(80, 60), 255, "the middle of the disc");
        assert_eq!(at(10, 10), 0, "the corner");
        assert_eq!(at(150, 110), 0);
        // The edge is where the disc's is: inside it near the rim, outside it past the rim.
        assert!(at(80 + 26, 60) > 200, "{}", at(106, 60));
        assert!(at(80 + 36, 60) < 50, "{}", at(116, 60));
        // About the disc's area.
        let area = mask.v.iter().filter(|&&v| v >= 128).count() as f64;
        let want = std::f64::consts::PI * 30.0 * 30.0;
        assert!((area - want).abs() / want < 0.12, "area {area} against {want}");
        // No stroke over the subject and nothing carried: nothing.
        assert!(cut(&picture, &[], None, None).v.iter().all(|&v| v == 0));
        // A stroke over the ground that falls on the disc's side of a tie is not asked to keep it.
        let rest = vec![Stroke { keep: false, radius: 5.0, points: vec![(10.0, 10.0), (30.0, 10.0)] }];
        assert!(cut(&picture, &rest, None, None).v.iter().all(|&v| v == 0));
    }

    #[test]
    fn the_subject_is_carried_to_the_next_picture_and_cut_again_from_there() {
        let first = disc(160, 120, 70.0, 60.0, 28.0);
        let next = disc(160, 120, 78.0, 60.0, 28.0);
        let strokes = vec![Stroke { keep: true, radius: 5.0, points: vec![(60.0, 60.0), (80.0, 60.0)] }];
        let mask = cut(&first, &strokes, None, None);
        let carried = carry(&mask, &first, &next);
        let at = |m: &Mask, x: usize, y: usize| m.v[y * m.w + x];
        // The carried subject has moved with the disc: its new edge is covered, its old edge is not.
        assert!(at(&carried, 78 + 24, 60) > 128, "{}", at(&carried, 102, 60));
        assert!(at(&carried, 70 - 26, 60) < 128, "{}", at(&carried, 44, 60));
        // Cut again from there, with no stroke at all, it holds the disc where it now is.
        let again = cut(&next, &[], Some(&carried), None);
        assert!(at(&again, 78, 60) == 255 && at(&again, 5, 5) == 0);
        let area = again.v.iter().filter(|&&v| v >= 128).count() as f64;
        let want = std::f64::consts::PI * 28.0 * 28.0;
        assert!((area - want).abs() / want < 0.15, "area {area} against {want}");
        // Pictures of other sizes: the mask is just drawn to the size wanted.
        let wrong = carry(&mask, &disc(80, 60, 35.0, 30.0, 14.0), &next);
        assert_eq!((wrong.w, wrong.h), (160, 120));
    }
}
