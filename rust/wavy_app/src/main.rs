//! Wavy-Flo all in Rust (ALL-RUST.md): the program. While the Qt program is
//! still Wavy-Flo.exe this one is built as Wavy-Flo-RS.exe; a project given
//! on the command line is opened.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[global_allocator]
static MEMORY: wavy_sdk::memory::Kept = wavy_sdk::memory::Kept;

/// On an iPad and on Android the window and the system's dialogs are the program's own, by
/// the names they have elsewhere.
#[cfg(any(target_os = "ios", target_os = "android"))]
extern crate wavy_window as eframe;
#[cfg(any(target_os = "ios", target_os = "android"))]
extern crate wavy_window as rfd;

#[cfg(all(any(target_os = "ios", target_os = "android"), not(feature = "built_in")))]
compile_error!("the effects have to be in this program itself: build it with --features built_in");

mod app;
mod autosave;
mod each;
#[cfg(feature = "built_in")]
mod inside;
mod crash;
mod cursors;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod beats;
#[cfg(windows)]
mod boxes;
mod clipboard;
mod bitplanes;
mod carry;
mod character;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod desktop;
mod dialogs;
mod edit;
mod effecteditor;
mod effects;
#[cfg(test)]
mod catalog;
#[cfg(test)]
mod effect_tests;
mod effectsetting;
mod essential;
mod exprcontrols;
mod filetools;
mod history;
mod import;
mod motionpath;
mod ofxhost;
mod owndefaults;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod musicops;
mod pathcmds;
mod followthrough;
mod pen;
mod presets;
mod physics;
mod chart;
mod sequences;
mod settingrows;
mod proxies;
mod findcuts;
mod finding;
mod gallery;
mod pasteother;
mod bake;
mod brush;
mod tracemasks;
mod record;
mod posepad;
mod depthpass;
mod trackpanel;
mod viewmarks;
mod markers;
mod sideview;
mod viewermenu;
mod rowpicks;
mod warp;
mod workspaces;
mod variations;
mod svgshapes;
#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod dialogchecks;
mod trace;
mod propmenu;
mod preview;
mod lightpanel;
mod projectcmds;
mod projtools;
mod projectpanel;
mod scripts;
mod scrub;
mod snapshots;
mod soundcmds;
mod params;
mod properties;
mod audiocmds;
mod sway;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod export;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod footage;
#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
#[path = "footage_none.rs"]
mod footage;
mod fontpick;
mod layermenu;
mod layerops;
mod layertools;
mod cameracmds;
mod camerasolve;
mod facecmds;
mod reachcmds;
mod maskcmds;
mod modelcmds;
mod featherpt;
mod furigana;
mod subjectcmds;
mod surfacecmds;
mod maskbox;
mod maskedit;
mod pathedit;
mod mainsettings;
mod shapecmds;
mod shapemods;
mod playback;
mod playbench;
mod timecmds;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod lyricsui;
mod textanim;
mod textfields;
mod timelinerows;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod queue;
mod graph;
mod graphedit;
mod speedgraph;
mod help;
mod expressions;
mod exprfield;
mod guides;
mod keyassist;
mod keying;
mod keymap;
mod framepack;
mod png;
mod prerender;
mod quickeffects;
mod previewwork;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod ownwindow;
#[cfg(any(target_os = "ios", target_os = "android"))]
use wavy_window as ownwindow;
mod pulse;
mod packpoints;
mod panes;
mod richtext;
mod theme;
mod dragtimes;
mod drawers;
mod icons;
mod colorpick;
mod commands;
mod menunames;
mod menus;
mod modal;
mod pacing;
mod statusbar;
mod strip;
mod tlpaint;
mod toolbar;
mod touch;
mod sourcetext;
mod timeline;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod tracker;
mod typing;
mod viewbar;
mod visiblefit;

/// `--render-frames <project> --frames 0,30,60 [--out folder]`: the frames
/// drawn at the Main's size and written as frame-<n>.png, with no window --
/// what the Qt program's own `--render-frames` is compared with. With
/// `--region x,y,w,h` only that part of each frame is drawn (as the viewer
/// zoomed in draws it), to be held against the same part of the whole.
fn render_frames(args: &[std::ffi::OsString]) -> Option<i32> {
    let at = args.iter().position(|a| a == "--render-frames")?;
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|a| a.to_string_lossy().into_owned());
    let Some(project) = args.get(at + 1) else { return Some(2) };
    let Ok(text) = std::fs::read(project) else { return Some(2) };
    let mut scene = match wavy_core::project::read_project(&text) {
        Ok(scene) => scene,
        Err(why) => {
            eprintln!("{}: {why}", project.to_string_lossy());
            return Some(3);
        }
    };
    layertools::leave_out_reference(&mut scene);
    let out = std::path::PathBuf::from(option("--out").unwrap_or_else(|| "frames".into()));
    let _ = std::fs::create_dir_all(&out);
    let mut renderer = wavy_render::Renderer::new();
    let effects = option("--effects").map(std::path::PathBuf::from);
    renderer.set_packs(wavy_render::packs::program_packs(effects.as_deref()));
    // `--blur`: with motion blur, as an export draws it.
    renderer.set_motion_blur(args.iter().any(|a| a == "--blur"));
    // `--card`: every effect the graphics card may draw drawn there, to be
    // held against the processor's.
    let on_the_card = args.iter().any(|a| a == "--card");
    wavy_render::card::set_enabled(on_the_card);
    wavy_render::card::set_always(on_the_card);
    let mut written = 0;
    let mut readers = Readers::default();
    for f in option("--frames").unwrap_or_else(|| "0".into()).split(',') {
        let frame: f64 = f.trim().parse().unwrap_or(0.0);
        let began = std::time::Instant::now();
        set_footage(&mut renderer, &scene, frame, &mut readers);
        let (width, height) = (scene.width.max(1) as u32, scene.height.max(1) as u32);
        let part: Option<Vec<u32>> = option("--region").map(|r| r.split(',').filter_map(|v| v.trim().parse().ok()).collect());
        let picture = match part.as_deref() {
            Some(&[x, y, w, h]) => renderer.render_region(&scene, frame, width, height, [x, y, w, h]),
            _ => renderer.render(&scene, frame, width, height),
        };
        let path = out.join(format!("frame-{}.png", f.trim()));
        if picture.save_png(&path).is_ok() {
            written += 1;
        }
        let took = began.elapsed().as_millis();
        // `--compare <folder>`: the Qt program's frame of the same number beside
        // it, and how far apart they are, as compare-<n>.png (Qt, Rust, their
        // difference four times over) and a line in compare.txt.
        if let Some(theirs) = option("--compare") {
            let qt = std::path::Path::new(&theirs).join(format!("frame-{}.png", f.trim()));
            if let Ok(qt) = tiny_skia::Pixmap::load_png(&qt) {
                let (w, h) = (picture.width().min(qt.width()), picture.height().min(qt.height()));
                let mut side = tiny_skia::Pixmap::new(w * 3, h).expect("room for three");
                let (mut sum, mut most, mut off) = (0u64, 0u8, 0u64);
                for y in 0..h {
                    for x in 0..w {
                        // Premultiplied, all four channels: a frame is clear where
                        // nothing draws.
                        let clear = tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 0).expect("clear");
                        let a = qt.pixel(x, y).unwrap_or(clear);
                        let b = picture.pixel(x, y).unwrap_or(clear);
                        let d = |p: u8, q: u8| p.abs_diff(q);
                        let (dr, dg, db, da) = (d(a.red(), b.red()), d(a.green(), b.green()), d(a.blue(), b.blue()), d(a.alpha(), b.alpha()));
                        let worst = dr.max(dg).max(db).max(da);
                        sum += u64::from(dr) + u64::from(dg) + u64::from(db) + u64::from(da);
                        most = most.max(worst);
                        if worst > 16 {
                            off += 1;
                        }
                        let put = |side: &mut tiny_skia::Pixmap, at: u32, c: tiny_skia::ColorU8| {
                            let i = (y * w * 3 + at + x) as usize;
                            side.pixels_mut()[i] = c.premultiply();
                        };
                        // Each over black, to be seen.
                        put(&mut side, 0, tiny_skia::ColorU8::from_rgba(a.red(), a.green(), a.blue(), 255));
                        put(&mut side, w, tiny_skia::ColorU8::from_rgba(b.red(), b.green(), b.blue(), 255));
                        let k = |v: u8| v.saturating_mul(4);
                        put(&mut side, 2 * w, tiny_skia::ColorU8::from_rgba(k(dr.max(da)), k(dg.max(da)), k(db.max(da)), 255));
                    }
                }
                let _ = side.save_png(out.join(format!("compare-{}.png", f.trim())));
                // `--crop x,y,w,h`: that part of each, one under the other, at
                // their own pixels (compare-crop-<n>.png).
                if let Some(crop) = option("--crop") {
                    let n: Vec<u32> = crop.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                    if n.len() == 4 && n[2] > 0 && n[3] > 0 {
                        let (cx, cy, cw, ch) = (n[0].min(w - 1), n[1].min(h - 1), n[2], n[3]);
                        let (cw, ch) = (cw.min(w - cx), ch.min(h - cy));
                        // `--zoom z`: each pixel z by z, to be seen.
                        let z: u32 = option("--zoom").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 16);
                        if let Some(mut part) = tiny_skia::Pixmap::new(cw * z, ch * 3 * z) {
                            for k in 0..3u32 {
                                for y in 0..ch * z {
                                    for x in 0..cw * z {
                                        let from = ((cy + y / z) * w * 3 + k * w + cx + x / z) as usize;
                                        part.pixels_mut()[((k * ch * z + y) * cw * z + x) as usize] = side.pixels()[from];
                                    }
                                }
                            }
                            let _ = part.save_png(out.join(format!("compare-crop-{}.png", f.trim())));
                        }
                    }
                }
                let mean = sum as f64 / (f64::from(w) * f64::from(h) * 4.0);
                let line = format!(
                    "frame {}: mean difference {:.2}/255, most {}, {:.2}% of pixels off by more than 16, drawn in {} ms\n",
                    f.trim(),
                    mean,
                    most,
                    100.0 * off as f64 / (f64::from(w) * f64::from(h)),
                    took
                );
                use std::io::Write;
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(out.join("compare.txt")) {
                    let _ = file.write_all(line.as_bytes());
                }
            }
        }
    }
    Some(if written > 0 { 0 } else { 4 })
}

use prerender::{set_footage, Readers};

/// `--render-benchmark <project> [--frames N] [--from F] [--size WxH]
/// [--out file] [--effects folder] [--no-blur] [--layer-costs [--cost-frame
/// f]]`: how long a project's frames take, measured as the Qt program's own
/// `--render-benchmark` measures its cores -- with motion blur, cold (a
/// renderer of its own, nothing kept) and played again -- written to
/// render-benchmark.txt beside the program (or --out). With --layer-costs,
/// what each layer took of one frame, the dearest; with --play-costs, what
/// each took a frame over the first play of the run, when a picture that is
/// made anew every frame shows its price. `--rows n` names n of them (15).
/// `--times file` writes every frame's two times as a table. Nothing is
/// shown, saved or set.
fn render_benchmark(args: &[std::ffi::OsString]) -> Option<i32> {
    let at = args.iter().position(|a| a == "--render-benchmark")?;
    // `--one-lane`: as one lane of the preview draws them, on a single thread --
    // one of its own: this one shares its work with all the workers.
    let one_lane = args.iter().any(|a| a == "--one-lane");
    if one_lane && std::thread::current().name() != Some("one lane") {
        let args = args.to_vec();
        let lane = std::thread::Builder::new().name("one lane".into()).stack_size(8 << 20).spawn(move || render_benchmark(&args));
        return lane.ok()?.join().ok()?;
    }
    let began = std::time::Instant::now();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|a| a.to_string_lossy().into_owned());
    let out = option("--out")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crash::program_dir().join("render-benchmark.txt"));
    let mut report: Vec<String> = Vec::new();
    let finish = |report: &[String], code: i32| {
        let _ = std::fs::write(&out, report.join("\n") + "\n");
        Some(code)
    };
    let Some(project) = args.get(at + 1) else { return Some(2) };
    report.push(format!("Wavy-Flo render benchmark (Rust {}): {}", env!("CARGO_PKG_VERSION"), project.to_string_lossy()));
    let Some(mut scene) = std::fs::read(project).ok().and_then(|text| wavy_core::project::read_project(&text).ok()) else {
        report.push("could not open the project".into());
        return finish(&report, 1);
    };
    report.push(format!("opened in {:.1} ms", began.elapsed().as_secs_f64() * 1000.0));
    // `--inside <group>`, once for each group further in: what the group
    // holds measured as a Main of its own, so its layers' costs can be told
    // apart.
    for (k, _) in args.iter().enumerate().filter(|(_, a)| *a == "--inside") {
        let name = args.get(k + 1).map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(at) = scene.layers.iter().position(|l| l.kind == "group" && l.name == *name) else {
            report.push(format!("no group \"{name}\" here"));
            return finish(&report, 1);
        };
        scene = wavy_render::group_scene(&scene, at);
        report.push(format!("inside \"{name}\""));
    }
    report.push(format!("workers: {} of {} cores", rayon::current_num_threads(), wavy_render::machine::cores()));
    let total = (scene.frames as i64).max(1);
    let number = |name: &str, fallback: i64| option(name).and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(fallback);
    let from = number("--from", 0).clamp(0, total - 1);
    let count = number("--frames", 90).clamp(1, (total - from).max(1));
    let (mut width, mut height) = (scene.width.max(1) as u32, scene.height.max(1) as u32);
    if let Some(size) = option("--size") {
        let wh: Vec<u32> = size.split('x').filter_map(|v| v.trim().parse().ok()).collect();
        if wh.len() == 2 && wh[0] > 0 && wh[1] > 0 {
            (width, height) = (wh[0], wh[1]);
        }
    }
    report.push(format!(
        "{} layers, frames {} to {} of {}, drawn at {} x {}, {} fps",
        scene.layers.len(),
        from,
        from + count - 1,
        total,
        width,
        height,
        scene.fps
    ));
    let effects = option("--effects").map(std::path::PathBuf::from);
    let packs = wavy_render::packs::program_packs(effects.as_deref());
    let blur = !args.iter().any(|a| a == "--no-blur");
    // `--card`: shader effects on the graphics card where that is quicker, as
    // the program has them with "Use GPU as well" -- and a card that has to be
    // tried first, however long a frame took it then.
    let on_the_card = args.iter().any(|a| a == "--card");
    wavy_render::proof::take_for_sooner(on_the_card);
    wavy_render::card::set_enabled(on_the_card);
    wavy_render::card::tried();
    // `--lanes [n]`: as the preview's lanes draw while it plays (playbench.rs), `--alone <n>`
    // so many of them without the card (hands.rs);
    // `--at 60,330`: the frames from each of these.
    if let Some(at) = args.iter().position(|a| a == "--lanes") {
        if let Some(alone) = option("--alone").and_then(|n| n.trim().parse().ok()) {
            wavy_render::hands::draw_alone(alone);
        }
        let lanes = args.get(at + 1).and_then(|n| n.to_string_lossy().parse().ok()).unwrap_or_else(wavy_render::hands::lanes);
        let starts: Vec<i64> = option("--at").map_or_else(|| vec![from], |all| all.split(',').filter_map(|f| f.trim().parse().ok()).collect());
        let scene = std::sync::Arc::new(scene);
        let mut all = playbench::Played::default();
        for start in starts {
            let p = playbench::played(&scene, &packs, [width, height], start..(start + count).min(total), lanes, blur);
            report.push(format!("played from {start}: {p}"));
            all = all.and(p);
        }
        report.push(format!("played by {lanes} lanes: {all}"));
        report.extend(all.kinds().into_iter().map(|kind| format!("  {kind}")));
        if wavy_render::staged::frames() > 0 {
            report.push(format!("  {}", wavy_render::staged::spent()));
        }
        if let Some(why) = wavy_render::staged::failure().or_else(|| wavy_render::card::standing().and_then(Result::err).filter(|_| on_the_card)) {
            report.push(format!("  not on the card: {why}"));
        }
        return finish(&report, 0);
    }
    let _alone = one_lane.then(|| wavy_render::share::join_workers_behind(0.0));
    let fresh = || {
        let mut r = wavy_render::Renderer::new();
        r.set_packs(packs.clone());
        r.set_motion_blur(blur);
        r.set_sample_lanes(!one_lane);
        r
    };
    let budget = 1000.0 / f64::from(scene.fps.max(1));
    let summary = |label: &str, times: &[(i64, f64)]| -> String {
        if times.is_empty() {
            return format!("{label}: not drawn");
        }
        let mut sorted: Vec<f64> = times.iter().map(|t| t.1).collect();
        sorted.sort_by(f64::total_cmp);
        let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
        let part = |p: f64| sorted[((p * (sorted.len() - 1) as f64 + 0.5) as usize).min(sorted.len() - 1)];
        let late = sorted.iter().filter(|&&v| v > budget).count();
        let mut by_cost = times.to_vec();
        by_cost.sort_by(|a, b| b.1.total_cmp(&a.1));
        let worst: Vec<String> = by_cost.iter().take(5).map(|(f, ms)| format!("{f} ({ms:.1})")).collect();
        format!(
            "{label}: mean {mean:.1} ms, median {:.1}, 90% {:.1}, max {:.1}; {late} of {} over {budget:.1} ms; slowest frames {}",
            part(0.5),
            part(0.9),
            sorted[sorted.len() - 1],
            sorted.len(),
            worst.join(", ")
        )
    };
    let mut readers = Readers::default();
    let mut spent: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    let mut play = |renderer: &mut wavy_render::Renderer, readers: &mut Readers, costs: bool| -> Vec<(i64, f64)> {
        let mut times = Vec::new();
        for f in from..from + count {
            set_footage(renderer, &scene, f as f64, readers);
            if costs {
                renderer.layer_costs = Some(Vec::new());
            }
            let clock = std::time::Instant::now();
            let picture = renderer.render(&scene, f as f64, width, height);
            times.push((f, clock.elapsed().as_secs_f64() * 1000.0));
            drop(picture);
            for (k, ms) in renderer.layer_costs.take().unwrap_or_default() {
                *spent.entry(k).or_insert(0.0) += ms;
            }
        }
        times
    };
    let mut renderer = fresh();
    let first = play(&mut renderer, &mut readers, args.iter().any(|a| a == "--play-costs"));
    report.push(summary("processor, cold", &first));
    if wavy_render::staged::frames() > 0 {
        report.push(format!("  {}", wavy_render::staged::spent()));
    }
    if let Some(why) = wavy_render::staged::failure() {
        report.push(format!("  not on the card: {why}"));
    }
    let (hits, made) = renderer.picture_counts();
    // `--again <times>`: so many times over, for a profiler to look at.
    let mut again = play(&mut renderer, &mut readers, false);
    for _ in 1..number("--again", 1) {
        again = play(&mut renderer, &mut readers, false);
    }
    report.push(summary("processor, played again", &again));
    let (again_hits, again_made) = renderer.picture_counts();
    if let Some(file) = option("--times") {
        let rows: Vec<String> = first.iter().zip(&again).map(|(a, b)| format!("{},{:.3},{:.3}", a.0, a.1, b.1)).collect();
        let _ = std::fs::write(file, format!("frame,cold_ms,again_ms\n{}\n", rows.join("\n")));
    }
    report.push(format!(
        "  layer pictures: cold {hits} kept and {made} made, played again {} kept and {} made",
        again_hits - hits,
        again_made - made
    ));
    // --check-kept: each frame of the run drawn again with the pictures kept
    // from the frames before and with none kept -- every layer's picture
    // looked through rather than taking the box its drawing says -- and the
    // two compared: a kept picture its key took for another frame's, or a
    // box too small, shows as a difference.
    if args.iter().any(|a| a == "--check-kept") {
        let mut warm = fresh();
        let mut cold = fresh();
        cold.trust_boxes = false;
        let mut differ = Vec::new();
        // Drawn in strips, a line cut at a strip's edge may put a pixel of its
        // edge a few steps apart (bands.rs): only more than that is a fault.
        let (mut edges, mut edge_most) = (0u64, 0u8);
        for f in from..from + count {
            set_footage(&mut warm, &scene, f as f64, &mut readers);
            set_footage(&mut cold, &scene, f as f64, &mut readers);
            let kept = warm.render(&scene, f as f64, width, height);
            cold.forget_pictures();
            let made = cold.render(&scene, f as f64, width, height);
            let (mut pixels, mut most) = (0u64, 0u8);
            // The first few, where they are, and what each frame has there.
            let mut first = Vec::new();
            for (n, (a, b)) in kept.data().chunks_exact(4).zip(made.data().chunks_exact(4)).enumerate() {
                let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
                if d > 24 {
                    pixels += 1;
                    most = most.max(d);
                    if first.len() < 3 {
                        first.push(format!("{},{} {a:?} against {b:?}", n as u32 % width, n as u32 / width));
                    }
                } else if d > 0 {
                    edges += 1;
                    edge_most = edge_most.max(d);
                }
            }
            if pixels > 0 {
                differ.push(format!("{f} ({pixels} pixels, most {most}: at {})", first.join("; ")));
            }
        }
        let (hits, _) = warm.picture_counts();
        report.push(format!(
            "kept pictures checked over {count} frames ({hits} taken from those kept): {}; {edges} pixels a little apart (most {edge_most})",
            if differ.is_empty() { "every frame the same".to_string() } else { format!("{} differ: {}", differ.len(), differ.join(", ")) }
        ));
    }
    let rows = number("--rows", 15).clamp(1, 100_000) as usize;
    let priced = |k: usize, ms: f64| -> String {
        if k == usize::MAX {
            return format!("(the lights) {ms:.1} ms");
        }
        if k == usize::MAX - 1 {
            return format!("(the order and particle volumes) {ms:.1} ms");
        }
        let l = &scene.layers[k];
        let mut what = vec![l.kind.to_string()];
        if l.motion_blur {
            what.push("motion blur".into());
        }
        let on: Vec<String> = l.applied_effects.members().iter().filter(|m| m.value.to_bool(false)).map(|m| m.key.to_string()).collect();
        if !on.is_empty() {
            what.push(on.join("+"));
        }
        // What its effects took of that, where they ran, by their last times.
        let id = l.id.to_str();
        let effects: Vec<String> = on
            .iter()
            .filter_map(|name| wavy_render::timing::cost(id.as_ref(), name).map(|c| format!("{name} {:.1}", c.last)))
            .collect();
        let effects = if effects.is_empty() { String::new() } else { format!(" ({})", effects.join(", ")) };
        format!("{} [{}] {ms:.1} ms{effects}", l.name, what.join(", "))
    };
    // --layer-costs: what each layer took of the frame at --cost-frame (the
    // middle of the run unless given), warm, the best of three.
    if args.iter().any(|a| a == "--layer-costs") {
        let at = number("--cost-frame", from + count / 2).clamp(0, total - 1);
        set_footage(&mut renderer, &scene, at as f64, &mut readers);
        let mut best: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
        let mut whole = f64::MAX;
        for _ in 0..3 {
            renderer.layer_costs = Some(Vec::new());
            let clock = std::time::Instant::now();
            let _ = renderer.render(&scene, at as f64, width, height);
            whole = whole.min(clock.elapsed().as_secs_f64() * 1000.0);
            for (k, ms) in renderer.layer_costs.take().unwrap_or_default() {
                let b = best.entry(k).or_insert(f64::MAX);
                *b = b.min(ms);
            }
        }
        let mut costs: Vec<(usize, f64)> = best.into_iter().collect();
        costs.sort_by(|a, b| b.1.total_cmp(&a.1));
        let drawn = costs.iter().filter(|c| c.1 >= 0.05).count();
        let top: Vec<String> = costs.iter().take(rows).map(|&(k, ms)| priced(k, ms)).collect();
        report.push(format!("layer costs at frame {at} (the whole frame {whole:.1} ms, {drawn} layers drawing): {}", top.join("; ")));
    }
    // --play-costs: the same, a frame on average over the first play.
    if !spent.is_empty() {
        let mut costs: Vec<(usize, f64)> = spent.into_iter().map(|(k, ms)| (k, ms / count as f64)).collect();
        costs.sort_by(|a, b| b.1.total_cmp(&a.1));
        let all: f64 = costs.iter().map(|c| c.1).sum();
        report.push(format!("layer costs playing (ms a frame on average, {all:.1} in all):"));
        report.extend(costs.iter().take(rows).map(|&(k, ms)| format!("  {}", priced(k, ms))));
    }
    if wavy_render::card::runs() > 0 {
        report.push(format!("shader effects drawn on the card: {} times", wavy_render::card::runs()));
    }
    finish(&report, 0)
}

/// `--render-movie <project> --target <file or folder> [--format n]
/// [--first a] [--last b] [--no-audio] [--alpha] [--bitrate m] [--ffmpeg
/// path] [--effects folder] [--card]`: the Main rendered to a file as Render
/// Main renders it; `--card`: with the graphics card's help, as with "Use GPU
/// as well" on.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn render_movie(args: &[std::ffi::OsString]) -> Option<i32> {
    let at = args.iter().position(|a| a == "--render-movie")?;
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|a| a.to_string_lossy().into_owned());
    let Some(project) = args.get(at + 1) else { return Some(2) };
    let Ok(text) = std::fs::read(project) else { return Some(2) };
    let scene = match wavy_core::project::read_project(&text) {
        Ok(scene) => scene,
        Err(why) => {
            eprintln!("{}: {why}", project.to_string_lossy());
            return Some(3);
        }
    };
    let number = |name: &str, fallback: i32| option(name).and_then(|v| v.trim().parse().ok()).unwrap_or(fallback);
    let settings = export::RenderSettings {
        format: number("--format", 0),
        first_frame: number("--first", 0),
        last_frame: number("--last", -1),
        include_audio: !args.iter().any(|a| a == "--no-audio"),
        preserve_transparency: args.iter().any(|a| a == "--alpha"),
        bitrate_mbps: number("--bitrate", 50),
        ffmpeg_path: option("--ffmpeg")
            .or_else(|| wavy_media::ffmpeg::footage_ffmpeg().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut renderer = wavy_render::Renderer::new();
    let effects = option("--effects").map(std::path::PathBuf::from);
    renderer.set_packs(wavy_render::packs::program_packs(effects.as_deref()));
    wavy_render::card::set_enabled(args.iter().any(|a| a == "--card"));
    let target = std::path::PathBuf::from(option("--target").unwrap_or_default());
    match export::render_to_file(&scene, &settings, &target, &mut renderer, &mut |_, _, _| true, true) {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("{error}");
            Some(5)
        }
    }
}

/// `--script-self-test-run <file>`: a script on an empty project of its own
/// (300 frames), no editor, dialogs answered at once; what it wrote -- and
/// "ERROR ..." if it failed, "ran" if it wrote nothing -- in
/// script-self-test-run.txt beside the program, as the Qt program writes it.
fn script_self_test_run(args: &[std::ffi::OsString]) -> Option<i32> {
    let at = args.iter().position(|a| a == "--script-self-test-run")?;
    let file = args.get(at + 1)?.to_string_lossy().into_owned();
    let (mut report, error) = wavy_script::run_alone(&file, 300);
    if let Some(why) = &error {
        report.push(format!("ERROR {why}"));
    }
    if report.is_empty() {
        report.push("ran".into());
    }
    let _ = std::fs::write(crash::program_dir().join("script-self-test-run.txt"), report.join("\n"));
    Some(i32::from(error.is_some()))
}

/// The laptop's own graphics card for OpenGL (build.rs exports these).
#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;
#[no_mangle]
#[used]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;

/// What the command line says after `name`: a choice for this window alone.
pub(crate) fn this_time(name: &str) -> Option<String> {
    let mut words = wavy_core::place::words().skip_while(|a| a != name).skip(1);
    words.next().map(|a| a.to_string_lossy().into_owned())
}

/// Android's way in: its window finds this by its name and calls it, on the system's own
/// thread. From then on the program runs on one of its own.
///
/// # Safety
/// The system's call, with its own activity.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn ANativeActivity_onCreate(activity: *mut std::ffi::c_void, _saved: *mut std::ffi::c_void, _size: usize) {
    fn start() {
        let mut words = vec![std::ffi::OsString::from("Wavy-Flo")];
        words.extend(eframe::words());
        wavy_core::place::tell(wavy_core::place::Told { folder: eframe::shipped(), words, documents: eframe::documents(), opens: eframe::opens, exchange: eframe::exchange, japanese: eframe::japanese });
        if let Err(why) = main() {
            log::error!("{why}");
        }
    }
    // SAFETY: as it was called.
    unsafe { eframe::begin(activity, start) }
}

/// What the program was started for, a command, is done.
fn over(code: i32) -> ! {
    // (`exit` first takes apart what Android's own threads in the program still use: one of
    // them found its lock gone, and that was noted as a crash.)
    #[cfg(target_os = "android")]
    eframe::end(code);
    #[cfg(not(target_os = "android"))]
    std::process::exit(code)
}

fn main() -> eframe::Result<()> {
    // A frame is not to be drawn on the slow cores alone to save power.
    wavy_render::priority::full_speed();
    // An iPad and Android start a program where nothing may be written: a file named without
    // its folder lies in the program's own; on Android in the one for the person's files,
    // which a computer joined to it sees.
    #[cfg(target_os = "ios")]
    let _ = std::env::var_os("HOME").map(std::env::set_current_dir);
    #[cfg(target_os = "android")]
    let _ = std::env::set_current_dir(eframe::documents());
    // Started as the OpenFX plug-in host (wavy_ofx's worker): that and
    // nothing else, before any window.
    let words: Vec<String> = wavy_core::place::texts();
    if wavy_ofx::is_worker_command(&words) {
        over(wavy_ofx::worker_main(&words));
    }
    #[cfg(feature = "built_in")]
    wavy_render::packs::build_in(&inside::PACKS);
    // The program itself, and no test: what the person chose is read and kept.
    wavy_script::places::begin();
    // Before anything that could fault, so a force close leaves a note behind.
    crash::install();
    // Nobody knows the chip of every phone: what is tried there is written down first, for
    // this program as it was installed and this very system.
    #[cfg(target_os = "android")]
    {
        let (folder, own) = (crash::program_dir(), crash::own_file());
        let system = wavy_script::settings::property(c"ro.build.version.incremental");
        let crashed = folder.join("crash-report.txt").exists();
        wavy_render::proof::keep_notes(folder.join("card-tried.txt"), &format!("{} {system} {own}", help::VERSION), crashed);
    }
    if let Some(told) = this_time("--as-if") {
        // Processors, gigabytes and how many of the processors are fast ones.
        let told: Vec<f64> = told.split(',').map(|n| n.trim().parse().unwrap_or(0.0)).collect();
        let of = |k: usize| told.get(k).copied().unwrap_or(0.0);
        wavy_render::machine::as_if(of(0) as usize, of(2) as usize, (of(1) * f64::from(1 << 30)) as u64);
    }
    // Large pieces of memory lie ready for a moment, a few hundred MB at the most;
    // `--memory-from-system`: each asked of the system, to see what that costs;
    // `--memory-spoilt`: each full of ones, so that a picture shows what reads a
    // part of its memory it never wrote.
    let told = |what: &str| wavy_core::place::words().any(|a| a == what);
    wavy_sdk::memory::keep_at_most(if told("--memory-from-system") { 0 } else { wavy_render::machine::lying_ready() });
    wavy_sdk::memory::spoil(told("--memory-spoilt").then_some(0xff));
    wavy_render::share::start();
    // Footage Windows cannot read goes through the FFmpeg chosen in Render.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    export::tell_chosen_ffmpeg();
    let all: Vec<std::ffi::OsString> = wavy_core::place::words().collect();
    if all.iter().any(|a| a == "--crash-report") {
        over(crash::read_report());
    }
    if all.iter().any(|a| a == "--crash-on-purpose") {
        crash::on_purpose();
    }
    // `--shaders-by-machine`: without the processor's own instructions made of them, to
    // see what those gain; and as on an iPad, which allows none (shader.rs).
    wavy_core::shader::without_instructions(told("--shaders-by-machine"));
    if let Some(code) = render_frames(&all) {
        over(code);
    }
    if let Some(code) = each::asked(&all) {
        over(code);
    }
    if let Some(code) = render_benchmark(&all) {
        over(code);
    }
    // `--check-effect <file>`: an effect checked as its author would before
    // handing it out, the report printed and written beside it.
    if let Some(at) = all.iter().position(|a| a == "--check-effect") {
        let Some(file) = all.get(at + 1) else { over(2) };
        let (report, ok) = wavy_render::wfxs::check_effect(std::path::Path::new(file));
        print!("{report}");
        over(if ok { 0 } else { 1 });
    }
    if let Some(code) = script_self_test_run(&all) {
        over(code);
    }
    if let Some(code) = beats::print(&all) {
        over(code);
    }
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    if let Some(code) = render_movie(&all) {
        over(code);
    }
    // A project to open; `--screenshot <file>`: a picture of the window, a
    // moment after it opens, written as PNG, and the program closed again.
    let (mut open, mut shot, mut wait, mut run) = (None, None, std::time::Duration::ZERO, None);
    // `--screenshot-size WxH`: the window at that size for the picture.
    // The window as it was last closed (workspaces.rs), 1440 x 920 the first
    // time and for a picture of it.
    let last = workspaces::last_window().filter(|_| !wavy_core::place::words().any(|a| a == "--screenshot"));
    let mut size = last.map_or([1440.0, 920.0], |w| [w.size.x, w.size.y]);
    let mut args = wavy_core::place::words().skip(1);
    while let Some(a) = args.next() {
        if a == "--screenshot-size" {
            let given = args.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some((w, h)) = given.split_once('x') {
                if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                    size = [w, h];
                }
            }
        } else if a == "--no-ofx" {
            continue;
        } else if a == "--screenshot" {
            shot = args.next().map(std::path::PathBuf::from);
        } else if a == "--run-script" {
            // `--run-script <file>`: a script run on the project once the window is up.
            run = args.next().map(std::path::PathBuf::from);
        } else if a == "--edit-effect" {
            // `--edit-effect <file>`: that effect open in the effect editor.
            args.next();
            continue;
        } else if a == "--fold-controls" {
            // Once folded Effect Controls' own sections: there are none now, and
            // old command lines that say it still work.
            continue;
        } else if a == "--play" {
            // Playing from the start, for a screenshot of the preview at work.
            continue;
        } else if a == "--play-after" {
            // `--play-after 3000,500,560`: with --play, the playhead put at that
            // frame (or the range's start) so many milliseconds after the window is
            // up, and playing begun so many after that.
            args.next();
            continue;
        } else if a == "--play-log" {
            // `--play-log <file>`: what playing showed, and when (playback.rs).
            args.next();
            continue;
        } else if a == "--every-refresh" {
            // The window painted at every refresh while the Main plays, as it once was
            // and still is where the screen tells no pulse (pulse.rs).
            continue;
        } else if a == "--drag" {
            // `--drag <file>`: those values dragged, and how soon it is seen (dragtimes.rs).
            args.next();
            continue;
        } else if a == "--preview-resolution" {
            // `--preview-resolution 1`: the preview's, 0 for Auto, else the
            // Main's over that.
            args.next();
            continue;
        } else if a == wavy_window::WHICH {
            // `--window processor`: painted by the processor, as it is where there is no
            // OpenGL (ownwindow); or `opengl`.
            args.next();
            continue;
        } else if a == "--touch" {
            // `--touch <folder>`: the program as an iPad has it, with that folder's projects
            // (touch).
            args.next();
            continue;
        } else if a == "--unheard" {
            // Playing as ever, but silent: to be tried out beside somebody's work.
            continue;
        } else if a == "--rendering" || a == "--cache" || a == "--as-if" {
            // `--rendering cpu` (or `card`), `--cache 0` (off, or megabytes): as chosen
            // at the bottom left, for this window alone. `--as-if 4,8`: as on a machine
            // of four processors and 8 GB (wavy_render's machine.rs).
            args.next();
            continue;
        } else if a == "--play-range" {
            // `--play-range 160-250`: with --play, those frames alone.
            args.next();
            continue;
        } else if a == "--graph" || a == "--speed-graph" {
            // The Graph Editor open on the first animated layer (and, with
            // --speed-graph, showing speeds), for a screenshot.
            continue;
        } else if a == "--effect-setting" {
            // The Effect Setting panel brought out, for a screenshot.
            continue;
        } else if a == "--effect-setting-width" {
            // `--effect-setting-width <points>`: how wide it is brought out.
            args.next();
            continue;
        } else if a == "--main-settings" || a == "--model-settings" {
            // Main Settings (or 3D Model Settings) open, for a screenshot.
            continue;
        } else if a == "--open-font-list" {
            // The font list open on the chosen text layer, for a screenshot.
            continue;
        } else if a == "--menu" {
            // `--menu <name>` or `--menu Layer/Time`: that menu held open, for a screenshot.
            args.next();
            continue;
        } else if a == "--tool" {
            // `--tool <name>`: the viewer's tool in hand at the start, for a screenshot.
            args.next();
            continue;
        } else if a == "--drawer" {
            // `--drawer <id>`: that drawer of the Panels alone and open.
            args.next();
            continue;
        } else if a == "--pointer" {
            // `--pointer "1245,159 down 330,330 up"`: the pointer played so, a
            // step a frame, for a screenshot (pacing.rs).
            args.next();
            continue;
        } else if a == "--workspace" {
            // `--workspace <file>`: the panels arranged as it says, for a screenshot.
            args.next();
            continue;
        } else if a == "--drawer-height" {
            // `--drawer-height <points>`: the drawer shown alone (or Properties) that tall.
            args.next();
            continue;
        } else if a == "--select" {
            // `--select <n>`: layer n chosen, for a screenshot.
            args.next();
            continue;
        } else if a == "--folds" {
            // `--folds wiggle,range`: only those folds of the Text Animation's settings open.
            args.next();
            continue;
        } else if a == "--layout" {
            // `--layout 4` or `--layout "4 Views - Left"`: the viewer's layout, for a screenshot.
            args.next();
            continue;
        } else if a == "--properties-tab" {
            // `--properties-tab <name>`: that tab of the Properties panel open.
            args.next();
            continue;
        } else if a == "--wait" {
            // `--wait <ms>`: the picture taken no sooner.
            wait = std::time::Duration::from_millis(args.next().and_then(|v| v.to_string_lossy().parse().ok()).unwrap_or(0));
        } else if open.is_none() {
            open = Some(std::path::PathBuf::from(a));
        }
    }
    // The person's own effects written as text (Effects > New Effect...),
    // read with the program's.
    wavy_render::packs::set_user_folder(&effects::user_effects_folder());
    // The graphics card as well, unless switched off (Edit > Cache and Performance).
    // (`--rendering cpu`, `gpu`, or `chip`: a phone's too, quicker or not.)
    let rendering = this_time("--rendering");
    wavy_render::proof::take_for_sooner(rendering.as_deref() == Some("chip"));
    wavy_render::card::set_enabled(rendering.map_or_else(filetools::use_gpu, |how| how != "cpu"));
    // A picture of the window is not heard over the person's work.
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    if shot.is_some() || told("--unheard") {
        wavy_media::sound::unheard();
    }
    // The interface thread ahead of the workers drawing frames.
    wavy_render::priority::ahead();
    // A box would hang a run nobody watches.
    let watched = shot.is_none() && run.is_none();
    // A crash of the run before, said first (not for a picture of the window), and once
    // there is a window to say it in.
    let photographed = shot.is_some();
    let crashed = move || crash::take_pending().filter(|_| !photographed);
    let made = move |cc: &eframe::CreationContext<'_>| app::WavyApp::new(cc, open, shot, wait, run, crashed());
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        // (The system gives the window, as large as it will have it.)
        let _ = (size, last, watched);
        eframe::when_hidden(wavy_gpu::out_of_sight);
        eframe::run(move |cc| Box::new(made(cc)))
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    desktop::open(size, last.is_some_and(|w| w.maximized), photographed, watched, made)
}
