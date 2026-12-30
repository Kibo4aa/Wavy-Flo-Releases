//! Layer > Empties > Reach Chain (main.cpp's makeReachChain, flipReachBend and
//! removeReachChain): limbs that reach for a target -- two-bone inverse
//! kinematics, the engine's own in `wavy_core::project::reach`.

use std::collections::BTreeSet;
use std::sync::Arc;

use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::reach::{reach_of, upper_of};
use wavy_core::project::{slot, Json, Object, Wtf8};

use crate::app::State;

const HOW: &str = "Select two or three layers, each parented to the one before: the upper limb, the lower limb under it, and the hand or foot under that.";

/// The layers a command works on: everything picked, with the chosen one.
fn selection(s: &State) -> BTreeSet<usize> {
    let mut chosen: BTreeSet<usize> = s.picked.iter().copied().collect();
    chosen.extend(s.chosen);
    chosen
}

/// makeReachChain, worked: the limbs told apart by how they hang from each
/// other, never by the order they were picked in; the end, where no hand or
/// foot is picked, the middle of the side of the lower limb's picture
/// farthest from its anchor; the target an Empty standing where the end
/// stands now; the elbow bending the side it bends now, so the pose the limbs
/// have is the one the chain starts from. What it says; one step to undo.
pub fn make_reach_chain(s: &mut State) -> Result<String, String> {
    let chosen = selection(s);
    if chosen.iter().any(|&i| i >= s.scene.layers.len()) {
        return Err("Select the limbs again.".into());
    }
    if chosen.len() < 2 || chosen.len() > 3 {
        return Err(HOW.into());
    }
    let layers = &s.scene.layers;
    let mut chain: Vec<usize> = chosen.iter().copied().filter(|&i| !chosen.iter().any(|&j| j != i && layers[j].id == layers[i].parent_id)).collect();
    if chain.len() != 1 {
        return Err(HOW.into());
    }
    while chain.len() < chosen.len() {
        let last = layers[*chain.last().unwrap_or(&0)].id.clone();
        let Some(next) = chosen.iter().copied().filter(|&j| layers[j].parent_id == last).last() else { return Err(HOW.into()) };
        chain.push(next);
    }
    for &i in &chain {
        let l = &layers[i];
        if l.three_d || ["camera", "light", "audio"].contains(&&*l.kind.to_str()) || l.is_structure() {
            return Err(format!("Reach Chain turns 2D layers: {} cannot be one of its limbs.", l.name));
        }
        if upper_of(&s.scene, i).is_some() && reach_of(l).is_none() && i != chain[0] {
            return Err(format!("{} is in a Reach Chain already: remove that one first.", l.name));
        }
    }
    let (upper_i, lower_i) = (chain[0], chain[1]);
    let end_i = chain.get(2).copied();
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let frames = Frames::new(&scene);
    let mut end_at = (0.0, 0.0);
    if end_i.is_none() {
        let lower = &scene.layers[lower_i];
        let b = s.renderer_ready().own_bounds(&scene, lower_i, frame);
        if b.is_empty() {
            return Err("The lower limb shows nothing to reach with: select the hand or foot under it too.".into());
        }
        let t = frame - lower.start;
        let pivot = (frames.value(lower_i, slot::ANCHOR_X as i32, t), frames.value(lower_i, slot::ANCHOR_Y as i32, t));
        let centre = b.center();
        let mut farthest = -1.0;
        for side in [(centre.0, b.y), (centre.0, b.bottom()), (b.x, centre.1), (b.right(), centre.1)] {
            let apart = (side.0 - pivot.0).hypot(side.1 - pivot.1);
            if apart > farthest {
                farthest = apart;
                end_at = side;
            }
        }
    }
    // Where the shoulder, the elbow and the end stand now, in the Main.
    let pivot_of = |i: usize| {
        let (x, y) = frames.stands_at(i, frame);
        frames.parent_transform(i, frame).map(x, y)
    };
    let (shoulder, elbow) = (pivot_of(upper_i), pivot_of(lower_i));
    let end_now = match end_i {
        Some(e) => pivot_of(e),
        None => frames.world_transform(lower_i, frame).map(end_at.0, end_at.1),
    };
    // The way the elbow bends now, in the frame the upper limb hangs in.
    let Some(into) = frames.parent_transform(upper_i, frame).inverted() else {
        return Err("The layer the upper limb hangs from is squashed flat.".into());
    };
    let (s0, e0, w0) = (into.map(shoulder.0, shoulder.1), into.map(elbow.0, elbow.1), into.map(end_now.0, end_now.1));
    let side = (w0.0 - s0.0) * (e0.1 - s0.1) - (w0.1 - s0.1) * (e0.0 - s0.0);
    if (e0.0 - s0.0).hypot(e0.1 - s0.1) < 1e-6 {
        return Err("The lower limb hangs where the upper one turns: move its anchor to the elbow.".into());
    }
    let end_way = end_i.map_or(0.0, |e| {
        let w = frames.world_transform(e, frame);
        w.m12().atan2(w.m11()) * 180.0 / std::f64::consts::PI
    });
    let (upper_id, lower_id) = (scene.layers[upper_i].id.clone(), scene.layers[lower_i].id.clone());
    let end_id = end_i.map(|e| scene.layers[e].id.clone()).unwrap_or_default();
    let (upper_name, lower_name) = (scene.layers[upper_i].name.to_string(), scene.layers[lower_i].name.to_string());
    let end_name = end_i.map(|e| scene.layers[e].name.to_string());
    drop(frames);
    let mut next = scene;
    let Some(made) = edit::add_layer(&mut next, "empty", &s.group) else { return Err("The target could not be added.".into()) };
    let target_name = format!("{} Reach", end_name.as_deref().unwrap_or(&lower_name));
    {
        let t = Arc::make_mut(&mut next.layers[made]);
        t.name = Wtf8::from(target_name.as_str());
        t.p[slot::POSITION_X].base = end_now.0;
        t.p[slot::POSITION_Y].base = end_now.1;
    }
    let target_id = next.layers[made].id.clone();
    let target_way = {
        let after = Frames::new(&next);
        let w = after.world_transform(made, frame);
        w.m12().atan2(w.m11()) * 180.0 / std::f64::consts::PI
    };
    for l in next.layers.iter_mut() {
        if l.id == upper_id {
            let l = Arc::make_mut(l);
            let mut reach = Object::new();
            reach.insert("lower", Json::String(lower_id.clone()));
            reach.insert("end", Json::String(end_id.clone()));
            reach.insert("target", Json::String(target_id.clone()));
            reach.insert("endAt", Json::Array(vec![Json::Double(end_at.0), Json::Double(end_at.1)]));
            reach.insert("bend", Json::Integer(if side < 0.0 { -1 } else { 1 }));
            reach.insert("turnEnd", Json::Bool(!end_id.is_empty()));
            reach.insert("endTurn", Json::Double(end_way - target_way));
            l.extra.insert("reach", Json::Object(reach));
            edit::set_expression_text(&mut l.p[slot::ROTATION], "reach()");
        } else if l.id == lower_id || (!end_id.is_empty() && l.id == end_id) {
            edit::set_expression_text(&mut Arc::make_mut(l).p[slot::ROTATION], "reach()");
        }
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.mark();
    s.chosen = Some(made);
    s.picked.clear();
    s.picked.insert(made);
    s.keys.clear();
    Ok(format!(
        "{upper_name} and {lower_name} reach for {target_name}: move it, or key it, and they follow{}. Layer > Empties > Reach Chain > Flip Reach Bend bends the elbow the other way.",
        end_name.map(|n| format!(", {n} turning with it")).unwrap_or_default()
    ))
}

pub fn make_reach_chain_command(s: &mut State) {
    s.status = match make_reach_chain(s) {
        Ok(said) | Err(said) => said,
    };
}

/// flipReachBend: the elbow bent the other way. One step to undo.
pub fn flip_reach_bend(s: &mut State) {
    let Some(upper) = s.chosen.and_then(|c| upper_of(&s.scene, c)) else {
        s.status = "Select a limb of a Reach Chain, or the target it reaches for.".into();
        return;
    };
    s.history.checkpoint(&s.scene);
    let chain = Arc::make_mut(&mut s.scene.layers[upper]);
    let mut reach = reach_of(chain).cloned().unwrap_or_default();
    let now = reach.double_or("bend", 1.0) as i64;
    reach.insert("bend", Json::Integer(if now < 0 { 1 } else { -1 }));
    chain.extra.insert("reach", Json::Object(reach));
    let name = chain.name.to_string();
    s.mark();
    s.status = format!("{name}'s chain bends the other way now. Undo turns it back.");
}

/// removeReachChain: the chain let go -- each limb keeps the turn it has now;
/// the target stays, to delete or keep. One step to undo.
pub fn remove_reach_chain(s: &mut State) {
    let Some(upper) = s.chosen.and_then(|c| upper_of(&s.scene, c)) else {
        s.status = "Select a limb of a Reach Chain, or the target it reaches for.".into();
        return;
    };
    let reach = reach_of(&s.scene.layers[upper]).cloned().unwrap_or_default();
    let ids = [s.scene.layers[upper].id.to_string(), reach.text("lower").to_string(), reach.text("end").to_string()];
    let places: Vec<Option<usize>> = ids.iter().map(|id| if id.is_empty() { None } else { s.scene.layers.iter().position(|l| l.id.to_str() == id.as_str()) }).collect();
    // Each one's turn as it is now, read before any of them lets go.
    let turns: Vec<f64> = {
        let frames = Frames::new(&s.scene);
        places.iter().map(|p| p.map_or(0.0, |i| frames.value(i, slot::ROTATION as i32, s.scene.frame - s.scene.layers[i].start))).collect()
    };
    s.history.checkpoint(&s.scene);
    for (k, place) in places.iter().enumerate() {
        let Some(i) = *place else { continue };
        let turn = &mut Arc::make_mut(&mut s.scene.layers[i]).p[slot::ROTATION];
        if !String::from_utf16_lossy(turn.expression.text()).contains("reach(") {
            continue;
        }
        edit::set_expression_text(turn, "");
        if turn.keys.len() == 0 {
            turn.base = turns[k];
        }
    }
    let l = Arc::make_mut(&mut s.scene.layers[upper]);
    l.extra.remove("reach");
    let name = l.name.to_string();
    s.mark();
    s.status = format!("{name}'s chain is let go: each limb keeps the turn it has now. The target stays, to delete or keep.");
}

/// Whether a scene has any chain: the loader keeps `reach` through a save.
#[cfg(test)]
pub fn has_chain(scene: &wavy_core::project::Scene) -> bool {
    scene.layers.iter().any(|l| reach_of(l).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Layer;

    /// An arm of two limbs hanging from the Main, the lower one's anchor at
    /// the elbow, each 100 long (a shape whose anchor is its top), reaching
    /// for a target the chain makes where the hand stands.
    fn arm() -> State {
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        for (name, x, y) in [("Upper", 200.0, 100.0), ("Lower", 200.0, 200.0)] {
            let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a limb");
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.name = Wtf8::from(name);
            l.p[slot::POSITION_X].base = x;
            l.p[slot::POSITION_Y].base = y;
            l.p[slot::SHAPE_WIDTH].base = 20.0;
            l.p[slot::SHAPE_HEIGHT].base = 100.0;
            // The top of the limb is where it turns.
            l.p[slot::ANCHOR_Y].base = -50.0;
        }
        // "Lower" was added last, so it is on top: index 0; "Upper" is 1. Hang the lower
        // limb from the upper one, bound where it stands.
        let (lower, upper) = (0usize, 1usize);
        assert_eq!(s.scene.layers[lower].name, "Lower");
        let upper_id = s.scene.layers[upper].id.clone();
        assert!(wavy_core::edit::set_layer_parent(&mut s.scene, lower, Some(upper)), "parent set");
        let _ = upper_id;
        s.picked.extend([lower, upper]);
        s.chosen = Some(lower);
        s
    }

    #[test]
    fn selecting_the_wrong_layers_says_how() {
        let mut s = State::for_tests();
        make_reach_chain_command(&mut s);
        assert_eq!(s.status, HOW);
        flip_reach_bend(&mut s);
        assert_eq!(s.status, "Select a limb of a Reach Chain, or the target it reaches for.");
        remove_reach_chain(&mut s);
        assert_eq!(s.status, "Select a limb of a Reach Chain, or the target it reaches for.");
    }

    #[test]
    fn an_arm_reaches_for_its_target_flips_and_lets_go() {
        let mut s = arm();
        let steps = s.history.steps().0;
        let said = make_reach_chain(&mut s).unwrap_or_else(|e| panic!("{e}"));
        assert!(said.starts_with("Upper and Lower reach for Lower Reach: move it, or key it, and they follow."), "{said}");
        assert_eq!(s.history.steps().0, steps + 1);
        assert!(has_chain(&s.scene));
        let target = s.chosen.expect("the target is chosen");
        assert_eq!(s.scene.layers[target].name, "Lower Reach");
        let at = |s: &State, name: &str| s.scene.layers.iter().position(|l| l.name == name).expect(name);
        // The limbs now read their turn from reach(): at rest it is what they had.
        let rest: Vec<f64> = ["Upper", "Lower"].iter().map(|n| Frames::new(&s.scene).value(at(&s, n), slot::ROTATION as i32, 0.0)).collect();
        assert!(rest.iter().all(|t| t.abs() < 1.0), "{rest:?}");
        // Move the target and the hand follows it: the lower limb's tip lands on the target.
        let target = at(&s, "Lower Reach");
        let l = Arc::make_mut(&mut s.scene.layers[target]);
        l.p[slot::POSITION_X].base = 300.0;
        l.p[slot::POSITION_Y].base = 160.0;
        let frames = Frames::new(&s.scene);
        let lower = at(&s, "Lower");
        let turned = frames.value(lower, slot::ROTATION as i32, 0.0);
        assert!(turned.is_finite());
        // The tip of the lower limb (its bottom, 100 from its anchor).
        let tip = frames.world_transform(lower, 0.0).map(0.0, 50.0);
        let (dx, dy) = (tip.0 - 300.0, tip.1 - 160.0);
        assert!(dx.hypot(dy) < 3.0, "the hand is at {tip:?}, not at the target");
        drop(frames);
        // Bend the other way: the tip stays on the target, the elbow is across.
        let elbow = |s: &State| {
            let f = Frames::new(&s.scene);
            f.world_transform(at(s, "Lower"), 0.0).map(0.0, 0.0)
        };
        let before = elbow(&s);
        s.chosen = Some(lower);
        flip_reach_bend(&mut s);
        assert!(s.status.ends_with("bends the other way now. Undo turns it back."), "{}", s.status);
        let after = elbow(&s);
        assert!((before.0 - after.0).abs() > 1.0 || (before.1 - after.1).abs() > 1.0, "the elbow did not move: {before:?} {after:?}");
        // Let go: the limbs keep the turn they have and no longer ask reach().
        let turn_now = Frames::new(&s.scene).value(lower, slot::ROTATION as i32, 0.0);
        remove_reach_chain(&mut s);
        assert!(!has_chain(&s.scene));
        assert!(!s.scene.layers[lower].p[slot::ROTATION].has_expression());
        assert!((s.scene.layers[lower].p[slot::ROTATION].base - turn_now).abs() < 1e-6);
        // One step undone brings the chain back.
        s.undo();
        assert!(has_chain(&s.scene));
        let _ = Layer::new();
    }
}
