//! The newer dialogs drawn a few passes with no window, so that opening one
//! can not stop the program.

use eframe::egui;

use crate::app::State;

fn passes(s: &mut State, frame: impl Fn(&egui::Context, &mut State)) {
    let ctx = egui::Context::default();
    for _ in 0..12 {
        // The textures it asked for are not wanted here: egui insists they are taken.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| frame(ui.ctx(), s));
        out.textures_delta.clear();
    }
}

#[test]
fn the_newer_dialogs_draw() {
    let mut s = State::for_tests();
    s.change(|scene| {
        scene.width = 128;
        scene.height = 72;
        scene.frames = 20;
        scene.layers.clear();
    });
    s.change(|scene| {
        wavy_core::edit::add_layer(scene, "rect", &Default::default());
    });
    s.change(|scene| {
        let l = std::sync::Arc::make_mut(&mut scene.layers[0]);
        // An effect of a pack with controls of its own, where one is here (the
        // effects beside the build).
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = wavy_render::packs::program_packs(Some(&folder));
        let e = packs.effects.iter().find(|e| !crate::variations::controls(l, e).is_empty()).map(|e| e.id.clone());
        println!("effect: {e:?}");
        if let Some(name) = e {
            l.applied_effects.insert(&name, wavy_core::project::Json::Bool(true));
        }
        l.p[wavy_core::project::slot::POSITION_X].keys.edit(|k| k.push(wavy_core::keys::Key { frame: 0.0, value: 1.0, ..Default::default() }));
    });
    s.select_ids(&[s.scene.layers[0].id.clone()]);
    s.status.clear();
    crate::posepad::open(&mut s);
    println!("posepad: [{}]", s.status);
    passes(&mut s, crate::posepad::frame);
    s.status.clear();
    crate::tracemasks::open(&mut s);
    println!("tracemasks: [{}]", s.status);
    passes(&mut s, crate::tracemasks::frame);
    s.status.clear();
    crate::bake::open(&mut s);
    println!("bake: [{}]", s.status);
    passes(&mut s, crate::bake::frame);
    s.change(|scene| {
        std::sync::Arc::make_mut(&mut scene.layers[0]).three_d = true;
        wavy_core::edit::add_layer(scene, "camera", &Default::default());
    });
    s.status.clear();
    crate::depthpass::open(&mut s);
    println!("depthpass: [{}]", s.status);
    passes(&mut s, crate::depthpass::frame);
    s.select_ids(&[s.scene.layers[1].id.clone()]);
    s.status.clear();
    crate::variations::open(&mut s);
    println!("variations: [{}]", s.status);
    passes(&mut s, crate::variations::frame);
}

/// The viewer itself: the mask's corner pressed and dragged with the pointer
/// moves that point, and not the layer under it.
#[test]
fn a_mask_point_is_dragged_in_the_viewer() {
    let mut s = State::for_tests();
    s.change(|scene| {
        scene.width = 320;
        scene.height = 180;
        scene.layers.clear();
    });
    s.change(|scene| {
        wavy_core::edit::add_layer(scene, "rect", &Default::default());
    });
    s.change(|scene| {
        let l = std::sync::Arc::make_mut(&mut scene.layers[0]);
        l.p[wavy_core::project::slot::POSITION_X].base = 160.0;
        l.p[wavy_core::project::slot::POSITION_Y].base = 90.0;
    });
    s.select_ids(&[s.scene.layers[0].id.clone()]);
    crate::maskedit::test_mask(&mut s);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let pass = |s: &mut State, events: Vec<egui::Event>, time: f64| {
        let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(time), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::preview::show(ui, s));
        out.textures_delta.clear();
        out
    };
    pass(&mut s, Vec::new(), 0.0);
    let out = pass(&mut s, Vec::new(), 0.1);
    // The mask's points are the 6 px squares drawn.
    let mut squares: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if (r.rect.width() - 6.0).abs() < 0.01 && (r.rect.height() - 6.0).abs() < 0.01 => Some(r.rect.center()),
            _ => None,
        })
        .collect();
    squares.sort_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y)));
    assert!(!squares.is_empty(), "no mask points drawn");
    let corner = *squares.last().expect("a point");
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let before = crate::maskedit::test_points(&s);
    let place = (s.scene.layers[0].p[wavy_core::project::slot::POSITION_X].base, s.scene.layers[0].p[wavy_core::project::slot::POSITION_Y].base);
    let to = corner + egui::vec2(40.0, 20.0);
    pass(&mut s, vec![egui::Event::PointerMoved(corner)], 0.2);
    pass(&mut s, vec![button(corner, true)], 0.3);
    pass(&mut s, vec![egui::Event::PointerMoved(corner + egui::vec2(20.0, 10.0))], 0.4);
    pass(&mut s, vec![egui::Event::PointerMoved(to)], 0.5);
    pass(&mut s, vec![button(to, false)], 0.6);
    pass(&mut s, Vec::new(), 0.7);
    let after = crate::maskedit::test_points(&s);
    assert_ne!(before, after, "the point did not move");
    assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);
    assert_eq!((s.scene.layers[0].p[wavy_core::project::slot::POSITION_X].base, s.scene.layers[0].p[wavy_core::project::slot::POSITION_Y].base), place, "the layer moved");
    assert_eq!(s.chosen, Some(0));
}

/// A viewer pass with the events, the textures it asked for taken.
fn viewer_pass(ctx: &egui::Context, s: &mut State, events: Vec<egui::Event>, time: f64) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let input = egui::RawInput { screen_rect: Some(screen), events, time: Some(time), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| crate::preview::show(ui, s));
    out.textures_delta.clear();
    out
}

/// The centres of the squares of this width a pass drew.
fn squares_of(out: &egui::FullOutput, width: f32) -> Vec<egui::Pos2> {
    let mut found: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if (r.rect.width() - width).abs() < 0.01 && (r.rect.height() - width).abs() < 0.01 => Some(r.rect.center()),
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y)).then(a.x.total_cmp(&b.x)));
    found.dedup_by(|a, b| a.distance(*b) < 0.5);
    found
}

fn square_state() -> State {
    let mut s = State::for_tests();
    s.change(|scene| {
        scene.width = 320;
        scene.height = 180;
        scene.layers.clear();
    });
    s.change(|scene| {
        wavy_core::edit::add_layer(scene, "rect", &Default::default());
    });
    s.change(|scene| {
        let l = std::sync::Arc::make_mut(&mut scene.layers[0]);
        l.p[wavy_core::project::slot::POSITION_X].base = 160.0;
        l.p[wavy_core::project::slot::POSITION_Y].base = 90.0;
    });
    s.select_ids(&[s.scene.layers[0].id.clone()]);
    crate::maskedit::test_mask(&mut s);
    s
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

/// The Mask Transform Box in the viewer: dragged inside it moves the mask (and
/// not the layer under it); a handle scales it.
#[test]
fn the_mask_transform_box_is_dragged_in_the_viewer() {
    let mut s = square_state();
    let ctx = egui::Context::default();
    assert!(crate::maskbox::open(&mut s, false, Vec::new()));
    viewer_pass(&ctx, &mut s, Vec::new(), 0.0);
    let out = viewer_pass(&ctx, &mut s, Vec::new(), 0.1);
    // Its handles: the 7 px squares, the corners first at the two ends.
    let handles = squares_of(&out, 7.0);
    assert_eq!(handles.len(), 8, "{handles:?}");
    let (top_left, bottom_right) = (handles[0], *handles.last().unwrap());
    let middle = top_left.lerp(bottom_right, 0.5);
    let inside = top_left.lerp(middle, 0.5);
    let before = crate::maskedit::test_points(&s);
    let place = (s.scene.layers[0].p[wavy_core::project::slot::POSITION_X].base, s.scene.layers[0].p[wavy_core::project::slot::POSITION_Y].base);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(inside)], 0.2);
    viewer_pass(&ctx, &mut s, vec![button(inside, true)], 0.3);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(inside + egui::vec2(10.0, 5.0))], 0.4);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(inside + egui::vec2(30.0, 15.0))], 0.5);
    viewer_pass(&ctx, &mut s, vec![button(inside + egui::vec2(30.0, 15.0), false)], 0.6);
    viewer_pass(&ctx, &mut s, Vec::new(), 0.7);
    let after = crate::maskedit::test_points(&s);
    assert_ne!(before, after, "the mask did not move");
    let (dx, dy) = (after[0].0 - before[0].0, after[0].1 - before[0].1);
    assert!(dx > 0.0 && dy > 0.0, "{dx} {dy}");
    for (a, b) in before.iter().zip(&after) {
        assert!((b.0 - a.0 - dx).abs() < 1e-6 && (b.1 - a.1 - dy).abs() < 1e-6, "every point moves alike");
    }
    assert_eq!((s.scene.layers[0].p[wavy_core::project::slot::POSITION_X].base, s.scene.layers[0].p[wavy_core::project::slot::POSITION_Y].base), place, "the layer moved");
    assert!(s.mask_box.is_standing(), "the box stands after a drag");
    // A handle: the bottom right one pulled out makes the mask bigger.
    let out = viewer_pass(&ctx, &mut s, Vec::new(), 0.8);
    let handles = squares_of(&out, 7.0);
    let corner = *handles.last().unwrap();
    let grown = crate::maskedit::test_points(&s);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(corner)], 0.9);
    viewer_pass(&ctx, &mut s, vec![button(corner, true)], 1.0);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(corner + egui::vec2(20.0, 20.0))], 1.1);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(corner + egui::vec2(40.0, 40.0))], 1.2);
    viewer_pass(&ctx, &mut s, vec![button(corner + egui::vec2(40.0, 40.0), false)], 1.3);
    let scaled = crate::maskedit::test_points(&s);
    assert!(scaled[2].0 > grown[2].0 && scaled[2].1 > grown[2].1, "{grown:?} {scaled:?}");
    assert!((scaled[0].0 - grown[0].0).abs() < 1e-6, "the top left holds still");
    assert!(s.mask_box.is_standing(), "and after a handle");
}

/// The Feather Point tool in the viewer: a click on the outline puts a feather
/// point there, and dragging out widens it.
#[test]
fn the_feather_point_tool_puts_a_point_on_an_outline_in_the_viewer() {
    let mut s = square_state();
    let ctx = egui::Context::default();
    viewer_pass(&ctx, &mut s, Vec::new(), 0.0);
    let out = viewer_pass(&ctx, &mut s, Vec::new(), 0.1);
    // The mask's points with the Select tool: its top edge runs between the first two.
    let corners = {
        let mut c = squares_of(&out, 6.0);
        c.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        c
    };
    assert_eq!(corners.len(), 4, "{corners:?}");
    let top = corners[0].lerp(corners[1], 0.5);
    s.viewer.tool = crate::preview::Tool::FeatherPoint;
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(top)], 0.2);
    viewer_pass(&ctx, &mut s, vec![button(top, true)], 0.3);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(top + egui::vec2(0.0, -10.0))], 0.4);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(top + egui::vec2(0.0, -20.0))], 0.5);
    viewer_pass(&ctx, &mut s, vec![button(top + egui::vec2(0.0, -20.0), false)], 0.6);
    viewer_pass(&ctx, &mut s, Vec::new(), 0.7);
    let o = s.scene.layers[0].masks[0].as_object().unwrap().clone();
    let list = o.get("featherPoints").and_then(wavy_core::project::Json::as_array).unwrap_or(&[]);
    assert_eq!(list.len(), 1, "a feather point was put down");
    let fp = list[0].as_object().unwrap();
    assert!(fp.double_or("width", 0.0) > 5.0, "dragged out of the mask: {}", fp.double_or("width", 0.0));
    assert!(!s.feather_tool.is_held());
}

/// The Subject Brush in the viewer: a stroke painted over a picture's subject
/// cuts it out into a Subject mask, one undo step; its ring follows the
/// pointer, and Alt paints over what is not the subject.
#[test]
fn the_subject_brush_paints_a_stroke_and_cuts_the_subject_in_the_viewer() {
    let mut s = crate::subjectcmds::still_state();
    let ctx = egui::Context::default();
    s.viewer.tool = crate::preview::Tool::Subject;
    viewer_pass(&ctx, &mut s, Vec::new(), 0.0);
    // The middle of the viewer is inside the disc, which fills a good part of the Main.
    let middle = egui::pos2(450.0, 300.0);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(middle)], 0.1);
    assert!(s.subject.pointer.is_some(), "the ring follows the pointer");
    let steps = s.history.steps().0;
    viewer_pass(&ctx, &mut s, vec![button(middle, true)], 0.2);
    assert!(s.subject.painting && !s.subject.away);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(middle + egui::vec2(15.0, 0.0))], 0.3);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(middle + egui::vec2(30.0, 5.0))], 0.4);
    assert!(s.subject.draft.len() >= 3, "{:?}", s.subject.draft);
    let drawn = viewer_pass(&ctx, &mut s, Vec::new(), 0.45);
    assert!(!drawn.shapes.is_empty());
    viewer_pass(&ctx, &mut s, vec![button(middle + egui::vec2(30.0, 5.0), false)], 0.5);
    viewer_pass(&ctx, &mut s, Vec::new(), 0.6);
    assert!(!s.subject.painting && s.subject.draft.is_empty());
    let l = &s.scene.layers[0];
    assert_eq!(l.extra.get("subjectStrokes").and_then(wavy_core::project::Json::as_array).map(<[_]>::len), Some(1));
    assert!(crate::subjectcmds::subject_mask_index(l).is_some(), "{}", s.status);
    assert_eq!(s.history.steps().0, steps + 1, "one undo step");
    // Out of the tool the ring goes.
    crate::preview::set_tool(&mut s, crate::preview::Tool::Select);
    assert!(s.subject.pointer.is_none());
}

/// The crosses a solved camera's points are drawn as (the 6 px diagonals).
fn crosses_of(out: &egui::FullOutput) -> Vec<egui::Pos2> {
    let mut found: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { points, .. } if (points[1].x - points[0].x - 6.0).abs() < 0.01 && (points[1].y - points[0].y - 6.0).abs() < 0.01 => Some(points[0] + egui::vec2(3.0, 3.0)),
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    found.dedup_by(|a, b| a.distance(*b) < 0.5);
    found
}

/// Camera Solve's points in the viewer: with the Select tool on the camera, a
/// click chooses a point, a box several, a click beside them lets them go --
/// and with a plane through the chosen, one layer put at them is one undo step.
#[test]
fn a_solved_cameras_points_are_chosen_in_the_viewer_and_a_layer_put_at_them() {
    let mut s = State::for_tests();
    s.change(|scene| {
        scene.width = 320;
        scene.height = 180;
        scene.layers.clear();
    });
    let camera = s
        .change(|scene| {
            let at = wavy_core::edit::add_layer(scene, "camera", &Default::default()).expect("a camera");
            let l = std::sync::Arc::make_mut(&mut scene.layers[at]);
            // On the Main's plane the camera sees them where they are.
            let points = [(160.0, 90.0), (230.0, 90.0), (90.0, 90.0), (160.0, 150.0)];
            l.extra.insert("cameraPoints", wavy_core::project::Json::Array(points.iter().map(|&(x, y)| crate::camerasolve::point(x, y, 0.0, 0.2)).collect()));
            at
        });
    s.chosen = Some(camera);
    s.picked = [camera].into_iter().collect();
    s.viewer.tool = crate::preview::Tool::Select;
    let ctx = egui::Context::default();
    viewer_pass(&ctx, &mut s, Vec::new(), 0.0);
    let drawn = viewer_pass(&ctx, &mut s, Vec::new(), 0.1);
    let crosses = crosses_of(&drawn);
    assert_eq!(crosses.len(), 4, "{crosses:?}");
    // By x: left (90), then the two at 160 (top first), then right (230).
    let (left, top, bottom, right) = (crosses[0], crosses[1], crosses[2], crosses[3]);
    assert!(top.y < bottom.y && left.x < top.x && top.x < right.x);
    let click = |ctx: &egui::Context, s: &mut State, at: egui::Pos2, time: f64| {
        viewer_pass(ctx, s, vec![egui::Event::PointerMoved(at)], time);
        viewer_pass(ctx, s, vec![button(at, true)], time + 0.01);
        viewer_pass(ctx, s, vec![button(at, false)], time + 0.02);
        viewer_pass(ctx, s, Vec::new(), time + 0.03);
    };
    click(&ctx, &mut s, right, 0.2);
    assert_eq!(s.camsolve.chosen, vec![1], "the click chose the point at its right");
    assert_eq!(s.chosen, Some(camera), "the camera is still the chosen layer");
    // A box round the three on the row at 90 px: two clicks' worth at once.
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(left - egui::vec2(15.0, 15.0))], 0.4);
    viewer_pass(&ctx, &mut s, vec![button(left - egui::vec2(15.0, 15.0), true)], 0.41);
    viewer_pass(&ctx, &mut s, vec![egui::Event::PointerMoved(right + egui::vec2(15.0, 15.0))], 0.42);
    let boxing = viewer_pass(&ctx, &mut s, Vec::new(), 0.43);
    assert!(!boxing.shapes.is_empty() && crate::camerasolve::dragging(&s));
    viewer_pass(&ctx, &mut s, vec![button(right + egui::vec2(15.0, 15.0), false)], 0.44);
    viewer_pass(&ctx, &mut s, Vec::new(), 0.45);
    let mut chosen = s.camsolve.chosen.clone();
    chosen.sort_unstable();
    assert_eq!(chosen, vec![0, 1, 2], "the box took the row");
    // Put a Fill at them: one more layer, one undo step.
    let before = s.scene.layers.len();
    let steps = s.history.steps().0;
    crate::camerasolve::put_fill(&mut s);
    assert_eq!(s.scene.layers.len(), before + 1, "{}", s.status);
    assert_eq!(s.history.steps().0, steps + 1);
    // Back on the camera, a click beside the points lets the chosen go.
    s.chosen = Some(s.scene.layers.iter().position(|l| l.kind == "camera").expect("the camera"));
    click(&ctx, &mut s, left - egui::vec2(40.0, 40.0), 0.6);
    assert!(s.camsolve.chosen.is_empty(), "{:?}", s.camsolve.chosen);
}
