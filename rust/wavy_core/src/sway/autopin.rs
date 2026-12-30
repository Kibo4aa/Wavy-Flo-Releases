//! Pins put by themselves on a strand-shaped picture -- a lock of hair, a
//! ribbon, a tail: the path through the middle of the shape from its root end
//! to the farthest point, pins spread evenly along it, root first
//! (plugins/sway/autopin.cpp).

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use super::mesh::Image;
use super::vec::{clampd, length, lerp, Vec2};

pub const ROOT_TOP: i32 = 0;
pub const ROOT_BOTTOM: i32 = 1;
pub const ROOT_LEFT: i32 = 2;
pub const ROOT_RIGHT: i32 = 3;

pub fn polyline_length(points: &[Vec2]) -> f64 {
    let mut total = 0.0;
    for i in 1..points.len() {
        total += length(points[i] - points[i - 1]);
    }
    total
}

/// A cell waiting in Dijkstra's queue, the nearest first, then the lowest cell
/// -- std::priority_queue over std::greater<std::pair<double, int>>.
#[derive(PartialEq)]
struct Queued(f64, i32);
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed: BinaryHeap gives the largest, the C++ queue the smallest.
        other.0.partial_cmp(&self.0).unwrap_or(Ordering::Equal).then(other.1.cmp(&self.1))
    }
}

/// `count` 0 works it out from the strand's length (3 to 10 pins). Points are
/// in picture pixels. With `root_edge`, two more near the two ends of the root
/// end -- pins there keep a wide root from turning with the strand -- or none,
/// when the root end is too narrow to need them.
pub fn auto_strand_pins(img: &Image, count: i32, root: i32, threshold: i32, mut root_edge: Option<&mut Vec<Vec2>>) -> Vec<Vec2> {
    let mut out = Vec::new();
    if let Some(edge) = root_edge.as_deref_mut() {
        edge.clear();
    }
    if img.is_empty() {
        return out;
    }
    // A grid of at most some 360 cells across: plenty for placing pins.
    let s = 1.max((f64::from(img.width.max(img.height)) / 360.0).ceil() as i32);
    let (gw, gh) = ((img.width + s - 1) / s, (img.height + s - 1) / s);
    let n = gw as usize * gh as usize;
    let mut m = vec![false; n];
    for y in 0..img.height {
        let row = &img.rgba[y as usize * img.width as usize * 4..(y as usize + 1) * img.width as usize * 4];
        for x in 0..img.width {
            if i32::from(row[x as usize * 4 + 3]) > threshold {
                m[(y / s) as usize * gw as usize + (x / s) as usize] = true;
            }
        }
    }

    // The largest 8-connected piece.
    let mut label = vec![-1i32; n];
    let (mut best_label, mut labels) = (-1, 0);
    let mut best_size = 0usize;
    let mut stack: Vec<i32> = Vec::new();
    for i in 0..n {
        if !m[i] || label[i] >= 0 {
            continue;
        }
        let mut size = 0usize;
        stack.push(i as i32);
        label[i] = labels;
        while let Some(c) = stack.pop() {
            size += 1;
            let (cx, cy) = (c % gw, c / gw);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= gw || ny >= gh {
                        continue;
                    }
                    let ni = ny as usize * gw as usize + nx as usize;
                    if m[ni] && label[ni] < 0 {
                        label[ni] = labels;
                        stack.push(ni as i32);
                    }
                }
            }
        }
        if size > best_size {
            best_size = size;
            best_label = labels;
        }
        labels += 1;
    }
    if best_size < 3 {
        return out;
    }
    for i in 0..n {
        m[i] = label[i] == best_label;
    }

    // The distance to the background (chamfer 3-4; outside the grid is background).
    const INF: i32 = 1 << 29;
    let mut dt: Vec<i32> = m.iter().map(|&inside| if inside { INF } else { 0 }).collect();
    let at = |dt: &[i32], x: i32, y: i32| -> i32 {
        if x < 0 || y < 0 || x >= gw || y >= gh {
            return 0;
        }
        dt[y as usize * gw as usize + x as usize]
    };
    for y in 0..gh {
        for x in 0..gw {
            let i = y as usize * gw as usize + x as usize;
            if dt[i] == 0 {
                continue;
            }
            let d = dt[i]
                .min(at(&dt, x - 1, y) + 3)
                .min(at(&dt, x, y - 1) + 3)
                .min(at(&dt, x - 1, y - 1) + 4)
                .min(at(&dt, x + 1, y - 1) + 4);
            dt[i] = d;
        }
    }
    for y in (0..gh).rev() {
        for x in (0..gw).rev() {
            let i = y as usize * gw as usize + x as usize;
            if dt[i] == 0 {
                continue;
            }
            let d = dt[i]
                .min(at(&dt, x + 1, y) + 3)
                .min(at(&dt, x, y + 1) + 3)
                .min(at(&dt, x + 1, y + 1) + 4)
                .min(at(&dt, x - 1, y + 1) + 4);
            dt[i] = d;
        }
    }

    // The root: the middle of the shape's end on the side asked for.
    let key = |x: i32, y: i32| match root {
        ROOT_TOP => y,
        ROOT_BOTTOM => -y,
        ROOT_LEFT => x,
        _ => -x,
    };
    let cell = |i: usize| ((i % gw as usize) as i32, (i / gw as usize) as i32);
    let mut extreme = INF;
    for i in 0..n {
        if m[i] {
            let (x, y) = cell(i);
            extreme = extreme.min(key(x, y));
        }
    }
    // Where that end is cut off flat by the picture's edge, every cell of it is
    // as near an edge as the next: the middle is taken across the end itself,
    // and the distance to the outline only settles ties.
    let end_runs_across = root == ROOT_TOP || root == ROOT_BOTTOM;
    let mut middle = 0.0f64;
    let (mut ends, mut end_low, mut end_high) = (0, INF, -INF);
    for i in 0..n {
        let (x, y) = cell(i);
        if !m[i] || key(x, y) > extreme + 2 {
            continue;
        }
        let across = if end_runs_across { x } else { y };
        middle += f64::from(across);
        end_low = end_low.min(across);
        end_high = end_high.max(across);
        ends += 1;
    }
    if ends == 0 {
        return out;
    }
    middle /= f64::from(ends);
    let mut seed = -1i32;
    let mut seed_off = 1e300;
    for i in 0..n {
        let (x, y) = cell(i);
        if !m[i] || key(x, y) > extreme + 2 {
            continue;
        }
        let off = (f64::from(if end_runs_across { x } else { y }) - middle).abs() - f64::from(dt[i]) * 1e-3;
        if off < seed_off {
            seed_off = off;
            seed = i as i32;
        }
    }
    if seed < 0 {
        return out;
    }

    let dijkstra = |through_middle: bool| -> (Vec<f64>, Vec<i32>) {
        let mut dist = vec![1e300f64; n];
        let mut parent = vec![-1i32; n];
        let mut queue = BinaryHeap::new();
        dist[seed as usize] = 0.0;
        queue.push(Queued(0.0, seed));
        while let Some(Queued(d, c)) = queue.pop() {
            if d > dist[c as usize] {
                continue;
            }
            let (cx, cy) = (c % gw, c / gw);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= gw || ny >= gh {
                        continue;
                    }
                    let ni = ny as usize * gw as usize + nx as usize;
                    if !m[ni] {
                        continue;
                    }
                    let step = if dx != 0 && dy != 0 { 1.41421356 } else { 1.0 };
                    // Through the middle: cells far from the edge cost less.
                    let w = if through_middle { step * (1.0 + 6.0 / (f64::from(dt[ni]) / 3.0 + 0.5)) } else { step };
                    if d + w < dist[ni] {
                        dist[ni] = d + w;
                        parent[ni] = c;
                        queue.push(Queued(dist[ni], ni as i32));
                    }
                }
            }
        }
        (dist, parent)
    };
    let (plain, _) = dijkstra(false);
    let mut tip = seed as usize;
    for i in 0..n {
        if m[i] && plain[i] < 1e299 && plain[i] > plain[tip] {
            tip = i;
        }
    }
    let (_, mid_parent) = dijkstra(true);

    let sf = f64::from(s);
    let mut path = Vec::new();
    let mut c = tip as i32;
    while c >= 0 {
        path.push(Vec2::new((f64::from(c % gw) + 0.5) * sf, (f64::from(c / gw) + 0.5) * sf));
        c = mid_parent[c as usize];
    }
    path.reverse();
    if path.len() < 2 {
        return out;
    }
    let mut smooth = path.clone();
    const R: i64 = 3;
    for i in 1..path.len() - 1 {
        let mut sum = Vec2::default();
        let mut k = 0;
        for j in i as i64 - R..=i as i64 + R {
            if j < 0 || j >= path.len() as i64 {
                continue;
            }
            sum += path[j as usize];
            k += 1;
        }
        smooth[i] = sum / f64::from(k);
    }

    let total = polyline_length(&smooth);
    if total < 1.0 {
        return out;
    }
    // The two ends of the root end, a little in from each and just inside the
    // shape -- when it is wide enough for the strand to turn it.
    if let Some(edge) = root_edge {
        if end_high - end_low + 1 >= 5 && f64::from(end_high - end_low + 1) * sf >= 0.08 * total {
            let inset = 0.18 * f64::from(end_high - end_low);
            let near_side = root == ROOT_TOP || root == ROOT_LEFT;
            let depth = if near_side { f64::from(extreme) + 1.0 } else { f64::from(-extreme) - 1.0 };
            for across in [f64::from(end_low) + inset, f64::from(end_high) - inset] {
                let c = if end_runs_across { Vec2::new(across, depth) } else { Vec2::new(depth, across) };
                edge.push(Vec2::new((c.x + 0.5) * sf, (c.y + 0.5) * sf));
            }
        }
    }
    let mut pins = if count > 0 { count } else { (((total / 120.0).round() as i32) + 1).clamp(3, 10) };
    pins = pins.clamp(2, 40);
    let mut cumulative = vec![0.0f64; smooth.len()];
    for i in 1..smooth.len() {
        cumulative[i] = cumulative[i - 1] + length(smooth[i] - smooth[i - 1]);
    }
    let mut segment = 1usize;
    for k in 0..pins {
        let target = (0.03 + 0.94 * f64::from(k) / f64::from(pins - 1)) * total;
        while segment + 1 < smooth.len() && cumulative[segment] < target {
            segment += 1;
        }
        let span = cumulative[segment] - cumulative[segment - 1];
        let a = if span > 1e-9 { (target - cumulative[segment - 1]) / span } else { 0.0 };
        out.push(lerp(smooth[segment - 1], smooth[segment], clampd(a, 0.0, 1.0)));
    }
    out
}
