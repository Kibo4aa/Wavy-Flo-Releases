//! The Timeline's rows picked (main.cpp's Timeline::selectedItems): a click on
//! a heading or a row's name picks it -- Ctrl adds or takes away, Shift takes
//! the rows between -- and Copy, Cut, Paste, Delete and Duplicate work on what
//! is picked: masks whole, a property's keys or value, an animator or a
//! transform.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use eframe::egui::Modifiers;
use wavy_core::edit;
use wavy_core::project::{Json, Object, Property, Wtf8, PROPERTY_COUNT};

use crate::app::State;
use crate::timelinerows::{Keys, Row};

/// What a row picked is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Layer,
    Heading(u8, Wtf8),
    /// A property row, by its name and what it keys.
    Line(String, Keys),
}

/// A row picked, on the layer with this id.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub layer: Wtf8,
    pub kind: Kind,
}

/// A mask copied, with every curve it keeps (MaskCopy).
#[derive(Clone, Debug)]
pub struct MaskCopy {
    mask: Json,
    curves: Vec<(String, Property)>,
}

fn layer_of(row: &Row) -> usize {
    match row {
        Row::Layer(i) | Row::Group(i, _, _) => *i,
        Row::Property(p) => p.layer,
        Row::Expression(e) => e.layer,
    }
}

pub(crate) fn of(s: &State, row: &Row) -> Pick {
    let kind = match row {
        Row::Layer(_) => Kind::Layer,
        Row::Group(_, section, key) => Kind::Heading(*section, key.clone()),
        Row::Property(p) => Kind::Line(p.name.clone(), p.keys),
        Row::Expression(e) => Kind::Line(format!("Expression: {}", e.name), Keys::Numbers),
    };
    Pick { layer: s.scene.layers[layer_of(row)].id.clone(), kind }
}

/// The mask a mask's heading or its Mask Path line stands for.
fn mask_of(kind: &Kind) -> Option<usize> {
    match kind {
        Kind::Heading(13, m) => m.to_string().parse().ok(),
        Kind::Line(_, Keys::MaskPath(m)) => Some(*m),
        _ => None,
    }
}

/// A row clicked (Timeline::selectRow). A layer's own row is picked by the
/// caller too, as layers are.
pub(crate) fn click(s: &mut State, row: &Row, modifiers: Modifiers) {
    let li = layer_of(row);
    if li >= s.scene.layers.len() {
        return;
    }
    let pick = of(s, row);
    let add = |picks: &mut Vec<Pick>, p: Pick| {
        if !picks.contains(&p) {
            picks.push(p);
        }
    };
    if modifiers.shift {
        let rows = crate::timeline::rows_of(s);
        let anchor = s.timeline.anchor.clone();
        let at = |p: &Pick| rows.iter().position(|r| of(s, r) == *p);
        match anchor.as_ref().and_then(at).zip(at(&pick)) {
            Some((a, b)) => {
                let between: Vec<Pick> = rows[a.min(b)..=a.max(b)].iter().map(|r| of(s, r)).collect();
                if !modifiers.command {
                    s.timeline.picks.clear();
                }
                for p in between {
                    add(&mut s.timeline.picks, p);
                }
            }
            None => {
                add(&mut s.timeline.picks, pick.clone());
                s.timeline.anchor = Some(pick.clone());
            }
        }
    } else if modifiers.command {
        match s.timeline.picks.iter().position(|p| *p == pick) {
            Some(k) => {
                s.timeline.picks.remove(k);
            }
            None => s.timeline.picks.push(pick.clone()),
        }
        s.timeline.anchor = Some(pick.clone());
    } else {
        s.timeline.picks = vec![pick.clone()];
        s.timeline.anchor = Some(pick.clone());
    }
    if pick.kind != Kind::Layer {
        if !modifiers.command && !modifiers.shift {
            s.picked.clear();
        }
        s.chosen = Some(li);
        s.scene.selected = li as i32;
    }
    if let Some(m) = mask_of(&pick.kind) {
        s.masks.selected = Some((pick.layer, m));
    }
}

/// The picks on the layers picked now, by their layer's place: one left from
/// before another layer was picked means nothing any more.
fn on_targets(s: &State) -> Vec<(usize, Kind)> {
    let targets = s.targets();
    s.timeline.picks.iter().filter_map(|p| targets.iter().copied().find(|&i| s.scene.layers[i].id == p.layer).map(|i| (i, p.kind.clone()))).collect()
}

/// pickedMasks: (layer, mask) for each mask picked, in order.
pub fn picked_masks(s: &State) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = on_targets(s).into_iter().filter_map(|(li, kind)| mask_of(&kind).filter(|&m| m < s.scene.layers[li].masks.len()).map(|m| (li, m))).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The properties a property line of layer `li` keys now.
fn properties_of(s: &State, rows: &[Row], li: usize, name: &str, keys: Keys) -> Option<Vec<usize>> {
    let count = PROPERTY_COUNT + s.scene.layers[li].extra_curves.len();
    rows.iter().find_map(|row| match row {
        Row::Property(r) if r.layer == li && r.name == name && r.keys == keys => Some(r.axes.iter().copied().filter(|&p| p < count).collect()),
        _ => None,
    })
}

/// pickedPropertyRow: the property row picked on the layer selected now (one
/// layer), its layer, its properties and its name.
pub fn value_row(s: &State) -> Option<(usize, Vec<usize>, String)> {
    if s.picked.len() > 1 {
        return None;
    }
    let li = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.group_id == s.group))?;
    let rows = crate::timeline::rows_of(s);
    s.timeline.picks.iter().filter(|p| p.layer == s.scene.layers[li].id).find_map(|pick| {
        let Kind::Line(name, keys) = &pick.kind else { return None };
        properties_of(s, &rows, li, name, *keys).filter(|props| !props.is_empty()).map(|props| (li, props, name.clone()))
    })
}

/// Whether something other than whole layers is picked (hasNonLayerSelection).
pub fn has_others(s: &State) -> bool {
    on_targets(s).iter().any(|(_, kind)| *kind != Kind::Layer)
}

/// Copy with the headings of effects picked, all on one layer: those effects.
pub fn copy_effects(s: &mut State) -> bool {
    let picked: Vec<(usize, String)> = on_targets(s).into_iter().filter_map(|(li, kind)| if let Kind::Heading(19, name) = kind { Some((li, name.to_string())) } else { None }).collect();
    let Some(&(li, _)) = picked.first() else { return false };
    let names: Vec<String> = picked.into_iter().filter(|p| p.0 == li).map(|p| p.1).collect();
    s.chosen = Some(li);
    s.copy_named_effects(&names)
}

/// Copy with masks picked: the masks themselves (copyPickedMasks).
pub fn copy_masks(s: &mut State) -> bool {
    let picked = picked_masks(s);
    if picked.is_empty() {
        return false;
    }
    s.mask_clipboard = picked
        .iter()
        .map(|&(li, m)| {
            let l = &s.scene.layers[li];
            let prefix = format!("Mask/{m}/");
            let curves = l.extra_curve_ids.iter().zip(&l.extra_curves).filter_map(|(id, c)| id.to_string().strip_prefix(&prefix).map(|part| (part.to_string(), c.clone()))).collect();
            MaskCopy { mask: l.masks[m].clone(), curves }
        })
        .collect();
    // The newest copy is what Paste puts down.
    s.key_clipboard = edit::KeyClipboard::default();
    s.clipboard.clear();
    s.effect_clipboard.clear();
    s.value_clipboard = None;
    s.expression_clipboard = None;
    s.copied_here();
    let count = s.mask_clipboard.len();
    s.status = format!("Copied {count} mask{}.", if count == 1 { "" } else { "s" });
    true
}

/// Cut with masks picked: copied, then taken off their layers.
pub fn cut_masks(s: &mut State) -> bool {
    let picked = picked_masks(s);
    if picked.is_empty() || !copy_masks(s) {
        return false;
    }
    s.change(|scene| {
        for &(li, m) in picked.iter().rev() {
            edit::remove_layer_mask(Arc::make_mut(&mut scene.layers[li]), m);
        }
    });
    s.timeline.picks.clear();
    s.masks.selected = None;
    s.status = format!("Cut {} mask{}.", picked.len(), if picked.len() == 1 { "" } else { "s" });
    true
}

/// Paste of copied masks (pasteMasks): onto every picked layer, each under a
/// name of its own there; one mask pasted onto a layer whose mask is picked
/// gives that mask its outline and Mask Path keys instead. One undo step.
pub fn paste_masks(s: &mut State) -> bool {
    let targets: Vec<usize> = s
        .targets()
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            !(l.kind == "camera" || l.kind == "light" || l.kind == "audio" || l.kind == "empty" || l.is_structure())
        })
        .collect();
    if targets.is_empty() {
        s.status = "Select a layer to paste the masks onto.".into();
        return false;
    }
    let picked = picked_masks(s);
    let clip = s.mask_clipboard.clone();
    let (added, reshaped) = s.change(|scene| {
        let (mut added, mut reshaped) = (0, 0);
        for &li in &targets {
            let l = Arc::make_mut(&mut scene.layers[li]);
            let into = picked.iter().find(|&&(layer, _)| layer == li && clip.len() == 1).map(|&(_, m)| m);
            if let Some(into) = into {
                let copy = &clip[0];
                let source = copy.mask.as_object();
                let mut object = l.masks[into].as_object().cloned().unwrap_or_else(Object::new);
                match source.and_then(|o| o.get("points")) {
                    Some(points) => object.insert("points", points.clone()),
                    None => {
                        object.remove("points");
                    }
                }
                object.insert("closed", Json::Bool(source.is_none_or(|o| o.bool_or("closed", true))));
                match source.and_then(|o| o.get("shapes")) {
                    Some(shapes) => object.insert("shapes", shapes.clone()),
                    None => {
                        object.remove("shapes");
                    }
                }
                l.masks[into] = Json::Object(object);
                let path = Wtf8::from(format!("Mask/{into}/path"));
                if let Some((_, keyed)) = copy.curves.iter().find(|(part, _)| part == "path") {
                    let at = l.add_extra(&path, 0.0);
                    if let Some(p) = l.at_mut(at) {
                        *p = keyed.clone();
                    }
                } else if let Some(at) = l.find_extra(&path) {
                    if let Some(p) = l.at_mut(at) {
                        *p = Property::default();
                    }
                }
                reshaped += 1;
                continue;
            }
            for copy in &clip {
                let mut object = copy.mask.as_object().cloned().unwrap_or_else(Object::new);
                let name = object.get("name").map_or_else(String::new, |n| n.to_text().to_string());
                let taken = name.is_empty() || l.masks.iter().any(|m| m.as_object().and_then(|o| o.get("name")).is_some_and(|n| n.to_text().to_string() == name));
                if taken {
                    object.insert("name", Json::String(Wtf8::from(crate::maskcmds::next_mask_name(&l.masks).as_str())));
                }
                l.masks.push(Json::Object(object));
                let at = l.masks.len() - 1;
                for (part, curve) in &copy.curves {
                    let index = l.add_extra(&Wtf8::from(format!("Mask/{at}/{part}")), 0.0);
                    if let Some(p) = l.at_mut(index) {
                        *p = curve.clone();
                    }
                }
                added += 1;
            }
            l.masks_expanded = true;
        }
        (added, reshaped)
    });
    let mut said = Vec::new();
    if added > 0 {
        said.push(format!("Pasted {added} mask{}", if added == 1 { "" } else { "s" }));
    }
    if reshaped > 0 {
        said.push(format!("gave {reshaped} picked mask{} the copied outline", if reshaped == 1 { "" } else { "s" }));
    }
    s.status = said.join(", ") + ".";
    true
}

/// Where an outline key pasted onto layer `li` goes, when its Path line or one
/// of its masks is picked there.
pub fn outline_curve(s: &State, li: usize) -> Option<Wtf8> {
    let l = s.scene.layers.get(li)?;
    s.timeline.picks.iter().filter(|p| p.layer == l.id).find_map(|p| match &p.kind {
        Kind::Line(_, Keys::ShapePath) if l.kind == "shape" => Some(Wtf8::from("Shape/path")),
        kind => mask_of(kind).filter(|&m| m < l.masks.len()).map(|m| Wtf8::from(format!("Mask/{m}/path"))),
    })
}

/// Delete with rows picked (deleteSelectedItems): the masks, animators and
/// transforms picked taken off, the keys of the property rows picked cleared,
/// and the layers whose own rows are picked deleted -- one undo step.
pub fn delete(s: &mut State) {
    let rows = crate::timeline::rows_of(s);
    let mut masks: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut all_masks = BTreeSet::new();
    let (mut transforms, mut animators, mut effects, mut cleared, mut layers) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), BTreeSet::new());
    for (li, kind) in on_targets(s) {
        match &kind {
            Kind::Layer => {
                layers.insert(li);
            }
            Kind::Heading(13, _) => {
                masks.entry(li).or_default().extend(mask_of(&kind));
            }
            Kind::Heading(12, _) => {
                all_masks.insert(li);
            }
            Kind::Heading(11, id) => transforms.push((li, id.clone())),
            Kind::Heading(10, id) => animators.push((li, id.clone())),
            Kind::Heading(19, name) => effects.push((li, name.to_string())),
            Kind::Heading(..) | Kind::Line(_, Keys::MaskPath(_)) => {}
            Kind::Line(name, keys) => {
                cleared.extend(properties_of(s, &rows, li, name, *keys).unwrap_or_default().into_iter().map(|p| (li, p)));
            }
        }
    }
    let layers: Vec<usize> = layers.into_iter().collect();
    let deleted_layers = !layers.is_empty();
    s.change(|scene| {
        for (&li, picked) in &masks {
            if all_masks.contains(&li) {
                continue;
            }
            let l = Arc::make_mut(&mut scene.layers[li]);
            for &m in picked.iter().rev() {
                if m < l.masks.len() {
                    edit::remove_layer_mask(l, m);
                }
            }
        }
        for &li in &all_masks {
            let l = Arc::make_mut(&mut scene.layers[li]);
            for m in (0..l.masks.len()).rev() {
                edit::remove_layer_mask(l, m);
            }
        }
        for (li, id) in &transforms {
            edit::remove_additional_transform(Arc::make_mut(&mut scene.layers[*li]), id);
        }
        for (li, id) in &animators {
            let l = Arc::make_mut(&mut scene.layers[*li]);
            edit::select_text_animator(l, id);
            edit::remove_text_animator(l);
        }
        for &(li, p) in &cleared {
            if let Some(curve) = Arc::make_mut(&mut scene.layers[li]).at_mut(p) {
                curve.keys = Default::default();
            }
        }
        // Last: a curve taken off moves those after it.
        for (li, name) in &effects {
            edit::remove_effect(Arc::make_mut(&mut scene.layers[*li]), name);
        }
        if deleted_layers {
            crate::essential::delete_layers(scene, &layers);
        }
    });
    s.timeline.picks.clear();
    s.timeline.anchor = None;
    s.keys.clear();
    s.masks.selected = None;
    if deleted_layers {
        s.chosen = None;
        s.picked.clear();
    }
}

/// Duplicate with masks picked: each given a copy of its own, curves and all.
pub fn duplicate_masks(s: &mut State) -> bool {
    let headings: Vec<(usize, usize)> = on_targets(s).into_iter().filter(|(_, k)| matches!(k, Kind::Heading(13, _))).filter_map(|(li, k)| mask_of(&k).map(|m| (li, m))).collect();
    if headings.is_empty() {
        return false;
    }
    let made = s.change(|scene| {
        let mut made = Vec::new();
        for &(li, m) in &headings {
            let l = Arc::make_mut(&mut scene.layers[li]);
            let Some(mut dup) = l.masks.get(m).and_then(Json::as_object).cloned() else { continue };
            let name = dup.get("name").map_or_else(String::new, |n| n.to_text().to_string());
            dup.insert("name", Json::String(Wtf8::from(format!("{name} copy"))));
            l.masks.push(Json::Object(dup));
            let copy = l.masks.len() - 1;
            edit::copy_mask_curves(l, m, copy);
            made.push((l.id.clone(), copy));
        }
        made
    });
    if !made.is_empty() {
        s.timeline.picks = made.into_iter().map(|(layer, m)| Pick { layer, kind: Kind::Heading(13, Wtf8::from(m.to_string())) }).collect();
    }
    s.status = "Duplicated selected mask(s).".into();
    true
}

/// Duplicate with effects picked by their headings: another of each, after it, and those
/// picked then.
pub fn duplicate_effects(s: &mut State) -> bool {
    let picked: Vec<(usize, String)> = on_targets(s).into_iter().filter_map(|(li, kind)| if let Kind::Heading(19, name) = kind { Some((li, name.to_string())) } else { None }).collect();
    if picked.is_empty() {
        return false;
    }
    let made = crate::effects::duplicate(s, &picked);
    if !made.is_empty() {
        s.timeline.picks = made.iter().map(|(li, name)| Pick { layer: s.scene.layers[*li].id.clone(), kind: Kind::Heading(19, Wtf8::from(name.as_str())) }).collect();
        if let Some((_, name)) = made.iter().rfind(|(li, _)| s.chosen == Some(*li)) {
            crate::effectsetting::pick(s, name);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timelinerows::{PropertyRow, Row};
    use wavy_core::project::slot;

    fn heading(i: usize, m: usize) -> Row {
        Row::Group(i, 13, Wtf8::from(m.to_string()))
    }

    /// Two layers, the first with a mask of keyed feather; masks copied from
    /// its heading and pasted onto the other, reshaped onto a picked one,
    /// duplicated and deleted from their headings, never the layer.
    #[test]
    fn masks_copied_pasted_duplicated_and_deleted_from_their_rows() {
        let mut s = State::for_tests();
        s.add("fill");
        s.add("fill");
        let (from, to) = (1, 0);
        s.pick(from, Modifiers::NONE);
        crate::maskcmds::new_mask_on_selection(&mut s);
        assert_eq!(s.scene.layers[from].masks.len(), 1);
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[from]);
            let at = l.add_extra(&Wtf8::from("Mask/0/feather"), 12.0);
            let p = l.at_mut(at).expect("made");
            p.keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 5.0);
                wavy_core::keys::set(list, 10.0, 25.0);
            });
        });
        click(&mut s, &heading(from, 0), Modifiers::NONE);
        assert_eq!(picked_masks(&s), [(from, 0)]);
        s.copy();
        assert!(s.mask_clipboard.len() == 1 && s.clipboard.is_empty(), "{}", s.status);
        // Onto the other layer: a mask of its own, its curve with it.
        s.pick(to, Modifiers::NONE);
        s.paste();
        let l = &s.scene.layers[to];
        assert_eq!(l.masks.len(), 1, "{}", s.status);
        let feather = l.find_extra(&Wtf8::from("Mask/0/feather")).and_then(|i| l.at(i)).expect("carried");
        assert_eq!(feather.keys.len(), 2);
        // Again, with its mask picked: that mask reshaped, not another added.
        click(&mut s, &heading(to, 0), Modifiers::NONE);
        s.paste();
        assert_eq!(s.scene.layers[to].masks.len(), 1);
        assert!(s.status.contains("copied outline"), "{}", s.status);
        // Duplicated from its heading: the copy named after it, curves and all.
        s.duplicate();
        let l = &s.scene.layers[to];
        assert_eq!(l.masks.len(), 2);
        assert!(l.find_extra(&Wtf8::from("Mask/1/feather")).is_some());
        assert!(l.masks[1].as_object().is_some_and(|o| o.text("name").to_string().ends_with(" copy")));
        // Delete with the heading picked takes the mask off, not the layer.
        s.delete();
        assert_eq!((s.scene.layers.len(), s.scene.layers[to].masks.len()), (2, 1));
        // Cut takes it off too, and keeps it.
        click(&mut s, &heading(to, 0), Modifiers::NONE);
        s.cut();
        assert_eq!((s.scene.layers[to].masks.len(), s.mask_clipboard.len()), (0, 1), "{}", s.status);
    }

    /// A property row picked: Ctrl+C takes its value (Position's two numbers),
    /// pasted onto another layer; animated, its keys instead.
    #[test]
    fn a_property_row_copies_its_value_or_its_keys() {
        let mut s = State::for_tests();
        s.add("fill");
        s.add("fill");
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[1]);
            l.p[slot::POSITION_X].base = 120.0;
            l.p[slot::POSITION_Y].base = 340.0;
        });
        let position = |i: usize| Row::Property(PropertyRow { layer: i, name: "Position".into(), axes: vec![slot::POSITION_X, slot::POSITION_Y], name_left: 0.0, guides: 0, keys: Keys::Numbers });
        Arc::make_mut(&mut s.scene.layers[1]).expanded = true;
        Arc::make_mut(&mut s.scene.layers[1]).transform_expanded = true;
        let row = crate::timeline::rows_of(&s).into_iter().find(|r| matches!(r, Row::Property(p) if p.layer == 1 && p.name == "Position")).unwrap_or_else(|| position(1));
        click(&mut s, &row, Modifiers::NONE);
        assert_eq!(s.chosen, Some(1));
        s.copy();
        assert_eq!(s.value_clipboard.as_ref().map(|c| c.values.len()), Some(2), "{}", s.status);
        assert!(s.status.starts_with("Copied Position: 120, 340"), "{}", s.status);
        s.timeline.picks.clear();
        s.pick(0, Modifiers::NONE);
        s.paste();
        assert_eq!((s.scene.layers[0].p[slot::POSITION_X].base, s.scene.layers[0].p[slot::POSITION_Y].base), (120.0, 340.0), "{}", s.status);
        // Animated: its keys.
        s.change(|scene| {
            for p in [slot::POSITION_X, slot::POSITION_Y] {
                Arc::make_mut(&mut scene.layers[1]).p[p].keys.edit(|list| wavy_core::keys::set(list, 3.0, 9.0));
            }
        });
        click(&mut s, &row, Modifiers::NONE);
        s.copy();
        assert_eq!(s.key_clipboard.keys.len(), 2, "{}", s.status);
    }
}
