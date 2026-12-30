//! What the host's own checks share (ofx_checks.cpp): where the test
//! plug-ins are, pictures to give them, and the checks run both with the
//! plug-ins in this process and in the plug-in host process. Each check
//! gives back what it found wrong, as the C++ checks did.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use wavy_ofx::*;

/// Where the plug-ins built beside the C++ program are: the host's own
/// test plug-ins (ofx-test), the OpenFX project's examples and the Support
/// library's (ofx-conformance), and the ones that misbehave on purpose
/// (ofx-hazards). And a folder of this test run's own, which is also where
/// it works: a plug-in that writes a log beside itself writes it there.
pub struct Places {
    pub test: PathBuf,
    pub conformance: PathBuf,
    pub hazards: PathBuf,
    pub scratch: PathBuf,
    pub support_log: PathBuf,
}

/// The places, or none (and a word on why) when the plug-ins are not built
/// here: WAVY_OFX_TEST_BUILD names the build folder, build-msvc1444 beside
/// the source folder unless it says otherwise.
pub fn places() -> Option<&'static Places> {
    static PLACES: OnceLock<Option<Places>> = OnceLock::new();
    PLACES
        .get_or_init(|| {
            let build = std::env::var_os("WAVY_OFX_TEST_BUILD").map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("..").join("build-msvc1444")
            });
            let build = std::path::absolute(&build).unwrap_or(build);
            let test = build.join("ofx-test");
            if !test.join("invert.ofx.bundle").is_dir() {
                eprintln!("no test plug-ins at {}: OpenFX checks skipped", test.display());
                return None;
            }
            // What runs before this one left (plug-ins copied there stay
            // loaded, and so in place, until their process ends), let go of.
            if let Ok(old) = std::fs::read_dir(std::env::temp_dir()) {
                for dir in old.filter_map(Result::ok) {
                    if dir.file_name().to_string_lossy().starts_with("wavy_ofx_tests_") {
                        let _ = std::fs::remove_dir_all(dir.path());
                    }
                }
            }
            let scratch = std::env::temp_dir().join(format!("wavy_ofx_tests_{}", std::process::id()));
            std::fs::create_dir_all(&scratch).ok()?;
            // Where the Support library's plug-ins write what they find
            // wrong: named before anything is loaded, so that a plug-in host
            // process started by the first load has it too. A plug-in reads
            // it with the C runtime's getenv, whose copy of the environment
            // only the C runtime's own _putenv_s changes (qputenv used it).
            let support_log = scratch.join("support-log.txt");
            std::env::set_var("OFX_PLUGIN_LOGFILE", &support_log);
            put_env("OFX_PLUGIN_LOGFILE", &support_log.to_string_lossy());
            std::env::set_current_dir(&scratch).ok()?;
            Some(Places {
                test,
                conformance: build.join("ofx-conformance"),
                hazards: build.join("ofx-hazards"),
                scratch,
                support_log,
            })
        })
        .as_ref()
}

/// A variable set in the C runtime's copy of the environment as well as the
/// process's.
fn put_env(name: &str, value: &str) {
    #[cfg(windows)]
    {
        extern "C" {
            fn _putenv_s(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> std::ffi::c_int;
        }
        let (Ok(name), Ok(value)) = (std::ffi::CString::new(name), std::ffi::CString::new(value)) else { return };
        // SAFETY: two NUL-terminated strings, set before any thread reads
        // the environment.
        unsafe {
            _putenv_s(name.as_ptr(), value.as_ptr());
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (name, value);
    }
}

pub fn named<'a>(all: &'a [EffectEntry], name: &str) -> Option<&'a EffectEntry> {
    all.iter().find(|e| e.name == name)
}

/// Every byte its own: (y * 61 + x * 7 + 3) % 256, x counting bytes.
pub fn bytes(w: usize, h: usize) -> Picture {
    let mut p = Picture::new(w, h, Depth::Byte);
    if let Pixels::Byte(v) = &mut p.pixels {
        for y in 0..h {
            for x in 0..w * 4 {
                v[y * w * 4 + x] = ((y * 61 + x * 7 + 3) % 256) as u8;
            }
        }
    }
    p
}

/// Floats that differ across and down, the top row opaque.
pub fn floats(w: usize, h: usize) -> Picture {
    let mut p = Picture::new(w, h, Depth::Float);
    for y in 0..h {
        for x in 0..w {
            p.set(x, y, [0.1 + 0.05 * x as f32, 0.2 + 0.1 * y as f32, 0.3, if y == 0 { 1.0 } else { 0.5 }]);
        }
    }
    p
}

/// A picture of one opaque grey.
pub fn grey(w: usize, h: usize, level: i32) -> Picture {
    let v = level.clamp(0, 255) as f32 / 255.0;
    Picture::filled(w, h, Depth::Byte, [v, v, v, 1.0])
}

/// One channel of one pixel, as a byte.
pub fn byte_at(p: &Picture, x: usize, y: usize, k: usize) -> i32 {
    let b = p.to_depth(Depth::Byte);
    match &b.pixels {
        Pixels::Byte(v) => i32::from(v[(y * b.width + x) * 4 + k]),
        _ => -1,
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

/// Every pixel of `after` is `scale` (r, g, b, a) times the one in `before`.
pub fn scaled(before: &Picture, after: &Picture, scale: [f32; 4]) -> bool {
    match (&before.pixels, &after.pixels) {
        (Pixels::Float(a), Pixels::Float(b)) if a.len() == b.len() => {
            a.iter().zip(b).enumerate().all(|(k, (x, y))| near(*y, *x * scale[k % 4]))
        }
        _ => false,
    }
}

/// Every pixel of a picture grey at `level` (within one).
pub fn is_grey(p: &Picture, level: i32) -> bool {
    let b = p.to_depth(Depth::Byte);
    let Pixels::Byte(v) = &b.pixels else { return false };
    v.chunks(4).all(|px| px[..3].iter().all(|&c| (i32::from(c) - level).abs() <= 1))
}

/// The controls' values at what they start at, colours as four.
pub fn defaults(e: &EffectEntry) -> Vec<f32> {
    e.initial_values()
}

pub fn finish(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Retimer, from the OpenFX project, reads its source at other times: at
/// Speed 0.5 frame 10 is the source's frame 5, at 0.25 half of frame 2 and
/// half of 3. Each frame it is given is a grey of its own, ten levels a
/// frame; without frames to read it is given the one being drawn
/// (checkOtherFrames).
pub fn check_other_frames(plugs: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let Some(retimer) = named(plugs, "Retimer") else {
        return vec![format!("{place}: Retimer was not taken")];
    };
    if !retimer.other_frames {
        fail.push(format!("{place}: Retimer did not say it reads other frames"));
    }
    let asked: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    let at = |t: f64| {
        asked.lock().unwrap().push(t);
        Some(grey(16, 8, (10.0 * t + 5.0) as i32))
    };
    let frames = OtherTimes { at: Some(&at), first: 0.0, last: 20.0, ..Default::default() };
    let mut values = Vec::new();
    let mut speed = None;
    for c in retimer.controls.iter().filter(|c| c.has_values()) {
        if c.id == "Speed" {
            speed = Some(values.len());
        }
        if c.kind == ControlKind::Colour {
            values.extend([1.0; 4]);
        } else {
            values.push(c.initial as f32);
        }
    }
    let Some(speed) = speed else {
        fail.push(format!("{place}: Retimer has no Speed control"));
        return fail;
    };
    let instance = format!("{place}|retimer");
    for (s, level) in [(0.5f32, 55), (0.25, 30)] {
        values[speed] = s;
        let mut image = grey(16, 8, 105);
        asked.lock().unwrap().clear();
        let options = RenderOptions { times: Some(&frames), ..Default::default() };
        match render(retimer, &instance, &mut image, 10.0, 30.0, &values, 1.0, &options) {
            Err(e) => fail.push(format!("{place}: Retimer at speed {s} did not draw: {e}")),
            Ok(()) if !is_grey(&image, level) => fail.push(format!(
                "{place}: Retimer at speed {s} drew {}, not frame {} (asked for {:?})",
                byte_at(&image, 0, 0, 0),
                f64::from(level - 5) / 10.0,
                asked.lock().unwrap()
            )),
            Ok(()) => {}
        }
    }
    // Speed animated, rising from 0 at frame 0 by .1 a frame: summed to
    // frame 10 it is 5, so frame 10 is the source's frame 5.
    {
        let others = values.clone();
        let rising_values = move |when: &[f64]| -> Vec<Vec<f32>> {
            when.iter()
                .map(|&t| {
                    let mut v = others.clone();
                    v[speed] = (0.1 * t) as f32;
                    v
                })
                .collect()
        };
        let mut keys = vec![Vec::new(); retimer.controls.iter().filter(|c| c.has_values()).count()];
        keys[speed] = vec![0.0, 10.0];
        let rising = OtherTimes { at: Some(&at), values: Some(&rising_values), keys, first: 0.0, last: 20.0 };
        values[speed] = 1.0; // .1 * 10, as it is at frame 10
        let mut image = grey(16, 8, 105);
        let options = RenderOptions { times: Some(&rising), ..Default::default() };
        match render(retimer, &instance, &mut image, 10.0, 30.0, &values, 1.0, &options) {
            Err(e) => fail.push(format!("{place}: Retimer with Speed animated did not draw: {e}")),
            Ok(()) if !is_grey(&image, 55) => {
                fail.push(format!("{place}: Retimer with Speed animated drew {}, not frame 5", byte_at(&image, 0, 0, 0)))
            }
            Ok(()) => {}
        }
    }
    values[speed] = 0.5;
    let mut alone = grey(16, 8, 105);
    let drawn = render(retimer, &instance, &mut alone, 10.0, 30.0, &values, 1.0, &RenderOptions::default());
    if drawn.is_err() || !is_grey(&alone, 105) {
        fail.push(format!("{place}: Retimer without other frames did not keep to the one it was given: {drawn:?}"));
    }
    drop_instances(|i| i != instance);
    fail
}

/// The contexts other than a filter. A generator's picture takes the
/// layer's place: the test generator fills it with an opaque grey of Level.
/// Cross Fade, from the OpenFX project, is a transition: leaving, the layer
/// fades to nothing as Transition goes from 0 to 1; arriving, it fades in
/// from nothing (checkContexts).
pub fn check_contexts(tests: &[EffectEntry], conformance: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let level = |p: &Picture, k: usize| byte_at(p, p.width / 2, p.height / 2, k);
    let even = |p: &Picture| {
        let b = p.to_depth(Depth::Byte);
        let Pixels::Byte(v) = &b.pixels else { return false };
        let corner = [v[0], v[1], v[2], v[3]];
        v.chunks(4).all(|px| (0..4).all(|k| (i32::from(px[k]) - i32::from(corner[k])).abs() <= 1))
    };
    match named(tests, "Wavy-Flo Test Generator") {
        None => fail.push(format!("{place}: the test generator was not taken")),
        Some(generator) => {
            let instance = format!("{place}|generator");
            if generator.kind != EffectKind::Generator {
                fail.push(format!("{place}: the test generator was taken as a {}", generator.kind.as_str()));
            }
            if generator.controls.len() != 1 || generator.controls[0].id != "Level" {
                fail.push(format!("{place}: the test generator's Level is not its one control"));
            }
            let mut image = bytes(21, 9);
            match render(generator, &instance, &mut image, 0.0, 30.0, &[0.25], 1.0, &RenderOptions::default()) {
                Err(e) => fail.push(format!("{place}: the test generator did not draw: {e}")),
                Ok(()) => {
                    if image.width != 21
                        || image.height != 9
                        || !even(&image)
                        || (level(&image, 0) - 64).abs() > 1
                        || (level(&image, 1) - 64).abs() > 1
                        || level(&image, 2) != 0
                        || level(&image, 3) != 255
                    {
                        fail.push(format!(
                            "{place}: the test generator drew {},{},{}/{} where an even 64,64,0/255 was due",
                            level(&image, 0),
                            level(&image, 1),
                            level(&image, 2),
                            level(&image, 3)
                        ));
                    }
                }
            }
            // Level animated, from 0 at frame 0 to 1 at frame 100 with a key
            // between: at frame 10 the plug-in reads .1 there, .09 a frame
            // earlier, and three keys.
            let animated_values =
                |when: &[f64]| -> Vec<Vec<f32>> { when.iter().map(|&t| vec![(t / 100.0).clamp(0.0, 1.0) as f32]).collect() };
            let times =
                OtherTimes { values: Some(&animated_values), keys: vec![vec![0.0, 50.0, 100.0]], first: 0.0, last: 100.0, ..Default::default() };
            let mut animated = bytes(21, 9);
            let options = RenderOptions { times: Some(&times), ..Default::default() };
            match render(generator, &instance, &mut animated, 10.0, 30.0, &[0.1], 1.0, &options) {
                Err(e) => fail.push(format!("{place}: the test generator did not draw when animated: {e}")),
                Ok(()) => {
                    if (level(&animated, 0) - 26).abs() > 1 || (level(&animated, 1) - 23).abs() > 1 || level(&animated, 2) != 30 {
                        fail.push(format!(
                            "{place}: animated, the test generator drew {},{},{} where 26,23,30 was due (its value now, a frame before, and ten for each key)",
                            level(&animated, 0),
                            level(&animated, 1),
                            level(&animated, 2)
                        ));
                    }
                }
            }
            // Asked for a draft -- a preview that is playing -- it says it was.
            let mut draft = bytes(21, 9);
            let options = RenderOptions { draft: true, ..Default::default() };
            match render(generator, &instance, &mut draft, 10.0, 30.0, &[0.1], 1.0, &options) {
                Err(e) => fail.push(format!("{place}: the test generator did not draw a draft: {e}")),
                Ok(()) if level(&draft, 2) != 200 => {
                    fail.push(format!("{place}: the test generator was not asked for a draft (blue {}, 200 due)", level(&draft, 2)))
                }
                Ok(()) => {}
            }
        }
    }
    let Some(fade) = named(conformance, "Cross Fade") else {
        fail.push(format!("{place}: Cross Fade was not taken"));
        return fail;
    };
    if fade.kind != EffectKind::Transition {
        fail.push(format!("{place}: Cross Fade was taken as a {}", fade.kind.as_str()));
    }
    if fade.controls.len() < 2 || fade.controls[0].id != "Transition" || fade.controls[1].kind != ControlKind::Choice {
        fail.push(format!("{place}: Cross Fade's controls are not Transition and the layer's direction"));
        return fail;
    }
    let mut values = defaults(fade);
    let instance = format!("{place}|fade");
    for (transition, direction, expected, what) in [
        (0.0f32, 0.0f32, 200, "leaving, at the start"),
        (0.25, 0.0, 150, "leaving, a quarter of the way"),
        (1.0, 0.0, 0, "leaving, at the end"),
        (0.25, 1.0, 50, "arriving, a quarter of the way"),
        (1.0, 1.0, 200, "arriving, at the end"),
        (0.0, 1.0, 0, "arriving, at the start"),
    ] {
        values[0] = transition;
        values[1] = direction;
        // 200 in every channel, premultiplied.
        let v = 200.0 / 255.0;
        let mut image = Picture::filled(12, 6, Depth::Byte, [v, v, v, v]);
        match render(fade, &instance, &mut image, 0.0, 30.0, &values, 1.0, &RenderOptions::default()) {
            Err(e) => fail.push(format!("{place}: Cross Fade {what} did not draw: {e}")),
            Ok(()) => {
                if !even(&image) || (level(&image, 0) - expected).abs() > 2 || (level(&image, 3) - expected).abs() > 2 {
                    fail.push(format!(
                        "{place}: Cross Fade {what} gave {}/{}, not {expected}",
                        level(&image, 0),
                        level(&image, 3)
                    ));
                }
            }
        }
    }
    let prefix = format!("{place}|");
    drop_instances(|i| !i.starts_with(&prefix));
    fail
}

/// A plug-in that draws beyond the layer: Spill says, as its region of
/// definition, that it reaches Spill units past the picture on every side,
/// and draws a grey band there. Given room around the layer's picture --
/// below it more than above, so which way up the room is counts -- the band
/// lands in it, in the right place (checkReach).
pub fn check_reach(tests: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let Some(spill) = named(tests, "Wavy-Flo Test Spill") else {
        return vec![format!("{place}: the test Spill was not taken")];
    };
    let instance = format!("{place}|spill");
    let ten = region_reach(spill, &instance, (20.0, 10.0), 0.0, 30.0, &[10.0]);
    let more = region_reach(spill, &instance, (20.0, 10.0), 0.0, 30.0, &[25.0]);
    if (ten - 10.0).abs() > 1e-6 || (more - 25.0).abs() > 1e-6 {
        fail.push(format!("{place}: Spill said it reaches {ten} and {more}, not 10 and 25"));
    }
    // A 50 x 40 image with the layer's picture, 20 x 10 and white, 15 from
    // the left and 12 from the top: the band is 5 to 45 across, 2 to 32 down.
    let mut image = Picture::new(50, 40, Depth::Byte);
    let content = Rect { x: 15, y: 12, width: 20, height: 10 };
    for y in 12..22 {
        for x in 15..35 {
            image.set(x, y, [1.0; 4]);
        }
    }
    let options = RenderOptions { content: Some(content), ..Default::default() };
    if let Err(e) = render(spill, &instance, &mut image, 0.0, 30.0, &[10.0], 1.0, &options) {
        fail.push(format!("{place}: Spill did not draw: {e}"));
        return fail;
    }
    for (x, y, red, alpha, what) in [
        (20, 15, 255, 255, "the picture itself"),
        (10, 15, 128, 255, "the band to its left"),
        (6, 3, 128, 255, "the band's top left corner"),
        (44, 31, 128, 255, "the band's bottom right corner"),
        (20, 1, 0, 0, "above the band"),
        (20, 33, 0, 0, "below the band"),
        (2, 20, 0, 0, "left of the band"),
    ] {
        let (r, a) = (byte_at(&image, x, y, 0), byte_at(&image, x, y, 3));
        if (r - red).abs() > 2 || (a - alpha).abs() > 2 {
            fail.push(format!("{place}: Spill drew {r}/{a} at {x},{y}, {what}, where {red}/{alpha} was due"));
        }
    }
    drop_instances(|i| i != instance);
    fail
}

/// The controls that hold no number: the test Controls plug-in's button and
/// words to read come first, as made, then its group folding its number --
/// made before the group -- and its text; text typed reaches the plug-in;
/// and its Measure button, pressed with a picture, comes back with what it
/// measured written into its controls (checkControls).
pub fn check_controls(tests: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let Some(controls) = named(tests, "Wavy-Flo Test Controls") else {
        return vec![format!("{place}: the test Controls plug-in was not taken")];
    };
    let kind_name = |k: ControlKind| match k {
        ControlKind::Number => "number",
        ControlKind::Toggle => "toggle",
        ControlKind::Choice => "choice",
        ControlKind::Colour => "colour",
        ControlKind::Text => "text",
        ControlKind::Button => "button",
        ControlKind::GroupBegin => "group",
        ControlKind::GroupEnd => "end",
        ControlKind::Input => "input",
    };
    let seen: Vec<String> = controls.controls.iter().map(|c| format!("{} {}", kind_name(c.kind), c.id)).collect();
    let expected = [
        "button Measure",
        "text Note",
        "group Look",
        "number Amount",
        "text Caption",
        "end Look",
        "number Centre/x",
        "number Centre/y",
        "button EditLook",
    ];
    if seen != expected {
        fail.push(format!("{place}: the Controls plug-in's controls came out as {}", seen.join(", ")));
    }
    for c in &controls.controls {
        if c.id == "Note" && (c.text_mode != TextMode::Label || !c.text.starts_with("Press Measure")) {
            fail.push(format!("{place}: the Controls plug-in's note is not words to read: {}", c.text));
        }
        if c.id.starts_with("Centre/") && (c.point != "Centre" || c.axis != if c.id.ends_with('x') { 0 } else { 1 } || !c.normalised) {
            fail.push(format!("{place}: the Controls plug-in's Centre is not a point with a handle: {}", c.id));
        }
    }
    let instance = format!("{place}|controls");
    let black = || Picture::filled(8, 4, Depth::Byte, [0.0, 0.0, 0.0, 1.0]);
    // Its own caption, "hi": twenty levels of green. Typed, "abcd": forty.
    let mut image = black();
    let drawn = render(controls, &instance, &mut image, 0.0, 30.0, &[0.25], 1.0, &RenderOptions::default());
    if drawn.is_err() || byte_at(&image, 0, 0, 1) != 20 || (byte_at(&image, 0, 0, 0) - 64).abs() > 1 {
        fail.push(format!(
            "{place}: the Controls plug-in drew {},{} at its defaults, not 64,20 ({drawn:?})",
            byte_at(&image, 0, 0, 0),
            byte_at(&image, 0, 0, 1)
        ));
    }
    let typed = RenderOptions { texts: BTreeMap::from([("Caption".to_string(), "abcd".to_string())]), ..Default::default() };
    let mut image = black();
    let drawn = render(controls, &instance, &mut image, 0.0, 30.0, &[0.25], 1.0, &typed);
    if drawn.is_err() || byte_at(&image, 0, 0, 1) != 40 {
        fail.push(format!(
            "{place}: the Controls plug-in did not read the text typed (green {}, 40 due) {drawn:?}",
            byte_at(&image, 0, 0, 1)
        ));
    }
    // Measure on a picture whose red is half way up.
    let picture = Picture::filled(16, 8, Depth::Byte, [128.0 / 255.0, 30.0 / 255.0, 200.0 / 255.0, 1.0]);
    let mut values = vec![0.25f32];
    let mut texts = BTreeMap::from([("Caption".to_string(), "abcd".to_string())]);
    match press_button(controls, &instance, "Measure", 0.0, 30.0, &mut values, &mut texts, Some(&picture), None) {
        Err(e) => fail.push(format!("{place}: the Controls plug-in's Measure could not be pressed: {e}")),
        Ok(()) => {
            if values.len() != 1 || (values[0] - 128.0 / 255.0).abs() > 0.01 || texts.get("Caption").map(String::as_str) != Some("measured") {
                fail.push(format!(
                    "{place}: Measure came back with Amount {:?} and Caption {:?}, not {} and \"measured\"",
                    values,
                    texts.get("Caption"),
                    128.0 / 255.0
                ));
            }
        }
    }
    // A picture as large as an Edit Look is given (2560 wide) reaches the
    // button at once.
    let large = Picture::filled(2560, 1440, Depth::Byte, [128.0 / 255.0, 30.0 / 255.0, 200.0 / 255.0, 1.0]);
    let mut large_values = vec![0.25f32];
    let mut large_texts = BTreeMap::from([("Caption".to_string(), "abcd".to_string())]);
    let pressing = Instant::now();
    let pressed = press_button(controls, &instance, "Measure", 0.0, 30.0, &mut large_values, &mut large_texts, Some(&large), None);
    let press_ms = pressing.elapsed().as_millis();
    if pressed.is_err() || (large_values.first().copied().unwrap_or(0.0) - 128.0 / 255.0).abs() > 0.01 || press_ms > 1000 {
        fail.push(format!(
            "{place}: Measure on a 2560 x 1440 picture took {press_ms} ms (1000 at most) and read red {:?} ({pressed:?})",
            large_values.first().map(|v| v * 255.0)
        ));
    }
    // Edit Look, as a look suite's own button: what it made has no control,
    // so it is kept (EffectEntry::hidden) and comes back from the press;
    // handed to a copy of the effect made afresh (the project opened again)
    // it draws the look; handed back at its default (the look undone), it is
    // gone again.
    let kept_due = BTreeMap::from([("LookData".to_string(), String::new()), ("LookVersion".to_string(), "0".to_string())]);
    if controls.hidden != kept_due {
        fail.push(format!("{place}: what the Controls plug-in keeps without a control came out as {:?}", controls.hidden));
    }
    let mut look_values = vec![0.25f32];
    let mut look = controls.hidden.clone();
    match press_button(controls, &instance, "EditLook", 0.0, 30.0, &mut look_values, &mut look, Some(&picture), None) {
        Err(e) => fail.push(format!("{place}: the Controls plug-in's Edit Look could not be pressed: {e}")),
        Ok(()) => {
            if look.get("LookData").map(String::as_str) != Some("warm") || look.get("LookVersion").map(String::as_str) != Some("1") {
                fail.push(format!("{place}: Edit Look came back with the look {look:?}, not \"warm\", 1"));
            }
        }
    }
    let reopened_instance = format!("{place}|look reopened");
    let reopened = RenderOptions { texts: look.clone(), ..Default::default() };
    let mut image = black();
    let drawn = render(controls, &reopened_instance, &mut image, 0.0, 30.0, &[0.25], 1.0, &reopened);
    if drawn.is_err() || byte_at(&image, 0, 0, 2) != 100 {
        fail.push(format!(
            "{place}: the look kept with the layer was not drawn by a new copy of the effect (blue {}, 100 due) {drawn:?}",
            byte_at(&image, 0, 0, 2)
        ));
    }
    let undone = RenderOptions { texts: controls.hidden.clone(), ..Default::default() };
    let mut image = black();
    let drawn = render(controls, &reopened_instance, &mut image, 0.0, 30.0, &[0.25], 1.0, &undone);
    if drawn.is_err() || byte_at(&image, 0, 0, 2) != 0 {
        fail.push(format!(
            "{place}: the look handed back at its default was still drawn (blue {}, 0 due) {drawn:?}",
            byte_at(&image, 0, 0, 2)
        ));
    }
    drop_instances(|i| i != reopened_instance);
    let mut unchanged = vec![0.25f32];
    let mut none = BTreeMap::new();
    match press_button(controls, &instance, "No Such Button", 0.0, 30.0, &mut unchanged, &mut none, Some(&picture), None) {
        Ok(()) => fail.push(format!("{place}: a button the plug-in does not have was pressed without a word")),
        Err(e) if e.is_empty() => fail.push(format!("{place}: a button the plug-in does not have failed without a word")),
        Err(_) => {}
    }
    drop_instances(|i| i != instance);
    fail
}

/// A second picture: the test Matte plug-in needs one, Matte, and keeps the
/// layer only where its alpha is. Taken all the same, with Matte as an
/// input; given a matte, half of it opaque, half of the layer goes; given
/// none, the layer comes through as it is (checkInputs).
pub fn check_inputs(tests: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let Some(matte) = named(tests, "Wavy-Flo Test Matte") else {
        return vec![format!("{place}: the test Matte plug-in, which needs a second picture, was not taken")];
    };
    let input = matte.controls.iter().rfind(|c| c.kind == ControlKind::Input);
    if !input.is_some_and(|c| c.id == "Matte" && !c.optional && c.mask) {
        return vec![format!("{place}: the Matte plug-in's Matte is not a needed mask input")];
    }
    let instance = format!("{place}|matte");
    let layer = Picture::filled(8, 4, Depth::Byte, [1.0; 4]);
    let mut half = Picture::new(8, 4, Depth::Byte);
    for y in 0..4 {
        for x in 0..4 {
            half.set(x, y, [0.0, 0.0, 0.0, 1.0]);
        }
    }
    let mut image = layer.clone();
    let options = RenderOptions { inputs: BTreeMap::from([("Matte".to_string(), &half)]), ..Default::default() };
    match render(matte, &instance, &mut image, 0.0, 30.0, &[], 1.0, &options) {
        Err(e) => fail.push(format!("{place}: the Matte plug-in did not draw with a matte: {e}")),
        Ok(()) => {
            if byte_at(&image, 1, 1, 3) != 255 || byte_at(&image, 1, 1, 0) != 255 || byte_at(&image, 6, 2, 3) != 0 {
                fail.push(format!(
                    "{place}: with half a matte the layer is {}/{} on the left and {} alpha on the right, not white and gone",
                    byte_at(&image, 1, 1, 0),
                    byte_at(&image, 1, 1, 3),
                    byte_at(&image, 6, 2, 3)
                ));
            }
        }
    }
    let mut image = layer.clone();
    let drawn = render(matte, &instance, &mut image, 0.0, 30.0, &[], 1.0, &RenderOptions::default());
    if drawn.is_err() || byte_at(&image, 6, 2, 3) != 255 {
        fail.push(format!("{place}: without a matte the Matte plug-in did not leave the layer as it was: {drawn:?}"));
    }
    drop_instances(|i| i != instance);
    fail
}

/// A retimer, and what plug-ins say: the test Retime plug-in is taken as a
/// retimer with Time Offset as its control -- at frame 10, an offset of -5
/// shows frame 5 -- and says so in passing; while its source time is before
/// the layer starts it keeps an error up, taken back when it is not. Its
/// Analyse button is heard going a quarter at a time, and stops when told
/// (checkRetimeAndMessages).
pub fn check_retime_and_messages(tests: &[EffectEntry], place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let Some(retime) = named(tests, "Wavy-Flo Test Retime") else {
        return vec![format!("{place}: the test Retime plug-in, a retimer only, was not taken")];
    };
    if retime.kind != EffectKind::Retimer || retime.controls.first().map(|c| c.id.as_str()) != Some("WavyFlo.TimeOffset") {
        return vec![format!("{place}: the Retime plug-in was taken as a {} without its Time Offset", retime.kind.as_str())];
    }
    let at = |t: f64| Some(grey(12, 6, (10.0 * t + 5.0) as i32));
    let frames = OtherTimes { at: Some(&at), first: 0.0, last: 20.0, ..Default::default() };
    let options = RenderOptions { times: Some(&frames), ..Default::default() };
    let instance = format!("{place}|retime");
    take_notices();
    let mut image = grey(12, 6, 105);
    let drawn = render(retime, &instance, &mut image, 10.0, 30.0, &[-5.0], 1.0, &options);
    if drawn.is_err() || (byte_at(&image, 3, 3, 0) - 55).abs() > 1 {
        fail.push(format!(
            "{place}: Retime with an offset of -5 at frame 10 drew {}, not frame 5 ({drawn:?})",
            byte_at(&image, 3, 3, 0)
        ));
    }
    let heard = take_notices();
    if !heard.iter().any(|n| n == "Wavy-Flo Test Retime: showing frame 5") {
        fail.push(format!("{place}: what Retime said in passing was not heard: {}", heard.join(" | ")));
    }
    let kept = effect_message(retime, &instance);
    if !kept.is_empty() {
        fail.push(format!("{place}: Retime keeps saying something with nothing wrong: {kept}"));
    }
    let mut image = grey(12, 6, 105);
    let _ = render(retime, &instance, &mut image, 10.0, 30.0, &[-15.0], 1.0, &options);
    let kept = effect_message(retime, &instance);
    if kept != "error: Source time -5 is before the layer starts" {
        fail.push(format!("{place}: Retime before the layer starts kept up \"{kept}\", not its error"));
    }
    let mut image = grey(12, 6, 105);
    let _ = render(retime, &instance, &mut image, 10.0, 30.0, &[0.0], 1.0, &options);
    let kept = effect_message(retime, &instance);
    if !kept.is_empty() {
        fail.push(format!("{place}: Retime's error stayed up after it took it back: {kept}"));
    }
    take_notices();
    // Its button: heard going, and stopped half way.
    let steps: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    let hear = |label: &str, fraction: f64| {
        if label == "Analysing the layer" {
            steps.lock().unwrap().push(fraction);
        }
        true
    };
    let mut values = vec![0.0f32];
    let mut texts = BTreeMap::new();
    let picture = grey(12, 6, 10);
    let pressed = press_button(retime, &instance, "Analyse", 10.0, 30.0, &mut values, &mut texts, Some(&picture), Some(&hear));
    let heard_steps = steps.lock().unwrap().clone();
    if pressed.is_err() || heard_steps != [0.0, 0.25, 0.5, 0.75, 1.0, 1.0] {
        fail.push(format!("{place}: Analyse was heard going {heard_steps:?}, not 0, .25, .5, .75, 1, 1 ({pressed:?})"));
    }
    let stop = |_: &str, fraction: f64| fraction < 0.5;
    match press_button(retime, &instance, "Analyse", 10.0, 30.0, &mut values, &mut texts, Some(&picture), Some(&stop)) {
        Err(e) if e.contains("Analysis stopped at step 2") => {}
        other => fail.push(format!("{place}: Analyse told to stop half way did not stop there: {other:?}")),
    }
    take_notices();
    drop_instances(|i| i != instance);
    fail
}

/// The test Card plug-in draws only through OpenGL, which this host does
/// not offer: it is taken, and a render says why it cannot draw
/// (checkCard, on a machine that gave no OpenGL).
pub fn check_card(tests: &[EffectEntry], place: &str) -> Vec<String> {
    let Some(card) = named(tests, "Wavy-Flo Test Card") else {
        return vec![format!("{place}: the test Card plug-in, which draws only on the card, was not taken")];
    };
    let mut fail = Vec::new();
    if card.card != 2 {
        fail.push(format!("{place}: the Card plug-in says it draws on the card as {}, not 2 (only there)", card.card));
    }
    let mut image = Picture::filled(16, 8, Depth::Byte, [200.0 / 255.0, 40.0 / 255.0, 0.0, 1.0]);
    let before = image.clone();
    let instance = format!("{place}|card");
    match render(card, &instance, &mut image, 0.0, 30.0, &[0.5], 1.0, &RenderOptions::default()) {
        Ok(()) => fail.push(format!("{place}: the Card plug-in drew with no OpenGL to draw with")),
        Err(e) if !e.contains("gave it no OpenGL") => fail.push(format!("{place}: the Card plug-in failed with {e}")),
        Err(_) if image != before => fail.push(format!("{place}: the Card plug-in's failed render changed the picture")),
        Err(_) => {}
    }
    drop_instances(|i| i != instance);
    fail
}

/// Gain, from the OpenFX examples, on floats -- its own depth: all four
/// channels, then red held back by its own scale, then -- every scale 1 --
/// left alone without drawing; and at half size.
pub fn check_gain(gain: &EffectEntry, place: &str) -> Vec<String> {
    let mut fail = Vec::new();
    let before = floats(4, 3);
    let instance = format!("{place}|gain");
    let mut image = before.clone();
    match render(gain, &instance, &mut image, 0.0, 30.0, &[2.0, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()) {
        Err(e) => fail.push(format!("{place}: Gain did not run: {e}")),
        Ok(()) if !scaled(&before, &image, [2.0; 4]) => fail.push(format!("{place}: Gain 2 did not double every channel")),
        Ok(()) => {}
    }
    let mut image = before.clone();
    match render(gain, &instance, &mut image, 1.0, 30.0, &[2.0, 1.0, 0.5, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()) {
        Err(e) => fail.push(format!("{place}: Gain did not run per channel: {e}")),
        Ok(()) if !scaled(&before, &image, [1.0, 2.0, 2.0, 2.0]) => fail.push(format!("{place}: Gain's own red scale was not used")),
        Ok(()) => {}
    }
    let mut image = before.clone();
    match render(gain, &instance, &mut image, 2.0, 30.0, &[1.0, 0.0, 1.0, 1.0, 1.0, 1.0], 1.0, &RenderOptions::default()) {
        Err(e) => fail.push(format!("{place}: Gain at 1 failed: {e}")),
        Ok(()) if !scaled(&before, &image, [1.0; 4]) => fail.push(format!("{place}: Gain at 1 changed the picture")),
        Ok(()) => {}
    }
    // At half size: still the same change.
    let mut image = before.clone();
    match render(gain, &instance, &mut image, 3.0, 30.0, &[0.5, 0.0, 1.0, 1.0, 1.0, 1.0], 0.5, &RenderOptions::default()) {
        Err(e) => fail.push(format!("{place}: Gain at half size failed: {e}")),
        Ok(()) if !scaled(&before, &image, [0.5; 4]) => fail.push(format!("{place}: Gain at half size changed something else")),
        Ok(()) => {}
    }
    drop_instances(|i| i != instance);
    fail
}
