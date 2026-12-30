//! Layer and Main commands the Qt program has beside the usual ones: Split
//! Text, Rename Layers, Scatter Layers, Repeat Layers, paragraph and point
//! text, Crop Main to the Region of Interest and the intro and outro marks.

use crate::modal::ShowModal as _;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, sort_markers, Json, Layer, Marker, Property, Wtf8, MAX_LAYERS_PER_COMPOSITION};

use crate::app::State;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// A property's value and keys moved by as much.
pub(crate) fn shift_all(p: &mut Property, by: f64) {
    if by == 0.0 {
        return;
    }
    p.base += by;
    p.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by));
}

/// A property's value, keys and the handles of their own curves scaled.
fn scale_all(p: &mut Property, by: f64) {
    if by == 1.0 {
        return;
    }
    p.base *= by;
    p.keys.edit(|list| {
        for k in list.keys_mut() {
            k.value *= by;
            if k.custom && k.absolute {
                k.curve[1] *= by;
                k.curve[3] *= by;
            }
        }
    });
}

/// Layers that have a place of their own to be strewn or repeated.
fn placeable(l: &Layer) -> bool {
    !l.locked && !["camera", "light", "audio", "structure"].contains(&&*l.kind.to_str())
}

/// The picked layers, top first, without those held by another picked one.
fn outermost(s: &State, chosen: &[usize]) -> Vec<usize> {
    let ids: HashSet<Wtf8> = chosen.iter().map(|&i| s.scene.layers[i].id.clone()).collect();
    chosen
        .iter()
        .copied()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            !ids.contains(&l.group_id) && !ids.contains(&l.structure_id)
        })
        .collect()
}

fn select(s: &mut State, ids: &HashSet<Wtf8>) {
    s.picked = (0..s.scene.layers.len()).filter(|&i| ids.contains(&s.scene.layers[i].id)).collect();
    s.chosen = s.picked.iter().next().copied();
    s.scene.selected = s.chosen.map_or(-1, |c| c as i32);
    s.keys.clear();
}

fn layer_mut(layers: &mut [Arc<Layer>], i: usize) -> &mut Layer {
    Arc::make_mut(&mut layers[i])
}

// ---- Split Text -------------------------------------------------------------------

/// textCommandTargets: the selected text layers; with nothing selected, every
/// text layer of the Main (or of the group being worked in).
pub fn text_command_targets(s: &State) -> Vec<usize> {
    let picked: Vec<usize> = if s.picked.len() > 1 { s.picked.iter().copied().collect() } else { s.chosen.into_iter().collect() };
    let is_text = |i: usize| s.scene.layers.get(i).is_some_and(|l| l.kind == "text");
    if !picked.is_empty() {
        return picked.into_iter().filter(|&i| is_text(i)).collect();
    }
    (0..s.scene.layers.len()).filter(|&i| is_text(i) && s.scene.layers[i].group_id == s.group).collect()
}

/// Layer > Karaoke from Markers: each text's markers say when its words are
/// sung, and its Sung animation colours them in that time. One step to undo.
pub fn karaoke_from_markers(s: &mut State) {
    let targets = text_command_targets(s);
    let mut next = s.scene.clone();
    let timed = wavy_render::sung::karaoke_from_markers(&mut next, &targets);
    if timed == 0 {
        s.status = "Karaoke from Markers: put a marker where each word of a text is sung (Ctrl+* on the layer, or * on the Main as it plays) and one more where the last ends, then choose it again.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.mark();
    s.status = format!("{timed} text{} colour their words at the markers: their Sung animation, its colour in Text Animation.", if timed == 1 { "" } else { "s" });
}

/// Layer > Text > Split Text into Lines (0), Words (1) or Letters (2): each made a
/// text layer of its own standing where it stood; the text kept, hidden,
/// below them.
pub fn split_text(s: &mut State, per: i32) {
    let kind = ["line", "word", "letter"][per.clamp(0, 2) as usize];
    let frame = s.scene.frame;
    let mut why = String::new();
    let mut splits: Vec<(usize, Vec<Layer>)> = Vec::new();
    let mut count = 0;
    for index in s.targets() {
        let l = (*s.scene.layers[index]).clone();
        if &*l.kind.to_str() != "text" {
            continue;
        }
        if l.applied_effects.bool_or("Text Along Path", false) && !l.hidden_effects.bool_or("Text Along Path", false) {
            why = "Text Along Path sets these letters on its path: turn it off to split the text.".into();
            continue;
        }
        if !l.masks.is_empty() {
            why = "A mask is drawn over the whole text: take it off to split the text.".into();
            continue;
        }
        let renderer = s.renderer_ready();
        let found = renderer.text_pieces(&l, per);
        if found.len() < 2 {
            why = format!("{} is a single {kind} already.", l.name.to_str());
            continue;
        }
        // Holding still, each piece gets its own middle for its anchor;
        // moving, each keeps the text's anchor moved by as much as its
        // letters stand apart, so the keys play as they did on the whole.
        let moves = |p: &Property| !p.keys.is_empty() || p.has_expression();
        let still = !l.extra.get("autoOrient").is_some_and(|v| v.to_bool(false))
            && l.additional_transforms.is_empty()
            && [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z, slot::ROTATION, slot::ROTATION_X, slot::ROTATION_Y, slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z]
                .iter()
                .all(|&p| !moves(&l.p[p]));
        let (flat_2d, flat_3d) = {
            let mut flat = s.scene.clone();
            let own = Arc::make_mut(&mut flat.layers[index]);
            own.parent_id = Wtf8::new();
            own.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            own.parent_bind_3d_general = false;
            let frames = Frames::new(&flat);
            (frames.world_transform_2d(index, frame), frames.world_matrix(index, frame))
        };
        let mut pieces = Vec::new();
        for (text, was) in found {
            let mut piece = l.clone();
            piece.id = wavy_core::project::new_id();
            piece.text = text.as_str().into();
            piece.rich_html = Wtf8::new();
            piece.paragraph_width = 0.0;
            piece.named_by_hand = false;
            edit::follow_text_name(&mut piece);
            let Some(now) = s.renderer_ready().letters_box(&piece) else { continue };
            if still {
                let (nx, ny) = now.center();
                piece.p[slot::ANCHOR_X].base = nx;
                piece.p[slot::ANCHOR_Y].base = ny;
                let (wx, wy) = was.center();
                if l.three_d {
                    let at = flat_3d.map([wx as f32, wy as f32, l.p[slot::ANCHOR_Z].base as f32]);
                    piece.p[slot::POSITION_X].base = f64::from(at[0]) - l.main_x;
                    piece.p[slot::POSITION_Y].base = f64::from(at[1]) - l.main_y;
                    piece.p[slot::POSITION_Z].base = f64::from(at[2]) - l.main_z;
                } else {
                    let (x, y) = flat_2d.map(wx, wy);
                    piece.p[slot::POSITION_X].base = x - l.main_x;
                    piece.p[slot::POSITION_Y].base = y - l.main_y;
                }
            } else {
                let (wx, wy) = was.center();
                let (nx, ny) = now.center();
                shift_all(&mut piece.p[slot::ANCHOR_X], -(wx - nx));
                shift_all(&mut piece.p[slot::ANCHOR_Y], -(wy - ny));
            }
            pieces.push(piece);
        }
        if pieces.len() < 2 {
            continue;
        }
        count += pieces.len();
        splits.push((index, pieces));
    }
    if splits.is_empty() {
        s.status = if why.is_empty() { format!("Select a text layer to split into {kind}s.") } else { why };
        return;
    }
    if s.scene.layers.len() + count > MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("That would make {} layers, more than a Main can carry ({MAX_LAYERS_PER_COMPOSITION}).", s.scene.layers.len() + count);
        return;
    }
    s.history.checkpoint(&s.scene);
    // From the lowest text up, so the places of those still to come hold.
    splits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut made = HashSet::new();
    for (index, pieces) in splits {
        layer_mut(&mut s.scene.layers, index).visible = false;
        for (k, piece) in pieces.into_iter().enumerate() {
            made.insert(piece.id.clone());
            s.scene.layers.insert(index + k, Arc::new(piece));
        }
    }
    select(s, &made);
    s.mark();
    s.status = format!("Split into {count} {kind}s, each a layer of its own; the text is kept, hidden, below them.");
}

// ---- Paragraph and point text -----------------------------------------------------

/// Layer > Convert to Paragraph Text / Point Text, the letters staying put.
pub fn convert_text(s: &mut State, paragraph: bool) {
    let mut changed: Vec<(usize, Layer)> = Vec::new();
    for index in s.targets() {
        let l = (*s.scene.layers[index]).clone();
        if &*l.kind.to_str() != "text" || paragraph == (l.paragraph_width > 0.0) {
            continue;
        }
        let renderer = s.renderer_ready();
        let before = renderer.letters_box(&l);
        let mut now = l.clone();
        if paragraph {
            let Some((width, _)) = renderer.text_size(&l) else { continue };
            now.paragraph_width = width.ceil() + 1.0;
        } else {
            // Each line the box made, a line of its own.
            let lines: Vec<String> = renderer.text_pieces(&l, 0).into_iter().map(|(t, _)| t.trim_end().to_string()).collect();
            if !lines.is_empty() {
                now.text = lines.join("\n").as_str().into();
                now.rich_html = Wtf8::new();
            }
            now.paragraph_width = 0.0;
        }
        let after = s.renderer_ready().letters_box(&now);
        if let (Some(a), Some(b)) = (before, after) {
            let ((ax, ay), (bx, by)) = (a.center(), b.center());
            shift_all(&mut now.p[slot::ANCHOR_X], bx - ax);
            shift_all(&mut now.p[slot::ANCHOR_Y], by - ay);
        }
        changed.push((index, now));
    }
    if changed.is_empty() {
        s.status = if paragraph { "Select point text to make it paragraph text.".into() } else { "Select paragraph text to make it point text.".into() };
        return;
    }
    s.history.checkpoint(&s.scene);
    let n = changed.len();
    for (index, now) in changed {
        s.scene.layers[index] = Arc::new(now);
    }
    s.mark();
    s.status = format!("{n} text layer{} made {} text.", plural(n), if paragraph { "paragraph" } else { "point" });
}

// ---- Vertical and horizontal text -------------------------------------------------

/// Layer > Convert to Vertical Text / Horizontal Text (convertTextDirection):
/// the selected texts' lines as columns, read top to bottom and right to
/// left, or across again, the letters about the middle they had. Not for a
/// text along a path, which places its letters itself. One undo step.
pub fn convert_direction(s: &mut State, vertical: bool) {
    let mut changed: Vec<(usize, Layer)> = Vec::new();
    for index in s.targets() {
        let l = (*s.scene.layers[index]).clone();
        if &*l.kind.to_str() != "text" || wavy_render::text_along_path(&l) || l.extra.bool_or("vertical", false) == vertical {
            continue;
        }
        let mut now = l.clone();
        if vertical {
            now.extra.insert("vertical", Json::Bool(true));
        } else {
            now.extra.remove("vertical");
        }
        // The letters about the middle they had: the anchor goes as far.
        let renderer = s.renderer_ready();
        if let (Some(before), Some(after)) = (renderer.letters_box(&l), renderer.letters_box(&now)) {
            let ((ax, ay), (bx, by)) = (before.center(), after.center());
            shift_all(&mut now.p[slot::ANCHOR_X], bx - ax);
            shift_all(&mut now.p[slot::ANCHOR_Y], by - ay);
        }
        changed.push((index, now));
    }
    if changed.is_empty() {
        s.status = if vertical { "Select horizontal text to make it vertical.".into() } else { "Select vertical text to make it horizontal.".into() };
        return;
    }
    s.history.checkpoint(&s.scene);
    let n = changed.len();
    for (index, now) in changed {
        s.scene.layers[index] = Arc::new(now);
    }
    s.mark();
    s.status = format!("{n} text layer{} made {}.", plural(n), if vertical { "vertical" } else { "horizontal" });
}

// ---- Rename Layers ----------------------------------------------------------------

/// Names counted by `pattern` (# a number from `start`, * the old name), else
/// `find` replaced with `with`, in the order the layers start.
fn rename(s: &mut State, find: &str, with: &str, pattern: &str, start: i32) {
    let mut which = s.targets();
    if which.is_empty() {
        which = (0..s.scene.layers.len()).filter(|&i| s.scene.layers[i].group_id == s.group).collect();
    }
    which.sort_by(|&a, &b| s.scene.layers[a].start.total_cmp(&s.scene.layers[b].start));
    let mut renamed = Vec::new();
    let mut number = start;
    for index in which {
        let old = s.scene.layers[index].name.to_str().into_owned();
        let name = if !pattern.is_empty() {
            let mut name = String::new();
            let chars: Vec<char> = pattern.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if chars[i] == '#' {
                    let j = i + chars[i..].iter().take_while(|&&c| c == '#').count();
                    name += &format!("{number:0width$}", width = j - i);
                    i = j;
                } else {
                    if chars[i] == '*' {
                        name += &old;
                    } else {
                        name.push(chars[i]);
                    }
                    i += 1;
                }
            }
            number += 1;
            name
        } else if !find.is_empty() {
            replace_any_case(&old, find, with)
        } else {
            old.clone()
        };
        let name = name.trim().to_string();
        if !name.is_empty() && name != old {
            renamed.push((index, name));
        }
    }
    if renamed.is_empty() {
        s.status = "No layer's name changed.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let n = renamed.len();
    let mut names = Vec::with_capacity(n);
    for (index, name) in renamed {
        let l = layer_mut(&mut s.scene.layers, index);
        names.push((l.name.clone(), Wtf8::from(name.as_str())));
        l.name = name.as_str().into();
        l.named_by_hand = true;
    }
    wavy_core::edit::follow_layer_renames(&mut s.scene, &names);
    s.mark();
    s.status = format!("{n} layer{} renamed. Undo puts the old name{} back.", plural(n), plural(n));
}

fn replace_any_case(text: &str, find: &str, with: &str) -> String {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let chars: Vec<char> = text.chars().collect();
    let sought: Vec<char> = find.chars().map(lower).collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if i + sought.len() <= chars.len() && chars[i..i + sought.len()].iter().map(|&c| lower(c)).eq(sought.iter().copied()) {
            out += with;
            i += sought.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

// ---- Scatter Layers ----------------------------------------------------------------

#[derive(Clone)]
pub struct Scatter {
    copies: i32,
    /// 0 across the Main, 1 around where each is, 2 where each is.
    place: usize,
    margin: f64,
    spread: [f64; 2],
    depth: f64,
    turn: f64,
    scale: [f64; 2],
    opacity: [f64; 2],
    time: i32,
    seed: i32,
}

impl Default for Scatter {
    fn default() -> Scatter {
        Scatter { copies: 0, place: 0, margin: 10.0, spread: [200.0, 200.0], depth: 0.0, turn: 30.0, scale: [100.0, 100.0], opacity: [100.0, 100.0], time: 0, seed: 1 }
    }
}

fn scatter(s: &mut State, how: &Scatter) {
    let mut chosen: Vec<usize> = s.targets().into_iter().filter(|&i| placeable(&s.scene.layers[i])).collect();
    chosen.sort_unstable();
    chosen.dedup();
    if chosen.is_empty() {
        s.status = "Select the layers to scatter.".into();
        return;
    }
    let per_round: usize = chosen.iter().map(|&i| edit::layers_with_contents(&s.scene, &[i]).len()).sum();
    let room = MAX_LAYERS_PER_COMPOSITION.saturating_sub(s.scene.layers.len());
    let copies = (how.copies.clamp(0, 500) as usize).min(room / per_round.max(1));
    s.history.checkpoint(&s.scene);
    let mut strewn = HashSet::new();
    for &index in chosen.iter().rev() {
        let original = s.scene.layers[index].id.clone();
        let name = s.scene.layers[index].name.to_str().into_owned();
        strewn.insert(original.clone());
        if copies == 0 {
            continue;
        }
        let pattern: Vec<Layer> = edit::layers_with_contents(&s.scene, &[index]).into_iter().map(|i| (*s.scene.layers[i]).clone()).collect();
        for n in (1..=copies).rev() {
            let mut made = pattern.clone();
            let map = edit::renew_layer_ids(&mut made);
            let Some(id) = map.get(&original).cloned() else { continue };
            for copy in &mut made {
                if copy.id == id {
                    copy.name = format!("{name} {}", n + 1).as_str().into();
                    copy.named_by_hand = true;
                }
            }
            for (k, copy) in made.into_iter().enumerate() {
                s.scene.layers.insert(index + k, Arc::new(copy));
            }
            strewn.insert(id);
        }
    }
    // A number from 0 to 1 for this layer and this change, the same for the
    // same seed every time.
    let seed = how.seed.max(0) as u32;
    let unit = |who: u32, channel: u32| {
        let mut x = seed.wrapping_mul(0x9E37_79B9) ^ (who + 1).wrapping_mul(0x85EB_CA6B) ^ (channel + 1).wrapping_mul(0xC2B2_AE35);
        x ^= x >> 16;
        x = x.wrapping_mul(0x7feb_352d);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846c_a68b);
        x ^= x >> 16;
        f64::from(x >> 8) / 16_777_216.0
    };
    let either = |who: u32, channel: u32| unit(who, channel) * 2.0 - 1.0;
    let now = s.scene.frame;
    let size_low = how.scale[0].max(0.0);
    let size_high = size_low.max(how.scale[1]);
    let fade_low = how.opacity[0].clamp(0.0, 100.0);
    let fade_high = how.opacity[1].clamp(fade_low, 100.0);
    let (width, height) = (f64::from(s.scene.width), f64::from(s.scene.height));
    let mut ordinal = 0u32;
    for index in 0..s.scene.layers.len() {
        if !strewn.contains(&s.scene.layers[index].id) {
            continue;
        }
        let o = ordinal;
        ordinal += 1;
        let t = now - s.scene.layers[index].start;
        let (mut dx, mut dy) = (0.0, 0.0);
        if how.place == 0 {
            let edge = how.margin.clamp(0.0, 49.0) / 100.0;
            let target = (width * (edge + (1.0 - 2.0 * edge) * unit(o, 0)), height * (edge + (1.0 - 2.0 * edge) * unit(o, 1)));
            let frames = Frames::new(&s.scene);
            if let Some(into) = frames.parent_transform(index, now).inverted() {
                let (tx, ty) = into.map(target.0, target.1);
                let l = &s.scene.layers[index];
                let (hx, hy) = frames.local_position(index, t);
                dx = tx - l.main_x - hx;
                dy = ty - l.main_y - hy;
            }
        } else if how.place == 1 {
            dx = how.spread[0].max(0.0) * either(o, 0);
            dy = how.spread[1].max(0.0) * either(o, 1);
        }
        let l = layer_mut(&mut s.scene.layers, index);
        shift_all(&mut l.p[slot::POSITION_X], dx);
        shift_all(&mut l.p[slot::POSITION_Y], dy);
        if l.three_d && how.depth > 0.0 {
            shift_all(&mut l.p[slot::POSITION_Z], how.depth * either(o, 2));
        }
        if how.turn > 0.0 {
            shift_all(&mut l.p[slot::ROTATION], how.turn.min(180.0) * either(o, 3));
        }
        if size_low != 100.0 || size_high != 100.0 {
            let times = (size_low + (size_high - size_low) * unit(o, 4)) / 100.0;
            scale_all(&mut l.p[slot::SCALE_X], times);
            scale_all(&mut l.p[slot::SCALE_Y], times);
            if l.three_d {
                scale_all(&mut l.p[slot::SCALE_Z], times);
            }
        }
        if fade_low != 100.0 || fade_high != 100.0 {
            scale_all(&mut l.p[slot::OPACITY], (fade_low + (fade_high - fade_low) * unit(o, 5)) / 100.0);
        }
        if how.time > 0 {
            l.start += (f64::from(how.time) * either(o, 6)).round();
        }
    }
    select(s, &strewn);
    s.mark();
    s.status = format!("{ordinal} layer{} scattered.", plural(ordinal as usize));
}

// ---- Repeat Layers ------------------------------------------------------------------

#[derive(Clone)]
pub struct Repeat {
    copies: i32,
    /// 0 in a line, 1 around a circle, 2 in a grid.
    pattern: usize,
    step: [f64; 3],
    /// The circle's: 0 the Main's middle, 1 where each layer is, 2 centre.
    centre: usize,
    at: [f64; 2],
    around: f64,
    turn_with: bool,
    columns: i32,
    space: [f64; 2],
    turn: f64,
    scale: f64,
    opacity: f64,
    delay: i32,
    above: bool,
}

impl Default for Repeat {
    fn default() -> Repeat {
        Repeat { copies: 5, pattern: 0, step: [100.0, 0.0, 0.0], centre: 0, at: [0.0, 0.0], around: 360.0, turn_with: true, columns: 4, space: [100.0, 100.0], turn: 0.0, scale: 100.0, opacity: 100.0, delay: 0, above: false }
    }
}

fn repeat_layers(s: &mut State, how: &Repeat) {
    let picked: Vec<usize> = s.targets();
    let mut chosen: Vec<usize> = outermost(s, &picked).into_iter().filter(|&i| placeable(&s.scene.layers[i])).collect();
    chosen.sort_unstable();
    chosen.dedup();
    if chosen.is_empty() || how.copies < 1 {
        s.status = "Select the layers to repeat.".into();
        return;
    }
    let per_round: usize = chosen.iter().map(|&i| edit::layers_with_contents(&s.scene, &[i]).len()).sum();
    let room = MAX_LAYERS_PER_COMPOSITION.saturating_sub(s.scene.layers.len());
    let copies = (how.copies.clamp(1, 500) as usize).min(room / per_round.max(1));
    if copies < 1 {
        s.status = "The Main can carry no more layers.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let now = s.scene.frame;
    // Each copy: which of its original's it is, and where the original
    // stands in the Main now.
    let mut repeats: HashMap<Wtf8, (usize, (f64, f64))> = HashMap::new();
    let mut repeated = HashSet::new();
    for &index in chosen.iter().rev() {
        let original = s.scene.layers[index].id.clone();
        let name = s.scene.layers[index].name.to_str().into_owned();
        let from = {
            let frames = Frames::new(&s.scene);
            let l = &s.scene.layers[index];
            let (x, y) = frames.local_position(index, now - l.start);
            frames.parent_transform(index, now).map(x + l.main_x, y + l.main_y)
        };
        repeated.insert(original.clone());
        let block = edit::layers_with_contents(&s.scene, &[index]);
        let below = block.iter().max().map_or(index + 1, |m| m + 1);
        let parts: Vec<Layer> = block.iter().map(|&i| (*s.scene.layers[i]).clone()).collect();
        let mut in_order: Vec<Layer> = Vec::new();
        for n in 1..=copies {
            let mut one = parts.clone();
            let map = edit::renew_layer_ids(&mut one);
            let Some(id) = map.get(&original).cloned() else { continue };
            for copy in &mut one {
                if copy.id == id {
                    copy.name = format!("{name} {}", n + 1).as_str().into();
                    copy.named_by_hand = true;
                }
            }
            repeats.insert(id.clone(), (n, from));
            repeated.insert(id);
            if how.above {
                one.append(&mut in_order);
                in_order = one;
            } else {
                in_order.append(&mut one);
            }
        }
        let at = if how.above { index } else { below };
        for (k, layer) in in_order.into_iter().enumerate() {
            s.scene.layers.insert(at + k, Arc::new(layer));
        }
    }
    let middle = (f64::from(s.scene.width) / 2.0, f64::from(s.scene.height) / 2.0);
    let sweep = how.around.clamp(-3600.0, 3600.0);
    let angle_step = if sweep.abs() >= 360.0 { sweep / (copies + 1) as f64 } else { sweep / copies as f64 };
    let across = how.columns.max(1) as usize;
    let size_step = how.scale.clamp(0.0, 1000.0) / 100.0;
    let fade_step = how.opacity.clamp(0.0, 100.0) / 100.0;
    for index in 0..s.scene.layers.len() {
        let Some(&(n, from)) = repeats.get(&s.scene.layers[index].id) else { continue };
        let nf = n as f64;
        let mut target = from;
        let mut turn_by = how.turn * nf;
        let mut depth = 0.0;
        match how.pattern {
            1 => {
                let about = match how.centre {
                    1 => from,
                    2 => (how.at[0], how.at[1]),
                    _ => middle,
                };
                let a = (angle_step * nf).to_radians();
                let (x, y) = (from.0 - about.0, from.1 - about.1);
                target = (about.0 + x * a.cos() - y * a.sin(), about.1 + x * a.sin() + y * a.cos());
                if how.turn_with {
                    turn_by += angle_step * nf;
                }
            }
            2 => {
                target.0 += how.space[0] * (n % across) as f64;
                target.1 += how.space[1] * (n / across) as f64;
            }
            _ => {
                target.0 += how.step[0] * nf;
                target.1 += how.step[1] * nf;
                depth = how.step[2] * nf;
            }
        }
        let t = now - s.scene.layers[index].start;
        let (mut dx, mut dy) = (0.0, 0.0);
        {
            let frames = Frames::new(&s.scene);
            if let Some(into) = frames.parent_transform(index, now).inverted() {
                let (tx, ty) = into.map(target.0, target.1);
                let l = &s.scene.layers[index];
                let (hx, hy) = frames.local_position(index, t);
                dx = tx - l.main_x - hx;
                dy = ty - l.main_y - hy;
            }
        }
        let l = layer_mut(&mut s.scene.layers, index);
        if l.three_d {
            shift_all(&mut l.p[slot::POSITION_Z], depth);
        }
        shift_all(&mut l.p[slot::POSITION_X], dx);
        shift_all(&mut l.p[slot::POSITION_Y], dy);
        shift_all(&mut l.p[slot::ROTATION], turn_by);
        let sized = size_step.powi(n as i32);
        scale_all(&mut l.p[slot::SCALE_X], sized);
        scale_all(&mut l.p[slot::SCALE_Y], sized);
        if l.three_d {
            scale_all(&mut l.p[slot::SCALE_Z], sized);
        }
        scale_all(&mut l.p[slot::OPACITY], fade_step.powi(n as i32));
        l.start += f64::from(how.delay) * nf;
    }
    let made = repeats.len();
    select(s, &repeated);
    s.mark();
    s.status = format!("{made} cop{} made.", if made == 1 { "y" } else { "ies" });
}

// ---- Crop Main, intro and outro ------------------------------------------------------

/// Main > Crop Main to Region of Interest: the Main made the size of the
/// region, what is in it staying where it is in the picture.
pub fn crop_to_region(s: &mut State) {
    if !s.group.is_empty() {
        s.status = "Leave the group first: the Main is cropped from the Main itself.".into();
        return;
    }
    let Some(r) = s.viewer.shows.roi.filter(|_| s.viewer.shows.roi_on) else {
        s.status = "Draw a Region of Interest first: View > Region of Interest > Draw a New Region of Interest.".into();
        return;
    };
    let (x0, x1) = (r[0].min(r[2]), r[0].max(r[2]));
    let (y0, y1) = (r[1].min(r[3]), r[1].max(r[3]));
    let (left, top) = ((x0 + 1e-6).floor() as i32, (y0 + 1e-6).floor() as i32);
    let width = (x1 - 1e-6).ceil() as i32 - left;
    let height = (y1 - 1e-6).ceil() as i32 - top;
    if width < 16 || height < 16 {
        s.status = "The region is too small for a Main: it needs 16 by 16 pixels at least.".into();
        return;
    }
    if left == 0 && top == 0 && width == s.scene.width && height == s.scene.height {
        s.status = "The region is the whole Main already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let present: HashSet<Wtf8> = s.scene.layers.iter().map(|l| l.id.clone()).collect();
    for arc in &mut s.scene.layers {
        if !arc.group_id.is_empty() {
            continue;
        }
        let l = Arc::make_mut(arc);
        if l.parent_id.is_empty() || !present.contains(&l.parent_id) {
            shift_all(&mut l.p[slot::POSITION_X], -f64::from(left));
            shift_all(&mut l.p[slot::POSITION_Y], -f64::from(top));
        }
        if &*l.kind.to_str() == "light" {
            shift_all(&mut l.p[slot::LIGHT_AIM_X], -f64::from(left));
            shift_all(&mut l.p[slot::LIGHT_AIM_Y], -f64::from(top));
        }
    }
    let mut guides = crate::guides::read(&s.scene);
    guides[0].iter_mut().for_each(|x| *x -= f64::from(left));
    guides[1].iter_mut().for_each(|y| *y -= f64::from(top));
    crate::guides::write(&mut s.scene, &guides);
    s.scene.width = width;
    s.scene.height = height;
    s.viewer.shows.roi = None;
    s.viewer.shows.roi_on = false;
    s.viewer.full_size = true;
    s.mark();
    s.status = format!("The Main is cut to the Region of Interest: {width}\u{00d7}{height} now.");
}

/// Main > Mark Intro up to Playhead / Mark Outro from Playhead.
pub fn mark_intro_outro(s: &mut State, outro: bool) {
    let frames = f64::from(s.scene.frames.max(1));
    let here = s.scene.frame.round();
    if if outro { here >= frames } else { here <= 0.0 } {
        s.status = if outro { "Put the playhead where the outro starts, before the Main's end.".into() } else { "Put the playhead where the intro ends, after the Main's start.".into() };
        return;
    }
    s.history.checkpoint(&s.scene);
    let name = if outro { "Outro" } else { "Intro" };
    s.scene.markers.retain(|m| !(m.duration > 0.0 && m.label.to_str().eq_ignore_ascii_case(name)));
    let (frame, duration) = if outro { (here, frames - here) } else { (0.0, here) };
    s.scene.markers.push(Marker { frame, label: name.into(), beat: false, number: -1, duration, color: 0 });
    sort_markers(&mut s.scene.markers);
    s.mark();
    s.status = if outro {
        format!("The outro: the last {duration} frames, kept as they are when the Main's length changes.")
    } else {
        format!("The intro: the first {duration} frames, kept as they are when the Main's length changes.")
    };
}

// ---- Layer markers -----------------------------------------------------------------

pub use wavy_core::project::{layer_markers, layer_source_start as source_start, set_layer_markers};

/// Layer > Layer Markers > Add Layer Marker: at the playhead on every picked
/// layer under it.
pub fn add_marker(s: &mut State) {
    let targets = s.targets();
    if targets.is_empty() {
        s.status = "Select the layers to mark first. * puts a marker on the Main.".into();
        return;
    }
    let at = s.scene.frame.round();
    let fps = s.scene.fps;
    let chosen: Vec<usize> = targets
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            let start = source_start(l, fps);
            !l.is_structure() && at >= l.start - 1e-9 && at <= l.start + l.duration - 1.0 + 1e-9 && !layer_markers(l).iter().any(|m| (start + m.frame - at).abs() < 0.5)
        })
        .collect();
    if chosen.is_empty() {
        s.status = "The selected layers are not under the playhead, or have a marker there already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let added = chosen.len();
    for i in chosen {
        let l = layer_mut(&mut s.scene.layers, i);
        let mut markers = layer_markers(l);
        markers.push(Marker { frame: at - source_start(l, fps), label: Wtf8::new(), beat: false, number: -1, duration: 0.0, color: 0 });
        sort_markers(&mut markers);
        set_layer_markers(l, &markers);
    }
    s.mark();
    s.status = format!("A marker on {added} layer{}. Double-click it on the bar to name it; drag it to move it.", plural(added));
}

/// Layer > Layer Markers > Main Markers onto Layer.
pub fn main_markers_onto_layers(s: &mut State) {
    let fps = s.scene.fps;
    let mut adding: Vec<(usize, Marker)> = Vec::new();
    for i in s.targets() {
        let l = &s.scene.layers[i];
        if l.is_structure() {
            continue;
        }
        let start = source_start(l, fps);
        let own = layer_markers(l);
        for m in &s.scene.markers {
            if m.frame < l.start - 1e-9 || m.frame > l.start + l.duration - 1.0 + 1e-9 || own.iter().any(|o| (start + o.frame - m.frame).abs() < 0.5) {
                continue;
            }
            adding.push((i, Marker { frame: m.frame - start, number: -1, ..m.clone() }));
        }
    }
    if adding.is_empty() {
        s.status = "No Main markers fall on the selected layers that are not on them already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let n = adding.len();
    for (i, m) in adding {
        let l = layer_mut(&mut s.scene.layers, i);
        let mut markers = layer_markers(l);
        markers.push(m);
        sort_markers(&mut markers);
        set_layer_markers(l, &markers);
    }
    s.mark();
    s.status = format!("{n} markers put on the layers: they move with them now.");
}

/// Layer > Layer Markers > Remove Layer Markers.
pub fn remove_markers(s: &mut State) {
    let targets = s.targets();
    let n: usize = targets.iter().map(|&i| layer_markers(&s.scene.layers[i]).len()).sum();
    if n == 0 {
        s.status = "0 layer markers removed.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for i in targets {
        set_layer_markers(layer_mut(&mut s.scene.layers, i), &[]);
    }
    s.mark();
    s.status = format!("{n} layer markers removed.");
}

// ---- The dialogs -------------------------------------------------------------------

pub enum Window {
    Rename { find: String, with: String, pattern: String, first: i32 },
    Scatter(Scatter),
    Repeat(Repeat),
}

pub fn open_rename(s: &mut State) {
    if s.scene.layers.is_empty() {
        return;
    }
    s.layer_window = Some(Window::Rename { find: String::new(), with: String::new(), pattern: String::new(), first: 1 });
}

pub fn open_scatter(s: &mut State) {
    if s.targets().is_empty() {
        s.status = "Select the layers to scatter.".into();
        return;
    }
    s.layer_window = Some(Window::Scatter(s.scatter_asked.clone()));
}

pub fn open_repeat(s: &mut State) {
    if s.targets().is_empty() {
        s.status = "Select the layers to repeat.".into();
        return;
    }
    s.layer_window = Some(Window::Repeat(s.repeat_asked.clone()));
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([10.0, 6.0]).show(ui, add);
}

fn amount(ui: &mut egui::Ui, value: &mut f64, low: f64, high: f64, suffix: &str) {
    ui.add(crate::params::DialogNumber::new(value).range(low..=high).max_decimals(0).suffix(suffix));
}

pub fn windows(ctx: &egui::Context, s: &mut State) {
    let Some(mut window) = s.layer_window.take() else { return };
    let title = match window {
        Window::Rename { .. } => "Rename Layers",
        Window::Scatter(_) => "Scatter Layers",
        Window::Repeat(_) => "Repeat Layers",
    };
    let selected = s.targets().len();
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.set_min_width(340.0);
        match &mut window {
            Window::Rename { find, with, pattern, first } => {
                ui.label(if selected > 0 { format!("The {selected} selected layer{}.", plural(selected)) } else { "Every layer of the Main: none is selected.".into() });
                grid(ui, "rename", |ui| {
                    ui.label("Find");
                    let field = ui.add(egui::TextEdit::singleline(find).hint_text("words in the names"));
                    crate::modal::first_text(ui, &field, find);
                    ui.end_row();
                    ui.label("Replace with");
                    ui.text_edit_singleline(with);
                    ui.end_row();
                    ui.label("Or name them all:");
                    ui.end_row();
                    ui.label("Pattern");
                    ui.add(egui::TextEdit::singleline(pattern).hint_text("Lyric ##   (# counts on, * keeps the name)"))
                        .on_hover_text("A new name for each, in the order they start: a run of # is a number counted on (## gives 01, 02...) and * is the layer's own name. Used instead of Find when it is filled in.");
                    ui.end_row();
                    ui.label("First number");
                    ui.add(crate::params::DialogNumber::new(first).range(0..=99999));
                    ui.end_row();
                });
            }
            Window::Scatter(how) => {
                grid(ui, "scatter", |ui| {
                    ui.label("Copies of each, made first");
                    ui.add(crate::params::DialogNumber::new(&mut how.copies).range(0..=500));
                    ui.end_row();
                    ui.label("Place");
                    let places = ["Across the Main", "Around where each is", "Where each is"];
                    egui::ComboBox::from_id_salt("scatter place").selected_text(places[how.place.min(2)]).show_ui(ui, |ui| {
                        for (i, name) in places.iter().enumerate() {
                            ui.selectable_value(&mut how.place, i, *name);
                        }
                    });
                    ui.end_row();
                    ui.label("Keep clear of the edges");
                    ui.add_enabled_ui(how.place == 0, |ui| amount(ui, &mut how.margin, 0.0, 49.0, " %"));
                    ui.end_row();
                    ui.label("Spread across, either way");
                    ui.add_enabled_ui(how.place == 1, |ui| amount(ui, &mut how.spread[0], 0.0, 100000.0, " px"));
                    ui.end_row();
                    ui.label("Spread down, either way");
                    ui.add_enabled_ui(how.place == 1, |ui| amount(ui, &mut how.spread[1], 0.0, 100000.0, " px"));
                    ui.end_row();
                    ui.label("Spread in depth (3D layers)");
                    amount(ui, &mut how.depth, 0.0, 100000.0, " px");
                    ui.end_row();
                    ui.label("Turn, either way, up to");
                    amount(ui, &mut how.turn, 0.0, 180.0, "\u{00b0}");
                    ui.end_row();
                    ui.label("Scale");
                    ui.horizontal(|ui| {
                        amount(ui, &mut how.scale[0], 0.0, 1000.0, " %");
                        ui.label("to");
                        amount(ui, &mut how.scale[1], 0.0, 1000.0, " %");
                    });
                    ui.end_row();
                    ui.label("Opacity, of each one's own");
                    ui.horizontal(|ui| {
                        amount(ui, &mut how.opacity[0], 0.0, 100.0, " %");
                        ui.label("to");
                        amount(ui, &mut how.opacity[1], 0.0, 100.0, " %");
                    });
                    ui.end_row();
                    ui.label("Move in time, either way");
                    ui.add(crate::params::DialogNumber::new(&mut how.time).range(0..=100000).suffix(" frames"));
                    ui.end_row();
                    ui.label("Seed");
                    ui.horizontal(|ui| {
                        ui.add(crate::params::DialogNumber::new(&mut how.seed).range(0..=999999));
                        if ui.button("New Seed").clicked() {
                            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
                            how.seed = (nanos % 1_000_000) as i32;
                        }
                    });
                    ui.end_row();
                });
                ui.add(egui::Label::new(egui::RichText::new("What moves keeps moving as it did: each layer's keys move with it. The same seed strews them the same way again; one undo step takes it all back.").color(crate::theme::hex(0x8A8F9C))).wrap());
            }
            Window::Repeat(how) => {
                grid(ui, "repeat", |ui| {
                    ui.label("Copies");
                    ui.add(crate::params::DialogNumber::new(&mut how.copies).range(1..=500));
                    ui.end_row();
                    ui.label("Set out");
                    let patterns = ["In a line", "Around a circle", "In a grid"];
                    egui::ComboBox::from_id_salt("repeat pattern").selected_text(patterns[how.pattern.min(2)]).show_ui(ui, |ui| {
                        for (i, name) in patterns.iter().enumerate() {
                            ui.selectable_value(&mut how.pattern, i, *name);
                        }
                    });
                    ui.end_row();
                    match how.pattern {
                        1 => {
                            ui.label("About");
                            let centres = ["The Main's middle", "Where each layer is", "A point"];
                            egui::ComboBox::from_id_salt("repeat centre").selected_text(centres[how.centre.min(2)]).show_ui(ui, |ui| {
                                for (i, name) in centres.iter().enumerate() {
                                    ui.selectable_value(&mut how.centre, i, *name);
                                }
                            });
                            ui.end_row();
                            if how.centre == 2 {
                                ui.label("Point");
                                ui.horizontal(|ui| {
                                    amount(ui, &mut how.at[0], -100000.0, 100000.0, " px");
                                    amount(ui, &mut how.at[1], -100000.0, 100000.0, " px");
                                });
                                ui.end_row();
                            }
                            ui.label("Through");
                            amount(ui, &mut how.around, -3600.0, 3600.0, "\u{00b0}");
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut how.turn_with, "Turn each with the circle");
                            ui.end_row();
                        }
                        2 => {
                            ui.label("Columns");
                            ui.add(crate::params::DialogNumber::new(&mut how.columns).range(1..=500));
                            ui.end_row();
                            ui.label("Spacing");
                            ui.horizontal(|ui| {
                                amount(ui, &mut how.space[0], -100000.0, 100000.0, " px");
                                amount(ui, &mut how.space[1], -100000.0, 100000.0, " px");
                            });
                            ui.end_row();
                        }
                        _ => {
                            ui.label("Step across and down");
                            ui.horizontal(|ui| {
                                amount(ui, &mut how.step[0], -100000.0, 100000.0, " px");
                                amount(ui, &mut how.step[1], -100000.0, 100000.0, " px");
                            });
                            ui.end_row();
                            ui.label("Step in depth (3D layers)");
                            amount(ui, &mut how.step[2], -100000.0, 100000.0, " px");
                            ui.end_row();
                        }
                    }
                    ui.label("Turn each one more");
                    amount(ui, &mut how.turn, -3600.0, 3600.0, "\u{00b0}");
                    ui.end_row();
                    ui.label("Scale of the one before");
                    amount(ui, &mut how.scale, 0.0, 1000.0, " %");
                    ui.end_row();
                    ui.label("Opacity of the one before");
                    amount(ui, &mut how.opacity, 0.0, 100.0, " %");
                    ui.end_row();
                    ui.label("Start each one later");
                    ui.add(crate::params::DialogNumber::new(&mut how.delay).range(-100000..=100000).suffix(" frames"));
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut how.above, "Put the copies above");
                    ui.end_row();
                });
            }
        }
        ui.add_space(4.0);
        let ok = if matches!(window, Window::Rename { .. }) { "Rename" } else { "OK" };
        answer = crate::modal::ok_cancel_plain(ui, ok);
    });
    match answer {
        None => s.layer_window = Some(window),
        Some(false) => {}
        Some(true) => match window {
            Window::Rename { find, with, pattern, first } => {
                let find = if pattern.is_empty() { find } else { String::new() };
                rename(s, &find, &with, &pattern, first);
            }
            Window::Scatter(how) => {
                s.scatter_asked = how.clone();
                scatter(s, &how);
            }
            Window::Repeat(how) => {
                s.repeat_asked = how.clone();
                repeat_layers(s, &how);
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_text_keeps_its_middle() {
        let mut s = State::for_tests();
        let group = s.group.clone();
        let li = edit::add_layer(&mut s.scene, "text", &group).expect("a text layer");
        Arc::make_mut(&mut s.scene.layers[li]).text = "COLUMN".into();
        s.chosen = Some(li);
        s.picked.clear();
        s.picked.insert(li);
        let flat = (*s.scene.layers[li]).clone();
        let before = s.renderer_ready().letters_box(&flat).expect("ink");
        convert_direction(&mut s, true);
        let tall = (*s.scene.layers[li]).clone();
        assert!(tall.extra.bool_or("vertical", false));
        let after = s.renderer_ready().letters_box(&tall).expect("ink");
        assert!(before.w > before.h && after.h > after.w);
        let moved = tall.p[slot::ANCHOR_X].base - flat.p[slot::ANCHOR_X].base;
        assert!((moved - (after.center().0 - before.center().0)).abs() < 1e-9);
        convert_direction(&mut s, false);
        let back = &s.scene.layers[li];
        assert!(!back.extra.contains("vertical"));
        assert!((back.p[slot::ANCHOR_X].base - flat.p[slot::ANCHOR_X].base).abs() < 1e-9);
    }

    /// A text with markers is timed in one undo step; none to time says how.
    #[test]
    fn karaoke_times_the_picked_text_and_says_how_when_there_is_nothing_to_time() {
        let mut s = State::for_tests();
        let li = wavy_core::edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a text");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.text = Wtf8::from("la la la");
            l.start = 0.0;
            l.duration = 60.0;
        }
        s.chosen = Some(li);
        s.picked.insert(li);
        let steps = s.history.steps().0;
        karaoke_from_markers(&mut s);
        assert!(s.status.starts_with("Karaoke from Markers: put a marker"), "{}", s.status);
        assert_eq!(s.history.steps().0, steps, "nothing timed, nothing to undo");
        s.scene.markers = [10.0, 20.0, 30.0, 40.0].iter().map(|&f| wavy_core::project::Marker { frame: f, ..Default::default() }).collect();
        karaoke_from_markers(&mut s);
        assert!(s.status.starts_with("1 text colour their words at the markers"), "{}", s.status);
        assert_eq!(s.history.steps().0, steps + 1);
        let sung = wavy_core::edit::text_animator_list(&s.scene.layers[li], true);
        assert_eq!(sung.len(), 1);
        assert_eq!(sung[0].1.text("name").to_string(), "Sung");
        s.undo();
        assert!(s.scene.layers[li].character_animation.members().is_empty());
    }

    #[test]
    fn replacing_words_in_any_case() {
        assert_eq!(replace_any_case("Lyric LYRIC lyric", "lyric", "Line"), "Line Line Line");
        assert_eq!(replace_any_case("abc", "x", "y"), "abc");
    }

    /// A layer's markers go into the project and come back with it.
    #[test]
    fn layer_markers_kept_with_the_project() {
        let mut s = State::for_tests();
        s.scene.layers.push(Arc::new(Layer::new()));
        s.chosen = Some(0);
        s.scene.frame = 12.0;
        add_marker(&mut s);
        let markers = layer_markers(&s.scene.layers[0]);
        assert_eq!(markers.len(), 1, "{}", s.status);
        assert_eq!(markers[0].frame, 12.0);
        let text = wavy_core::project::write_project(&s.scene, false);
        let back = wavy_core::project::read_project(&text).expect("a project");
        assert_eq!(layer_markers(&back.layers[0]).len(), 1);
        remove_markers(&mut s);
        assert!(layer_markers(&s.scene.layers[0]).is_empty());
    }

    /// The pieces of a split text draw where the whole text drew.
    #[test]
    fn even_speed_moves_the_middle_point_by_the_path_length() {
        let key = |frame: f64, value: f64| wavy_core::keys::Key { frame, value, ..Default::default() };
        // A point a tenth of the way along, keyed half way through the time.
        let kx = [key(0.0, 0.0), key(50.0, 10.0), key(100.0, 100.0)];
        let ky = [key(0.0, 0.0), key(50.0, 0.0), key(100.0, 0.0)];
        let (points, to) = wavy_core::motion_path::roved_frames(&kx, &ky).expect("moves");
        assert_eq!(points, [0.0, 50.0, 100.0]);
        assert!((to[1] - 10.0).abs() < 0.01, "{to:?}");
        // Before the keys move the layer is still on each point at its key.
        let (x, _) = wavy_core::motion_path::even_position(&kx, &ky, 40.0).expect("inside");
        assert!((x - 8.0).abs() < 0.01, "{x}");
        let moved = |k: wavy_core::keys::Key| wavy_core::keys::Key { frame: wavy_core::motion_path::roved(k.frame, &points, &to), ..k };
        let (x, _) = wavy_core::motion_path::even_position(&kx.map(moved), &ky.map(moved), 40.0).expect("inside");
        assert!((x - 40.0).abs() < 0.01, "{x}");
    }

    #[test]
    fn keyed_with_its_partner_and_on_every_change() {
        use wavy_core::edit;
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "solid", &Default::default()).expect("a layer");
        let keys = |s: &State, p: usize| s.scene.layers[0].at(p).unwrap().keys.len();
        use wavy_core::project::slot;
        edit::set_property(&mut s.scene, 0, slot::OPACITY, 10.0, 0.5);
        assert_eq!(keys(&s, slot::OPACITY), 0);
        edit::set_key_every_change(true);
        edit::set_property(&mut s.scene, 0, slot::POSITION_X, 10.0, 5.0);
        edit::set_key_every_change(false);
        assert_eq!((keys(&s, slot::POSITION_X), keys(&s, slot::POSITION_Y)), (1, 1));
        edit::set_property(&mut s.scene, 0, slot::POSITION_Y, 20.0, 9.0);
        assert_eq!((keys(&s, slot::POSITION_X), keys(&s, slot::POSITION_Y)), (2, 2));
        set_switch(&mut s, &[0], "reference", true);
        let mut out = s.scene.clone();
        leave_out_reference(&mut out);
        assert!(!out.layers[0].visible && s.scene.layers[0].visible);
    }

    #[test]
    fn split_pieces_stand_where_the_text_stood() {
        for per in 0..3 {
            let mut s = State::for_tests();
            s.scene.width = 640;
            s.scene.height = 360;
            let mut l = Layer::new();
            l.text = "Halo dunia\nbaru".into();
            l.p[slot::POSITION_X].base = 300.0;
            l.p[slot::POSITION_Y].base = 170.0;
            l.p[slot::ROTATION].base = 12.0;
            l.p[slot::SCALE_X].base = 1.2;
            l.p[slot::SCALE_Y].base = 1.2;
            s.scene.layers.push(Arc::new(l));
            s.chosen = Some(0);
            let scene = s.scene.clone();
            let before = s.renderer_ready().render(&scene, 0.0, 640, 360);
            split_text(&mut s, per);
            assert!(s.scene.layers.len() > 2, "{}", s.status);
            assert!(!s.scene.layers.last().expect("kept").visible);
            let scene = s.scene.clone();
            let after = s.renderer_ready().render(&scene, 0.0, 640, 360);
            // Edges differ a little where a piece starts on its own pixel grid.
            let far = before.data().iter().zip(after.data()).filter(|(a, b)| a.abs_diff(**b) > 64).count();
            let lit = before.pixels().iter().filter(|p| p.red() > 128).count();
            assert!(lit > 500, "the text drew {lit} pixels");
            assert!(far < lit / 5, "split {per}: {far} bytes differ of {lit} lit pixels");
        }
    }
}

// ---- Auto-Orient, Orient Towards Camera, Even Speed -----------------------------

/// The picked layers that move as `three_d` ones do (no camera, light, sound
/// or structure).
fn turned(s: &State, three_d: bool) -> Vec<usize> {
    s.targets()
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            l.three_d == three_d && !["camera", "light", "audio", "structure"].contains(&&*l.kind.to_str())
        })
        .collect()
}

pub fn switched(l: &Layer, key: &str) -> bool {
    l.extra.get(key).is_some_and(|v| v.to_bool(false))
}

/// A switch kept with a layer's other settings, set for each of `targets` in
/// one step.
pub fn set_switch(s: &mut State, targets: &[usize], key: &str, on: bool) {
    s.history.checkpoint(&s.scene);
    for &i in targets {
        let l = std::sync::Arc::make_mut(&mut s.scene.layers[i]);
        if on {
            l.extra.insert(key, Json::Bool(true));
        } else {
            l.extra.remove(key);
        }
    }
    s.mark();
}

/// On for all of them when any is off, off when every one is on; how many,
/// and which way.
fn flip_switch(s: &mut State, targets: &[usize], key: &str) -> bool {
    let on = targets.iter().any(|&i| !switched(&s.scene.layers[i], key));
    set_switch(s, targets, key, on);
    on
}

pub fn toggle_auto_orient(s: &mut State) {
    let targets = turned(s, false);
    if targets.is_empty() {
        s.status = "Select a 2D layer to turn it along its path.".into();
        return;
    }
    let on = flip_switch(s, &targets, "autoOrient");
    let n = targets.len();
    s.status = format!("Auto-Orient {} for {n} layer{}: {}.", if on { "on" } else { "off" }, plural(n), if on { "each faces the way it moves along its path" } else { "each keeps its own Rotation" });
}

pub fn toggle_face_camera(s: &mut State) {
    let targets = turned(s, true);
    if targets.is_empty() {
        s.status = "Orient Towards Camera turns 3D layers: switch the layer to 3D first.".into();
        return;
    }
    let on = flip_switch(s, &targets, "faceCamera");
    let n = targets.len();
    s.status = format!(
        "Orient Towards Camera {} for {n} layer{}: {}.",
        if on { "on" } else { "off" },
        plural(n),
        if on { "each faces the camera wherever it goes, its own turns on top" } else { "each keeps only its own turns" }
    );
}

pub fn toggle_even_speed(s: &mut State) {
    let targets = turned(s, false);
    if targets.is_empty() {
        s.status = "Select a 2D layer moving along a path to give it one speed.".into();
        return;
    }
    let on = flip_switch(s, &targets, "evenSpeed");
    rove_even(s);
    let n = targets.len();
    s.status = if on {
        format!("Even Speed on for {n} layer{}: each goes along its path at one speed, the points between passed as the path's length brings it to them.", plural(n))
    } else {
        format!("Even Speed off for {n} layer{}: each keeps the frames its keys are at now.", plural(n))
    };
}

/// Even Speed: the points between a path's ends moved to the frames the layer
/// passes them (after an edit, once no button is held).
pub fn rove_even(s: &mut State) {
    for i in 0..s.scene.layers.len() {
        let l = &s.scene.layers[i];
        if !switched(l, "evenSpeed") || l.separate_position || l.p[0].has_expression() || l.p[1].has_expression() {
            continue;
        }
        let Some((points, to)) = wavy_core::motion_path::roved_frames(l.p[0].keys.keys(), l.p[1].keys.keys()) else { continue };
        let l = std::sync::Arc::make_mut(&mut s.scene.layers[i]);
        for p in l.p.iter_mut().take(2) {
            p.keys.edit(|list| {
                for k in list.keys_mut() {
                    k.frame = wavy_core::motion_path::roved(k.frame, &points, &to);
                }
            });
        }
        s.changes += 1;
    }
}

// ---- Tuck and Reference Layers ---------------------------------------------------

/// Hide Tucked Layers, saved with the project.
pub fn hides_tucked(scene: &wavy_core::project::Scene) -> bool {
    scene.extra.get("hideTucked").is_some_and(|v| v.to_bool(false))
}

pub fn toggle_hide_tucked(s: &mut State) {
    let on = !hides_tucked(&s.scene);
    s.history.checkpoint(&s.scene);
    if on {
        s.scene.extra.insert("hideTucked", Json::Bool(true));
    } else {
        s.scene.extra.remove("hideTucked");
    }
    s.mark();
    let tucked = s.scene.layers.iter().filter(|l| l.group_id == s.group && switched(l, "tucked")).count();
    s.status = if on { format!("Hid {tucked} tucked layer{} from the timeline. They still render.", plural(tucked)) } else { "Tucked layers are listed in the timeline again.".into() };
}

pub fn tuck_selected(s: &mut State) {
    let targets = s.targets();
    if targets.is_empty() {
        s.status = "Select the layers to tuck away.".into();
        return;
    }
    // Every one tucked already: they come back.
    let tuck = flip_switch(s, &targets, "tucked");
    let count = format!("{} layer{}", targets.len(), plural(targets.len()));
    s.status = if !tuck {
        format!("Untucked {count}.")
    } else if hides_tucked(&s.scene) {
        format!("Tucked {count} away: Hide Tucked Layers is on, so they left the timeline.")
    } else {
        format!("Tucked {count}. Hide Tucked Layers, at the top of the timeline, takes them out of the list.")
    };
}

pub fn reference_selected(s: &mut State) {
    let targets = s.targets();
    if targets.is_empty() {
        s.status = "Select the layers to make Reference Layers.".into();
        return;
    }
    let make = flip_switch(s, &targets, "reference");
    let count = format!("{} layer{}", targets.len(), plural(targets.len()));
    s.status = if make { format!("{count} made Reference: seen here, left out of renders and saved frames.") } else { format!("{count} rendered again.") };
}

/// What a render and a saved frame draw: the Main with its Reference Layers
/// hidden, so neither seen nor heard.
pub fn leave_out_reference(scene: &mut wavy_core::project::Scene) {
    wavy_core::project::leave_out_reference_layers(scene);
}
