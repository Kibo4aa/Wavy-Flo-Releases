//! The open Text Animation's settings (setupCharacterAnimation's body), on the
//! parameter kit's lines in Effect Setting: In and Out with their keyframe icons, how the letters
//! follow one another, then a fold for each part -- Range, Transform In and
//! Out, Color, Behavior, Handwriting, Scramble and Roll, Wiggle -- and Animate
//! In and Animate Out under them.

use std::sync::Arc;

use eframe::egui::{self, Pos2, Rect, Vec2};
use wavy_core::edit;
use wavy_core::keys;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, text_animation_curve, Color, Json, Layer, Wtf8};

use crate::app::State;
use crate::keying;
use crate::params::{self, buttons, rows, Num};

/// The names give way to the widest value of the lines, the lists'.
const LISTS: f32 = 100.0;

const STRAY: &str = "How far from where it would otherwise be each character may stray.";

const AMOUNT_IDIOMS: [(&str, &str); 7] = [
    ("Every Other One", "textIndex % 2 ? selectorValue : 0"),
    ("A Wave Running Along", "selectorValue * (0.5 + 0.5 * Math.sin(time * 5 - textIndex * 0.7))"),
    ("Random for Each, Held", "seedRandom(textIndex, true); random(0, selectorValue)"),
    ("Drifting", "selectorValue * (0.5 + 0.5 * noise(time * 2 + textIndex * 7))"),
    ("More Towards the Ends", "selectorValue * Math.abs(2 * (textIndex - 1) / Math.max(1, textTotal - 1) - 1)"),
    ("First and Last Only", "textIndex == 1 || textIndex == textTotal ? selectorValue : 0"),
    ("Following a Slider", "selectorValue * thisComp.layer(\"Layer Name\").effect(\"Slider Control\")(\"Slider\") / 100"),
];

const AMOUNT_HELP: &str = "How much of the animation reaches each letter, word or line, from 0 to 100, worked out by an expression for each one: textIndex is its number from 1, textTotal how many there are, selectorValue (or value) what the Range gives it; random() and wiggle() go their own way for each. Held at In 0, an Amount that changes with time keeps the letters moving. Empty: the Range alone.";

/// The lines of one layer's edited animation, at `depth` folds deep.
struct Lines<'a> {
    s: &'a mut State,
    li: usize,
    depth: usize,
}

/// The Wiggle's settings that only shape it (After Effects' Wiggly selector,
/// beyond the C++'s): asking for one does not turn the animation on, as an amount
/// or a Speed does.
const WIGGLE_SHAPE: [&str; 7] = ["wiggleCorrelation", "wiggleTemporalPhase", "wiggleSpatialPhase", "wiggleLock", "wiggleSeed", "wiggleMin", "wiggleMax"];

/// One setting of the edited animation, as the panel's `change` makes it: a
/// wiggle belongs to the animation, so asking for one turns it on.
fn change(s: &mut State, li: usize, key: &str, value: Json) {
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let wiggles = key.starts_with("wiggle") && !WIGGLE_SHAPE.contains(&key) && value.to_double(0.0) != 0.0;
    l.character_animation.insert(key, value);
    if wiggles {
        turn_on(l);
    }
}

fn turn_on(l: &mut Layer) {
    l.character_animation.insert("enabled", Json::Bool(true));
}

/// Whether a fold of the settings is open, remembered for every project.
fn open(s: &mut State, key: &'static str, initially: bool) -> bool {
    *s.text_anim.folds.entry(key).or_insert_with(|| wavy_script::settings::app_bool("textAnimationGroups", key).unwrap_or(initially))
}

impl Lines<'_> {
    fn layer(&self) -> &Layer {
        &self.s.scene.layers[self.li]
    }

    fn value(&self, key: &str, rest: f64) -> f64 {
        self.layer().character_animation.get(key).map_or(rest, |v| v.to_double(rest))
    }

    fn flag(&self, key: &str) -> bool {
        self.layer().character_animation.bool_or(key, false)
    }

    fn words(&self, key: &str) -> String {
        self.layer().character_animation.text(key).to_string()
    }

    fn line(&self, ui: &mut egui::Ui, name: &str, help: &str, key: Option<rows::Key>) -> (Rect, rows::Press) {
        rows::line_reserve(ui, self.depth, name, help, key, LISTS)
    }

    fn number(&mut self, ui: &mut egui::Ui, name: &str, key: &str, rest: f64, range: (f64, f64), step: f64, unit: &str, help: &str) {
        let mut v = self.value(key, rest);
        let (at, _) = self.line(ui, name, help, None);
        let li = self.li;
        let spec = Num::new(range.0, range.1).step(step).decimals(if step >= 1.0 { 1 } else { 2 }).suffix(unit);
        // Rotations and flips turn; a skew's degrees do not.
        let spec = if unit == "\u{b0}" && range.1 - range.0 >= 360.0 { spec.angle() } else { spec };
        let e = rows::value(ui, at, ("text anim", key), |ui| params::number(ui, ("text anim", li, key), &mut v, &spec));
        params::apply(self.s, e, |s| change(s, li, key, Json::Double(v)));
    }

    /// Position's X and Y on one line, as the Timeline writes a point.
    fn position(&mut self, ui: &mut egui::Ui, keys: [&str; 2], rest: [f64; 2], help: &str) {
        let mut v = [self.value(keys[0], rest[0]), self.value(keys[1], rest[1])];
        let (at, _) = self.line(ui, "Position", help, None);
        let li = self.li;
        let spec = Num::new(-10000.0, 10000.0).decimals(1);
        let done = rows::value(ui, at, ("text anim", keys[0]), |ui| params::transform::values(ui, ("text anim", li, keys[0]), &mut v, &[spec], None, 0.0));
        params::apply(self.s, done.edit, |s| change(s, li, keys[done.which], Json::Double(v[done.which])));
    }

    fn choice(&mut self, ui: &mut egui::Ui, name: &str, key: &str, items: &[&str], help: &str) {
        let mut chosen = (self.value(key, 0.0).max(0.0) as usize).min(items.len() - 1);
        let (at, _) = self.line(ui, name, "", None);
        let li = self.li;
        let e = rows::choice(ui, at, ("text anim", li, key), &mut chosen, items, help);
        params::apply(self.s, e, |s| change(s, li, key, Json::Integer(chosen as i64)));
    }

    /// A switch; `drives` for one with nothing to move it but the animation,
    /// which asking for it turns on.
    fn check(&mut self, ui: &mut egui::Ui, name: &str, key: &str, help: &str, drives: bool) {
        let mut on = self.flag(key);
        let (at, _) = self.line(ui, name, help, None);
        let li = self.li;
        let e = rows::value(ui, at, ("text anim", key), |ui| params::check(ui, &mut on, ""));
        params::apply(self.s, e, |s| {
            change(s, li, key, Json::Bool(on));
            if drives && on {
                turn_on(Arc::make_mut(&mut s.scene.layers[li]));
            }
        });
    }

    /// In or Out (Strength In and Out, the layer's own curves), with its
    /// keyframe icon.
    fn strength(&mut self, ui: &mut egui::Ui, name: &str, index: usize, help: &str, key_tip: &str) {
        let li = self.li;
        let t = self.s.scene.frame - self.layer().start;
        let icon = keying::of_properties(self.layer(), &[index], key_tip);
        let driven = icon.expression == rows::Expression::On;
        let mut v = Frames::new(&self.s.scene).value(li, index as i32, t);
        let (at, press) = self.line(ui, name, help, Some(icon));
        keying::press_properties(self.s, li, press, &[index]);
        let spec = Num::new(0.0, 100.0).step(1.0).decimals(1).suffix(" %");
        let spec = if driven { spec.ink(rows::EXPRESSION) } else { spec };
        let e = rows::value(ui, at, ("text anim strength", index), |ui| params::number(ui, ("text anim strength", li, index), &mut v, &spec));
        params::apply(self.s, e, |s| {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            if let Some(p) = l.at_mut(index) {
                if p.keys.len() == 0 {
                    p.base = v;
                } else {
                    p.keys.edit(|list| keys::set(list, t, v));
                }
            }
            turn_on(l);
        });
    }

    /// A number of the Range: keyed, its keys are a curve of the animation's
    /// own, which stays with it whichever one is edited.
    fn keyed(&mut self, ui: &mut egui::Ui, name: &str, key: &str, curve: &str, rest: f64, range: (f64, f64), help: &str) {
        let li = self.li;
        let id = text_animation_curve(&edit::text_animator_uid(&self.layer().character_animation), curve);
        let t = self.s.scene.frame - self.layer().start;
        let at = self.layer().find_extra(&id);
        let plain = self.value(key, rest);
        let mut v = at.map_or(plain, |i| Frames::new(&self.s.scene).value(li, i as i32, t));
        let tip = format!("Animate {name}. With this on, changing it sets a keyframe at the playhead.");
        let icon = keying::of_curves(self.layer(), std::slice::from_ref(&id), &tip);
        let driven = icon.expression == rows::Expression::On;
        let (at_value, press) = self.line(ui, name, help, Some(icon));
        if press != rows::Press::None {
            // Back to one value: the one it has here.
            keying::press(self.s, li, press, name, &[(id.clone(), v)], |l, v| l.character_animation.insert(key, Json::Double(v[0])));
            if matches!(press, rows::Press::Keys | rows::Press::KeyHere) && self.layer().find_extra(&id).is_some() {
                turn_on(Arc::make_mut(&mut self.s.scene.layers[li]));
            }
            return;
        }
        let spec = Num::new(range.0, range.1).step(1.0).decimals(1).suffix(" %");
        let spec = if driven { spec.ink(rows::EXPRESSION) } else { spec };
        let e = rows::value(ui, at_value, ("text anim", key), |ui| params::number(ui, ("text anim", li, key), &mut v, &spec));
        params::apply(self.s, e, |s| match at {
            Some(i) => {
                if let Some(p) = Arc::make_mut(&mut s.scene.layers[li]).at_mut(i) {
                    keying::write(p, t, v);
                }
            }
            None => change(s, li, key, Json::Double(v)),
        });
    }

    /// Range Amount: the expression as kept, with amounts to start from.
    fn amount(&mut self, ui: &mut egui::Ui) {
        let (at, _) = self.line(ui, "Amount", AMOUNT_HELP, None);
        let kept = self.words("rangeExpression");
        let li = self.li;
        // The box takes what the value column has, Insert at its end.
        let right = at.right() - 7.0;
        let button = Rect::from_min_max(Pos2::new((right - 56.0).max(at.left() + 40.0), at.top()), Pos2::new(right.max(at.left() + 96.0), at.bottom()));
        let text = Rect::from_min_max(at.min, Pos2::new(button.left() + 1.0, at.bottom()));
        let mut given = params::field(ui, text, ("range amount", li), &kept, "Expression");
        let insert = buttons::push_at(ui, button, "Insert", "Amounts to start from");
        egui::Popup::menu(&insert).show(|ui| {
            for (name, code) in AMOUNT_IDIOMS {
                if ui.button(name).on_hover_text(code).clicked() {
                    given = Some(code.to_string());
                }
            }
            ui.separator();
            if ui.button("The Range Alone").clicked() {
                given = Some(String::new());
            }
        });
        if let Some(text) = given {
            set_range_amount(self.s, li, text.trim());
        }
    }

    /// The characters Custom picks from; typing them chooses Custom.
    fn custom(&mut self, ui: &mut egui::Ui) {
        let help = "The characters Custom picks from, typed in a row. Typing them chooses Custom.";
        let (at, _) = self.line(ui, "Custom", help, None);
        let kept = self.words("scrambleChars");
        let li = self.li;
        let rect = Rect::from_min_size(at.min, Vec2::new(at.width().min(108.0), at.height()));
        let Some(typed) = params::field(ui, rect, ("scramble characters", li), &kept, "Characters for Custom") else { return };
        if typed != kept {
            let custom = !typed.trim().is_empty() && self.value("scrambleSet", 0.0) as i64 != 7;
            self.s.change(|scene| {
                let a = &mut Arc::make_mut(&mut scene.layers[li]).character_animation;
                a.insert("scrambleChars", Json::String(Wtf8::from(typed.as_str())));
                if custom {
                    a.insert("scrambleSet", Json::Integer(7));
                }
            });
        }
    }

    /// The colour the letters take on while they are out of place.
    fn fill_color(&mut self, ui: &mut egui::Ui) {
        let help = "The colour the letters take on while they are out of place.";
        let (at, _) = self.line(ui, "Fill Color", help, None);
        let li = self.li;
        let kept = self.words("fillColor");
        let mut rgba = Color::from_str(if kept.is_empty() { "#FF4FA3" } else { &kept }).rgba_f();
        let e = rows::value(ui, at, "text anim colour", |ui| params::swatch(ui, ("text anim colour", li), &mut rgba, "", ("Text Animation Color", false)));
        params::apply(self.s, e, |s| {
            let [r, g, b, _] = rgba.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
            change(s, li, "fillColor", Json::String(Wtf8::from(format!("#{r:02x}{g:02x}{b:02x}"))));
            let a = &s.scene.layers[li].character_animation;
            if a.double_or("colorAmount", 0.0) <= 0.0 {
                change(s, li, "colorAmount", Json::Integer(100));
            }
        });
    }

    /// A fold of one part; its lines go a level deeper.
    fn fold(&mut self, ui: &mut egui::Ui, title: &str, key: &'static str, initially: bool, body: impl FnOnce(&mut egui::Ui, &mut Lines)) {
        let shown = open(self.s, key, initially);
        if rows::heading_at(ui, self.depth, title, shown, "") {
            self.s.text_anim.folds.insert(key, !shown);
            wavy_script::settings::app_set("textAnimationGroups", key, &wavy_script::V::from(!shown));
        }
        if shown {
            self.depth += 1;
            body(ui, self);
            self.depth -= 1;
        }
    }
}

/// Range Amount kept as typed; one that cannot be worked out says why, and the
/// Range alone stands in until it is mended.
fn set_range_amount(s: &mut State, li: usize, typed: &str) {
    let l = &s.scene.layers[li];
    if l.kind != "text" || l.character_animation.text("rangeExpression").to_str() == typed {
        return;
    }
    s.change(|scene| {
        let a = &mut Arc::make_mut(&mut scene.layers[li]).character_animation;
        if typed.is_empty() {
            a.remove("rangeExpression");
        } else {
            a.insert("rangeExpression", Json::String(Wtf8::from(typed)));
        }
    });
    if typed.is_empty() {
        s.status = "Amount: the Range alone reaches the letters again.".into();
        return;
    }
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    let total = l.text.len16().max(1) as i32;
    let tried = Frames::new(&s.scene).selector_amount(li, &Wtf8::from(typed), t, 1, total, 100.0);
    s.status = match tried {
        Err(why) => format!("Amount: {why}. The Range alone stands in until it is mended."),
        Ok(_) => "Amount: each letter, word or line takes its own share now.".into(),
    };
}

/// Animate In or Out: two keys, from nothing to all the way, twenty frames from
/// the playhead.
fn animate(s: &mut State, li: usize, index: usize) {
    let l = &s.scene.layers[li];
    let last = (l.duration - 1.0).max(0.0);
    let local = (s.scene.frame.round() - l.start).clamp(0.0, last);
    let end = last.min(local + 20.0);
    if end <= local {
        s.status = "Move the playhead before the last frame of the layer.".into();
        return;
    }
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        turn_on(l);
        if let Some(p) = l.at_mut(index) {
            p.keys.edit(|list| {
                list.clear();
                keys::set(list, local, 0.0);
                keys::set(list, end, 100.0);
                list.keys_mut()[0].ease = keys::Ease { kind: keys::KIND_EASE_IN_OUT, name: 0 };
            });
        }
        l.expanded = true;
    });
    s.status = "Strength has two keyframes. Edit Strength In/Out in the timeline or graph; Delay controls the interval between characters.".into();
}

/// The settings of layer `li`'s edited animation, a level under its heading.
pub(crate) fn show(ui: &mut egui::Ui, s: &mut State, li: usize) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let mut lines = Lines { s, li, depth: 1 };
    lines.strength(ui, "In", slot::STRENGTH_IN, "How far the letters have come in: 0 is all the way out of place, 100 is in place.", "Animate In. With this on, changing In sets a keyframe at the playhead.");
    lines.strength(ui, "Out", slot::STRENGTH_OUT, "How far the letters have gone out: 0 is still in place, 100 is all the way gone.", "Animate Out. With this on, changing Out sets a keyframe at the playhead.");
    lines.number(ui, "Delay", "delay", 2.0, (0.0, 100.0), 0.1, " frames", "Frames between one character starting and the next.");
    lines.number(ui, "Out Delay", "outDelay", 2.0, (0.0, 100.0), 0.1, " frames", "Frames between one character leaving and the next.");
    lines.choice(ui, "Direction", "order", &["Left \u{2192} right", "Right \u{2192} left", "Top \u{2192} bottom", "Bottom \u{2192} top", "Center \u{2192} edges", "Edges \u{2192} center", "Random"], "");
    lines.choice(
        ui,
        "Mode",
        "mode",
        &["Normal", "Random", "ZigZag"],
        "Random and ZigZag give each letter one move: Position or Scale, never both.\nPosition and Rotation say how much; the way is each letter's: Y 100 sends\nsome to 100, others to -100. Random: up, down, to the side or Scale (as typed),\nevery few letters each once, and Rotation on letters picked at random.\nZigZag: Position and Scale by turns, each the other way every other time.",
    );
    lines.number(ui, "Seed", "seed", 1.0, (0.0, 10000.0), 1.0, "", "Another number, another random order.");
    lines.choice(ui, "Based On", "basedOn", &["Characters", "Words", "Lines"], "");

    lines.fold(ui, "Range", "range", false, |ui, l| {
        l.keyed(ui, "Start", "rangeStart", "Range Start", 0.0, (0.0, 100.0), "Where the part of the text this animation reaches begins: 0 is the first letter, word or line.");
        l.keyed(ui, "End", "rangeEnd", "Range End", 100.0, (0.0, 100.0), "Where the part of the text this animation reaches ends: 100 is the last letter, word or line.");
        l.keyed(ui, "Offset", "rangeOffset", "Range Offset", 0.0, (-100.0, 100.0), "Slides the whole Range along the text. Key it to sweep the animation across the letters.");
        l.choice(ui, "Shape", "rangeShape", &["Square", "Ramp Up", "Ramp Down", "Triangle", "Round", "Smooth"], "");
        l.amount(ui);
    });
    lines.fold(ui, "Transform In", "in", true, |ui, l| {
        l.position(ui, ["x", "y"], [0.0, 80.0], "");
        l.number(ui, "Scale", "scale", 100.0, (0.0, 1000.0), 1.0, " %", "");
        l.number(ui, "Rotation", "rotation", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "");
        l.number(ui, "Opacity", "opacity", 0.0, (0.0, 100.0), 1.0, " %", "");
        l.number(ui, "Blur", "blur", 0.0, (0.0, 500.0), 1.0, " px", "How soft each letter is while out of place: sharp once it has arrived.");
        l.number(ui, "Tracking", "tracking", 0.0, (-500.0, 1000.0), 1.0, " px", "Extra room between the letters of a line while out of place: they draw together as they arrive.");
        l.number(ui, "Skew", "skew", 0.0, (-85.0, 85.0), 1.0, "\u{b0}", "How far each letter leans while out of place.");
        l.number(ui, "Flip X", "flipX", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far each letter is turned over, its top towards you, while out of place: seen in depth.");
        l.number(ui, "Flip Y", "flipY", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far each letter is turned about its upright, like a card, while out of place: seen in depth.");
        l.number(ui, "Position Z", "positionZ", 0.0, (-100000.0, 100000.0), 1.0, " px", "How far in depth each letter is while out of place, seen from 2000 px: above 0 farther away, smaller and drawn in towards the text's middle; below 0 nearer and larger -- at -2000 it has reached your eye and is not seen. It goes on towards you as it leaves.");
    });
    lines.fold(ui, "Transform Out", "out", false, |ui, l| {
        l.check(ui, "Separate Out", "separateOut", "Leave with a transform of its own instead of the In one reversed.", false);
        // Only while there is an Out of its own do these do anything.
        if !l.flag("separateOut") {
            return;
        }
        l.position(ui, ["outX", "outY"], [0.0, -80.0], "Where each character goes as it leaves.");
        l.number(ui, "Scale", "outScale", 100.0, (0.0, 1000.0), 1.0, " %", "How big each character is as it leaves.");
        l.number(ui, "Rotation", "outRotation", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far each character turns as it leaves.");
        l.number(ui, "Opacity", "outOpacity", 0.0, (0.0, 100.0), 1.0, " %", "How much of each character is left as it goes.");
        l.number(ui, "Blur", "outBlur", 0.0, (0.0, 500.0), 1.0, " px", "How soft each letter turns as it leaves.");
        l.number(ui, "Tracking", "outTracking", 0.0, (-500.0, 1000.0), 1.0, " px", "How far the letters of a line spread as they leave.");
        l.number(ui, "Skew", "outSkew", 0.0, (-85.0, 85.0), 1.0, "\u{b0}", "How far each letter leans as it leaves.");
        l.number(ui, "Flip X", "outFlipX", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far each letter turns over as it leaves.");
        l.number(ui, "Flip Y", "outFlipY", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far each letter turns like a card as it leaves.");
        l.number(ui, "Position Z", "outPositionZ", 0.0, (-100000.0, 100000.0), 1.0, " px", "How far in depth each letter goes as it leaves: above 0 away from you, below 0 towards you.");
    });
    lines.fold(ui, "Color", "color", false, |ui, l| {
        l.fill_color(ui);
        l.number(ui, "Amount", "colorAmount", 0.0, (0.0, 100.0), 1.0, " %", "How much of the colour the letters carry while out of place. 0 leaves their own colour.");
    });
    lines.fold(ui, "Behavior", "behavior", false, |ui, l| {
        l.check(ui, "Pop In / Out", "pop", "Overshoot a little and settle, as if popping into place.", false);
    });
    lines.fold(ui, "Handwriting", "handwriting", false, |ui, l| {
        l.check(ui, "Write the Letters On", "write", "A pen draws the letters: In strength is how far it has got.", true);
        l.number(ui, "Nib Size", "writeNib", 115.0, (20.0, 400.0), 1.0, " %", "How wide the nib is, against how thick the letter is where the pen has reached. A hundred is exactly as thick; below that the ink is laid down in a thinner line than the letter, above it the pen covers the letter a little ahead of itself.");
    });
    lines.fold(ui, "Scramble and Roll", "scramble", false, |ui, l| {
        l.check(ui, "Scramble Letters", "scramble", "While a letter is out of place it shows other characters, a new one every few frames, and becomes itself as it arrives: a text decoding itself.", true);
        l.choice(ui, "Characters", "scrambleSet", &["Same Kind", "Letters", "Letters & Digits", "Digits", "Binary", "Symbols", "From the Text", "Custom"], "What a scrambling or rolling letter shows -- a rolling one goes through them in this order. Same Kind keeps to the letter's kind: a capital for a capital, a digit for a digit, and the text's own letters for Japanese and other scripts.");
        l.number(ui, "Rate", "scrambleRate", 15.0, (0.1, 60.0), 1.0, " /s", "How many times a second each scrambling letter changes.");
        l.custom(ui);
        l.check(ui, "Roll Letters", "roll", "While a letter is out of place it shows the character Places before it among the Characters -- an X for an A at 3 -- and rolls through the ones between to land on itself, as the wheels of a counter do; on its way out it rolls on past itself. Shown in place of Scramble where both are on.", true);
        l.number(ui, "Places", "rollSteps", 10.0, (-200.0, 200.0), 1.0, "", "How many characters away a letter starts, all the way out of place: the more, the faster it rolls. Below zero it rolls the other way.");
    });
    // Speed is the switch: at zero there is no wiggle.
    lines.fold(ui, "Wiggle", "wiggle", false, |ui, l| {
        l.number(ui, "Speed", "wiggleSpeed", 0.0, (0.0, 60.0), 0.1, " /s", "How many times a second each character wanders to a new place. Zero turns the wiggle off.");
        l.number(ui, "Posterize", "wigglePosterize", 0.0, (0.0, 60.0), 1.0, " steps/s", "Jump between values this many times a second instead of drifting between them. Zero drifts smoothly.");
        l.number(ui, "Position", "wigglePosition", 0.0, (0.0, 10000.0), 1.0, " px", STRAY);
        l.number(ui, "Scale", "wiggleScale", 0.0, (0.0, 1000.0), 1.0, " %", STRAY);
        l.number(ui, "Rotation", "wiggleRotation", 0.0, (0.0, 3600.0), 1.0, "\u{b0}", STRAY);
        l.number(ui, "Opacity", "wiggleOpacity", 0.0, (0.0, 100.0), 1.0, " %", STRAY);
        // After Effects' Wiggly selector, past the C++'s: the letters together, on in
        // their wander, another wander, and between what amounts it goes.
        l.number(ui, "Correlation", "wiggleCorrelation", 0.0, (0.0, 100.0), 1.0, " %", "How much the characters wander as one: 0 each on its own, 100 all together. In between, each goes that share of the way to the wander they share.");
        l.number(ui, "Temporal Phase", "wiggleTemporalPhase", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How far on in its wander every character is: 360\u{b0} is one whole wiggle. It starts the wander somewhere else without changing it.");
        l.number(ui, "Spatial Phase", "wiggleSpatialPhase", 0.0, (-3600.0, 3600.0), 1.0, "\u{b0}", "How much further on each character is than the one before it, in the order Direction gives: 360\u{b0} is one whole wiggle. With Correlation at 100 a wave runs along the text.");
        l.check(ui, "Lock Dimensions", "wiggleLock", "Position's X and Y wander as one, along the diagonal, instead of each on its own.", false);
        l.number(ui, "Random Seed", "wiggleSeed", 0.0, (0.0, 10000.0), 1.0, "", "Another number, another wander. The animation's own Seed does not change.");
        l.number(ui, "Min Amount", "wiggleMin", -100.0, (-1000.0, 1000.0), 1.0, " %", "The least the wander reaches, as a share of the amounts above: -100 is as far one way as they say.");
        l.number(ui, "Max Amount", "wiggleMax", 100.0, (-1000.0, 1000.0), 1.0, " %", "The most the wander reaches: 100 is as far the other way as the amounts say. 0 and 100 keep it to one side.");
    });

    // Animate In and Animate Out, side by side (FxButtons).
    let row = rows::wide(ui, 1, 20.0);
    let width = ((row.width() - 6.0) / 2.0).max(40.0);
    for (k, (name, index)) in [("Animate In", slot::STRENGTH_IN), ("Animate Out", slot::STRENGTH_OUT)].into_iter().enumerate() {
        let at = Rect::from_min_size(Pos2::new(row.left() + k as f32 * (width + 6.0), row.top()), Vec2::new(width, row.height()));
        if buttons::push_at(ui, at, name, "").clicked() {
            animate(s, li, index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    fn state() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            wavy_core::edit::add_layer(scene, "text", &Wtf8::new());
        });
        s
    }

    /// Animate In: two keys from the playhead, 0 to 100 over twenty frames,
    /// eased; on the last frame it says why it cannot.
    #[test]
    fn animate_in_lays_two_keys_from_the_playhead() {
        let mut s = state();
        s.scene.frame = 12.0;
        animate(&mut s, 0, slot::STRENGTH_IN);
        let l = &s.scene.layers[0];
        assert!(l.character_animation.bool_or("enabled", false) && l.expanded);
        let keys = l.p[slot::STRENGTH_IN].keys.keys();
        assert_eq!(keys.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), vec![(12.0, 0.0), (32.0, 100.0)]);
        assert_eq!(wavy_core::keys::ease_name(keys[0].ease), "easeInOut");
        s.scene.frame = l.start + l.duration;
        animate(&mut s, 0, slot::STRENGTH_OUT);
        assert!(s.scene.layers[0].p[slot::STRENGTH_OUT].keys.len() == 0, "{}", s.status);
        assert!(s.status.starts_with("Move the playhead"), "{}", s.status);
    }

    /// What only shapes the wiggle (Correlation, Phase, Seed, Lock Dimensions, Min
    /// and Max Amount) is kept but does not turn the animation on, as an amount does.
    #[test]
    fn shaping_the_wiggle_does_not_turn_the_animation_on() {
        let mut s = state();
        let on = |s: &State| s.scene.layers[0].character_animation.bool_or("enabled", false);
        for (key, value) in [
            ("wiggleCorrelation", Json::Double(60.0)),
            ("wiggleTemporalPhase", Json::Double(90.0)),
            ("wiggleSpatialPhase", Json::Double(30.0)),
            ("wiggleLock", Json::Bool(true)),
            ("wiggleSeed", Json::Integer(4)),
            ("wiggleMin", Json::Double(-50.0)),
            ("wiggleMax", Json::Double(10.0)),
        ] {
            change(&mut s, 0, key, value);
        }
        assert!(!on(&s));
        let a = &s.scene.layers[0].character_animation;
        assert_eq!((a.double_or("wiggleCorrelation", 0.0), a.double_or("wiggleMax", 100.0), a.bool_or("wiggleLock", false)), (60.0, 10.0, true));
        change(&mut s, 0, "wigglePosition", Json::Double(10.0));
        assert!(on(&s));
    }

    /// Asking for a wiggle turns the animation on; a wiggle of zero does not.
    #[test]
    fn a_wiggle_turns_the_animation_on() {
        let mut s = state();
        let on = |s: &State| s.scene.layers[0].character_animation.bool_or("enabled", false);
        change(&mut s, 0, "wiggleSpeed", Json::Double(0.0));
        assert!(!on(&s));
        change(&mut s, 0, "wiggleSpeed", Json::Double(2.0));
        assert!(on(&s));
    }
}
