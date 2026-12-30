//! The Graph Editor (the Qt Timeline's graph mode): a property's value over
//! time in place of the bars, its keys as points to drag in time and value,
//! and each move's Bezier handles to drag -- the speed of the move as After
//! Effects draws it in its value graph.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use wavy_core::keys;

use wavy_core::project::Layer;

use crate::app::State;
use crate::edit;
use crate::graphedit::Gesture;
use crate::theme;
use crate::timeline::Drag;

/// How values sit on the graph (Timeline::y): where the lowest stands, how
/// tall the range is drawn, and the units shown in.
#[derive(Clone, Copy)]
pub struct Mapping {
    /// Where `low` is drawn, and the height of `high - low`.
    pub bottom: f32,
    pub height: f32,
    pub low: f64,
    pub high: f64,
    /// 100 for a property shown as a percentage.
    pub units: f64,
}

impl Mapping {
    pub fn y_of(&self, v: f64) -> f32 {
        let span = (self.high - self.low).max(1e-9);
        self.bottom - ((v * self.units - self.low) / span) as f32 * self.height
    }

    /// The value one pixel up adds (keyDragValuePerPixel).
    pub fn per_pixel(&self) -> f64 {
        (self.high - self.low).max(1e-9) / f64::from(self.height.max(1.0)) / self.units
    }

    pub fn value_at(&self, y: f32) -> f64 {
        let span = (self.high - self.low).max(1e-9);
        (self.low + f64::from((self.bottom - y) / self.height.max(1.0)) * span) / self.units
    }
}

/// Timeline::plot: where the graph is drawn, clear of the value labels on the
/// left and the ruler above.
pub fn plot(time: Rect, rows_top: f32, bottom: f32) -> Rect {
    let size = Vec2::new((time.width() - 72.0).max(80.0), (bottom - rows_top - 32.0).max(80.0));
    Rect::from_min_size(Pos2::new(time.left() + 50.0, rows_top), size)
}

/// frameArea: the plot less an inset, so that a key on the first or last frame
/// keeps its diamond and handles inside it.
pub fn frame_area(plot: Rect) -> Rect {
    Rect::from_min_size(Pos2::new(plot.left() + 26.0, plot.top()), Vec2::new((plot.width() - 52.0).max(40.0), plot.height()))
}

/// The graph's zoom along and up (1 fitted).
pub(crate) fn zoom(s: &State) -> (f64, f64) {
    let one = |z: f32| if z > 0.0 { f64::from(z) } else { 1.0 };
    (one(s.timeline.graph_zoom.x), one(s.timeline.graph_zoom.y))
}

/// The frames the graph's width holds unzoomed: the Main, or with Fit Keys to
/// View the curve's keys and a margin.
fn range(s: &State) -> (f64, f64) {
    let frames = f64::from(s.scene.frames);
    if s.timeline.graph_fit_keys {
        if let Some((li, p)) = shown(s) {
            let l = &s.scene.layers[li];
            let ends = l.at(p).and_then(|c| Some((c.keys.keys().first()?.frame, c.keys.keys().last()?.frame)));
            if let Some((first, last)) = ends {
                let pad = ((last - first).max(1.0) * 0.12).max(5.0);
                return ((first + l.start - pad).max(0.0), (last + l.start + pad).min(frames));
            }
        }
    }
    (0.0, frames)
}

/// Timeline::x for the graph: where a frame stands (`x`, `first`) and the
/// pixels a frame.
pub fn across(s: &State, area: Rect) -> (f32, f64, f32) {
    let (start, end) = range(s);
    let per = f64::from(area.width()) * zoom(s).0 / (end - start).max(1.0);
    (area.left() + s.timeline.graph_pan.x, start, per as f32)
}

/// clampGraphHorizontal: zoomed out no further than the whole Main, panned no
/// further than its ends.
pub fn clamp(s: &mut State, area: Rect) {
    let (start, end) = range(s);
    let frames = f64::from(s.scene.frames.max(1));
    let base = (end - start).max(1.0);
    let zoom = zoom(s).0.clamp((base / frames).min(50.0), 50.0);
    s.timeline.graph_zoom.x = zoom as f32;
    let per = (f64::from(area.width()) * zoom / base) as f32;
    let most = start as f32 * per;
    let least = most.min(area.width() - (frames - start) as f32 * per);
    s.timeline.graph_pan.x = s.timeline.graph_pan.x.clamp(least, most);
}

/// Fit to View (F): the whole Main across, the keys up, nothing panned; Fit
/// Keys to View, ticked.
pub fn fit(s: &mut State) {
    s.timeline.graph_fit_keys = true;
    s.timeline.graph_zoom = Vec2::new(1.0, 1.0);
    s.timeline.graph_pan = Vec2::ZERO;
}

/// fitGraphView: Fit to View on the curve of the keys picked
/// (followSelection), as the graph is opened, F is pressed or Fit keys is
/// switched on.
pub fn fit_view(s: &mut State) {
    follow_selection(s);
    fit(s);
}

/// The Graph Editor switched on (its switch, Shift+F3) over the curve of the
/// keys picked, fitted to it; or off.
pub fn toggle(s: &mut State) {
    if s.timeline.graph {
        s.timeline.graph = false;
    } else {
        fit_view(s);
        s.timeline.graph = true;
    }
}

/// bestPairedGraphProp: of the axes edited together (Position's X and Y...),
/// the one the graph shows -- the first, if it moves; else the one that
/// moves most; else the first keyed.
pub fn best_paired(l: &Layer, p: usize) -> usize {
    let axes = crate::keyassist::paired(l, p);
    if axes.len() <= 1 {
        return p;
    }
    let span = |axis: usize| {
        let keys = l.at(axis).map_or(&[][..], |c| c.keys.keys());
        if keys.len() < 2 {
            return 0.0;
        }
        let (low, high) = keys.iter().fold((keys[0].value, keys[0].value), |(lo, hi), k| (lo.min(k.value), hi.max(k.value)));
        high - low
    };
    let primary = axes[0];
    if span(primary) > 1e-6 {
        return primary;
    }
    let (mut best, mut most) = (primary, span(primary));
    for &axis in &axes {
        if span(axis) > most + 1e-6 {
            (best, most) = (axis, span(axis));
        }
    }
    if most <= 1e-6 {
        if let Some(&keyed) = axes.iter().find(|&&axis| l.at(axis).is_some_and(|c| c.keys.len() > 0)) {
            return keyed;
        }
    }
    best
}

/// followSelection: the graph draws one curve at a time. Opened over picked
/// keys it is theirs -- the picked curve already looked at, else the first
/// picked, one of the chosen layer's before another's -- not whichever curve
/// was looked at last, which may have none. With none picked: the chosen
/// layer's curve looked at, if keyed; else one of its axes that is; else its
/// first keyed curve.
pub fn follow_selection(s: &mut State) {
    let keyed = |s: &State, li: usize, p: usize| s.scene.layers.get(li).and_then(|l| l.at(p)).is_some_and(|c| c.keys.len() > 0);
    let looked = shown(s);
    let mut best: Option<(usize, usize)> = None;
    for &(li, p, _) in &s.keys {
        if !keyed(s, li, p) {
            continue;
        }
        if looked == Some((li, p)) {
            s.timeline.graph_prop = Some((li, best_paired(&s.scene.layers[li], p)));
            return;
        }
        let chosen = |li: usize| Some(li) == s.chosen;
        if best.is_none_or(|(bl, _)| chosen(li) && !chosen(bl)) {
            best = Some((li, p));
        }
    }
    if let Some((li, p)) = best {
        s.chosen = Some(li);
        s.timeline.graph_prop = Some((li, best_paired(&s.scene.layers[li], p)));
        return;
    }
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else { return };
    if let Some((_, p)) = s.timeline.graph_prop.filter(|&(at, _)| at == li) {
        if keyed(s, li, p) {
            s.timeline.graph_prop = Some((li, best_paired(&s.scene.layers[li], p)));
            return;
        }
        if let Some(axis) = crate::keyassist::paired(&s.scene.layers[li], p).into_iter().find(|&axis| keyed(s, li, axis)) {
            s.timeline.graph_prop = Some((li, best_paired(&s.scene.layers[li], axis)));
            return;
        }
    }
    if let Some(&p) = edit::animated_slots(&s.scene.layers[li]).first() {
        s.timeline.graph_prop = Some((li, p));
    }
}

/// Fit Keys switched off: the whole Main again.
pub fn unfit(s: &mut State) {
    s.timeline.graph_fit_keys = false;
    s.timeline.graph_zoom = Vec2::new(1.0, 1.0);
    s.timeline.graph_pan = Vec2::ZERO;
}

/// The wheel along time, the frame under the pointer held.
pub fn zoom_time(s: &mut State, plot: Rect, at: f32, factor: f64) {
    let area = frame_area(plot);
    let (x, first, per) = across(s, area);
    let anchor = first + f64::from((at - x) / per);
    s.timeline.graph_zoom.x = (zoom(s).0 * factor).clamp(1e-9, 50.0) as f32;
    let (x, first, per) = across(s, area);
    s.timeline.graph_pan.x += at - (x + (anchor - first) as f32 * per);
    clamp(s, area);
}

/// Ctrl and the wheel: the values, the one under the pointer held.
pub fn zoom_values(s: &mut State, plot: Rect, at: f32, factor: f64) {
    let Some((li, p)) = shown(s) else { return };
    let value = mapping(s, plot, li, p).value_at(at);
    s.timeline.graph_zoom.y = (zoom(s).1 * factor).clamp(0.05, 50.0) as f32;
    let moved = mapping(s, plot, li, p).y_of(value);
    s.timeline.graph_pan.y += at - moved;
}

/// Two fingers on it: moved, they take it along; apart, it grows as they go -- beside each
/// other the time, one over the other the values, slanted both.
pub fn held_by_two(s: &mut State, plot: Rect, two: &egui::MultiTouchInfo) {
    s.timeline.graph_pan += two.translation_delta;
    let (at, by) = (two.center_pos, two.zoom_delta_2d);
    if by.x != 1.0 {
        zoom_time(s, plot, at.x, f64::from(by.x));
    }
    if by.y != 1.0 {
        zoom_values(s, plot, at.y, f64::from(by.y));
    }
}

/// bounds(): the values the graph's height holds unzoomed -- the keys and the
/// Bezier handles between them, with a margin.
fn bounds(s: &State, li: usize, p: usize) -> (f64, f64) {
    let l = &s.scene.layers[li];
    let k = l.at(p).map_or(&[][..], |c| c.keys.keys());
    let mut range: Option<(f64, f64)> = None;
    let mut take = |v: f64| {
        if v.is_finite() {
            range = Some(range.map_or((v, v), |(low, high): (f64, f64)| (low.min(v), high.max(v))));
        }
    };
    for (i, key) in k.iter().enumerate() {
        take(key.value);
        if let Some(next) = k.get(i + 1) {
            let c = keys::segment_points(key, next);
            take(c[1].y);
            take(c[2].y);
        }
    }
    // Show Post-Expression Graph: what the expression makes is seen too.
    if s.timeline.post_expression.contains(&(l.id.clone(), p)) && l.at(p).is_some_and(|c| c.has_expression() && c.expression_on) {
        let frames = wavy_core::project::frame::Frames::new(&s.scene);
        let n = s.scene.frames.max(1);
        for f in (0..n).step_by((n as usize / 200).max(1)) {
            take(frames.value(li, p as i32, f64::from(f) - l.start));
        }
    }
    let Some((low, high)) = range else { return (-0.15, 1.15) };
    let span = high - low;
    let pad = if span > 1e-4 { (span * 0.15).max(0.1) } else { (low.abs() * 0.15).max(1.0) };
    (low - pad, high + pad)
}

/// The range a handle being dragged was taken at, in the units the graph
/// shows: Timeline::bounds leaves it alone while one is held, or the graph
/// would follow the handle and run away from the pointer.
pub fn held(s: &State) -> Option<(f64, f64)> {
    match &s.timeline.drag {
        Some(Drag::Curve { gesture, .. }) => match &**gesture {
            Gesture::Handle { range, .. } | Gesture::Speed { range, .. } => Some(*range),
            Gesture::Keys { range, .. } => *range,
            _ => None,
        },
        _ => None,
    }
}

pub fn mapping(s: &State, plot: Rect, li: usize, p: usize) -> Mapping {
    if s.timeline.graph_speed {
        return crate::speedgraph::mapping(s, plot, &crate::speedgraph::Model::new(&s.scene, li, p));
    }
    let units = if crate::timelinerows::percent(&s.scene.layers[li], p) { 100.0 } else { 1.0 };
    let (low, high) = held(s).unwrap_or_else(|| {
        let (low, high) = bounds(s, li, p);
        (low * units, high * units)
    });
    Mapping { bottom: plot.bottom() + s.timeline.graph_pan.y, height: plot.height() * zoom(s).1 as f32, low, high, units }
}

/// The property shown: the one picked in the Timeline, else the chosen
/// layer's first animated one.
pub fn shown(s: &State) -> Option<(usize, usize)> {
    if let Some((li, p)) = s.timeline.graph_prop.filter(|&(li, p)| s.scene.layers.get(li).is_some_and(|l| l.at(p).is_some())) {
        return Some((li, p));
    }
    let li = s.chosen.filter(|&i| i < s.scene.layers.len())?;
    edit::animated_slots(&s.scene.layers[li]).first().map(|&p| (li, p))
}

/// Dashes from a key to the edge of the graph, `way` 1 on from it and -1 back:
/// what the property holds outside its keys (After Effects' dotted line). They
/// are counted from the key, so they stay where they are as the graph is
/// panned, and only those seen are drawn.
pub(crate) fn dashes(painter: &egui::Painter, key: Pos2, way: f32, stroke: Stroke) {
    const DASH: f32 = 5.0;
    const EVERY: f32 = 9.0;
    let clip = painter.clip_rect();
    if key.y < clip.top() - 1.0 || key.y > clip.bottom() + 1.0 {
        return;
    }
    let (near, far) = if way > 0.0 { (clip.left(), clip.right()) } else { (clip.right(), clip.left()) };
    let first = ((near - key.x) * way / EVERY).floor().max(0.0);
    let count = ((far - key.x) * way / EVERY - first).ceil().max(0.0) as usize;
    for n in 0..count {
        let x = key.x + way * (first + n as f32) * EVERY;
        painter.line_segment([Pos2::new(x, key.y), Pos2::new(x + way * DASH, key.y)], stroke);
    }
}

/// The first and the last key in time (one may be on its way past another).
pub(crate) fn ends(k: &[keys::Key]) -> Option<(usize, usize)> {
    let at = |a: &usize, b: &usize| k[*a].frame.total_cmp(&k[*b].frame);
    Some(((0..k.len()).min_by(at)?, (0..k.len()).max_by(at)?))
}

/// The graph drawn: the grid and the values along the left, then the curve
/// between its keys, the handles and the keys. `x_of` places a frame of the
/// Main, `per` pixels apart; `time` is the whole of the bars' side.
#[allow(clippy::too_many_arguments)]
pub fn draw(painter: &egui::Painter, time: Rect, plot: Rect, s: &State, li: usize, p: usize, x_of: &dyn Fn(f64) -> f32, per: f32) -> Mapping {
    let l = &s.scene.layers[li];
    let k = l.at(p).map_or(&[][..], |c| c.keys.keys());
    let speed = s.timeline.graph_speed.then(|| crate::speedgraph::Model::new(&s.scene, li, p));
    let map = match &speed {
        Some(model) => crate::speedgraph::mapping(s, plot, model),
        None => mapping(s, plot, li, p),
    };
    let across = painter.with_clip_rect(Rect::from_min_max(Pos2::new(time.left(), plot.top()), Pos2::new(time.right(), plot.bottom())).intersect(painter.clip_rect()));
    let grid = Stroke::new(1.0, theme::hex(0x292B34));
    let every = (80.0 / per.abs().max(0.0001)).ceil().max(1.0) as i32;
    let mut f = 0;
    while f < s.scene.frames {
        let x = x_of(f64::from(f));
        if x >= plot.left() && x <= plot.right() {
            across.line_segment([Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())], grid);
        }
        f += every;
    }
    // Ticks for the values seen, about 48 pixels apart.
    let (low, high) = (map.value_at(plot.bottom()), map.value_at(plot.top()));
    let rough = (high - low) * 48.0 / f64::from(plot.height());
    let magnitude = 10f64.powf(rough.max(1e-12).log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * magnitude).find(|&m| m >= rough).unwrap_or(magnitude);
    let decimals = (-(step * map.units).log10()).ceil().clamp(0.0, 6.0) as usize;
    let first = (low / step).ceil() * step;
    for tick in 0..100 {
        let v = first + f64::from(tick) * step;
        if v > high + step * 1e-6 {
            break;
        }
        let y = map.y_of(v);
        across.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], grid);
        let mut shown = v * map.units;
        if shown.abs() < step * 0.001 {
            shown = 0.0;
        }
        across.text(Pos2::new(time.left() + 44.0, y), Align2::RIGHT_CENTER, crate::params::written(shown, decimals), FontId::proportional(11.0), theme::hex(0x7A7A94));
    }
    let inside = painter.with_clip_rect(plot.intersect(painter.clip_rect()));
    let screen = |frame: f64, value: f64| Pos2::new(x_of(l.start + frame), map.y_of(value));
    let accent = theme::hex(if p < 4 { 0x2D8CFF } else if p == 4 { 0xFFB84D } else { 0xF06080 });
    let curve = Stroke::new(1.6, accent);
    if let Some(model) = &speed {
        crate::speedgraph::draw(&inside, s, li, p, &map, model, x_of, accent);
        across.text(
            plot.right_top() + egui::vec2(-6.0, 4.0),
            Align2::RIGHT_TOP,
            format!("{} \u{B7} {} \u{B7} Speed Graph ({})", l.name, crate::timeline::property_label(s, li, p), model.unit.trim()),
            FontId::proportional(11.0),
            theme::QUIET(),
        );
        return map;
    }
    for pair in k.windows(2) {
        let c = keys::segment_points(&pair[0], &pair[1]);
        if pair[0].ease.kind == keys::KIND_HOLD {
            let corner = screen(pair[1].frame, pair[0].value);
            inside.line_segment([screen(c[0].x, c[0].y), corner], curve);
            inside.line_segment([corner, screen(c[3].x, c[3].y)], curve);
        } else {
            let points = c.map(|q| screen(q.x, q.y));
            inside.add(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, curve));
        }
    }
    // Before its first key and after its last the property stays as it is there.
    if let Some((first, last)) = ends(k) {
        dashes(&inside, screen(k[first].frame, k[first].value), -1.0, curve);
        dashes(&inside, screen(k[last].frame, k[last].value), 1.0, curve);
    }
    // Show Post-Expression Graph (After Effects'): what the expression makes
    // of the property, frame by frame, over the curve its keys draw.
    if s.timeline.post_expression.contains(&(l.id.clone(), p)) && l.at(p).is_some_and(|c| c.has_expression() && c.expression_on) {
        let frames = wavy_core::project::frame::Frames::new(&s.scene);
        let points: Vec<Pos2> = (0..s.scene.frames)
            .filter_map(|f| {
                let x = x_of(f64::from(f));
                (x >= plot.left() - 2.0 && x <= plot.right() + 2.0).then(|| Pos2::new(x, map.y_of(frames.value(li, p as i32, f64::from(f) - l.start))))
            })
            .collect();
        if points.len() > 1 {
            inside.add(egui::Shape::line(points, Stroke::new(1.4, theme::hex(0xFF7A93))));
        }
    }
    let handle = theme::hex(0xFFB84D);
    for pair in k.windows(2) {
        if pair[0].ease.kind == keys::KIND_HOLD {
            continue;
        }
        let c = keys::segment_points(&pair[0], &pair[1]);
        for (from, to) in [(screen(pair[0].frame, pair[0].value), screen(c[1].x, c[1].y)), (screen(pair[1].frame, pair[1].value), screen(c[2].x, c[2].y))] {
            inside.line_segment([from, to], Stroke::new(1.0, handle));
            inside.circle_filled(to, 4.0, handle);
        }
    }
    for (i, key) in k.iter().enumerate() {
        let picked = s.keys.contains(&(li, p, i));
        crate::timeline::key_mark(&inside, screen(key.frame, key.value), picked, crate::timeline::key_look(k, i));
    }
    across.text(
        plot.right_top() + egui::vec2(-6.0, 4.0),
        Align2::RIGHT_TOP,
        format!("{} \u{B7} {}", l.name, crate::timeline::property_label(s, li, p)),
        FontId::proportional(11.0),
        theme::QUIET(),
    );
    map
}

