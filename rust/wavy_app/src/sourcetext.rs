//! Layer > Text > Source Text Expression (editSourceText) and Layer > Add Counter
//! (addCounter): what a text layer shows, worked out frame by frame.

use crate::modal::ShowModal as _;
use eframe::egui::{self, Color32, RichText};
use wavy_core::edit::{self, Counter};
use wavy_core::project::frame::{expression_problem, Frames};
use wavy_core::project::Wtf8;
use wavy_script::settings;
use wavy_script::V;

use crate::app::State;

/// The Source Text dialog, open now.
pub struct SourceDraft {
    id: Wtf8,
    text: String,
    enabled: bool,
    /// Whether the layer had an expression when it opened: Remove takes it off.
    had: bool,
}

/// The Add Counter dialog, open now: what it counts, and on which text layers.
pub struct CounterDraft {
    counter: Counter,
    layers: Vec<Wtf8>,
}

const HINT: &str = "What the layer shows, worked out every frame. value is the text as typed and time is in seconds; + joins text and numbers. n.toFixed(2), n.toLocaleString() for 1,234,567 or n.toLocaleString(\"id-ID\") for 1.234.567, String(n).padStart(2, \"0\"), timeToTimecode(), and JavaScript's text methods: slice, toUpperCase, replace\u{2026}";

const IDIOMS: [(&str, &str); 11] = [
    ("Count to 1,000 over the layer", "Math.round(linear(time, inPoint, outPoint, 0, 1000)).toLocaleString()"),
    ("Count from a Slider control", "Math.round(effect(\"Counter\")(\"Slider\")).toLocaleString()"),
    ("Seconds since the layer began", "Math.floor(time - inPoint)"),
    ("Clock, minutes and seconds", "var s = Math.floor(time - inPoint);\nMath.floor(s / 60) + \":\" + String(s % 60).padStart(2, \"0\")"),
    ("Countdown from 10", "Math.max(0, Math.ceil(10 - (time - inPoint)))"),
    ("Timecode", "timeToTimecode(time)"),
    ("Typewriter", "value.slice(0, Math.floor((time - inPoint) * 12))"),
    ("Capitals", "value.toUpperCase()"),
    ("The layer's name", "thisLayer.name"),
    (
        "The Main's marker now (lyrics)",
        "var m = thisComp.marker;\nvar n = 0;\nif (m.numKeys > 0) {\n  n = m.nearestKey(time).index;\n  if (m.key(n).time > time) n = n - 1;\n}\nn > 0 ? m.key(n).comment : value",
    ),
    ("Another layer's text", "thisComp.layer(\"Layer Name\").text.sourceText"),
];

fn index_of(s: &State, id: &Wtf8) -> Option<usize> {
    s.scene.layers.iter().position(|l| &l.id == id)
}

/// Layer > Text > Source Text Expression.
pub fn open(s: &mut State) {
    let Some(l) = s.chosen.and_then(|i| s.scene.layers.get(i)).filter(|l| l.kind == "text") else {
        s.status = "Select a text layer: Source Text Expression writes what it shows.".into();
        return;
    };
    let (text, on) = edit::source_text(l);
    let had = !text.is_empty();
    s.dialogs.source_text = Some(SourceDraft { id: l.id.clone(), text: if had { text } else { "value".into() }, enabled: !had || on, had });
}

/// The expression given to layer `li`, as one undo step; false when there is
/// nothing to change.
fn set(s: &mut State, li: usize, expression: &str, on: bool) -> bool {
    let mut tried = (*s.scene.layers[li]).clone();
    if !edit::set_source_text(&mut tried, expression, on) {
        return false;
    }
    s.change(|scene| scene.layers[li] = std::sync::Arc::new(tried));
    true
}

pub fn source_text(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.source_text.take() else { return };
    let Some(li) = index_of(s, &draft.id) else { return };
    let name = s.scene.layers[li].name.to_string();
    let mut open = true;
    let (mut apply, mut remove, mut cancel) = (false, false, false);
    let problem = expression_problem(&Wtf8::from(draft.text.as_str()));
    egui::Window::new(format!("Source Text: {name}")).id(egui::Id::unique("source text")).collapsible(false).open(&mut open).default_width(640.0).show_modal(ctx, |ui| {
        ui.label(HINT);
        let field = ui.add(egui::TextEdit::multiline(&mut draft.text).code_editor().desired_rows(12).desired_width(f32::INFINITY));
        crate::touch::several_lines(&field);
        // What the layer would show at the playhead, as the text is typed.
        match &problem {
            Some(why) => ui.label(RichText::new(why).color(Color32::from_rgb(0xFF, 0x6B, 0x81))),
            None => {
                let t = s.scene.frame - s.scene.layers[li].start;
                let (shown, why) = Frames::new(&s.scene).text_by(li, t, &Wtf8::from(draft.text.as_str()));
                match why {
                    Some(why) => ui.label(RichText::new(format!("{why} -- the layer shows the text as typed")).color(Color32::from_rgb(0xFF, 0xB4, 0x54))),
                    None => ui.label(RichText::new(format!("At the playhead: {}", shown.to_str())).color(Color32::from_rgb(0x40, 0xFF, 0xD0))),
                }
            }
        };
        ui.horizontal(|ui| {
            ui.menu_button("Insert", |ui| {
                for (label, text) in IDIOMS {
                    if ui.button(label).clicked() {
                        // Over the whole of "value", as the field opens with it.
                        if draft.text == "value" {
                            draft.text.clear();
                        }
                        draft.text.push_str(text);
                    }
                }
            });
            ui.checkbox(&mut draft.enabled, "Enabled");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                apply = ui.add_enabled(problem.is_none(), egui::Button::new("Apply")).clicked();
                cancel = ui.button("Cancel").clicked();
                remove = ui.add_enabled(draft.had, egui::Button::new("Remove")).clicked();
            });
        });
    });
    if apply {
        set(s, li, &draft.text, draft.enabled);
    } else if remove {
        set(s, li, "", true);
    } else if open && !cancel {
        s.dialogs.source_text = Some(draft);
    }
}

fn kept(key: &str, fallback: f64) -> f64 {
    match settings::app_get("counter", key) {
        V::Num(v) => v,
        V::Int(v) => f64::from(v),
        V::Str(t) => t.to_string().trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

fn kept_text(key: &str) -> String {
    match settings::app_get("counter", key) {
        V::Str(t) => t.to_string(),
        _ => String::new(),
    }
}

/// Layer > Add Counter.
pub fn open_counter(s: &mut State) {
    let base = Counter::default();
    let counter = Counter {
        from: kept("from", base.from),
        to: kept("to", base.to),
        seconds: kept("seconds", base.seconds),
        decimals: kept("decimals", f64::from(base.decimals)) as i32,
        grouping: (kept("grouping", f64::from(base.grouping)) as i32).clamp(0, 2),
        easing: (kept("easing", f64::from(base.easing)) as i32).clamp(0, 2),
        prefix: kept_text("prefix"),
        suffix: kept_text("suffix"),
    };
    let layers = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "text").map(|i| s.scene.layers[i].id.clone()).collect();
    s.dialogs.counter = Some(CounterDraft { counter, layers });
}

fn remember(c: &Counter) {
    settings::app_set("counter", "from", &V::Num(c.from));
    settings::app_set("counter", "to", &V::Num(c.to));
    settings::app_set("counter", "seconds", &V::Num(c.seconds));
    settings::app_set("counter", "decimals", &V::Num(f64::from(c.decimals)));
    settings::app_set("counter", "grouping", &V::Num(f64::from(c.grouping)));
    settings::app_set("counter", "easing", &V::Num(f64::from(c.easing)));
    settings::app_set("counter", "prefix", &V::Str(c.prefix.as_str().into()));
    settings::app_set("counter", "suffix", &V::Str(c.suffix.as_str().into()));
}

/// A number counting on the text layers picked, or on a new one; how many count.
fn count(s: &mut State, counter: &Counter, ids: &[Wtf8]) -> usize {
    let layers: Vec<usize> = ids.iter().filter_map(|id| index_of(s, id)).collect();
    let group = s.group.clone();
    let mut next = s.scene.clone();
    let made = edit::add_counter(&mut next, &layers, counter, &group);
    if made.is_empty() {
        return 0;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.chosen = Some(made[0]);
    s.picked = made.iter().copied().collect();
    s.keys.clear();
    s.mark();
    made.len()
}

pub fn add_counter(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.counter.take() else { return };
    let mut open = true;
    let (mut done, mut cancel) = (false, false);
    egui::Window::new("Add Counter").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        let c = &mut draft.counter;
        egui::Grid::new("counter").num_columns(2).show(ui, |ui| {
            ui.label("From");
            ui.add(crate::params::DialogNumber::new(&mut c.from).range(-1e12..=1e12).max_decimals(3).first());
            ui.end_row();
            ui.label("To");
            ui.add(crate::params::DialogNumber::new(&mut c.to).range(-1e12..=1e12).max_decimals(3));
            ui.end_row();
            ui.label("Counts for");
            ui.add(crate::params::DialogNumber::new(&mut c.seconds).range(0.0..=3600.0).speed(0.5).fixed_decimals(2).suffix(" s").special("the layer's length"));
            ui.end_row();
            ui.label("Decimals");
            ui.add(crate::params::DialogNumber::new(&mut c.decimals).range(0..=6));
            ui.end_row();
            ui.label("Digits");
            let digits = ["1,234,567.89", "1.234.567,89", "1234567.89"];
            egui::ComboBox::from_id_salt("counter digits").selected_text(digits[c.grouping as usize]).show_ui(ui, |ui| {
                for (i, label) in digits.iter().enumerate() {
                    ui.selectable_value(&mut c.grouping, i as i32, *label);
                }
            });
            ui.end_row();
            ui.label("Pace");
            let paces = ["Steady", "Slows into the last number", "Eases in and out"];
            egui::ComboBox::from_id_salt("counter pace").selected_text(paces[c.easing as usize]).show_ui(ui, |ui| {
                for (i, label) in paces.iter().enumerate() {
                    ui.selectable_value(&mut c.easing, i as i32, *label);
                }
            });
            ui.end_row();
            ui.label("Before it");
            ui.text_edit_singleline(&mut c.prefix);
            ui.end_row();
            ui.label("After it");
            ui.text_edit_singleline(&mut c.suffix);
            ui.end_row();
        });
        let who = match draft.layers.len() {
            0 => "A new text layer counts, from the playhead on.",
            1 => "The selected text layer counts.",
            _ => "The selected text layers count.",
        };
        ui.label(format!("{who} The number is a Slider control named Counter: key it again, or drive it with an expression."));
        match crate::modal::ok_cancel(ui, "OK") {
            Some(true) => done = true,
            Some(false) => cancel = true,
            None => {}
        }
    });
    if done {
        remember(&draft.counter);
        let counted = count(s, &draft.counter, &draft.layers);
        s.status = if counted == 0 {
            "Nothing to count on.".into()
        } else {
            format!("Counting on {counted} layer{}. Layer > Text > Source Text Expression shows how the number is written.", if counted == 1 { "" } else { "s" })
        };
    } else if open && !cancel {
        s.dialogs.counter = Some(draft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_counts_and_the_expression_is_taken_off_again() {
        let mut s = State::for_tests();
        let counter = Counter { from: 0.0, to: 1000.0, seconds: 1.0, easing: 0, prefix: "Rp ".into(), grouping: 1, ..Counter::default() };
        assert_eq!(count(&mut s, &counter, &[]), 1);
        let fps = s.scene.fps as f64;
        let start = s.scene.layers[0].start;
        let at = |s: &State, frame: f64| Frames::new(&s.scene).shown_text(0, frame - start).to_str().into_owned();
        assert_eq!(at(&s, start), "Rp 0");
        assert_eq!(at(&s, start + fps), "Rp 1.000");
        assert!(set(&mut s, 0, "\"On\"", false));
        assert_eq!(at(&s, start), "0");
        assert!(set(&mut s, 0, "\"On\"", true));
        assert_eq!(at(&s, start), "On");
        assert!(!set(&mut s, 0, "\"On\"", true));
        assert!(set(&mut s, 0, "", true));
        assert_eq!(edit::source_text(&s.scene.layers[0]), (String::new(), true));
    }
}
