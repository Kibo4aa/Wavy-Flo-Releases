//! Solve Camera, part one (camera_follow.cpp): corners found and followed
//! through the pictures -- matched coarse to fine over smaller copies
//! (Lucas-Kanade), checked by following them back, and new ones found where
//! too few are left.

use crate::camera_solve::{Pt, Track};

/// A picture in grey, as floats 0..255.
#[derive(Clone, Default)]
struct Grey {
    width: usize,
    height: usize,
    v: Vec<f32>,
}

impl Grey {
    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        self.v[y * self.width + x]
    }

    /// Read between pixels; the caller keeps (x, y) a pixel inside the edges
    /// (held there all the same, so nothing is read past them).
    fn between(&self, x: f64, y: f64) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
        let x0 = (x0.max(0.0) as usize).min(self.width - 1);
        let y0 = (y0.max(0.0) as usize).min(self.height - 1);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let top = self.at(x0, y0) + (self.at(x1, y0) - self.at(x0, y0)) * fx;
        let bottom = self.at(x0, y1) + (self.at(x1, y1) - self.at(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
}

/// greyOf: a picture of 8-bit red, green, blue, alpha, row after row.
fn grey_of(w: usize, h: usize, rgba: &[u8]) -> Grey {
    let mut g = Grey { width: w, height: h, v: vec![0.0; w * h] };
    for (o, p) in g.v.iter_mut().zip(rgba.chunks_exact(4)) {
        *o = 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
    }
    g
}

/// Half the size, softened first by [1 4 6 4 1] / 16 both ways.
fn halved(g: &Grey) -> Grey {
    let (w, h) = (g.width, g.height);
    const K: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
    let mut across = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            for i in -2i64..=2 {
                sum += K[(i + 2) as usize] * g.at((x as i64 + i).clamp(0, w as i64 - 1) as usize, y);
            }
            across[y * w + x] = sum;
        }
    }
    let mut half = Grey { width: (w / 2).max(1), height: (h / 2).max(1), v: Vec::new() };
    half.v = vec![0.0; half.width * half.height];
    for y in 0..half.height {
        for x in 0..half.width {
            let mut sum = 0.0f32;
            for i in -2i64..=2 {
                sum += K[(i + 2) as usize] * across[((2 * y as i64 + i).clamp(0, h as i64 - 1) as usize) * w + (2 * x).min(w - 1)];
            }
            half.v[y * half.width + x] = sum;
        }
    }
    half
}

/// A picture and its smaller copies, with the slopes of each.
struct Pyramid {
    levels: Vec<Grey>,
    dx: Vec<Grey>,
    dy: Vec<Grey>,
}

fn pyramid_of(w: usize, h: usize, rgba: &[u8]) -> Pyramid {
    let mut levels = vec![grey_of(w, h, rgba)];
    while levels.len() < 5 && levels.last().is_some_and(|l| l.width >= 80 && l.height >= 80) {
        let next = halved(levels.last().expect("a level"));
        levels.push(next);
    }
    let (mut dx, mut dy) = (Vec::new(), Vec::new());
    for g in &levels {
        let mut gx = Grey { width: g.width, height: g.height, v: vec![0.0; g.v.len()] };
        let mut gy = gx.clone();
        // Scharr's slopes, read where all nine neighbours are.
        for y in 1..g.height.saturating_sub(1) {
            for x in 1..g.width.saturating_sub(1) {
                let (a, b, c) = (g.at(x - 1, y - 1), g.at(x, y - 1), g.at(x + 1, y - 1));
                let (d, f) = (g.at(x - 1, y), g.at(x + 1, y));
                let (hh, i, j) = (g.at(x - 1, y + 1), g.at(x, y + 1), g.at(x + 1, y + 1));
                let at = y * g.width + x;
                gx.v[at] = (3.0 * (c - a) + 10.0 * (f - d) + 3.0 * (j - hh)) / 32.0;
                gy.v[at] = (3.0 * (hh - a) + 10.0 * (i - b) + 3.0 * (j - c)) / 32.0;
            }
        }
        dx.push(gx);
        dy.push(gy);
    }
    Pyramid { levels, dx, dy }
}

/// The window followed: 15 by 15 pixels.
const RADIUS: i64 = 7;
const SIDE: usize = (2 * RADIUS + 1) as usize;

/// followPoint: where `from` (a place in the picture of `a`) is in the
/// picture of `b`, starting from the guess `guess` (a place in b's picture):
/// the place found and how unlike the two windows are there. None when lost.
fn follow_point(a: &Pyramid, b: &Pyramid, from: Pt, guess: Pt) -> Option<(Pt, f64)> {
    let top = a.levels.len().min(b.levels.len()) - 1;
    let mut dx = (guess.0 - from.0) / f64::from(1u32 << top);
    let mut dy = (guess.1 - from.1) / f64::from(1u32 << top);
    let mut values = [0.0f32; SIDE * SIDE];
    let mut slope_x = [0.0f32; SIDE * SIDE];
    let mut slope_y = [0.0f32; SIDE * SIDE];
    for level in (0..=top).rev() {
        let (image, next) = (&a.levels[level], &b.levels[level]);
        let scale = 1.0 / f64::from(1u32 << level);
        let (px, py) = (from.0 * scale, from.1 * scale);
        let margin = (RADIUS + 2) as f64;
        if px < margin || py < margin || px > image.width as f64 - 1.0 - margin || py > image.height as f64 - 1.0 - margin {
            if level == 0 {
                return None;
            }
            dx *= 2.0;
            dy *= 2.0;
            continue;
        }
        let (mut gxx, mut gxy, mut gyy) = (0.0f64, 0.0f64, 0.0f64);
        let mut n = 0;
        for wy in -RADIUS..=RADIUS {
            for wx in -RADIUS..=RADIUS {
                let (x, y) = (px + wx as f64, py + wy as f64);
                values[n] = image.between(x, y);
                slope_x[n] = a.dx[level].between(x, y);
                slope_y[n] = a.dy[level].between(x, y);
                gxx += f64::from(slope_x[n]) * f64::from(slope_x[n]);
                gxy += f64::from(slope_x[n]) * f64::from(slope_y[n]);
                gyy += f64::from(slope_y[n]) * f64::from(slope_y[n]);
                n += 1;
            }
        }
        let det = gxx * gyy - gxy * gxy;
        let smallest = (gxx + gyy) / 2.0 - (((gxx - gyy) * (gxx - gyy) / 4.0 + gxy * gxy).max(0.0)).sqrt();
        if !(det > 1e-6) || smallest / ((SIDE * SIDE) as f64) < 1e-3 {
            return None;
        }
        for _ in 0..24 {
            let (qx, qy) = (px + dx, py + dy);
            if qx < margin || qy < margin || qx > next.width as f64 - 1.0 - margin || qy > next.height as f64 - 1.0 - margin {
                return None;
            }
            let (mut bx, mut by) = (0.0f64, 0.0f64);
            let mut n = 0;
            for wy in -RADIUS..=RADIUS {
                for wx in -RADIUS..=RADIUS {
                    let e = f64::from(values[n]) - f64::from(next.between(qx + wx as f64, qy + wy as f64));
                    bx += e * f64::from(slope_x[n]);
                    by += e * f64::from(slope_y[n]);
                    n += 1;
                }
            }
            let (step_x, step_y) = ((gyy * bx - gxy * by) / det, (gxx * by - gxy * bx) / det);
            dx += step_x;
            dy += step_y;
            if step_x * step_x + step_y * step_y < 1e-4 {
                break;
            }
        }
        if level > 0 {
            dx *= 2.0;
            dy *= 2.0;
        }
    }
    let found = (from.0 + dx, from.1 + dy);
    // How unlike the two windows are, on average, at the finest level.
    let (image, next) = (&a.levels[0], &b.levels[0]);
    let mut sum = 0.0f64;
    for wy in -RADIUS..=RADIUS {
        for wx in -RADIUS..=RADIUS {
            sum += (f64::from(image.between(from.0 + wx as f64, from.1 + wy as f64)) - f64::from(next.between(found.0 + wx as f64, found.1 + wy as f64))).abs();
        }
    }
    let difference = sum / (SIDE * SIDE) as f64;
    (found.0.is_finite() && found.1.is_finite()).then_some((found, difference))
}

/// Corners found and followed picture after picture.
pub struct Follower {
    wanted: usize,
    spacing: f64,
    last: Option<Pyramid>,
    frames: usize,
    tracks: Vec<Track>,
    /// Those still followed: their track and how they moved last.
    live: Vec<usize>,
    moved: Vec<Pt>,
}

impl Follower {
    /// `wanted`: how many corners to keep following.
    pub fn new(wanted: i32) -> Follower {
        Follower { wanted: wanted.max(8) as usize, spacing: 10.0, last: None, frames: 0, tracks: Vec::new(), live: Vec::new(), moved: Vec::new() }
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Every corner followed so far, the lost ones too.
    pub fn tracks(&self) -> Vec<Track> {
        self.tracks.clone()
    }

    /// The shot's next picture (8-bit red, green, blue, alpha, row after row);
    /// every picture the same size.
    pub fn add(&mut self, width: usize, height: usize, rgba: &[u8]) {
        if width == 0 || height == 0 || rgba.len() < width * height * 4 {
            return;
        }
        let now = pyramid_of(width, height, rgba);
        let base = &now.levels[0];
        if self.frames == 0 {
            self.spacing = 6.0f64.max(base.width.min(base.height) as f64 / 36.0);
        }
        // The live corners followed into this picture, and back again to be sure.
        if self.frames > 0 && !self.live.is_empty() {
            if let Some(last) = &self.last {
                let (mut keep, mut keep_moved) = (Vec::new(), Vec::new());
                for i in 0..self.live.len() {
                    let id = self.live[i];
                    let from = *self.tracks[id].at.last().expect("a place");
                    let guess = (from.0 + self.moved[i].0, from.1 + self.moved[i].1);
                    let Some((there, unlike)) = follow_point(last, &now, from, guess) else { continue };
                    let Some((back, _)) = follow_point(&now, last, there, from) else { continue };
                    if (back.0 - from.0).hypot(back.1 - from.1) > 0.5 {
                        continue;
                    }
                    if unlike > 24.0 {
                        continue;
                    }
                    self.tracks[id].at.push(there);
                    keep.push(id);
                    keep_moved.push((there.0 - from.0, there.1 - from.1));
                }
                self.live = keep;
                self.moved = keep_moved;
            }
        }
        // New corners where too few are left: the strongest, apart from the others.
        if self.live.len() < self.wanted * 9 / 10 {
            self.new_corners(&now);
        }
        self.last = Some(now);
        self.frames += 1;
    }

    fn new_corners(&mut self, now: &Pyramid) {
        let base = &now.levels[0];
        let (w, h) = (base.width, base.height);
        let (gx, gy) = (&now.dx[0], &now.dy[0]);
        let edge = (RADIUS + 4) as usize;
        if w <= 2 * edge || h <= 2 * edge {
            return;
        }
        // The structure's smaller strength over a 5 by 5 window, on a grid of 2.
        let mut strength = vec![0.0f32; w * h];
        let mut most = 0.0f32;
        let mut y = edge;
        while y < h - edge {
            let mut x = edge;
            while x < w - edge {
                let (mut xx, mut xy, mut yy) = (0.0f64, 0.0f64, 0.0f64);
                for j in -2i64..=2 {
                    for i in -2i64..=2 {
                        let (px, py) = ((x as i64 + i) as usize, (y as i64 + j) as usize);
                        let (sx, sy) = (f64::from(gx.at(px, py)), f64::from(gy.at(px, py)));
                        xx += sx * sx;
                        xy += sx * sy;
                        yy += sy * sy;
                    }
                }
                let s = ((xx + yy) / 2.0 - (((xx - yy) * (xx - yy) / 4.0 + xy * xy).max(0.0)).sqrt()) as f32;
                strength[y * w + x] = s;
                most = most.max(s);
                x += 2;
            }
            y += 2;
        }
        let mut strong: Vec<(f32, usize)> = Vec::new();
        let mut y = edge;
        while y < h - edge {
            let mut x = edge;
            while x < w - edge {
                let s = strength[y * w + x];
                if s < most * 0.02 || s <= 0.0 {
                    x += 2;
                    continue;
                }
                let mut peak = true;
                'around: for j in (-2i64..=2).step_by(2) {
                    for i in (-2i64..=2).step_by(2) {
                        let (ny, nx) = (y as i64 + j, x as i64 + i);
                        if (i != 0 || j != 0) && ny >= edge as i64 && ny < (h - edge) as i64 && nx >= edge as i64 && nx < (w - edge) as i64 && strength[ny as usize * w + nx as usize] > s {
                            peak = false;
                            break 'around;
                        }
                    }
                }
                if peak {
                    strong.push((s, y * w + x));
                }
                x += 2;
            }
            y += 2;
        }
        strong.sort_by(|p, q| q.0.partial_cmp(&p.0).unwrap_or(std::cmp::Ordering::Equal).then(p.1.cmp(&q.1)));
        // Taken places, on a grid as fine as the spacing.
        let cell = self.spacing;
        let cols = (w as f64 / cell).ceil() as usize + 1;
        let rows = (h as f64 / cell).ceil() as usize + 1;
        let mut taken: Vec<Vec<Pt>> = vec![Vec::new(); cols * rows];
        let cell_of = |p: Pt| ((p.1 / cell) as i64).clamp(0, rows as i64 - 1) as usize * cols + ((p.0 / cell) as i64).clamp(0, cols as i64 - 1) as usize;
        let vacant = |taken: &Vec<Vec<Pt>>, p: Pt| -> bool {
            let cx = ((p.0 / cell) as i64).clamp(0, cols as i64 - 1) as usize;
            let cy = ((p.1 / cell) as i64).clamp(0, rows as i64 - 1) as usize;
            for j in cy.saturating_sub(1)..=(rows - 1).min(cy + 1) {
                for i in cx.saturating_sub(1)..=(cols - 1).min(cx + 1) {
                    for q in &taken[j * cols + i] {
                        if (q.0 - p.0).hypot(q.1 - p.1) < cell {
                            return false;
                        }
                    }
                }
            }
            true
        };
        for &id in &self.live {
            let p = *self.tracks[id].at.last().expect("a place");
            taken[cell_of(p)].push(p);
        }
        for &(_, at) in &strong {
            if self.live.len() >= self.wanted {
                break;
            }
            let p = ((at % w) as f64, (at / w) as f64);
            if !vacant(&taken, p) {
                continue;
            }
            taken[cell_of(p)].push(p);
            self.tracks.push(Track { first: self.frames as i32, at: vec![p] });
            self.live.push(self.tracks.len() - 1);
            self.moved.push((0.0, 0.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A textured picture, slid by (dx, dy): the same texture, seen from a shifted camera.
    fn picture(w: usize, h: usize, dx: f64, dy: f64) -> Vec<u8> {
        let mut rgba = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f64 - dx, y as f64 - dy);
                let n = 128.0 + 50.0 * (u * 0.31).sin() * (v * 0.27).cos() + 40.0 * (u * 0.09 + v * 0.13).sin() + 30.0 * (u * 0.55).cos() * (v * 0.5).sin();
                let value = n.clamp(0.0, 255.0) as u8;
                let o = (y * w + x) * 4;
                rgba[o] = value;
                rgba[o + 1] = value;
                rgba[o + 2] = value;
            }
        }
        rgba
    }

    #[test]
    fn corners_are_found_and_followed_through_a_slide() {
        let (w, h) = (160usize, 120usize);
        let mut f = Follower::new(60);
        for t in 0..6 {
            f.add(w, h, &picture(w, h, 1.5 * t as f64, 0.5 * t as f64));
        }
        assert_eq!(f.frames(), 6);
        let tracks = f.tracks();
        let long: Vec<&Track> = tracks.iter().filter(|t| t.at.len() >= 6 && t.first == 0).collect();
        assert!(long.len() >= 20, "{} corners followed through all six pictures", long.len());
        for t in &long {
            let (first, last) = (t.at[0], *t.at.last().expect("a place"));
            assert!((last.0 - first.0 - 7.5).abs() < 0.4 && (last.1 - first.1 - 2.5).abs() < 0.4, "{first:?} to {last:?}");
        }
        // A flat picture has no corners to follow.
        let mut flat = Follower::new(60);
        flat.add(w, h, &vec![200u8; w * h * 4]);
        assert!(flat.tracks().is_empty());
    }
}
