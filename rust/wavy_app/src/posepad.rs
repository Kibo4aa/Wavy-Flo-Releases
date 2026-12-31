//! Layer > 3D Model > Make Pose Pad: the selected layers keyed in a few poses, then every
//! property that changes between them made to follow a knob on a pad drawn on
//! the Main (both Reference Layers, seen and never rendered).

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui;
use wavy_core::orientation;
use wavy_core::project::{new_id, slot, Color, Expression, Json, Layer, Property, Scene, PROPERTY_COUNT};

use crate::app::State;

/// What the dialog asks.
#[derive(Clone, Debug)]
pub struct Settings {
    /// 0 a pad of five poses, 1 a pad of nine, 2 a slider of two.
    pub kind: i32,
    /// The Main frames the poses are keyed at, in order.
    pub frames: Vec<f64>,
    /// How far the knob travels from one side to the other, in pixels.
    pub size: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { kind: 0, frames: Vec::new(), size: 200.0 }
    }
}

/// The dialog, while open, and what it was asked last.
#[derive(Default)]
pub struct PosePad {
    dialog: Option<Dialog>,
    asked: Settings,
}

struct Dialog {
    layers: Vec<usize>,
    kind: i32,
    frames: String,
    size: f64,
    /// The frames the layers are keyed at, offered in the box.
    keyed: Vec<f64>,
}

fn needed(kind: i32) -> usize {
    match kind {
        0 => 5,
        1 => 9,
        _ => 2,
    }
}

/// A number written into an expression: plain decimals, never an exponent, and
/// a negative one in brackets.
fn number(v: f64) -> String {
    let v = if !v.is_finite() || v.abs() < 1e-9 { 0.0 } else { v };
    let mut text = format!("{v:.6}");
    while text.contains('.') && (text.ends_with('0') || text.ends_with('.')) {
        text.pop();
    }
    if text == "-0" {
        text = "0".into();
    }
    if text.starts_with('-') {
        format!("({text})")
    } else {
        text
    }
}

/// The expression that blends one property between its poses by where the knob
/// named `knob` stands, `reach` pixels from the middle to an edge.
fn expression(kind: i32, knob: &str, reach: f64, v: &[f64]) -> String {
    let r = number(reach);
    let mut text = format!("// Follows the knob \"{knob}\" (Layer > 3D Model > Make Pose Pad).\n");
    text += &format!("var k = thisComp.layer(\"{knob}\").transform.position;\n");
    if kind == 2 {
        text += &format!("var t = clamp((k[0] / {r} + 1) / 2, 0, 1);\n");
        return text + &format!("{a} + ({b} - {a}) * t", a = number(v[0]), b = number(v[1]));
    }
    let (middle, left, right, up, down) = (v[0], v[1], v[2], v[3], v[4]);
    // A pad of five makes its corners from its sides: up-left lies as far from
    // the middle as left and up together.
    let up_left = if kind == 1 { v[5] } else { left + up - middle };
    let up_right = if kind == 1 { v[6] } else { right + up - middle };
    let down_left = if kind == 1 { v[7] } else { left + down - middle };
    let down_right = if kind == 1 { v[8] } else { right + down - middle };
    text += &format!("var x = clamp(k[0] / {r}, -1, 1);\nvar y = clamp(k[1] / {r}, -1, 1);\n");
    text += "var ax = Math.abs(x);\nvar ay = Math.abs(y);\n";
    text += &format!("var side = x < 0 ? {} : {};\n", number(left), number(right));
    text += &format!("var tilt = y < 0 ? {} : {};\n", number(up), number(down));
    text += &format!("var corner = x < 0 ? (y < 0 ? {} : {}) : (y < 0 ? {} : {});\n", number(up_left), number(down_left), number(up_right), number(down_right));
    text + &format!("{} * (1 - ax) * (1 - ay) + side * ax * (1 - ay) + tilt * (1 - ax) * ay + corner * ax * ay", number(middle))
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The Main frames the given layers are keyed at, earliest first.
pub fn keyed_frames(scene: &Scene, layers: &[usize]) -> Vec<f64> {
    let mut keyed: Vec<f64> = layers
        .iter()
        .filter_map(|&i| scene.layers.get(i))
        .flat_map(|l| l.p.iter().flat_map(move |p| p.keys.keys().iter().map(move |k| ((l.start + k.frame) * 1000.0).round() / 1000.0)))
        .collect();
    keyed.sort_by(f64::total_cmp);
    keyed.dedup();
    keyed
}

/// makePosePadCore: how many properties were made to follow the knob, or why
/// none could be.
pub fn make(s: &mut State, layers: &[usize], how: &Settings) -> Result<usize, String> {
    let kind = how.kind.clamp(0, 2);
    let needed = needed(kind);
    let mut posed: Vec<usize> = Vec::new();
    for &i in layers {
        let Some(l) = s.scene.layers.get(i) else { continue };
        if l.locked || l.is_structure() || l.group_id != s.group || posed.contains(&i) {
            continue;
        }
        posed.push(i);
    }
    if posed.is_empty() {
        return Err("select the layers to pose, keyed in each pose.".into());
    }
    if how.frames.len() < needed {
        return Err(format!("{needed} poses need {needed} frames, one a pose; {} were given.", how.frames.len()));
    }
    // What each pose holds, property by property: only what differs between
    // them follows the knob.
    let mut curves: Vec<(usize, usize, Vec<f64>)> = Vec::new();
    let mut own_expressions = 0;
    for &i in &posed {
        let l = &s.scene.layers[i];
        for (prop_slot, prop) in l.p.iter().enumerate().take(PROPERTY_COUNT) {
            if prop.keys.keys().is_empty() {
                continue;
            }
            let mut values: Vec<f64> = (0..needed).map(|p| l.keyed_at(prop_slot, how.frames[p] - l.start)).collect();
            // From the first pose to each of the others an Orientation goes the shorter way.
            if orientation::SLOTS.contains(&prop_slot) {
                values = values.iter().map(|&v| values[0] + orientation::shortest(values[0], v)).collect();
            }
            let low = values.iter().copied().fold(f64::INFINITY, f64::min);
            let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if high - low <= 1e-9 * high.abs().max(1.0) {
                continue;
            }
            if prop.has_expression() {
                own_expressions += 1;
                continue;
            }
            curves.push((i, prop_slot, values));
        }
    }
    if curves.is_empty() {
        return Err(if own_expressions > 0 {
            "what changes between the poses already follows expressions of its own.".into()
        } else {
            "nothing changes between the poses: key the layers differently on the frames given.".into()
        });
    }
    // A pad of its own name, its knob named after it, below any made before.
    let mut taken: Vec<String> = Vec::new();
    let mut below: f64 = 40.0;
    for l in &s.scene.layers {
        let name = l.name.to_str().into_owned();
        if crate::layertools::switched(l, "reference") && l.kind == "shape" && l.parent_id.is_empty() && (name.starts_with("Pose Pad") || name.starts_with("Pose Slider")) {
            below = below.max(l.p[slot::POSITION_Y].base + l.p[slot::SHAPE_HEIGHT].base / 2.0 + 40.0);
        }
        taken.push(name);
    }
    let stem = if kind == 2 { "Pose Slider" } else { "Pose Pad" };
    let mut pad_name = stem.to_string();
    let mut n = 2;
    while taken.contains(&pad_name) || taken.contains(&format!("{pad_name} Knob")) {
        pad_name = format!("{stem} {n}");
        n += 1;
    }
    let knob_name = format!("{pad_name} Knob");
    let reach = (how.size / 2.0).max(10.0);
    let knob_size = (reach * 0.28).max(12.0);
    let pad_w = 2.0 * reach + knob_size;
    let pad_h = if kind == 2 { knob_size } else { pad_w };

    let group = s.group.clone();
    let frames = f64::from(s.scene.frames);
    let width = f64::from(s.scene.width);
    let reference = |mut l: Layer, name: &str, kind_of_shape: &str| {
        l.id = new_id();
        l.kind = "shape".into();
        l.shape_kind = kind_of_shape.into();
        l.name = name.into();
        l.named_by_hand = true;
        // Seen in the viewer, left out of a render.
        l.extra.insert("reference", Json::Bool(true));
        l.group_id = group.clone();
        l.start = 0.0;
        l.duration = frames;
        l.lock_scale = false;
        l
    };
    let mut pad = reference(Layer::default(), &pad_name, "rect");
    pad.shape_fill = false;
    pad.stroke_color = Color::from_str("#c8cedc");
    pad.stroke_width = 3.0;
    pad.stroke_mode = 2;
    pad.p[slot::SHAPE_WIDTH].base = pad_w;
    pad.p[slot::SHAPE_HEIGHT].base = pad_h;
    pad.p[slot::SHAPE_ROUNDNESS].base = knob_size / 2.0;
    pad.p[slot::POSITION_X].base = width - 40.0 - pad_w / 2.0;
    pad.p[slot::POSITION_Y].base = below + pad_h / 2.0;
    let mut knob = reference(Layer::default(), &knob_name, "circle");
    knob.color = Color::from_str("#4f8dff");
    knob.p[slot::SHAPE_WIDTH].base = knob_size;
    knob.p[slot::SHAPE_HEIGHT].base = knob_size;
    // A child of the pad standing in its coordinates: its Position is how far
    // it stands from the pad's middle.
    knob.parent_id = pad.id.clone();
    knob.p[slot::POSITION_X].base = if kind == 2 { -reach } else { 0.0 }; // a slider starts at its first pose
    knob.p[slot::POSITION_Y].base = 0.0;
    let held = format!("// Kept on its pad.\nclamp(value, {}, {})", number(-reach), number(reach));
    knob.p[slot::POSITION_X].expression = Expression::read(&utf16(&held));
    knob.p[slot::POSITION_Y].expression = Expression::read(&utf16(if kind == 2 { "// Kept on its slider.\n0" } else { &held }));

    // In at the top of the list (of the group being worked in): the knob over
    // its pad.
    let insert_at = if group.is_empty() {
        0
    } else {
        let first_child = s.scene.layers.iter().position(|l| l.group_id == group);
        let group_at = s.scene.layers.iter().position(|l| l.id == group);
        first_child.or_else(|| group_at.map(|g| g + 1)).unwrap_or(0)
    };
    let knob_id = knob.id.clone();
    let count = curves.len();
    s.change(|scene| {
        for (i, prop_slot, values) in &curves {
            let l = Arc::make_mut(&mut scene.layers[*i]);
            let percent = matches!(*prop_slot, slot::SCALE_X | slot::SCALE_Y | slot::OPACITY | slot::SCALE_Z);
            let shown: Vec<f64> = values.iter().map(|&v| if percent { v * 100.0 } else { v }).collect();
            let text = expression(kind, &knob_name, reach, &shown);
            // The first pose, should the expression be turned off.
            l.p[*prop_slot] = Property { base: values[0], expression: Expression::read(&utf16(&text)), ..Property::default() };
        }
        let at = insert_at.min(scene.layers.len());
        scene.layers.insert(at, Arc::new(pad));
        scene.layers.insert(at, Arc::new(knob));
        wavy_core::project::tidy_structures(scene);
    });
    s.select_ids(&[knob_id]);
    Ok(count)
}

/// Layer > 3D Model > Make Pose Pad: the dialog.
pub fn open(s: &mut State) {
    let layers = s.targets();
    if layers.is_empty() {
        s.status = "Select the layers to pose first, keyed in each pose.".into();
        return;
    }
    let was = s.pose_pad.asked.clone();
    let keyed = keyed_frames(&s.scene, &layers);
    let kind = was.kind.clamp(0, 2);
    s.pose_pad.dialog = Some(Dialog { layers, kind, frames: offered(&keyed, kind), size: was.size, keyed });
}

/// The frames offered: the first ones keyed, as many as the kind takes.
fn offered(keyed: &[f64], kind: i32) -> String {
    keyed.iter().take(needed(kind)).map(|f| format!("{f}")).collect::<Vec<_>>().join(", ")
}

/// The numbers written in the box, whatever stands between them.
fn read_frames(text: &str) -> Vec<f64> {
    let chars: Vec<char> = text.chars().collect();
    let (mut found, mut i) = (Vec::new(), 0);
    while i < chars.len() {
        let negative = chars[i] == '-' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if !(negative || chars[i].is_ascii_digit()) {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while chars.get(end).is_some_and(char::is_ascii_digit) {
            end += 1;
        }
        if chars.get(end) == Some(&'.') && chars.get(end + 1).is_some_and(char::is_ascii_digit) {
            end += 2;
            while chars.get(end).is_some_and(char::is_ascii_digit) {
                end += 1;
            }
        }
        if let Ok(v) = chars[i..end].iter().collect::<String>().parse() {
            found.push(v);
        }
        i = end;
    }
    found
}

pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.pose_pad.dialog.take() else { return };
    let (mut ok, mut cancel) = (false, false);
    egui::Window::new("Make Pose Pad").id(egui::Id::unique("pose_pad")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.set_width(380.0);
        egui::Grid::new("pose_pad_form").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Kind");
            let was = d.kind;
            let names = ["Pad of 5 poses", "Pad of 9 poses", "Slider of 2 poses"];
            egui::ComboBox::from_id_salt("pose_pad_kind").selected_text(names[d.kind as usize]).show_ui(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut d.kind, i as i32, *name);
                }
            });
            if d.kind != was {
                d.frames = offered(&d.keyed, d.kind);
            }
            ui.end_row();
            ui.label("Poses keyed at frames");
            ui.text_edit_singleline(&mut d.frames);
            ui.end_row();
            ui.label("");
            ui.add(egui::Label::new(match d.kind {
                0 => "In order: the middle, left, right, up, down.",
                1 => "In order: the middle, left, right, up, down, then up-left, up-right, down-left, down-right.",
                _ => "In order: the slider's start (left), then its end (right).",
            }).wrap());
            ui.end_row();
            ui.label("Knob travel");
            ui.add(crate::params::DialogNumber::new(&mut d.size).range(40.0..=4000.0).max_decimals(0).suffix(" px"));
            ui.end_row();
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(egui::RichText::new("Key the selected layers in each pose first, one frame a pose. Every property that changes between the poses then follows the knob, which takes the place of its keys: drag the knob to pose them, key its Position to animate. The pad and its knob are Reference Layers, seen here but never rendered. One undo step takes it all back.").color(crate::theme::hex(0x8A8F9C))).wrap());
        ui.add_space(6.0);
        match crate::modal::ok_cancel_plain(ui, "OK") {
            Some(true) => ok = true,
            Some(false) => cancel = true,
            None => {}
        }
    });
    if ui_escape(ctx) {
        cancel = true;
    }
    if ok {
        let asked = Settings { kind: d.kind, frames: read_frames(&d.frames), size: d.size };
        // The frames belong to these layers, not the next ones.
        s.pose_pad.asked = Settings { kind: asked.kind, frames: Vec::new(), size: asked.size };
        s.status = match make(s, &d.layers, &asked) {
            Ok(n) => format!("{n} properties now follow the knob: drag it to pose them, key its Position to animate."),
            Err(why) => format!("No Pose Pad made: {why}"),
        };
    } else if !cancel {
        s.pose_pad.dialog = Some(d);
    }
}

fn ui_escape(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::edit;
    use wavy_core::keys::Key;

    #[test]
    fn numbers_read_and_written() {
        assert_eq!(number(-12.5), "(-12.5)");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(1e-12), "0");
        assert_eq!(read_frames("0, 10 20.5; -3, a4"), vec![0.0, 10.0, 20.5, -3.0, 4.0]);
    }

    #[test]
    fn poses_become_expressions_that_follow_the_knob() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 400;
            scene.height = 300;
            scene.frames = 60;
            scene.layers.clear();
        });
        s.change(|scene| {
            edit::add_layer(scene, "rect", &Default::default());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::POSITION_X].base = 100.0;
            // Middle 100, left 50, right 150, up 100, down 100.
            for (frame, value) in [(0.0, 100.0), (10.0, 50.0), (20.0, 150.0), (30.0, 100.0), (40.0, 100.0)] {
                l.p[slot::POSITION_X].keys.edit(|k| k.push(Key { frame, value, ..Key::default() }));
            }
            for (frame, value) in [(0.0, 1.0), (10.0, 0.5), (20.0, 1.0), (30.0, 1.0), (40.0, 1.0)] {
                l.p[slot::OPACITY].keys.edit(|k| k.push(Key { frame, value, ..Key::default() }));
            }
        });
        let how = Settings { kind: 0, frames: keyed_frames(&s.scene, &[0]), size: 200.0 };
        assert_eq!(how.frames, vec![0.0, 10.0, 20.0, 30.0, 40.0]);
        let steps = s.history.steps().0;
        assert_eq!(make(&mut s, &[0], &how), Ok(2));
        assert_eq!(s.history.steps().0, steps + 1);
        assert_eq!(s.scene.layers.len(), 3);
        assert_eq!(s.scene.layers[0].name.to_str(), "Pose Pad Knob");
        assert_eq!(s.scene.layers[1].name.to_str(), "Pose Pad");
        assert_eq!(s.chosen, Some(0));
        let posed = |s: &State, knob_x: f64, slot_of: i32| {
            let mut scene = s.scene.clone();
            Arc::make_mut(&mut scene.layers[0]).p[slot::POSITION_X].base = knob_x;
            wavy_core::project::frame::Frames::new(&scene).value(2, slot_of, 25.0)
        };
        // The knob in the middle: the middle pose; at the left edge: the left.
        assert!((posed(&s, 0.0, slot::POSITION_X as i32) - 100.0).abs() < 1e-6);
        assert!((posed(&s, -100.0, slot::POSITION_X as i32) - 50.0).abs() < 1e-6);
        assert!((posed(&s, 50.0, slot::POSITION_X as i32) - 125.0).abs() < 1e-6);
        assert!((posed(&s, -100.0, slot::OPACITY as i32) - 0.5).abs() < 1e-6);
        // Past the edge the knob is held on the pad.
        assert!((posed(&s, -900.0, slot::POSITION_X as i32) - 50.0).abs() < 1e-6);
        // A second pad takes a name of its own.
        s.undo();
        assert_eq!(s.scene.layers.len(), 1);

        // Between poses either side of nought an Orientation does not go all the way round.
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.three_d = true;
            for p in [slot::POSITION_X, slot::OPACITY] {
                l.p[p].keys.edit(|k| k.clear());
            }
            for (frame, value) in [(0.0, 350.0), (10.0, 10.0), (20.0, 330.0), (30.0, 350.0), (40.0, 350.0)] {
                l.p[slot::ORIENTATION_Y].keys.edit(|k| k.push(Key { frame, value, ..Key::default() }));
            }
        });
        assert_eq!(make(&mut s, &[0], &how), Ok(1));
        let away = |s: &State, knob_x: f64, angle: f64| orientation::shortest(angle, posed(s, knob_x, slot::ORIENTATION_Y as i32)).abs();
        assert!(away(&s, 0.0, 350.0) < 1e-6 && away(&s, -100.0, 10.0) < 1e-6 && away(&s, -50.0, 0.0) < 1e-6 && away(&s, 50.0, 340.0) < 1e-6);
    }
}
