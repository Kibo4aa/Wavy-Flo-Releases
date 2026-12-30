//! The host's own checks with the plug-ins run in this process
//! (checkOfxHost): the example plug-ins from the OpenFX project and the
//! host's own test plug-ins, built beside the C++ program, are found,
//! describe themselves, and change a picture the way their own code says
//! they do -- right way up, at their own depth, from several layers at once.
//!
//! Run them one at a time (`-- --test-threads=1`): they share the plug-ins
//! loaded, as a program does.

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use common::*;
use wavy_ofx::*;

fn test_plugins() -> Option<(&'static Places, Vec<EffectEntry>)> {
    let places = places()?;
    let mut problems = Vec::new();
    let all = load_effects(&[&places.test], &mut problems);
    assert!(problems.is_empty(), "problems loading: {}", problems.join("; "));
    Some((places, all))
}

#[test]
fn the_test_plugins_describe_themselves() {
    let Some((places, all)) = test_plugins() else { return };
    let mut fail = Vec::new();
    let (Some(invert), Some(gain)) = (named(&all, "OFX Invert Example"), named(&all, "OFX Gain Example")) else {
        panic!("expected the Invert and Gain examples in {}, found {}", places.test.display(), all.len());
    };
    if invert.group != "OFX Example" || invert.identifier != "uk.co.thefoundry.OfxInvertExample" || !invert.controls.is_empty() {
        fail.push(format!("Invert describes itself wrongly: {} / {}", invert.group, invert.identifier));
    }
    // Loaded once: the same folder again gives the same plug-ins back.
    let again = load_effects(&[&places.test], &mut Vec::new());
    if again.len() != all.len() || !named(&again, "OFX Gain Example").is_some_and(|g| g.same_plugin(gain)) {
        fail.push("the same folder was loaded twice".into());
    }
    // Gain's settings, in the order it made them, its four channels folded
    // in the group it put them in; its page is not a control.
    let ids: Vec<&str> = gain.controls.iter().map(|c| c.id.as_str()).collect();
    let due = ["scale", "scaleComponents", "componentScales", "scaleR", "scaleG", "scaleB", "scaleA", "componentScales"];
    if ids != due {
        fail.push(format!("Gain's controls: {}", ids.join(", ")));
    } else {
        if gain.controls[2].kind != ControlKind::GroupBegin || gain.controls[7].kind != ControlKind::GroupEnd {
            fail.push("Gain's channels are not folded in their group".into());
        }
        let scale = &gain.controls[0];
        if scale.kind != ControlKind::Number || scale.initial != 1.0 || scale.minimum != 0.0 || scale.label != "scale" {
            fail.push(format!("Gain's scale: {scale:?}"));
        }
        let each = &gain.controls[1];
        if each.kind != ControlKind::Toggle || each.initial != 0.0 || each.label != "Scale Individual Components" {
            fail.push(format!("Gain's per-component switch: {}", each.label));
        }
    }
    if all.iter().any(|e| e.in_worker()) {
        fail.push("a plug-in loaded in this process says it is in the plug-in host".into());
    }
    finish(fail);
}

/// Wavy-Flo's effects folder is read first, like After Effects' Plug-ins
/// folder: a bundle in a maker's folder inside it is found, and the same
/// plug-in in a second folder (the installed copy) is taken once.
#[test]
fn a_plugin_in_two_folders_is_taken_once() {
    let Some(places) = places() else { return };
    let folders = plugin_folders();
    assert!(folders.first().is_some_and(|f| f.ends_with("effects")), "the effects folder is not the first read: {folders:?}");
    let place = places.scratch.join("folders");
    let binary = places.test.join("invert.ofx.bundle").join("Contents").join("Win64").join("invert.ofx");
    for folder in [place.join("effects").join("Maker").join("Deeper"), place.join("installed")] {
        let inside = folder.join("invert.ofx.bundle").join("Contents").join("Win64");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::copy(&binary, inside.join("invert.ofx")).unwrap();
    }
    let mut said = Vec::new();
    let found = load_effects(&[place.join("effects"), place.join("installed")], &mut said);
    let inverts = found.iter().filter(|e| e.name == "OFX Invert Example").count();
    assert!(
        inverts == 1 && said.iter().any(|s| s.contains("a copy of a plug-in found before it")),
        "a bundle in a maker's folder inside effects, and the same one in a second folder: {inverts} found ({said:?})"
    );
}

/// Invert, a byte-only plug-in, on bytes: every byte turned over, the top
/// row still on top.
#[test]
fn invert_turns_every_byte_over() {
    let Some((_, all)) = test_plugins() else { return };
    let invert = named(&all, "OFX Invert Example").unwrap();
    let mut image = bytes(5, 3);
    let before = image.clone();
    render(invert, "check|invert", &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default()).expect("Invert did not run");
    let (Pixels::Byte(after), Pixels::Byte(was)) = (&image.pixels, &before.pixels) else { panic!("Invert changed the picture's depth") };
    assert_eq!((image.width, image.height), (5, 3));
    for (k, (a, b)) in after.iter().zip(was).enumerate() {
        assert_eq!(*a, 255 - *b, "Invert's picture is not the source turned over (upside down?) at byte {k}");
    }
}

/// Invert at every depth: the Support library's, which takes all three, at
/// the picture's own; the OpenFX example's, which takes bytes only, through
/// bytes and back.
#[test]
fn invert_at_each_depth() {
    let Some((places, tests)) = test_plugins() else { return };
    let conformance = load_effects(&[&places.conformance], &mut Vec::new());
    let support = named(&conformance, "Invert").expect("the Support library's Invert");
    let example = named(&tests, "OFX Invert Example").unwrap();
    let source = floats(7, 5);
    for depth in [Depth::Byte, Depth::Short, Depth::Float] {
        // The Support library's, at the depth given: max - value, exactly.
        let mut image = source.to_depth(depth);
        let before = image.clone();
        render(support, "depths|support", &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default())
            .unwrap_or_else(|e| panic!("{depth:?}: {e}"));
        assert_eq!(image.depth(), depth);
        match (&before.pixels, &image.pixels) {
            (Pixels::Byte(a), Pixels::Byte(b)) => assert!(a.iter().zip(b).all(|(x, y)| *y == 255 - *x), "bytes"),
            (Pixels::Short(a), Pixels::Short(b)) => assert!(a.iter().zip(b).all(|(x, y)| *y == 65535 - *x), "16 bits"),
            (Pixels::Float(a), Pixels::Float(b)) => assert!(a.iter().zip(b).all(|(x, y)| (*y - (1.0 - *x)).abs() < 1e-6), "floats"),
            _ => panic!("{depth:?}: the picture came back at another depth"),
        }
        // The example's, through bytes: what the picture is as bytes, turned
        // over, at the picture's own depth again.
        let mut image = source.to_depth(depth);
        let as_bytes = image.to_depth(Depth::Byte);
        render(example, "depths|example", &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default())
            .unwrap_or_else(|e| panic!("{depth:?}: {e}"));
        assert_eq!(image.depth(), depth);
        let back = image.to_depth(Depth::Byte);
        let (Pixels::Byte(a), Pixels::Byte(b)) = (&as_bytes.pixels, &back.pixels) else { unreachable!() };
        assert!(a.iter().zip(b).all(|(x, y)| *y == 255 - *x), "{depth:?} through bytes");
    }
    drop_instances(|i| !i.starts_with("depths|"));
}

#[test]
fn gain_on_its_own_depth_and_on_bytes() {
    let Some((_, all)) = test_plugins() else { return };
    let gain = named(&all, "OFX Gain Example").unwrap();
    let mut fail = check_gain(gain, "check");
    // Gain, a float plug-in, given bytes: converted there and back.
    let mut image = Picture::filled(4, 2, Depth::Byte, [200.0 / 255.0, 100.0 / 255.0, 40.0 / 255.0, 1.0]);
    match render(gain, "check|gain-bytes", &mut image, 0.0, 30.0, &[0.5, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()) {
        Err(e) => fail.push(format!("Gain on bytes failed: {e}")),
        Ok(()) => {
            // Every channel halved, alpha with them (the values as stored,
            // premultiplied).
            let p: Vec<i32> = (0..4).map(|k| byte_at(&image, 1, 1, k)).collect();
            if image.depth() != Depth::Byte || (p[3] - 128).abs() > 1 || (p[0] - 100).abs() > 2 || (p[1] - 50).abs() > 2 || (p[2] - 20).abs() > 2
            {
                fail.push(format!("Gain on bytes gave {p:?}"));
            }
        }
    }
    drop_instances(|i| !i.starts_with("check|"));
    finish(fail);
}

/// Many layers at once, each its own copy of the effect, as the render
/// workers draw them.
#[test]
fn many_layers_at_once() {
    let Some((_, all)) = test_plugins() else { return };
    let gain = named(&all, "OFX Gain Example").unwrap();
    let before = floats(4, 3);
    let wrong = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for n in 0..6 {
            let (wrong, before) = (&wrong, &before);
            s.spawn(move || {
                for frame in 0..8 {
                    let mut image = before.clone();
                    let scale = 1.5 + 0.25 * n as f32;
                    let drawn = render(
                        gain,
                        &format!("check|layer{n}"),
                        &mut image,
                        f64::from(frame),
                        30.0,
                        &[scale, 0.0, 1.0, 1.0, 1.0, 1.0],
                        1.0,
                        &RenderOptions::default(),
                    );
                    if drawn.is_err() || !scaled(before, &image, [scale; 4]) {
                        wrong.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    drop_instances(|i| !i.starts_with("check|layer"));
    assert_eq!(wrong.load(Ordering::Relaxed), 0, "renders from 6 layers at once were wrong");
}

/// A layer's copy let go of while other layers render: each render is
/// either right or turned down, never half done; and a copy asked for again
/// is made again.
#[test]
fn copies_let_go_of_while_layers_render() {
    let Some((_, all)) = test_plugins() else { return };
    let gain = named(&all, "OFX Gain Example").unwrap();
    let before_count = instance_count();
    let wrong = AtomicUsize::new(0);
    let drawn = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        for n in 0..4 {
            let (wrong, drawn, stop) = (&wrong, &drawn, &stop);
            s.spawn(move || {
                for frame in 0..12 {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut image = floats(4, 3);
                    let ok = render(
                        gain,
                        &format!("going{n}|gain"),
                        &mut image,
                        f64::from(frame),
                        30.0,
                        &[3.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                        1.0,
                        &RenderOptions::default(),
                    );
                    if ok.is_ok() {
                        if scaled(&floats(4, 3), &image, [3.0; 4]) {
                            drawn.fetch_add(1, Ordering::Relaxed);
                        } else {
                            wrong.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
        for _ in 0..6 {
            drop_instances(|i| !i.starts_with("going"));
        }
    });
    stop.store(true, Ordering::Relaxed);
    drop_instances(|i| !i.starts_with("going"));
    assert_eq!(wrong.load(Ordering::Relaxed), 0, "renders came out wrong while their copies were let go of");
    assert!(instance_count() <= before_count, "copies of deleted layers were kept");
    let mut image = floats(4, 3);
    render(gain, "going0|gain", &mut image, 0.0, 30.0, &[3.0, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default())
        .expect("a copy let go of was not made again");
    assert!(scaled(&floats(4, 3), &image, [3.0; 4]));
    drop_instances(|i| !i.starts_with("going"));
}

/// Remembered refusals: something that is not an OpenFX plug-in is written
/// down, and the same file met again is not loaded; a plug-in remembered as
/// turned away is skipped without being asked.
#[test]
fn refusals_are_remembered() {
    let Some(places) = places() else { return };
    let place = places.scratch.join("refusals");
    let memory = place.join("refused.json");
    // A library that is not an OpenFX plug-in: one of Windows' own.
    let not_ofx = std::path::Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("System32")
        .join("version.dll");
    let bundle_of = |folder: &str, from: &std::path::Path, name: &str| {
        let inside = place.join(folder).join(format!("{name}.ofx.bundle")).join("Contents").join("Win64");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::copy(from, inside.join(format!("{name}.ofx"))).unwrap();
        inside.join(format!("{name}.ofx"))
    };
    bundle_of("first", &not_ofx, "fake");
    bundle_of("second", &not_ofx, "fake");
    remember_refusals(Some(&memory), false);
    let mut said = Vec::new();
    load_effects(&[place.join("first")], &mut said);
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&memory).unwrap_or_default()).unwrap_or_default();
    assert!(
        saved.get("bundles").and_then(|b| b.as_object()).is_some_and(|b| !b.is_empty()),
        "a refusal was not written down: {said:?}"
    );
    remember_refusals(Some(&memory), false);
    said.clear();
    load_effects(&[place.join("second")], &mut said);
    assert!(said.iter().any(|s| s.contains("(remembered)")), "the same file was loaded again: {said:?}");
    // Invert, remembered as turned away.
    let copied = bundle_of(
        "third",
        &places.test.join("invert.ofx.bundle").join("Contents").join("Win64").join("invert.ofx"),
        "invert",
    );
    let meta = std::fs::metadata(&copied).unwrap();
    let date = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_millis();
    let stamp = format!("invert.ofx|{}|{date}", meta.len());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as f64;
    let written = serde_json::json!({
        "host": saved.get("host").cloned().unwrap_or_default(),
        "bundles": { stamp: { "checked": now, "plugins": { "uk.co.thefoundry.OfxInvertExample": "is not an effect on one picture (a check)" } } }
    });
    std::fs::write(&memory, serde_json::to_vec_pretty(&written).unwrap()).unwrap();
    remember_refusals(Some(&memory), false);
    said.clear();
    let third = load_effects(&[place.join("third")], &mut said);
    remember_refusals(None, false);
    assert!(
        named(&third, "OFX Invert Example").is_none() && said.iter().any(|s| s.contains("(a check) (remembered)")),
        "a plug-in remembered as turned away was asked again: {said:?}"
    );
}

/// The OpenFX project's own test and example plug-ins (ofx-conformance):
/// each is taken and draws -- at its defaults and with every control moved
/// -- or is turned away cleanly; and the Support library's check of every
/// property set this host hands it finds nothing wrong but what the check
/// itself has wrong (listed below, each against the standard's headers).
#[test]
fn conformance() {
    let Some((places, tests)) = test_plugins() else { return };
    let mut fail = Vec::new();
    let mut said = Vec::new();
    let plugs = load_effects(&[&places.conformance], &mut said);
    let taken = [
        "Prop Tester",
        "Gain",
        "Choice Params (Support)",
        "Invert",
        "Field",
        "Noise",
        "Retimer",
        "Cross Fade",
        "Dot Generator",
        "Gamma",
        "GenericTest",
        "OFX Choice Param Example",
        "OFX Depth Converter Example",
        "OFX Rectangle Example",
    ];
    let turned_away = [
        "uk.co.thefoundry.CustomParamPlugin",
        "uk.co.thefoundry.BasicDrawSuitePlugin",
        "uk.co.thefoundry.BasicOverlayPlugin",
        "net.sf.openfx:PropertyTestPlugin",
    ];
    for name in taken {
        if named(&plugs, name).is_none() {
            fail.push(format!("conformance: {name} was not taken"));
        }
    }
    let said_all = said.join("\n");
    for id in turned_away {
        if !said_all.contains(&format!("{id} (")) {
            fail.push(format!("conformance: {id} was not turned away with a reason"));
        }
    }
    for e in &plugs {
        let defaults = e.initial_values();
        let mut moved = Vec::new();
        for c in e.controls.iter().filter(|c| c.has_values()) {
            match c.kind {
                ControlKind::Colour => moved.extend([0.25, 0.5, 0.75, 1.0]),
                ControlKind::Toggle => moved.push(if c.initial != 0.0 { 0.0 } else { 1.0 }),
                ControlKind::Choice => moved.push(c.maximum as f32),
                _ => moved.push((c.initial + c.step.max((c.maximum - c.minimum) / 7.0)).clamp(c.minimum, c.maximum) as f32),
            }
        }
        for pass in 0..2 {
            let values = if pass == 1 { &moved } else { &defaults };
            let what = if pass == 1 { "controls moved" } else { "defaults" };
            let instance = format!("conformance|{}", e.identifier);
            let mut eight = bytes(33, 17);
            if let Err(err) = render(e, &instance, &mut eight, f64::from(pass), 30.0, values, 1.0, &RenderOptions::default()) {
                fail.push(format!("conformance: {} did not draw on bytes ({what}): {err}", e.name));
            }
            let mut wide = floats(9, 5);
            if let Err(err) = render(e, &instance, &mut wide, f64::from(pass), 30.0, values, 0.5, &RenderOptions::default()) {
                fail.push(format!("conformance: {} did not draw on floats ({what}): {err}", e.name));
            }
        }
    }
    drop_instances(|i| !i.starts_with("conformance|"));
    fail.extend(check_other_frames(&plugs, "other frames"));
    fail.extend(check_contexts(&tests, &plugs, "contexts"));
    // Where the check is wrong, not the host: the thread safety default is
    // InstanceSafe in ofxImageEffect.h; a minimum interact size is two
    // doubles (it reads its own default as integers); instance data and the
    // field flag are checked after the plug-in itself has set them, and so
    // is Retimer's reading of other frames, which it sets as it describes
    // itself.
    let check_wrong = [
        "OfxImageEffectPluginRenderThreadSafety",
        "OfxParamPropInteractMinimumSize",
        "OfxPropInstanceData",
        "OfxImageEffectPluginPropFieldRenderTwiceAlways",
        "OfxImageEffectPropTemporalClipAccess",
    ];
    match std::fs::read(&places.support_log) {
        Err(_) => fail.push("conformance: the Support library wrote no log".into()),
        Ok(log) => {
            let mut wrong: Vec<String> = Vec::new();
            for line in String::from_utf8_lossy(&log).lines().map(str::trim) {
                if !line.starts_with("ERROR") && !line.starts_with("WARNING") {
                    continue;
                }
                if !check_wrong.iter().any(|k| line.contains(k)) && !wrong.iter().any(|w| w == line) {
                    wrong.push(line.to_string());
                }
            }
            fail.extend(wrong.into_iter().map(|line| format!("conformance: Support library says {line}")));
        }
    }
    finish(fail);
}

#[test]
fn region_reach_and_drawing_beyond() {
    let Some((_, tests)) = test_plugins() else { return };
    finish(check_reach(&tests, "reach"));
}

#[test]
fn controls_without_numbers_and_buttons() {
    let Some((_, tests)) = test_plugins() else { return };
    finish(check_controls(&tests, "controls"));
}

#[test]
fn a_second_picture() {
    let Some((_, tests)) = test_plugins() else { return };
    finish(check_inputs(&tests, "inputs"));
}

#[test]
fn a_retimer_and_what_plugins_say() {
    let Some((_, tests)) = test_plugins() else { return };
    finish(check_retime_and_messages(&tests, "retime"));
}

#[test]
fn a_plugin_that_draws_only_on_the_card() {
    let Some((_, tests)) = test_plugins() else { return };
    finish(check_card(&tests, "card"));
}

/// Not a plug-in at all.
#[test]
fn an_effect_never_loaded_does_not_run() {
    let mut nothing = EffectEntry::default();
    nothing.name = "Nothing".into();
    let mut image = bytes(2, 2);
    let kept = image.clone();
    let result = render(&nothing, "check|nothing", &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default());
    assert!(matches!(&result, Err(e) if !e.is_empty()) && image == kept, "an effect that was never loaded ran: {result:?}");
    let mut values = Vec::new();
    let mut texts = BTreeMap::new();
    assert!(press_button(&nothing, "check|nothing", "Go", 0.0, 30.0, &mut values, &mut texts, None, None).is_err());
    assert_eq!(region_reach(&nothing, "check|nothing", (10.0, 10.0), 0.0, 30.0, &[]), 0.0);
}
