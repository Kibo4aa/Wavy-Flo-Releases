//! Checks run by hand (`cargo test --release -p wavy_render -- --ignored
//! --nocapture shader_`): what the effects written as shaders cost, and what
//! they draw as fingerprints -- the bits of every pixel of every setting --
//! so that a change to the shader machine can be held to the one before it.

use crate::cutcheck::{picture, settings_of, Dice};
use crate::packs::{run_in_place, When};
use crate::pixels::{Format, Image, Store};
use crate::raster::Rect;
use crate::wfxs::shipped_tests::{defaults_by_id, shipped};
use wavy_core::project::Layer;

pub(crate) fn fingerprint(image: &Image) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in image.floats() {
        // Which NaN it is, is nobody's business.
        let bits = if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() };
        h = (h ^ u64::from(bits)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// No shader uses a word that the card's language keeps for later: ours takes it, one
/// card's compiler lets it pass and another's does not, and the effect is then drawn by the
/// processor, card or no card. (So it went with Shockwave's `half`.)
#[test]
fn no_shader_uses_a_word_the_card_keeps() {
    const KEPT: &[&str] = &[
        "common", "partition", "active", "asm", "class", "union", "enum", "typedef", "template", "this", "resource", "goto", "inline", "noinline", "public", "static",
        "extern", "external", "interface", "long", "short", "half", "fixed", "unsigned", "superp", "input", "output", "hvec2", "hvec3", "hvec4", "fvec2", "fvec3",
        "fvec4", "filter", "sizeof", "cast", "namespace", "using", "sampler3DRect", "patch", "sample", "subroutine", "precise", "shared", "coherent", "restrict",
        "readonly", "writeonly", "atomic_uint", "double", "dvec2", "dvec3", "dvec4", "volatile", "buffer",
    ];
    let Some(packs) = crate::cut_tests::packs() else { return };
    let mut found = Vec::new();
    for e in &packs.effects {
        // (Without what is said beside it.)
        let bare: String = e.shader.lines().map(|line| line.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
        let words = bare.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        found.extend(words.filter(|word| KEPT.contains(word)).map(|word| format!("{}: {word}", e.id)));
    }
    assert!(packs.effects.iter().filter(|e| !e.shader.is_empty()).count() > 100);
    assert!(found.is_empty(), "{found:?}");
}

/// wavyFour is wavyPixel four times: over the picture's edges and far beyond them, and
/// where no more of it is there than a part, on the card -- which asks once whether they
/// are there -- as here.
#[test]
fn four_pixels_in_one_go_are_the_same_four() {
    use wavy_gpu::{Part, Step, Within, Work};
    let effect = |read: &str| {
        let text = format!(
            r#"/* Wavy-Flo effect
{{"id": "Four", "parameters": [{{"id": "x", "name": "X", "type": "float", "min": -900, "max": 900, "default": 0}},
{{"id": "y", "name": "Y", "type": "float", "min": -900, "max": 900, "default": 0}}]}}
*/
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{
  ivec2 at = ivec2(floor(coord)), p = at + ivec2(int(param_x), int(param_y));
  vec4 a, b, c, d;
  {read}
  int n = (at.x & 1) + (at.y & 1) * 2;
  return n == 0 ? a : n == 1 ? b : n == 2 ? c : d;
}}
"#
        );
        crate::wfxs::read_text_effect(text.as_bytes(), std::path::Path::new("four.wfxs")).expect("it reads")
    };
    let each = effect("a = wavyPixel(p); b = wavyPixel(p + ivec2(1, 0)); c = wavyPixel(p + ivec2(0, 1)); d = wavyPixel(p + ivec2(1, 1));");
    let four = effect("wavyFour(p, a, b, c, d);");
    // (The card's own words for it, and wavySample by them.)
    let told = crate::wfxs::card_source(&four.shader);
    assert!(told.contains("a = wavyThere(q);") && told.contains("wavyFour(i, a, b, c, d);") && !told.contains("wavyPremultiply(wavyPixel("));
    // (Two more at its head, and its lines are counted from after them.)
    assert_eq!(told.lines().count(), crate::wfxs::shader_source(&four.shader).lines().count() + 2);
    let given = picture(90, 61).into_format(Format::Pm8);
    let (w, h) = (given.width, given.height);
    let all = Part::all((w, h));
    let part = Within { given: Part { at: (20, 11), size: (48, 40) }, made: Part { at: (27, 17), size: (33, 28) }, given_rows: Default::default(), made_rows: Default::default() };
    let shaders = [&each, &four].map(|e| wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader)));
    let mut shown = 0;
    for (x, y) in [(0, 0), (-1, -1), (w - 45, 3), (-40, h - 9), (5, -h), (-7, -6), (6, 4), (13, 11), (w, 0), (-900, 900)] {
        let values = [x as f32, y as f32];
        let here = [&each, &four].map(|e| {
            let mut image = given.clone();
            let b = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
            run_in_place(&mut image, &Layer::default(), e, &values, When { b, scale: 1.0, seconds: 0.0, frame: 0.0 });
            image.floats().to_vec()
        });
        assert!(here[0] == here[1], "here, {x}, {y} on");
        shown += here[0].iter().filter(|v| **v > 0.0).count();
        let Some(card) = wavy_gpu::card() else { continue };
        for seen in [None, Some(part.clone())] {
            let has = seen.as_ref().map_or(all, |s| s.given);
            let Store::Bytes(b) = &given.store else { panic!("bytes") };
            let there: Vec<u8> = (has.at.1..has.at.1 + has.size.1).flat_map(|y| b[((y * w + has.at.0) * 4) as usize..][..has.size.0 as usize * 4].iter().copied()).collect();
            let made = [0, 1].map(|n| {
                let uniforms = wavy_gpu::Uniforms { values: values.to_vec(), scale: 1.0, box_: [0.0, 0.0, w as f32, h as f32], ..Default::default() };
                let work = Work::Shader { shader: shaders[n].clone(), uniforms, rounds: 1, part: None };
                let step = Step { work, through: 1.0, expected: None, halves: false, exact: true, seen: seen.clone() };
                let Ok((wavy_gpu::Picture::Floats(f), _)) = card.chain(wavy_gpu::Picture::Bytes(there.clone()), w, h, &[step], false) else { panic!("not drawn") };
                f
            });
            assert!(made[0] == made[1], "on the card, {x}, {y} on, {}", if seen.is_some() { "a part" } else { "all" });
            // What a part has of the picture is what the whole has there.
            let of = seen.as_ref().map_or(all, |s| s.made);
            for (k, made) in made[1].chunks_exact(4).enumerate() {
                let at = (of.at.0 + k as i32 % of.size.0, of.at.1 + k as i32 / of.size.0);
                let from = [(at.0 + x + (at.0 & 1), has.at.0, has.size.0), (at.1 + y + (at.1 & 1), has.at.1, has.size.1)];
                if from.iter().any(|(p, from, many)| p < from || *p >= from + many) {
                    assert_eq!(made, [0.0; 4], "nothing is there");
                    continue;
                }
                let wanted = &here[0][((at.1 * w + at.0) * 4) as usize..][..4];
                assert!(made.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-5), "{x}, {y} on, at {at:?}: {made:?} for {wanted:?}");
            }
        }
    }
    assert!(shown > 20_000, "{shown}");
}

/// Every shipped effect's shader can be told in the words of a card that has no
/// OpenGL (wavy_core's teller.rs), and in those of OpenGL ES, its uniforms those the
/// host has -- on every system, as an iPad's effects are written on all of them.
/// (`WAVY_TOLD` names a folder to write them to, for a look at them.)
#[test]
fn every_shader_can_be_told_to_metal_and_to_es() {
    use wavy_core::shader::teller::{told, Stage, Tongue};
    let Some(packs) = crate::cut_tests::packs() else { return };
    let to = std::env::var("WAVY_TOLD").ok();
    let mut wrong = Vec::new();
    for (tongue, ends) in [(Tongue::Metal, "metal"), (Tongue::Es, "es")] {
        let mut told_all = 0;
        for e in packs.effects.iter().filter(|e| !e.shader.is_empty()) {
            let source = crate::wfxs::card_source(&e.shader);
            let t = match told(tongue, &source, Stage::Fragment, &|_| None, false) {
                Ok(t) => t,
                Err(why) => {
                    wrong.push(format!("{}, {ends}: {why}", e.id));
                    continue;
                }
            };
            const HAS: [&str; 12] = ["values", "sourceSize", "processingDepth", "wavySeconds", "wavyFrame", "wavyScale", "wavyBox", "wavyPass", "wavyPasses", "wavyFrom", "wavyHas", "wavyAt"];
            wrong.extend(t.plain.iter().filter(|p| !HAS.contains(&p.name.as_str())).map(|p| format!("{}: {}", e.id, p.name)));
            assert!(t.pictures.iter().all(|p| p == "src" || p == "wavyOriginalTexture"), "{}: {:?}", e.id, t.pictures);
            if let Some(to) = &to {
                let name: String = e.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
                std::fs::write(format!("{to}/{name}.{ends}"), &t.text).expect("written");
            }
            told_all += 1;
        }
        assert!(told_all > 100, "{told_all}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every shipped shader effect at rest, at each of its choices, and at
/// numbers thrown for all its settings: a line each, name, setting and
/// fingerprint, written to the file `WAVY_FINGERPRINTS` names.
#[test]
#[ignore = "run by hand"]
fn shader_fingerprints() {
    let packs = shipped();
    let when = When { b: Rect::new(20.0, 10.0, 280.0, 150.0), scale: 1.0, seconds: 1.37, frame: 41.0 };
    let l = Layer::default();
    let mut lines = Vec::new();
    let mut dice = Dice(20_261_223);
    for name in ["Advanced Glow", "Soft Bloom", "Fractal Noise", "Turbulent Displace", "Gradient Ramp", "Flow Gradient", "Duotone", "Cinematic Bars"] {
        let e = packs.effect(name).expect(name);
        let (rest, _) = defaults_by_id(e);
        let mut sets: Vec<(String, Vec<f32>)> = vec![("at rest".into(), rest.clone())];
        let mut at = 0;
        let mut spans = Vec::new();
        for p in crate::packs::parameters(&e.api) {
            let floats = crate::packs::parameter_floats(p);
            let id = crate::packs::text(p.id);
            if p.kind == wavy_sdk::WFX_CHOICE {
                for k in 0..=(p.maximum as i32) {
                    let mut v = rest.clone();
                    v[at] = k as f32;
                    sets.push((format!("{id} {k}"), v));
                }
            }
            if floats == 1 {
                spans.push((at, p.kind, p.minimum, p.maximum.min(p.minimum + 400.0)));
            }
            at += floats;
        }
        for n in 0..40 {
            let mut v = rest.clone();
            for &(at, kind, low, high) in &spans {
                if dice.roll() < 0.6 {
                    let x = low + (high - low) * dice.roll() as f32;
                    v[at] = if kind == wavy_sdk::WFX_CHOICE || kind == wavy_sdk::WFX_BOOL { x.round() as f32 } else { x as f32 };
                }
            }
            sets.push((format!("thrown {n}"), v));
        }
        for (what, values) in sets {
            let mut image = picture(331, 187);
            run_in_place(&mut image, &l, e, &values, when);
            lines.push(format!("{name} | {what} | {:016x}", fingerprint(&image)));
        }
    }
    let file = std::env::var("WAVY_FINGERPRINTS").expect("WAVY_FINGERPRINTS names a file");
    std::fs::write(file, lines.join("\n") + "\n").expect("written");
    println!("{} fingerprints", lines.len());
}

/// Every shipped effect's shader, at rest and at settings thrown: however it is run
/// here, it draws what the machine does, to the bit.
#[test]
fn shipped_shaders_draw_what_the_machine_does() {
    let packs = shipped();
    let mut dice = Dice(20_261_224);
    let (w, h) = (131i32, 57i32);
    let seen = picture(w as usize, h as usize);
    let mut held = 0;
    for e in &packs.effects {
        let Some(program) = &e.program else { continue };
        let (rest, _) = defaults_by_id(e);
        for thrown in 0..5 {
            let mut values = rest.clone();
            let mut at = 0;
            for p in crate::packs::parameters(&e.api) {
                let (floats, x) = (crate::packs::parameter_floats(p), dice.roll() as f32);
                if thrown > 0 && floats == 1 && dice.roll() < 0.6 {
                    let x = p.minimum + (p.maximum.min(p.minimum + 400.0) - p.minimum) * x;
                    values[at] = if p.kind == wavy_sdk::WFX_CHOICE || p.kind == wavy_sdk::WFX_BOOL { x.round() } else { x };
                }
                at += floats;
            }
            for pass in 0..2 {
                let inputs = wavy_core::shader::Inputs { values: values.as_ptr(), value_count: values.len() as i32, seconds: 1.37, frame: 41.0, scale: 1.0, box_: [9.0, 4.0, 110.0, 45.0], depth: 32, pass, passes: 2, raster_width: w, raster_height: h };
                // (`steps`: as where a program can make no instructions.)
                let drawn = |machine: bool, steps: bool| {
                    let mut out = vec![0f32; (w * h * 4) as usize];
                    let (stride, from) = (i64::from(w) * 4, seen.floats().as_ptr());
                    let pictures = wavy_core::shader::Pictures { source: from, source_stride: stride, width: w, height: h, original: from, original_stride: stride, original_width: w, original_height: h, target: out.as_mut_ptr(), target_stride: stride };
                    let run = if machine { wavy_core::shader::interpret } else { wavy_core::shader::run };
                    wavy_core::shader::without_instructions(steps);
                    // SAFETY: pictures as large as they say, the target its own.
                    assert!(unsafe { run(program, &pictures, &inputs, (0, 0), (w, h), crate::wfxs::here()) });
                    wavy_core::shader::without_instructions(false);
                    out
                };
                let truth = drawn(true, false);
                for steps in [false, true] {
                    let same = drawn(false, steps).iter().zip(&truth).all(|(a, b)| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan());
                    assert!(same, "{} at {values:?}, pass {pass}{}", e.id, if steps { ", by steps" } else { "" });
                }
                held += 1;
            }
        }
    }
    assert!(held >= 70, "{held}");
}

/// What each costs over a full HD picture, the best of three.
#[test]
#[ignore = "run by hand"]
fn shader_costs() {
    let packs = shipped();
    let when = When { b: Rect::new(0.0, 0.0, 1920.0, 1080.0), scale: 1.0, seconds: 1.37, frame: 41.0 };
    let l = Layer::default();
    let rows: &[(&str, &[(&str, f32)])] = &[
        ("Advanced Glow", &[("radius", 80.0), ("threshold", 20.0)]),
        ("Soft Bloom", &[("radius", 40.0), ("threshold", 20.0)]),
        ("Fractal Noise", &[("scale", 120.0), ("complexity", 6.0)]),
        ("Turbulent Displace", &[("amount", 80.0), ("size", 120.0), ("complexity", 3.0)]),
        ("Gradient Ramp", &[]),
        ("Flow Gradient", &[]),
        ("Duotone", &[]),
        ("Cinematic Bars", &[]),
    ];
    // WAVY_STEPS: as where a program can make no instructions.
    wavy_core::shader::without_instructions(std::env::var_os("WAVY_STEPS").is_some());
    // WAVY_CARD: on the graphics card, as the program may.
    let on_the_card = std::env::var_os("WAVY_CARD").is_some();
    let mut all = 0.0;
    for (name, settings) in rows {
        let e = packs.effect(name).expect(name);
        let (mut values, at) = defaults_by_id(e);
        for (id, v) in *settings {
            match at.get(*id) {
                Some(&k) => values[k] = *v,
                None => println!("  ({name} has no {id}: {:?})", at.keys().collect::<Vec<_>>()),
            }
        }
        let mut best = f64::MAX;
        let mut mark = 0;
        let bytes = picture(1920, 1080).into_format(Format::Pm8);
        for _ in 0..3 {
            let mut image = bytes.clone();
            crate::card::set_enabled(on_the_card);
            while on_the_card && !e.card.as_ref().is_some_and(|on| crate::card::ready(on, || vec![crate::packs::default_values(&e)])) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let began = std::time::Instant::now();
            if on_the_card {
                let mut run = [crate::packs::on_card(e, &values, (1920, 1080), None, when, 1.0).expect("a drawing")];
                let Store::Bytes(b) = image.store else { unreachable!() };
                let (made, _) = crate::card::draw(&mut run, wavy_gpu::Picture::Bytes(b), 1920, 1080, true).ok().expect("drawn");
                let wavy_gpu::Picture::Bytes(b) = made else { unreachable!() };
                image = Image { width: 1920, height: 1080, format: Format::Pm8, store: Store::Bytes(b) };
            } else {
                run_in_place(&mut image, &l, e, &values, when);
                image = image.into_format(Format::Pm8);
            }
            best = best.min(began.elapsed().as_secs_f64() * 1000.0);
            mark = fingerprint(&image.clone().into_format(Format::F32));
            crate::card::set_enabled(false);
        }
        all += best;
        let p = e.program.as_ref().expect("a program");
        println!("{name:<20} {best:8.1} ms   {} instructions, {} registers ({} KB)   {mark:016x}", p.instructions, p.regs, p.regs / 4);
    }
    println!("{:<20} {all:8.1} ms, {} chains on the card", "together", crate::card::runs());
}

/// What each effect of the packs in `WAVY_FLO_EFFECTS` costs over a full HD
/// picture at its own first settings, on one processor, the best of three; and
/// what it drew, to hold two ways of building them to each other. The .wfxs
/// files that come with the program are packs like the others here.
///
/// `WAVY_ONLY=spinBlur,Twirl`: these alone, by their ids. `WAVY_SET=amount=36,
/// quality=2`: with these settings, where they have them. `WAVY_SIZE=2320x2320`.
/// `WAVY_TIMES=20`: the best of so many. `WAVY_KEEP=<folder>`: what each drew
/// is written there, bytes one after another, to count how far two are apart.
#[test]
#[ignore = "run by hand"]
fn pack_costs() {
    let folder = std::env::var_os("WAVY_FLO_EFFECTS").expect("WAVY_FLO_EFFECTS names their folder");
    let packs = crate::packs::program_packs(Some(std::path::Path::new(&folder)));
    let told = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let only: Option<Vec<String>> = told("WAVY_ONLY").map(|v| v.split(',').map(|id| id.trim().to_string()).collect());
    let set: Vec<(String, f32)> = told("WAVY_SET")
        .map(|v| v.split(',').map(|s| s.split_once('=').expect("setting=value")).map(|(id, v)| (id.trim().to_string(), v.trim().parse().expect("a number"))).collect())
        .unwrap_or_default();
    let (w, h): (usize, usize) = told("WAVY_SIZE").map_or((1920, 1080), |v| {
        let (w, h) = v.split_once('x').expect("1920x1080");
        (w.parse().expect("a width"), h.parse().expect("a height"))
    });
    let times: usize = told("WAVY_TIMES").map_or(3, |v| v.parse().expect("a number"));
    let when = When { b: Rect::new(0.0, 0.0, w as f64, h as f64), scale: 1.0, seconds: 1.37, frame: 41.0 };
    let l = Layer::default();
    let bytes = picture(w, h).into_format(Format::Pm8);
    crate::card::set_enabled(false);
    let _alone = crate::share::join_workers_behind(0.0);
    let (mut all, mut lines) = (0.0, Vec::new());
    for e in packs.effects.iter().filter(|e| only.as_ref().is_none_or(|only| only.contains(&e.id))) {
        let mut values = crate::packs::default_values(e);
        let (_, places) = defaults_by_id(e);
        for (id, v) in &set {
            if let Some(&k) = places.get(id.as_str()) {
                values[k] = *v;
            }
        }
        let (mut best, mut mark) = (f64::MAX, 0);
        for turn in 0..times {
            let mut image = bytes.clone();
            let began = std::time::Instant::now();
            run_in_place(&mut image, &l, e, &values, when);
            let image = image.into_format(Format::Pm8);
            best = best.min(began.elapsed().as_secs_f64() * 1000.0);
            if let (0, Some(folder), Store::Bytes(b)) = (turn, told("WAVY_KEEP"), &image.store) {
                std::fs::write(std::path::Path::new(&folder).join(format!("{}.raw", e.id.replace('/', "-"))), b).expect("written");
            }
            mark = fingerprint(&image.into_format(Format::F32));
        }
        all += best;
        let where_else = if e.card.is_some() { "" } else { "   (not on the card)" };
        lines.push((best, format!("{:<28} {best:8.1} ms   {mark:016x}{where_else}", e.id)));
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines.iter().for_each(|l| println!("{}", l.1));
    println!("{:<28} {all:8.1} ms, {} effects", "together", lines.len());
}

/// How long the card takes to make each shader ready, and to draw it over a
/// full HD picture the first, second and third time. `WAVY_ALL`: to make ready
/// every effect there is.
#[test]
#[ignore = "run by hand"]
fn shader_card_starts() {
    let began = std::time::Instant::now();
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    println!("{} up in {:.0} ms", card.description(), began.elapsed().as_secs_f64() * 1000.0);
    // Every effect there is, and what each alone took: the longest last.
    if let (Some(packs), true) = (crate::cut_tests::packs(), std::env::var_os("WAVY_ALL").is_some()) {
        let mut took: Vec<(f64, &str)> = Vec::new();
        for e in packs.effects.iter().filter(|e| !e.shader.is_empty()) {
            let shader = wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader));
            let began = std::time::Instant::now();
            assert_eq!(card.problem(&shader), None, "{}", e.id);
            took.push((began.elapsed().as_secs_f64() * 1000.0, &e.id));
        }
        took.sort_by(|a, b| a.0.total_cmp(&b.0));
        took.iter().for_each(|(ms, id)| println!("{ms:9.1} ms   {id}"));
        println!("{:9.1} ms   all {}", took.iter().map(|t| t.0).sum::<f64>(), took.len());
        return;
    }
    let packs = shipped();
    let image = picture(1920, 1080);
    for name in ["Advanced Glow", "Soft Bloom", "Fractal Noise", "Turbulent Displace", "Gradient Ramp", "Flow Gradient", "Duotone", "Cinematic Bars"] {
        let e = packs.effect(name).expect(name);
        let (values, _) = defaults_by_id(e);
        let context = crate::packs::context_for(32, Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0, 1.0, 30.0, None);
        let rounds = crate::packs::shader_rounds(e, &values, &context);
        let began = std::time::Instant::now();
        let shader = e.card.as_ref().expect("a shader for the card").shader();
        let problem = card.problem(shader);
        let made = began.elapsed().as_secs_f64() * 1000.0;
        let uniforms = wavy_gpu::Uniforms { values, depth: 32, seconds: 1.0, frame: 30.0, scale: 1.0, box_: [0.0, 0.0, 1920.0, 1080.0] };
        let times: Vec<String> = (0..4)
            .map(|_| {
                let began = std::time::Instant::now();
                let done = card.run(shader.text(), image.floats(), 1920, 1080, &uniforms, rounds);
                format!("{:.1}{}", began.elapsed().as_secs_f64() * 1000.0, if done.is_ok() { "" } else { " failed" })
            })
            .collect();
        println!("{name:<20} ready in {made:6.1} ms ({}), {rounds} rounds drawn in {} ms", problem.as_deref().unwrap_or("taken"), times.join(", "));
    }
}

/// How far two 8-bit premultiplied pictures lie apart: the most a channel
/// does, and the shares of them more than none, one and four steps apart.
fn apart(a: &Image, b: &Image) -> (u8, [f64; 3]) {
    let (Store::Bytes(a), Store::Bytes(b)) = (&a.store, &b.store) else { panic!("bytes") };
    assert_eq!(a.len(), b.len());
    let (mut most, mut counts) = (0u8, [0usize; 3]);
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        most = most.max(d);
        for (count, over) in counts.iter_mut().zip([0u8, 1, 4]) {
            *count += usize::from(d > over);
        }
    }
    (most, counts.map(|n| n as f64 / a.len().max(1) as f64))
}

/// A step drawn by the card over 8-bit premultiplied pixels, into the same.
fn on_the_card(card: &wavy_gpu::Card, image: &Image, work: wavy_gpu::Work) -> Option<Image> {
    on_the_card_in(card, image, work, false)
}

fn on_the_card_in(card: &wavy_gpu::Card, image: &Image, work: wavy_gpu::Work, halves: bool) -> Option<Image> {
    let Store::Bytes(b) = &image.store else { panic!("bytes") };
    let step = wavy_gpu::Step { work, through: 1.0, expected: None, halves, exact: false, seen: None };
    match card.chain(wavy_gpu::Picture::Bytes(b.clone()), image.width, image.height, &[step], true) {
        Ok((wavy_gpu::Picture::Bytes(b), _)) => Some(Image { width: image.width, height: image.height, format: Format::Pm8, store: Store::Bytes(b) }),
        _ => None,
    }
}

/// The program's own blur, glow and shadow on the card are the processor's:
/// at the picture's own size and on a smaller copy, both ways and one, close
/// to the edges, moved between pixels, alone.
#[test]
fn own_blurs_on_the_card() {
    let Some(card) = wavy_gpu::card().filter(|c| c.blurs()) else { return eprintln!("no card for blurs") };
    let mut looked = 0;
    for (w, h) in [(331usize, 187usize), (64, 400), (700, 520), (5, 3)] {
        let given = picture(w, h).into_format(Format::Pm8);
        for radius in [0.4, 3.0, 11.0, 26.0, 60.0, 190.0] {
            for (name, settings) in [
                ("Gaussian Blur", r#"{}"#),
                ("Gaussian Blur", r#"{"dimensions": 1}"#),
                ("Gaussian Blur", r#"{"dimensions": 2}"#),
                ("Glow", r#"{}"#),
                ("Drop Shadow", r#"{}"#),
                ("Drop Shadow", r##"{"color": "#ff8020", "opacity": 63, "direction": 211, "distance": 17.3}"##),
                ("Drop Shadow", r#"{"direction": 0, "distance": 0}"#),
                ("Drop Shadow", r#"{"direction": 40, "distance": 9.5, "shadowOnly": true}"#),
            ] {
                let mut l = Layer::default();
                match name {
                    "Gaussian Blur" => l.blur = radius,
                    "Glow" => l.glow = radius,
                    _ => l.shadow = radius,
                }
                let doc = wavy_core::json::parse(settings.as_bytes());
                l.surface_effects.insert(name, wavy_core::project::Json::read(&doc, doc.root()));
                let scale = 1.25;
                let soft = crate::effects::own_soft(&l, name, scale, false, w as i32, h as i32).expect("for the card");
                let there = on_the_card(card, &given, wavy_gpu::Work::Soft(soft)).expect("drawn");
                let mut here = given.clone();
                crate::effects::own_pass(&mut here, &l, name, scale, false, Rect::new(0.0, 0.0, w as f64, h as f64));
                let (most, share) = apart(&here.into_format(Format::Pm8), &there);
                // (Its passes go by half floats: a value between two bytes falls to
                // the other one now and then, never further.)
                assert!(most <= 1 && share[0] < 0.03, "{name} {settings} {radius} over {w}x{h}: {most} apart, {:.3}% of it", share[0] * 100.0);
                looked += 1;
            }
        }
    }
    assert_eq!(looked, 4 * 6 * 8);
}

/// What the card draws each effect in over a full HD picture at its own first settings,
/// and how long the whole of it is waited for, there and back: the best of `WAVY_TIMES`, by
/// the way to the card that `WAVY_FLO_CARD` says.
#[test]
#[ignore = "run by hand"]
fn card_costs() {
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    let Some(packs) = crate::cut_tests::packs() else { return };
    let only = std::env::var("WAVY_ONLY").ok();
    let times = std::env::var("WAVY_TIMES").ok().and_then(|t| t.parse().ok()).unwrap_or(5);
    let given = picture(1920, 1080).into_format(Format::Pm8);
    let Store::Bytes(bytes) = &given.store else { panic!("bytes") };
    let b = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let (mut lines, mut all) = (Vec::new(), [0.0; 2]);
    let mut costs = |name: &str, step: wavy_gpu::Step| {
        // (Another picture each time: what one came to before is not drawn again.)
        let mut best = [f64::MAX; 2];
        let mut bytes = bytes.clone();
        for turn in 0..times {
            bytes[..4].copy_from_slice(&[turn as u8, 0, 0, 255]);
            let began = std::time::Instant::now();
            let (made, took) = card.chain(wavy_gpu::Picture::Bytes(bytes), 1920, 1080, std::slice::from_ref(&step), true).ok().expect("drawn");
            best = [best[0].min(took.steps[0]), best[1].min(began.elapsed().as_secs_f64() * 1000.0)];
            let wavy_gpu::Picture::Bytes(back) = made else { panic!("bytes") };
            bytes = back;
        }
        all = [all[0] + best[0], all[1] + best[1]];
        lines.push((best[0], format!("{name:<30} {:8.3} ms drawn, {:8.3} ms in all", best[0], best[1])));
    };
    for e in packs.effects.iter().filter(|e| !e.shader.is_empty() && only.as_ref().is_none_or(|o| *o == e.id)) {
        let shader = wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader));
        assert_eq!(card.problem(&shader), None, "{}", e.id);
        let values = crate::packs::default_values(e);
        let context = crate::packs::context_for(32, b, 1.0, 1.37, 41.0, None);
        let rounds = if values.len() > 256 { 0 } else { crate::packs::shader_rounds(e, &values, &context) };
        if rounds < 1 {
            continue;
        }
        let uniforms = wavy_gpu::Uniforms { values, depth: 32, seconds: 1.37, frame: 41.0, scale: 1.0, box_: [0.0, 0.0, 1920.0, 1080.0] };
        costs(&e.id, wavy_gpu::Step { work: wavy_gpu::Work::Shader { shader, uniforms, rounds, part: None }, through: 1.0, expected: None, halves: false, exact: false, seen: None });
    }
    if only.is_none() {
        for (k, name) in ["Gaussian Blur", "Glow", "Drop Shadow"].into_iter().enumerate() {
            let mut l = Layer::default();
            *[&mut l.blur, &mut l.glow, &mut l.shadow][k] = 40.0;
            l.surface_effects.insert(name, wavy_core::project::Json::Object(wavy_core::project::Object::new()));
            let soft = crate::effects::own_soft(&l, name, 1.0, false, 1920, 1080).expect("for the card");
            costs(name, wavy_gpu::Step { work: wavy_gpu::Work::Soft(soft), through: 1.0, expected: None, halves: false, exact: false, seen: None });
        }
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines.iter().for_each(|l| println!("{}", l.1));
    println!("{:<30} {:8.1} ms drawn, {:8.1} ms in all, {} effects by {}", "together", all[0], all[1], lines.len(), card.description());
}

/// Every effect the card may draw, drawn by it at settings thrown, and the program's own
/// blurs: in floats, one picture after another into the file `WAVY_KEEP` names, and what
/// each is into the same with ".txt" -- to hold two ways to the card to one another
/// (`WAVY_FLO_CARD`), pixel for pixel.
#[test]
#[ignore = "run by hand"]
fn card_pictures_kept() {
    use std::io::Write;
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    let Some(packs) = crate::cut_tests::packs() else { return };
    let to = std::env::var("WAVY_KEEP").expect("WAVY_KEEP names a file");
    let (mut all, mut names) = (std::io::BufWriter::new(std::fs::File::create(&to).expect("a file")), Vec::new());
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(4);
    let mut keep = |name: String, given: &Image, step: wavy_gpu::Step| {
        let Store::Bytes(b) = &given.store else { panic!("bytes") };
        let made = card.chain(wavy_gpu::Picture::Bytes(b.clone()), given.width, given.height, &[step], false);
        let Ok((wavy_gpu::Picture::Floats(f), _)) = made else { panic!("{name}: not drawn") };
        f.iter().for_each(|v| all.write_all(&v.to_le_bytes()).expect("written"));
        names.push(format!("{name}\t{}\t{}", given.width, given.height));
    };
    let given = picture(203, 117).into_format(Format::Pm8);
    for e in packs.effects.iter().filter(|e| !e.shader.is_empty()) {
        let shader = wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader));
        assert_eq!(card.problem(&shader), None, "{}", e.id);
        let mut dice = Dice(20_261_227);
        for (what, values) in settings_of(e, &mut dice, throws) {
            let b = Rect::new(8.0, 5.0, 185.0, 101.0);
            let mut context = crate::packs::context_for(32, b, 1.0, 1.37, 41.0, None);
            (context.raster_width, context.raster_height) = (given.width, given.height);
            let rounds = if values.len() > 256 { 0 } else { crate::packs::shader_rounds(e, &values, &context) };
            if rounds < 1 {
                continue;
            }
            let uniforms = wavy_gpu::Uniforms { values, depth: 32, seconds: 1.37, frame: 41.0, scale: 1.0, box_: [b.x as f32, b.y as f32, b.w as f32, b.h as f32] };
            let work = wavy_gpu::Work::Shader { shader: shader.clone(), uniforms, rounds, part: None };
            keep(format!("{} {what}", e.id), &given, wavy_gpu::Step { work, through: 1.0, expected: None, halves: false, exact: true, seen: None });
        }
    }
    for (k, name) in ["Gaussian Blur", "Glow", "Drop Shadow"].into_iter().enumerate() {
        for radius in [3.0, 26.0, 60.0] {
            let mut l = Layer::default();
            *[&mut l.blur, &mut l.glow, &mut l.shadow][k] = radius;
            l.surface_effects.insert(name, wavy_core::project::Json::Object(wavy_core::project::Object::new()));
            let soft = crate::effects::own_soft(&l, name, 1.0, false, given.width, given.height).expect("for the card");
            keep(format!("{name} {radius}"), &given, wavy_gpu::Step { work: wavy_gpu::Work::Soft(soft), through: 1.0, expected: None, halves: false, exact: true, seen: None });
        }
    }
    println!("{} pictures by {}", names.len(), card.description());
    std::fs::write(to + ".txt", names.join("\n")).expect("written");
}

/// The effects of the packs that work on the processor and carry a shader
/// besides: whether the card takes it, how far its picture is from the
/// processor's in the 8 bits both end in, over many settings, sizes, places
/// and moments; `*` marks those that say the two are the same (WFX_CARD).
/// `WAVY_SURVEY` names the file it goes to, `WAVY_ONLY` one effect,
/// `WAVY_THROWS` how many settings are thrown for each, `WAVY_SEED` other
/// ones, `WAVY_SIZE` (1920x1080) another picture, `WAVY_PART` (2/3) a share
/// of the effects; `WAVY_SHOW` tells every setting the two draw apart.
///
/// It fails where one marked draws apart by more than a pixel at an edge here
/// and there: such an effect is by_process().
#[test]
#[ignore = "run by hand"]
fn shader_native_survey() {
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    let packs = crate::packs::Packs::load(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/release/effects")));
    let only = std::env::var("WAVY_ONLY").ok();
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(24);
    let l = Layer::default();
    let mut lines = Vec::new();
    let sizes = match std::env::var("WAVY_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))) {
        Some(size) => vec![size],
        None => vec![(331, 187), (120, 333), (257, 64)],
    };
    let pictures: Vec<Image> = sizes.into_iter().map(|(w, h)| picture(w, h).into_format(Format::Pm8)).collect();
    let (part, parts) = std::env::var("WAVY_PART").ok().and_then(|s| s.split_once('/').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).unwrap_or((1, 1));
    let mut too_far = Vec::new();
    for e in packs.effects.iter().skip(part - 1).step_by(parts) {
        if e.api.process.is_none() || e.shader.is_empty() || only.as_ref().is_some_and(|o| *o != e.id) {
            continue;
        }
        let marked = if e.api.flags & wavy_sdk::WFX_CARD != 0 { "*" } else { " " };
        let shader = wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader));
        if let Some(why) = card.problem(&shader) {
            lines.push(format!("{marked}{} | REFUSED | {}", e.id, why.lines().next().unwrap_or("")));
            continue;
        }
        let mut dice = Dice(std::env::var("WAVY_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(20_261_224));
        let (mut worst, mut worst_what) = (0u8, String::new());
        let mut shares = [0f64; 3];
        let (mut looked, mut left, mut over_one, mut over_four) = (0, 0, 0, 0);
        for (n, (what, values)) in settings_of(e, &mut dice, throws).into_iter().enumerate() {
            let given = &pictures[n % pictures.len()];
            let (w, h) = (f64::from(given.width), f64::from(given.height));
            // Its box inside the picture, over it, or past its edges.
            let b = match n / 3 % 3 {
                0 => Rect::new(20.0, 10.0, w - 41.0, h - 23.0),
                1 => Rect::new(0.0, 0.0, w, h),
                _ => Rect::new(-13.5, -7.25, w + 30.0, h + 11.0),
            };
            let (scale, frame) = ([1.0, 0.5, 1.7][n % 3], [41.0, 0.0, 237.0, 1.0, 1290.0][n % 5]);
            let when = When { b, scale, seconds: frame / 30.0, frame };
            let mut context = crate::packs::context_for(32, b, scale, when.seconds, when.frame, None);
            (context.raster_width, context.raster_height) = (given.width, given.height);
            let rounds = if values.len() > 256 { 0 } else { crate::packs::shader_rounds(e, &values, &context) };
            if rounds < 1 {
                left += 1;
                continue;
            }
            let uniforms = wavy_gpu::Uniforms {
                values: values.clone(),
                depth: 32,
                seconds: when.seconds as f32,
                frame: when.frame as f32,
                scale: scale as f32,
                box_: [b.x as f32, b.y as f32, b.w as f32, b.h as f32],
            };
            let there = on_the_card(card, given, wavy_gpu::Work::Shader { shader: shader.clone(), uniforms, rounds, part: None }).expect("drawn");
            let mut here = given.clone();
            run_in_place(&mut here, &l, e, &values, when);
            let (most, share) = apart(&here.into_format(Format::Pm8), &there);
            looked += 1;
            if share[1] > 1e-4 && std::env::var("WAVY_SHOW").is_ok() {
                let rest = defaults_by_id(e).0;
                let set: Vec<String> = values.iter().zip(&rest).enumerate().filter(|(_, (v, r))| v != r).map(|(k, (v, _))| format!("{k}={v}")).collect();
                println!("{}: {what} scale {scale} frame {frame} box {b:?} over {w}x{h}: most {most}, {:.4}% by over 1; {}", e.id, share[1] * 100.0, set.join(" "));
            }
            over_one += usize::from(most > 1);
            over_four += usize::from(most > 4);
            if most > worst {
                (worst, worst_what) = (most, format!("{what} over {w}x{h}"));
            }
            for (s, now) in shares.iter_mut().zip(share) {
                *s = s.max(now);
            }
        }
        if marked == "*" && (shares[1] > 5e-3 || shares[2] > 2e-4) {
            too_far.push(e.id.clone());
        }
        lines.push(format!(
            "{marked}{} | worst {worst} ({worst_what}) | at most {:.3}% apart, {:.4}% by over 1, {:.4}% by over 4 | {over_one} over 1, {over_four} over 4 of {looked} | left {left}",
            e.id,
            shares[0] * 100.0,
            shares[1] * 100.0,
            shares[2] * 100.0
        ));
    }
    let text = lines.join("\n") + "\n";
    match std::env::var("WAVY_SURVEY") {
        Ok(file) => std::fs::write(file, text).expect("written"),
        Err(_) => println!("{text}"),
    }
    assert!(too_far.is_empty(), "marked WFX_CARD, but drawn apart: {too_far:?}");
}

/// Every step of 8 bits in even patches, in grey and in one channel, whole and
/// half clear: where a value that is a hair off falls to the other side of a
/// threshold, a whole patch turns.
fn patches(width: usize, height: usize) -> Image {
    let mut floats = Vec::with_capacity(width * height * 4);
    let across = width.div_ceil(7);
    for y in 0..height {
        for x in 0..width {
            let k = y / 7 * across + x / 7;
            let v = (k % 256) as f32 / 255.0;
            let rgb = match k / 256 % 4 {
                0 => [v, v, v],
                1 => [v, 0.4, 0.8],
                2 => [0.2, v, 0.6],
                _ => [1.0 - v, v, 1.0],
            };
            floats.extend_from_slice(&[rgb[0], rgb[1], rgb[2], if k / 1024 % 2 == 1 { 0.6 } else { 1.0 }]);
        }
    }
    Image { width: width as i32, height: height as i32, format: Format::F32, store: Store::Floats(floats) }
}

/// Soft shapes: what is there comes and goes by every step of 8 bits, over
/// colours that turn, in patches and in one sweep.
fn soft_shapes(width: usize, height: usize) -> Image {
    let mut floats = Vec::with_capacity(width * height * 4);
    let across = width.div_ceil(5);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let far = ((x % 61) as f32 - 30.0).hypot((y % 47) as f32 - 23.0);
            let there = match y * 4 / height {
                0 => ((y / 5 * across + x / 5) % 256) as f32 / 255.0,
                1 => u,
                _ => ((22.0 - far) / 14.0).clamp(0.0, 1.0),
            };
            floats.extend_from_slice(&[0.5 + 0.5 * (u * 9.0).sin(), 0.5 + 0.5 * (v * 7.0 + u * 3.0).cos(), 0.2 + 0.8 * (x % 61) as f32 / 61.0, there]);
        }
    }
    Image { width: width as i32, height: height as i32, format: Format::F32, store: Store::Floats(floats) }
}

/// How far an effect's picture is from its own where the card keeps half floats
/// between its rounds and before them: `#` marks those that say it is as good
/// (WFX_HALVES). `WAVY_SURVEY`, `WAVY_ONLY`, `WAVY_THROWS`, `WAVY_SEED` as above.
#[test]
#[ignore = "run by hand"]
fn shader_halves_survey() {
    let Some(card) = wavy_gpu::card() else { return println!("no card") };
    let packs = crate::packs::Packs::load(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/release/effects")));
    let only = std::env::var("WAVY_ONLY").ok();
    let throws = std::env::var("WAVY_THROWS").ok().and_then(|t| t.parse().ok()).unwrap_or(24);
    let pictures: Vec<Image> = [picture(331, 187), patches(331, 187), soft_shapes(331, 187), picture(120, 333), patches(257, 160), soft_shapes(257, 160)].into_iter().map(|p| p.into_format(Format::Pm8)).collect();
    let (mut lines, mut too_far) = (Vec::new(), Vec::new());
    for e in &packs.effects {
        let Some(on) = e.card.as_ref().filter(|_| only.as_ref().is_none_or(|o| *o == e.id)) else { continue };
        let marked = e.api.flags & wavy_sdk::WFX_HALVES != 0;
        if card.problem(on.shader()).is_some() {
            continue;
        }
        let mut dice = Dice(std::env::var("WAVY_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(20_261_225));
        let (mut worst, mut shares, mut looked, mut most_rounds, mut over) = ([0u8; 3], [0f64; 3], 0, 0, 0);
        for (n, (_, values)) in settings_of(e, &mut dice, throws).into_iter().enumerate() {
            for (kind, given) in pictures.iter().enumerate().skip(n % 2 * 3).take(3) {
                let (w, h) = (f64::from(given.width), f64::from(given.height));
                let b = if n / 2 % 2 == 0 { Rect::new(0.0, 0.0, w, h) } else { Rect::new(-13.5, -7.25, w + 30.0, h + 11.0) };
                let (scale, frame) = ([1.0, 0.5, 1.7][n % 3], [41.0, 0.0, 237.0, 1.0, 1290.0][n % 5]);
                let mut context = crate::packs::context_for(32, b, scale, frame / 30.0, frame, None);
                (context.raster_width, context.raster_height) = (given.width, given.height);
                let rounds = if values.len() > 256 { 0 } else { crate::packs::shader_rounds(e, &values, &context) };
                if rounds < 1 {
                    continue;
                }
                let uniforms = wavy_gpu::Uniforms {
                    values: values.clone(),
                    depth: 32,
                    seconds: (frame / 30.0) as f32,
                    frame: frame as f32,
                    scale: scale as f32,
                    box_: [b.x as f32, b.y as f32, b.w as f32, b.h as f32],
                };
                let drawn = |halves: bool| on_the_card_in(card, given, wavy_gpu::Work::Shader { shader: on.shader().clone(), uniforms: uniforms.clone(), rounds, part: None }, halves).expect("drawn");
                let (most, share) = apart(&drawn(false), &drawn(true));
                (worst[kind % 3], shares[kind % 3]) = (worst[kind % 3].max(most), shares[kind % 3].max(share[1]));
                (looked, most_rounds, over) = (looked + 1, most_rounds.max(rounds), over + usize::from(most > 1));
            }
        }
        if marked && (worst.iter().any(|&w| w > 2) || shares.iter().any(|&s| s > 1e-3)) {
            too_far.push(e.id.clone());
        }
        lines.push(format!(
            "{}{} | {} rounds | picture {} apart, {:.4}% by over 1 | patches {} apart, {:.4}% by over 1 | soft {} apart, {:.4}% by over 1 | {over} of {looked} over 1",
            if marked { "#" } else { " " },
            e.id,
            most_rounds,
            worst[0],
            shares[0] * 100.0,
            worst[1],
            shares[1] * 100.0,
            worst[2],
            shares[2] * 100.0
        ));
    }
    let text = lines.join("\n") + "\n";
    match std::env::var("WAVY_SURVEY") {
        Ok(file) => std::fs::write(file, text).expect("written"),
        Err(_) => println!("{text}"),
    }
    assert!(too_far.is_empty(), "marked WFX_HALVES, but drawn apart: {too_far:?}");
}
