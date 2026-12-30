//! Effect > Try Variations: the chosen layer's effect as it is in the middle,
//! round it eight pictures with its controls moved a little each way; the one
//! picked is put on the layer, or tried again from.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui;
use wavy_core::project::{Color, Json, Layer, Object, Scene, Wtf8};
use wavy_render::packs::{self, PackEffect};
use wavy_sdk::{WFX_BOOL, WFX_CHOICE, WFX_COLOR, WFX_FLOAT, WFX_PARAM_ANGLE};

use crate::app::State;
use crate::effects::curve_id;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Number,
    Switch,
    List,
    Colour,
}

/// A control of an effect a variation may move (variedControls).
#[derive(Clone, Debug)]
pub struct Varied {
    pub id: String,
    pub label: String,
    pub kind: Kind,
    pub minimum: f64,
    pub maximum: f64,
    pub initial: f64,
    pub step: f64,
    /// A number that goes round (degrees).
    pub angle: bool,
    pub initial_colour: [f64; 4],
}

/// The wipes' sliders, layer properties before the wipes moved into a pack.
fn legacy(effect: &str, id: &str) -> bool {
    matches!((effect, id), ("Linear Wipe", "completion" | "angle" | "feather") | ("Radial Wipe", "completion" | "start" | "feather"))
}

fn c_text(p: *const std::ffi::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a pack's description, its strings its own statics.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The controls of the pack effect on `l`: its numbers, switches, lists and
/// colours, less the keyed ones -- their keys say what they are at each frame. (None of
/// another of an effect drawn here, as its first has none.)
pub fn controls(l: &Layer, e: &PackEffect) -> Vec<Varied> {
    let mut made = Vec::new();
    if packs::drawn_here(e) {
        return made;
    }
    for p in packs::parameters(&e.api) {
        let kind = match p.kind {
            WFX_FLOAT => Kind::Number,
            WFX_BOOL => Kind::Switch,
            WFX_CHOICE => Kind::List,
            WFX_COLOR => Kind::Colour,
            _ => continue,
        };
        let id = c_text(p.id);
        if id.is_empty() || legacy(&e.id, &id) || l.find_extra(&curve_id(&e.id, &id)).is_some() {
            continue;
        }
        let label = c_text(p.label);
        let c = Varied {
            label: if label.is_empty() { id.clone() } else { label },
            id,
            kind,
            minimum: f64::from(p.minimum),
            maximum: f64::from(p.maximum),
            initial: f64::from(p.initial),
            step: f64::from(p.step),
            angle: p.flags & WFX_PARAM_ANGLE != 0,
            initial_colour: p.initial_color.map(f64::from),
        };
        if c.kind != Kind::Colour && !(c.maximum > c.minimum) {
            continue;
        }
        made.push(c);
    }
    made
}

/// Hue (-1 for a grey), saturation and value, each 0 to 1.
fn hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d <= 1e-12 {
        return (-1.0, 0.0, max);
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, d / max, max)
}

fn rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A colour setting as kept, or the control's own.
fn colour_of(stored: Option<&Json>, c: &Varied) -> [f64; 4] {
    stored
        .filter(|v| matches!(v, Json::String(_)))
        .map(|v| Color::from_name(&v.to_text().utf16()))
        .filter(|c| c.valid)
        .map_or(c.initial_colour, |x| x.rgba_f().map(f64::from))
}

/// Uniform draws from a seed (splitmix64).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// effectVariation: `base` with each control moved up to `spread` (0 to 1).
pub fn variation(controls: &[Varied], base: &Object, spread: f64, switches: bool, seed: u64) -> Object {
    let spread = spread.clamp(0.0, 1.0);
    let mut varied = base.clone();
    if !(spread > 0.0) {
        return varied;
    }
    let mut dice = Dice(seed);
    for c in controls {
        // Three draws for every control, whatever it is: what one control does
        // never moves the draws of those after it.
        let (a, b, d) = (2.0 * dice.next() - 1.0, dice.next(), dice.next());
        let stored = base.get(&c.id);
        if c.kind == Kind::Colour {
            let colour = colour_of(stored, c);
            let (mut hue, mut saturation, mut value) = hsv(colour[0], colour[1], colour[2]);
            if hue < 0.0 {
                hue = d; // a grey has no hue of its own: any, as it takes on some colour
            }
            hue = (hue + 0.25 * spread * a + 1.0) % 1.0;
            saturation = (saturation + 0.4 * spread * (2.0 * b - 1.0)).clamp(0.0, 1.0);
            value = (value + 0.4 * spread * (2.0 * d - 1.0)).clamp(0.0, 1.0);
            let [r, g, bl] = rgb(hue, saturation, value);
            let name = format!("#{:02x}{:02x}{:02x}{:02x}", byte(colour[3]), byte(r), byte(g), byte(bl));
            varied.insert(&c.id, Json::String(Wtf8::from(name.as_str())));
            continue;
        }
        let mut x = match stored {
            Some(Json::Bool(b)) => f64::from(u8::from(*b)),
            Some(v) => v.to_double(c.initial),
            None => c.initial,
        };
        if !x.is_finite() {
            x = c.initial;
        }
        x = x.clamp(c.minimum, c.maximum);
        if c.kind == Kind::Number {
            // Moved by up to `spread` of half its range -- or, where the range
            // is far wider than the values in use, of half of four times the
            // larger of where it is and where it starts.
            let mut range = c.maximum - c.minimum;
            let mut scale = x.abs().max(c.initial.abs());
            if !(scale > 0.0) {
                scale = if c.step > 0.0 { 12.5 * c.step } else { 0.25 * range };
            }
            if !c.angle {
                range = range.min(4.0 * scale);
            }
            let moved = (x + 0.5 * spread * range * a).clamp(c.minimum, c.maximum);
            varied.insert(&c.id, Json::Double((moved * 1000.0).round() / 1000.0));
            continue;
        }
        // A switch turned, or another entry of a list picked, as often as the
        // spread says: at most half the time.
        if !switches || b >= 0.5 * spread {
            continue;
        }
        if c.kind == Kind::Switch {
            // Kept as true or false, as the panel keeps a switch.
            varied.insert(&c.id, Json::Bool(x < 0.5));
            continue;
        }
        let (low, high) = (c.minimum.ceil() as i64, c.maximum.floor() as i64);
        if high <= low {
            continue;
        }
        let now = x.round() as i64;
        let mut other = low + ((d * (high - low) as f64) as i64).min(high - low - 1);
        if other >= now {
            other += 1;
        }
        varied.insert(&c.id, Json::Integer(other.min(high)));
    }
    varied
}

/// variationChanges: which controls differ between the two, a line each.
pub fn changes(controls: &[Varied], from: &Object, to: &Object) -> String {
    let shown = |c: &Varied, v: Option<&Json>| {
        if c.kind == Kind::Colour {
            let x = colour_of(v, c);
            return format!("#{:02X}{:02X}{:02X}", byte(x[0]), byte(x[1]), byte(x[2]));
        }
        let x = match v {
            Some(Json::Bool(b)) => f64::from(u8::from(*b)),
            Some(v) => v.to_double(c.initial),
            None => c.initial,
        };
        if c.kind == Kind::Switch {
            return if x > 0.5 { "on".into() } else { "off".into() };
        }
        format!("{}", (x * 1000.0).round() / 1000.0)
    };
    let lines: Vec<String> = controls
        .iter()
        .filter_map(|c| {
            let (was, now) = (shown(c, from.get(&c.id)), shown(c, to.get(&c.id)));
            (was != now).then(|| format!("{}: {was} -> {now}", c.label))
        })
        .collect();
    if lines.is_empty() {
        "No control changed".into()
    } else {
        lines.join("\n")
    }
}

fn settings_of(l: &Layer, effect: &str) -> Object {
    l.surface_effects.get(effect).and_then(Json::as_object).cloned().unwrap_or_else(Object::new)
}

/// useEffectVariation: the settings put on the layer, one undo step.
pub fn use_variation(s: &mut State, li: usize, effect: &str, settings: Object) -> bool {
    let Some(l) = s.scene.layers.get(li) else { return false };
    if !l.applied_effects.bool_or(effect, false) || Json::Object(settings_of(l, effect)) == Json::Object(settings.clone()) {
        return false;
    }
    s.change(|scene| {
        Arc::make_mut(&mut scene.layers[li]).surface_effects.insert(effect, Json::Object(settings));
    });
    true
}

/// The first effect on the layer, in the order they run, with a control to
/// move.
fn usable_effect(l: &Layer, chosen: Option<&str>) -> Option<String> {
    let packs = packs::program_packs(None);
    let usable = |name: &str| l.applied_effects.bool_or(name, false) && packs.effect(name).is_some_and(|e| !controls(l, e).is_empty());
    if let Some(name) = chosen.filter(|n| usable(n)) {
        return Some(name.to_string());
    }
    wavy_render::effects::effect_order(l).into_iter().find(|name| usable(name))
}

struct Tile {
    settings: Object,
    texture: Option<egui::TextureHandle>,
}

struct Dialog {
    layer: Wtf8,
    effect: String,
    title: String,
    /// The frame as the viewer shows it, the layer's place in it.
    shown: Scene,
    at: usize,
    controls: Vec<Varied>,
    size: (u32, u32),
    rounds: Vec<Vec<Tile>>,
    picked: usize,
    spread: i32,
    switches: bool,
    seed: u64,
}

impl Dialog {
    fn new_round(&mut self, centre: Object) {
        let spread = f64::from(self.spread) / 100.0;
        let mut tiles = Vec::new();
        for k in 0..9 {
            let settings = if k == 4 {
                centre.clone()
            } else {
                let made = variation(&self.controls, &centre, spread, self.switches, self.seed);
                self.seed = self.seed.wrapping_add(1);
                made
            };
            tiles.push(Tile { settings, texture: None });
        }
        self.rounds.push(tiles);
        self.picked = 4;
    }
}

#[derive(Default)]
pub struct Variations {
    dialog: Option<Dialog>,
}

/// The menu command (and the effect heading's).
pub fn open(s: &mut State) {
    open_for(s, None);
}

pub fn open_for(s: &mut State, chosen: Option<&str>) {
    let none = "Try Variations needs a layer with an effect whose controls can be varied: select one, or put such an effect on it.";
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else {
        s.status = none.into();
        return;
    };
    let l = &s.scene.layers[li];
    let Some(effect) = usable_effect(l, chosen) else {
        s.status = none.into();
        return;
    };
    let id = l.id.clone();
    let shown = if s.group.is_empty() { s.scene.clone() } else { wavy_core::edit::composition_scene(&s.scene, &s.group) };
    let Some(at) = shown.layers.iter().position(|l| l.id == id) else {
        s.status = none.into();
        return;
    };
    let packs = packs::program_packs(None);
    let Some(e) = packs.effect(&effect) else { return };
    let controls = controls(&shown.layers[at], e);
    let aspect = if shown.height > 0 { f64::from(shown.width) / f64::from(shown.height) } else { 16.0 / 9.0 };
    let size = if aspect >= 1.0 { (160, ((160.0 / aspect).round() as u32).max(1)) } else { ((160.0 * aspect).round().max(1.0) as u32, 160) };
    let centre = settings_of(&shown.layers[at], &effect);
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut d = Dialog { layer: id, title: e.name.clone(), effect, shown, at, controls, size, rounds: Vec::new(), picked: 4, spread: 30, switches: true, seed };
    d.new_round(centre);
    s.variations.dialog = Some(d);
}

/// One picture of the newest round not drawn yet: the middle first.
fn draw_one(ctx: &egui::Context, s: &mut State, d: &mut Dialog) {
    let Some(round) = d.rounds.last_mut() else { return };
    let Some(k) = [4usize, 0, 1, 2, 3, 5, 6, 7, 8].into_iter().find(|&k| round[k].texture.is_none()) else { return };
    let mut scene = d.shown.clone();
    Arc::make_mut(&mut scene.layers[d.at]).surface_effects.insert(&d.effect, Json::Object(round[k].settings.clone()));
    let picture = s.renderer_ready().render(&scene, scene.frame, d.size.0, d.size.1);
    let image = egui::ColorImage::from_rgba_premultiplied([picture.width() as usize, picture.height() as usize], picture.data());
    round[k].texture = Some(ctx.load_texture(format!("variation{k}"), image, egui::TextureOptions::LINEAR));
    ctx.request_repaint();
}

pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.variations.dialog.take() else { return };
    draw_one(ctx, s, &mut d);
    let (mut again, mut back, mut apply, mut cancel) = (false, false, false, false);
    let mut shown = true;
    egui::Window::new(format!("Try Variations: {}", d.title)).id(egui::Id::unique("variations")).collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
        ui.set_max_width(540.0);
        ui.label(format!("In the middle, {} as it is now; round it, its controls moved a little each way. Pick the one you like and use it, or try again from it. Keyed controls are left as they are.", d.title));
        let picked = d.picked;
        let (w, h) = (d.size.0 as f32, d.size.1 as f32);
        let Some(round) = d.rounds.last() else { return };
        egui::Grid::new("variation_tiles").spacing([6.0, 6.0]).show(ui, |ui| {
            for k in 0..9 {
                ui.vertical(|ui| {
                    let size = egui::vec2(w, h);
                    let (area, response) = ui.allocate_exact_size(size, egui::Sense::click());
                    ui.painter().rect_filled(area, 3.0, egui::Color32::from_rgb(40, 40, 44));
                    if let Some(t) = &round[k].texture {
                        ui.painter().image(t.id(), area, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                    if picked == k {
                        ui.painter().rect_stroke(area, 3.0, egui::Stroke::new(3.0, egui::Color32::from_rgb(0x4F, 0x8D, 0xFF)), egui::StrokeKind::Inside);
                    }
                    let tip = if k == 4 { "As it is".to_string() } else { changes(&d.controls, &round[4].settings, &round[k].settings) };
                    if response.on_hover_text(tip).clicked() {
                        d.picked = k;
                    }
                    ui.label(if k == 4 { "As it is".to_string() } else { format!("Variation {}", if k < 4 { k + 1 } else { k }) });
                });
                if k % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("How far");
            ui.add(egui::Slider::new(&mut d.spread, 5..=100).suffix(" %")).on_hover_text("How far the controls are moved each time: a little, or anywhere in their range");
            ui.checkbox(&mut d.switches, "Switches and lists too").on_hover_text("Now and then turn a switch or pick another entry of a list, as well as moving numbers and colours");
        });
        // A button box on Windows: Use This One, Back, Try Again, Cancel.
        crate::modal::right_aligned(ui, |ui| {
            cancel = crate::modal::button(ui, "Cancel").clicked();
            again = crate::modal::button(ui, "Try Again").on_hover_text("Eight new ones round the one picked").clicked();
            back = ui.add_enabled(d.rounds.len() > 1, egui::Button::new("Back").min_size(crate::modal::BUTTON)).on_hover_text("The nine there were before Try Again").clicked();
            apply = crate::modal::button(ui, "Use This One").clicked();
        });
    });
    if again {
        let centre = d.rounds.last().map(|r| r[d.picked].settings.clone()).unwrap_or_else(Object::new);
        d.new_round(centre);
    } else if back && d.rounds.len() > 1 {
        d.rounds.pop();
        d.picked = 4;
    } else if apply {
        let settings = d.rounds.last().map(|r| r[d.picked].settings.clone()).unwrap_or_else(Object::new);
        let li = s.scene.layers.iter().position(|l| l.id == d.layer);
        if li.is_some_and(|li| use_variation(s, li, &d.effect, settings)) {
            s.status = format!("Used a variation of {}.", d.title);
        }
        return;
    }
    if shown && !cancel {
        s.variations.dialog = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(id: &str, kind: Kind, minimum: f64, maximum: f64, initial: f64) -> Varied {
        Varied { id: id.into(), label: id.to_uppercase(), kind, minimum, maximum, initial, step: 1.0, angle: false, initial_colour: [1.0, 0.0, 0.0, 1.0] }
    }

    #[test]
    fn controls_move_within_their_range_and_the_same_seed_gives_the_same() {
        let all = [control("amount", Kind::Number, 0.0, 100.0, 50.0), control("on", Kind::Switch, 0.0, 1.0, 0.0), control("mode", Kind::List, 0.0, 3.0, 1.0), control("tint", Kind::Colour, 0.0, 0.0, 0.0)];
        let base = Object::new();
        let a = variation(&all, &base, 1.0, true, 7);
        assert_eq!(Json::Object(a.clone()), Json::Object(variation(&all, &base, 1.0, true, 7)));
        assert_eq!(Json::Object(variation(&all, &base, 0.0, true, 7)), Json::Object(base.clone()));
        let mut moved = 0;
        for seed in 0..50 {
            let v = variation(&all, &base, 1.0, true, seed);
            let x = v.get("amount").map_or(-1.0, |v| v.to_double(-1.0));
            assert!((0.0..=100.0).contains(&x), "{x}");
            if (x - 50.0).abs() > 1.0 {
                moved += 1;
            }
            if let Some(m) = v.get("mode") {
                let m = m.to_double(-1.0);
                assert!((0.0..=3.0).contains(&m) && m != 1.0, "{m}");
            }
            assert!(Color::from_name(&v.get("tint").unwrap().to_text().utf16()).valid);
        }
        assert!(moved > 30, "{moved}");
        assert!(!variation(&all, &base, 1.0, false, 3).contains("on"));
        let said = changes(&all, &base, &a);
        assert!(said.contains("AMOUNT: 50 -> "), "{said}");
        assert_eq!(changes(&all, &base, &base), "No control changed");
    }

    #[test]
    fn colours_go_round_hsv_and_back() {
        for (r, g, b) in [(1.0, 0.0, 0.0), (0.25, 0.5, 0.75), (0.9, 0.9, 0.1)] {
            let (h, s, v) = hsv(r, g, b);
            let back = rgb(h, s, v);
            assert!((back[0] - r).abs() < 1e-9 && (back[1] - g).abs() < 1e-9 && (back[2] - b).abs() < 1e-9, "{back:?}");
        }
        assert_eq!(hsv(0.5, 0.5, 0.5).0, -1.0);
    }
}
