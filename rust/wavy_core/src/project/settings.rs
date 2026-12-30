//! The settings of the effects Wavy-Flo draws itself -- Gaussian Blur, Glow,
//! Drop Shadow, Fill, Gradient and Stroke -- in one table: what each is called,
//! what it holds, where it starts. Effect Setting draws its rows from it, the
//! Timeline its names, an expression asks by it, and a frame is drawn with it.
//!
//! Any of them can be keyed, as a pack effect's can: its curve is the layer's
//! extra curve "effect/setting", a colour's four of them, "effect/setting.r"
//! and so on -- a colour of any effect, whoever made it. Before a frame is
//! drawn each keyed setting is worked out for it (`shown_at`) and put where the
//! effect reads it, so an effect itself never asks whether it is keyed.
//!
//! And what every effect has, whoever made it, under Compositing Options: its
//! own opacity, how much of what it does is let through (`OPACITY`).

use std::borrow::Cow;

use super::frame::Frames;
use super::text::Wtf8;
use super::value::{Json, Object};
use super::{Color, Layer, PROPERTY_COUNT};

/// What a setting holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// How strong the effect is, up to `.0`: one of the layer's own numbers
    /// (`blur`, `glow`, `shadow`).
    Strength(f64),
    /// A number from nought to `.0`, in the unit `.1`.
    Number(f64, &'static str),
    /// One of a list.
    Choice(&'static [&'static str]),
    Switch,
    Colour,
}

impl Kind {
    /// The most it holds.
    pub fn most(self) -> f64 {
        match self {
            Kind::Strength(most) | Kind::Number(most, _) => most,
            Kind::Choice(of) => of.len() as f64 - 1.0,
            Kind::Switch | Kind::Colour => 1.0,
        }
    }
}

/// Where a setting starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Number(f64),
    Choice(i64),
    Switch(bool),
    Colour(&'static str),
}

impl Start {
    pub fn json(self) -> Json {
        match self {
            Start::Number(v) => Json::Double(v),
            Start::Choice(v) => Json::Integer(v),
            Start::Switch(v) => Json::Bool(v),
            Start::Colour(v) => Json::String(Wtf8::from(v)),
        }
    }

    pub fn number(self) -> f64 {
        match self {
            Start::Number(v) => v,
            Start::Choice(v) => v as f64,
            Start::Switch(v) => f64::from(u8::from(v)),
            Start::Colour(_) => 0.0,
        }
    }
}

/// One setting of an effect Wavy-Flo draws itself.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub start: Start,
    pub help: &'static str,
}

const fn setting(id: &'static str, label: &'static str, kind: Kind, start: Start, help: &'static str) -> Setting {
    Setting { id, label, kind, start, help }
}

/// The Qt program's shadow, 5 pixels right and 7 down, as After Effects gives a
/// shadow's place: its Direction (degrees clockwise from straight up) and
/// Distance.
pub const SHADOW_DIRECTION: f64 = 144.462_322_208_025_62;
pub const SHADOW_DISTANCE: f64 = 8.602_325_267_042_627;
/// QColor(0, 0, 0, 200)'s alpha as an Opacity.
pub const SHADOW_OPACITY: f64 = 200.0 / 255.0 * 100.0;

/// The effects drawn here, the ones with a strength first.
pub const EFFECTS: [&str; 6] = ["Gaussian Blur", "Glow", "Drop Shadow", "Fill", "Gradient", "Stroke"];

static BLUR: [Setting; 3] = [
    setting("radius", "Radius", Kind::Strength(1000.0), Start::Number(0.0), ""),
    setting("dimensions", "Blur Dimensions", Kind::Choice(&["Horizontal and Vertical", "Horizontal", "Vertical"]), Start::Choice(0), "Which way it is blurred: both, or streaked along one of them."),
    setting("repeatEdge", "Repeat Edge Pixels", Kind::Switch, Start::Switch(false), "The layer's outermost pixels carried on past its edges, so that a picture blurred stays solid to its edge instead of fading there."),
];
static GLOW: [Setting; 1] = [setting("radius", "Radius", Kind::Strength(1000.0), Start::Number(0.0), "")];
static SHADOW: [Setting; 6] = [
    setting("softness", "Softness", Kind::Strength(1000.0), Start::Number(0.0), ""),
    setting("color", "Shadow Color", Kind::Colour, Start::Colour("#000000"), ""),
    setting("opacity", "Opacity", Kind::Number(100.0, " %"), Start::Number(SHADOW_OPACITY), ""),
    setting("direction", "Direction", Kind::Number(360.0, "\u{00B0}"), Start::Number(SHADOW_DIRECTION), ""),
    setting("distance", "Distance", Kind::Number(1000.0, " px"), Start::Number(SHADOW_DISTANCE), ""),
    setting("shadowOnly", "Shadow Only", Kind::Switch, Start::Switch(false), "Show only the shadow: the layer that throws it is left out"),
];
static FILL: [Setting; 2] = [
    setting("color", "Color", Kind::Colour, Start::Colour("#ffffff"), ""),
    setting("opacity", "Opacity", Kind::Number(100.0, " %"), Start::Number(100.0), ""),
];
static GRADIENT: [Setting; 5] = [
    setting("type", "Type", Kind::Choice(&["Linear", "Radial"]), Start::Choice(0), ""),
    setting("start", "Start Color", Kind::Colour, Start::Colour("#ff6a00"), ""),
    setting("end", "End Color", Kind::Colour, Start::Colour("#6633ff"), ""),
    setting("angle", "Angle", Kind::Number(360.0, "\u{00B0}"), Start::Number(0.0), ""),
    setting("amount", "Amount", Kind::Number(100.0, " %"), Start::Number(100.0), ""),
];
static STROKE: [Setting; 4] = [
    setting("mode", "Position", Kind::Choice(&["Inside", "Outside", "Center"]), Start::Choice(1), ""),
    setting("width", "Width", Kind::Number(200.0, " px"), Start::Number(4.0), ""),
    setting("color", "Color", Kind::Colour, Start::Colour("#ffffff"), ""),
    setting("strokeOnly", "Stroke Only", Kind::Switch, Start::Switch(false), "Draw only the stroke: what it goes around is left out"),
];

/// The settings of `effect`, none for one that is not drawn here.
pub fn of(effect: &str) -> &'static [Setting] {
    match effect {
        "Gaussian Blur" => &BLUR,
        "Glow" => &GLOW,
        "Drop Shadow" => &SHADOW,
        "Fill" => &FILL,
        "Gradient" => &GRADIENT,
        "Stroke" => &STROKE,
        _ => &[],
    }
}

pub fn find(effect: &str, id: &str) -> Option<&'static Setting> {
    of(effect).iter().find(|s| s.id == id)
}

// ---- Another of the same ---------------------------------------------------------------
//
// A layer keeps its effects by their names: what one is set to, its curves, its place in
// the order, whether it is off. Another of one it has already is kept as an effect of its
// own by that name with its number after it -- "Glow#2", "Glow#3" -- so that all that goes
// by names has it like any other. (Of an effect drawn here all of its settings lie with
// the others then, its strength too: the layer's own numbers are the first one's.)

/// The most of one effect a layer has.
pub const MOST_OF_ONE: u32 = 99;

/// The effect `name` is another of, and which on its layer: ("Glow", 2) of "Glow#2". None
/// for a layer's first, whose name is the effect's own.
pub fn another(name: &str) -> Option<(&str, u32)> {
    numbered(name, '#')
}

/// The same of a name as it is shown: ("Glow", 2) of "Glow 2".
pub fn shown_another(name: &str) -> Option<(&str, u32)> {
    numbered(name, ' ')
}

fn numbered(name: &str, by: char) -> Option<(&str, u32)> {
    let (first, nth) = name.rsplit_once(by)?;
    if first.is_empty() || nth.starts_with('0') || !nth.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    nth.parse().ok().filter(|nth| (2..=MOST_OF_ONE).contains(nth)).map(|nth| (first, nth))
}

/// The effect that `name` is, whichever of its kind on the layer.
pub fn kind_of(name: &str) -> &str {
    another(name).map_or(name, |(first, _)| first)
}

/// What the `nth` of the effect `first` on a layer is kept as, from the second on.
pub fn kept_as(first: &str, nth: u32) -> String {
    format!("{first}#{nth}")
}

/// And how it is shown, of an effect `called` so.
pub fn shown_as(called: &str, nth: u32) -> String {
    format!("{called} {nth}")
}

/// The effect of `l` that an expression means by `name`: one kept under it, or another of
/// its kind as it is shown -- "Glow 2" for "Glow#2".
pub fn meant(l: &Layer, name: &str) -> Option<String> {
    if l.applied_effects.bool_or(name, false) {
        return None;
    }
    let (first, nth) = shown_another(name)?;
    Some(kept_as(first, nth)).filter(|kept| l.applied_effects.bool_or(kept, false))
}

/// Every effect's own opacity (After Effects' Compositing Options): how much of
/// what it does shows over the picture it was given, in percent -- a setting
/// like its others, by a name no effect gives one of its own.
pub const OPACITY: &str = "@opacity";
pub const OPACITY_LABEL: &str = "Effect Opacity";

/// The curve of `effect`'s setting `id`.
pub fn curve(effect: &str, id: &str) -> Wtf8 {
    Wtf8::from(format!("{effect}/{id}"))
}

/// A keyed colour's four curves are its setting's, by these.
pub const CHANNELS: [&str; 4] = ["r", "g", "b", "a"];

pub fn channel_curve(effect: &str, id: &str, channel: usize) -> Wtf8 {
    Wtf8::from(format!("{effect}/{id}.{}", CHANNELS[channel.min(3)]))
}

/// A keyed colour's curves on `l`, when it has all four.
pub fn colour_curves(l: &Layer, effect: &str, id: &str) -> Option<[usize; 4]> {
    if l.extra_curve_ids.is_empty() {
        return None;
    }
    let mut at = [0; 4];
    for (k, a) in at.iter_mut().enumerate() {
        *a = l.find_extra(&channel_curve(effect, id, k))?;
    }
    Some(at)
}

/// A colour setting of any effect at the layer's frame `t`: its curves', or none
/// where it is not keyed.
pub fn colour_at(l: &Layer, frames: &Frames, li: usize, effect: &str, id: &str, t: f64) -> Option<[f32; 4]> {
    let at = colour_curves(l, effect, id)?;
    Some(at.map(|c| {
        let v = frames.value(li, c as i32, t);
        if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 }
    }))
}

/// A colour as a setting keeps it -- a name, or a keyed one's four channels as
/// worked out for a frame.
pub fn colour_of(v: &Json) -> Color {
    match v {
        Json::String(t) => Color::from_name(&t.utf16()),
        Json::Array(c) if c.len() == 4 => {
            let of = |k: usize| (c[k].to_double(0.0).clamp(0.0, 1.0) * 65535.0).round() as u16;
            Color { valid: true, red: of(0), green: of(1), blue: of(2), alpha: of(3) }
        }
        _ => Color::INVALID,
    }
}

/// The strength of `effect`, where it is one of the layer's own numbers.
pub fn strength(l: &Layer, effect: &str) -> Option<f64> {
    match effect {
        "Gaussian Blur" => Some(l.blur),
        "Glow" => Some(l.glow),
        "Drop Shadow" => Some(l.shadow),
        _ => None,
    }
}

/// `strength` set; false where the effect has none.
pub fn set_strength(l: &mut Layer, effect: &str, v: f64) -> bool {
    match effect {
        "Gaussian Blur" => l.blur = v,
        "Glow" => l.glow = v,
        "Drop Shadow" => l.shadow = v,
        _ => return false,
    }
    true
}

/// Whether the layer's own number is what `effect`'s setting `id` is kept as.
pub fn is_strength(effect: &str, id: &str) -> bool {
    matches!(find(effect, id), Some(Setting { kind: Kind::Strength(_), .. }))
}

/// A setting as the layer keeps it, unkeyed: none where it keeps none.
pub fn kept(l: &Layer, effect: &str, id: &str) -> Option<Json> {
    if is_strength(effect, id) {
        return strength(l, effect).map(Json::Double);
    }
    l.surface_effects.get(effect).and_then(Json::as_object).and_then(|o| o.get(id)).cloned()
}

/// A setting of any effect kept by the layer, where the effect reads it.
pub fn keep(l: &mut Layer, effect: &str, id: &str, value: Json) {
    if is_strength(effect, id) {
        set_strength(l, effect, value.to_double(0.0));
        l.applied_effects.insert(effect, Json::Bool(true));
        return;
    }
    let mut settings = l.surface_effects.get(effect).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    settings.insert(id, value);
    l.surface_effects.insert(effect, Json::Object(settings));
}

/// A colour kept in place of whatever the layer had for it, keys and all.
pub fn keep_colour(l: &mut Layer, effect: &str, id: &str, value: Json) {
    for k in 0..CHANNELS.len() {
        l.remove_extra(&channel_curve(effect, id, k));
    }
    keep(l, effect, id, value);
}

/// Whether the extra curve `id` is a setting worked out before the layer is
/// drawn: one of an effect drawn here, or any effect's opacity.
fn worked_out(id: &str) -> bool {
    id.rsplit_once('/').is_some_and(|(effect, setting)| setting == OPACITY || !of(effect).is_empty())
}

/// Whether `l` keys a setting that has to be worked out before it is drawn.
pub fn keyed(l: &Layer) -> bool {
    l.extra_curve_ids.iter().any(|id| worked_out(&id.to_str()))
}

/// Layer `l` (`li` of the frames' scene) with every keyed setting of the effects
/// drawn here, and every effect's opacity, as it is at the layer's frame `t`:
/// the layer itself where none is keyed.
pub fn shown_at<'l>(l: &'l Layer, frames: &Frames, li: usize, t: f64) -> Cow<'l, Layer> {
    if !keyed(l) {
        return Cow::Borrowed(l);
    }
    // A curve's expression is the layer's own (Frames::drawn).
    let mut own = Frames::new(frames.scene);
    own.drawn = Some(li);
    let mut shown = l.clone();
    for (k, curve) in l.extra_curve_ids.iter().enumerate() {
        let name = curve.to_str();
        if !worked_out(&name) {
            continue;
        }
        let Some((effect, id)) = name.rsplit_once('/') else { continue };
        // A colour's four at once, by the first of them.
        if let Some((base, channel)) = id.rsplit_once('.') {
            if channel == CHANNELS[0] {
                if let Some(c) = colour_at(l, &own, li, effect, base, t) {
                    keep(&mut shown, effect, base, Json::Array(c.iter().map(|&v| Json::Double(f64::from(v))).collect()));
                }
            }
            continue;
        }
        let v = own.value(li, (PROPERTY_COUNT + k) as i32, t);
        if !v.is_finite() {
            continue;
        }
        let kind = if id == OPACITY { Some(Kind::Number(100.0, " %")) } else { find(effect, id).map(|s| s.kind) };
        match kind {
            Some(Kind::Strength(most)) => {
                set_strength(&mut shown, effect, v.clamp(0.0, most));
            }
            // An angle turns as far as its keys take it.
            Some(Kind::Number(_, "\u{00B0}")) => keep(&mut shown, effect, id, Json::Double(v)),
            Some(Kind::Number(most, _)) => keep(&mut shown, effect, id, Json::Double(v.clamp(0.0, most))),
            Some(Kind::Choice(of)) => keep(&mut shown, effect, id, Json::Integer(v.round().clamp(0.0, (of.len() - 1) as f64) as i64)),
            Some(Kind::Switch) => keep(&mut shown, effect, id, Json::Bool(v >= 0.5)),
            Some(Kind::Colour) | None => {}
        }
    }
    Cow::Owned(shown)
}

/// How much of what `effect` does is let through (Effect Opacity), 1 for all of
/// it, on a layer as shown at its frame.
pub fn opacity(l: &Layer, effect: &str) -> f64 {
    if l.surface_effects.is_empty() {
        return 1.0;
    }
    let kept = l.surface_effects.get(effect).and_then(Json::as_object).and_then(|o| o.get(OPACITY));
    kept.map_or(1.0, |v| (v.to_double(100.0) / 100.0).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Scene;
    use std::sync::Arc;

    fn scene(l: Layer) -> Scene {
        let mut s = Scene::default();
        s.fps = 30;
        s.frames = 100;
        s.layers = vec![Arc::new(l)];
        s
    }

    fn key(l: &mut Layer, id: &Wtf8, keys: &[(f64, f64)]) {
        let at = l.add_extra(id, keys[0].1);
        l.at_mut(at).expect("made").keys.edit(|list| {
            for &(t, v) in keys {
                crate::keys::set(list, t, v);
            }
        });
    }

    #[test]
    fn a_layer_that_keys_none_is_itself() {
        let mut l = Layer::new();
        l.add_extra(&Wtf8::from("Tint/amount"), 3.0);
        l.add_extra(&Wtf8::from("Gradient Fill/Start.x"), 3.0);
        let s = scene(l);
        assert!(matches!(shown_at(&s.layers[0], &Frames::new(&s), 0, 5.0), Cow::Borrowed(_)));
    }

    #[test]
    fn keyed_settings_are_worked_out_where_the_effects_read_them() {
        let mut l = Layer::new();
        key(&mut l, &curve("Gaussian Blur", "radius"), &[(0.0, 0.0), (10.0, 20.0)]);
        key(&mut l, &curve("Drop Shadow", "direction"), &[(0.0, 0.0), (10.0, 720.0)]);
        key(&mut l, &curve("Stroke", "strokeOnly"), &[(0.0, 1.0)]);
        key(&mut l, &curve("Stroke", "mode"), &[(0.0, 2.0)]);
        key(&mut l, &curve("Some Plug-in", OPACITY), &[(0.0, 0.0), (10.0, 100.0)]);
        for (k, v) in [1.0, 0.5, 0.0, 1.0].into_iter().enumerate() {
            key(&mut l, &channel_curve("Fill", "color", k), &[(0.0, v)]);
        }
        let s = scene(l);
        let at = |t: f64| shown_at(&s.layers[0], &Frames::new(&s), 0, t).into_owned();
        assert_eq!(at(0.0).blur, 0.0);
        assert_eq!(at(10.0).blur, 20.0);
        let half = at(5.0);
        assert!(half.blur > 5.0 && half.blur < 15.0, "{}", half.blur);
        assert_eq!(opacity(&at(0.0), "Some Plug-in"), 0.0);
        assert_eq!(opacity(&at(10.0), "Some Plug-in"), 1.0);
        assert_eq!(opacity(&half, "Another"), 1.0);
        // Turned past a whole turn, as its keys say.
        assert_eq!(kept(&at(10.0), "Drop Shadow", "direction"), Some(Json::Double(720.0)));
        assert_eq!(kept(&half, "Stroke", "strokeOnly"), Some(Json::Bool(true)));
        assert_eq!(kept(&half, "Stroke", "mode"), Some(Json::Integer(2)));
        let c = colour_of(&kept(&half, "Fill", "color").expect("a colour"));
        assert_eq!((c.red, c.green, c.blue, c.alpha), (65535, 32768, 0, 65535));
    }

    /// Another of an effect is named after it, its number behind; any other name is an
    /// effect's own.
    #[test]
    fn another_of_an_effect_has_its_number() {
        assert_eq!(another("Glow#2"), Some(("Glow", 2)));
        assert_eq!(another("A#3#99"), Some(("A#3", 99)));
        for name in ["Glow", "Glow#", "Glow#1", "Glow#0", "Glow#02", "Glow#100", "Glow#2 ", "Glow#+2", "#2", "Glow 2", "Glow#99999999999"] {
            assert_eq!(another(name), None, "{name}");
            assert_eq!(kind_of(name), name);
        }
        assert_eq!((kept_as("Glow", 2).as_str(), shown_as("Glow", 2).as_str(), kind_of("Glow#2")), ("Glow#2", "Glow 2", "Glow"));
        // Its strength lies with its other settings, not where the first one's does.
        let mut l = Layer::new();
        l.glow = 5.0;
        keep(&mut l, "Glow#2", "radius", Json::Double(30.0));
        assert_eq!((l.glow, kept(&l, "Glow", "radius"), kept(&l, "Glow#2", "radius")), (5.0, Some(Json::Double(5.0)), Some(Json::Double(30.0))));
        // An expression may call it as it is shown.
        assert_eq!(meant(&l, "Glow 2"), None, "not on the layer");
        l.applied_effects.insert("Glow#2", Json::Bool(true));
        assert_eq!(meant(&l, "Glow 2").as_deref(), Some("Glow#2"));
        assert_eq!((meant(&l, "Glow#2"), meant(&l, "Glow 3"), meant(&l, "Glow")), (None, None, None));
    }

    #[test]
    fn every_setting_starts_as_what_it_holds() {
        for effect in EFFECTS {
            for s in of(effect) {
                let fits = matches!((s.kind, s.start), (Kind::Strength(_) | Kind::Number(..), Start::Number(_)) | (Kind::Choice(_), Start::Choice(_)) | (Kind::Switch, Start::Switch(_)) | (Kind::Colour, Start::Colour(_)));
                assert!(fits, "{effect}/{}", s.id);
            }
        }
    }
}
