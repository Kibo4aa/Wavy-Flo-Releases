//! A sparse symmetric positive definite solve (plugins/sway/sparse.cpp):
//! reverse Cuthill-McKee ordering, then an envelope (profile) Cholesky
//! factorisation. The mesh's matrices are banded once reordered, so the
//! envelope stays narrow; the factorisation runs once per rig and each frame
//! only substitutes back.

/// The lower triangle of a symmetric matrix, in the order its values came.
pub struct SymSparse {
    rows: Vec<Vec<(i32, f64)>>,
}

impl SymSparse {
    pub fn new(n: usize) -> Self {
        SymSparse { rows: vec![Vec::new(); n] }
    }
    /// `v` at (r, c). Callers add whole symmetric contributions; only the
    /// lower triangle (c <= r) is kept, so each off-diagonal value comes once.
    pub fn add(&mut self, r: i32, c: i32, v: f64) {
        if c > r {
            return;
        }
        self.rows[r as usize].push((c, v));
    }
    pub fn n(&self) -> usize {
        self.rows.len()
    }
}

/// std::sort on a short list: an insertion sort, which keeps equal ones in
/// the order they came -- what the C++ library does with 32 or fewer, and a
/// vertex of the lattice never has more than six neighbours.
fn sort_by_degree(list: &mut [i32], degree: impl Fn(i32) -> usize) {
    for i in 1..list.len() {
        let value = list[i];
        let mut hole = i;
        while hole > 0 && degree(value) < degree(list[hole - 1]) {
            list[hole] = list[hole - 1];
            hole -= 1;
        }
        list[hole] = value;
    }
}

/// Breadth-first levels from `start` over the nodes not yet ordered; the last level.
fn last_level(adj: &[Vec<i32>], done: &[bool], start: i32, stamp: &mut [i32], mark: i32, depth: &mut i32) -> Vec<i32> {
    let mut level = vec![start];
    let mut next = Vec::new();
    stamp[start as usize] = mark;
    *depth = 0;
    loop {
        next.clear();
        for &v in &level {
            for &u in &adj[v as usize] {
                if !done[u as usize] && stamp[u as usize] != mark {
                    stamp[u as usize] = mark;
                    next.push(u);
                }
            }
        }
        if next.is_empty() {
            return level;
        }
        std::mem::swap(&mut level, &mut next);
        *depth += 1;
    }
}

/// Reverse Cuthill-McKee order for a graph of adjacency lists:
/// order[new index] = old index.
pub fn rcm_order(adj: &[Vec<i32>]) -> Vec<i32> {
    let n = adj.len();
    let mut order = Vec::with_capacity(n);
    let mut done = vec![false; n];
    let mut stamp = vec![-1i32; n];
    let mut mark = 0;
    let degree = |v: i32| adj[v as usize].len();
    loop {
        let mut start = -1i32;
        for i in 0..n as i32 {
            if !done[i as usize] && (start < 0 || degree(i) < degree(start)) {
                start = i;
            }
        }
        if start < 0 {
            break;
        }
        // A pseudo-peripheral node (George and Liu): to the far end a few times.
        let mut depth = 0;
        let mut far = last_level(adj, &done, start, &mut stamp, mark, &mut depth);
        mark += 1;
        for _ in 0..6 {
            let mut candidate = far[0];
            for &v in &far {
                if degree(v) < degree(candidate) {
                    candidate = v;
                }
            }
            let mut d2 = 0;
            let far2 = last_level(adj, &done, candidate, &mut stamp, mark, &mut d2);
            mark += 1;
            if d2 <= depth {
                break;
            }
            depth = d2;
            start = candidate;
            far = far2;
        }
        let mut queue = vec![start];
        done[start as usize] = true;
        let mut head = 0;
        let mut neighbours = Vec::new();
        while head < queue.len() {
            let v = queue[head];
            head += 1;
            order.push(v);
            neighbours.clear();
            for &u in &adj[v as usize] {
                if !done[u as usize] {
                    done[u as usize] = true;
                    neighbours.push(u);
                }
            }
            sort_by_degree(&mut neighbours, degree);
            queue.extend_from_slice(&neighbours);
        }
    }
    order.reverse();
    order
}

/// A Cholesky factorisation kept to each row's envelope.
#[derive(Clone, Default)]
pub struct EnvelopeCholesky {
    ok: bool,
    n: usize,
    perm: Vec<i32>,
    first: Vec<i32>,
    row_start: Vec<usize>,
    vals: Vec<f64>,
}

impl EnvelopeCholesky {
    /// `perm[new index] = old index`; empty is the identity. False when the
    /// matrix is not positive definite, or too big to hold.
    pub fn factor(&mut self, a: &SymSparse, perm: &[i32]) -> bool {
        self.ok = false;
        let n = a.n();
        self.n = n;
        self.perm = if perm.len() == n { perm.to_vec() } else { (0..n as i32).collect() };
        let mut iperm = vec![0i32; n];
        for (i, &p) in self.perm.iter().enumerate() {
            iperm[p as usize] = i as i32;
        }
        self.first = (0..n as i32).collect();
        for (r, row) in a.rows.iter().enumerate() {
            for &(c, _) in row {
                let (x, y) = (iperm[r], iperm[c as usize]);
                let (big, small) = (x.max(y) as usize, x.min(y));
                self.first[big] = self.first[big].min(small);
            }
        }
        self.row_start = vec![0; n + 1];
        for i in 0..n {
            self.row_start[i + 1] = self.row_start[i] + (i as i32 - self.first[i] + 1) as usize;
        }
        if self.row_start[n] > 60 * 1000 * 1000 {
            return false; // some 480 MB: refused
        }
        self.vals = vec![0.0; self.row_start[n]];
        for (r, row) in a.rows.iter().enumerate() {
            for &(c, v) in row {
                let (x, y) = (iperm[r], iperm[c as usize]);
                let (big, small) = (x.max(y) as usize, x.min(y));
                self.vals[self.row_start[big] + (small - self.first[big]) as usize] += v;
            }
        }
        let mut max_diagonal = 0.0f64;
        for i in 0..n {
            let d = self.vals[self.row_start[i] + (i as i32 - self.first[i]) as usize].abs();
            max_diagonal = super::larger(max_diagonal, d);
        }
        let tiny = super::larger(1e-300, max_diagonal * 1e-14);

        for i in 0..n {
            let fi = self.first[i] as usize;
            let (before, rest) = self.vals.split_at_mut(self.row_start[i]);
            let li = &mut rest[..i - fi + 1];
            for j in fi..i {
                let fj = self.first[j] as usize;
                let lj = &before[self.row_start[j]..self.row_start[j] + (j - fj + 1)];
                let k0 = fi.max(fj);
                let mut sum = li[j - fi];
                for (&a, &b) in li[k0 - fi..j - fi].iter().zip(&lj[k0 - fj..j - fj]) {
                    sum -= a * b;
                }
                li[j - fi] = sum / lj[j - fj];
            }
            let mut d = li[i - fi];
            for &v in &li[..i - fi] {
                d -= v * v;
            }
            if !(d > tiny) {
                return false;
            }
            li[i - fi] = d.sqrt();
        }
        self.ok = true;
        true
    }

    /// Solves A x = b in place, b in the original numbering.
    pub fn solve(&self, b: &mut [f64]) {
        if !self.ok {
            return;
        }
        let n = self.n;
        let mut y: Vec<f64> = self.perm.iter().map(|&p| b[p as usize]).collect();
        // L y = b
        for i in 0..n {
            let fi = self.first[i] as usize;
            let li = &self.vals[self.row_start[i]..self.row_start[i] + (i - fi + 1)];
            let mut s = y[i];
            for (&l, &v) in li[..i - fi].iter().zip(&y[fi..i]) {
                s -= l * v;
            }
            y[i] = s / li[i - fi];
        }
        // L^T x = y
        for i in (0..n).rev() {
            let fi = self.first[i] as usize;
            let li = &self.vals[self.row_start[i]..self.row_start[i] + (i - fi + 1)];
            let xi = y[i] / li[i - fi];
            y[i] = xi;
            for (v, &l) in y[fi..i].iter_mut().zip(&li[..i - fi]) {
                *v -= l * xi;
            }
        }
        for (i, &p) in self.perm.iter().enumerate() {
            b[p as usize] = y[i];
        }
    }

    /// Solves for two right-hand sides at once: each the very sums `solve`
    /// makes, in the same order, but the factor read once for both.
    pub fn solve_pair(&self, a: &mut [f64], b: &mut [f64]) {
        if !self.ok {
            return;
        }
        let n = self.n;
        let mut y: Vec<[f64; 2]> = self.perm.iter().map(|&p| [a[p as usize], b[p as usize]]).collect();
        for i in 0..n {
            let fi = self.first[i] as usize;
            let li = &self.vals[self.row_start[i]..self.row_start[i] + (i - fi + 1)];
            let mut s = y[i];
            for (&l, v) in li[..i - fi].iter().zip(&y[fi..i]) {
                s[0] -= l * v[0];
                s[1] -= l * v[1];
            }
            let d = li[i - fi];
            y[i] = [s[0] / d, s[1] / d];
        }
        for i in (0..n).rev() {
            let fi = self.first[i] as usize;
            let li = &self.vals[self.row_start[i]..self.row_start[i] + (i - fi + 1)];
            let d = li[i - fi];
            let x = [y[i][0] / d, y[i][1] / d];
            y[i] = x;
            for (v, &l) in y[fi..i].iter_mut().zip(&li[..i - fi]) {
                v[0] -= l * x[0];
                v[1] -= l * x[1];
            }
        }
        for (i, &p) in self.perm.iter().enumerate() {
            a[p as usize] = y[i][0];
            b[p as usize] = y[i][1];
        }
    }

    pub fn is_ok(&self) -> bool {
        self.ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_system_is_solved() {
        // A path graph's Laplacian plus the identity: positive definite.
        let n = 6;
        let mut a = SymSparse::new(n);
        let mut adj = vec![Vec::new(); n];
        for i in 0..n as i32 {
            a.add(i, i, 3.0);
            if i + 1 < n as i32 {
                a.add(i + 1, i, -1.0);
                adj[i as usize].push(i + 1);
                adj[(i + 1) as usize].push(i);
            }
        }
        let mut chol = EnvelopeCholesky::default();
        assert!(chol.factor(&a, &rcm_order(&adj)));
        let x = [1.0, -2.0, 0.5, 4.0, 0.0, 1.5];
        // b = A x
        let mut b: Vec<f64> = (0..n)
            .map(|i| {
                3.0 * x[i] - if i > 0 { x[i - 1] } else { 0.0 } - if i + 1 < n { x[i + 1] } else { 0.0 }
            })
            .collect();
        chol.solve(&mut b);
        for i in 0..n {
            assert!((b[i] - x[i]).abs() < 1e-12, "{b:?}");
        }
    }
}
