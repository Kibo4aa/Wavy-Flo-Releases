//! Layer > Audio's Sound Effects and levels, and the Audio panel (main.cpp):
//! a layer's Audio Levels on a slider, Mute, Scrub, the meters, and its sound
//! effects, each folding open to its values.

use std::sync::Arc;

use eframe::egui::{self, Color32, RichText, Sense, Shape, Stroke, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Expression, Json, Layer, Scene, Wtf8};
use wavy_media::soundfx::{self, SoundEffectKind, SoundParameter, KINDS};

use crate::app::State;
use crate::params::{self, buttons, rows, Num};
use crate::theme;
use crate::timelinerows::has_sound;

// ---- The layers and their effects ------------------------------------------------------------

/// The layers a sound command works on: those picked, or the chosen one, that
/// have sound.
pub(crate) fn sound_targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| has_sound(&s.scene.layers[i])).collect()
}

/// The panel's layer: the chosen one when it has sound, else the first picked
/// that does.
fn shown_layer(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| i < s.scene.layers.len() && has_sound(&s.scene.layers[i])).or_else(|| sound_targets(s).first().copied())
}

fn keep_effects(l: &mut Layer, list: Vec<Json>) {
    if list.is_empty() {
        l.extra.remove("soundEffects");
    } else {
        l.extra.insert("soundEffects", Json::Array(list));
    }
}

fn uid_of(effect: &Json) -> String {
    effect.as_object().map(|o| o.text("uid").to_string()).unwrap_or_default()
}

/// Where the effect `uid` sits among the layer's.
fn place(l: &Layer, uid: &str) -> Option<usize> {
    soundfx::effects(l).iter().position(|e| uid_of(e) == uid)
}

/// The curves keeping the effect `uid`'s animated values, taken away.
fn drop_curves(l: &mut Layer, uid: &str) {
    let prefix = format!("Sound/{uid}/");
    let gone: Vec<Wtf8> = l.extra_curve_ids.iter().filter(|id| id.to_string().starts_with(&prefix)).cloned().collect();
    for id in gone {
        l.remove_extra(&id);
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// Layer > Audio > Add Sound Effect: one of `kind` at the bottom of each
/// layer chosen that has sound.
pub fn add(s: &mut State, kind: &str) {
    let Some(about) = soundfx::kind(kind) else { return };
    let chosen = sound_targets(s);
    if chosen.is_empty() {
        s.status = format!("Select a layer with sound -- footage or an audio file -- to put {} on it.", about.name);
        return;
    }
    s.change(|scene| {
        for &i in &chosen {
            let l = Arc::make_mut(&mut scene.layers[i]);
            if let Some(effect) = soundfx::new_effect(l, about.id) {
                let mut list = soundfx::effects(l).to_vec();
                list.push(Json::Object(effect));
                keep_effects(l, list);
            }
        }
    });
    s.status = format!("{} put on {} layer{}. Its values are in the Audio panel; it plays in the preview and in renders.", about.name, chosen.len(), plural(chosen.len()));
}

/// Layer > Audio > Remove Sound Effects: every one off each layer, keys and
/// all.
pub fn remove_all(s: &mut State) {
    let chosen: Vec<usize> = sound_targets(s).into_iter().filter(|&i| !soundfx::effects(&s.scene.layers[i]).is_empty()).collect();
    if chosen.is_empty() {
        s.status = "The selected layers have no sound effects to take off.".into();
        return;
    }
    s.change(|scene| {
        for &i in &chosen {
            let l = Arc::make_mut(&mut scene.layers[i]);
            for uid in soundfx::effects(l).iter().map(uid_of).collect::<Vec<_>>() {
                drop_curves(l, &uid);
            }
            keep_effects(l, Vec::new());
        }
    });
    s.keys.clear(); // picked keys may have been on their curves
    s.status = format!("Sound effects taken off {} layer{}.", chosen.len(), plural(chosen.len()));
}

fn remove(s: &mut State, li: usize, uid: &str) {
    let l = &s.scene.layers[li];
    let Some(at) = place(l, uid).filter(|_| !l.locked) else { return };
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut list = soundfx::effects(l).to_vec();
        list.remove(at);
        keep_effects(l, list);
        drop_curves(l, uid);
    });
    s.keys.clear();
}

/// Up (-1) or down (1) among the layer's: what it does comes before or after.
fn move_by(s: &mut State, li: usize, uid: &str, by: i64) {
    let l = &s.scene.layers[li];
    let Some(at) = place(l, uid).filter(|_| !l.locked) else { return };
    let goal = at as i64 + by;
    if goal < 0 || goal >= soundfx::effects(l).len() as i64 {
        return;
    }
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut list = soundfx::effects(l).to_vec();
        let moving = list.remove(at);
        list.insert(goal as usize, moving);
        keep_effects(l, list);
    });
}

/// The effect's object changed by `f` in place.
fn with_effect(l: &mut Layer, at: usize, f: impl FnOnce(&mut wavy_core::project::Object)) {
    let mut list = soundfx::effects(l).to_vec();
    if let Some(Json::Object(o)) = list.get_mut(at) {
        f(o);
        keep_effects(l, list);
    }
}

/// On, or left out without losing its values.
fn set_on(s: &mut State, li: usize, uid: &str, on: bool) {
    let l = &s.scene.layers[li];
    let Some(at) = place(l, uid).filter(|_| !l.locked) else { return };
    s.change(|scene| {
        with_effect(Arc::make_mut(&mut scene.layers[li]), at, |o| {
            if on {
                o.remove("off");
            } else {
                o.insert("off", Json::Bool(true));
            }
        })
    });
}

fn parameter_of(l: &Layer, uid: &str, parameter: &str) -> Option<(usize, &'static SoundParameter)> {
    let at = place(l, uid)?;
    let effect = soundfx::effects(l)[at].as_object()?;
    let p = soundfx::kind(&effect.text("kind").to_string())?.parameter(parameter)?;
    Some((at, p))
}

/// What the panel shows for a parameter: its value at the playhead.
fn shown_value(scene: &Scene, li: usize, uid: &str, parameter: &str) -> f64 {
    let l = &scene.layers[li];
    let Some((at, p)) = parameter_of(l, uid, parameter) else { return 0.0 };
    soundfx::effects(l)[at].as_object().map_or(p.initial, |e| soundfx::effect_value(l, e, p, scene.frame - l.start))
}

/// A parameter set: a key at the playhead when it is animated, the value kept
/// with the effect when it is not. The Undo step is the caller's.
fn write_value(scene: &mut Scene, li: usize, uid: &str, parameter: &str, value: f64) -> bool {
    if !value.is_finite() {
        return false;
    }
    let frame = scene.frame;
    let l = Arc::make_mut(&mut scene.layers[li]);
    let Some((at, p)) = parameter_of(l, uid, parameter).filter(|_| !l.locked) else { return false };
    let value = if p.toggle { f64::from(u8::from(value >= 0.5)) } else { value }.clamp(p.minimum, p.maximum);
    let curve = l.find_extra(&soundfx::curve_id(uid, parameter));
    let t = frame.round() - l.start;
    if let Some(c) = curve.filter(|&c| l.at(c).is_some_and(|q| !q.keys.is_empty())) {
        if t < 0.0 || t >= l.duration {
            return false;
        }
        if let Some(q) = l.at_mut(c) {
            q.keys.edit(|list| wavy_core::keys::set(list, t, value));
        }
    } else {
        let now = soundfx::effects(l)[at].as_object().map_or(p.initial, |e| soundfx::effect_value(l, e, p, t));
        if (now - value).abs() < 1e-9 {
            return false;
        }
        with_effect(l, at, |o| o.insert(parameter, Json::Double(value)));
        if let Some(q) = curve.and_then(|c| l.at_mut(c)) {
            q.base = value;
        }
    }
    true
}

/// A parameter's keyframe icon: on, a curve with a key at the playhead at what it
/// was; off, the curve gone and what it showed kept with the effect.
fn animate(s: &mut State, li: usize, uid: &str, parameter: &str, on: bool) {
    let l = &s.scene.layers[li];
    let Some((at, p)) = parameter_of(l, uid, parameter).filter(|_| !l.locked) else { return };
    let id = soundfx::curve_id(uid, parameter);
    let animated = l.find_extra(&id).and_then(|c| l.at(c)).is_some_and(|q| !q.keys.is_empty());
    if animated == on {
        return;
    }
    let t = s.scene.frame.round() - l.start;
    let shown = soundfx::effects(l)[at].as_object().map_or(p.initial, |e| soundfx::effect_value(l, e, p, t));
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        if on {
            let made = l.add_extra(&id, shown);
            if let Some(q) = l.at_mut(made) {
                q.keys.edit(|list| wavy_core::keys::set(list, t, shown));
            }
        } else {
            l.remove_extra(&id);
            with_effect(l, at, |o| o.insert(parameter, Json::Double(shown)));
        }
    });
    if !on {
        s.keys.clear();
    }
}

/// Audio Levels of the sound layers chosen set: the value, or a key at the
/// playhead where keyed (those keyed with the playhead outside them are left).
/// The Undo step is the caller's.
fn write_levels(scene: &mut Scene, chosen: &[usize], decibels: f64) -> usize {
    if !decibels.is_finite() {
        return 0;
    }
    let decibels = decibels.clamp(-96.0, 24.0);
    let frame = scene.frame.round();
    let mut set = 0;
    for &i in chosen {
        let l = &scene.layers[i];
        let t = frame - l.start;
        if l.locked || !has_sound(l) || (!l.p[slot::AUDIO_LEVELS].keys.is_empty() && (t < 0.0 || t >= l.duration)) {
            continue;
        }
        let levels = &mut Arc::make_mut(&mut scene.layers[i]).p[slot::AUDIO_LEVELS];
        if levels.keys.is_empty() {
            levels.base = decibels;
        } else {
            levels.keys.edit(|list| wavy_core::keys::set(list, t, decibels));
        }
        set += 1;
    }
    set
}

/// Layer > Audio > Reset Audio Levels: each layer chosen with sound back to
/// 0 dB, its keys and expression gone.
pub fn reset_audio_levels(s: &mut State) {
    let chosen: Vec<usize> = sound_targets(s)
        .into_iter()
        .filter(|&i| {
            let levels = &s.scene.layers[i].p[slot::AUDIO_LEVELS];
            levels.base != 0.0 || !levels.keys.is_empty() || !levels.expression.is_empty()
        })
        .collect();
    if chosen.is_empty() {
        s.status = "The selected layers with sound are at 0 dB already.".into();
        return;
    }
    s.change(|scene| {
        for &i in &chosen {
            let levels = &mut Arc::make_mut(&mut scene.layers[i]).p[slot::AUDIO_LEVELS];
            levels.keys.edit(|list| list.clear());
            levels.expression = Expression::none();
            levels.base = 0.0;
        }
    });
    s.status = format!("{} layer{} back at 0 dB.", chosen.len(), plural(chosen.len()));
}

// ---- The Audio panel -------------------------------------------------------------------------

/// The Add menu: every kind, its help over it.
fn add_menu(ui: &mut egui::Ui, s: &mut State) {
    for about in &KINDS {
        if ui.button(about.name).on_hover_text(about.help).clicked() {
            add(s, about.id);
            ui.close();
        }
    }
}

fn small_button(ui: &mut egui::Ui, text: &str, on: bool, lit: u32, tip: &str) -> bool {
    let (fill, edge, ink) = if theme::classic() { (theme::two(0, if on { 0x585858 } else { 0x454545 }), theme::two(0, 0x282828), theme::button_ink(on, false, true)) } else if on { (theme::hex(lit), theme::hex(lit), Color32::WHITE) } else { (theme::hex(0x2A2A2A), theme::hex(0x3E3E3E), theme::hex(0xD4D4D4)) };
    ui.add(egui::Button::new(RichText::new(text).size(10.0).color(ink)).fill(fill).stroke(Stroke::new(1.0, edge)).min_size(Vec2::new(0.0, 20.0))).on_hover_text(tip).clicked()
}

/// A meter: -48 dB to 0 dB, green to yellow to red.
fn meter(ui: &mut egui::Ui, side: &str, reading: i32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_sized([12.0, 10.0], egui::Label::new(RichText::new(side).font(theme::bold(9.0)).color(theme::hex(0x777777))));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 2.0, theme::hex(0x262626));
        let width = rect.width() * reading as f32 / 100.0;
        if width > 0.0 {
            let stops = [(0.0f32, theme::hex(0x2E7D32)), (0.8, theme::hex(0xFBC02D)), (1.0, theme::hex(0xD32F2F))];
            let at = |f: f32| {
                let (a, b) = if f < stops[1].0 { (stops[0], stops[1]) } else { (stops[1], stops[2]) };
                a.1.lerp_to_gamma(b.1, ((f - a.0) / (b.0 - a.0)).clamp(0.0, 1.0))
            };
            // The colours run over what is lit, as the Qt bar's chunk does.
            let mut mesh = egui::Mesh::default();
            for (k, f) in [0.0f32, 0.8, 1.0].iter().enumerate() {
                let x = rect.left() + width * f;
                mesh.colored_vertex(egui::pos2(x, rect.top()), at(*f));
                mesh.colored_vertex(egui::pos2(x, rect.bottom()), at(*f));
                if k > 0 {
                    let n = k as u32 * 2;
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n - 1, n + 1, n);
                }
            }
            painter.add(Shape::mesh(mesh));
        }
    });
}

/// One effect: its heading, then On and its place, then its values.
#[allow(clippy::too_many_arguments)]
fn effect_section(ui: &mut egui::Ui, s: &mut State, li: usize, about: &'static SoundEffectKind, uid: &str, off: bool, at: usize, count: usize) {
    let layer_id = s.scene.layers[li].id.to_string();
    let key = egui::Id::unique(("sound effect open", &layer_id, uid));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(true);
    let locked = s.scene.layers[li].locked;
    ui.add_enabled_ui(!locked, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if rows::heading(ui, about.name, open, about.help) {
            open = !open;
            ui.data_mut(|d| d.insert_temp(key, open));
        }
        if !open {
            return;
        }
        let (place_at, _) = rows::line(ui, 1, "On", "Heard or left out, and its place among the layer's sound effects.", None);
        rows::value(ui, place_at, ("sound on", uid), |ui| {
            let mut on = !off;
            if params::check(ui, &mut on, "Heard, or left out without losing its values.").changed {
                set_on(s, li, uid, on);
            }
            if buttons::tool(ui, "\u{2191}", at > 0, "Earlier: it works on the sound before the effect above it does.") {
                move_by(s, li, uid, -1);
            }
            if buttons::tool(ui, "\u{2193}", at + 1 < count, "Later: it works on the sound after the effect below it does.") {
                move_by(s, li, uid, 1);
            }
            if buttons::tool(ui, "\u{2715}", true, "Takes this effect off the layer.") {
                remove(s, li, uid);
            }
        });
        // The effect may have just gone.
        if li >= s.scene.layers.len() || place(&s.scene.layers[li], uid).is_none() {
            return;
        }
        for p in about.parameters {
            let l = &s.scene.layers[li];
            let animated = l.find_extra(&soundfx::curve_id(uid, p.id)).and_then(|c| l.at(c)).is_some_and(|q| !q.keys.is_empty());
            let tip = format!("Animate {}: with this on, changing it sets a key at the playhead, and it gets a row in the timeline under Audio.", p.name);
            let (value_at, press) = rows::line(ui, 1, p.name, p.help, Some(rows::Key { on: animated, expression: rows::Expression::Never, tip: &tip }));
            match press {
                rows::Press::Keys => animate(s, li, uid, p.id, !animated),
                rows::Press::KeyHere if !animated => animate(s, li, uid, p.id, true),
                rows::Press::KeyHere => {
                    let now = shown_value(&s.scene, li, uid, p.id);
                    s.change(|scene| write_value(scene, li, uid, p.id, now));
                }
                _ => {}
            }
            rows::value(ui, value_at, ("sound value", uid, p.id), |ui| parameter(ui, s, li, uid, p));
        }
    });
}

/// One value's control.
fn parameter(ui: &mut egui::Ui, s: &mut State, li: usize, uid: &str, p: &SoundParameter) {
    let mut value = shown_value(&s.scene, li, uid, p.id);
    if p.toggle {
        let mut on = value >= 0.5;
        let edit = params::check(ui, &mut on, "");
        params::apply(s, edit, |s| {
            write_value(&mut s.scene, li, uid, p.id, f64::from(u8::from(on)));
        });
        return;
    }
    let reach = p.maximum - p.minimum;
    let step = if reach >= 1000.0 {
        10.0
    } else if reach >= 60.0 {
        1.0
    } else if p.decimals >= 2 {
        0.01
    } else {
        0.1
    };
    let spec = Num::new(p.minimum, p.maximum).step(step).decimals(p.decimals).suffix(p.unit);
    let edit = params::number(ui, ("sound value", uid, p.id), &mut value, &spec);
    params::apply(s, edit, |s| {
        write_value(&mut s.scene, li, uid, p.id, value);
    });
}

/// The Audio panel.
pub fn panel(ui: &mut egui::Ui, s: &mut State) {
    let shown = shown_layer(s);
    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        // Audio Levels at the playhead.
        let decibels = shown.map(|li| Frames::new(&s.scene).value(li, slot::AUDIO_LEVELS as i32, s.scene.frame - s.scene.layers[li].start));
        ui.horizontal(|ui| {
            ui.label(RichText::new("Audio Levels:").size(11.0).color(theme::hex(0xAAAAAA)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = decibels.map_or_else(|| "\u{2014}".to_string(), crate::timeline::audio_levels_text);
                ui.label(RichText::new(text).monospace().size(11.0).color(theme::hex(0xE2E2E2)));
            });
        });
        ui.horizontal(|ui| {
            // Tenths of a decibel.
            let mut tenths = decibels.map_or(0, |d| (d.clamp(-48.0, 12.0) * 10.0).round() as i32);
            ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(40.0);
            let slider = egui::Slider::new(&mut tenths, -480..=120).show_value(false);
            let field = ui.add_enabled(shown.is_some(), slider).on_hover_text("The selected layers' Audio Levels at the playhead: a key where they are keyed. L shows them in the timeline.");
            s.continuous(&field);
            if field.changed() {
                let chosen = sound_targets(s);
                if write_levels(&mut s.scene, &chosen, f64::from(tenths) / 10.0) > 0 {
                    s.mark();
                }
            }
            ui.spacing_mut().item_spacing.x = 4.0;
            if small_button(ui, "Mute", s.media.muted, 0x8B2020, "Silences playback here. Renders keep their sound.") {
                s.media.muted = !s.media.muted;
                // Playback goes on from where it is.
                if s.playing.is_some() {
                    s.playing = Some((std::time::Instant::now(), s.scene.frame));
                }
            }
            if small_button(ui, "Scrub", s.media.scrub_sound, 0x2D5BA8, "Plays the sound at each frame the playhead is dragged to. Off, Ctrl held while dragging still hears it.") {
                let on = !s.media.scrub_sound;
                s.media.set_scrub_sound(on);
            }
        });
        // The meters, while the Main plays.
        let ctx = ui.ctx().clone();
        let peaks = if s.playing.is_some() { s.media.meters(&ctx, &s.scene) } else { [0.0; 2] };
        let key = egui::Id::unique("audio meters");
        let mut readings = ui.data(|d| d.get_temp::<[i32; 2]>(key)).unwrap_or_default();
        for (side, name) in ["L", "R"].iter().enumerate() {
            let decibels = 20.0 * f64::from(peaks[side]).max(1e-6).log10();
            let reading = ((decibels + 48.0) / 48.0 * 100.0).clamp(0.0, 100.0).round() as i32;
            readings[side] = if s.playing.is_some() { reading.max(readings[side] - 4) } else { 0 };
            meter(ui, name, readings[side]);
        }
        ui.data_mut(|d| d.insert_temp(key, readings));

        ui.horizontal(|ui| {
            ui.label(RichText::new("Sound Effects").size(11.0).color(theme::hex(0xAAAAAA)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = egui::Button::new(RichText::new("Add").size(10.0).color(theme::hex(0xD4D4D4))).fill(theme::hex(0x2A2A2A)).stroke(Stroke::new(1.0, theme::hex(0x3E3E3E))).min_size(Vec2::new(0.0, 20.0));
                let r = ui.add(button).on_hover_text("Puts a sound effect on the selected layers with sound. It plays in the preview and in renders.");
                egui::Popup::menu(&r).show(|ui| add_menu(ui, s));
            });
        });
        let effects: Vec<(&'static SoundEffectKind, String, bool)> = shown
            .filter(|&li| li < s.scene.layers.len())
            .map(|li| {
                soundfx::effects(&s.scene.layers[li])
                    .iter()
                    .filter_map(Json::as_object)
                    .filter_map(|e| soundfx::kind(&e.text("kind").to_string()).map(|k| (k, e.text("uid").to_string(), e.bool_or("off", false))))
                    .collect()
            })
            .unwrap_or_default();
        let Some(li) = shown.filter(|_| !effects.is_empty()) else {
            let note = if shown.is_none() { "Select a layer with sound to give it sound effects." } else { "None yet. Add puts one on: it plays in the preview and in renders." };
            rows::note(ui, note);
            return;
        };
        // The list gives way to the drawers below, and scrolls.
        let limit = if s.drawers.sized("audio") { (ui.available_height() - 8.0).max(0.0) } else { s.drawers.room() };
        let list = egui::ScrollArea::vertical().id_salt("sound effects").max_height(limit).min_scrolled_height(limit.min(40.0)).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let count = effects.len();
            for (at, (about, uid, off)) in effects.into_iter().enumerate() {
                if li >= s.scene.layers.len() || place(&s.scene.layers[li], &uid).is_none() {
                    continue;
                }
                effect_section(ui, s, li, about, &uid, off, at, count);
            }
        });
        s.drawers.took(list.inner_rect.height());
    });
}
