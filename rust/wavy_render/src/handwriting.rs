//! Handwriting (character_animation.h's letterSpine, cachedLetterSpine and
//! handwritingReveal): a Text Animation that writes makes the letters
//! appear as though a pen were drawing them.
//!
//! The pen follows the line down the middle of each stroke of a letter --
//! the spine of the ink, not its outline -- so an "o" is drawn round once
//! and the stem of an "a" comes after its bowl, the way a hand would. The
//! spine is found from the letter's own pixels: the shape drawn small,
//! thinned to a line one pixel wide (Zhang-Suen), and that line walked from
//! the end a hand would start at. The nib is as wide as the letter is thick
//! where the pen has got to. Nothing about the letters changes: what the
//! pen has written is a mask over their drawing.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tiny_skia::{LineCap, LineJoin, Mask, Path, PathBuilder, PathSegment, Stroke, Transform as Sk};

/// One run of the pen: where it goes, and how thick the letter is beneath it.
#[derive(Clone, Debug, Default)]
pub struct PenStroke {
    pub points: Vec<(f64, f64)>,
    pub half: Vec<f32>,
    pub length: f64,
}

/// A letter's spine: the pen's runs, in the order a hand makes them.
#[derive(Clone, Debug, Default)]
pub struct PenPath {
    pub strokes: Vec<PenStroke>,
    pub length: f64,
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// A shape's coverage as Qt's rasteriser (FreeType's "gray" one) works it
/// out: vertices in 26.6 pixels, each cell walked in 24.8, the covered area
/// exact. Which side of a half a pixel falls decides the spine, so tiny-skia's
/// sampled antialiasing would thin some letters another way.
fn coverage(glyph: &Path, place: impl Fn(f64, f64) -> (f64, f64), w: usize, h: usize) -> Vec<u8> {
    let fixed = |(x, y): (f64, f64)| {
        let (x, y) = place(x, y);
        ((x * 64.0).round() as i64 * 4, (y * 64.0).round() as i64 * 4)
    };
    let wide = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let at = |p: tiny_skia::Point| fixed(wide(p));
    // The last point as the glyph has it, which a quadratic is made from.
    let mut from = (0.0, 0.0);
    let mut cells = Cells { cover: vec![0; w * h], area: vec![0; w * h], w, h };
    let (mut start, mut last) = ((0, 0), (0, 0));
    for segment in glyph.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                cells.line(last, start);
                start = at(p);
                last = start;
                from = wide(p);
            }
            PathSegment::LineTo(p) => {
                from = wide(p);
                let p = at(p);
                cells.line(last, p);
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                // As DirectWrite hands it to QPainterPath: the cubic it is.
                let (c, p) = (wide(c), wide(p));
                let third = |a: (f64, f64)| ((a.0 + 2.0 * c.0) / 3.0, (a.1 + 2.0 * c.1) / 3.0);
                let end = fixed(p);
                cells.cubic(last, fixed(third(from)), fixed(third(p)), end, 0);
                (from, last) = (p, end);
            }
            PathSegment::CubicTo(a, b, p) => {
                from = wide(p);
                let p = at(p);
                cells.cubic(last, at(a), at(b), p, 0);
                last = p;
            }
            PathSegment::Close => {
                cells.line(last, start);
                last = start;
            }
        }
    }
    cells.line(last, start);
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let mut sum = 0i64;
        for x in 0..w {
            sum += cells.cover[y * w + x];
            let area = sum * 512 - cells.area[y * w + x];
            out[y * w + x] = (area >> 9).abs().min(255) as u8;
        }
    }
    out
}

/// What each pixel's edges add: the height crossed and the area left of them.
struct Cells {
    cover: Vec<i64>,
    area: Vec<i64>,
    w: usize,
    h: usize,
}

impl Cells {
    fn add(&mut self, ex: i64, ey: i64, delta: i64, fx: i64) {
        if ey >= 0 && (ey as usize) < self.h {
            let at = ey as usize * self.w + ex.clamp(0, self.w as i64 - 1) as usize;
            self.cover[at] += delta;
            self.area[at] += fx * delta;
        }
    }

    /// A line, row by row (gray_render_line).
    fn line(&mut self, (x1, y1): (i64, i64), (x2, y2): (i64, i64)) {
        if y1 == y2 {
            return;
        }
        let (ey1, ey2) = (y1 >> 8, y2 >> 8);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let (step, first) = if dy > 0 { (1, 256) } else { (-1, 0) };
        let (mut ey, mut x, mut fy) = (ey1, x1, y1 - ey1 * 256);
        while ey != ey2 {
            let crossed = x1 + ((ey * 256 + first - y1).abs() * dx).div_euclid(dy.abs());
            self.row(ey, x, fy, crossed, first);
            x = crossed;
            ey += step;
            fy = 256 - first;
        }
        self.row(ey, x, fy, x2, y2 - ey2 * 256);
    }

    /// The part of a line inside one row, pixel by pixel (gray_render_scanline).
    fn row(&mut self, ey: i64, x1: i64, y1: i64, x2: i64, y2: i64) {
        if y1 == y2 {
            return;
        }
        let (ex1, ex2) = (x1 >> 8, x2 >> 8);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let (step, first) = if dx > 0 { (1, 256) } else { (-1, 0) };
        let (mut ex, mut y, mut fx) = (ex1, y1, x1 - ex1 * 256);
        while ex != ex2 {
            let crossed = y1 + ((ex * 256 + first - x1).abs() * dy).div_euclid(dx.abs());
            self.add(ex, ey, crossed - y, fx + first);
            y = crossed;
            ex += step;
            fx = 256 - first;
        }
        self.add(ex, ey, y2 - y, fx + x2 - ex2 * 256);
    }

    /// A cubic halved until it is flat (gray_render_cubic): both controls
    /// within a sixth of a pixel of the chord, and neither past its ends.
    fn cubic(&mut self, a: (i64, i64), b: (i64, i64), c: (i64, i64), d: (i64, i64), depth: u32) {
        let (x, y) = (a.0 - d.0, a.1 - d.1);
        let chord = if x.abs() > y.abs() { x.abs() + (3 * y.abs() >> 3) } else { y.abs() + (3 * x.abs() >> 3) };
        let bent = |p: (i64, i64)| {
            let (px, py) = (p.0 - d.0, p.1 - d.1);
            (y * px - x * py).abs() > chord * (256 / 6) || px * (px - x) + py * (py - y) > 0
        };
        if depth < 15 && (chord >= 32767 || bent(c) || bent(b)) {
            let half = |p: (i64, i64), q: (i64, i64)| ((p.0 + q.0) / 2, (p.1 + q.1) / 2);
            let (ab, bc, cd) = (half(a, b), half(b, c), half(c, d));
            let (abc, bcd) = (half(ab, bc), half(bc, cd));
            let middle = half(abc, bcd);
            self.cubic(a, ab, abc, middle, depth + 1);
            self.cubic(middle, bcd, cd, d, depth + 1);
        } else {
            self.line(a, d);
        }
    }
}

/// letterSpine: the spine of one letter, where the letter is. Empty when
/// the shape is too small or too strange to thin; the letter is then shown
/// whole.
pub fn letter_spine(glyph: &Path) -> PenPath {
    let mut result = PenPath::default();
    let Some(bounds) = glyph.compute_tight_bounds() else { return result };
    let (left, top) = (f64::from(bounds.left()), f64::from(bounds.top()));
    let (bw, bh) = (f64::from(bounds.width()), f64::from(bounds.height()));
    if bw <= 0.0 || bh <= 0.0 {
        return result;
    }
    // Thinning works on pixels, so the letter is drawn at a size where a
    // stroke is a good few pixels across and the whole thing still costs little.
    let scale = (110.0 / bw.max(bh)).clamp(0.02, 12.0);
    const MARGIN: i32 = 2;
    let w = (bw * scale).ceil() as i32 + MARGIN * 2;
    let h = (bh * scale).ceil() as i32 + MARGIN * 2;
    if w < 5 || h < 5 || i64::from(w) * i64::from(h) > 500_000 {
        return result;
    }
    let wu = w as usize;
    let count = wu * h as usize;
    let place = |x: f64, y: f64| ((x - left) * scale + f64::from(MARGIN), (y - top) * scale + f64::from(MARGIN));
    let ink: Vec<u8> = coverage(glyph, place, wu, h as usize).iter().map(|&v| u8::from(v >= 128)).collect();
    // How thick the letter is at each pixel: a chamfer distance to the
    // nearest pixel outside it. Near enough for the width of a nib.
    const NEAR: f32 = 1.0;
    const DIAGONAL: f32 = 1.414_213_6;
    let mut thickness: Vec<f32> = ink.iter().map(|&i| if i != 0 { 1e9 } else { 0.0 }).collect();
    let at = |x: i32, y: i32| (y * w + x) as usize;
    for y in 0..h {
        for x in 0..w {
            if ink[at(x, y)] == 0 {
                continue;
            }
            let mut best = thickness[at(x, y)];
            if y > 0 {
                best = best.min(thickness[at(x, y - 1)] + NEAR);
            }
            if x > 0 {
                best = best.min(thickness[at(x - 1, y)] + NEAR);
            }
            if y > 0 && x > 0 {
                best = best.min(thickness[at(x - 1, y - 1)] + DIAGONAL);
            }
            if y > 0 && x + 1 < w {
                best = best.min(thickness[at(x + 1, y - 1)] + DIAGONAL);
            }
            thickness[at(x, y)] = best;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            if ink[at(x, y)] == 0 {
                continue;
            }
            let mut best = thickness[at(x, y)];
            if y + 1 < h {
                best = best.min(thickness[at(x, y + 1)] + NEAR);
            }
            if x + 1 < w {
                best = best.min(thickness[at(x + 1, y)] + NEAR);
            }
            if y + 1 < h && x + 1 < w {
                best = best.min(thickness[at(x + 1, y + 1)] + DIAGONAL);
            }
            if y + 1 < h && x > 0 {
                best = best.min(thickness[at(x - 1, y + 1)] + DIAGONAL);
            }
            thickness[at(x, y)] = best;
        }
    }
    // Zhang-Suen thinning: peel the letter down to a line one pixel wide,
    // keeping every branch and every loop it had.
    let mut thin = ink;
    // p2..p9, clockwise from north.
    const DX: [i32; 8] = [0, 1, 1, 1, 0, -1, -1, -1];
    const DY: [i32; 8] = [-1, -1, 0, 1, 1, 1, 0, -1];
    let mut doomed: Vec<usize> = Vec::new();
    for _ in 0..80 {
        let mut changed = false;
        for step in 0..2 {
            doomed.clear();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    if thin[at(x, y)] == 0 {
                        continue;
                    }
                    let mut p = [0u8; 8];
                    for k in 0..8 {
                        let (nx, ny) = (x + DX[k], y + DY[k]);
                        p[k] = if nx < 0 || ny < 0 || nx >= w || ny >= h { 0 } else { thin[at(nx, ny)] };
                    }
                    let (mut filled, mut crossings) = (0, 0);
                    for k in 0..8 {
                        filled += i32::from(p[k]);
                        if p[k] == 0 && p[(k + 1) % 8] != 0 {
                            crossings += 1;
                        }
                    }
                    if !(2..=6).contains(&filled) || crossings != 1 {
                        continue;
                    }
                    let (north, east, south, west) = (p[0], p[2], p[4], p[6]);
                    let kept = if step == 0 { north * east * south != 0 || east * south * west != 0 } else { north * east * west != 0 || north * south * west != 0 };
                    if !kept {
                        doomed.push(at(x, y));
                    }
                }
            }
            for &i in &doomed {
                thin[i] = 0;
            }
            changed |= !doomed.is_empty();
        }
        if !changed {
            break;
        }
    }
    // Walk the line. Each piece of it is one component; the biggest is the
    // body of the letter and the small ones are its dots and accents, which
    // a hand adds afterwards.
    let spine: Vec<usize> = (0..count).filter(|&i| thin[i] != 0).collect();
    if spine.is_empty() {
        return result;
    }
    let mut component = vec![-1i32; count];
    let mut parts: Vec<Vec<usize>> = Vec::new();
    let mut queue: Vec<usize> = Vec::new();
    for &seed in &spine {
        if component[seed] >= 0 {
            continue;
        }
        let id = parts.len();
        parts.push(Vec::new());
        queue.clear();
        queue.push(seed);
        component[seed] = id as i32;
        while let Some(here) = queue.pop() {
            parts[id].push(here);
            let (x, y) = ((here % wu) as i32, (here / wu) as i32);
            for ny in (y - 1).max(0)..=(y + 1).min(h - 1) {
                for nx in (x - 1).max(0)..=(x + 1).min(w - 1) {
                    let there = at(nx, ny);
                    if thin[there] == 0 || component[there] >= 0 {
                        continue;
                    }
                    component[there] = id as i32;
                    queue.push(there);
                }
            }
        }
    }
    parts.sort_by(|a, b| b.len().cmp(&a.len()));
    let mut used = vec![false; count];
    let degree = |index: usize| {
        let (x, y) = ((index % wu) as i32, (index / wu) as i32);
        let mut n = 0;
        for ny in (y - 1).max(0)..=(y + 1).min(h - 1) {
            for nx in (x - 1).max(0)..=(x + 1).min(w - 1) {
                if (nx != x || ny != y) && thin[at(nx, ny)] != 0 {
                    n += 1;
                }
            }
        }
        n
    };
    let inverse = 1.0 / scale;
    let place_of = |index: usize| {
        (((index % wu) as f64 + 0.5 - f64::from(MARGIN)) * inverse + left, ((index / wu) as f64 + 0.5 - f64::from(MARGIN)) * inverse + top)
    };
    for part in &parts {
        // Start where a hand would: a loose end rather than the middle of a
        // line, the higher of them, and of two ends at much the same height
        // the left one. The heights are compared in bands, or the two arms of
        // a "V" -- level to the eye, a pixel apart after thinning -- would be
        // started from either side depending on which came out a hair higher.
        let band = (h / 8).max(2) as usize;
        let mut start: Option<usize> = None;
        let mut start_is_end = false;
        for &index in part {
            let loose = degree(index) <= 1;
            let Some(s) = start else {
                start = Some(index);
                start_is_end = loose;
                continue;
            };
            if loose != start_is_end {
                if loose {
                    start = Some(index);
                    start_is_end = true;
                }
                continue;
            }
            let (here, there) = ((index / wu) / band, (s / wu) / band);
            if here < there || (here == there && index % wu < s % wu) {
                start = Some(index);
            }
        }
        let Some(start) = start else { continue };
        let mut next_run = Some(start);
        let mut heading = (0.0, 1.0);
        while let Some(mut current) = next_run {
            let mut stroke = PenStroke::default();
            loop {
                used[current] = true;
                let here = place_of(current);
                if let Some(&last) = stroke.points.last() {
                    stroke.length += distance(last, here);
                }
                stroke.points.push(here);
                stroke.half.push(thickness[current] * inverse as f32);
                // Carry straight on where the line allows it, so a stroke that
                // crosses another does not turn off down it.
                let (x, y) = ((current % wu) as i32, (current / wu) as i32);
                let mut next: Option<usize> = None;
                let mut best = -2.0;
                for ny in (y - 1).max(0)..=(y + 1).min(h - 1) {
                    for nx in (x - 1).max(0)..=(x + 1).min(w - 1) {
                        let there = at(nx, ny);
                        if there == current || thin[there] == 0 || used[there] {
                            continue;
                        }
                        let (sx, sy) = (f64::from(nx - x), f64::from(ny - y));
                        let length = sx.hypot(sy);
                        if length < 1e-9 {
                            continue;
                        }
                        let straightness = heading.0 * sx / length + heading.1 * sy / length;
                        if straightness > best {
                            best = straightness;
                            next = Some(there);
                        }
                    }
                }
                let Some(n) = next else { break };
                let (hx, hy) = (f64::from((n % wu) as i32 - x), f64::from((n / wu) as i32 - y));
                let length = hx.hypot(hy);
                heading = if length > 1e-9 { (hx / length, hy / length) } else { (hx, hy) };
                current = n;
            }
            if stroke.points.len() > 1 {
                result.length += stroke.length;
                result.strokes.push(stroke);
            }
            // Anything of this piece the walk could not reach in one run:
            // carry on from whatever is left, nearest first.
            let from = result.strokes.last().and_then(|s| s.points.last().copied()).unwrap_or_else(|| place_of(start));
            let mut nearest: Option<usize> = None;
            let mut closest = 0.0;
            for &index in part {
                if used[index] {
                    continue;
                }
                let d = distance(from, place_of(index));
                if nearest.is_none() || d < closest {
                    nearest = Some(index);
                    closest = d;
                }
            }
            next_run = nearest;
            heading = (0.0, 1.0);
        }
    }
    result
}

/// What a letter's shape is, wherever it is put: its outline from its top
/// left corner, to a sixty-fourth of a unit.
fn shape_key(glyph: &Path, left: f32, top: f32) -> u64 {
    let mut h = DefaultHasher::new();
    glyph.verbs().len().hash(&mut h);
    for v in glyph.verbs() {
        (*v as u8).hash(&mut h);
    }
    for p in glyph.points() {
        (((p.x - left) * 64.0).round() as i64).hash(&mut h);
        (((p.y - top) * 64.0).round() as i64).hash(&mut h);
    }
    h.finish()
}

/// cachedLetterSpine: the spines of the letters' shapes, each worked out
/// once and kept (from the shape's corner), the most recent 512.
#[derive(Default)]
pub struct Spines {
    kept: HashMap<u64, Arc<PenPath>>,
}

impl Spines {
    /// The spine of a letter where it is.
    pub fn of(&mut self, glyph: &Path) -> PenPath {
        let Some(b) = glyph.compute_tight_bounds() else { return PenPath::default() };
        let key = shape_key(glyph, b.left(), b.top());
        let local = match self.kept.get(&key) {
            Some(s) => s.clone(),
            None => {
                let moved = glyph.clone().transform(Sk::from_translate(-b.left(), -b.top()));
                let spine = Arc::new(moved.map(|p| letter_spine(&p)).unwrap_or_default());
                if self.kept.len() >= 512 {
                    self.kept.clear();
                }
                self.kept.insert(key, spine.clone());
                spine
            }
        };
        let (dx, dy) = (f64::from(b.left()), f64::from(b.top()));
        let mut spine = (*local).clone();
        for s in &mut spine.strokes {
            for p in &mut s.points {
                p.0 += dx;
                p.1 += dy;
            }
        }
        spine
    }
}

/// handwritingReveal, drawn: what the pen has written by now, as coverage
/// over a picture `width` by `height` -- whole letters behind it, and in a
/// letter it is part way through, the letter itself where the nib has run
/// (the sweep decides how far along the letter the ink reaches, the letter
/// its shape). What shows runs from `erased` to `progress` of the whole
/// writing: In drives the pen forward, Out takes the ink away after it in
/// the order it was laid down. `glyphs` and `spines` are in the letters'
/// space, `fill` draws a path of that space into a mask, `scale` is how
/// many pixels a unit of it covers. None when nothing is written yet.
#[allow(clippy::too_many_arguments)]
/// The nib swept along a letter's spine -- which starts `start` along the
/// line's whole spine -- from `from` to `to` of it: wider than the letter is
/// thick, so a corner or a serif is reached as the spine passes it, the
/// letter cutting the surplus away.
fn sweep_path(spine: &PenPath, start: f64, from: f64, to: f64, nib: f64, scale: f32) -> Option<Path> {
    let mut sweep = PathBuilder::new();
    let mut walked = 0.0;
    for stroke in &spine.strokes {
        if start + walked >= to {
            break;
        }
        if start + walked + stroke.length <= from {
            walked += stroke.length;
            continue;
        }
        // The length of spine the nib has covered in this stroke, as a line.
        let mut line: Vec<(f64, f64)> = Vec::new();
        let mut widest: f64 = 0.0;
        let mut along = walked;
        for i in 0..stroke.points.len() {
            let back = start + along;
            if i > 0 {
                along += distance(stroke.points[i - 1], stroke.points[i]);
            }
            let here = start + along;
            let step = here - back;
            let between = |edge: f64| {
                let part = if step > 1e-9 { (edge - back) / step } else { 0.0 };
                let (a, b) = (stroke.points[i - 1], stroke.points[i]);
                (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
            };
            // The two ends fall between samples, so they are placed
            // exactly: the pen's tip is where it is.
            if i > 0 && from > back && from <= here {
                line.clear();
                line.push(between(from));
            }
            if i > 0 && to > back && to < here {
                line.push(between(to));
                widest = widest.max(f64::from(stroke.half[i]));
                break;
            }
            if here >= from && here <= to {
                line.push(stroke.points[i]);
                widest = widest.max(f64::from(stroke.half[i]));
            }
        }
        let radius = (widest * nib).max(0.5);
        if line.len() == 1 {
            sweep.push_circle(line[0].0 as f32, line[0].1 as f32, radius as f32);
        } else if line.len() > 1 {
            let mut run = PathBuilder::new();
            run.move_to(line[0].0 as f32, line[0].1 as f32);
            for p in &line[1..] {
                run.line_to(p.0 as f32, p.1 as f32);
            }
            let pen = Stroke { width: (radius * 2.0) as f32, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
            if let Some(outline) = run.finish().and_then(|run| run.stroke(&pen, scale.max(0.01))) {
                sweep.push_path(&outline);
            }
        }
        walked += stroke.length;
    }
    sweep.finish()
}

/// What the pen has written of each letter by now (cachedExtrudeLetters'
/// reached), as the letters' own outlines: None where it has not reached
/// one (or has taken it away), the letter where it has written all of it,
/// the letter where the sweep has been where it is part way -- what 3D
/// Extrude gives depth to while the line is being written.
pub fn written_parts(glyphs: &[&Path], spines: &[PenPath], progress: f64, erased: f64, nib: f64, scale: f32) -> Vec<Option<Path>> {
    if progress <= 0.0 || erased >= progress {
        return vec![None; glyphs.len()];
    }
    if progress >= 1.0 && erased <= 0.0 {
        return glyphs.iter().map(|g| Some((*g).clone())).collect();
    }
    let total: f64 = spines.iter().map(|s| s.length).sum();
    if total <= 0.0 {
        let n = glyphs.len() as f64;
        let first = (erased * n).ceil().max(0.0) as usize;
        let last = ((progress * n) as usize).min(glyphs.len());
        return glyphs.iter().enumerate().map(|(i, g)| (i >= first && i < last).then(|| (*g).clone())).collect();
    }
    let (from, to) = (erased * total, progress * total);
    let mut start = 0.0;
    glyphs
        .iter()
        .zip(spines)
        .map(|(glyph, spine)| {
            let end = start + spine.length;
            let here = start;
            start = end;
            if end <= from || here >= to {
                return None;
            }
            if here >= from && end <= to {
                return Some((*glyph).clone());
            }
            let sweep = sweep_path(spine, here, from, to, nib, scale)?;
            let same = |x: f64, y: f64| (x, y);
            let both = crate::booleans::combine(&[crate::booleans::flatten(glyph, &same), crate::booleans::flatten(&sweep, &same)], "intersect")?;
            crate::booleans::path_of(&both, 0.0, 0.0)
        })
        .collect()
}

pub fn reveal(glyphs: &[&Path], spines: &[PenPath], progress: f64, erased: f64, nib: f64, width: u32, height: u32, scale: f32, fill: &mut dyn FnMut(&mut Mask, &Path)) -> Option<Mask> {
    if glyphs.is_empty() || progress <= 0.0 || erased >= progress {
        return None;
    }
    let mut mask = Mask::new(width, height)?;
    let mut whole = PathBuilder::new();
    let finish = |whole: PathBuilder, mask: &mut Mask, fill: &mut dyn FnMut(&mut Mask, &Path)| {
        if let Some(p) = whole.finish() {
            fill(mask, &p);
        }
    };
    if progress >= 1.0 && erased <= 0.0 {
        for g in glyphs {
            whole.push_path(g);
        }
        finish(whole, &mut mask, fill);
        return Some(mask);
    }
    let total: f64 = spines.iter().map(|s| s.length).sum();
    if total <= 0.0 {
        // Nothing could be thinned (letters too small to have a spine): whole
        // letters in turn instead of nothing at all.
        let n = glyphs.len() as f64;
        let first = (erased * n).ceil().max(0.0) as usize;
        let last = ((progress * n) as usize).min(glyphs.len());
        for g in glyphs.iter().take(last).skip(first) {
            whole.push_path(g);
        }
        finish(whole, &mut mask, fill);
        return Some(mask);
    }
    let (from, to) = (erased * total, progress * total);
    let mut start = 0.0;
    for (glyph, spine) in glyphs.iter().zip(spines) {
        let end = start + spine.length;
        if end <= from || start >= to {
            // Written and taken away, or not yet.
            start = end;
            continue;
        }
        if start >= from && end <= to {
            // Standing whole: the letter is simply itself, which keeps its
            // edges crisp and its counters open.
            whole.push_path(glyph);
            start = end;
            continue;
        }
        // Part of this letter: the nib swept along the spine between the two
        // ends, and the letter itself shown where the sweep has been.
        if let Some(sweep) = sweep_path(spine, start, from, to, nib, scale) {
            let (Some(mut swept), Some(mut letter)) = (Mask::new(width, height), Mask::new(width, height)) else { return Some(mask) };
            fill(&mut swept, &sweep);
            fill(&mut letter, glyph);
            for ((m, &a), &b) in mask.data_mut().iter_mut().zip(swept.data()).zip(letter.data()) {
                let both = ((u16::from(a) * u16::from(b) + 127) / 255) as u8;
                *m = (*m).max(both);
            }
        }
        start = end;
    }
    finish(whole, &mut mask, fill);
    Some(mask)
}

/// The mask grown all round by `by` pixels -- what the pen has written
/// carries the strokes that reach outside its letters -- by a chamfer
/// distance from what it covers.
pub fn grow(mask: &mut Mask, by: f64) {
    if by <= 0.0 {
        return;
    }
    let (w, h) = (mask.width() as usize, mask.height() as usize);
    let data = mask.data_mut();
    const DIAGONAL: f32 = 1.414_213_6;
    let mut d: Vec<f32> = data.iter().map(|&v| if v >= 128 { 0.0 } else { f32::MAX / 2.0 }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut best = d[i];
            if y > 0 {
                best = best.min(d[i - w] + 1.0);
                if x > 0 {
                    best = best.min(d[i - w - 1] + DIAGONAL);
                }
                if x + 1 < w {
                    best = best.min(d[i - w + 1] + DIAGONAL);
                }
            }
            if x > 0 {
                best = best.min(d[i - 1] + 1.0);
            }
            d[i] = best;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut best = d[i];
            if y + 1 < h {
                best = best.min(d[i + w] + 1.0);
                if x + 1 < w {
                    best = best.min(d[i + w + 1] + DIAGONAL);
                }
                if x > 0 {
                    best = best.min(d[i + w - 1] + DIAGONAL);
                }
            }
            if x + 1 < w {
                best = best.min(d[i + 1] + 1.0);
            }
            d[i] = best;
        }
    }
    // A pixel `dist` from the middle of the nearest one covered is about
    // half a pixel less from the edge of what is covered.
    let by = by as f32;
    for (v, &dist) in data.iter_mut().zip(&d) {
        let cover = ((by - dist + 1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
        *v = (*v).max(cover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::FillRule;

    fn ring() -> Path {
        // An "O": a ring 10 thick, 100 across.
        let circle = PathBuilder::from_circle(50.0, 50.0, 45.0).expect("a circle");
        circle.stroke(&Stroke { width: 10.0, ..Stroke::default() }, 1.0).expect("a ring")
    }

    /// A bar is written from its left end to its right, once; a ring round
    /// once; the pen part way shows part of the letter.
    #[test]
    fn spines_and_reveals() {
        let bar = PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 100.0, 10.0).expect("a bar"));
        let spine = letter_spine(&bar);
        assert_eq!(spine.strokes.len(), 1, "{spine:?}");
        let s = &spine.strokes[0];
        assert!(s.points[0].0 < 10.0 && s.points.last().expect("an end").0 > 90.0, "{:?}", (s.points.first(), s.points.last()));
        assert!((80.0..=100.0).contains(&spine.length), "{}", spine.length);
        // How thick it is under the pen: about half of 10.
        assert!(s.half[s.half.len() / 2] > 3.5 && s.half[s.half.len() / 2] < 6.5, "{:?}", s.half);
        let o = ring();
        let spine = letter_spine(&o);
        // Round once: about the length of a circle 90 across.
        assert!(spine.length > 240.0 && spine.length < 320.0, "{}", spine.length);
        // Kept by its shape, wherever it is.
        let mut spines = Spines::default();
        let moved = bar.clone().transform(Sk::from_translate(300.0, 40.0)).expect("moved");
        let here = spines.of(&bar);
        let there = spines.of(&moved);
        assert_eq!(spines.kept.len(), 1);
        assert!((there.strokes[0].points[0].0 - here.strokes[0].points[0].0 - 300.0).abs() < 1e-3);
        // Half way: the left half of the bar, not the right.
        let mut fill = |m: &mut Mask, p: &Path| m.fill_path(p, FillRule::Winding, true, Sk::identity());
        let half = reveal(&[&bar], &[here.clone()], 0.5, 0.0, 1.15, 120, 20, 1.0, &mut fill).expect("written");
        let covered = |m: &Mask, x: usize, y: usize| m.data()[y * 120 + x];
        assert!(covered(&half, 20, 5) > 200 && covered(&half, 80, 5) == 0);
        // None before the pen starts; all once it is done.
        assert!(reveal(&[&bar], &[here.clone()], 0.0, 0.0, 1.15, 120, 20, 1.0, &mut fill).is_none());
        let all = reveal(&[&bar], &[here], 1.0, 0.0, 1.15, 120, 20, 1.0, &mut fill).expect("written");
        assert!(covered(&all, 95, 5) > 200);
        // Grown: two pixels round.
        let mut grown = half.clone();
        grow(&mut grown, 2.0);
        assert!(covered(&grown, 20, 11) > 200 && covered(&grown, 20, 14) == 0);
    }
}
