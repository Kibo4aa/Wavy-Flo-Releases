//! The Text Animations of a text layer, under their heading in Effect Setting:
//! whether the text is animated at all, then a line for each animation -- its
//! fx switch, number and name, and what it does, in the column of the values.
//! Clicked, a line's animation is the one edited (its settings open beneath it,
//! textfields.rs); dragged, moved; Delete removes it; right-clicked: Rename,
//! Duplicate, Save as Preset, Move Up and Down, Turn Off, Remove. Add Text
//! Animation offers the presets -- the ready-made ones and the person's own,
//! kept for every project -- each shown moving on a word while the pointer is
//! over it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use wavy_core::edit;
use wavy_core::project::{slot, Color, Json, Object, Scene, Wtf8};

use crate::app::State;
use crate::dialogs::Then;
use crate::params::{self, buttons, rows};
use crate::theme::{self, hex};
use crate::touch::small::Held as _;

/// Where the person's own presets are kept (QSettings' textAnimationPresets).
const OWN: &str = "textAnimationPresets";

/// The line that heads an animation.
const HEADING: f32 = 22.0;

/// What a heading carries while it is dragged.
struct Dragged(Wtf8);

/// What the stack keeps between frames.
#[derive(Default)]
pub struct Panel {
    /// The open animation's settings folded away under its heading.
    folded: bool,
    /// The animation being edited, so one brought in from elsewhere opens.
    here: Option<Wtf8>,
    /// Which folds of the settings are open.
    pub(crate) folds: HashMap<&'static str, bool>,
    /// The animation asked for from elsewhere, scrolled to as it is next drawn.
    bring: Option<Wtf8>,
    /// The heading clicked last, which Delete removes: its layer, its uid and
    /// where it is.
    armed: Option<(Wtf8, Wtf8, Rect)>,
    /// The frame that heading was last drawn in.
    seen: u64,
    preview: Option<Preview>,
    renderer: Option<wavy_render::Renderer>,
}

/// A preset playing on a word beside the menu (TextAnimationPreview).
struct Preview {
    /// The preset it plays, as its JSON: another one starts it again.
    key: Vec<u8>,
    name: String,
    scene: Scene,
    length: i32,
    began: Instant,
    texture: Option<TextureHandle>,
    shown: Option<(i32, f32)>,
}

/// The person's own presets.
pub fn own_presets() -> Vec<Object> {
    let Some(bytes) = wavy_script::settings::app_bytes(OWN) else { return Vec::new() };
    let doc = wavy_core::json::parse(&bytes);
    match Json::read(&doc, doc.root()) {
        Json::Array(list) => list
            .into_iter()
            .filter_map(|j| match j {
                Json::Object(o) => Some(o),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn set_own_presets(list: &[Object]) {
    let json = Json::Array(list.iter().cloned().map(Json::Object).collect());
    let mut doc = wavy_core::json::Doc::new();
    let root = json.make(&mut doc);
    wavy_script::settings::set_app_bytes(OWN, &doc.written(root, true));
}

/// What the stack asks for, done once it is drawn.
enum Act {
    Select(Wtf8),
    Fold,
    Rename(Wtf8, String, usize),
    Duplicate(Wtf8),
    SavePreset(Wtf8),
    Order(Vec<Wtf8>),
    /// On or off, and whether it takes a step of its own: the badges swiped
    /// after the first are part of its step.
    Switch(Wtf8, bool, bool),
    Remove(Wtf8),
    Add(Object),
    SaveCurrent,
    DeletePreset(String),
}

/// What the Text Animation's heading folds in Effect Setting: whether the text
/// is animated, and while it is, its animations.
pub fn show(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let mut on = s.scene.layers[li].character_animation.bool_or("enabled", false);
    let help = "Animate the letters one after another.";
    let (at, _) = rows::line(ui, 0, "Enable Animation", help, None);
    let e = rows::value(ui, at, "text animation on", |ui| params::check(ui, &mut on, help));
    params::apply(s, e, |s| {
        Arc::make_mut(&mut s.scene.layers[li]).character_animation.insert("enabled", Json::Bool(on));
    });
    if on {
        stack(ui, s, li);
    } else {
        s.text_anim.bring = None;
    }
}

/// The stack, the open animation's settings, and Add Text Animation.
fn stack(ui: &mut egui::Ui, s: &mut State, li: usize) {
    let l = s.scene.layers[li].clone();
    let here = edit::text_animator_uid(&l.character_animation);
    // Another one brought in to be edited (from the timeline, a menu): it opens.
    if s.text_anim.here.as_ref() != Some(&here) {
        if s.text_anim.here.is_some() {
            s.text_anim.folded = false;
        }
        s.text_anim.here = Some(here.clone());
    }
    let list = edit::text_animator_list(&l, true);
    let order: Vec<Wtf8> = list.iter().map(|(uid, _)| uid.clone()).collect();
    let mut acts: Vec<Act> = Vec::new();
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    for (i, (uid, settings)) in list.iter().enumerate() {
        let current = *uid == here;
        let open = current && !s.text_anim.folded;
        heading(ui, s, li, i, uid, settings, current, open, &order, &mut acts);
        if open {
            crate::textfields::show(ui, s, li);
        }
    }
    add_button(ui, s, &mut acts);
    for act in acts {
        apply(s, li, act);
    }
}

/// An animation's line: the chevron, the fx switch, the number and name, and
/// what it does where the values are. A name too long for its column takes the
/// line's, and what it does is said by the tip alone.
#[allow(clippy::too_many_arguments)]
fn heading(ui: &mut egui::Ui, s: &mut State, li: usize, i: usize, uid: &Wtf8, settings: &Object, current: bool, open: bool, order: &[Wtf8], acts: &mut Vec<Act>) {
    let name = settings.text("name").to_string();
    let off = settings.bool_or("off", false);
    let layer = s.scene.layers[li].id.clone();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEADING), Sense::hover());
    let id = ui.scope_id().with(("text animation heading", li, uid.to_string()));
    let summary = edit::text_animator_summary(settings);
    let response = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
    let response = response.on_hover_text(format!("{summary}\nClick to open. Double-click to rename. Drag to reorder. Press Delete to remove."));
    if s.text_anim.bring.as_ref() == Some(uid) {
        s.text_anim.bring = None;
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    let over = ui.rect_contains_pointer(rect);
    let painter = ui.painter();
    if current || over {
        let fill = if current { theme::two(if over { 0x283345 } else { 0x232B38 }, if over { 0x484848 } else { 0x424242 }) } else { theme::two(0x28282D, 0x3B3B3B) };
        painter.rect_filled(rect, 0.0, fill);
    }
    let foot = rect.bottom() - 0.5;
    painter.line_segment([Pos2::new(rect.left(), foot), Pos2::new(rect.right(), foot)], Stroke::new(1.0, hex(0x141416)));
    let middle = rect.center().y;
    buttons::triangle(painter, Pos2::new(rect.left() + 15.0, middle), open, hex(if over { 0xFFFFFF } else { 0x9AA1B2 }));
    // The name and what it does, dimmed while the animation is off.
    let dim = |c: Color32| if off { c.gamma_multiply(0.45) } else { c };
    let left = rect.left() + 54.0;
    let right = rect.right() - 8.0;
    let words = |text: &str, font: egui::FontId, colour: Color32, room: f32| {
        let mut job = LayoutJob::default();
        job.append(text, 0.0, TextFormat { font_id: font, color: colour, ..Default::default() });
        job.wrap = TextWrapping { max_width: room.max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
        ui.painter().layout_job(job)
    };
    let title = if name.is_empty() { format!("Text Animation {}", i + 1) } else { format!("Text Animation {} \u{B7} {name}", i + 1) };
    let font = if current { theme::bold(11.0) } else { egui::FontId::proportional(11.0) };
    let ink = dim(hex(if current || over { 0xFFFFFF } else { 0xD2D6E0 }));
    let title = words(&title, font, ink, right - left);
    let column = rows::column_of(ui, rect).filter(|x| left + title.size().x + 8.0 <= *x);
    painter.galley(Pos2::new(left, middle - title.size().y / 2.0), title, ink);
    if let Some(x) = column {
        let ink = dim(hex(0x8E94A4));
        let does = words(&summary, egui::FontId::proportional(11.0), ink, right - x);
        painter.galley(Pos2::new(x, middle - does.size().y / 2.0), does, ink);
    }
    // The fx switch, over the heading.
    let at = Rect::from_min_size(Pos2::new(rect.left() + 26.0, (middle - 8.0).round()), Vec2::new(22.0, 16.0));
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(("text animation eye", li, uid.to_string())));
    if let Some(step) = buttons::eye(&mut inside, !off, "text animation", "Show or hide this Text Animation. Hidden, it is left out; the others go on. Hold and drag across other eyes to switch them all the same way.") {
        acts.push(Act::Switch(uid.clone(), off, step));
    }

    // Dragged onto another heading: above or below it, where it is let go.
    response.dnd_set_drag_payload(Dragged(uid.clone()));
    let after = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| p.y >= rect.center().y);
    if response.dnd_hover_payload::<Dragged>().is_some_and(|d| d.0 != *uid) {
        let y = if after { rect.bottom() - 3.0 } else { rect.top() };
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), 3.0)), 0.0, hex(0x2D8CFF));
    }
    if let Some(source) = response.dnd_release_payload::<Dragged>().filter(|d| d.0 != *uid) {
        let mut moved: Vec<Wtf8> = order.iter().filter(|u| **u != source.0).cloned().collect();
        if let Some(at) = moved.iter().position(|u| u == uid) {
            moved.insert(at + usize::from(after), source.0.clone());
            acts.push(Act::Order(moved));
        }
    }

    // Its keys: the heading clicked last has Delete.
    if response.clicked() || response.secondary_clicked() {
        s.text_anim.armed = Some((layer.clone(), uid.clone(), rect));
    }
    if let Some((of, armed, place)) = s.text_anim.armed.as_mut() {
        if *of == layer && armed == uid {
            *place = rect;
            s.text_anim.seen = ui.ctx().cumulative_frame_nr();
        }
    }
    if response.double_clicked() {
        acts.push(Act::Rename(uid.clone(), name.clone(), i + 1));
    } else if response.clicked() {
        acts.push(if current { Act::Fold } else { Act::Select(uid.clone()) });
    }
    response.held_menu(|ui| {
        if ui.button("Rename...").clicked() {
            acts.push(Act::Rename(uid.clone(), name.clone(), i + 1));
        }
        if ui.button("Duplicate").clicked() {
            acts.push(Act::Duplicate(uid.clone()));
        }
        if ui.button("Save as Preset...").clicked() {
            acts.push(Act::SavePreset(uid.clone()));
        }
        ui.separator();
        if ui.add_enabled(i > 0, egui::Button::new("Move Up")).clicked() {
            let mut moved = order.to_vec();
            moved.swap(i, i - 1);
            acts.push(Act::Order(moved));
        }
        if ui.add_enabled(i + 1 < order.len(), egui::Button::new("Move Down")).clicked() {
            let mut moved = order.to_vec();
            moved.swap(i, i + 1);
            acts.push(Act::Order(moved));
        }
        ui.separator();
        if ui.button(if off { "Turn On" } else { "Turn Off" }).clicked() {
            acts.push(Act::Switch(uid.clone(), off, true));
        }
        if ui.button("Remove").clicked() {
            acts.push(Act::Remove(uid.clone()));
        }
    });
}

/// The animation `uid` of layer `li` made the one edited, and Effect Setting
/// brought out where it is.
pub fn edit_in_effect_setting(s: &mut State, li: usize, uid: &Wtf8) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let edited = edit::text_animator_uid(&l.character_animation);
    s.chosen = Some(li);
    if *uid != edited {
        apply(s, li, Act::Select(uid.clone()));
    }
    s.text_anim.bring = Some(uid.clone());
    crate::effectsetting::open_on(s, "Text-Animation");
}

/// A Text Animation's row in the Timeline: what its heading in Effect Setting
/// offers, and Show in Effect Setting.
pub fn row_menu(ui: &mut egui::Ui, s: &mut State, li: usize, uid: &Wtf8) {
    let Some(l) = s.scene.layers.get(li).cloned() else { return };
    let list = edit::text_animator_list(&l, true);
    let order: Vec<Wtf8> = list.iter().map(|(u, _)| u.clone()).collect();
    let Some(place) = order.iter().position(|u| u == uid) else { return };
    let name = list[place].1.text("name").to_string();
    let off = list[place].1.bool_or("off", false);
    let mut act = None;
    if ui.button("Show in Effect Setting").clicked() {
        edit_in_effect_setting(s, li, uid);
    }
    ui.separator();
    if ui.button("Rename...").clicked() {
        act = Some(Act::Rename(uid.clone(), name, place + 1));
    }
    if ui.button("Duplicate").clicked() {
        act = Some(Act::Duplicate(uid.clone()));
    }
    ui.separator();
    for (label, to) in [("Move Up", place.checked_sub(1)), ("Move Down", Some(place + 1).filter(|&at| at < order.len()))] {
        if ui.add_enabled(to.is_some(), egui::Button::new(label)).clicked() {
            if let Some(to) = to {
                let mut moved = order.clone();
                moved.swap(place, to);
                act = Some(Act::Order(moved));
            }
        }
    }
    ui.separator();
    if ui.button(if off { "Show" } else { "Hide" }).clicked() {
        act = Some(Act::Switch(uid.clone(), off, true));
    }
    if ui.button("Remove").clicked() {
        act = Some(Act::Remove(uid.clone()));
    }
    if let Some(act) = act {
        apply(s, li, act);
    }
}

/// "+  Add Text Animation": the presets under their headings, then the
/// person's own.
fn add_button(ui: &mut egui::Ui, s: &mut State, acts: &mut Vec<Act>) {
    let rect = rows::wide(ui, 0, 20.0);
    let button = buttons::push_at(ui, rect, "+  Add Text Animation", "Add another Text Animation at the bottom of the stack. It moves the letters on from where the ones above left them.");
    buttons::menu_mark(ui.painter(), rect);
    let mut hovered: Option<(Object, Pos2)> = None;
    let menu = egui::Popup::menu(&button).show(|ui| {
        let tallest = ui.ctx().content_rect().height() - 80.0;
        // The floor too: a new popup is offered 400 points (menus.rs).
        egui::ScrollArea::vertical().max_height(tallest).min_scrolled_height(tallest).show(ui, |ui| {
            let mut item = |ui: &mut egui::Ui, preset: &Object| {
                let r = ui.button(preset.text("name").to_string());
                if r.hovered() {
                    hovered = Some((preset.clone(), r.rect.right_top()));
                }
                if r.clicked() {
                    acts.push(Act::Add(preset.clone()));
                    ui.close();
                }
            };
            let section = |ui: &mut egui::Ui, title: &str| {
                ui.separator();
                ui.label(RichText::new(title).size(11.0).color(theme::QUIET()));
            };
            let mut listed = String::new();
            for preset in edit::built_in_text_animation_presets() {
                let group = preset.text("group").to_string();
                if !group.is_empty() && group != listed {
                    section(ui, &group);
                    listed = group;
                }
                item(ui, &preset);
            }
            let own = own_presets();
            if !own.is_empty() {
                section(ui, "My Presets");
                for preset in &own {
                    item(ui, preset);
                }
            }
            ui.separator();
            if ui.button("Save Current as Preset...").clicked() {
                acts.push(Act::SaveCurrent);
                ui.close();
            }
            if !own.is_empty() {
                ui.menu_button("Delete Preset", |ui| {
                    for preset in &own {
                        let name = preset.text("name").to_string();
                        if ui.button(&name).clicked() {
                            acts.push(Act::DeletePreset(name));
                            ui.close();
                        }
                    }
                });
            }
        });
    });
    // The preview plays beside the menu, not over it.
    match (hovered, menu) {
        (Some((preset, at)), Some(menu)) => {
            let beside = Pos2::new(menu.response.rect.right() + 6.0, at.y - 20.0);
            preview(ui.ctx(), &mut s.text_anim, &preset, beside);
        }
        _ => s.text_anim.preview = None,
    }
}

/// Delete or Backspace after a heading is clicked takes its animation away (the
/// heading's own keys), before the program's Delete takes the layer.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    let Some((layer, uid, at)) = s.text_anim.armed.clone() else { return };
    // A press anywhere else takes the keys away from the heading.
    if ctx.input(|i| i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| at.contains(p))) {
        s.text_anim.armed = None;
        return;
    }
    if ctx.cumulative_frame_nr().saturating_sub(s.text_anim.seen) > 1 || ctx.egui_wants_keyboard_input() {
        return;
    }
    let Some(li) = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.id == layer)) else {
        s.text_anim.armed = None;
        return;
    };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
        s.text_anim.armed = None;
        apply(s, li, Act::Remove(uid));
    }
}

fn apply(s: &mut State, li: usize, act: Act) {
    let change = |s: &mut State, f: &dyn Fn(&mut wavy_core::project::Layer)| {
        s.change(|scene| f(Arc::make_mut(&mut scene.layers[li])));
    };
    match act {
        Act::Fold => s.text_anim.folded = !s.text_anim.folded,
        Act::Select(uid) => {
            s.text_anim.folded = false;
            change(s, &|l| edit::select_text_animator(l, &uid));
        }
        Act::Duplicate(uid) => change(s, &|l| {
            edit::select_text_animator(l, &uid);
            edit::duplicate_text_animator(l);
        }),
        Act::Order(order) => change(s, &|l| {
            edit::set_text_animator_order(l, &order);
        }),
        Act::Switch(uid, on, true) => change(s, &|l| edit::set_text_animator_off(l, &uid, !on)),
        Act::Switch(uid, on, false) => {
            edit::set_text_animator_off(Arc::make_mut(&mut s.scene.layers[li]), &uid, !on);
            s.mark();
        }
        Act::Remove(uid) => change(s, &|l| {
            edit::select_text_animator(l, &uid);
            edit::remove_text_animator(l);
        }),
        Act::Add(preset) => {
            s.text_anim.folded = false;
            let at = s.scene.frame;
            change(s, &|l| edit::add_text_animation_from_preset(l, &preset, at));
        }
        Act::Rename(uid, name, number) => {
            let layer = s.scene.layers[li].id.clone();
            s.dialogs.ask = Some(crate::dialogs::Ask::new("Name Text Animation", &format!("Name for Text Animation {number}:"), &name, Then::RenameTextAnimation { layer, uid }));
        }
        Act::SavePreset(uid) => {
            // Brought in first, so what is saved is this one.
            if uid != edit::text_animator_uid(&s.scene.layers[li].character_animation) {
                change(s, &|l| edit::select_text_animator(l, &uid));
            }
            ask_preset_name(s, li);
        }
        Act::SaveCurrent => ask_preset_name(s, li),
        Act::DeletePreset(name) => {
            let kept: Vec<Object> = own_presets().into_iter().filter(|p| p.text("name").to_string() != name).collect();
            set_own_presets(&kept);
            s.status = format!("Deleted Text Animation preset \u{201C}{name}\u{201D}");
        }
    }
}

fn ask_preset_name(s: &mut State, li: usize) {
    let l = &s.scene.layers[li];
    let name = l.character_animation.text("name").to_string();
    s.dialogs.ask = Some(crate::dialogs::Ask::new("Save Text Animation Preset", "Preset name:", &name, Then::SaveTextAnimationPreset { layer: l.id.clone() }));
}

/// A prompt answered.
pub fn answered(s: &mut State, then: Then, text: &str) {
    match then {
        Then::RenameTextAnimation { layer, uid } => {
            let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else { return };
            let name = text.trim().to_string();
            s.change(|scene| edit::set_text_animator_setting(Arc::make_mut(&mut scene.layers[li]), &uid, "name", Some(Json::String(Wtf8::from(name.as_str())))));
        }
        Then::SaveTextAnimationPreset { layer } => {
            let name = text.trim();
            let Some(l) = s.scene.layers.iter().find(|l| l.id == layer) else { return };
            if name.is_empty() {
                return;
            }
            let mut kept: Vec<Object> = own_presets().into_iter().filter(|p| p.text("name").to_str() != name).collect();
            kept.push(edit::text_animation_as_preset(l, name));
            set_own_presets(&kept);
            s.status = format!("Saved Text Animation preset \u{201C}{name}\u{201D}");
        }
        _ => {}
    }
}

/// The word the preview plays a preset on: "Wavy-Flo", pale, bold, centred.
fn preview_scene(preset: &Object) -> (Scene, i32) {
    let mut scene = Scene::default();
    scene.width = 280;
    scene.height = 102;
    scene.fps = 30;
    scene.frames = 1000;
    scene.background = Color::from_str("#16181F");
    if let Some(at) = edit::add_layer(&mut scene, "text", &Wtf8::new()) {
        let l = Arc::make_mut(&mut scene.layers[at]);
        l.text = Wtf8::from("Wavy-Flo");
        l.font = Wtf8::from("Segoe UI");
        l.font_size = 40.0;
        l.bold = true;
        l.color = Color::from_str("#E6E9F0");
        l.start = 0.0;
        l.duration = 1000.0;
        let mut settings = preset.get("settings").and_then(Json::as_object).cloned().unwrap_or_default();
        settings.insert("enabled", Json::Bool(true));
        for meta in ["uid", "stack", "stackOrder", "off"] {
            settings.remove(meta);
        }
        l.character_animation = settings;
        let (inn, out) = edit::text_animation_preset_keys(preset, 6.0, 900.0);
        l.p[slot::STRENGTH_IN] = inn;
        l.p[slot::STRENGTH_OUT] = out;
        l.settle_smooth_strength();
        l.applied_effects.insert("Text-Animation", Json::Bool(true));
    }
    // Long enough to see it arrive (and leave, if it does), then a breath.
    let settings = preset.get("settings").and_then(Json::as_object).cloned().unwrap_or_default();
    let l = scene.layers.first().cloned();
    let mut last = 6.0f64;
    let mut keyed = false;
    if let Some(l) = &l {
        for curve in [&l.p[slot::STRENGTH_IN], &l.p[slot::STRENGTH_OUT]] {
            for k in curve.keys.keys() {
                last = last.max(k.frame);
            }
        }
        keyed = !l.p[slot::STRENGTH_IN].keys.keys().is_empty();
    }
    let mut length = last as i32 + 30 + (settings.double_or("delay", 2.0) * 8.0) as i32;
    if settings.double_or("wiggleSpeed", 0.0) > 0.0 && !keyed {
        length = 90;
    }
    (scene, length.max(1))
}

/// The preset playing beside the menu, frame by frame at 30 a second.
fn preview(ctx: &egui::Context, panel: &mut Panel, preset: &Object, at: Pos2) {
    let mut doc = wavy_core::json::Doc::new();
    let root = Json::Object(preset.clone()).make(&mut doc);
    let key = doc.written(root, true);
    if panel.preview.as_ref().is_none_or(|p| p.key != key) {
        let (scene, length) = preview_scene(preset);
        panel.preview = Some(Preview { key, name: preset.text("name").to_string(), scene, length, began: Instant::now(), texture: None, shown: None });
    }
    let renderer = panel.renderer.get_or_insert_with(wavy_render::Renderer::new);
    let Some(p) = panel.preview.as_mut() else { return };
    let scale = ctx.pixels_per_point();
    let frame = (p.began.elapsed().as_secs_f64() * 30.0) as i32 % (p.length + 1);
    if p.shown != Some((frame, scale)) {
        let (w, h) = ((280.0 * scale).round() as u32, (102.0 * scale).round() as u32);
        let picture = renderer.render(&p.scene, f64::from(frame), w, h);
        let image = egui::ColorImage::from_rgba_premultiplied([picture.width() as usize, picture.height() as usize], picture.data());
        match &mut p.texture {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => p.texture = Some(ctx.load_texture("text animation preview", image, egui::TextureOptions::LINEAR)),
        }
        p.shown = Some((frame, scale));
    }
    let (name, texture) = (crate::theme::heading(&p.name), p.texture.clone());
    egui::Area::new(egui::Id::unique("text animation preview")).order(egui::Order::Tooltip).fixed_pos(at).interactable(false).show(ctx, |ui| {
        egui::Frame::new().fill(hex(0x16181F)).stroke(Stroke::new(1.0, hex(0x2C303C))).inner_margin(0).show(ui, |ui| {
            ui.set_min_size(Vec2::new(280.0, 120.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            let (title, _) = ui.allocate_exact_size(Vec2::new(280.0, 18.0), Sense::hover());
            ui.painter().text(title.left_center() + Vec2::new(8.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(10.0), hex(0x8E94A4));
            let (word, _) = ui.allocate_exact_size(Vec2::new(280.0, 102.0), Sense::hover());
            if let Some(texture) = &texture {
                ui.painter().image(texture.id(), word, egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        });
    });
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A preset added to a text layer, its keys from the playhead; the
    /// animation then kept as a preset with its keys counted from the first,
    /// and laid again from another frame.
    #[test]
    fn presets_added_and_kept() {
        let mut scene = Scene::default();
        let li = edit::add_layer(&mut scene, "text", &Wtf8::new()).expect("a text layer");
        let fade = edit::built_in_text_animation_presets().into_iter().find(|p| p.text("name").to_str() == "Fade Up").expect("Fade Up");
        let l = Arc::make_mut(&mut scene.layers[li]);
        edit::add_text_animation_from_preset(l, &fade, 30.4);
        let a = &l.character_animation;
        assert_eq!(a.text("name").to_str(), "Fade Up");
        assert_eq!(a.double_or("y", 0.0), 60.0);
        assert!(l.applied_effects.bool_or("Text-Animation", false));
        let keys = l.p[slot::STRENGTH_IN].keys.keys().to_vec();
        assert_eq!(keys.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), vec![(30.0, 0.0), (50.0, 100.0)]);
        assert_eq!(wavy_core::keys::ease_name(keys[0].ease), "easeInOut");
        // Two in the stack: the first, blank, and this one, edited.
        assert_eq!(edit::text_animator_list(l, true).len(), 2);
        let kept = edit::text_animation_as_preset(l, "Mine");
        let inn = kept.get("in").and_then(Json::as_array).expect("its In");
        assert_eq!(inn.len(), 2);
        assert_eq!(inn[0].as_array().map(|k| (k[0].to_double(-1.0), k[2].to_text().to_string())), Some((0.0, "easeInOut".to_string())));
        let (again, _) = edit::text_animation_preset_keys(&kept, 100.0, 110.0);
        assert_eq!(again.keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>(), vec![100.0, 110.0]);
        // The preview's word plays it for long enough to see: not there
        // before it comes in, all there once it has.
        let (preview, length) = preview_scene(&fade);
        assert_eq!(preview.layers.len(), 1);
        assert!(length >= 26 + 30, "{length}");
        let mut renderer = wavy_render::Renderer::new();
        let lit = |renderer: &mut wavy_render::Renderer, frame: f64| {
            let picture = renderer.render(&preview, frame, 280, 102);
            picture.data().chunks(4).filter(|p| p[3] > 128 && p[0] > 160).count()
        };
        let before = lit(&mut renderer, 0.0);
        let after = lit(&mut renderer, f64::from(length - 1));
        assert!(before < 20 && after > 400, "lit before {before}, after {after}");
    }

    /// Delete after a click on a heading takes that animation away and leaves
    /// the layer; after a press anywhere else it is not the heading's key.
    #[test]
    fn delete_takes_the_clicked_animation_away() {
        use crate::params::testing::{button, moved, Bench};

        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "text", &Wtf8::new());
        });
        let fade = edit::built_in_text_animation_presets().into_iter().find(|p| p.text("name").to_str() == "Fade Up").expect("Fade Up");
        s.change(|scene| edit::add_text_animation_from_preset(Arc::make_mut(&mut scene.layers[0]), &fade, 0.0));
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        let names = |s: &State| edit::text_animator_list(&s.scene.layers[0], true).iter().map(|(_, a)| a.text("name").to_str().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&s).len(), 2);

        let mut bench = Bench::new();
        // As the program runs them: the keys first, then the panel.
        let mut frame = |s: &mut State, events: Vec<egui::Event>| {
            bench.frame(events, |ui| {
                keys(ui.ctx(), s);
                stack(ui, s, 0);
            });
        };
        let delete = || egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut click = |s: &mut State, x: f32, y: f32| {
            frame(s, vec![moved(x, y)]);
            frame(s, vec![button(x, y, true)]);
            frame(s, vec![button(x, y, false)]);
            frame(s, vec![]);
        };
        // The first heading, then a press beside the stack: nothing to delete.
        click(&mut s, 200.0, 11.0);
        click(&mut s, 2.0, 295.0);
        assert!(s.text_anim.armed.is_none());
        click(&mut s, 200.0, 11.0);
        assert!(s.text_anim.armed.is_some());
        frame(&mut s, vec![delete()]);
        assert_eq!(names(&s), ["Fade Up"]);
        assert_eq!(s.scene.layers.len(), 1);
    }

    /// A heading dragged onto the lower half of the next goes under it.
    #[test]
    fn a_heading_is_dragged_under_the_next() {
        use crate::params::testing::{button, moved, Bench};

        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "text", &Wtf8::new());
        });
        let fade = edit::built_in_text_animation_presets().into_iter().find(|p| p.text("name").to_str() == "Fade Up").expect("Fade Up");
        s.change(|scene| edit::add_text_animation_from_preset(Arc::make_mut(&mut scene.layers[0]), &fade, 0.0));
        let names = |s: &State| edit::text_animator_list(&s.scene.layers[0], true).iter().map(|(_, a)| a.text("name").to_str().to_string()).collect::<Vec<_>>();
        let before = names(&s);
        let mut bench = Bench::new();
        let mut frame = |s: &mut State, events: Vec<egui::Event>| bench.frame(events, |ui| stack(ui, s, 0));
        frame(&mut s, vec![]);
        // Headings are 22 high: the first at 0, the next at 22.
        frame(&mut s, vec![moved(200.0, 11.0)]);
        frame(&mut s, vec![button(200.0, 11.0, true)]);
        frame(&mut s, vec![moved(200.0, 26.0)]);
        frame(&mut s, vec![moved(200.0, 38.0)]);
        frame(&mut s, vec![button(200.0, 38.0, false)]);
        frame(&mut s, vec![]);
        assert_eq!(names(&s), [before[1].clone(), before[0].clone()]);
    }
}
