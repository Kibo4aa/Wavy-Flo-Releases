//! Expression Controls in Effect Setting (main.cpp's expressionGroup): values a
//! layer carries for expressions to read -- effect("Name")("Slider") -- each a
//! line of its own: Slider and Angle a number, Checkbox a switch, Point and 3D
//! Point their numbers and a pick in the viewer, Color a swatch, Layer a choice
//! of layer, Dropdown Menu a choice of its items. All but Layer have a
//! keyframe icon (once animated, a change is a key at the playhead); a line's menu
//! renames it, copies how an expression reads it, or takes it away. "+ Add
//! Control" adds another, as the Effects list does.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use wavy_core::edit::{self, ExpressionControl, EXPRESSION_CONTROL_KINDS};
use wavy_core::keys::{Ease, KIND_HOLD};
use wavy_core::project::frame::Frames;
use wavy_core::project::Wtf8;

use crate::app::State;
use crate::keying;
use crate::params::buttons::PickButton;
use crate::params::{self, rows, Num};
use crate::theme;

/// The curve a control's part is kept in, on the layer.
fn curve_of(s: &State, li: usize, uid: &Wtf8, part: &str) -> Option<usize> {
    s.scene.layers[li].find_extra(&edit::expression_control_curve(uid, part))
}

/// A part's value at the playhead.
fn value_of(s: &State, li: usize, uid: &Wtf8, part: &str) -> f64 {
    let Some(c) = curve_of(s, li, uid, part) else { return 0.0 };
    let t = s.scene.frame - s.scene.layers[li].start;
    Frames::new(&s.scene).value(li, c as i32, t)
}

/// Values written as the timeline writes them: a key at the playhead once the
/// control is animated, its value otherwise. (The step to undo is the
/// caller's.)
fn write(s: &mut State, li: usize, uid: &Wtf8, values: &[(&str, f64)]) {
    let t = s.scene.frame - s.scene.layers[li].start;
    let curves: Vec<(usize, f64)> = values.iter().filter_map(|(part, v)| curve_of(s, li, uid, part).map(|c| (c, *v))).collect();
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    for (c, v) in curves {
        if let Some(p) = l.at_mut(c) {
            if p.keys.keys().is_empty() {
                p.base = v;
            } else {
                p.keys.edit(|list| wavy_core::keys::set(list, t, v));
            }
        }
    }
    s.mark();
}

/// A Dropdown Menu's keys each hold until the next.
fn hold_keys(s: &mut State, li: usize, uid: &Wtf8, part: &str) {
    let Some(c) = curve_of(s, li, uid, part) else { return };
    let Some(p) = Arc::make_mut(&mut s.scene.layers[li]).at_mut(c) else { return };
    if p.keys.keys().is_empty() {
        return;
    }
    p.keys.edit(|list| {
        for k in list.keys_mut() {
            k.ease = Ease { kind: KIND_HOLD, name: 0 };
        }
    });
}

/// "+ Add Control", and the Effects list: a control of this kind.
pub fn add(s: &mut State, li: usize, kind: &str) {
    add_to(s, &[li], kind);
}

/// [`add`] to each of the layers `onto`, one step.
pub fn add_to(s: &mut State, onto: &[usize], kind: &str) {
    let onto: Vec<usize> = onto.iter().copied().filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.is_structure())).collect();
    let Some(&li) = onto.last() else {
        s.status = "A Layer Struktur draws nothing to put an effect on: select a layer inside it.".into();
        return;
    };
    let label = edit::expression_control_label(kind);
    let uid = s.change(|scene| {
        let mut made = Wtf8::new();
        for &i in &onto {
            let l = Arc::make_mut(&mut scene.layers[i]);
            l.effects_expanded = true;
            made = edit::add_expression_control(l, kind, label);
        }
        made
    });
    let made = edit::expression_controls(&s.scene.layers[li]).into_iter().find(|c| c.uid == uid).map_or(label.to_string(), |c| c.name.to_string());
    s.status = format!(
        "{made} added to {} -- read it with effect(\"{made}\")(\"{}\"); right-click it to rename it",
        if onto.len() > 1 { format!("{} layers", onto.len()) } else { s.scene.layers[li].name.to_string() },
        edit::expression_control_value_name(kind)
    );
}

/// The group's lines (effectsetting.rs), and "+ Add Control" under them.
pub(crate) fn body(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let controls = edit::expression_controls(&s.scene.layers[li]);
    // A point's numbers and its pick button need more room than one value.
    let reserve = controls.iter().map(|c| match c.kind.to_str().as_ref() {
        "point" => 130.0,
        "point3d" => 180.0,
        _ => 0.0,
    });
    let reserve = reserve.fold(0.0_f32, f32::max);
    for c in controls {
        ui.push_id(("expression control", c.uid.to_string()), |ui| {
            let top = ui.cursor().top();
            rows::reserving(ui, reserve, |ui| line(ui, s, li, &c));
            let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
            rows::right_menu(ui, row, "control", |ui| menu(ui, s, li, &c));
        });
    }
    add_button(ui, s, li);
}

/// How an expression reads the control.
fn reference(c: &ExpressionControl) -> String {
    format!("effect(\"{}\")(\"{}\")", c.name, edit::expression_control_value_name(&c.kind.to_str()))
}

/// One control's line: its keyframe icon (a Layer control has none), name, value.
fn line(ui: &mut egui::Ui, s: &mut State, li: usize, c: &ExpressionControl) {
    let kind = c.kind.to_string();
    let parts = edit::expression_control_parts(&kind);
    let name = c.name.to_string();
    let help = format!("{} -- right-click to rename or remove", reference(c));
    let tip = format!("Animate {name}. With this on, moving the control sets a keyframe at the playhead.");
    let curves: Vec<usize> = parts.iter().filter_map(|part| curve_of(s, li, &c.uid, part)).collect();
    let key = (!parts.is_empty()).then(|| keying::of_properties(&s.scene.layers[li], &curves, &tip));
    let (at, press) = rows::line(ui, 0, &name, &help, key);
    keying::press_properties(s, li, press, &curves);
    let salt = c.uid.to_string();
    let salt = salt.as_str();
    match kind.as_str() {
        "slider" | "angle" => {
            let mut v = value_of(s, li, &c.uid, parts[0]);
            let spec = Num::new(-1e6, 1e6).decimals(2);
            let spec = if kind == "angle" { spec.step(1.0).angle() } else { spec.step(0.1) };
            let edit = rows::value(ui, at, salt, |ui| params::number(ui, ("control", salt), &mut v, &spec));
            params::apply(s, edit, |s| write(s, li, &c.uid, &[(parts[0], v)]));
        }
        "checkbox" => {
            let mut checked = value_of(s, li, &c.uid, parts[0]) >= 0.5;
            let edit = rows::value(ui, at, salt, |ui| params::check(ui, &mut checked, ""));
            params::apply(s, edit, |s| write(s, li, &c.uid, &[(parts[0], f64::from(u8::from(checked)))]));
        }
        "point" | "point3d" => {
            let was: Vec<f64> = parts.iter().map(|part| value_of(s, li, &c.uid, part)).collect();
            let mut point = was.clone();
            let what = format!("control/{}", c.uid);
            let picking = s.picking.as_ref().is_some_and(|(w, _)| *w == what);
            let spec = Num::new(-1e6, 1e6).decimals(1);
            let button = PickButton { on: picking, mark: "+", help: "Pick the point in the composition view" };
            let done = rows::value(ui, at, salt, |ui| params::point(ui, ("control", salt), &mut point, &spec, Some(button)));
            params::apply(s, done.edit, |s| {
                // X and Y are written together, a 3D Point's depth alone.
                if point[..2] != was[..2] {
                    write(s, li, &c.uid, &[("X", point[0]), ("Y", point[1])]);
                }
                if point.len() > 2 && point[2] != was[2] {
                    write(s, li, &c.uid, &[("Z", point[2])]);
                }
            });
            if done.pick {
                pick(s, li, c, what, picking);
            }
        }
        "color" => {
            let mut rgba = [0.0f32; 4];
            for (k, part) in parts.iter().enumerate().take(4) {
                rgba[k] = value_of(s, li, &c.uid, part).clamp(0.0, 1.0) as f32;
            }
            let [r, g, b, a] = rgba.map(|v| (v * 255.0).round() as u8);
            let shown = format!("#{a:02x}{r:02x}{g:02x}{b:02x}");
            let edit = rows::value(ui, at, salt, |ui| params::swatch(ui, ("control", salt), &mut rgba, &shown, (&c.name.to_string(), true)));
            params::apply(s, edit, |s| {
                let [r, g, b, a] = rgba.map(f64::from);
                write(s, li, &c.uid, &[("R", r), ("G", g), ("B", b), ("A", a)]);
            });
        }
        "menu" => {
            let items: Vec<String> = c.items.iter().map(Wtf8::to_string).collect();
            let was = edit::expression_menu_choice(value_of(s, li, &c.uid, parts[0]), items.len()) - 1;
            let mut picked = was;
            let edit = rows::choice(ui, at, salt, &mut picked, &items, "");
            params::apply(s, edit, |s| {
                write(s, li, &c.uid, &[(parts[0], (picked + 1) as f64)]);
                hold_keys(s, li, &c.uid, parts[0]);
            });
        }
        "layer" => {
            let others: Vec<(Wtf8, String)> = s.scene.layers.iter().enumerate().map(|(i, l)| (l.id.clone(), format!("{}. {}", i + 1, l.name))).collect();
            let names: Vec<&str> = std::iter::once("None").chain(others.iter().map(|(_, n)| n.as_str())).collect();
            let mut picked = others.iter().position(|(id, _)| *id == c.layer).map_or(0, |k| k + 1);
            let edit = rows::layer_choice(ui, at, salt, &mut picked, &names);
            params::apply(s, edit, |s| {
                let id = picked.checked_sub(1).and_then(|k| others.get(k)).map_or_else(Wtf8::new, |(id, _)| id.clone());
                edit::set_expression_control_layer(Arc::make_mut(&mut s.scene.layers[li]), &c.uid, &id);
            });
        }
        _ => {}
    }
}

/// A point picked next in the viewer, in the Main's pixels.
fn pick(s: &mut State, li: usize, c: &ExpressionControl, what: String, picking: bool) {
    if picking {
        s.picking = None;
        return;
    }
    let (uid, layer, name) = (c.uid.clone(), s.scene.layers[li].id.clone(), c.name.to_string());
    s.picking = Some((
        what,
        Box::new(move |s: &mut State, at: (f64, f64)| {
            let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else { return };
            s.history.checkpoint(&s.scene);
            write(s, li, &uid, &[("X", at.0), ("Y", at.1)]);
            s.status = format!("{name} placed at {:.1}, {:.1}.", at.0, at.1);
        }),
    ));
    s.status = format!("Click in the viewer to place {}. Esc cancels.", c.name);
}

/// A control's menu: rename it, change a Dropdown Menu's choices, copy how an
/// expression reads it, or take it away.
fn menu(ui: &mut egui::Ui, s: &mut State, li: usize, c: &ExpressionControl) {
    if ui.button("Rename Control...").clicked() {
        ui.close();
        if let Some(next) = wavy_script::dialogs::prompt("Name (as effect(\"...\") reads it):", &c.name.to_string(), "Rename Control") {
            let next = next.trim().to_string();
            if !next.is_empty() && next != c.name.to_string() {
                s.change(|scene| {
                    edit::rename_expression_control(Arc::make_mut(&mut scene.layers[li]), &c.uid, &next);
                });
            }
        }
    }
    if c.kind == "menu" && ui.button("Edit Choices...").clicked() {
        ui.close();
        let text = c.items.iter().map(Wtf8::to_string).collect::<Vec<_>>().join("\n");
        s.control_choices = Some(Choices { layer: s.scene.layers[li].id.clone(), uid: c.uid.clone(), name: c.name.to_string(), text, fresh: true });
    }
    if ui.button("Copy Expression Reference").clicked() {
        let reference = reference(c);
        ui.ctx().copy_text(reference.clone());
        s.status = format!("Copied {reference}");
        ui.close();
    }
    ui.separator();
    if ui.button("Remove Control").clicked() {
        s.change(|scene| {
            edit::remove_expression_control(Arc::make_mut(&mut scene.layers[li]), &c.uid);
        });
        ui.close();
    }
}

/// "+ Add Control": another, of any kind.
fn add_button(ui: &mut egui::Ui, s: &mut State, li: usize) {
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add_space(26.0);
        let visuals = ui.visuals_mut();
        for (widget, ink) in [(&mut visuals.widgets.inactive, 0x7FB4FF), (&mut visuals.widgets.hovered, 0xB9D6FF), (&mut visuals.widgets.active, 0xB9D6FF), (&mut visuals.widgets.open, 0xB9D6FF)] {
            widget.fg_stroke.color = theme::hex(ink);
            widget.weak_bg_fill = theme::hex(0x2A2A2A);
            widget.bg_stroke = egui::Stroke::NONE;
            widget.corner_radius = 3.into();
            widget.expansion = 0.0;
        }
        ui.spacing_mut().button_padding = egui::vec2(7.0, 1.0);
        ui.spacing_mut().interact_size.y = 20.0;
        ui.menu_button(RichText::new("+ Add Control").size(11.0), |ui| {
            ui.reset_style();
            for kind in EXPRESSION_CONTROL_KINDS {
                if ui.button(edit::expression_control_label(kind)).clicked() {
                    add(s, li, kind);
                    ui.close();
                }
            }
        });
    });
    ui.add_space(4.0);
}

/// A Dropdown Menu's choices being asked for, one a line.
pub struct Choices {
    layer: Wtf8,
    uid: Wtf8,
    name: String,
    text: String,
    fresh: bool,
}

/// The "Edit Choices" question (askMenuChoices), when one is asked.
pub fn window(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.control_choices.take() else { return };
    let mut answer = None;
    let mut open = true;
    egui::Window::new("Edit Choices").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label(format!("The choices of {}, one a line, the first numbered 1:", d.name));
        let field = egui::ScrollArea::vertical()
            .max_height(170.0)
            .show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut d.text).desired_width(300.0).min_size(egui::vec2(300.0, 170.0))))
            .inner;
        if d.fresh {
            d.fresh = false;
            field.request_focus();
        }
        crate::modal::keep_enter(ui, &field);
        answer = crate::modal::ok_cancel(ui, "OK");
    });
    if !open {
        answer = answer.or(Some(false));
    }
    match answer {
        Some(true) => {
            let Some(li) = s.scene.layers.iter().position(|l| l.id == d.layer) else { return };
            let items: Vec<&str> = d.text.split('\n').collect();
            let next = edit::expression_menu_choices(&items);
            let now = edit::expression_controls(&s.scene.layers[li]).into_iter().find(|c| c.uid == d.uid).map(|c| c.items);
            if !next.is_empty() && now.is_some_and(|now| now != next) {
                s.change(|scene| {
                    edit::set_expression_control_items(Arc::make_mut(&mut scene.layers[li]), &d.uid, &items);
                });
            }
        }
        Some(false) => {}
        None => s.control_choices = Some(d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Controls added by kind, named so no two share a name; a value written
    /// is read back, and a key at the playhead once animated.
    #[test]
    fn controls_added_and_written() {
        let mut s = State::for_tests();
        let li = edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a layer");
        add(&mut s, li, "slider");
        add(&mut s, li, "slider");
        add(&mut s, li, "color");
        let controls = edit::expression_controls(&s.scene.layers[li]);
        let names: Vec<String> = controls.iter().map(|c| c.name.to_string()).collect();
        assert_eq!(names, ["Slider Control", "Slider Control 2", "Color Control"]);
        let slider = controls[0].clone();
        write(&mut s, li, &slider.uid, &[("Slider", 42.0)]);
        assert_eq!(value_of(&s, li, &slider.uid, "Slider"), 42.0);
        let colour = controls[2].clone();
        assert_eq!((value_of(&s, li, &colour.uid, "R"), value_of(&s, li, &colour.uid, "A")), (1.0, 1.0));
        // Animated: a write is a key at the playhead.
        let c = curve_of(&s, li, &slider.uid, "Slider").expect("its curve");
        Arc::make_mut(&mut s.scene.layers[li]).at_mut(c).expect("a curve").keys.edit(|list| wavy_core::keys::set(list, 0.0, 1.0));
        s.scene.frame = 10.0;
        write(&mut s, li, &slider.uid, &[("Slider", 7.0)]);
        assert_eq!(s.scene.layers[li].at(c).expect("a curve").keys.keys().len(), 2);
    }

    /// A Dropdown Menu starts on the first of three; its choices changed, the
    /// value and keys stay among them, and its keys hold.
    #[test]
    fn a_dropdown_menu_keeps_among_its_choices() {
        let mut s = State::for_tests();
        let li = edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a layer");
        add(&mut s, li, "menu");
        add(&mut s, li, "point3d");
        let controls = edit::expression_controls(&s.scene.layers[li]);
        let menu = controls[0].clone();
        assert_eq!(menu.items.len(), 3);
        assert_eq!(value_of(&s, li, &menu.uid, "Menu"), 1.0);
        assert_eq!(edit::expression_control_parts("point3d"), ["X", "Y", "Z"]);
        assert!(curve_of(&s, li, &controls[1].uid, "Z").is_some());
        let c = curve_of(&s, li, &menu.uid, "Menu").expect("its curve");
        Arc::make_mut(&mut s.scene.layers[li]).at_mut(c).expect("a curve").keys.edit(|list| wavy_core::keys::set(list, 0.0, 3.0));
        hold_keys(&mut s, li, &menu.uid, "Menu");
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        assert!(!edit::set_expression_control_items(l, &menu.uid, &[""]));
        assert!(edit::set_expression_control_items(l, &menu.uid, &[" Calm ", "", "Wild"]));
        assert!(!edit::set_expression_control_items(l, &menu.uid, &["Calm", "Wild"]));
        let keys = l.at(c).expect("a curve").keys.keys();
        assert_eq!((keys[0].value, keys[0].ease.kind), (2.0, KIND_HOLD));
        assert_eq!(edit::expression_controls(l)[0].items, [Wtf8::from("Calm"), Wtf8::from("Wild")]);
    }
}
