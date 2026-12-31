//! What there is, told by the program itself. The figures and the lists on the page people read (public/README.md and
//! public/EFFECTS.md, made by tools/halaman) come from this, so that they are counted and never guessed:
//!
//!   WAVY_FLO_CATALOG=<file.json> WAVY_FLO_EFFECTS=<the effects folder of what is given out>
//!     cargo test --release --offline -p wavy_app -- --ignored --exact catalog::what_there_is

use wavy_core::project::{settings, write_object_text, Object, BLEND_MODES};
use wavy_core::{camera, edit};
use wavy_render::packs;
use wavy_sdk::{WFX_BUTTON, WFX_DATA, WFX_GROUP, WFX_GROUP_END};

/// As JSON has a text.
fn quoted(t: &str) -> String {
    let mut out = String::from("\"");
    for c in t.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn list<T>(of: impl IntoIterator<Item = T>, each: impl Fn(T) -> String) -> String {
    format!("[{}]", of.into_iter().map(each).collect::<Vec<_>>().join(", "))
}

fn as_saved(o: Object) -> String {
    let mut text = Vec::new();
    write_object_text(&o, true, &mut text);
    String::from_utf8_lossy(&text).into_owned()
}

/// The names by their groups, in the order they come.
fn grouped(names: Vec<(String, String)>) -> String {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (group, name) in names {
        match groups.iter_mut().find(|g| g.0 == group) {
            Some(g) => g.1.push(name),
            None => groups.push((group, vec![name])),
        }
    }
    list(groups, |(group, names)| format!("{{\"group\": {}, \"names\": {}}}", quoted(&group), list(names, |n| quoted(&n))))
}

#[test]
#[ignore = "writes the lists the page is made from"]
fn what_there_is() {
    let packs = packs::program_packs(None);
    // A setting: anything under an effect's heading that has a value.
    let settings_of = |id: &str| -> Vec<(String, String)> {
        let own = settings::of(settings::kind_of(id));
        if !own.is_empty() {
            return own.iter().map(|s| (s.label.to_string(), s.help.to_string())).collect();
        }
        let Some(e) = packs.effect(id) else { return Vec::new() };
        let all = packs::parameters(&e.api);
        let kept = all.iter().enumerate().filter(|(_, p)| ![WFX_DATA, WFX_BUTTON, WFX_GROUP, WFX_GROUP_END].contains(&p.kind));
        kept.map(|(i, p)| (crate::effects::text(p.label), packs::help(e, i))).collect()
    };
    let mut held = 0;
    let effects = list(crate::effects::browser_categories(), |(category, effects)| {
        let each = list(effects, |(name, id)| {
            let card = !settings::of(settings::kind_of(&id)).is_empty() || packs.effect(&id).is_some_and(|e| e.card.is_some());
            let settings = list(settings_of(&id), |(label, help)| format!("[{}, {}]", quoted(&label), quoted(&help)));
            format!("\n    {{\"name\": {}, \"id\": {}, \"card\": {card}, \"settings\": {settings}}}", quoted(&name), quoted(&id))
        });
        format!("\n  {{\"category\": {}, \"effects\": {each}}}", quoted(&category))
    });
    for (_, effects) in crate::effects::browser_categories() {
        held += effects.len();
    }
    let mut s = crate::app::State::for_tests();
    let commands = crate::menus::command_list(&mut s).len() - held;
    let all: Vec<_> = edit::built_in_text_animation_presets().into_iter().filter(|p| p.text("name").to_string() != "Blank").collect();
    let animations = all.iter().map(|p| (p.text("group").to_string(), p.text("name").to_string())).collect();
    let presets = crate::presets::own_presets().into_iter().map(|p| (p.group.to_string(), p.name)).collect();
    let words = |of: Vec<&str>| list(of, quoted);
    let told = [
        ("version", quoted(env!("CARGO_PKG_VERSION"))),
        ("effects", effects),
        ("commands", commands.to_string()),
        ("shortcuts", crate::keymap::BINDINGS.len().to_string()),
        ("textAnimations", grouped(animations)),
        // (As they are saved in a layer: what tools/halaman draws them from.)
        ("textAnimationSettings", list(all, as_saved)),
        ("animationPresets", grouped(presets)),
        ("blendModes", words(BLEND_MODES.iter().map(|b| b.1).collect())),
        ("shapeModifiers", list(wavy_render::modifiers::MODIFIERS.iter(), |m| format!("[{}, {}]", quoted(m.name), quoted(m.what)))),
        ("soundEffects", list(wavy_media::soundfx::KINDS.iter(), |k| format!("[{}, {}]", quoted(k.name), quoted(k.help)))),
        ("cameraMoves", words(camera::CAMERA_MOVES.iter().map(|m| m.name).collect())),
        ("cameraShakes", words(camera::SHAKE_STYLES.to_vec())),
        ("lights", words(edit::LIGHT_KINDS.to_vec())),
        ("particles", words(edit::PARTICLE_PRESETS.to_vec())),
        ("expressionControls", words(edit::EXPRESSION_CONTROL_KINDS.to_vec())),
        ("expressionNames", words(wavy_core::expr::GLOBALS.iter().map(|g| g.0).collect())),
        ("labels", words(edit::LABEL_COLOURS.iter().map(|l| l.0).collect())),
        ("pictures", words(wavy_media::images::import_image_suffixes())),
        ("videos", words(wavy_media::images::import_video_suffixes())),
        ("sounds", words(wavy_media::images::import_audio_suffixes())),
        ("models", words(wavy_render::model::SUFFIXES.to_vec())),
    ];
    let json = format!("{{\n{}\n}}\n", told.iter().map(|(name, is)| format!("{}: {is}", quoted(name))).collect::<Vec<_>>().join(",\n"));
    match std::env::var_os("WAVY_FLO_CATALOG") {
        Some(to) => std::fs::write(to, json).expect("written"),
        None => println!("{json}"),
    }
}
