//! Layer commands of Qt's Edit and Layer menus (main.cpp): the layer below
//! or above picked, the playhead to a layer's In or Out, layers moved a
//! frame (or ten) in time, locked and unlocked, the others hidden and all
//! shown, flipped, their anchor centred in their content, fitted to the
//! Main, put into and taken out of a Layer Struktur, and ungrouped.

use std::sync::Arc;

use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Wtf8};

use crate::app::State;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl State {
    /// These layers picked, the first of them chosen (selectByIds).
    pub(crate) fn select_ids(&mut self, ids: &[Wtf8]) {
        self.picked.clear();
        self.keys.clear();
        self.chosen = None;
        for id in ids {
            for (i, l) in self.scene.layers.iter().enumerate() {
                if l.id == *id && !l.locked {
                    self.picked.insert(i);
                    self.chosen.get_or_insert(i);
                }
            }
        }
    }

    /// selectNeighbourLayer: the layer below (or above) the chosen one,
    /// alone or added to those picked.
    pub fn select_neighbour(&mut self, direction: i32, extend: bool) {
        match edit::neighbour_layer(&self.scene, &self.group, self.chosen, direction) {
            Ok(next) => {
                if !extend {
                    self.picked.clear();
                }
                self.picked.insert(next);
                self.chosen = Some(next);
                // As a click on the layer: picked keyframes let go.
                self.keys.clear();
            }
            Err(why) if !why.is_empty() => self.status = why.into(),
            Err(_) => {}
        }
    }

    /// jumpToLayerPoint (I, O).
    pub fn go_to_layer_point(&mut self, in_point: bool) {
        let mut targets = self.targets();
        if targets.is_empty() {
            targets.extend(self.chosen.filter(|&c| c < self.scene.layers.len()));
        }
        let Some(&li) = targets.first() else {
            self.status = "Select a layer first.".into();
            return;
        };
        let l = &self.scene.layers[li];
        let target = if in_point { l.start } else { l.start + l.duration - 1.0 };
        self.go_to(target);
        self.status = format!("{} at frame {}", if in_point { "In-Point" } else { "Out-Point" }, self.scene.frame as i64);
    }

    /// nudgeLayersInTime: the picked layers `frames` later (earlier, below
    /// 0), their keyframes with them -- a run of them one step.
    pub fn nudge_layers_in_time(&mut self, frames: f64) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.nudge_step();
        for &i in &targets {
            Arc::make_mut(&mut self.scene.layers[i]).start += frames;
        }
        self.mark();
        let steps = frames.abs() as i64;
        self.status = format!(
            "Moved {} layer{} {steps} frame{} {}.",
            targets.len(),
            plural(targets.len()),
            if steps == 1 { "" } else { "s" },
            if frames > 0.0 { "later" } else { "earlier" }
        );
    }

    /// nudgeSelectedLayers: the picked layers under the playhead moved
    /// `(dx, dy)` pixels of the Main (a keyframe there where Position is
    /// animated), a run of them one step.
    pub fn nudge_layers(&mut self, dx: f64, dy: f64) {
        let frame = self.scene.frame.round();
        let moving: Vec<usize> = self
            .targets()
            .into_iter()
            .filter(|&i| {
                let l = &self.scene.layers[i];
                let t = frame - l.start;
                l.kind != "audio" && t >= 0.0 && t < l.duration
            })
            .collect();
        if moving.is_empty() {
            if self.chosen.is_some() {
                self.status = "Put the playhead over the layer to nudge it.".into();
            }
            return;
        }
        let frames = Frames::new(&self.scene);
        let moved: Vec<(usize, f64, f64, f64)> = moving
            .iter()
            .map(|&i| {
                let t = frame - self.scene.layers[i].start;
                let (lx, ly) = crate::preview::in_parent(&frames, &self.scene, i, dx, dy);
                (i, t, frames.value(i, slot::POSITION_X as i32, t) + lx, frames.value(i, slot::POSITION_Y as i32, t) + ly)
            })
            .collect();
        self.nudge_step();
        for (i, t, x, y) in moved {
            wavy_core::edit::set_property(&mut self.scene, i, slot::POSITION_X, t, x);
            wavy_core::edit::set_property(&mut self.scene, i, slot::POSITION_Y, t, y);
        }
        self.mark();
        self.status = format!("Nudged {} layer{} by {dx}, {dy} px.", moving.len(), plural(moving.len()));
    }

    /// lockSelectedLayers (Ctrl+L): locked, and so let go of.
    pub fn lock_layers(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            self.status = "Select the layers to lock. A locked one is unlocked with its lock, or Ctrl+Shift+L.".into();
            return;
        }
        self.change(|scene| {
            for &i in &targets {
                Arc::make_mut(&mut scene.layers[i]).locked = true;
            }
        });
        self.picked.clear();
        self.keys.clear();
        self.chosen = None;
        self.status = format!("Locked {} layer{}.", targets.len(), plural(targets.len()));
    }

    /// unlockAllLayers (Ctrl+Shift+L): those of the Main being edited.
    pub fn unlock_all(&mut self) {
        let group = self.group.clone();
        let locked: Vec<usize> = (0..self.scene.layers.len()).filter(|&i| self.scene.layers[i].group_id == group && self.scene.layers[i].locked).collect();
        if locked.is_empty() {
            self.status = "No layer here is locked.".into();
            return;
        }
        self.change(|scene| {
            for &i in &locked {
                Arc::make_mut(&mut scene.layers[i]).locked = false;
            }
        });
        self.status = format!("Unlocked {} layer{}.", locked.len(), plural(locked.len()));
    }

    /// hideOtherLayers (Ctrl+Alt+Shift+V).
    pub fn hide_others(&mut self) {
        let keep = self.targets();
        if keep.is_empty() {
            self.status = "Select the layers to keep seen.".into();
            return;
        }
        let mut next = self.scene.clone();
        let hid = edit::hide_other_layers(&mut next, &keep, &self.group);
        if hid > 0 {
            self.history.checkpoint(&self.scene);
            self.scene = next;
            self.mark();
            self.status = format!("Hid {hid} other layer{}.", plural(hid));
        }
    }

    pub fn show_all(&mut self) {
        let mut next = self.scene.clone();
        let shown = edit::show_all_layers(&mut next, &self.group);
        if shown > 0 {
            self.history.checkpoint(&self.scene);
            self.scene = next;
            self.mark();
            self.status = format!("Showed {shown} layer{}.", plural(shown));
        }
    }

    /// flipLayers: turned over left to right, or top to bottom.
    pub fn flip(&mut self, horizontal: bool) {
        let targets = self.targets();
        let mut next = self.scene.clone();
        let flipped = edit::flip_layers(&mut next, &targets, horizontal);
        if flipped == 0 {
            self.status = "Select a layer to flip it.".into();
            return;
        }
        self.history.checkpoint(&self.scene);
        self.scene = next;
        self.mark();
        self.status = format!("Flipped {flipped} layer{} {}.", plural(flipped), if horizontal { "horizontally" } else { "vertically" });
    }

    /// placeableAtPlayhead: the picked layers the playhead is over -- not
    /// cameras, lights or sound.
    fn placeable(&self) -> Vec<usize> {
        let now = self.scene.frame.round();
        self.targets()
            .into_iter()
            .filter(|&i| {
                let l = &self.scene.layers[i];
                let t = now - l.start;
                !["camera", "light", "audio"].contains(&&*l.kind.to_str()) && t >= 0.0 && t < l.duration
            })
            .collect()
    }

    /// The viewer's renderer, made the first time, with the effect packs in
    /// use now (an effect written as text read again makes a new set).
    pub(crate) fn renderer_ready(&mut self) -> &mut wavy_render::Renderer {
        let packs = wavy_render::packs::program_packs(None);
        let pictures = &self.live.pictures;
        let r = self.renderer.get_or_insert_with(|| {
            // Its layer pictures kept with the workers' and the pre-render's.
            let mut r = wavy_render::Renderer::new();
            r.share_pictures(pictures);
            r
        });
        if !Arc::ptr_eq(r.packs(), &packs) {
            r.set_packs(packs);
        }
        r
    }

    /// centerAnchorsInContent (Ctrl+Alt+Home): each anchor to the middle of
    /// the layer's content, Position taking the move back so the picture
    /// stays put -- as the Anchor tool moves it.
    pub fn center_anchor(&mut self) {
        let moving = self.placeable();
        if moving.is_empty() {
            self.status = "Select a layer under the playhead to center its anchor.".into();
            return;
        }
        let mut scene = self.scene.clone();
        let frame = scene.frame;
        for li in moving.iter().copied() {
            let content = self.renderer_ready().content_bounds(&scene, li, frame);
            let (mx, my) = content.center();
            if content.is_null() || !mx.is_finite() || !my.is_finite() {
                continue;
            }
            let t = frame.round() - scene.layers[li].start;
            let (shift, position) = {
                let frames = Frames::new(&scene);
                let world = frames.world_transform(li, frame);
                let anchor = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t));
                let (ax, ay) = world.map(anchor.0, anchor.1);
                let (cx, cy) = world.map(mx, my);
                let shift = crate::preview::in_parent(&frames, &scene, li, cx - ax, cy - ay);
                (shift, (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t)))
            };
            edit::set_property(&mut scene, li, slot::ANCHOR_X, t, mx);
            edit::set_property(&mut scene, li, slot::ANCHOR_Y, t, my);
            edit::set_property(&mut scene, li, slot::POSITION_X, t, position.0 + shift.0);
            edit::set_property(&mut scene, li, slot::POSITION_Y, t, position.1 + shift.1);
        }
        self.history.checkpoint(&self.scene);
        self.scene = scene;
        self.mark();
        self.status = format!("Anchor centered on {} layer{}.", moving.len(), plural(moving.len()));
    }

    /// fitLayersToMain: each layer's content scaled to the Main's shape
    /// (`fill` 0), or alike both ways to its width (1) or height (2), and
    /// moved so its middle is the Main's.
    pub fn fit_to_main(&mut self, fill: i32) {
        let fitting = self.placeable();
        if fitting.is_empty() {
            self.status = "Select a layer under the playhead to fit it to the Main.".into();
            return;
        }
        let mut scene = self.scene.clone();
        let frame = scene.frame;
        let (width, height) = (f64::from(scene.width), f64::from(scene.height));
        for li in fitting.iter().copied() {
            let content = self.renderer_ready().content_bounds(&scene, li, frame);
            if content.w < 1e-6 || content.h < 1e-6 {
                continue;
            }
            let t = frame.round() - scene.layers[li].start;
            let distance = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
            let (across, down, sx, sy) = {
                let frames = Frames::new(&scene);
                let world = frames.world_transform(li, frame);
                let corner = world.map(content.x, content.y);
                (
                    distance(corner, world.map(content.right(), content.y)),
                    distance(corner, world.map(content.x, content.bottom())),
                    frames.value(li, slot::SCALE_X as i32, t),
                    frames.value(li, slot::SCALE_Y as i32, t),
                )
            };
            if across < 1e-9 || down < 1e-9 {
                continue;
            }
            let (wide, tall) = (width / across, height / down);
            let (grow_x, grow_y) = match fill {
                1 => (wide, wide),
                2 => (tall, tall),
                _ => (wide, tall),
            };
            let (scale_x, scale_y) = (sx * grow_x, sy * grow_y);
            edit::set_property(&mut scene, li, slot::SCALE_X, t, scale_x);
            edit::set_property(&mut scene, li, slot::SCALE_Y, t, scale_y);
            {
                let l = Arc::make_mut(&mut scene.layers[li]);
                if l.lock_scale && scale_x.abs() > 1e-9 {
                    l.scale_ratio = scale_y / scale_x;
                }
            }
            let (shift, position) = {
                let frames = Frames::new(&scene);
                let world = frames.world_transform(li, frame);
                let (cx, cy) = content.center();
                let (mx, my) = world.map(cx, cy);
                let shift = crate::preview::in_parent(&frames, &scene, li, width / 2.0 - mx, height / 2.0 - my);
                (shift, (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t)))
            };
            edit::set_property(&mut scene, li, slot::POSITION_X, t, position.0 + shift.0);
            edit::set_property(&mut scene, li, slot::POSITION_Y, t, position.1 + shift.1);
        }
        self.history.checkpoint(&self.scene);
        self.scene = scene;
        self.mark();
        let to = match fill {
            1 => "'s width",
            2 => "'s height",
            _ => "",
        };
        self.status = format!("Fitted {} layer{} to the Main{to}.", fitting.len(), plural(fitting.len()));
    }

    /// wrapInStructure (Ctrl+Alt+G).
    pub fn wrap_in_structure(&mut self) {
        let picked = self.targets();
        let mut next = self.scene.clone();
        match edit::wrap_in_structure(&mut next, &picked, &self.group) {
            Some((id, name)) => {
                self.history.checkpoint(&self.scene);
                self.scene = next;
                self.mark();
                self.select_ids(&[id]);
                self.status = if picked.is_empty() {
                    format!("Added {name}. Drag layers onto it, or select layers and press Ctrl+Alt+G.")
                } else {
                    format!("Put {} layer{} into {name}.", picked.len(), plural(picked.len()))
                };
            }
            None => self.status = "This project already holds the most layers it can carry.".into(),
        }
    }

    /// takeOutOfStructure (Ctrl+Alt+Shift+G).
    pub fn take_out_of_structure(&mut self) {
        let picked = self.targets();
        let mut next = self.scene.clone();
        let going = edit::take_out_of_structure(&mut next, &picked);
        if going.is_empty() {
            self.status = "Select layers inside a Layer Struktur to take them out of it.".into();
            return;
        }
        self.history.checkpoint(&self.scene);
        self.scene = next;
        self.mark();
        self.select_ids(&going);
        self.status = format!("Took {} layer{} out of the Layer Struktur.", going.len(), plural(going.len()));
    }

    /// Ungroup (Ctrl+Shift+G): a Layer Struktur goes and its layers stay
    /// where they are; a group goes and its layers stand in the Main (or
    /// Struktur) it was in.
    pub fn ungroup(&mut self) {
        let Some(li) = self.chosen.filter(|&c| c < self.scene.layers.len()) else { return };
        if self.scene.layers[li].is_structure() {
            let picked = self.targets();
            let mut next = self.scene.clone();
            match edit::dissolve_structures(&mut next, &picked) {
                Some((gone, kept)) => {
                    self.history.checkpoint(&self.scene);
                    self.scene = next;
                    self.mark();
                    self.select_ids(&kept);
                    self.status = format!("Removed {gone} Layer Struktur; {} layer{} kept.", kept.len(), plural(kept.len()));
                }
                None => self.status = "Select a Layer Struktur to remove it. Its layers stay where they are.".into(),
            }
            return;
        }
        if self.scene.layers[li].kind != "group" {
            return;
        }
        let (id, up, holder) = {
            let g = &self.scene.layers[li];
            (g.id.clone(), g.group_id.clone(), g.structure_id.clone())
        };
        let instance = wavy_core::essential::is_instance(&self.scene.layers[li]);
        self.change(|scene| {
            // An instance's layers are its template's: copies of them stand
            // in the Main.
            if instance {
                wavy_render::instances::release(scene, li);
            }
            for l in scene.layers.iter_mut() {
                if l.group_id == id {
                    let l = Arc::make_mut(l);
                    l.group_id = up.clone();
                    if l.structure_id.is_empty() {
                        l.structure_id = holder.clone();
                    }
                }
            }
            scene.layers.remove(li);
        });
        self.picked.clear();
        self.keys.clear();
        let group = self.group.clone();
        self.chosen = self.scene.layers.iter().position(|l| l.group_id == group);
        self.picked.extend(self.chosen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The content's corners in the Main, as the layer stands at the playhead.
    fn corners(s: &mut State, li: usize) -> ((f64, f64), (f64, f64)) {
        let frame = s.scene.frame;
        let scene = s.scene.clone();
        let content = s.renderer_ready().content_bounds(&scene, li, frame);
        let frames = Frames::new(&s.scene);
        let world = frames.world_transform(li, frame);
        (world.map(content.x, content.y), world.map(content.right(), content.bottom()))
    }

    /// A rectangle fitted to the Main covers it; a text's anchor centred
    /// leaves its letters where they were.
    #[test]
    fn fitted_to_the_main_and_anchor_centred() {
        let mut s = State::for_tests();
        let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        s.chosen = Some(li);
        s.picked.insert(li);
        s.fit_to_main(0);
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        let (tl, br) = corners(&mut s, li);
        assert!(tl.0.abs() < 0.5 && tl.1.abs() < 0.5 && (br.0 - w).abs() < 0.5 && (br.1 - h).abs() < 0.5, "{tl:?} {br:?}");
        let ti = edit::add_layer(&mut s.scene, "text", &Wtf8::new()).expect("a text");
        s.picked.clear();
        s.picked.insert(ti);
        s.chosen = Some(ti);
        let before = corners(&mut s, ti);
        s.center_anchor();
        let after = corners(&mut s, ti);
        assert!((before.0 .0 - after.0 .0).abs() < 0.01 && (before.1 .1 - after.1 .1).abs() < 0.01, "{before:?} {after:?}");
        let frame = s.scene.frame;
        let scene = s.scene.clone();
        let content = s.renderer_ready().content_bounds(&scene, ti, frame);
        let (cx, cy) = content.center();
        let l = &s.scene.layers[ti];
        assert!((l.p[slot::ANCHOR_X].base - cx).abs() < 1e-6 && (l.p[slot::ANCHOR_Y].base - cy).abs() < 1e-6);
    }
}
