//! The plug-in host process (checkOfxWorkerHazards, and the host's own
//! checks again through it): plug-ins run in a process of their own -- this
//! crate's wavy_ofx_worker, a program whose main is `worker_main` -- and
//! what they draw, say and ask for comes across. One that ends the process
//! while it is described is left out and the rest load; one that crashes,
//! ends the process or never returns as it renders is switched off --
//! quickly, and for good -- and the others carry on in a worker started
//! again.

mod common;

use std::path::Path;
use std::time::Instant;

use common::*;
use wavy_ofx::*;

#[test]
fn plugins_in_the_plugin_host() {
    let Some(places) = places() else { return };
    use_worker(true, Some(Path::new(env!("CARGO_BIN_EXE_wavy_ofx_worker"))));
    assert!(worker_in_use());
    let mut fail = Vec::new();

    // The host's own test plug-ins, and the OpenFX project's, through the
    // plug-in host.
    let mut problems = Vec::new();
    let tests = load_effects(&[&places.test], &mut problems);
    if !problems.is_empty() {
        fail.push(format!("problems loading: {}", problems.join("; ")));
    }
    if tests.is_empty() || !tests.iter().all(EffectEntry::in_worker) {
        fail.push(format!("the test plug-ins were not loaded in the plug-in host ({} of them)", tests.len()));
    }
    let conformance = load_effects(&[&places.conformance], &mut Vec::new());
    let Some(gain) = named(&tests, "OFX Gain Example") else { panic!("no Gain example to draw with: {problems:?}") };
    fail.extend(check_gain(gain, "worker"));
    fail.extend(check_other_frames(&conformance, "worker: other frames"));
    fail.extend(check_contexts(&tests, &conformance, "worker: contexts"));
    fail.extend(check_reach(&tests, "worker: reach"));
    fail.extend(check_controls(&tests, "worker: controls"));
    fail.extend(check_inputs(&tests, "worker: inputs"));
    fail.extend(check_retime_and_messages(&tests, "worker: retime"));
    fail.extend(check_card(&tests, "worker: card"));
    let invert = named(&tests, "OFX Invert Example").unwrap();
    for depth in [Depth::Byte, Depth::Short, Depth::Float] {
        let mut image = bytes(5, 3).to_depth(depth);
        let as_bytes = image.to_depth(Depth::Byte);
        match render(invert, "worker|invert", &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default()) {
            Err(e) => fail.push(format!("worker: Invert at {depth:?}: {e}")),
            Ok(()) => {
                let back = image.to_depth(Depth::Byte);
                let (Pixels::Byte(a), Pixels::Byte(b)) = (&as_bytes.pixels, &back.pixels) else { unreachable!() };
                if image.depth() != depth || !a.iter().zip(b).all(|(x, y)| *y == 255 - *x) {
                    fail.push(format!("worker: Invert at {depth:?} is not the source turned over"));
                }
            }
        }
    }
    let before = instance_count();
    render(invert, "worker|counted", &mut bytes(4, 4), 0.0, 30.0, &[], 1.0, &RenderOptions::default()).ok();
    if instance_count() != before + 1 {
        fail.push(format!("worker: copies counted {} after one more was made, {before} before", instance_count()));
    }
    drop_instances(|i| !i.starts_with("worker|"));
    if instance_count() != 0 {
        fail.push(format!("worker: {} copies kept after all were let go of", instance_count()));
    }
    // Gain draws the same at every frame, and has said so across.
    if varies_with_time(gain) {
        fail.push("worker: Gain is taken to change from frame to frame on its own".into());
    }

    // The ones that misbehave on purpose.
    set_worker_timeouts(4000, 30000);
    let mut said = Vec::new();
    let hazards = load_effects(&[&places.hazards], &mut said);
    if named(&hazards, "Hazard Load").is_some() {
        fail.push("hazards: the one that ends the process while loading was taken".into());
    }
    if !said.iter().any(|s| s.contains("hazard-load")) {
        fail.push(format!("hazards: no word of the one that stopped the host while loading: {}", said.join("; ")));
    }
    let gain_draws = |fail: &mut Vec<String>| {
        let mut image = floats(4, 3);
        match render(gain, "hazard|gain", &mut image, 0.0, 30.0, &[2.0, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()) {
            Err(e) => {
                fail.push(format!("hazards: Gain: {e}"));
                false
            }
            Ok(()) => scaled(&floats(4, 3), &image, [2.0; 4]),
        }
    };
    if !gain_draws(&mut fail) {
        fail.push("hazards: Gain did not draw before any hazard".into());
    }
    for name in ["Hazard Crash", "Hazard Terminate", "Hazard Hang"] {
        let Some(e) = named(&hazards, name) else {
            fail.push(format!("hazards: {name} was not loaded"));
            continue;
        };
        let clock = Instant::now();
        let mut image = bytes(8, 8);
        let before = image.clone();
        let instance = format!("hazard|{name}");
        match render(e, &instance, &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default()) {
            Ok(()) => fail.push(format!("hazards: {name} drew")),
            Err(err) if err.is_empty() => fail.push(format!("hazards: {name} failed without a word")),
            Err(err) => eprintln!("{name}: {err}"),
        }
        if image != before {
            fail.push(format!("hazards: {name} left the picture changed"));
        }
        if clock.elapsed().as_millis() > 20000 {
            fail.push(format!("hazards: {name} took {} ms to be given up on", clock.elapsed().as_millis()));
        }
        let clock = Instant::now();
        let again = render(e, &instance, &mut image, 1.0, 30.0, &[], 1.0, &RenderOptions::default());
        if again.is_ok() || clock.elapsed().as_millis() > 1000 {
            fail.push(format!("hazards: {name} was not switched off ({again:?})"));
        }
        if !gain_draws(&mut fail) {
            fail.push(format!("hazards: Gain did not draw after {name}"));
        }
    }
    // What happened is told: each start, and each stop and why.
    let log = worker_log();
    eprintln!("worker log:\n  {}", log.join("\n  "));
    for name in ["hazard.crash", "hazard.terminate", "hazard.hang"] {
        if !log.iter().any(|l| l.contains(&format!("switched off com.wavyflo.test.{name}"))) {
            fail.push(format!("hazards: the worker log does not say {name} was switched off"));
        }
    }
    if log.iter().filter(|l| l.starts_with("started the plug-in host")).count() < 4 {
        fail.push("hazards: the plug-in host was not started again after each hazard".into());
    }
    // And the rest still draw, from scratch, in the worker started again.
    fail.extend(check_controls(&tests, "after hazards: controls"));
    set_worker_timeouts(30000, 60000);
    unload_all();
    let mut image = floats(4, 3);
    if render(gain, "after|gain", &mut image, 0.0, 30.0, &[2.0, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()).is_ok() {
        fail.push("a plug-in drew after everything was unloaded".into());
    }
    finish(fail);
}

/// The plug-ins installed on this machine (Common Files\OFX\Plugins), loaded
/// in the plug-in host and described: a look at what a commercial suite
/// makes of this host. Not a check of anything: run it by name with
/// --ignored.
#[test]
#[ignore]
fn installed_plugins_describe_themselves() {
    if places().is_none() {
        return;
    }
    use_worker(true, Some(Path::new(env!("CARGO_BIN_EXE_wavy_ofx_worker"))));
    let folder = std::env::var("CommonProgramFiles").map(|c| Path::new(&c).join("OFX").join("Plugins")).unwrap_or_default();
    let clock = Instant::now();
    let mut said = Vec::new();
    let found = load_effects(&[&folder], &mut said);
    eprintln!("{} plug-ins taken from {} in {} ms", found.len(), folder.display(), clock.elapsed().as_millis());
    for e in &found {
        eprintln!(
            "  {} [{}] {} {}, {} controls, {} hidden, card {}",
            e.name,
            e.group,
            e.identifier,
            e.kind.as_str(),
            e.controls.len(),
            e.hidden.len(),
            e.card
        );
    }
    eprintln!("{} left out:", said.len());
    for s in said.iter().take(60) {
        eprintln!("  {s}");
    }
    eprintln!("host gaps: {:?}", host_gaps());
    eprintln!("worker log:\n  {}", worker_log().join("\n  "));
    // A few of them drawn, on a small picture.
    for e in found.iter().filter(|e| e.kind == EffectKind::Filter).take(5) {
        let mut image = floats(64, 36);
        let result = render(e, "installed", &mut image, 0.0, 30.0, &e.initial_values(), 1.0, &RenderOptions::default());
        eprintln!("  drew {}: {:?}", e.name, result.err());
    }
    unload_all();
}
