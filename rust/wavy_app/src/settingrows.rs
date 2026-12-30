//! The lines an effect's setting is drawn as in Effect Setting -- a number, a
//! switch, a choice, a colour -- each with its keyframe icon: on, a change is a key
//! at the playhead. With them, the rows of the effects Wavy-Flo draws itself
//! (from the table in wavy_core::project::settings) and what every effect has
//! under Compositing Options, whoever made it.

use std::sync::Arc;

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::settings::{self, Kind, Setting};
use wavy_core::project::{Color, Json, Wtf8};

use crate::app::State;
use crate::effects::{colour_name, curve_id, key_from, set_setting, shown_setting};
use crate::keying;
use crate::params::rows::Press;
use crate::params::{self, rows, Num};

/// One setting of an effect of layer `li`, as its line shows it.
#[derive(Clone, Copy)]
pub(crate) struct Row<'a> {
    pub li: usize,
    pub effect: &'a str,
    pub id: &'a str,
    pub title: &'a str,
    pub help: &'a str,
    pub depth: usize,
    /// Whether it can be animated.
    pub keyable: bool,
}

/// What a keyframe icon says of itself.
pub(crate) fn animate_tip(title: &str) -> String {
    format!("Animate {title}. With this on, moving the control sets a keyframe at the playhead and the parameter gets a row in the timeline.")
}

impl Row<'_> {
    /// Whether it has a curve: keys, an expression, or both.
    fn keyed(&self, s: &State) -> bool {
        s.scene.layers[self.li].find_extra(&curve_id(self.effect, self.id)).is_some()
    }

    /// The line of what the curves named `curves` hold: where its value goes,
    /// and what its keyframe icon was asked for.
    fn line(&self, ui: &mut egui::Ui, s: &State, curves: &[Wtf8]) -> (egui::Rect, Press) {
        let tip = animate_tip(self.title);
        rows::line(ui, self.depth, self.title, self.help, self.keyable.then(|| keying::of_curves(&s.scene.layers[self.li], curves, &tip)))
    }

    /// A value's line with its keyframe icon, the value it shows and where the
    /// control goes.
    fn valued(&self, ui: &mut egui::Ui, s: &mut State, initial: f64, switch: bool) -> (f64, egui::Rect) {
        let value = shown_setting(s, self.li, self.effect, self.id, initial);
        let (at, press) = self.line(ui, s, &[curve_id(self.effect, self.id)]);
        press_setting(s, self.li, (self.effect, self.id, self.title), press, value, switch);
        (value, at)
    }

    /// The value changed from `was` to `now`, kept as `value` where it is not
    /// keyed.
    fn put(&self, s: &mut State, was: f64, now: f64, value: Json) {
        if self.keyable {
            key_from(s, self.li, self.effect, self.id, was, now);
        }
        let value = if self.keyed(s) { Json::Double(now) } else { value };
        set_setting(s, self.li, self.effect, self.id, value);
    }

    pub fn number(&self, ui: &mut egui::Ui, s: &mut State, initial: f64, spec: &Num) {
        let (was, at) = self.valued(ui, s, initial, false);
        let mut v = was;
        let spec = &in_ink(*spec, s, self.li, self.effect, self.id);
        let edit = rows::value(ui, at, self.id, |ui| params::number(ui, (self.li, self.effect, self.id), &mut v, spec));
        params::apply(s, edit, |s| self.put(s, was, v, Json::Double(v)));
    }

    pub fn switch(&self, ui: &mut egui::Ui, s: &mut State, initial: f64) {
        let (was, at) = self.valued(ui, s, initial, true);
        let mut on = was >= 0.5;
        let edit = rows::value(ui, at, self.id, |ui| params::check(ui, &mut on, self.help));
        params::apply(s, edit, |s| self.put(s, f64::from(u8::from(!on)), f64::from(u8::from(on)), Json::Bool(on)));
    }

    pub fn choice(&self, ui: &mut egui::Ui, s: &mut State, initial: f64, options: &[&str]) {
        let (was, at) = self.valued(ui, s, initial, false);
        let was = was.round().clamp(0.0, options.len().saturating_sub(1) as f64) as usize;
        let mut picked = was;
        let edit = rows::choice(ui, at, (self.li, self.effect, self.id), &mut picked, options, "");
        params::apply(s, edit, |s| self.put(s, was as f64, picked as f64, Json::Integer(picked as i64)));
    }

    /// A colour, its four channels keyed together; kept by the name `name_of`
    /// gives it.
    pub fn colour(&self, ui: &mut egui::Ui, s: &mut State, initial: [f32; 4], name_of: impl Fn([f32; 4]) -> String) {
        let was = colour_now(s, self.li, self.effect, self.id, initial);
        let curves: Vec<(Wtf8, f64)> = was.iter().enumerate().map(|(k, &v)| (settings::channel_curve(self.effect, self.id, k), f64::from(v))).collect();
        let names: Vec<Wtf8> = curves.iter().map(|c| c.0.clone()).collect();
        let (at, press) = self.line(ui, s, &names);
        keying::press(s, self.li, press, self.title, &curves, |l, v| {
            let colour = [0, 1, 2, 3].map(|k| v[k] as f32);
            settings::keep(l, self.effect, self.id, Json::String(Wtf8::from(name_of(colour).as_str())));
        });
        let mut rgba = was;
        let shown_as = colour_name(rgba);
        let edit = rows::value(ui, at, self.id, |ui| params::swatch(ui, (self.li, self.effect, self.id), &mut rgba, &shown_as, (self.title, true)));
        params::apply(s, edit, |s| set_colour(s, self.li, self.effect, self.id, was, rgba, &name_of(rgba), self.keyable));
    }
}

/// The keyframe icon of a setting of one value, `(effect, id, title)`, asked for
/// `press` where it shows `shown` (`switch`: kept as true or false).
pub(crate) fn press_setting(s: &mut State, li: usize, (effect, id, title): (&str, &str, &str), press: Press, shown: f64, switch: bool) {
    keying::press(s, li, press, title, &[(curve_id(effect, id), shown)], |l, v| {
        settings::keep(l, effect, id, if switch { Json::Bool(v[0] >= 0.5) } else { Json::Double(v[0]) });
    });
}

/// A number in the colour of what an expression drives, where one does.
pub(crate) fn in_ink<'a>(spec: Num<'a>, s: &State, li: usize, effect: &str, id: &str) -> Num<'a> {
    let l = &s.scene.layers[li];
    let driven = l.find_extra(&curve_id(effect, id)).and_then(|c| l.at(c)).is_some_and(|p| p.has_expression());
    if driven { spec.ink(rows::EXPRESSION) } else { spec }
}

// ---- Colours ------------------------------------------------------------------------

/// A colour at the playhead: its curves' where it is keyed, else the one kept,
/// else `initial`.
pub(crate) fn colour_now(s: &State, li: usize, effect: &str, id: &str, initial: [f32; 4]) -> [f32; 4] {
    colour_in(&s.scene, li, effect, id, initial)
}

/// [`colour_now`] of any scene, at its own frame.
pub(crate) fn colour_in(scene: &wavy_core::project::Scene, li: usize, effect: &str, id: &str, initial: [f32; 4]) -> [f32; 4] {
    let l = &scene.layers[li];
    if let Some(c) = settings::colour_at(l, &Frames::new(scene), li, effect, id, scene.frame - l.start) {
        return c;
    }
    settings::kept(l, effect, id).map(|v| settings::colour_of(&v)).filter(|c| c.valid).map_or(initial, |c| c.rgba_f())
}

/// A colour set: a key at the playhead on its four channels when it is keyed (or
/// Key Every Change starts it), else kept by `name`. The step to undo is the
/// caller's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_colour(s: &mut State, li: usize, effect: &str, id: &str, was: [f32; 4], now: [f32; 4], name: &str, keyable: bool) {
    let t = s.scene.frame - s.scene.layers[li].start;
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    if keyable && settings::colour_curves(l, effect, id).is_none() && wavy_core::edit::key_every_change() && was != now {
        for (k, v) in was.into_iter().enumerate() {
            l.add_extra(&settings::channel_curve(effect, id, k), f64::from(v));
        }
    }
    match settings::colour_curves(l, effect, id) {
        Some(curves) => {
            for (c, v) in curves.into_iter().zip(now) {
                if let Some(p) = l.at_mut(c) {
                    keying::write(p, t, f64::from(v));
                }
            }
        }
        None => settings::keep(l, effect, id, Json::String(Wtf8::from(name))),
    }
    s.mark();
}

// ---- The effects drawn here ------------------------------------------------------------

/// How a number of these effects is written and dragged.
pub(crate) fn spec_of(kind: Kind) -> Num<'static> {
    match kind {
        Kind::Strength(most) => Num::new(0.0, most).step(0.5).decimals(2).suffix(" px"),
        // An angle turns as often as it is told to.
        Kind::Number(_, unit @ "\u{00B0}") => Num::new(-36000.0, 36000.0).decimals(1).suffix(unit).angle(),
        Kind::Number(most, unit) => Num::new(0.0, most).decimals(1).suffix(unit),
        _ => Num::new(0.0, 1.0),
    }
}

/// Every setting of an effect Wavy-Flo draws itself, a line each: the layer's first or
/// another of it.
pub(crate) fn own(ui: &mut egui::Ui, s: &mut State, li: usize, effect: &str) {
    for set in settings::of(settings::kind_of(effect)) {
        let row = Row { li, effect, id: set.id, title: set.label, help: set.help, depth: 0, keyable: true };
        let &Setting { kind, start, .. } = set;
        match kind {
            Kind::Strength(_) | Kind::Number(..) => row.number(ui, s, start.number(), &spec_of(kind)),
            Kind::Choice(options) => row.choice(ui, s, start.number(), options),
            Kind::Switch => row.switch(ui, s, start.number()),
            Kind::Colour => {
                let Json::String(name) = start.json() else { continue };
                row.colour(ui, s, Color::from_name(&name.utf16()).rgba_f(), colour_name);
            }
        }
    }
}

/// How far every effect's own opacity goes, and how it is written.
pub(crate) fn opacity_spec() -> Num<'static> {
    Num::new(0.0, 100.0).step(1.0).decimals(1).suffix(" %")
}

/// After Effects' Compositing Options, last under an effect: how much of what it
/// does is let through. Folded until it is used.
pub(crate) fn compositing(ui: &mut egui::Ui, s: &mut State, li: usize, effect: &str) {
    let row = Row {
        li,
        effect,
        id: settings::OPACITY,
        title: settings::OPACITY_LABEL,
        help: "How much of what this effect does shows over the picture it was given: 0 % is as if it were off.",
        depth: 1,
        keyable: true,
    };
    let used = row.keyed(s) || settings::opacity(&s.scene.layers[li], effect) < 1.0;
    if crate::effects::fold(ui, 0, "Compositing Options", used, "What every effect has, whoever made it", (effect, usize::MAX)) {
        row.number(ui, s, 100.0, &opacity_spec());
    }
}
