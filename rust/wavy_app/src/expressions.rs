//! Expressions between properties: the dialog one is written in, Copy
//! Expression Only, Copy with Property Link and their Paste, Add Expression
//! and Convert Expression to Keyframes.

use crate::modal::ShowModal as _;
use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::keys::Key;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Wtf8, PROPERTY_COUNT, PROPERTY_KEYS, PROPERTY_NAMES};

use crate::app::State;
use crate::theme;

/// Expressions copied, and which properties they were on.
#[derive(Clone)]
pub struct Copied {
    name: String,
    texts: Vec<String>,
    /// The fixed property's place, or None and its extra curve's id.
    properties: Vec<(Option<usize>, Option<Wtf8>)>,
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn property_name(l: &Layer, p: usize) -> String {
    if p < PROPERTY_COUNT {
        PROPERTY_NAMES[p].to_string()
    } else {
        l.extra_curve_ids.get(p - PROPERTY_COUNT).map_or_else(String::new, |id| id.to_string())
    }
}

fn text_of(l: &Layer, p: usize) -> String {
    l.at(p).map_or_else(String::new, |c| String::from_utf16_lossy(c.expression.text()).trim().to_string())
}

/// propertyLinkTexts: expressions reading these properties where they are.
pub(crate) fn link_texts(l: &Layer, properties: &[usize]) -> Vec<String> {
    let quoted = |t: &str| format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""));
    let from = format!("thisComp.layer({})", quoted(&l.name.to_str()));
    properties
        .iter()
        .map(|&p| {
            if p < PROPERTY_COUNT {
                let groups: [(&str, [usize; 3]); 3] = [
                    ("position", [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]),
                    ("scale", [slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z]),
                    ("anchorPoint", [slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z]),
                ];
                for (name, axes) in groups {
                    if let Some(at) = axes.iter().position(|&a| a == p) {
                        return format!("{from}.transform.{name}[{at}]");
                    }
                }
                match p {
                    slot::ROTATION => format!("{from}.transform.rotation"),
                    slot::ROTATION_X => format!("{from}.transform.xRotation"),
                    slot::ROTATION_Y => format!("{from}.transform.yRotation"),
                    slot::OPACITY => format!("{from}.transform.opacity"),
                    _ => format!("{from}.{}", PROPERTY_KEYS[p]),
                }
            } else {
                // An effect's setting, by the effect's name and its own; one part
                // of a point or a colour, by its place in it.
                let Some(id) = l.extra_curve_ids.get(p - PROPERTY_COUNT).map(|id| id.to_string()) else { return String::new() };
                let parts = wavy_core::project::parts::of(l, p);
                let whole = parts.and(wavy_core::project::parts::stem(&id)).unwrap_or(&id);
                let place = parts.map_or_else(String::new, |parts| format!("[{}]", parts.at));
                match whole.split_once('/') {
                    // An Expression Control goes by the name it was given.
                    Some(("Control", rest)) => {
                        let uid = rest.split('/').next().unwrap_or("");
                        let control = edit::expression_controls(l).into_iter().find(|c| c.uid == uid);
                        control.map_or_else(String::new, |c| format!("{from}.effect({})({}){place}", quoted(&c.name.to_str()), quoted(edit::expression_control_value_name(&c.kind.to_str()))))
                    }
                    Some((effect, setting)) if effect != "Xform" && effect != "Mask" => format!("{from}.effect({})({}){place}", quoted(effect), quoted(setting)),
                    _ => String::new(),
                }
            }
        })
        .collect()
}

/// Whether the property pick whip may let go on these properties of `other`:
/// an expression can read them, and they are not `from`'s own.
pub fn may_link(s: &State, (li, from): (usize, &[usize]), (other, to): (usize, &[usize])) -> bool {
    let Some(l) = s.scene.layers.get(other) else { return false };
    (li != other || from != to) && !to.is_empty() && link_texts(l, to).iter().any(|t| !t.is_empty())
}

/// The property pick whip let go (After Effects'): each dimension of `from`
/// made to read its own of `to`'s, or all of them the one where `to` has one.
pub fn link(s: &mut State, (li, from): (usize, &[usize]), (other, to): (usize, &[usize])) {
    if !may_link(s, (li, from), (other, to)) {
        return;
    }
    let texts = link_texts(&s.scene.layers[other], to);
    let mut next = s.scene.clone();
    let mut made = 0;
    for (k, &p) in from.iter().enumerate() {
        let Some(text) = texts.get(if texts.len() == 1 { 0 } else { k }) else { continue };
        // Never a property reading itself.
        if text.is_empty() || link_texts(&next.layers[li], &[p])[0] == *text {
            continue;
        }
        edit::set_expression(&mut next, li, p, text);
        made += 1;
    }
    if made == 0 {
        return;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.mark();
    let layer = s.scene.layers[other].name.to_string();
    s.status = format!("Linked: the property now follows {layer} (Alt+click its keyframe icon to take the expression off).");
}

/// Copy Expression Only (`link` false) or Copy with Property Link, of these
/// properties of layer `li`.
pub fn copy(s: &mut State, li: usize, properties: &[usize], link: bool) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let kept: Vec<usize> = properties.iter().copied().filter(|&p| l.at(p).is_some()).collect();
    let Some(&first) = kept.first() else { return };
    let mut name = property_name(l, first);
    if kept.len() > 1 && name.ends_with(" X") {
        name.truncate(name.len() - 2);
    }
    let texts = if link { link_texts(l, &kept) } else { kept.iter().map(|&p| text_of(l, p)).collect() };
    if texts.iter().all(String::is_empty) {
        s.status = if link { format!("No expression can read {name}.") } else { format!("{name} has no expression to copy.") };
        return;
    }
    let properties = kept
        .iter()
        .map(|&p| if p < PROPERTY_COUNT { (Some(p), None) } else { (None, l.extra_curve_ids.get(p - PROPERTY_COUNT).cloned()) })
        .collect();
    let layer = l.name.to_string();
    s.status = if link { format!("Copied a link to {layer}'s {name}: paste it onto the property that should follow it.") } else { format!("Copied {layer}'s expression.") };
    // The newest copy is what Paste puts down.
    s.value_clipboard = None;
    s.clipboard.clear();
    s.key_clipboard = edit::KeyClipboard::default();
    s.expression_clipboard = Some(Copied { name, texts, properties });
    s.copied_here();
    s.mask_clipboard.clear();
    s.effect_clipboard.clear();
}

/// Edit > Copy Expression Only / Copy with Property Link, of the picked
/// keys' property.
pub fn copy_picked(s: &mut State, link: bool) {
    let Some(&(li, p, _)) = s.keys.iter().next() else {
        s.status = "Pick a key of the property first (or right-click its name): its expression is what is copied.".into();
        return;
    };
    let rows = s.scene.layers.get(li).map(|l| crate::keyassist::paired(l, p)).unwrap_or_default();
    copy(s, li, &rows, link);
}

/// Paste of copied expressions: onto the given properties, else the copied
/// ones of every picked layer.
pub fn paste(s: &mut State, onto: Option<(usize, Vec<usize>)>) {
    let Some(copied) = s.expression_clipboard.clone() else { return };
    let count = copied.texts.len();
    let targets: Vec<(usize, Vec<(usize, String)>)> = match onto {
        Some((li, properties)) => {
            let pairs = properties.iter().enumerate().filter(|(i, _)| count == 1 || *i < count).map(|(i, &p)| (p, copied.texts[if count == 1 { 0 } else { i }].clone())).collect();
            vec![(li, pairs)]
        }
        None => s
            .targets()
            .into_iter()
            .map(|li| {
                let l = &s.scene.layers[li];
                let pairs = copied
                    .properties
                    .iter()
                    .zip(&copied.texts)
                    .filter_map(|((fixed, extra), text)| {
                        let p = match (fixed, extra) {
                            (Some(p), _) => *p,
                            (None, Some(id)) => PROPERTY_COUNT + l.extra_curve_ids.iter().position(|e| e == id)?,
                            _ => return None,
                        };
                        let depth = [slot::POSITION_Z, slot::SCALE_Z, slot::ANCHOR_Z, slot::ROTATION_X, slot::ROTATION_Y].contains(&p);
                        (l.three_d || !depth).then(|| (p, text.clone()))
                    })
                    .collect();
                (li, pairs)
            })
            .collect(),
    };
    // Never nothing, nor a link back onto the very property it reads.
    let mut made = 0;
    let mut next = s.scene.clone();
    for (li, pairs) in targets {
        for (p, text) in pairs {
            if text.is_empty() || link_texts(&next.layers[li], &[p])[0] == text {
                continue;
            }
            edit::set_expression(&mut next, li, p, &text);
            made += 1;
        }
    }
    if made == 0 {
        s.status = format!("Select the layers (or right-click a property) to paste {}'s expression onto.", copied.name);
        return;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.mark();
    s.status = format!("Pasted the expression onto {made} propert{}.", if made == 1 { "y" } else { "ies" });
}

/// Layer > Add Expression: the dialog for the picked key's property.
pub fn add(s: &mut State) {
    let Some(&(li, p, _)) = s.keys.iter().next() else {
        s.status = "Add Expression: right-click a property's name in the timeline, or pick one of its keys first.".into();
        return;
    };
    s.chosen = Some(li);
    let properties = s.scene.layers.get(li).map(|l| crate::keyassist::paired(l, p)).unwrap_or_default();
    // Written in its row, as After Effects writes one; the dialog where the
    // row is not to be seen.
    if !crate::exprfield::start(s, li, &properties) {
        open(s, li, properties);
    }
}

/// The expression being written (editExpression's dialog).
pub struct Editing {
    layer: Wtf8,
    properties: Vec<usize>,
    /// The curves it is put on instead, with their plain values: made as it is
    /// applied, for a parameter that has none yet.
    curves: Vec<(Wtf8, f64)>,
    /// What the expression is of: "Position", "Rotation", an effect's value.
    name: String,
    text: String,
    enabled: bool,
    /// It had an expression when the dialog opened: Remove takes it away.
    existing: bool,
    /// Just opened: the field takes the keys, its text all selected.
    fresh: bool,
}

/// The Insert menu's ways of writing one.
pub(crate) const IDIOMS: [(&str, &str); 26] = [
    ("Wiggle", "wiggle(2, 30)"),
    ("Loop the keyframes", "loopOut(\"cycle\")"),
    ("Ping-pong the keyframes", "loopOut(\"pingpong\")"),
    ("Loop the last second of keys", "loopOutDuration(\"cycle\", 1)"),
    ("Keep turning", "value + time * 90"),
    ("Bounce", "value + Math.abs(Math.sin(time * 4)) * -60"),
    ("Map time onto a range", "linear(time, 0, 2, 0, 100)"),
    ("Ease onto a range", "ease(time, 0, 2, 0, 100)"),
    ("Follow another layer", "thisComp.layer(\"Layer Name\").transform.position"),
    ("Follow, half a second late", "thisComp.layer(\"Layer Name\").transform.position.valueAtTime(time - 0.5)"),
    ("Random per layer, fixed", "seedRandom(index, true);\nrandom(0, 100)"),
    ("Stagger by layer order", "value + index * 10"),
    ("Step at 12 frames a second", "posterizeTime(12);\nwiggle(3, 20)"),
    ("Lean with the motion", "var v = transform.position.velocityAtTime(time);\nclamp(v[0] / 20, -30, 30)"),
    ("A text layer's width, and room", "thisComp.layer('Layer Name').sourceRectAtTime().width + 40"),
    ("Overshoot after each key", "var n = 0;\nif (numKeys > 0) {\n  n = nearestKey(time).index;\n  if (key(n).time > time) n = n - 1;\n}\nvar t = n > 0 ? time - key(n).time : 0;\nif (n > 0 && t < 1) {\n  var v = velocityAtTime(key(n).time - thisComp.frameDuration / 10);\n  value + v * 0.05 * Math.sin(4 * t * 2 * Math.PI) / Math.exp(2 * t);\n} else value"),
    ("Stay on a point of another layer", "thisComp.layer('Layer Name').toComp([0, 0])"),
    ("Ride along a mask", "var l = thisComp.layer('Layer Name');\nl.toComp(l.mask(1).maskPath.pointOnPath(linear(time, 0, 2, 0, 1)))"),
    ("Stand on a mask's first point", "var l = thisComp.layer('Layer Name');\nl.toComp(l.mask(1).maskPath.points()[0])"),
    ("Pop on each of its markers", "var n = 0;\nif (marker.numKeys > 0) {\n  n = marker.nearestKey(time).index;\n  if (marker.key(n).time > time) n = n - 1;\n}\nif (n == 0) value; else value * (1 + 0.3 * Math.exp(-(time - marker.key(n).time) * 8))"),
    ("Pop on the Main's markers", "var m = thisComp.marker;\nvar n = 0;\nif (m.numKeys > 0) {\n  n = m.nearestKey(time).index;\n  if (m.key(n).time > time) n = n - 1;\n}\nif (n == 0) value; else value * (1 + 0.3 * Math.exp(-(time - m.key(n).time) * 8))"),
    ("Face another layer: X Rotation", "lookAt(position, thisComp.layer(\"Layer Name\").position)[0]"),
    ("Face another layer: Y Rotation", "lookAt(position, thisComp.layer(\"Layer Name\").position)[1]"),
    ("Drift back and forth in time", "temporalWiggle(2, 0.15)"),
    ("Stay upright under a turning parent", "thisLayer.hasParent ? value - thisLayer.parent.rotation : value"),
    ("Only while shown", "thisLayer.active ? value : 0"),
];

/// editExpression: the dialog for these properties of layer `li`, one text
/// driving every one of them.
pub fn open(s: &mut State, li: usize, properties: Vec<usize>) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let Some(&first) = properties.first() else { return };
    let Some(p) = l.at(first) else { return };
    let together = match first {
        slot::POSITION_X => "Position",
        slot::SCALE_X => "Scale",
        slot::ANCHOR_X => "Anchor Point",
        _ => "",
    };
    let name = if properties.len() > 1 && !together.is_empty() { together.to_string() } else { crate::timelinerows::property_name(l, first) };
    let existing = !p.expression.is_empty();
    let text = if existing { String::from_utf16_lossy(p.expression.text()) } else { "value".to_string() };
    let enabled = !existing || p.expression_on;
    s.expression_edit = Some(Editing { layer: l.id.clone(), properties, curves: Vec::new(), name, text, enabled, existing, fresh: true });
}

/// [`open`] for a parameter named `name` kept in these extra curves, which it
/// may not have yet: each with its plain value.
pub(crate) fn open_curves(s: &mut State, li: usize, name: &str, curves: Vec<(Wtf8, f64)>) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let there: Vec<usize> = curves.iter().filter_map(|(id, _)| l.find_extra(id)).collect();
    if there.len() == curves.len() {
        open(s, li, there);
    } else {
        s.expression_edit = Some(Editing { layer: l.id.clone(), properties: Vec::new(), curves, name: name.to_string(), text: "value".into(), enabled: true, existing: false, fresh: true });
    }
    if let Some(d) = &mut s.expression_edit {
        d.name = name.to_string();
    }
}

impl Editing {
    /// The properties it is written for, the curves it needs made on `l`.
    fn on(&self, l: &mut wavy_core::project::Layer) -> Vec<usize> {
        if self.curves.is_empty() {
            self.properties.clone()
        } else {
            self.curves.iter().map(|(id, v)| l.add_extra(id, *v)).collect()
        }
    }

    /// How many parts one text drives.
    fn parts(&self) -> usize {
        self.properties.len().max(self.curves.len())
    }
}

/// The text put on what it is written for, if that changes anything: one step.
fn apply(s: &mut State, li: usize, d: &Editing) {
    let same = |p: &usize| s.scene.layers[li].at(*p).is_none_or(|c| String::from_utf16_lossy(c.expression.text()) == d.text && c.expression_on == d.enabled);
    if d.curves.is_empty() && d.properties.iter().all(same) {
        return;
    }
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        for p in d.on(l) {
            if let Some(curve) = l.at_mut(p) {
                edit::set_expression_text(curve, &d.text);
                curve.expression_on = d.enabled;
            }
        }
    });
}

/// The dialog open given `text` and applied.
#[cfg(test)]
pub(crate) fn apply_for_tests(s: &mut State, text: &str) {
    let mut d = s.expression_edit.take().expect("the dialog");
    d.text = text.into();
    let li = s.scene.layers.iter().position(|l| l.id == d.layer).expect("its layer");
    apply(s, li, &d);
}

/// What the text works out to at the playhead: whether it reads at all, the
/// line said of it and its colour.
fn checked(s: &State, li: usize, d: &Editing) -> (bool, String, u32) {
    let units: Vec<u16> = d.text.encode_utf16().collect();
    match wavy_core::expr::compile(&units) {
        Err(why) => return (false, String::from_utf16_lossy(&why), 0xFF6B81),
        Ok(program) if program.statements.is_empty() => return (false, String::new(), 0xFF6B81),
        Ok(_) => {}
    }
    let mut probe = s.scene.clone();
    let layer = Arc::make_mut(&mut probe.layers[li]);
    let properties = d.on(layer);
    for &p in &properties {
        if let Some(curve) = layer.at_mut(p) {
            edit::set_expression_text(curve, &d.text);
        }
    }
    let t = probe.frame - probe.layers[li].start;
    let frames = Frames::new(&probe);
    let mut why = None;
    let parts: Vec<String> = properties
        .iter()
        .map(|&p| {
            why = why.take().or_else(|| frames.expression_failure(li, p, t));
            let v = frames.value(li, p as i32, t);
            format!("{:.2}", if edit::shown_as_percent(p) { v * 100.0 } else { v })
        })
        .collect();
    let parts = parts.join(", ");
    match why {
        None => (true, format!("At the playhead: {parts}"), 0x40FFD0),
        Some(why) => (true, format!("{why} -- the property keeps its own value ({parts})"), 0xFFB454),
    }
}

/// `snippet` put where the cursor is, over what is selected.
pub(crate) fn insert(ctx: &egui::Context, field: egui::Id, text: &mut String, snippet: &str) {
    let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
    let count = text.chars().count();
    let (from, to) = state.cursor.char_range().map_or((count, count), |r| {
        let (a, b) = (usize::from(r.primary.index), usize::from(r.secondary.index));
        (a.min(b).min(count), a.max(b).min(count))
    });
    let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
    let (a, b) = (byte(from), byte(to));
    text.replace_range(a..b, snippet);
    let after = egui::text::CCursor::new(from + snippet.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(after)));
    egui::TextEdit::store_state(ctx, field, state);
}

/// Every frame: the expression dialog, if one is open.
pub fn window(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.expression_edit.take() else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == d.layer) else { return };
    let title = format!("Expression: {} > {}", s.scene.layers[li].name, d.name);
    let field = egui::Id::unique(("expression field", d.layer.to_string(), d.name.clone(), d.properties.clone()));
    let (reads, said, ink) = checked(s, li, &d);
    let mut open = true;
    // Apply (true) or Remove (false), once a button says so.
    let mut answer = None;
    let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Window::new(title)
        .id(egui::Id::unique("expression dialog"))
        .collapsible(false)
        .resizable(false)
        .fixed_size([596.0, 322.0])
        .open(&mut open)
        .show_modal(ctx, |ui| {
            let hint = "Written like an After Effects expression. value is the property's own value, time is in seconds, Scale and Opacity are in percent.";
            let several = if d.parts() > 1 { " One text drives every part: an array such as [x, y] gives each part its own share." } else { "" };
            ui.label(egui::RichText::new(format!("{hint}{several}")).size(12.0));
            // The text takes what the two lines under it leave.
            let room = (ui.available_height() - 62.0).max(40.0);
            let shown = egui::ScrollArea::vertical().id_salt("expression text").max_height(room).min_scrolled_height(room).auto_shrink(false).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut d.text)
                        .id(field)
                        .font(egui::FontId::new(14.5, egui::FontFamily::Name("consolas".into())))
                        .desired_width(f32::INFINITY)
                        .min_size(egui::Vec2::new(0.0, room))
                        .lock_focus(true),
                )
            });
            crate::touch::several_lines(&shown.inner);
            if d.fresh {
                d.fresh = false;
                shown.inner.request_focus();
                let mut state = egui::TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::default(), egui::text::CCursor::new(d.text.chars().count()))));
                egui::TextEdit::store_state(ui.ctx(), field, state);
            }
            ui.add(egui::Label::new(egui::RichText::new(&said).size(12.0).color(theme::hex(ink))).wrap());
            ui.add_space((ui.available_height() - 24.0).max(0.0));
            ui.horizontal(|ui| {
                ui.menu_button("Insert", |ui| {
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (name, snippet) in IDIOMS {
                            if ui.button(name).clicked() {
                                insert(ui.ctx(), field, &mut d.text, snippet);
                                shown.inner.request_focus();
                                ui.close();
                            }
                        }
                    });
                });
                ui.checkbox(&mut d.enabled, "Enabled");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(reads, egui::Button::new("Apply")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if ui.add_enabled(d.existing, egui::Button::new("Remove")).clicked() {
                        answer = Some(false);
                    }
                });
            });
        });
    match answer {
        Some(true) => apply(s, li, &d),
        Some(false) => s.change(|scene| {
            for &p in &d.properties {
                edit::set_expression(scene, li, p, "");
            }
        }),
        None if open && !cancel => s.expression_edit = Some(d),
        None => {}
    }
}

/// Animation > Keyframe Assistant > Convert Expression to Keyframes: a key on
/// every frame, the expression kept switched off.
pub fn convert_to_keys(s: &mut State) {
    let from_keys: BTreeSet<(usize, usize)> = s.keys.iter().map(|&(li, p, _)| (li, p)).collect();
    let has = |li: usize, p: usize| s.scene.layers.get(li).and_then(|l| l.at(p)).is_some_and(|c| c.has_expression());
    let mut targets: Vec<(usize, usize)> = from_keys.into_iter().filter(|&(li, p)| has(li, p)).collect();
    if targets.is_empty() {
        for li in s.targets() {
            let l = &s.scene.layers[li];
            let count = PROPERTY_COUNT + l.extra_curves.len();
            targets.extend((0..count).filter(|&p| has(li, p)).map(|p| (li, p)));
        }
    }
    if targets.is_empty() {
        s.status = "Select a layer, or a property, that has an expression switched on.".into();
        return;
    }
    // Every value first, from the expressions as they are.
    let sampled: Vec<Vec<f64>> = {
        let frames = Frames::new(&s.scene);
        targets
            .iter()
            .map(|&(li, p)| {
                let n = (s.scene.layers[li].duration.ceil() as usize).max(1);
                (0..n).map(|f| frames.value(li, p as i32, f as f64)).collect()
            })
            .collect()
    };
    s.history.checkpoint(&s.scene);
    for (&(li, p), values) in targets.iter().zip(&sampled) {
        let Some(c) = Arc::make_mut(&mut s.scene.layers[li]).at_mut(p) else { continue };
        c.keys = wavy_core::project::KeyList::from_keys(&values.iter().enumerate().map(|(f, &value)| Key { frame: f as f64, value, ..Key::default() }).collect::<Vec<_>>());
        c.expression_on = false;
    }
    s.keys.clear();
    s.mark();
    let n = targets.len();
    s.status = format!("Converted {n} expression{} to keyframes, one on every frame; each expression is kept, switched off.", plural(n));
}

/// Animation > Reveal Expression Errors: the expressions that fail found (text
/// that does not read, or an answer that fails at the playhead or somewhere in
/// the Play Range), their layers selected and opened onto their properties, and
/// the playhead taken to the first failure when none fails where it stands.
/// What is shown changes, not the project: no undo step. How many fail.
pub fn reveal_errors(s: &mut State) -> usize {
    let troubles = wavy_core::expressionerrors::troubles(&s.scene, wavy_core::expressionerrors::FRAME_BUDGET);
    // What an earlier look showed goes, whatever this one finds.
    s.failing_expressions.clear();
    for i in 0..s.scene.layers.len() {
        if s.scene.layers[i].transform_filter == -5 {
            Arc::make_mut(&mut s.scene.layers[i]).transform_filter = -1;
        }
    }
    if troubles.is_empty() {
        s.status = format!("Every expression works, at the playhead and from frame {} to {}.", s.scene.play_first(), s.scene.play_last());
        return 0;
    }
    let stood = s.scene.frame.round();
    let mut layers: BTreeSet<usize> = BTreeSet::new();
    let mut at_playhead = false;
    let mut earliest = troubles[0].frame;
    for t in &troubles {
        s.failing_expressions.insert((s.scene.layers[t.layer].id.clone(), t.property));
        layers.insert(t.layer);
        at_playhead = at_playhead || (t.frame - stood).abs() < 0.5;
        earliest = earliest.min(t.frame);
    }
    for &i in &layers {
        crate::timeline::show_only(s, i, &[-5]);
    }
    let first = &troubles[0];
    s.chosen = Some(first.layer);
    s.picked = layers;
    if !at_playhead {
        s.playing = None;
        s.scene.frame = earliest;
        s.drawn = None;
    }
    let l = &s.scene.layers[first.layer];
    let place = format!("{} > {}", l.name, first.property.map_or_else(|| "Source Text".to_string(), |q| crate::timeline::property_label(s, first.layer, q)));
    let why = first.why.trim_end_matches('.');
    let when = if (first.frame - stood).abs() < 0.5 { String::new() } else { format!(" (from frame {})", first.frame.round()) };
    s.status = format!("{} expression{} fail{}. {place}: {why}{when}.", troubles.len(), plural(troubles.len()), if troubles.len() == 1 { "s" } else { "" });
    troubles.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_copied_and_baked() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        Arc::make_mut(&mut s.scene.layers[0]).name = "Lead".into();
        Arc::make_mut(&mut s.scene.layers[0]).p[slot::ROTATION].base = 33.0;
        Arc::make_mut(&mut s.scene.layers[1]).name = "Follower".into();
        copy(&mut s, 0, &[slot::ROTATION], true);
        paste(&mut s, Some((1, vec![slot::ROTATION])));
        assert_eq!(text_of(&s.scene.layers[1], slot::ROTATION), "thisComp.layer(\"Lead\").transform.rotation");
        assert_eq!(Frames::new(&s.scene).value(1, slot::ROTATION as i32, 0.0), 33.0);
        // Not onto the property it reads.
        paste(&mut s, Some((0, vec![slot::ROTATION])));
        assert!(text_of(&s.scene.layers[0], slot::ROTATION).is_empty());
        s.chosen = Some(1);
        s.keys.clear();
        convert_to_keys(&mut s);
        let c = &s.scene.layers[1].p[slot::ROTATION];
        assert!(!c.has_expression());
        assert_eq!(c.keys.keys().len(), s.scene.layers[1].duration.ceil() as usize);
        assert_eq!(c.keys.keys()[5].value, 33.0);
    }

    #[test]
    fn failing_expressions_are_revealed_with_their_first_failure_said() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "shape", &Wtf8::new());
        edit::add_layer(&mut s.scene, "shape", &Wtf8::new());
        Arc::make_mut(&mut s.scene.layers[0]).name = "Top".into();
        assert_eq!(reveal_errors(&mut s), 0);
        assert!(s.status.starts_with("Every expression works, at the playhead and from frame 0 to "), "{}", s.status);
        edit::set_expression_text(&mut Arc::make_mut(&mut s.scene.layers[0]).p[slot::ROTATION], "thisComp.layer(\"Gone\").transform.rotation");
        let undo = s.history.steps().0;
        assert_eq!(reveal_errors(&mut s), 1);
        assert!(s.status.starts_with("1 expression fails. Top > Rotation: "), "{}", s.status);
        assert_eq!((s.chosen, s.scene.layers[0].expanded), (Some(0), true));
        assert_eq!(s.history.steps().0, undo, "what is shown changes, not the project");
    }
}
