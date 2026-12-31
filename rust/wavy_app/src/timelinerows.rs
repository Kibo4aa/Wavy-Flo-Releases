//! The timeline's rows under an open layer, as main.cpp's row builder lays
//! them out: the section headings, the property rows in them and a shape's
//! Path line.

use wavy_core::edit;
use wavy_core::orientation;
use wavy_core::project::{parts, slot, Json, Layer, Scene, Wtf8, PROPERTY_COUNT, PROPERTY_KEYS, PROPERTY_NAMES};

/// The properties Reveal Expression Errors found failing: layer id and
/// property (none: the Source Text's).
pub(crate) type Failing = std::collections::HashSet<(Wtf8, Option<usize>)>;

/// A property row: its name, the properties it shows side by side, where its
/// name starts and the group lines down its left (main.cpp's guides).
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct PropertyRow {
    pub layer: usize,
    pub name: String,
    pub axes: Vec<usize>,
    pub name_left: f32,
    pub guides: u8,
    pub keys: Keys,
}

/// What a property row keys.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Keys {
    /// Its properties' own numbers.
    Numbers,
    /// A shape's Path line: its curve's keys hold the outlines.
    ShapePath,
    /// A mask's Mask Path line, the same.
    MaskPath(usize),
    /// A mask's Feather, Opacity or Expansion: the mask's own number until
    /// its curve is made (the first time it is keyed or changed here).
    MaskSetting(usize, &'static str),
    /// One of an instance's Essential Properties (the template's control at
    /// that place): the template's values until its own are made, the first
    /// time it is keyed or changed here.
    Essential(usize),
}

/// A row: a layer, a section heading (main.cpp's Row::section: 1 Transform,
/// 2 Effect, 3 Text Animation, 4 Shape Setup, 5 the shape's path, 6 3D
/// Extrude, 7 Particles, 8 Light, 9 Surface, 10 one Text Animation of a
/// stack, 11 one more Transform, 14 Audio, 15 an instance's Essential
/// Properties, 16 a shape's Gradient Fill, 17 its Gradient Stroke, 18 one of
/// its modifiers (shapemods.rs), 19 one of its effects -- with the animator's or
/// the transform's id for 10 and 11, the modifier's for 18, the effect's name
/// for 19), or a property row.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Row {
    Layer(usize),
    Group(usize, u8, Wtf8),
    Property(PropertyRow),
    /// After Effects' expression row, under the property an expression
    /// drives: its switches, and the expression written across the bars.
    Expression(ExprRow),
}

/// An expression row (exprfield.rs): the layer, the properties one text
/// drives (each dimension its own share of what it gives), what they are
/// called, where its name starts and the group lines down its left as its
/// property's row has them; how many lines its text runs to, and what is
/// wrong with it, said on a line of its own.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ExprRow {
    pub layer: usize,
    pub axes: Vec<usize>,
    pub name: String,
    pub name_left: f32,
    pub guides: u8,
    pub lines: usize,
    pub wrong: Option<String>,
}

/// transformGroup: the property a dimension group goes by.
pub(crate) fn group_of(p: usize) -> usize {
    match p {
        slot::POSITION_X | slot::POSITION_Y | slot::POSITION_Z => slot::POSITION_X,
        slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z => slot::SCALE_X,
        slot::ROTATION | slot::ROTATION_X | slot::ROTATION_Y => slot::ROTATION,
        slot::ANCHOR_X | slot::ANCHOR_Y | slot::ANCHOR_Z => slot::ANCHOR_X,
        slot::ORIENTATION_X | slot::ORIENTATION_Y | slot::ORIENTATION_Z => slot::ORIENTATION_X,
        _ => p,
    }
}

/// transformDimensions.
fn dimensions(l: &Layer, p: usize) -> Vec<usize> {
    let z = |mut two: Vec<usize>, third: usize| {
        if l.three_d {
            two.push(third);
        }
        two
    };
    match group_of(p) {
        slot::POSITION_X => z(vec![slot::POSITION_X, slot::POSITION_Y], slot::POSITION_Z),
        slot::SCALE_X => z(vec![slot::SCALE_X, slot::SCALE_Y], slot::SCALE_Z),
        slot::ANCHOR_X => z(vec![slot::ANCHOR_X, slot::ANCHOR_Y], slot::ANCHOR_Z),
        slot::ORIENTATION_X => orientation::SLOTS.to_vec(),
        _ => vec![p],
    }
}

/// separatedDimensions: a property of no group is always its own, and so is each rotation of
/// a layer in depth, as After Effects has them.
fn separated(l: &Layer, p: usize) -> bool {
    match group_of(p) {
        slot::POSITION_X => l.separate_position,
        slot::SCALE_X => l.separate_scale,
        slot::ANCHOR_X => l.separate_anchor,
        // Its angles are one turn.
        slot::ORIENTATION_X => false,
        _ => true,
    }
}

/// Where After Effects lists a property of a layer's Transform; those it has none of come last.
fn transform_place(p: usize) -> usize {
    const ORDER: [usize; 14] = [
        slot::ANCHOR_X,
        slot::ANCHOR_Y,
        slot::ANCHOR_Z,
        slot::POSITION_X,
        slot::POSITION_Y,
        slot::POSITION_Z,
        slot::SCALE_X,
        slot::SCALE_Y,
        slot::SCALE_Z,
        slot::ORIENTATION_X,
        slot::ROTATION_X,
        slot::ROTATION_Y,
        slot::ROTATION,
        slot::OPACITY,
    ];
    ORDER.iter().position(|&o| o == p).unwrap_or(ORDER.len())
}

/// Where the name of a property starts that is under `guides` headings (a line each): its
/// keyframe icon and then it, both clear of the name of the heading they are under.
fn name_left(guides: u8) -> f32 {
    100.0 + 16.0 * guides.count_ones() as f32
}

/// isImageSequenceName: "shot_[0001-0120].png", a frame rate after "|" or not.
fn sequence_name(path: &str) -> bool {
    if !path.contains('[') {
        return false;
    }
    let mut name = path;
    if let Some(bar) = name.rfind('|') {
        match name[bar + 1..].parse::<f64>() {
            Ok(fps) if fps > 0.0 && fps <= 1000.0 => name = &name[..bar],
            _ => return false,
        }
    }
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let Some(open) = file.rfind('[') else { return false };
    let Some(close) = file[open..].find(']') else { return false };
    let tail = &file[open + close + 1..];
    let digits = |d: &str| !d.is_empty() && d.len() <= 12 && d.bytes().all(|b| b.is_ascii_digit());
    file[open + 1..open + close].split_once('-').is_some_and(|(a, b)| digits(a) && digits(b))
        && !tail.contains(['[', ']'])
        && tail.rsplit_once('.').is_some_and(|(_, ext)| !ext.is_empty() && ext.bytes().all(|c| c.is_ascii_alphanumeric()))
}

/// layerHasSound: an audio layer, or footage that is not just pictures.
pub(crate) fn has_sound(l: &Layer) -> bool {
    if l.kind == "audio" {
        return true;
    }
    if l.kind != "video" {
        return false;
    }
    let path = l.path.to_string();
    let suffix = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    !(sequence_name(&path) || suffix == "gif" || suffix == "webp")
}

/// particlesFitLayer: a layer that draws something.
fn draws(l: &Layer) -> bool {
    !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty" | b"effect" | b"group") && !l.is_structure()
}

fn text_animation_on(l: &Layer) -> bool {
    l.kind == "text" && l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false))
}

/// The extra curve `index`'s id.
fn extra_id(l: &Layer, index: usize) -> String {
    index.checked_sub(PROPERTY_COUNT).and_then(|at| l.extra_curve_ids.get(at)).map_or_else(String::new, |id| id.to_string())
}

/// Is the curve `index` shown as a percentage (isPercentProperty)?
pub(crate) fn percent(l: &Layer, index: usize) -> bool {
    if index < PROPERTY_COUNT {
        return edit::shown_as_percent(index);
    }
    id_percent(&extra_id(l, index))
}

/// The same by the curve's id; an instance's own value as what it stands for.
fn id_percent(id: &str) -> bool {
    if let Some((_, what)) = wavy_core::essential::read_curve_id(id) {
        return match what.strip_prefix("p:") {
            Some(n) => n.parse::<usize>().is_ok_and(|p| p < PROPERTY_COUNT && edit::shown_as_percent(p)),
            None => id_percent(what.strip_prefix("x:").unwrap_or("")),
        };
    }
    // (An effect's opacity, like its other settings, is a percentage as it stands.)
    (id.starts_with("Mask/") && id.ends_with("/opacity")) || (id.starts_with("Xform/") && (id.ends_with("/ScaleX") || id.ends_with("/ScaleY") || id.ends_with("/ScaleZ")))
}

/// Is the property `p` an angle that turns, written "0x+0,0°" as After
/// Effects writes it? (An Orientation's do not: they are once around, "0,0°".)
pub(crate) fn angle_slot(p: usize) -> bool {
    matches!(
        p,
        slot::ROTATION | slot::ROTATION_X | slot::ROTATION_Y | slot::PATH_ROTATION | slot::SHAPE_TRIM_OFFSET | slot::SHAPE_TWIST | slot::WIPE_LINEAR_ANGLE | slot::WIPE_RADIAL_START | slot::PARTICLE_DIRECTION
    )
}

/// [`angle_slot`] for any curve `index`: an added transform's rotations, an
/// Angle Control and an effect's turning parameter too.
pub(crate) fn angle(l: &Layer, index: usize) -> bool {
    if index < PROPERTY_COUNT {
        return angle_slot(index);
    }
    id_angle(&extra_id(l, index))
}

/// The same by the curve's id; an instance's own value as what it stands for.
fn id_angle(id: &str) -> bool {
    if let Some((_, what)) = wavy_core::essential::read_curve_id(id) {
        return match what.strip_prefix("p:") {
            Some(n) => n.parse::<usize>().is_ok_and(angle_slot),
            None => id_angle(what.strip_prefix("x:").unwrap_or("")),
        };
    }
    if id.starts_with("Xform/") {
        return ["/Rotation", "/RotationX", "/RotationY"].iter().any(|end| id.ends_with(end));
    }
    if id.starts_with("Control/") {
        return id.ends_with("/Angle");
    }
    // An effect's parameter, "<effect>/<parameter>".
    id.rsplit_once('/').is_some_and(|(effect, parameter)| crate::effects::turning(effect, parameter))
}

/// The stack's animator `uid`'s name ("" for none).
fn animator_name(l: &Layer, uid: &Wtf8) -> String {
    let a = &l.character_animation;
    if *uid == edit::text_animator_uid(a) {
        return a.text("name").to_string();
    }
    a.get("stack")
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(Json::as_object)
        .find(|o| o.text("uid") == *uid)
        .map_or_else(String::new, |o| o.text("name").to_string())
}

/// The Background & Texture numbers, by the names the Character panel gives.
fn letters_name(name: &str) -> &str {
    match name {
        "padding" => "Background Padding",
        "round" => "Background Round",
        "opacity" => "Background Opacity",
        "shape" => "Background Shape",
        "colorR" => "Background Red",
        "colorG" => "Background Green",
        "colorB" => "Background Blue",
        "backgroundTexture" => "Background Texture",
        "letterTexture" => "Letter Texture",
        "textureScale" => "Texture Scale",
        other => other,
    }
}

/// What a part of a point or a colour is called.
fn part_name(id: &str) -> Option<&'static str> {
    let part = parts::stem(id).map(|stem| &id[stem.len() + 1..])?;
    Some(match part {
        "x" | "X" => "X",
        "y" | "Y" => "Y",
        "z" | "Z" => "Z",
        "r" | "R" => "Red",
        "g" | "G" => "Green",
        "b" | "B" => "Blue",
        _ => "Alpha",
    })
}

/// An effect's setting by its curve's id: the effect's name and the setting's
/// label ("Center" of its "center.x" too); none for one that is not an effect's.
fn setting_name(id: &str) -> Option<(String, String)> {
    let (effect, setting) = id.rsplit_once('/')?;
    let plain = crate::effects::setting_label(effect, setting);
    let label = plain.or_else(|| crate::effects::setting_label(effect, parts::stem(setting)?))?;
    Some((crate::effectsetting::title(effect), label))
}

/// How the numbers of curve `index` are written and dragged, where it is an
/// effect's setting.
pub(crate) fn written_as(l: &Layer, index: usize) -> Option<crate::effects::Written> {
    let id = extra_id(l, index);
    let (effect, setting) = id.rsplit_once('/')?;
    crate::effects::setting_written(effect, setting).or_else(|| crate::effects::setting_written(effect, parts::stem(setting)?))
}

/// The row of a value with parts, by the value's name alone: "Lens Flare
/// Center", of its X and Y.
fn whole_name(l: &Layer, p: usize) -> String {
    let id = extra_id(l, p);
    if let Some(uid) = id.strip_prefix("Control/").and_then(|rest| rest.split('/').next()) {
        if let Some(c) = edit::expression_controls(l).into_iter().find(|c| c.uid == uid) {
            return c.name.to_string();
        }
    }
    let name = property_name(l, p);
    part_name(&id).and_then(|part| name.strip_suffix(part)).map_or_else(|| name.clone(), |whole| whole.trim_end().to_string())
}

/// The effects of a layer whose settings are folded in the Timeline.
const FOLDED_EFFECTS: &str = "foldedEffects";

/// Whether effect `name`'s settings show under its heading.
pub(crate) fn effect_open(l: &Layer, name: &str) -> bool {
    !l.extra.get(FOLDED_EFFECTS).and_then(Json::as_array).unwrap_or(&[]).iter().any(|v| v.to_text() == name)
}

pub(crate) fn toggle_effect_open(l: &mut Layer, name: &str) {
    let mut folded = l.extra.get(FOLDED_EFFECTS).and_then(Json::as_array).unwrap_or(&[]).to_vec();
    match folded.iter().position(|v| v.to_text() == name) {
        Some(at) => {
            folded.remove(at);
        }
        None => folded.push(Json::String(Wtf8::from(name))),
    }
    if folded.is_empty() {
        l.extra.remove(FOLDED_EFFECTS);
    } else {
        l.extra.insert(FOLDED_EFFECTS, Json::Array(folded));
    }
}

/// Whether effect `name` of the layer keeps any curve of its own.
pub(crate) fn effect_keyed(l: &Layer, name: &str) -> bool {
    l.extra_curve_ids.iter().any(|id| id.to_str().rsplit_once('/').is_some_and(|(effect, _)| effect == name))
}

/// What `count` dimensions from `p` on are called together: "Position".
pub(crate) fn together(l: &Layer, p: usize, count: usize) -> String {
    let name = property_name(l, p);
    match name.strip_prefix("X ").or_else(|| name.strip_suffix(" X")) {
        Some(whole) if count > 1 => whole.to_string(),
        _ => name,
    }
}

/// What a value of a transform after the first is called: as the layer's own is.
fn stacked_name(l: &Layer, id: &str) -> Option<String> {
    let (_, part) = id.strip_prefix("Xform/")?.rsplit_once('/')?;
    let own = PROPERTY_KEYS.iter().position(|k| k.eq_ignore_ascii_case(part))?;
    Some(wavy_core::project::name_of(l, own).into())
}

/// timelinePropertyName: what to call the row of the property `p`.
pub(crate) fn property_name(l: &Layer, p: usize) -> String {
    // With several Text Animations, the edited one's In and Out say which.
    if (p == 6 || p == 7) && l.kind == "text" {
        let a = &l.character_animation;
        let order = edit::text_animator_order(a);
        if order.len() > 1 {
            let mut name = a.text("name").to_string();
            if name.is_empty() {
                let here = edit::text_animator_uid(a);
                name = format!("Anim {}", order.iter().position(|u| *u == here).map_or(0, |n| n + 1));
            }
            return name + if p == 6 { " In" } else { " Out" };
        }
    }
    if p < PROPERTY_COUNT {
        return wavy_core::project::name_of(l, p).into();
    }
    let id = extra_id(l, p);
    if id == "Shape/path" {
        return "Path".into();
    }
    // A Gradient Fill's or Stroke's point.
    if let Some(name) = wavy_render::shapegradient::point_curve_name(&id) {
        return name;
    }
    // An instance's own value: what it stands for (its control's name is
    // the template's).
    if let Some((_, what)) = wavy_core::essential::read_curve_id(&id) {
        return match what.strip_prefix("p:").and_then(|n| n.parse::<usize>().ok()).filter(|&n| n < PROPERTY_COUNT) {
            Some(slot::ROTATION) => PROPERTY_NAMES[slot::ROTATION].into(),
            Some(n) => wavy_core::project::name_of(l, n).into(),
            None => stacked_name(l, what.strip_prefix("x:").unwrap_or(what)).unwrap_or_else(|| what.rsplit('/').next().unwrap_or(what).into()),
        };
    }
    if let Some(name) = stacked_name(l, &id) {
        return name;
    }
    // A sound effect's value, by the effect it belongs to ("Echo Time").
    if let Some(name) = id.starts_with("Sound/").then(|| wavy_media::soundfx::curve_name(l, &id)).flatten() {
        return name;
    }
    let last = id.rsplit('/').next().unwrap_or("").to_string();
    let mut parts = id.split('/');
    let (first, second, third) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if first == "Mask" && !second.is_empty() {
        return match third {
            "path" => "Mask Path",
            "feather" => "Mask Feather",
            "opacity" => "Mask Opacity",
            "expansion" => "Mask Expansion",
            "offsetX" => "Mask Offset X",
            "offsetY" => "Mask Offset Y",
            other => other,
        }
        .into();
    }
    if !id.contains('/') {
        return id;
    }
    // An Expression Control goes by the name it was given.
    if first == "Control" {
        let uid = Wtf8::from(second.to_string());
        return match edit::expression_controls(l).into_iter().find(|c| c.uid == uid) {
            Some(c) if edit::expression_control_parts(&c.kind.to_str()).len() > 1 => format!("{} {third}", c.name),
            Some(c) => c.name.to_string(),
            None => third.into(),
        };
    }
    // A stacked Text Animation's In or Out, named by its place in the stack.
    if first == "TextAnim" {
        let uid = Wtf8::from(second.to_string());
        let order = edit::text_animator_order(&l.character_animation);
        if order.len() <= 1 {
            return last;
        }
        let place = order.iter().position(|u| *u == uid);
        let mut name = animator_name(l, &uid);
        if name.is_empty() {
            name = format!("Anim {}", place.map_or_else(|| uid.to_string(), |n| (n + 1).to_string()));
        }
        return format!("{name} {last}");
    }
    if first == "Letters" {
        return letters_name(&last).into();
    }
    match setting_name(&id) {
        Some((effect, label)) => match part_name(&id) {
            Some(part) => format!("{effect} {label} {part}"),
            None => format!("{effect} {label}"),
        },
        None => last,
    }
}

/// What the reveal keys show beyond transformFilter's own (-1 to -5), as
/// After Effects has them: E the effects, M the mask paths, F the mask
/// feathers; pressed twice TT the mask opacities, EE what expressions drive
/// and MM every mask setting.
pub(crate) const EFFECTS_ONLY: i32 = -6;
pub(crate) const MASK_PATHS: i32 = -7;
pub(crate) const MASK_FEATHERS: i32 = -8;
pub(crate) const MASK_OPACITIES: i32 = -9;
pub(crate) const EXPRESSIONS: i32 = -10;
pub(crate) const MASK_ALL: i32 = -11;
/// Every row with every section open: what those above are picked from.
const EVERYTHING: i32 = -12;

/// How deep a section's heading lies under its layer's own row.
fn depth(section: u8) -> u8 {
    match section {
        3 | 5 | 13 | 16 | 17 | 18 | 19 => 1,
        10 => 2,
        _ => 0,
    }
}

/// Of the rows after a `section`'s heading, those under it.
fn under(after: &[Row], section: u8) -> impl Iterator<Item = &Row> {
    after.iter().take_while(move |r| !matches!(r, Row::Layer(_)) && !matches!(r, Row::Group(_, s, _) if depth(*s) <= depth(section)))
}

/// What lies under the headings `folded` says are, taken from the rows from
/// `from` on.
pub(crate) fn fold(rows: &mut Vec<Row>, from: usize, folded: impl Fn(u8, &Wtf8) -> bool) {
    let mut k = from;
    while k < rows.len() {
        if let Row::Group(_, section, key) = &rows[k] {
            if folded(*section, key) {
                let n = under(&rows[k + 1..], *section).count();
                rows.drain(k + 1..k + 1 + n);
            }
        }
        k += 1;
    }
}

/// The rows of one open layer under its own, in the timeline's order: what
/// transformFilter shows, and with it what Shift has added (alsoShown).
pub(crate) fn layer_rows(scene: &Scene, i: usize, any_light: bool, failing: &Failing, rows: &mut Vec<Row>) {
    let l = &scene.layers[i];
    let chosen = l.transform_filter;
    let own = |code: i32| code >= -5;
    // Whole, nothing is added to.
    if chosen == -1 {
        return listed(scene, i, chosen, any_light, failing, rows);
    }
    if own(chosen) && l.also_shown.is_empty() {
        let mut its = Vec::new();
        listed(scene, i, chosen, any_light, failing, &mut its);
        // A heading stays where a row under it does.
        let bare = |k: usize| matches!(&its[k], Row::Group(_, section, _) if !under(&its[k + 1..], *section).any(|r| matches!(r, Row::Property(_))));
        rows.extend((0..its.len()).filter(|&k| !bare(k)).map(|k| its[k].clone()));
        return;
    }
    let mut all = Vec::new();
    listed(scene, i, EVERYTHING, any_light, failing, &mut all);
    let mut picked = vec![false; all.len()];
    let codes: Vec<i32> = std::iter::once(chosen).chain(l.also_shown.iter().copied()).collect();
    for &code in &codes {
        let mut its = Vec::new();
        if own(code) {
            listed(scene, i, code, any_light, failing, &mut its);
        }
        // Masks lie between their heading and the effects', which end the list.
        let (mut masks, mut effects) = (false, false);
        for (k, row) in all.iter().enumerate() {
            let p = match row {
                Row::Group(_, section, _) => {
                    masks = (masks || *section == 12) && *section != 2;
                    effects |= *section == 2;
                    continue;
                }
                Row::Property(p) => p,
                Row::Layer(_) | Row::Expression(_) => continue,
            };
            picked[k] |= match code {
                EFFECTS_ONLY => effects,
                MASK_PATHS => matches!(p.keys, Keys::MaskPath(_)),
                MASK_FEATHERS => matches!(p.keys, Keys::MaskSetting(_, "feather")),
                MASK_OPACITIES => matches!(p.keys, Keys::MaskSetting(_, "opacity")),
                MASK_ALL => masks,
                EXPRESSIONS => p.axes.iter().any(|&q| l.at(q).is_some_and(|c| c.has_expression())),
                _ => its.contains(row),
            };
        }
    }
    // A heading stays where a row under it does; Effects also where E asks
    // for the effects of a layer that has some.
    let effected = codes.contains(&EFFECTS_ONLY)
        && (l.applied_effects.members().iter().any(|m| m.value.to_bool(false)) || l.blur != 0.0 || l.glow != 0.0 || l.shadow != 0.0);
    for (k, row) in all.iter().enumerate() {
        match row {
            Row::Group(_, section, _) => {
                let under = all[k + 1..].iter().zip(&picked[k + 1..]).take_while(|(r, _)| !matches!(r, Row::Group(_, s, _) if depth(*s) <= depth(*section)));
                if under.into_iter().any(|(_, &p)| p) || (effected && matches!(*section, 2 | 19)) {
                    rows.push(row.clone());
                }
            }
            _ if picked[k] => rows.push(row.clone()),
            _ => {}
        }
    }
}

/// The rows as one filter (`chosen`) lists them.
fn listed(scene: &Scene, i: usize, chosen: i32, any_light: bool, failing: &Failing, rows: &mut Vec<Row>) {
    let l = &scene.layers[i];
    let kind = l.kind.as_bytes();
    // What the layer shows (transformFilter): everything (-1), what is keyed
    // or driven (U, -2), that and what was changed (UU, -4), the failing
    // expressions (-5), or one property alone (P, S, R, T, A, L).
    let everything = chosen == EVERYTHING;
    let chosen = if everything { -1 } else { chosen };
    let (modified_too, failing_only) = (chosen == -4, chosen == -5);
    let filter = if modified_too || failing_only { -2 } else { chosen };
    let shown_keyed = |q: usize| {
        if failing_only {
            return failing.contains(&(l.id.clone(), Some(q)));
        }
        let Some(c) = l.at(q) else { return false };
        !c.keys.is_empty() || c.has_expression() || (modified_too && changed_from_new(scene, l, q))
    };
    let wanted = |q: usize| filter == -1 || (filter == -2 && shown_keyed(q));
    let keyed_or_set = |p: usize| l.at(p).is_some_and(|c| c.base != 0.0 || !c.keys.is_empty());
    let parametric = wavy_render::parametric(l);
    let radial = matches!(wavy_render::generator_kind(l), b"star" | b"polygon");
    let emits = wavy_render::particles::emits(l);
    let sound = has_sound(l);
    let (mut transforms, mut effects, mut path, mut extrude, mut particles, mut light, mut surface, mut audio) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for p in 0..PROPERTY_COUNT {
        // Wiggle Paths and Taper are numbered last but listed with the rest.
        if (slot::SHAPE_WIGGLE_SIZE..=slot::SHAPE_TAPER_END_EASE).contains(&p) {
            continue;
        }
        // Orientation, numbered last too: one row of a layer in depth (a light is aimed instead),
        // which R shows with the rotations.
        if p >= slot::ORIENTATION_X {
            let shows = match filter {
                -1 => true,
                -2 => orientation::SLOTS.into_iter().any(shown_keyed),
                _ => filter == slot::ROTATION as i32,
            };
            if p == slot::ORIENTATION_X && l.three_d && kind != b"light" && shows {
                transforms.push(p);
            }
            continue;
        }
        if p == slot::AUDIO_LEVELS {
            if sound {
                if wanted(p) || filter == slot::AUDIO_LEVELS as i32 {
                    audio.push(p);
                }
                // Its Sound Effects' animated values, under it.
                if filter == -1 || filter == -2 {
                    audio.extend((PROPERTY_COUNT..PROPERTY_COUNT + l.extra_curves.len()).filter(|&c| extra_id(l, c).starts_with("Sound/") && wanted(c)));
                }
            }
            continue;
        }
        if p >= slot::LIGHT_INTENSITY {
            if !wanted(p) {
                continue;
            }
            if p == slot::SURFACE_SHINE || p == slot::SURFACE_GLOSS {
                if any_light && l.three_d && draws(l) {
                    surface.push(p);
                }
                continue;
            }
            // A light's own sliders: only those its kind has.
            if kind != b"light" {
                continue;
            }
            // LightKind: point, spot, sun, ambient, environment.
            let (k, spot, sun) = (l.light_kind, l.light_kind == 1, l.light_kind == 2);
            let everywhere = k == 3 || k == 4;
            if (p == slot::LIGHT_CONE_ANGLE || p == slot::LIGHT_CONE_FEATHER) && !spot {
                continue;
            }
            if (p == slot::LIGHT_RADIUS || p == slot::LIGHT_FALLOFF_DISTANCE) && (sun || everywhere || l.light_falloff == 0) {
                continue;
            }
            if p == slot::LIGHT_FALLOFF_DISTANCE && l.light_falloff != 1 {
                continue;
            }
            if (slot::LIGHT_AIM_X..=slot::LIGHT_AIM_Z).contains(&p) && !spot && !sun {
                continue;
            }
            if matches!(p, slot::LIGHT_SHADOW_DARKNESS | slot::LIGHT_SHADOW_SOFTNESS | slot::LIGHT_SHADOW_DIFFUSION) && (!l.light_shadows || everywhere) {
                continue;
            }
            // (Numbered last, listed with the rest of its shadows'.)
            let at = light.iter().position(|&o| p == slot::LIGHT_SHADOW_DIFFUSION && o > slot::LIGHT_SHADOW_SOFTNESS).unwrap_or(light.len());
            light.insert(at, p);
            continue;
        }
        if p == slot::TIME_REMAP {
            // A video layer's remapped clock sits with its transform.
            if kind == b"video" && l.time_remap && wanted(p) {
                transforms.push(p);
            }
            continue;
        }
        if p >= slot::PARTICLE_RATE {
            if emits && wanted(p) {
                particles.push(p);
            }
            continue;
        }
        if p >= slot::EXTRUDE_DEPTH {
            if wanted(p) && (kind == b"shape" || kind == b"text" || parametric) && (l.three_d || keyed_or_set(slot::EXTRUDE_DEPTH)) {
                extrude.push(p);
            }
            continue;
        }
        if p >= slot::WIPE_LINEAR_COMPLETION {
            // The wipes' sliders, for as long as the effect is on the layer.
            let effect = if p < slot::WIPE_RADIAL_COMPLETION { "Linear Wipe" } else { "Radial Wipe" };
            if wanted(p) && l.applied_effects.bool_or(effect, false) && !l.hidden_effects.bool_or(effect, false) {
                path.push(p);
            }
            continue;
        }
        if p >= slot::SHAPE_WIDTH {
            // Trim Paths and the other modifiers: each under its own heading
            // (below), not in the path's list.
            if p >= slot::SHAPE_TRIM_START {
                continue;
            } else {
                if !parametric {
                    continue;
                }
                let generator = wavy_render::generator_kind(l);
                if (p == slot::SHAPE_WIDTH || p == slot::SHAPE_HEIGHT) && radial {
                    continue;
                }
                if (p == slot::SHAPE_POINTS || p == slot::OUTER_RADIUS) && !radial {
                    continue;
                }
                if p == slot::INNER_RADIUS && generator != b"star" {
                    continue;
                }
                if p == slot::SHAPE_ROUNDNESS && generator == b"circle" {
                    continue;
                }
            }
            path.extend(wanted(p).then_some(p));
            continue;
        }
        if (slot::ANCHOR_Z..=slot::SCALE_Z).contains(&p) && !l.three_d {
            continue;
        }
        if p == slot::CAMERA_ZOOM && kind != b"camera" {
            continue;
        }
        let anchor = (slot::ANCHOR_X..=slot::ANCHOR_Z).contains(&p);
        if kind == b"camera" && (p == slot::SCALE_X || p == slot::SCALE_Y || p == slot::OPACITY || p == slot::SCALE_Z || anchor) {
            continue;
        }
        if kind == b"empty" && p == slot::OPACITY {
            continue;
        }
        // A light is a place and an aim: it has no size, turn or opacity.
        if kind == b"light"
            && (matches!(p, slot::SCALE_X | slot::SCALE_Y | slot::ROTATION | slot::OPACITY | slot::SCALE_Z | slot::ROTATION_X | slot::ROTATION_Y) || anchor)
        {
            continue;
        }
        let effect = p == 6 || p == 7;
        if effect && !text_animation_on(l) {
            continue;
        }
        if !separated(l, p) && p != group_of(p) {
            continue;
        }
        if filter >= 0 && group_of(p) as i32 != filter {
            continue;
        }
        if filter == -2 && !shown_keyed(p) && (separated(l, p) || !dimensions(l, p).into_iter().any(shown_keyed)) {
            continue;
        }
        if effect {
            effects.push(p);
        } else {
            transforms.push(p);
        }
    }
    // A camera's Focus Distance once it is animated, under its Zoom.
    if kind == b"camera" && filter < 0 {
        transforms.extend((PROPERTY_COUNT..PROPERTY_COUNT + l.extra_curves.len()).filter(|&c| extra_id(l, c).starts_with("Lens/") && wanted(c)));
    }
    transforms.sort_by_key(|&p| transform_place(p));

    let heading = |rows: &mut Vec<Row>, section: u8| rows.push(Row::Group(i, section, Wtf8::new()));
    // An instance's Essential Properties (After Effects' Master Properties),
    // first: its template's controls of numbers.
    if wavy_core::essential::is_instance(l) && filter < 0 {
        let own = crate::essential::timeline_rows(scene, i);
        let shown: Vec<_> = own.into_iter().filter(|(_, axes, _)| filter == -1 || axes.iter().any(|&q| shown_keyed(q))).collect();
        if !shown.is_empty() {
            heading(rows, 15);
            if l.extra.get(wavy_core::essential::OPEN).is_none_or(|v| v.to_bool(true)) || filter != -1 || everything {
                for (name, axes, k) in shown {
                    rows.push(Row::Property(PropertyRow { layer: i, name, axes, name_left: name_left(1), guides: 1, keys: Keys::Essential(k) }));
                }
            }
        }
    }
    let row = |p: usize, guides: u8| {
        let paired = p < PROPERTY_COUNT && !separated(l, p) && dimensions(l, p).len() > 1;
        let name = if paired {
            match p {
                slot::POSITION_X => "Position",
                slot::ANCHOR_X => "Anchor Point",
                slot::ORIENTATION_X => "Orientation",
                _ => "Scale",
            }
            .to_string()
        } else if guides == 7 {
            // Under its own Text Animation's heading, In and Out need no more.
            match p {
                6 => "In".into(),
                7 => "Out".into(),
                _ => extra_id(l, p).rsplit('/').next().unwrap_or("").into(),
            }
        } else {
            property_name(l, p)
        };
        let axes = if paired { dimensions(l, p) } else { vec![p] };
        Row::Property(PropertyRow { layer: i, name, axes, name_left: name_left(guides), guides, keys: Keys::Numbers })
    };
    // An added curve's, a point's or a colour's parts on one line.
    let whole = |p: usize, name: Option<String>, guides: u8| {
        let parts = parts::of(l, p);
        let axes = parts.map_or_else(|| vec![p], |parts| parts.curves().to_vec());
        let name = name.unwrap_or_else(|| if parts.is_some() { whole_name(l, p) } else { property_name(l, p) });
        Row::Property(PropertyRow { layer: i, name, axes, name_left: name_left(guides), guides, keys: Keys::Numbers })
    };

    if !transforms.is_empty() {
        heading(rows, 1);
        if l.transform_expanded || filter != -1 || everything {
            rows.extend(transforms.iter().map(|&p| row(p, 1)));
        }
    }
    for at in &l.additional_transforms {
        rows.push(Row::Group(i, 11, at.id.clone()));
        if !(at.expanded || filter != -1 || everything) {
            continue;
        }
        let id = at.id.to_string();
        let curve = |name: &str| l.find_extra(&Wtf8::from(format!("Xform/{id}/{name}")));
        // `like`: the layer's own property it is another of, which P, S, R and A
        // show with it.
        let mut add = |like: usize, name: &str, p: Option<usize>, axes: &[Option<usize>]| {
            if filter >= 0 && filter != like as i32 {
                return;
            }
            let Some(p) = p.filter(|&p| filter != -2 || shown_keyed(p) || axes.iter().flatten().any(|&q| shown_keyed(q))) else { return };
            let axes = if axes.is_empty() { vec![p] } else { axes.iter().flatten().copied().collect() };
            rows.push(Row::Property(PropertyRow { layer: i, name: name.into(), axes, name_left: name_left(1), guides: 1, keys: Keys::Numbers }));
        };
        let deep = |a: Option<usize>, b: Option<usize>, c: Option<usize>| if l.three_d { vec![a, b, c] } else { vec![a, b] };
        for (apart, names, paired, like) in [
            (at.separate_anchor, ["AnchorX", "AnchorY", "AnchorZ"], "Anchor Point", slot::ANCHOR_X),
            (at.separate_position, ["PositionX", "PositionY", "PositionZ"], "Position", slot::POSITION_X),
            (at.separate_scale, ["ScaleX", "ScaleY", "ScaleZ"], "Scale", slot::SCALE_X),
        ] {
            let [x, y, z] = names.map(curve);
            if !apart {
                add(like, paired, x, &deep(x, y, z));
                continue;
            }
            let labels = match paired {
                "Anchor Point" => ["X Anchor Point", "Y Anchor Point", "Z Anchor Point"],
                "Position" => ["X Position", "Y Position", "Z Position"],
                _ => ["X Scale", "Y Scale", "Z Scale"],
            };
            add(like, labels[0], x, &[]);
            add(like, labels[1], y, &[]);
            if l.three_d {
                add(like, labels[2], z, &[]);
            }
        }
        let [rotation, rx, ry] = ["Rotation", "RotationX", "RotationY"].map(curve);
        if !l.three_d {
            add(slot::ROTATION, "Rotation", rotation, &[]);
        } else {
            let turned = ["OrientationX", "OrientationY", "OrientationZ"].map(curve);
            add(slot::ROTATION, "Orientation", turned[0], &turned);
            add(slot::ROTATION, "X Rotation", rx, &[]);
            add(slot::ROTATION, "Y Rotation", ry, &[]);
            add(slot::ROTATION, "Z Rotation", rotation, &[]);
        }
    }
    // A path's outline is keyed on its Path line.
    let path_line = kind == b"shape" && wavy_render::shape_from_points(l) && {
        let keyed = l.find_extra(&Wtf8::from("Shape/path".to_string())).and_then(|c| l.at(c)).is_some_and(|c| !c.keys.is_empty());
        filter == -1 || (filter == -2 && !failing_only && (modified_too || keyed))
    };
    // The modifiers in use (or with a row the filter shows), each under its
    // own heading, in the order the outline goes through them.
    let modifiers: Vec<(&wavy_render::modifiers::Modifier, Vec<usize>)> = if kind == b"shape" || parametric {
        wavy_render::modifiers::MODIFIERS
            .iter()
            .filter_map(|m| {
                let shown: Vec<usize> = m.settings.iter().map(|&(p, _)| p).filter(|&p| wanted(p)).collect();
                let visible = if filter == -1 { wavy_render::modifiers::in_use(l, m) } else { !shown.is_empty() };
                visible.then_some((m, shown))
            })
            .collect()
    } else {
        Vec::new()
    };
    if !path.is_empty() || path_line || !modifiers.is_empty() {
        heading(rows, 4);
        if l.contents_expanded || filter == -2 || everything {
            if path_line || !path.is_empty() {
                heading(rows, 5);
                if l.path_expanded || filter == -2 || everything {
                    if path_line {
                        let axes = l.find_extra(&Wtf8::from("Shape/path".to_string())).into_iter().collect();
                        rows.push(Row::Property(PropertyRow { layer: i, name: "Path".into(), axes, name_left: name_left(3), guides: 3, keys: Keys::ShapePath }));
                    }
                    rows.extend(path.iter().map(|&p| row(p, 3)));
                }
            }
            for (m, shown) in &modifiers {
                rows.push(Row::Group(i, 18, Wtf8::from(m.id)));
                if wavy_render::modifiers::is_open(l, m.id) || filter != -1 || everything {
                    rows.extend(shown.iter().map(|&p| row(p, 3)));
                }
            }
            // A shape's Gradient Fill and Gradient Stroke under its Shape
            // Setup: their Start and End Points, keyed as any (After
            // Effects' shape operators).
            for (section, stroke) in [(16u8, false), (17u8, true)] {
                use wavy_render::shapegradient as sg;
                let on = sg::gradient_of(l, stroke).is_some() && if stroke { l.stroke_width > 0.0 } else { l.shape_fill };
                let curve = |end: bool, axis: usize| l.find_extra(&sg::point_curve(stroke, end, axis));
                let (Some(sx), Some(sy), Some(ex), Some(ey)) = (curve(false, 0), curve(false, 1), curve(true, 0), curve(true, 1)) else { continue };
                let pair = |a: usize, b: usize| filter == -1 || shown_keyed(a) || shown_keyed(b);
                if !on || (!pair(sx, sy) && !pair(ex, ey)) {
                    continue;
                }
                heading(rows, section);
                if crate::timeline::gradient_open(l, stroke) || filter != -1 || everything {
                    for (name, axes) in [("Start Point", [sx, sy]), ("End Point", [ex, ey])] {
                        if pair(axes[0], axes[1]) {
                            rows.push(Row::Property(PropertyRow { layer: i, name: name.into(), axes: axes.to_vec(), name_left: name_left(3), guides: 3, keys: Keys::Numbers }));
                        }
                    }
                }
            }
        }
    }
    let filtered = filter == -2 || everything;
    for (section, list, open) in [
        (6, &extrude, l.extrude_expanded || filtered),
        (7, &particles, l.particles_expanded || filtered),
        (8, &light, l.light_expanded || filtered),
        (9, &surface, l.surface_expanded || filtered),
        (14, &audio, l.extra.get("audioExpanded").is_none_or(|v| v.to_bool(true)) || filter != -1 || everything),
    ] {
        if list.is_empty() {
            continue;
        }
        heading(rows, section);
        if open {
            rows.extend(list.iter().map(|&p| row(p, 1)));
        }
    }

    // Masks, each under its own heading.
    if !l.masks.is_empty() {
        heading(rows, 12);
        if l.masks_expanded || filter != -1 || everything {
            for (m, mask) in l.masks.iter().enumerate() {
                rows.push(Row::Group(i, 13, Wtf8::from(m.to_string())));
                if !(mask.as_object().is_none_or(|o| o.bool_or("expanded", true)) || filter != -1 || everything) {
                    continue;
                }
                let curve = |what: &str| l.find_extra(&Wtf8::from(format!("Mask/{m}/{what}")));
                let driven = |c: Option<usize>| c.and_then(|c| l.at(c)).is_some_and(|c| !c.keys.is_empty() || c.has_expression());
                let mut line = |name: &str, curve: Option<usize>, keys: Keys| {
                    rows.push(Row::Property(PropertyRow { layer: i, name: name.into(), axes: curve.into_iter().collect(), name_left: name_left(3), guides: 3, keys }));
                };
                let path_keyed = curve("path").and_then(|c| l.at(c)).is_some_and(|c| !c.keys.is_empty());
                if filter == -1 || (filter == -2 && !failing_only && (modified_too || path_keyed)) {
                    line("Mask Path", curve("path"), Keys::MaskPath(m));
                }
                for (what, name) in [("feather", "Mask Feather"), ("opacity", "Mask Opacity"), ("expansion", "Mask Expansion")] {
                    if filter == -1 || (filter == -2 && driven(curve(what))) {
                        line(name, curve(what), Keys::MaskSetting(m, what));
                    }
                }
                // Where Track Mask carries it, once it has.
                for (what, name) in [("offsetX", "Mask Offset X"), ("offsetY", "Mask Offset Y")] {
                    if let Some(c) = curve(what) {
                        if filter == -1 || (filter == -2 && driven(Some(c))) {
                            line(name, Some(c), Keys::Numbers);
                        }
                    }
                }
            }
        }
    }

    // The Effect section: Text Animation, and the parameters that have curves.
    if matches!(kind, b"empty" | b"camera" | b"light") {
        return;
    }
    let stack = if text_animation_on(l) { edit::text_animator_order(&l.character_animation) } else { Vec::new() };
    let stacked = stack.len() > 1;
    let mut stacks: Vec<Vec<usize>> = vec![Vec::new(); stack.len()];
    let mut parameters = Vec::new();
    for c in PROPERTY_COUNT..PROPERTY_COUNT + l.extra_curves.len() {
        // A value with parts goes by its first, shown where any of them is.
        let parts = parts::of(l, c);
        let keyed = || parts.map_or_else(|| shown_keyed(c), |parts| parts.curves().iter().any(|&q| shown_keyed(q)));
        if filter >= 0 || parts.is_some_and(|parts| parts.at > 0) || (filter == -2 && !keyed()) {
            continue;
        }
        let id = extra_id(l, c);
        if id.starts_with("Xform/") || id.starts_with("Mask/") || id.starts_with("Sound/") || id.starts_with(wavy_core::essential::CURVES) || wavy_render::shapegradient::is_point_curve(&id) {
            continue;
        }
        if let Some(uid) = id.strip_prefix("TextAnim/").map(|rest| rest.split('/').next().unwrap_or("")) {
            if let Some(n) = stack.iter().position(|u| u.to_string() == uid) {
                stacks[n].push(c);
                continue;
            }
        }
        parameters.push(c);
    }
    if !stack.is_empty() {
        // The edited one's In and Out first, then its own curves.
        let here = edit::text_animator_uid(&l.character_animation);
        if let Some(n) = stack.iter().position(|u| *u == here) {
            stacks[n].splice(0..0, effects.iter().copied());
        }
    }
    if !(filter == -1 || !effects.is_empty() || !parameters.is_empty()) {
        return;
    }
    // Every effect on the layer, in the order they run, its settings that have
    // curves under it.
    let mut under: Vec<(String, Vec<usize>)> = wavy_render::effects::effect_order(l)
        .into_iter()
        .filter(|n| n != "Text-Animation" && n != crate::effectsetting::CONTROLS && edit::effect_present(l, n))
        .map(|n| (n, Vec::new()))
        .collect();
    parameters.retain(|&c| {
        let id = extra_id(l, c);
        let its = id.rsplit_once('/').and_then(|(effect, _)| under.iter_mut().find(|(n, _)| n == effect));
        its.map(|(_, list)| list.push(c)).is_none()
    });
    heading(rows, 2);
    if !(l.effects_expanded || filter != -1 || everything) {
        return;
    }
    if !effects.is_empty() || stacks.iter().any(|mine| !mine.is_empty()) {
        rows.push(Row::Group(i, 3, Wtf8::new()));
        if l.text_animation_expanded || filter != -1 || everything {
            if !stacked {
                let list = if stack.is_empty() { &effects } else { &stacks[0] };
                rows.extend(list.iter().map(|&p| row(p, 3)));
            } else {
                for (uid, mine) in stack.iter().zip(&stacks) {
                    if mine.is_empty() {
                        continue;
                    }
                    rows.push(Row::Group(i, 10, uid.clone()));
                    if !l.folded_text_animations.contains(uid) || filter == -2 || everything {
                        rows.extend(mine.iter().map(|&p| row(p, 7)));
                    }
                }
            }
        }
    }
    for (name, list) in under {
        if filter != -1 && list.is_empty() {
            continue;
        }
        let open = effect_open(l, &name);
        rows.push(Row::Group(i, 19, Wtf8::from(name.as_str())));
        if open || filter != -1 || everything {
            rows.extend(list.iter().map(|&p| whole(p, setting_name(&extra_id(l, p)).map(|(_, label)| label), 3)));
        }
    }
    rows.extend(parameters.iter().map(|&p| whole(p, None, 1)));
}

/// propertyChangedFromNew: a transform or effect slider set away from where
/// a new layer has it.
fn changed_from_new(scene: &Scene, l: &Layer, q: usize) -> bool {
    if q >= PROPERTY_COUNT {
        return false;
    }
    let initial = match q {
        slot::POSITION_X => f64::from(scene.width) / 2.0,
        slot::POSITION_Y => f64::from(scene.height) / 2.0,
        _ => Layer::new().p[q].base,
    };
    (l.p[q].base - initial).abs() > 1e-6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(json: &str) -> Scene {
        let doc = format!(r#"{{"format":"wavy-flo","version":1,"composition":{{"width":640,"height":360,"fps":30,"duration":90}},"layers":[{json}]}}"#);
        wavy_core::project::read_project(doc.as_bytes()).expect("reads")
    }

    fn shown(s: &Scene) -> Vec<String> {
        let mut rows = Vec::new();
        layer_rows(s, 0, s.layers.iter().any(|l| l.kind == "light"), &Failing::default(), &mut rows);
        rows.iter()
            .map(|r| match r {
                Row::Layer(_) => "Layer".into(),
                Row::Group(_, 18, key) => format!("# 18 {key}"),
                Row::Group(_, section, _) => format!("# {section}"),
                Row::Property(p) => format!("{} x{}", p.name, p.axes.len()),
                Row::Expression(e) => format!("Expression: {}", e.name),
            })
            .collect()
    }

    #[test]
    fn a_path_shape_lists_as_the_timeline_does() {
        let s = scene(r#"{"name":"P","type":"shape","shapeKind":"path","transformExpanded":true,"shapePoints":[{"p":[0,0],"in":[0,0],"out":[0,0]}]}"#);
        let rows = shown(&s);
        let head: Vec<&str> = rows.iter().map(String::as_str).take(9).collect();
        assert_eq!(head, ["# 1", "Anchor Point x2", "Position x2", "Scale x2", "Rotation x1", "Opacity x1", "# 4", "# 5", "Path x0"]);
        // No modifier in use: none listed, the path's list holding none of them.
        assert!(!rows.iter().any(|r| r.starts_with("# 18") || r.starts_with("Trim")), "{rows:?}");
        assert_eq!(rows.last().map(String::as_str), Some("# 2"));
    }

    /// Each modifier in use under its own heading, in the order the outline
    /// goes through them, its settings under it unless folded; one at rest
    /// and not added, not there.
    #[test]
    fn modifiers_in_use_list_under_their_own_headings() {
        let s = scene(
            r#"{"name":"P","type":"shape","shapeKind":"star","properties":{"shapeTrimEnd":{"value":75},"shapeWiggleSize":{"value":5}},"shapeModifiers":["dashes"],"shapeModifiersOpen":{"dashes":false}}"#,
        );
        let rows = shown(&s);
        let at = |name: &str| rows.iter().position(|r| r == name).unwrap_or_else(|| panic!("{name} in {rows:?}"));
        assert!(at("# 18 wiggle") < at("# 18 trim") && at("# 18 trim") < at("# 18 dashes"), "{rows:?}");
        assert_eq!(&rows[at("# 18 trim") + 1..at("# 18 trim") + 4], ["Trim Start x1", "Trim End x1", "Trim Offset x1"]);
        assert_eq!(rows[at("# 18 wiggle") + 1], "Wiggle Size x1");
        assert!(rows[at("# 18 dashes") + 1].starts_with('#'), "folded: its heading alone");
        assert!(!rows.contains(&"# 18 zigzag".to_string()));
        assert!(at("# 18 wiggle") > at("Outer Radius x1"), "after the path's own");
    }

    #[test]
    fn a_gradient_fill_lists_its_points_under_the_shape() {
        let curves = ["Start.x", "Start.y", "End.x", "End.y"].map(|c| format!(r#"{{"id":"Gradient Fill/{c}","curve":{{"value":1}}}}"#)).join(",");
        let json = format!(
            r#"{{"name":"G","type":"shape","shapeKind":"rect","gradientFill":{{"type":1,"stops":[[0,1,1,1,1,0.5],[1,0,0,0,1,0.5]]}},"extraCurves":[{curves}]}}"#
        );
        let s = scene(&json);
        let rows = shown(&s);
        let at = |name: &str| rows.iter().position(|r| r == name).unwrap_or_else(|| panic!("{name} in {rows:?}"));
        assert_eq!(at("# 16") + 1, at("Start Point x2"));
        assert_eq!(at("Start Point x2") + 1, at("End Point x2"));
        assert!(at("# 16") > at("# 5"), "under the Shape Setup");
        assert_eq!(rows.last().map(String::as_str), Some("# 2"), "none of its curves among the effects'");
        assert_eq!(property_name(&s.layers[0], wavy_core::project::PROPERTY_COUNT + 2), "Fill End Point X");
    }

    #[test]
    fn a_star_has_its_radii_and_no_width() {
        let s = scene(r#"{"name":"S","type":"shape","shapeKind":"star"}"#);
        let rows = shown(&s);
        assert_eq!(&rows[..3], ["# 1", "# 4", "# 5"]);
        assert!(rows.contains(&"Inner Radius x1".to_string()));
        assert!(!rows.contains(&"Width x1".to_string()));
    }

    #[test]
    fn a_masked_layer_lists_each_mask_and_its_settings() {
        let s = scene(r#"{"name":"F","type":"fill","masks":[{"name":"Mask 1","points":[],"feather":4},{"name":"Mask 2","points":[],"expanded":false}]}"#);
        let rows = shown(&s);
        assert_eq!(rows, ["# 1", "# 12", "# 13", "Mask Path x0", "Mask Feather x0", "Mask Opacity x0", "Mask Expansion x0", "# 13", "# 2"]);
    }

    #[test]
    fn the_reveal_keys_pick_masks_effects_and_expressions() {
        use std::sync::Arc;
        let mut s = scene(r#"{"name":"F","type":"fill","masks":[{"name":"Mask 1","points":[]},{"name":"Mask 2","points":[],"expanded":false}]}"#);
        let set = |s: &mut Scene, codes: &[i32]| {
            let l = Arc::make_mut(&mut s.layers[0]);
            (l.transform_filter, l.also_shown) = (codes[0], codes[1..].to_vec());
        };
        set(&mut s, &[MASK_PATHS]);
        assert_eq!(shown(&s), ["# 12", "# 13", "Mask Path x0", "# 13", "Mask Path x0"]);
        set(&mut s, &[MASK_FEATHERS]);
        assert_eq!(shown(&s), ["# 12", "# 13", "Mask Feather x0", "# 13", "Mask Feather x0"]);
        set(&mut s, &[MASK_ALL]);
        assert_eq!(shown(&s).len(), 11);
        set(&mut s, &[slot::OPACITY as i32, MASK_OPACITIES]);
        assert_eq!(shown(&s), ["# 1", "Opacity x1", "# 12", "# 13", "Mask Opacity x0", "# 13", "Mask Opacity x0"]);
        set(&mut s, &[slot::OPACITY as i32]);
        assert_eq!(shown(&s), ["# 1", "Opacity x1"], "no heading of a mask with nothing under it");
        set(&mut s, &[EFFECTS_ONLY]);
        assert!(shown(&s).is_empty(), "no effects, nothing");
        Arc::make_mut(&mut s.layers[0]).blur = 4.0;
        assert_eq!(shown(&s), ["# 2", "# 19"]);
        wavy_core::edit::set_expression_text(&mut Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION], "time * 10");
        set(&mut s, &[EXPRESSIONS]);
        assert_eq!(shown(&s), ["# 1", "Rotation x1"]);
    }

    /// After Effects' order, the Orientation on one row and each of the three rotations on a row
    /// of its own -- also of a project that has them held together, as the Qt program could.
    #[test]
    fn a_3d_layer_under_a_light_has_three_rotation_rows_and_a_surface() {
        for held in [false, true] {
            let s = scene(&format!(r#"{{"name":"F","type":"fill","threeD":true,"transformExpanded":true,"separateRotation":{}}},{{"name":"L","type":"light","threeD":true}}"#, !held));
            let rows = shown(&s);
            assert_eq!(&rows[..9], ["# 1", "Anchor Point x3", "Position x3", "Scale x3", "Orientation x3", "X Rotation x1", "Y Rotation x1", "Z Rotation x1", "Opacity x1"]);
            assert_eq!(&rows[9..], ["# 9", "Shine x1", "Gloss x1", "# 2"]);
        }
    }

    /// Dimensions apart are listed where the whole would be; what After Effects has no such
    /// row for comes after them.
    #[test]
    fn dimensions_apart_keep_the_place_of_the_whole() {
        let s = scene(r#"{"name":"C","type":"camera","threeD":true,"transformExpanded":true,"separatePosition":true}"#);
        let rows = shown(&s);
        assert_eq!(&rows[..9], ["# 1", "X Position x1", "Y Position x1", "Z Position x1", "Orientation x3", "X Rotation x1", "Y Rotation x1", "Z Rotation x1", "Zoom x1"]);
        let s = scene(r#"{"name":"F","type":"fill","transformExpanded":true,"separateScale":true,"separateAnchor":true}"#);
        let rows = shown(&s);
        assert_eq!(&rows[..8], ["# 1", "X Anchor Point x1", "Y Anchor Point x1", "Position x2", "X Scale x1", "Y Scale x1", "Rotation x1", "Opacity x1"]);
    }

    /// An Orientation is of what stands in depth and is not aimed: R shows it with the rotations,
    /// U when it has a key, and a transform stacked on such a layer has one as the first has.
    #[test]
    fn an_orientation_is_listed_where_there_is_depth() {
        use std::sync::Arc;
        let mut s = scene(r#"{"name":"L","type":"light","threeD":true,"transformExpanded":true}"#);
        assert!(!shown(&s).contains(&"Orientation x3".to_string()), "a light is aimed");
        let set = |s: &mut Scene, f: &dyn Fn(&mut Layer)| f(Arc::make_mut(&mut s.layers[0]));
        s = scene(r#"{"name":"F","type":"fill","transformExpanded":true}"#);
        assert!(!shown(&s).iter().any(|r| r.starts_with("Orientation")), "a flat layer");
        set(&mut s, &|l| {
            (l.three_d, l.transform_filter) = (true, slot::ROTATION as i32);
        });
        assert_eq!(shown(&s), ["# 1", "Orientation x3", "X Rotation x1", "Y Rotation x1", "Z Rotation x1"]);
        set(&mut s, &|l| {
            l.transform_filter = -2;
            l.p[slot::OPACITY].keys.edit(|list| wavy_core::keys::set(list, 0.0, 1.0));
        });
        assert_eq!(shown(&s), ["# 1", "Opacity x1"]);
        wavy_core::edit::set_animated(&mut s, 0, slot::ORIENTATION_Z, 0.0, 30.0, true);
        assert_eq!(shown(&s), ["# 1", "Orientation x3", "Opacity x1"]);

        set(&mut s, &|l| {
            l.transform_filter = -1;
            wavy_core::edit::add_additional_transform(l, "");
        });
        let rows = shown(&s);
        let stacked: Vec<&str> = rows.iter().rposition(|r| r == "Anchor Point x3").map(|at| rows[at..].iter().take(7).map(String::as_str).collect()).unwrap_or_default();
        assert_eq!(stacked, ["Anchor Point x3", "Position x3", "Scale x3", "Orientation x3", "X Rotation x1", "Y Rotation x1", "Z Rotation x1"], "{rows:?}");
        let l = &s.layers[0];
        let turned = l.find_extra(&wavy_core::project::transform_curve(&l.additional_transforms[0].id, "OrientationY")).expect("its curve");
        assert_eq!([slot::ORIENTATION_Y, turned].map(|p| (property_name(l, p), together(l, p - 1, 3))), [(); 2].map(|_| ("Y Orientation".to_string(), "Orientation".to_string())));
        assert!(!angle(l, slot::ORIENTATION_Y) && !angle(l, turned) && angle(l, slot::ROTATION_Y), "once around: no turns are counted");
    }
}
