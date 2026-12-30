//! Layer > Make Chart (makeChartCore): columns, bars, a donut or a line made
//! from typed values, every piece a layer of its own inside a Layer Struktur.

use crate::modal::ShowModal as _;
use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::keys::Key;
use wavy_core::project::{slot, Color, Json, KeyList, Layer, Object, Wtf8, MAX_LAYERS_PER_COMPOSITION};

use crate::app::State;

/// ChartSettings.
#[derive(Clone)]
pub struct Chart {
    /// 0 columns, 1 bars, 2 donut, 3 line.
    pub kind: i32,
    pub data: String,
    /// The chart's box, in the middle of the Main.
    pub width: f64,
    pub height: f64,
    /// 0 Wavy, 1 Sunset, 2 Ocean, 3 one colour.
    pub palette: i32,
    pub color: [u8; 3],
    pub labels: bool,
    pub numbers: bool,
    /// How long each piece takes to build.
    pub seconds: f64,
    /// Frames from one piece starting to the next.
    pub stagger: i32,
    pub decimals: i32,
    /// Written after each number, as "%" or "k".
    pub suffix: String,
}

impl Default for Chart {
    fn default() -> Chart {
        Chart {
            kind: 0,
            data: "Mon 12\nTue 19\nWed 8\nThu 15\nFri 22".into(),
            width: 1200.0,
            height: 560.0,
            palette: 0,
            color: [79, 141, 255],
            labels: true,
            numbers: true,
            seconds: 0.8,
            stagger: 4,
            decimals: 0,
            suffix: String::new(),
        }
    }
}

/// The number at the end of `line`, a percent sign after it let go: where it
/// starts and where it stops (the pattern "(-?\d+(?:[.,]\d+)?)\s*%?\s*$").
fn last_number(line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let mut end = bytes.len();
    while end > 0 && space(bytes[end - 1]) {
        end -= 1;
    }
    if end > 0 && bytes[end - 1] == b'%' {
        end -= 1;
        while end > 0 && space(bytes[end - 1]) {
            end -= 1;
        }
    }
    let digits_before = |mut at: usize| {
        while at > 0 && bytes[at - 1].is_ascii_digit() {
            at -= 1;
        }
        at
    };
    let mut start = digits_before(end);
    if start == end {
        return None;
    }
    if start > 1 && matches!(bytes[start - 1], b'.' | b',') && bytes[start - 2].is_ascii_digit() {
        start = digits_before(start - 1);
    }
    if start > 0 && bytes[start - 1] == b'-' {
        start -= 1;
    }
    Some((start, end))
}

/// chartValues: the values, each with the label written before it -- one a
/// line, or all on one line split by semicolons, or by commas where there are
/// none. A decimal comma reads as a point; a line without a number is left out.
pub fn values(data: &str) -> Vec<(String, f64)> {
    let text = data.replace('\r', "\n");
    let mut items: Vec<&str> = text.split('\n').filter(|p| !p.is_empty()).collect();
    if items.len() == 1 {
        let only = items[0];
        items = only.split(if only.contains(';') { ';' } else { ',' }).filter(|p| !p.is_empty()).collect();
    }
    let mut read = Vec::new();
    for item in items {
        let line = item.trim();
        let Some((start, end)) = last_number(line) else { continue };
        let Ok(value) = line[start..end].replace(',', ".").parse::<f64>() else { continue };
        if !value.is_finite() {
            continue;
        }
        let mut label = line[..start].trim();
        while label.ends_with(':') || label.ends_with('=') {
            label = label[..label.len() - 1].trim();
        }
        read.push((label.to_string(), value));
    }
    read
}

/// QColor::lightnessF of an RGB colour.
fn lightness(c: Color) -> f32 {
    let f = |v: u16| f32::from(v) / 65535.0;
    let (r, g, b) = (f(c.red), f(c.green), f(c.blue));
    let l = 0.5 * (r.max(g).max(b) + r.min(g).min(b));
    (l * 65535.0).round() / 65535.0
}

/// QColor::lighter for a factor of 100 or more: the HSV value raised, the
/// saturation giving way once the value is full.
fn lighter(c: Color, factor: u32) -> Color {
    let f = |v: u16| f32::from(v) / 65535.0;
    let (r, g, b) = (f(c.red), f(c.green), f(c.blue));
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let mut v = (max * 65535.0).round() as u32;
    let (hue, mut s) = if delta.abs() <= 0.00001 {
        (None, 0i64)
    } else {
        let mut hue = if (r - max).abs() * 100_000.0 <= r.abs().min(max.abs()) {
            (g - b) / delta
        } else if (g - max).abs() * 100_000.0 <= g.abs().min(max.abs()) {
            2.0 + (b - r) / delta
        } else {
            4.0 + (r - g) / delta
        };
        hue *= 60.0;
        if hue < 0.0 {
            hue += 360.0;
        }
        (Some((hue * 100.0).round() as u32), ((delta / max) * 65535.0).round() as i64)
    };
    v = factor * v / 100;
    if v > 65535 {
        s = (s - i64::from(v - 65535)).max(0);
        v = 65535;
    }
    let to = |x: f32| (x * 65535.0).round() as u16;
    let Some(hue) = hue.filter(|_| s != 0) else {
        let grey = v as u16;
        return Color { red: grey, green: grey, blue: grey, ..c };
    };
    let h = if hue == 36000 { 0.0 } else { hue as f32 / 6000.0 };
    let s = s as f32 / 65535.0;
    let v = v as f32 / 65535.0;
    let i = h as i32;
    let part = h - i as f32;
    let p = v * (1.0 - s);
    let (red, green, blue) = if i & 1 == 1 {
        let q = v * (1.0 - s * part);
        match i {
            1 => (q, v, p),
            3 => (p, q, v),
            _ => (v, p, q),
        }
    } else {
        let t = v * (1.0 - s * (1.0 - part));
        match i {
            0 => (v, t, p),
            2 => (p, v, t),
            _ => (t, p, v),
        }
    };
    Color { red: to(red), green: to(green), blue: to(blue), ..c }
}

/// A key quick off the mark, settling into its value.
fn settling(frame: f64, value: f64) -> Key {
    Key { frame, value, custom: true, curve: [0.16, 1.0, 0.3, 1.0], ..Default::default() }
}

fn key(frame: f64, value: f64) -> Key {
    Key { frame, value, ..Default::default() }
}

fn set_keys(l: &mut Layer, at: usize, keys: &[Key]) {
    l.p[at].keys = KeyList::from_keys(keys);
}

/// chartCounter: a number counting on text layer `l` from 0 to `to`, from
/// layer frame `from` over `frames`, as Add Counter makes one.
fn counter(l: &mut Layer, to: f64, from: f64, frames: f64, decimals: i32, suffix: &str) {
    let uid = edit::add_expression_control(l, "slider", "Counter");
    let name = edit::expression_controls(l).into_iter().find(|c| c.uid == uid).map_or_else(|| "Counter".to_string(), |c| c.name.to_string());
    let Some(curve) = l.find_extra(&edit::expression_control_curve(&uid, "Slider")) else { return };
    if let Some(p) = l.at_mut(curve) {
        p.keys = KeyList::from_keys(&[settling(from, 0.0), key(from + frames.max(1.0), to)]);
    }
    let written = edit::counter_expression(&name, decimals.clamp(0, 6), 0, "", suffix);
    l.extra.insert("textExpression", Json::String(Wtf8::from(written.as_str())));
    l.extra.remove("textExpressionOn");
}

/// makeChartCore: how many layers were made, 0 for nothing to chart.
pub fn make(s: &mut State, how: &Chart) -> usize {
    let items = values(&how.data);
    let count = items.len();
    let kind = how.kind.clamp(0, 3);
    let (mut highest, mut lowest, mut total) = (0.0f64, 0.0f64, 0.0f64);
    for (_, v) in &items {
        highest = highest.max(*v);
        lowest = lowest.min(*v);
        total += v.max(0.0);
    }
    if count == 0 || (kind == 2 && total <= 0.0) {
        return 0;
    }
    // Each value: its shape (and on a line, a dot), and a label and a number
    // when asked; a line has one more, the line itself.
    let each = 1 + usize::from(kind == 3) + usize::from(how.labels) + usize::from(how.numbers);
    if s.scene.layers.len() + 2 + count * each > MAX_LAYERS_PER_COMPOSITION {
        return 0;
    }
    let scene = &s.scene;
    let fps = f64::from(scene.fps.max(1));
    let from_frame = scene.frame.round().clamp(0.0, f64::from((scene.frames - 1).max(0)));
    let length = (f64::from(scene.frames) - from_frame).max(1.0);
    let build = (how.seconds.max(0.0) * fps).round().max(1.0);
    let stagger = f64::from(how.stagger.max(0));
    let (chart_w, chart_h) = (how.width.max(40.0), how.height.max(40.0));
    let middle = (f64::from(scene.width) / 2.0, f64::from(scene.height) / 2.0);
    let (left, top) = (middle.0 - chart_w / 2.0, middle.1 - chart_h / 2.0);
    let bottom = top + chart_h;
    if highest - lowest < 1e-12 {
        highest = lowest + 1.0;
    }
    let span = highest - lowest;
    let (slot_across, slot_down) = (chart_w / count as f64, chart_h / count as f64);
    let zero_y = top + chart_h * highest / span;
    const WAVY: [&str; 8] = ["#4F8DFF", "#FF5C8A", "#FFC145", "#3DDC97", "#A774FF", "#FF8C42", "#2EC4F0", "#F25F5C"];
    const SUNSET: [&str; 6] = ["#FF6B6B", "#FF9F43", "#FECA57", "#FF7EB3", "#C56CF0", "#FF4D6D"];
    const OCEAN: [&str; 6] = ["#0077B6", "#00B4D8", "#48CAE4", "#3A86FF", "#4361EE", "#90E0EF"];
    let own = Color::from_str(&format!("#{:02x}{:02x}{:02x}", how.color[0], how.color[1], how.color[2]));
    let colour_of = |i: usize| match how.palette {
        1 => Color::from_str(SUNSET[i % 6]),
        2 => Color::from_str(OCEAN[i % 6]),
        3 if kind == 2 => lighter(own, 100 + 18 * (i as u32 % 4)),
        3 => own,
        _ => Color::from_str(WAVY[i % 8]),
    };
    // Words light on a dark Main, dark on a light one.
    let ink = Color::from_str(if lightness(scene.background) < 0.5 { "#f2f4f8" } else { "#1a1d24" });
    let across = match kind {
        1 => slot_down * 0.42,
        2 => chart_w.min(chart_h) * 0.07,
        _ => slot_across * 0.3,
    };
    let font = across.min(chart_h * 0.09).clamp(14.0, 72.0);
    let taken: HashSet<String> = scene.layers.iter().map(|l| l.name.to_string()).collect();
    let mut chart_name = "Chart".to_string();
    let mut n = 2;
    while taken.contains(&chart_name) {
        chart_name = format!("Chart {n}");
        n += 1;
    }
    let group = s.group.clone();
    let mut structure = Layer::new();
    structure.kind = Wtf8::from("structure");
    structure.name = Wtf8::from(chart_name);
    structure.named_by_hand = true;
    structure.text = Wtf8::new();
    structure.color = Color::from_str("transparent");
    structure.group_id = group.clone();
    structure.expanded = true;
    structure.start = 0.0;
    structure.duration = f64::from(scene.frames);
    let structure_id = structure.id.clone();
    let piece = |kind: &str, name: String| {
        let mut l = Layer::new();
        l.kind = Wtf8::from(kind);
        l.name = Wtf8::from(name);
        l.named_by_hand = true;
        l.group_id = group.clone();
        l.structure_id = structure_id.clone();
        l.start = from_frame;
        l.duration = length;
        l
    };
    let words = |name: String, said: &str, px: f64, align: i32| {
        let mut l = piece("text", name);
        l.text = Wtf8::from(said);
        l.font_size = px;
        l.align = align;
        l.color = ink;
        l
    };
    // A label fades in as its piece starts to build.
    let fade_in = |l: &mut Layer, when: f64| set_keys(l, slot::OPACITY, &[key(when, 0.0), key(when + (build * 0.5).round().max(1.0), 1.0)]);
    let name_of = |i: usize| if items[i].0.is_empty() { (i + 1).to_string() } else { items[i].0.clone() };
    // Top to bottom in the list: numbers over labels over the shapes.
    let (mut numbers, mut labels, mut shapes) = (Vec::new(), Vec::new(), Vec::new());
    match kind {
        0 => {
            // Columns rising from the zero line, labels under the chart,
            // numbers riding on their tops.
            let (bar_w, gap) = (slot_across * 0.62, font * 0.8);
            for i in 0..count {
                let v = items[i].1;
                let h = (v.abs() / span * chart_h).max(0.01);
                let sign = if v < 0.0 { -1.0 } else { 1.0 };
                let x = left + slot_across * (i as f64 + 0.5);
                let when = i as f64 * stagger;
                let mut bar = piece("shape", format!("{} Column", name_of(i)));
                bar.shape_kind = Wtf8::from("rect");
                bar.color = colour_of(i);
                bar.lock_scale = false;
                bar.p[slot::SHAPE_WIDTH].base = bar_w;
                bar.p[slot::SHAPE_HEIGHT].base = h;
                bar.p[slot::ANCHOR_Y].base = sign * h / 2.0;
                bar.p[slot::POSITION_X].base = x;
                bar.p[slot::POSITION_Y].base = zero_y;
                set_keys(&mut bar, slot::SCALE_Y, &[settling(when, 0.0), key(when + build, 1.0)]);
                shapes.push(bar);
                if how.labels && !items[i].0.is_empty() {
                    let mut label = words(format!("{} Label", name_of(i)), &items[i].0, font, 1);
                    label.bold = false;
                    label.p[slot::POSITION_X].base = x;
                    label.p[slot::POSITION_Y].base = bottom + font * 0.9;
                    fade_in(&mut label, when);
                    labels.push(label);
                }
                if how.numbers {
                    let mut number = words(format!("{} Number", name_of(i)), "0", font, 1);
                    number.p[slot::POSITION_X].base = x;
                    set_keys(&mut number, slot::POSITION_Y, &[settling(when, zero_y - sign * gap), key(when + build, zero_y - sign * (h + gap))]);
                    counter(&mut number, v, when, build, how.decimals, &how.suffix);
                    fade_in(&mut number, when);
                    numbers.push(number);
                }
            }
        }
        1 => {
            // Bars growing from the zero line, labels before them, numbers
            // riding on their ends.
            let gap = font * 0.5;
            let label_room = if how.labels { chart_w * 0.22 } else { 0.0 };
            let number_room = if how.numbers { chart_w * 0.14 } else { 0.0 };
            let bars_left = left + label_room;
            let bars_w = (chart_w - label_room - number_room).max(10.0);
            let zero_x = bars_left + bars_w * -lowest / span;
            let bar_h = slot_down * 0.62;
            for i in 0..count {
                let v = items[i].1;
                let w = (v.abs() / span * bars_w).max(0.01);
                let sign = if v < 0.0 { -1.0 } else { 1.0 };
                let y = top + slot_down * (i as f64 + 0.5);
                let when = i as f64 * stagger;
                let mut bar = piece("shape", format!("{} Bar", name_of(i)));
                bar.shape_kind = Wtf8::from("rect");
                bar.color = colour_of(i);
                bar.lock_scale = false;
                bar.p[slot::SHAPE_WIDTH].base = w;
                bar.p[slot::SHAPE_HEIGHT].base = bar_h;
                bar.p[slot::ANCHOR_X].base = -sign * w / 2.0;
                bar.p[slot::POSITION_X].base = zero_x;
                bar.p[slot::POSITION_Y].base = y;
                set_keys(&mut bar, slot::SCALE_X, &[settling(when, 0.0), key(when + build, 1.0)]);
                shapes.push(bar);
                if how.labels && !items[i].0.is_empty() {
                    let mut label = words(format!("{} Label", name_of(i)), &items[i].0, font, 2);
                    label.bold = false;
                    label.paragraph_width = font.max(label_room - gap);
                    label.p[slot::ANCHOR_X].base = label.paragraph_width / 2.0; // its right edge where it stands
                    label.p[slot::POSITION_X].base = bars_left - gap;
                    label.p[slot::POSITION_Y].base = y;
                    fade_in(&mut label, when);
                    labels.push(label);
                }
                if how.numbers {
                    let mut number = words(format!("{} Number", name_of(i)), "0", font, if v < 0.0 { 2 } else { 0 });
                    number.paragraph_width = (font * 3.0).max(number_room);
                    number.p[slot::ANCHOR_X].base = -sign * number.paragraph_width / 2.0; // the edge toward the bar
                    number.p[slot::POSITION_Y].base = y;
                    set_keys(&mut number, slot::POSITION_X, &[settling(when, zero_x + sign * gap), key(when + build, zero_x + sign * (w + gap))]);
                    counter(&mut number, v, when, build, how.decimals, &how.suffix);
                    fade_in(&mut number, when);
                    numbers.push(number);
                }
            }
        }
        2 => {
            // A ring of slices, each the stroke of a circle trimmed to its
            // share, sweeping round from twelve o'clock; labels round the
            // outside.
            let outer = chart_w.min(chart_h) * 0.36;
            let thick = outer * 0.38;
            // A circle's outline starts at three o'clock and runs clockwise
            // (addEllipse): turned a quarter back, it starts at twelve.
            let (mirror, turn) = (1.0, -90.0);
            let mut before = 0.0;
            for i in 0..count {
                let v = items[i].1.max(0.0);
                let (from_share, to_share) = (before / total, (before + v) / total);
                let when = i as f64 * stagger;
                before += v;
                if v <= 0.0 {
                    continue;
                }
                let mut slice = piece("shape", format!("{} Slice", name_of(i)));
                slice.shape_kind = Wtf8::from("circle");
                slice.shape_fill = false;
                slice.color = colour_of(i);
                slice.stroke_color = colour_of(i);
                slice.stroke_width = thick;
                slice.stroke_mode = 2;
                slice.shape_stroke_cap = 1;
                slice.lock_scale = false;
                slice.p[slot::SHAPE_WIDTH].base = 2.0 * outer - thick;
                slice.p[slot::SHAPE_HEIGHT].base = 2.0 * outer - thick;
                slice.p[slot::SCALE_X].base = mirror;
                slice.p[slot::ROTATION].base = turn;
                slice.p[slot::POSITION_X].base = middle.0;
                slice.p[slot::POSITION_Y].base = middle.1;
                slice.p[slot::SHAPE_TRIM_START].base = from_share * 100.0;
                set_keys(&mut slice, slot::SHAPE_TRIM_END, &[settling(when, from_share * 100.0), key(when + build, to_share * 100.0)]);
                shapes.push(slice);
                // Half way round its slice, out past the ring.
                let halfway = (from_share + to_share) * std::f64::consts::PI;
                let reach = outer + font * 1.6;
                let place = (middle.0 + halfway.sin() * reach, middle.1 - halfway.cos() * reach);
                let both = how.labels && how.numbers && !items[i].0.is_empty();
                if how.labels && !items[i].0.is_empty() {
                    let mut label = words(format!("{} Label", name_of(i)), &items[i].0, font, 1);
                    label.bold = false;
                    label.p[slot::POSITION_X].base = place.0;
                    label.p[slot::POSITION_Y].base = place.1 - if both { font * 0.55 } else { 0.0 };
                    fade_in(&mut label, when);
                    labels.push(label);
                }
                if how.numbers {
                    let mut number = words(format!("{} Number", name_of(i)), "0", font, 1);
                    number.p[slot::POSITION_X].base = place.0;
                    number.p[slot::POSITION_Y].base = place.1 + if both { font * 0.65 } else { 0.0 };
                    counter(&mut number, items[i].1, when, build, how.decimals, &how.suffix);
                    fade_in(&mut number, when);
                    numbers.push(number);
                }
            }
        }
        _ => {
            // A line drawing itself through the values, a dot popping up at
            // each as the line reaches it.
            let points: Vec<(f64, f64)> = (0..count).map(|i| (left + slot_across * (i as f64 + 0.5), zero_y - items[i].1 / span * chart_h)).collect();
            let mut along = vec![0.0f64; count];
            for i in 1..count {
                let (dx, dy) = (points[i].0 - points[i - 1].0, points[i].1 - points[i - 1].1);
                along[i] = along[i - 1] + (dx * dx + dy * dy).sqrt();
            }
            let drawn = build + stagger * (count - 1) as f64;
            let line_width = (font * 0.22).clamp(3.0, 14.0);
            let pop = (build * 0.4).round().max(2.0);
            let mut line = piece("shape", "Line".into());
            line.shape_kind = Wtf8::from("path");
            line.shape_closed = false;
            line.shape_fill = false;
            line.color = colour_of(0);
            line.stroke_color = colour_of(0);
            line.stroke_width = line_width;
            line.stroke_mode = 2;
            line.shape_stroke_cap = 0;
            line.p[slot::POSITION_X].base = middle.0;
            line.p[slot::POSITION_Y].base = middle.1;
            line.shape_points = points
                .iter()
                .map(|p| {
                    let mut o = Object::new();
                    o.insert("p", Json::Array(vec![Json::Double(p.0 - middle.0), Json::Double(p.1 - middle.1)]));
                    Json::Object(o)
                })
                .collect();
            set_keys(&mut line, slot::SHAPE_TRIM_END, &[key(0.0, 0.0), key(drawn, 100.0)]);
            let last = along[count - 1];
            for i in 0..count {
                let v = items[i].1;
                let when = if last > 0.0 { (drawn * along[i] / last).round() } else { i as f64 * stagger };
                let mut dot = piece("shape", format!("{} Dot", name_of(i)));
                dot.shape_kind = Wtf8::from("circle");
                dot.color = colour_of(0);
                dot.p[slot::SHAPE_WIDTH].base = line_width * 2.8;
                dot.p[slot::SHAPE_HEIGHT].base = line_width * 2.8;
                dot.p[slot::POSITION_X].base = points[i].0;
                dot.p[slot::POSITION_Y].base = points[i].1;
                set_keys(&mut dot, slot::SCALE_X, &[settling(when, 0.0), key(when + pop, 1.0)]);
                set_keys(&mut dot, slot::SCALE_Y, &[settling(when, 0.0), key(when + pop, 1.0)]);
                shapes.push(dot);
                if how.labels && !items[i].0.is_empty() {
                    let mut label = words(format!("{} Label", name_of(i)), &items[i].0, font, 1);
                    label.bold = false;
                    label.p[slot::POSITION_X].base = points[i].0;
                    label.p[slot::POSITION_Y].base = bottom + font * 0.9;
                    fade_in(&mut label, when);
                    labels.push(label);
                }
                if how.numbers {
                    let mut number = words(format!("{} Number", name_of(i)), "0", font, 1);
                    number.p[slot::POSITION_X].base = points[i].0;
                    number.p[slot::POSITION_Y].base = points[i].1 + if v < 0.0 { font * 0.9 } else { -font * 0.9 };
                    counter(&mut number, v, when, build, how.decimals, &how.suffix);
                    fade_in(&mut number, when);
                    numbers.push(number);
                }
            }
            shapes.push(line); // under its dots
        }
    }
    // In at the top of the Main (or of the group being worked in): the
    // structure, then what it holds.
    let block: Vec<Arc<Layer>> = std::iter::once(structure).chain(numbers).chain(labels).chain(shapes).map(Arc::new).collect();
    let made = block.len();
    let group = s.group.clone();
    s.change(|scene| {
        let mut at = 0;
        if !group.is_empty() {
            let group_at = scene.layers.iter().position(|c| c.id == group);
            let first_child = scene.layers.iter().position(|c| c.group_id == group);
            at = first_child.or(group_at.map(|g| g + 1)).unwrap_or(0);
        }
        scene.layers.splice(at..at, block);
        wavy_core::project::tidy_structures(scene);
    });
    s.select_ids(&[structure_id]);
    made
}

pub fn open(s: &mut State) {
    s.dialogs.chart = Some(s.dialogs.chart_asked.clone());
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.chart.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Make Chart").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("make chart").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            const KINDS: [&str; 4] = ["Columns", "Bars", "Donut", "Line"];
            ui.label("Kind");
            egui::ComboBox::from_id_salt("chart kind").selected_text(KINDS[d.kind.clamp(0, 3) as usize]).show_ui(ui, |ui| {
                for (i, name) in KINDS.iter().enumerate() {
                    ui.selectable_value(&mut d.kind, i as i32, *name);
                }
            });
            ui.end_row();
            ui.label("Values, one a line");
            let data = ui.add(egui::TextEdit::multiline(&mut d.data).desired_rows(8).desired_width(260.0));
            crate::modal::keep_enter(ui, &data);
            ui.end_row();
            ui.label("Size");
            ui.horizontal(|ui| {
                ui.add(crate::params::DialogNumber::new(&mut d.width).range(40.0..=20000.0).fixed_decimals(0).suffix(" px"));
                ui.label("by");
                ui.add(crate::params::DialogNumber::new(&mut d.height).range(40.0..=20000.0).fixed_decimals(0).suffix(" px"));
            });
            ui.end_row();
            const PALETTES: [&str; 4] = ["Wavy", "Sunset", "Ocean", "One color"];
            ui.label("Colors");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("chart palette").selected_text(PALETTES[d.palette.clamp(0, 3) as usize]).show_ui(ui, |ui| {
                    for (i, name) in PALETTES.iter().enumerate() {
                        ui.selectable_value(&mut d.palette, i as i32, *name);
                    }
                });
                ui.add_enabled_ui(d.palette == 3, |ui| {
                    crate::theme::rgb_button(ui, &mut d.color, "Chart Color");
                    ui.label(format!("#{:02x}{:02x}{:02x}", d.color[0], d.color[1], d.color[2]));
                });
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.labels, "Labels");
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.numbers, "Numbers that count up as each piece builds");
            ui.end_row();
            ui.label("Decimals");
            ui.add(crate::params::DialogNumber::new(&mut d.decimals).range(0..=6));
            ui.end_row();
            ui.label("After each number");
            ui.add(egui::TextEdit::singleline(&mut d.suffix).hint_text("%, k, pts"));
            ui.end_row();
            ui.label("Each piece builds in");
            ui.add(crate::params::DialogNumber::new(&mut d.seconds).range(0.05..=60.0).max_decimals(2).suffix(" s"));
            ui.end_row();
            ui.label("The next starts after");
            ui.add(crate::params::DialogNumber::new(&mut d.stagger).range(0..=600).suffix(" frames"));
            ui.end_row();
        });
        ui.set_max_width(420.0);
        ui.weak(
            "A label goes before its value: Mon 12, or Mon: 12. The chart is made in the middle of the Main from the \
             playhead on, in a Layer Struktur of its own: every column, slice, label and number is a layer to restyle \
             or re-time. One undo step takes it back.",
        );
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            s.dialogs.chart_asked = d.clone();
            let made = make(s, &d);
            s.status = if made > 0 {
                format!("Made a chart of {made} layers, in a Layer Struktur of its own.")
            } else {
                "No chart made: write the values one a line, each with its label before it (Mon 12).".into()
            };
        }
        None if open => s.dialogs.chart = Some(d),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of Make Chart (main.cpp).
    use super::*;
    use wavy_core::project::frame::Frames;

    #[test]
    fn values_read_as_the_cpp_checks_them() {
        let read = values("Mon 12\nTue: 19,5\n\nnothing here\nWed = 8\nQ1 2024 350\nLoss -20");
        let want = [("Mon", 12.0), ("Tue", 19.5), ("Wed", 8.0), ("Q1 2024", 350.0), ("Loss", -20.0)];
        assert_eq!(read, want.map(|(l, v)| (l.to_string(), v)));
        let line = values("12, 30,45");
        assert!(line.len() == 3 && line[0].0.is_empty() && line[2].1 == 45.0);
        let semis = values("1,5; 2,5");
        assert!(semis.len() == 2 && semis[0].1 == 1.5 && semis[1].1 == 2.5);
        assert_eq!(values("12 %\n5 ."), [(String::new(), 12.0)]);
    }

    #[test]
    fn charts_as_the_cpp_checks_them() {
        let mut s = State::for_tests();
        s.scene.width = 1920;
        s.scene.height = 1080;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 0.0;
        s.scene.background = Color::from_str("#101014");
        s.scene.layers.clear();
        let find = |s: &State, name: &str| s.scene.layers.iter().position(|l| l.name == name).unwrap_or_else(|| panic!("{name}"));
        let at = |s: &State, name: &str, frame: f64, x: f64, y: f64| {
            let li = find(s, name);
            Frames::new(&s.scene).world_transform(li, frame).map(x, y)
        };
        // A pixel of the frame as drawn, straight (not premultiplied).
        let pixel = |s: &mut State, frame: f64, x: f64, y: f64| {
            let was = s.scene.frame;
            s.scene.frame = frame;
            let scene = s.scene.clone();
            let picture = s.renderer_ready().render(&scene, frame, 1920, 1080);
            s.scene.frame = was;
            let i = (y.round() as usize * 1920 + x.round() as usize) * 4;
            let d = &picture.data()[i..i + 4];
            [d[0], d[1], d[2], d[3]]
        };
        let near = |p: [u8; 4], name: &str| {
            let c = Color::from_str(name);
            let want = [(c.red / 257) as i32, (c.green / 257) as i32, (c.blue / 257) as i32];
            p[3] > 200 && (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 12)
        };
        // Columns: the tallest rises from the zero line to the chart's top.
        let mut how = Chart { kind: 0, data: "A 10\nB 20\nC 40".into(), width: 1200.0, height: 600.0, seconds: 1.0, stagger: 5, ..Default::default() };
        assert_eq!(make(&mut s, &how), 10);
        let head = s.scene.layers[0].clone();
        assert!(head.is_structure() && head.name == "Chart" && s.scene.layers[1..].iter().all(|l| l.structure_id == head.id));
        assert_eq!(s.history.steps().0, 1);
        let top = at(&s, "C Column", 45.0, 0.0, -300.0).1;
        let unbuilt = at(&s, "C Column", 10.0, 0.0, -300.0).1;
        let number = at(&s, "C Number", 45.0, 0.0, 0.0).1;
        assert!((top - 240.0).abs() < 0.5 && (unbuilt - 840.0).abs() < 0.5 && (number - (240.0 - 54.0 * 0.8)).abs() < 0.5, "{top} {unbuilt} {number}");
        assert!(s.scene.layers[find(&s, "C Number")].extra.get("textExpression").is_some());
        let built = pixel(&mut s, 45.0, 1360.0, 540.0);
        let short = pixel(&mut s, 45.0, 560.0, 760.0);
        let before = pixel(&mut s, 5.0, 1360.0, 540.0);
        assert!(near(built, "#FFC145") && near(short, "#4F8DFF") && !near(before, "#FFC145"), "{built:?} {short:?} {before:?}");
        s.undo();
        assert!(s.scene.layers.is_empty());
        // A donut: each slice its share of the ring, clockwise from twelve.
        how.kind = 2;
        how.data = "A 1\nB 1\nC 2".into();
        how.labels = false;
        how.numbers = false;
        assert_eq!(make(&mut s, &how), 4);
        let ring = 216.0 - 216.0 * 0.38 / 2.0;
        let on_ring = |degrees: f64| {
            let r = degrees.to_radians();
            (960.0 + r.sin() * ring, 540.0 - r.cos() * ring)
        };
        let mut seen = Vec::new();
        for (degrees, frame) in [(45.0, 60.0), (135.0, 60.0), (270.0, 60.0), (270.0, 0.0)] {
            let p = on_ring(degrees);
            seen.push(pixel(&mut s, frame, p.0, p.1));
        }
        assert!(near(seen[0], "#4F8DFF") && near(seen[1], "#FF5C8A") && near(seen[2], "#FFC145") && !near(seen[3], "#FFC145"), "{seen:?}");
        // A line draws itself through its points, a dot popping up at each.
        s.scene.layers.clear();
        how.kind = 3;
        how.data = "A 10\nB 30\nC 20".into();
        assert_eq!(make(&mut s, &how), 5);
        let dot = s.scene.layers[find(&s, "C Dot")].p[slot::SCALE_X].clone();
        let drawn = pixel(&mut s, 60.0, 760.0, 440.0);
        let undrawn = pixel(&mut s, 2.0, 760.0, 440.0);
        assert!(near(drawn, "#4F8DFF") && !near(undrawn, "#4F8DFF"), "{drawn:?} {undrawn:?}");
        assert!(dot.keyed_at(39.0).abs() < 1e-6 && (dot.keyed_at(60.0) - 1.0).abs() < 1e-6);
        // Bars: one below nought grows the other way from the zero line.
        s.scene.layers.clear();
        how.kind = 1;
        how.data = "A 5\nB -5".into();
        how.labels = true;
        how.numbers = true;
        assert_eq!(make(&mut s, &how), 7);
        let wide = s.scene.layers[find(&s, "B Bar")].p[slot::SHAPE_WIDTH].base;
        let far = at(&s, "B Bar", 60.0, -wide / 2.0, 0.0).0;
        let nearest = at(&s, "B Bar", 60.0, wide / 2.0, 0.0).0;
        assert!((wide - 384.0).abs() < 0.5 && (far - 624.0).abs() < 0.5 && (nearest - 1008.0).abs() < 0.5, "{wide} {far} {nearest}");
        // Nothing to chart: nothing made, no undo step.
        let steps = s.history.steps().0;
        how.data = "nothing here".into();
        assert!(make(&mut s, &how) == 0 && s.history.steps().0 == steps);
    }
}
