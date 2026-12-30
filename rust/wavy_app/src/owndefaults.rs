//! An effect's own default (Save as Default, in the menu of its heading in Effect Setting):
//! what a new one of it starts with in every project, in place of what the program starts it
//! with, and what Reset takes it back to. Each is kept as a small project of one layer that
//! has the effect: it is read and written as every project is, and one of an older version
//! opens as those do.
//!
//! A script's effects start as the program has them: what it sets then is reckoned from there.

use std::path::PathBuf;
use std::sync::Arc;

use wavy_core::edit::{self, EffectCopy};
use wavy_core::project::{self, new_id, settings, write_project, Json, Layer, Property, Scene, Wtf8};
use wavy_render::packs;
use wavy_sdk::WFX_DATA;

use crate::app::State;
use crate::effectsetting::{title, CONTROLS};

/// These have none: what they are set to is of the layer they are on, its letters, its pins,
/// what was drawn on it.
const OF_ITS_LAYER: [&str; 4] = ["Text-Animation", CONTROLS, "Sway", "liquify"];

/// Where they are kept. (In a test nowhere, unless it says so: the others are of effects as
/// the program starts them.)
fn folder() -> Option<PathBuf> {
    #[cfg(test)]
    return tests::FOLDER.with_borrow(Clone::clone);
    #[cfg(not(test))]
    Some(wavy_script::places::kept().join("Effect Defaults"))
}

fn file_of(kind: &str) -> Option<PathBuf> {
    let name: String = kind.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '-' } else { c }).collect();
    Some(folder()?.join(format!("{name}.wavyflo")))
}

/// Whether the effect `name` may have one.
pub fn may_have(name: &str) -> bool {
    !OF_ITS_LAYER.contains(&settings::kind_of(name))
}

/// Whether it has.
pub fn has(name: &str) -> bool {
    may_have(name) && file_of(settings::kind_of(name)).is_some_and(|f| f.is_file())
}

/// What the effect `name`, whichever of its kind, starts with, where the person said so.
pub fn of(name: &str) -> Option<EffectCopy> {
    let kind = settings::kind_of(name);
    let bytes = std::fs::read(file_of(kind).filter(|_| may_have(kind))?).ok()?;
    let holder = project::read_project(&bytes).ok()?;
    let l = holder.layers.first().filter(|l| edit::effect_present(l, kind))?;
    let mut own = edit::copy_effects(l, &[kind.to_string()], &[]).pop()?;
    own.from = Wtf8::new();
    Some(own)
}

/// `own` given to the effect `name` that `l` has: over what it is set to, so that what `own`
/// says nothing of -- a layer it was given, a control newer than it -- stays.
pub fn put(l: &mut Layer, own: &EffectCopy, name: &str) {
    let mut own = own.named(name);
    own.hidden = l.hidden_effects.bool_or(name, false);
    let mut set = l.surface_effects.get(name).and_then(Json::as_object).cloned().unwrap_or_default();
    for m in own.settings.as_ref().and_then(Json::as_object).map_or(&[][..], |o| o.members()) {
        set.insert(&m.key.to_str(), m.value.clone());
    }
    own.settings = (!set.is_empty()).then_some(Json::Object(set));
    edit::paste_effect_copy(l, &own);
}

/// New ones of the effect `name` start as that of layer `li` is at the playhead.
pub fn save(s: &mut State, li: usize, name: &str) {
    let called = title(settings::kind_of(name));
    s.status = match write(s, li, name) {
        Ok(()) => format!("A new {called} starts like this one from now on, in every project."),
        Err(why) => format!("The default of {called} could not be kept: {why}"),
    };
}

/// And as the program has it again.
pub fn forget(s: &mut State, name: &str) {
    let kind = settings::kind_of(name);
    if let Some(file) = file_of(kind).filter(|f| f.is_file()) {
        s.status = match std::fs::remove_file(file) {
            Ok(()) => format!("A new {} starts as Wavy-Flo has it again.", title(kind)),
            Err(e) => format!("The default of {} could not be removed: {e}", title(kind)),
        };
    }
}

fn write(s: &State, li: usize, name: &str) -> Result<(), String> {
    let kind = settings::kind_of(name);
    let l = s.scene.layers.get(li).filter(|l| edit::effect_present(l, name)).ok_or("the layer has none")?;
    let mut own = edit::copy_effects(l, &[name.to_string()], &[]).pop().ok_or("the layer has none")?.named(kind);
    (own.hidden, own.from) = (false, Wtf8::new());
    // What moves is kept as it stands now: keyframes are of this one's time.
    let now = s.scene.frame - l.start;
    for p in own.curves.iter_mut().map(|c| &mut c.1).chain(own.fixed.iter_mut().map(|f| &mut f.1)) {
        *p = Property::with_base(p.keyed_at(now));
    }
    if let Some(Json::Object(set)) = &mut own.settings {
        // Not the layers it was given, which no other project has...
        let layer = |v: &Json| matches!(v, Json::String(t) if !t.is_empty() && s.scene.layers.iter().any(|l| l.id == *t));
        let given: Vec<String> = set.members().iter().filter(|m| layer(&m.value)).map(|m| m.key.to_string()).collect();
        for id in given {
            set.remove(&id);
            if let Some(place) = id.strip_suffix("/layer") {
                set.remove(place);
            }
        }
        // ...nor what was worked out for this one: of what effects keep so, a LUT alone is a look.
        for p in packs::program_packs(None).effect(kind).map_or(&[][..], |e| packs::parameters(&e.api)) {
            // SAFETY: a pack's own description, its strings its statics.
            let id = if p.id.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p.id) }.to_string_lossy().into_owned() };
            if p.kind == WFX_DATA && id != "lut" {
                set.remove(&id);
            }
        }
    }
    let mut carrier = Layer::default();
    (carrier.id, carrier.kind, carrier.name) = (new_id(), l.kind.clone(), Wtf8::from(title(kind).as_str()));
    edit::paste_effect_copy(&mut carrier, &own);
    let holder = Scene { layers: vec![Arc::new(carrier)], ..Scene::default() };
    let file = file_of(kind).ok_or("there is no folder for it")?;
    // Beside it first, so that a failed write leaves the one there was.
    let part = file.with_extension("wavyflo.saving");
    let to = file.parent().ok_or("there is no folder for it")?;
    std::fs::create_dir_all(to).and_then(|()| std::fs::write(&part, write_project(&holder, false))).and_then(|()| std::fs::rename(&part, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use wavy_core::keys;

    thread_local!(pub static FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) });

    /// A folder of this test's own, gone with it.
    pub struct Tried(PathBuf);

    impl Tried {
        pub fn new(name: &str) -> Tried {
            let folder = std::env::temp_dir().join(format!("wavy-defaults-{}-{name}", std::process::id()));
            FOLDER.set(Some(folder.clone()));
            Tried(folder)
        }
    }

    impl Drop for Tried {
        fn drop(&mut self) {
            FOLDER.set(None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Two shapes, the first of them chosen.
    fn two() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            for kind in ["rect", "circle"] {
                edit::add_layer(scene, kind, &Wtf8::new());
            }
        });
        s.chosen = Some(0);
        s
    }

    fn put_on(s: &mut State, li: usize, name: &str) {
        crate::effects::apply_named(s, li, name);
    }

    #[test]
    fn a_new_one_starts_as_the_one_saved() {
        let _tried = Tried::new("glow");
        let mut s = two();
        put_on(&mut s, 0, "Glow");
        assert_eq!(s.scene.layers[0].glow, 12.0, "as the program starts it");
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.glow = 40.0;
            settings::keep(l, "Glow", "color", Json::String("#ff8800".into()));
            l.hidden_effects.insert("Glow", Json::Bool(true));
        });
        assert!(!has("Glow"));
        save(&mut s, 0, "Glow");
        assert!(has("Glow") && has("Glow#2"), "{}", s.status);

        let colour = |s: &State, li: usize, name: &str| settings::kept(&s.scene.layers[li], name, "color").map(|c| c.to_text().to_string());
        put_on(&mut s, 1, "Glow");
        assert_eq!((s.scene.layers[1].glow, colour(&s, 1, "Glow").as_deref()), (40.0, Some("#ff8800")), "{}", s.status);
        assert!(!s.scene.layers[1].hidden_effects.bool_or("Glow", false), "switched on, whatever that one was");
        // Another on the same layer, whose strength is kept elsewhere.
        put_on(&mut s, 1, "Glow");
        let another = settings::kept(&s.scene.layers[1], "Glow#2", "radius").map(|v| v.to_double(0.0));
        assert_eq!((another, colour(&s, 1, "Glow#2").as_deref()), (Some(40.0), Some("#ff8800")));

        // Reset goes back to it; a script starts from the program's.
        s.change(|scene| Arc::make_mut(&mut scene.layers[1]).glow = 3.0);
        crate::effects::reset(&mut s, 1, "Glow");
        assert_eq!(s.scene.layers[1].glow, 40.0);
        let mut l = Layer::default();
        crate::effects::apply_to(&mut l, "Glow");
        assert_eq!(l.glow, 12.0);

        forget(&mut s, "Glow#2");
        assert!(!has("Glow") && of("Glow").is_none(), "{}", s.status);
        crate::effects::reset(&mut s, 1, "Glow");
        assert_eq!(s.scene.layers[1].glow, 0.0);
    }

    #[test]
    fn what_moves_is_kept_as_it_stands() {
        let _tried = Tried::new("keys");
        let mut s = two();
        put_on(&mut s, 0, "Fill");
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.start = 10.0;
            let at = l.add_extra(&settings::curve("Fill", settings::OPACITY), 0.0);
            let p = l.at_mut(at).expect("its curve");
            p.keys.edit(|list| {
                keys::set(list, 0.0, 0.0);
                keys::set(list, 20.0, 80.0);
            });
        });
        s.scene.frame = 20.0;
        save(&mut s, 0, "Fill");
        put_on(&mut s, 1, "Fill");
        let l = &s.scene.layers[1];
        let p = l.find_extra(&settings::curve("Fill", settings::OPACITY)).and_then(|c| l.at(c)).expect("its curve");
        assert!(p.keys.is_empty() && (p.base - 40.0).abs() < 0.01, "half way: {}", p.base);
    }

    #[test]
    fn the_layers_it_was_given_are_left_out() {
        let _tried = Tried::new("layers");
        let mut s = two();
        let other = s.scene.layers[1].id.clone();
        put_on(&mut s, 0, "Tint");
        let settings = |s: &State, li: usize| s.scene.layers[li].surface_effects.get("Tint").and_then(Json::as_object).cloned().unwrap_or_default();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            for (id, value) in [("map", Json::Integer(1)), ("map/layer", Json::String(other.clone())), ("amount", Json::Double(55.0)), ("note", Json::String("kept".into()))] {
                wavy_core::project::settings::keep(l, "Tint", id, value);
            }
        });
        save(&mut s, 0, "Tint");
        // One that has a layer keeps it when it is reset.
        put_on(&mut s, 1, "Tint");
        let new = settings(&s, 1);
        assert_eq!((new.double_or("amount", 0.0), new.text("note").to_string()), (55.0, "kept".to_string()));
        assert!(!new.contains("map") && !new.contains("map/layer"));
    }

    #[test]
    fn some_have_none() {
        let _tried = Tried::new("none");
        assert!(["Text-Animation", "Sway", "liquify", CONTROLS].iter().all(|n| !may_have(n)) && may_have("Glow#3") && may_have("ofx/any thing"));
        assert!(file_of("a/b: \"c\"?").unwrap().ends_with("a-b- -c--.wavyflo"));
        assert!(of("Glow").is_none());
    }
}
