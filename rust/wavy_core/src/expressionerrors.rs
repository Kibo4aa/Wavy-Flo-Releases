//! Animation > Reveal Expression Errors: every expression of the Main that
//! cannot be worked out -- text that does not read, or an answer that fails at
//! the playhead or somewhere in the Play Range (main.cpp's expressionTroubles).

use crate::project::frame::{text_expression, Frames};
use crate::project::{Scene, PROPERTY_COUNT};

/// An expression that fails: its layer, its property (an index as `Layer::at`
/// takes it; None for the layer's Source Text), the first frame of the Main it
/// was found failing on and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub layer: usize,
    pub property: Option<usize>,
    pub frame: f64,
    pub why: String,
}

/// How many tries over the Play Range are made in all, by default.
pub const FRAME_BUDGET: usize = 20_000;

/// Whether the property has an expression that is on.
fn has_text(scene: &Scene, li: usize, q: usize) -> bool {
    scene.layers[li].at(q).is_some_and(|p| !p.expression.is_empty() && p.expression_on)
}

/// Text that does not read fails everywhere. An answer is tried at the
/// playhead first, every one of them; then those that work there are tried
/// frame by frame over the Play Range, where their layer is, until one fails or
/// `frame_budget` tries in all are spent -- most fail at once (a layer named
/// that is gone), some only past a point (an index that runs out, a key that
/// is not there yet).
pub fn troubles(scene: &Scene, frame_budget: usize) -> Vec<Trouble> {
    let frames = Frames::new(scene);
    // Why a property's expression, or the Source Text's, fails at a layer frame.
    let fails = |li: usize, property: Option<usize>, t: f64| match property {
        Some(q) => frames.expression_failure(li, q, t),
        None => frames.shown_text_and_why(li, t).1,
    };
    let playhead = scene.frame.round();
    let mut found: Vec<Trouble> = Vec::new();
    let mut working: Vec<(usize, Option<usize>)> = Vec::new();
    for (i, l) in scene.layers.iter().enumerate() {
        if l.is_structure() {
            continue;
        }
        let properties = (0..PROPERTY_COUNT + l.extra_curves.len()).filter(|&q| has_text(scene, i, q)).map(Some);
        for q in properties.chain(text_expression(l).map(|_| None)) {
            match fails(i, q, playhead - l.start) {
                Some(why) => found.push(Trouble { layer: i, property: q, frame: playhead, why }),
                None => working.push((i, q)),
            }
        }
    }
    let (first, last) = (scene.play_first(), scene.play_last());
    let mut budget = frame_budget;
    for &(i, q) in &working {
        let l = &scene.layers[i];
        let from = first.max(l.start.ceil() as i32);
        let to = last.min((l.start + l.duration - 1.0).floor() as i32);
        let mut f = from;
        while f <= to && budget > 0 {
            if f != playhead as i32 {
                if let Some(why) = fails(i, q, f64::from(f) - l.start) {
                    found.push(Trouble { layer: i, property: q, frame: f64::from(f), why });
                    break;
                }
            }
            f += 1;
            budget -= 1;
        }
    }
    // In the order the timeline lists them: by layer, then by property.
    found.sort_by_key(|t| (t.layer, t.property));
    found
}

/// Expressions whose text does not read -- written for another program, or past
/// what Wavy-Flo's understand: kept as they are, doing nothing.
pub fn unreadable(scene: &Scene) -> usize {
    let mut count = 0;
    for (i, l) in scene.layers.iter().enumerate() {
        for q in 0..PROPERTY_COUNT + l.extra_curves.len() {
            if has_text(scene, i, q) && l.at(q).is_some_and(|p| p.expression.program().is_none()) {
                count += 1;
            }
        }
        count += usize::from(text_expression(l).is_some_and(|text| crate::project::frame::expression_problem(&text).is_some()));
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;
    use crate::project::{slot, Layer};
    use std::sync::Arc;

    fn scene() -> Scene {
        let mut s = Scene { fps: 30, frames: 100, ..Scene::default() };
        for name in ["Alpha", "Beta"] {
            let mut l = Layer::new();
            l.name = name.into();
            l.duration = 100.0;
            s.layers.push(Arc::new(l));
        }
        s
    }

    fn give(s: &mut Scene, li: usize, p: usize, text: &str) {
        edit::set_expression_text(&mut Arc::make_mut(&mut s.layers[li]).p[p], text);
    }

    #[test]
    fn a_scene_whose_expressions_all_work_has_no_trouble() {
        let mut s = scene();
        give(&mut s, 0, slot::ROTATION, "time * 10");
        give(&mut s, 1, slot::OPACITY, "thisComp.layer(\"Alpha\").transform.rotation / 360");
        assert!(troubles(&s, FRAME_BUDGET).is_empty(), "{:?}", troubles(&s, FRAME_BUDGET));
        assert_eq!(unreadable(&s), 0);
    }

    #[test]
    fn text_that_does_not_read_and_a_layer_that_is_gone_are_found() {
        let mut s = scene();
        give(&mut s, 0, slot::ROTATION, "time * (");
        give(&mut s, 1, slot::OPACITY, "thisComp.layer(\"Gone\").transform.opacity");
        let found = troubles(&s, FRAME_BUDGET);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].layer, found[0].property), (0, Some(slot::ROTATION)));
        assert_eq!((found[1].layer, found[1].property), (1, Some(slot::OPACITY)));
        assert!(!found[0].why.is_empty() && !found[1].why.is_empty());
        assert_eq!(unreadable(&s), 1);
    }

    #[test]
    fn an_expression_that_fails_only_later_is_found_on_its_first_frame() {
        let mut s = scene();
        // Fine for the first second; then `key` has nothing to answer with.
        give(&mut s, 0, slot::ROTATION, "time > 1 ? thisProperty.key(5).value : 0");
        let found = troubles(&s, FRAME_BUDGET);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].layer, found[0].property, found[0].frame), (0, Some(slot::ROTATION), 31.0));
        // With the playhead past it, it fails there at once.
        s.frame = 60.0;
        assert_eq!(troubles(&s, FRAME_BUDGET)[0].frame, 60.0);
        // And with the tries spent before the failing second, it is not reached.
        s.frame = 0.0;
        assert!(troubles(&s, 10).is_empty());
    }

    #[test]
    fn a_source_text_that_fails_is_listed_before_its_layers_properties() {
        let mut s = scene();
        {
            let l = Arc::make_mut(&mut s.layers[0]);
            l.kind = "text".into();
            l.extra.insert("textExpression", crate::project::Json::String("thisComp.layer(\"Gone\").name".into()));
        }
        give(&mut s, 0, slot::ROTATION, "time * (");
        let found = troubles(&s, FRAME_BUDGET);
        assert_eq!(found.iter().map(|t| t.property).collect::<Vec<_>>(), [None, Some(slot::ROTATION)], "{found:?}");
        assert_eq!(unreadable(&s), 1);
        Arc::make_mut(&mut s.layers[0]).extra.insert("textExpression", crate::project::Json::String("1 +".into()));
        assert_eq!(unreadable(&s), 2);
    }

    #[test]
    fn switched_off_expressions_are_left_alone() {
        let mut s = scene();
        give(&mut s, 0, slot::ROTATION, "time * (");
        Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION].expression_on = false;
        assert!(troubles(&s, FRAME_BUDGET).is_empty());
        assert_eq!(unreadable(&s), 0);
    }
}
