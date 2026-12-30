//! Mask outlines as engine.cpp keeps and blends them: Mask Path keys blending
//! the outlines in "shapes" (matching outlines of different point counts), the
//! offsets surface tracking gives, RotoBezier's handles, and the edits the
//! viewer and the Layer menu make to a mask's points.

use wavy_core::project::frame::Frames;
use wavy_core::project::{Json, Layer, Object, Wtf8};

pub type Pt = (f64, f64);

fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

fn scale(a: Pt, k: f64) -> Pt {
    (a.0 * k, a.1 * k)
}

fn length(a: Pt) -> f64 {
    a.0.hypot(a.1)
}

fn is_zero(a: Pt) -> bool {
    a.0 == 0.0 && a.1 == 0.0
}

pub fn pair(p: Pt) -> Json {
    Json::Array(vec![Json::Double(p.0), Json::Double(p.1)])
}

fn object(node: &Json) -> Object {
    node.as_object().cloned().unwrap_or_else(Object::new)
}

/// A node's "p", "in" or "out".
pub fn point(node: &Json, key: &str) -> Pt {
    let list = node.as_object().and_then(|o| o.get(key)).and_then(Json::as_array).unwrap_or(&[]);
    if list.len() >= 2 {
        (list[0].to_double(0.0), list[1].to_double(0.0))
    } else {
        (0.0, 0.0)
    }
}

fn breaks(node: &Json) -> bool {
    node.as_object().is_some_and(|o| o.bool_or("break", false))
}

fn node(p: Pt, i: Pt, o: Pt) -> Json {
    let mut n = Object::new();
    n.insert("p", pair(p));
    n.insert("in", pair(i));
    n.insert("out", pair(o));
    Json::Object(n)
}

fn with(n: &Json, key: &str, value: Json) -> Json {
    let mut o = object(n);
    o.insert(key, value);
    Json::Object(o)
}

pub fn closed(mask: &Object) -> bool {
    mask.bool_or("closed", true)
}

/// The curve of a mask's Mask Path keys.
pub fn path_curve(l: &Layer, mask: usize) -> Option<usize> {
    if l.extra_curve_ids.is_empty() {
        return None;
    }
    l.find_extra(&Wtf8::from(format!("Mask/{mask}/path")))
}

fn shape_of(mask: &Object, value: f64) -> &[Json] {
    let shapes = mask.get("shapes").and_then(Json::as_array).unwrap_or(&[]);
    let at = value.round();
    if at.is_finite() && at >= 0.0 && (at as usize) < shapes.len() {
        return shapes[at as usize].as_array().unwrap_or(&[]);
    }
    mask.get("points").and_then(Json::as_array).unwrap_or(&[])
}

/// maskPointsAt: a mask's outline at the layer's frame `t`.
pub fn points_at(l: &Layer, mask: usize, t: f64) -> Vec<Json> {
    let Some(o) = l.masks.get(mask).and_then(Json::as_object) else { return Vec::new() };
    let own = || o.get("points").and_then(Json::as_array).unwrap_or(&[]).to_vec();
    let Some(path) = path_curve(l, mask).and_then(|c| l.at(c)).filter(|p| !p.keys.is_empty()) else { return own() };
    let mut keys = path.keys.keys().to_vec();
    keys.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    if t <= keys[0].frame {
        return shape_of(o, keys[0].value).to_vec();
    }
    for pair in keys.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if t > b.frame {
            continue;
        }
        if t >= b.frame {
            return shape_of(o, b.value).to_vec();
        }
        let span = b.value - a.value;
        let u = if span.abs() > 1e-9 { (path.keyed_at(t) - a.value) / span } else { 0.0 };
        let blended = blend(shape_of(o, a.value), shape_of(o, b.value), if u.is_finite() { u } else { 0.0 }, closed(o));
        return if o.bool_or("rotoBezier", false) { roto_bezier(&blended, closed(o)) } else { blended };
    }
    shape_of(o, keys[keys.len() - 1].value).to_vec()
}

/// setMaskPointsAt: the outline at `t` set -- into the key there (one of its
/// own when it shares its outline), a new key where there is none.
pub fn set_points_at(l: &mut Layer, mask: usize, t: f64, points: Vec<Json>) {
    let Some(mut o) = l.masks.get(mask).and_then(Json::as_object).cloned() else { return };
    o.insert("points", Json::Array(points.clone()));
    if let Some(c) = path_curve(l, mask) {
        let keys = l.at(c).map(|p| p.keys.keys().to_vec()).unwrap_or_default();
        if !keys.is_empty() {
            let mut shapes = o.get("shapes").and_then(Json::as_array).unwrap_or(&[]).to_vec();
            let slot = keys.iter().filter(|k| (k.frame - t).abs() < 0.001).map(|k| k.value.round() as i64).last().unwrap_or(-1);
            let sharing = keys.iter().filter(|k| k.value.round() as i64 == slot).count();
            if slot >= 0 && (slot as usize) < shapes.len() && sharing == 1 {
                shapes[slot as usize] = Json::Array(points.clone());
            } else {
                shapes.push(Json::Array(points.clone()));
                let value = (shapes.len() - 1) as f64;
                if let Some(p) = l.at_mut(c) {
                    p.keys.edit(|list| wavy_core::keys::set(list, t, value));
                }
            }
            o.insert("shapes", Json::Array(shapes));
        }
    }
    bake_roto_bezier(&mut o);
    if let Some(m) = l.masks.get_mut(mask) {
        *m = Json::Object(o);
    }
}

/// keyMaskPath: the outline shown at `t` keyed there, its curve made when
/// there is none. A first key starts the outlines afresh; a frame already
/// keyed is left.
pub fn key_path(l: &mut Layer, mask: usize, t: f64) {
    if mask >= l.masks.len() {
        return;
    }
    let shown = points_at(l, mask, t);
    let curve = l.add_extra(&Wtf8::from(format!("Mask/{mask}/path")), 0.0);
    let Some(path) = l.at(curve) else { return };
    if path.keys.keys().iter().any(|k| (k.frame - t).abs() < 0.001) {
        return;
    }
    let fresh = path.keys.is_empty();
    let mut o = l.masks[mask].as_object().cloned().unwrap_or_default();
    let mut shapes = if fresh { Vec::new() } else { o.get("shapes").and_then(Json::as_array).unwrap_or(&[]).to_vec() };
    shapes.push(Json::Array(shown.clone()));
    let value = (shapes.len() - 1) as f64;
    o.insert("shapes", Json::Array(shapes));
    o.insert("points", Json::Array(shown));
    l.masks[mask] = Json::Object(o);
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| wavy_core::keys::set(list, t, value));
    }
}

/// unkeyMaskPath: the keys gone; what shows at `t` stays as the points.
pub fn unkey_path(l: &mut Layer, mask: usize, t: f64) {
    if mask >= l.masks.len() {
        return;
    }
    let shown = points_at(l, mask, t);
    let mut o = l.masks[mask].as_object().cloned().unwrap_or_default();
    o.insert("points", Json::Array(shown));
    o.remove("shapes");
    l.masks[mask] = Json::Object(o);
    let Some(curve) = path_curve(l, mask) else { return };
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| list.clear());
        p.base = 0.0;
    }
}

/// A mask's offsets (surface tracking's), looked up by its name.
pub fn offset_at(l: &Layer, mask: &Object, frames: &Frames, li: usize, t: f64) -> Pt {
    if l.extra_curve_ids.is_empty() {
        return (0.0, 0.0);
    }
    let name = mask.get("name").map(Json::to_text);
    for (m, other) in l.masks.iter().enumerate() {
        if other.as_object().and_then(|o| o.get("name")).map(Json::to_text) != name {
            continue;
        }
        let at = |axis: &str| l.find_extra(&Wtf8::from(format!("Mask/{m}/{axis}"))).map_or(0.0, |c| frames.value(li, c as i32, t));
        return (at("offsetX"), at("offsetY"));
    }
    (0.0, 0.0)
}

/// The outline moved by `by`.
pub fn moved(points: &[Json], by: Pt) -> Vec<Json> {
    if is_zero(by) {
        return points.to_vec();
    }
    points.iter().map(|n| with(n, "p", pair(add(point(n, "p"), by)))).collect()
}

// ---- RotoBezier -------------------------------------------------------------------

/// Handles worked out from the points: a smooth curve through them.
pub fn roto_bezier(points: &[Json], closed: bool) -> Vec<Json> {
    let mut worked = points.to_vec();
    let at = |i: usize| point(&points[i], "p");
    let mut from = 0;
    for end in 1..=points.len() {
        if end < points.len() && !breaks(&points[end]) {
            continue;
        }
        let n = end - from;
        for k in 0..n {
            let here = at(from + k);
            // An open contour's ends have one neighbour: their handle points at it.
            let has_before = if closed { n > 2 } else { k > 0 };
            let has_after = if closed { n > 2 } else { k + 1 < n };
            let before = if has_before { at(from + (k + n - 1) % n) } else { here };
            let after = if has_after { at(from + (k + 1) % n) } else { here };
            let along = sub(after, before);
            let len = length(along);
            let tension = points[from + k].as_object().and_then(|o| o.get("tension")).map_or(0.0, |v| v.to_double(0.0));
            let keep = 1.0 - tension.clamp(0.0, 1.0);
            let (mut i, mut o) = ((0.0, 0.0), (0.0, 0.0));
            if len > 1e-9 && keep > 0.0 {
                let unit = scale(along, 1.0 / len);
                o = scale(unit, length(sub(after, here)) / 3.0 * keep);
                i = scale(unit, -(length(sub(before, here)) / 3.0 * keep));
            }
            worked[from + k] = with(&with(&points[from + k], "in", pair(i)), "out", pair(o));
        }
        from = end;
    }
    worked
}

/// bakeRotoBezier: a RotoBezier mask's handles, keyed outlines alike.
pub fn bake_roto_bezier(o: &mut Object) {
    if !o.bool_or("rotoBezier", false) {
        return;
    }
    let closed = closed(o);
    let points = o.get("points").and_then(Json::as_array).unwrap_or(&[]).to_vec();
    o.insert("points", Json::Array(roto_bezier(&points, closed)));
    if let Some(shapes) = o.get("shapes").and_then(Json::as_array).map(<[Json]>::to_vec) {
        let shapes = shapes.iter().map(|s| Json::Array(roto_bezier(s.as_array().unwrap_or(&[]), closed))).collect();
        o.insert("shapes", Json::Array(shapes));
    }
}

// ---- Blending outlines of any number of points -------------------------------------

/// One edge of a contour, from a point to the next.
#[derive(Clone, Copy)]
struct Edge {
    c: [Pt; 4],
    straight: bool,
}

fn contour_edge(contour: &[Json], s: usize) -> Edge {
    let (a, b) = (&contour[s], &contour[(s + 1) % contour.len()]);
    let (start, end) = (point(a, "p"), point(b, "p"));
    let (out, inn) = (point(a, "out"), point(b, "in"));
    Edge { c: [start, add(start, out), add(end, inn), end], straight: is_zero(out) && is_zero(inn) }
}

fn edge_point(e: &Edge, t: f64) -> Pt {
    let s = 1.0 - t;
    let k = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    e.c.iter().zip(k).fold((0.0, 0.0), |sum, (&p, k)| add(sum, scale(p, k)))
}

const EDGE_STEPS: usize = 32;

fn edge_run(e: &Edge) -> [f64; EDGE_STEPS + 1] {
    let mut run = [0.0; EDGE_STEPS + 1];
    let mut last = e.c[0];
    for i in 1..=EDGE_STEPS {
        let here = edge_point(e, i as f64 / EDGE_STEPS as f64);
        run[i] = run[i - 1] + length(sub(here, last));
        last = here;
    }
    run
}

fn edge_length(e: &Edge) -> f64 {
    if e.straight {
        length(sub(e.c[3], e.c[0]))
    } else {
        edge_run(e)[EDGE_STEPS]
    }
}

/// The curve's parameter at `share` of the edge's length.
fn edge_parameter(e: &Edge, share: f64) -> f64 {
    if e.straight {
        return share;
    }
    let run = edge_run(e);
    if !(run[EDGE_STEPS] > 1e-12) {
        return share;
    }
    let goal = share * run[EDGE_STEPS];
    let mut i = 1;
    while i < EDGE_STEPS && run[i] < goal {
        i += 1;
    }
    let piece = run[i] - run[i - 1];
    let within = if piece > 1e-12 { (goal - run[i - 1]) / piece } else { 0.0 };
    ((i - 1) as f64 + within.clamp(0.0, 1.0)) / EDGE_STEPS as f64
}

/// Each point's share of the way round from the first.
fn shares(contour: &[Json], closed: bool) -> Vec<f64> {
    let count = contour.len();
    let edges = if closed { count } else { count.saturating_sub(1) };
    let mut shares = vec![0.0; count];
    let mut total = 0.0;
    for s in 0..edges {
        total += edge_length(&contour_edge(contour, s));
        if s + 1 < count {
            shares[s + 1] = total;
        }
    }
    for (i, v) in shares.iter_mut().enumerate() {
        *v = if total > 1e-9 { *v / total } else if edges > 0 { i as f64 / edges as f64 } else { 0.0 };
    }
    shares
}

/// `fewer`, a contour, given as many points as `more` has: the new ones on its
/// own outline, where the other's points without a partner stand.
fn grown(fewer: &[Json], more: &[Json], closed: bool) -> Vec<Json> {
    let (n, m) = (fewer.len(), more.len());
    if n < 1 || m <= n {
        return fewer.to_vec();
    }
    if n == 1 {
        let mut out = fewer.to_vec();
        let mut twin = object(&fewer[0]);
        twin.remove("break");
        twin.insert("in", pair((0.0, 0.0)));
        twin.insert("out", pair((0.0, 0.0)));
        out.resize(m, Json::Object(twin));
        return out;
    }
    let (fa, fb) = (shares(fewer, closed), shares(more, closed));
    // partner[i]: the point of `more` that point i of `fewer` blends with.
    let mut partner = vec![usize::MAX; n];
    if (n as f64) * (m as f64) <= 4e6 {
        const NONE: f64 = 1e300;
        let mut before = vec![NONE; m];
        let mut now = vec![NONE; m];
        let mut came = vec![usize::MAX; n * m];
        before[0] = 0.0;
        for i in 1..n {
            let (mut best, mut best_at) = (NONE, usize::MAX);
            for j in 0..m {
                if j > 0 && before[j - 1] < best {
                    best = before[j - 1];
                    best_at = j - 1;
                }
                // Room for the points before it and for the ones after.
                let room = j >= i && m - j >= n - i;
                now[j] = if room && best_at != usize::MAX { best + (fa[i] - fb[j]).abs() } else { NONE };
                came[i * m + j] = best_at;
            }
            std::mem::swap(&mut before, &mut now);
        }
        let mut pick = m - 1;
        if closed {
            pick = n - 1;
            for j in n..m {
                if before[j] < before[pick] {
                    pick = j;
                }
            }
        }
        for i in (0..n).rev() {
            if pick == usize::MAX {
                break;
            }
            partner[i] = pick;
            if i > 0 {
                pick = came[i * m + pick];
            }
        }
    }
    let mut fits = partner[0] == 0;
    let mut i = 1;
    while i < n && fits {
        fits = partner[i] != usize::MAX && partner[i] > partner[i - 1] && partner[i] < m;
        i += 1;
    }
    if !fits {
        for (i, p) in partner.iter_mut().enumerate() {
            let at = if closed { i as f64 * m as f64 / n as f64 } else { i as f64 * (m - 1) as f64 / (n - 1) as f64 };
            *p = at.round() as usize;
        }
    }
    let mut nodes = fewer.to_vec();
    let mut made: Vec<Json> = Vec::with_capacity(m);
    let edges = if closed { n } else { n - 1 };
    for s in 0..n {
        made.push(nodes[s].clone());
        if s >= edges {
            continue;
        }
        let closing = s + 1 == n;
        let (j0, j1) = (partner[s], if closing { m } else { partner[s + 1] });
        if j1 <= j0 + 1 {
            continue;
        }
        let (f0, f1) = (fb[j0], if closing { 1.0 } else { fb[j1] });
        let mut parts: Vec<f64> = Vec::new();
        for j in j0 + 1..j1 {
            let r = if f1 - f0 > 1e-12 { (fb[j] - f0) / (f1 - f0) } else { (j - j0) as f64 / (j1 - j0) as f64 };
            let low = parts.last().copied().unwrap_or(0.0);
            parts.push(r.max(low).min(1.0));
        }
        let e = contour_edge(fewer, s);
        if e.straight {
            made.extend(parts.iter().map(|&r| node(add(e.c[0], scale(sub(e.c[3], e.c[0]), r)), (0.0, 0.0), (0.0, 0.0))));
            continue;
        }
        // A curve, split piece by piece (de Casteljau): drawn as it was.
        let mut piece = e.c;
        let mut done: f64 = 0.0;
        for &r in &parts {
            let t = edge_parameter(&e, r);
            let k = if 1.0 - done > 1e-12 { ((t - done) / (1.0 - done)).clamp(0.0, 1.0) } else { 0.0 };
            let lerp = |a: Pt, b: Pt| add(a, scale(sub(b, a), k));
            let (a01, a12, a23) = (lerp(piece[0], piece[1]), lerp(piece[1], piece[2]), lerp(piece[2], piece[3]));
            let (a012, a123) = (lerp(a01, a12), lerp(a12, a23));
            let split = lerp(a012, a123);
            let last = made.len() - 1;
            made[last] = with(&made[last], "out", pair(sub(a01, piece[0])));
            made.push(node(split, sub(a012, split), sub(a123, split)));
            piece = [split, a123, a23, piece[3]];
            done = done.max(t);
        }
        // The rest of the edge comes into the next point.
        let rest = pair(sub(piece[2], piece[3]));
        if closing {
            made[0] = with(&made[0], "in", rest);
        } else {
            nodes[s + 1] = with(&nodes[s + 1], "in", rest);
        }
    }
    made
}

fn contours(points: &[Json]) -> Vec<Vec<Json>> {
    let mut out: Vec<Vec<Json>> = Vec::new();
    for p in points {
        if out.is_empty() || breaks(p) {
            out.push(Vec::new());
        }
        out.last_mut().expect("one made").push(p.clone());
    }
    out
}

/// A contour drawn down to a point, its middle.
fn collapsed(contour: &[Json]) -> Vec<Json> {
    let (mut left, mut top, mut right, mut bottom) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (i, n) in contour.iter().enumerate() {
        let p = point(n, "p");
        left = if i > 0 { left.min(p.0) } else { p.0 };
        right = if i > 0 { right.max(p.0) } else { p.0 };
        top = if i > 0 { top.min(p.1) } else { p.1 };
        bottom = if i > 0 { bottom.max(p.1) } else { p.1 };
    }
    let middle = ((left + right) / 2.0, (top + bottom) / 2.0);
    contour
        .iter()
        .map(|n| {
            let made = node(middle, (0.0, 0.0), (0.0, 0.0));
            if breaks(n) {
                with(&made, "break", Json::Bool(true))
            } else {
                made
            }
        })
        .collect()
}

/// matchOutlines: two outlines made of as many points, contour by contour.
pub fn matched(from: &[Json], to: &[Json], closed: bool) -> Option<(Vec<Json>, Vec<Json>)> {
    let (a, b) = (contours(from), contours(to));
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let (mut x_all, mut y_all) = (Vec::new(), Vec::new());
    for c in 0..a.len().max(b.len()) {
        let x = if c >= a.len() { collapsed(&b[c]) } else if c >= b.len() { a[c].clone() } else { grown(&a[c], &b[c], closed) };
        let y = if c >= b.len() { collapsed(&a[c]) } else if c >= a.len() { b[c].clone() } else { grown(&b[c], &a[c], closed) };
        x_all.extend(x);
        y_all.extend(y);
    }
    (x_all.len() == y_all.len()).then_some((x_all, y_all))
}

/// blendMaskShapes: `u` of the way from one outline to the other.
pub fn blend(from: &[Json], to: &[Json], u: f64, closed: bool) -> Vec<Json> {
    if !(u.abs() > 1e-9) {
        return from.to_vec();
    }
    let (first, second) = if from.len() == to.len() {
        (from.to_vec(), to.to_vec())
    } else {
        match matched(from, to, closed) {
            Some(both) => both,
            None => return from.to_vec(),
        }
    };
    if (u - 1.0).abs() <= 1e-9 {
        return to.to_vec();
    }
    first
        .iter()
        .zip(&second)
        .map(|(a, b)| {
            let mut n = object(a);
            for key in ["p", "in", "out"] {
                let there = |v: &Json| v.as_object().and_then(|o| o.get(key)).and_then(Json::as_array).is_some_and(|l| l.len() >= 2);
                if !there(a) && !there(b) {
                    continue;
                }
                let (p, q) = (point(a, key), point(b, key));
                n.insert(key, pair(add(p, scale(sub(q, p), u))));
            }
            Json::Object(n)
        })
        .collect()
}

// ---- Edits of the points ------------------------------------------------------------

/// The point an outline's segment from `i` runs to: the next in its contour,
/// or -- closed -- the contour's first.
pub fn next_node(points: &[Json], i: usize, closed: bool) -> Option<usize> {
    if i >= points.len() {
        return None;
    }
    if i + 1 < points.len() && !breaks(&points[i + 1]) {
        return Some(i + 1);
    }
    if !closed {
        return None;
    }
    let mut first = i;
    while first > 0 && !breaks(&points[first]) {
        first -= 1;
    }
    (first != i).then_some(first)
}

pub fn previous_node(points: &[Json], i: usize, closed: bool) -> Option<usize> {
    if i >= points.len() {
        return None;
    }
    if i > 0 && !breaks(&points[i]) {
        return Some(i - 1);
    }
    if !closed {
        return None;
    }
    let mut last = i;
    while last + 1 < points.len() && !breaks(&points[last + 1]) {
        last += 1;
    }
    (last != i).then_some(last)
}

/// moveMaskPart: 0 the point itself, 1 its in handle and 2 its out handle (the
/// other kept opposite when it was), 3 the whole outline.
pub fn move_part(points: &mut Vec<Json>, vertex: usize, part: u8, local: Pt) -> bool {
    let Some(n) = points.get(vertex).cloned() else { return false };
    let at = point(&n, "p");
    match part {
        0 => points[vertex] = with(&n, "p", pair(local)),
        1 | 2 => {
            let (moved, other) = if part == 1 { ("in", "out") } else { ("out", "in") };
            let (before, opposite) = (point(&n, moved), point(&n, other));
            let now = sub(local, at);
            let lengths = length(before) * length(opposite);
            let cross = before.0 * opposite.1 - before.1 * opposite.0;
            let dot = before.0 * opposite.0 + before.1 * opposite.1;
            let smooth = lengths > 1e-9 && dot < 0.0 && cross.abs() <= 1e-3 * lengths;
            let mut made = with(&n, moved, pair(now));
            let len = length(now);
            if smooth && len > 1e-9 {
                made = with(&made, other, pair(scale(now, -(length(opposite) / len))));
            }
            points[vertex] = made;
        }
        3 => {
            let by = sub(local, at);
            *points = moved_all(points, by);
        }
        _ => return false,
    }
    true
}

fn moved_all(points: &[Json], by: Pt) -> Vec<Json> {
    points.iter().map(|n| with(n, "p", pair(add(point(n, "p"), by)))).collect()
}

/// turnMaskNode: a point turned smooth, or back into a corner.
pub fn turn_node(points: &mut [Json], i: usize, closed: bool) {
    let Some(n) = points.get(i).cloned() else { return };
    if !is_zero(point(&n, "in")) || !is_zero(point(&n, "out")) {
        points[i] = with(&with(&n, "in", pair((0.0, 0.0))), "out", pair((0.0, 0.0)));
        return;
    }
    let at = point(&n, "p");
    let after = next_node(points, i, closed).map_or(at, |k| point(&points[k], "p"));
    let before = previous_node(points, i, closed).map_or(at, |k| point(&points[k], "p"));
    let along = sub(after, before);
    let len = length(along);
    if len < 1e-9 {
        return;
    }
    let unit = scale(along, 1.0 / len);
    let out = scale(unit, length(sub(after, at)) / 3.0);
    let inn = scale(unit, -(length(sub(before, at)) / 3.0));
    points[i] = with(&with(&n, "out", pair(out)), "in", pair(inn));
}

/// removeMaskNode: the point taken out, a contour's start passed on.
pub fn remove_node(points: &mut Vec<Json>, i: usize) {
    if i >= points.len() {
        return;
    }
    let starts = breaks(&points[i]);
    points.remove(i);
    if starts && i < points.len() {
        points[i] = with(&points[i], "break", Json::Bool(true));
    }
}

/// reversedMaskOutline: each contour run the other way, handles swapped.
pub fn reversed(points: &[Json], closed: bool) -> Vec<Json> {
    let mut result: Vec<Json> = Vec::new();
    for contour in contours(points) {
        let count = contour.len();
        for n in 0..count {
            let mut o = object(&contour[if closed { (count - n) % count } else { count - 1 - n }]);
            let (inn, out) = (o.get("in").cloned(), o.get("out").cloned());
            o.remove("in");
            o.remove("out");
            o.remove("break");
            if let Some(out) = out {
                o.insert("in", out);
            }
            if let Some(inn) = inn {
                o.insert("out", inn);
            }
            if n == 0 && !result.is_empty() {
                o.insert("break", Json::Bool(true));
            }
            result.push(Json::Object(o));
        }
    }
    result
}

/// maskOutlineStartingAt: the contour from `from` to `to` started at `vertex`.
pub fn starting_at(points: &[Json], from: usize, to: usize, vertex: usize, closed: bool) -> Vec<Json> {
    let contour = &points[from..to];
    let turned = if closed {
        (0..contour.len()).map(|n| contour[(vertex - from + n) % contour.len()].clone()).collect()
    } else {
        reversed(contour, false)
    };
    let mut result = points[..from].to_vec();
    for (n, node) in turned.iter().enumerate() {
        let mut o = object(node);
        o.remove("break");
        if n == 0 && from > 0 {
            o.insert("break", Json::Bool(true));
        }
        result.push(Json::Object(o));
    }
    result.extend_from_slice(&points[to..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Vec<Json> {
        [(0.0, 0.0), (size, 0.0), (size, size), (0.0, size)].iter().map(|&p| node(p, (0.0, 0.0), (0.0, 0.0))).collect()
    }

    #[test]
    fn outlines_of_different_points_blend_where_they_lie() {
        let mut five = square(100.0);
        five.insert(1, node((50.0, 0.0), (0.0, 0.0), (0.0, 0.0)));
        let (a, b) = matched(&square(100.0), &five, true).expect("matched");
        assert_eq!((a.len(), b.len()), (5, 5));
        // The new point stands on the square's top edge.
        assert_eq!(point(&a[1], "p"), (50.0, 0.0));
        let half = blend(&square(100.0), &square(200.0), 0.5, true);
        assert_eq!(point(&half[2], "p"), (150.0, 150.0));
        let back = reversed(&reversed(&square(10.0), true), true);
        assert_eq!(point(&back[1], "p"), (10.0, 0.0));
    }
}
