//! Scripts (script_host.cpp): Wavy-Flo's own scripting API and After
//! Effects' ExtendScript, on Boa, a JavaScript engine written in Rust.
//!
//!  * wavy -- Wavy-Flo's own API (resources/scripting/wavy.js), with nothing
//!    held back: every layer, property and keyframe, every effect, text
//!    animation, particles, masks, shapes, markers, rendering, files,
//!    programs, timers and windows.
//!  * After Effects' own (ExtendScript, .jsx): app.project, CompItem,
//!    layers, properties, TextDocument, ScriptUI, File, Folder, $ ...
//!    (resources/scripting/ae.js, scriptui.js), laid over the same calls.
//!
//! Both stand on a small native bridge (bridge.rs) that reads and changes
//! the Main by layer id. A run is one step Undo takes back.

pub mod bridge;
pub mod dialogs;
pub mod extensions;
pub mod host;
#[cfg(not(windows))]
mod kept;
pub mod net;
pub mod paths;
pub mod places;
pub mod programs;
pub mod session;
pub mod settings;
pub mod surfacetrack;
pub mod thread;
pub mod tracking;
pub mod ui;
pub mod value;
pub mod zip;

pub use bridge::Bridge;
pub use host::{Host, Work};
pub use session::{Direct, Incoming, Link, Runner};
pub use thread::{Script, Start};
pub use value::V;

use std::cell::RefCell;
use std::rc::Rc;

/// The ready-made Text Animation presets (main.cpp's
/// builtInTextAnimationPresets), as wavy.textPresets gives them.
pub fn built_in_text_presets() -> Vec<V> {
    wavy_core::edit::built_in_text_animation_presets().iter().map(V::from_object).collect()
}

/// The editor a script run on its own sees (runScriptAlone's Rig): an empty
/// Main with the ready-made presets, the selection it makes, and a few effects
/// it can put on a layer.
struct SelfTest {
    scene: wavy_core::project::Scene,
    selection: Vec<String>,
}

impl Host for SelfTest {
    fn scene(&mut self) -> &mut wavy_core::project::Scene {
        &mut self.scene
    }
    fn version(&self) -> String {
        "0.40.2".into()
    }
    fn main_name(&mut self) -> Option<String> {
        Some("Main 01".into())
    }
    fn active_composition(&mut self) -> Option<String> {
        Some(String::new())
    }
    fn selected_layers(&mut self) -> Option<Vec<String>> {
        Some(self.selection.clone())
    }
    fn select_layers(&mut self, ids: &[String]) {
        self.selection = ids.to_vec();
    }
    fn effect_names(&mut self) -> Vec<String> {
        vec!["Gaussian Blur".into(), "Glow".into(), "Drop Shadow".into()]
    }
    fn applies_effects(&mut self) -> bool {
        true
    }
    fn apply_effect(&mut self, id: &str, name: &str) -> Option<bool> {
        for l in self.scene.layers.iter_mut() {
            if l.id == id {
                let l = std::sync::Arc::make_mut(l);
                l.applied_effects.insert(name, wavy_core::project::Json::Bool(true));
                if name == "Gaussian Blur" {
                    l.blur = 6.0;
                }
                if name == "Glow" {
                    l.glow = 12.0;
                }
                return Some(true);
            }
        }
        Some(false)
    }
    fn text_presets(&mut self) -> Vec<V> {
        built_in_text_presets()
    }
}

/// --script-self-test-run: a script on an empty project of its own, no
/// editor (runScriptAlone). What it wrote, and its error if it failed.
pub fn run_alone(file: &str, frames: i32) -> (Vec<String>, Option<String>) {
    let mut scene = wavy_core::project::Scene::default();
    scene.frames = frames;
    let link = Rc::new(RefCell::new(Direct::new(SelfTest { scene, selection: Vec::new() })));
    let mut run = Runner::new(link.clone());
    run.set_unattended(true);
    let result = run.run_file(file);
    (run.output(), result.err())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::{Layer, Marker, Scene};

    #[test]
    fn the_engine_runs() {
        let mut context = boa_engine::Context::default();
        let value = context.eval(boa_engine::Source::from_bytes("1 + 2 * 3")).expect("evaluated");
        assert_eq!(value.as_number(), Some(7.0));
    }

    /// The self-tests' editor: a Main, a selection, and what it was told.
    #[derive(Default)]
    struct Rig {
        scene: Scene,
        selection: Vec<String>,
        checkpoints: i32,
        refreshes: i32,
        log: Vec<String>,
    }

    impl Host for Rig {
        fn scene(&mut self) -> &mut Scene {
            &mut self.scene
        }
        fn version(&self) -> String {
            "0.40.2".into()
        }
        fn main_name(&mut self) -> Option<String> {
            Some("Main 01".into())
        }
        fn active_composition(&mut self) -> Option<String> {
            Some(String::new())
        }
        fn selected_layers(&mut self) -> Option<Vec<String>> {
            Some(self.selection.clone())
        }
        fn select_layers(&mut self, ids: &[String]) {
            self.selection = ids.to_vec();
        }
        fn checkpoint(&mut self) {
            self.checkpoints += 1;
        }
        fn refresh(&mut self) {
            self.refreshes += 1;
        }
        fn effect_names(&mut self) -> Vec<String> {
            vec!["Gaussian Blur".into(), "Glow".into(), "Drop Shadow".into()]
        }
        fn effect_info(&mut self) -> Vec<V> {
            use value::map;
            let setting = |id: &str, kind: &str| map([("id", V::from(id)), ("kind", V::from(kind))]);
            vec![map([("name", V::from("Drop Shadow")), ("params", V::List(vec![setting("color", "color"), setting("place", "point"), setting("map", "layer")]))])]
        }
        fn applies_effects(&mut self) -> bool {
            true
        }
        fn apply_effect(&mut self, id: &str, name: &str) -> Option<bool> {
            for l in self.scene.layers.iter_mut() {
                if l.id == id {
                    let l = Arc::make_mut(l);
                    l.applied_effects.insert(name, wavy_core::project::Json::Bool(true));
                    if name == "Gaussian Blur" {
                        l.blur = 6.0;
                    }
                    if name == "Glow" {
                        l.glow = 12.0;
                    }
                    return Some(true);
                }
            }
            Some(false)
        }
        fn log(&mut self, line: &str) {
            self.log.push(line.to_string());
        }
        fn text_presets(&mut self) -> Vec<V> {
            use value::map;
            vec![
                map([
                    ("name", V::from("Fade Up")),
                    ("settings", map([("x", V::Int(0)), ("y", V::Int(60)), ("opacity", V::Int(0)), ("delay", V::Int(2)), ("smooth", V::Bool(true))])),
                ]),
                map([("name", V::from("Pop")), ("settings", map([("scale", V::Int(0)), ("opacity", V::Int(0)), ("pop", V::Bool(true))]))]),
            ]
        }
    }

    fn rig(scene: Scene) -> (Rc<RefCell<Direct<Rig>>>, Runner) {
        let link = Rc::new(RefCell::new(Direct::new(Rig { scene, ..Rig::default() })));
        let mut run = Runner::new(link.clone());
        run.set_unattended(true);
        (link, run)
    }

    fn named<'a>(s: &'a Scene, name: &str) -> Option<&'a Layer> {
        s.layers.iter().map(|l| &**l).find(|l| l.name == name)
    }

    fn key_at(l: &Layer, index: usize, frame: f64) -> Option<wavy_core::keys::Key> {
        l.p[index].keys.keys().iter().find(|k| (k.frame - frame).abs() < 1e-6).copied()
    }

    fn place() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("wavy-script-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).expect("a folder for the test");
        p
    }

    fn slashed(p: &std::path::Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    /// Wavy-Flo's own API: a title made, keyed, eased, with an effect and a
    /// marker -- one step for Undo, and the editor told once.
    #[test]
    fn wavy_api() {
        let (link, mut run) = rig(Scene::default());
        let ran = run.run_text(
            r#"
      var t = wavy.project.main.addText("Hello", { fontSize: 120, name: "Title" });
      t.position.setAt(0, [100, 540]);
      t.position.setAt(30, [960, 540]);
      t.position.ease(30, "easeOut");
      t.opacity.set(0.5);
      t.addEffect("Glow");
      t.patch({ tracking: 12 });
      wavy.project.addMarker(30, "landed");
      wavy.log("made", t.name, t.index);
    "#,
            "wavy-test.js",
        );
        assert_eq!(ran, Ok(()));
        let d = link.borrow();
        let s = &d.host.scene;
        let title = named(s, "Title").expect("the title");
        assert_eq!(title.text, "Hello");
        assert_eq!(title.font_size, 120.0);
        assert!(key_at(title, 0, 0.0).is_some());
        assert_eq!(key_at(title, 0, 30.0).map(|k| k.value), Some(960.0));
        assert_eq!(title.p[5].base, 0.5);
        assert!(title.applied_effects.bool_or("Glow", false));
        assert_eq!(title.tracking, 12.0);
        assert_eq!(s.markers.len(), 1);
        assert_eq!(s.markers[0].label, "landed");
        assert_eq!(title.p[0].keys.keys()[1].ease.kind, wavy_core::keys::KIND_EASE_OUT);
        assert_eq!((d.host.checkpoints, d.host.refreshes), (1, 1));
        drop(d);
        assert!(run.output().contains(&"made Title 1".to_string()), "{:?}", run.output());
    }

    /// A 3D model added by a script, with settings of its own; a file with no
    /// model in it refused before anything changes.
    #[test]
    fn a_script_adds_a_model() {
        let folder = place();
        let cube = folder.join("cube.obj");
        std::fs::write(&cube, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").expect("written");
        let mut scene = Scene::default();
        scene.width = 640;
        scene.height = 480;
        scene.frames = 60;
        let (link, mut run) = rig(scene);
        let ran = run.run_text(&format!(r#"
      var m = wavy.project.main.addModel("{}", {{ model: {{ size: 123 }} }});
      wavy.log(m.name, m.type);
      try {{ wavy.project.main.addModel("{}"); }} catch (e) {{ wavy.log("refused"); }}
    "#, slashed(&cube), slashed(&folder.join("none.obj"))), "model.js");
        assert_eq!(ran, Ok(()));
        let d = link.borrow();
        let l = named(&d.host.scene, "cube").expect("the model");
        assert!(l.kind == "model" && l.three_d);
        assert_eq!(wavy_render::model::setting(l, "size"), 123.0);
        assert_eq!(d.host.scene.layers.len(), 1);
        drop(d);
        assert!(run.output().contains(&"cube model".to_string()), "{:?}", run.output());
        assert!(run.output().contains(&"refused".to_string()), "{:?}", run.output());
    }

    /// After Effects' way: a text layer, keyed in seconds, Opacity in percent,
    /// Source Text from a TextDocument, a temporal ease turned into a handle.
    #[test]
    fn after_effects_api() {
        let (link, mut run) = rig(Scene::default());
        let ran = run.run_text(
            r#"
      app.beginUndoGroup("Make");
      var comp = app.project.activeItem;
      var t = comp.layers.addText("Hello");
      t.name = "AE Title";
      var pos = t.property("Transform").property("Position");
      pos.setValueAtTime(0, [100, 100]);
      pos.setValueAtTime(1, [300, 100]);
      t.transform.opacity.setValue(50);
      t.property("Source Text").setValue(new TextDocument("World"));
      var still = [new KeyframeEase(0, 75)];
      t.transform.scale.setValueAtTime(0, [100, 100]);
      t.transform.scale.setValueAtTime(1, [200, 200]);
      t.transform.scale.setTemporalEaseAtKey(2, still, still);
      var found = comp.layer("AE Title") !== null && comp.layer(1).name === "AE Title" && comp.numLayers === 1 &&
                  pos.numKeys === 2 && pos.keyTime(2) === 1 && t instanceof TextLayer && comp instanceof CompItem;
      var opacity = t.transform.opacity.value;
      var second = pos.keyValue(2);
      app.endUndoGroup();
    "#,
            "ae-test.jsx",
        );
        assert_eq!(ran, Ok(()));
        {
            let d = link.borrow();
            let title = named(&d.host.scene, "AE Title").expect("the layer");
            assert_eq!(title.text, "World");
            assert!(key_at(title, 0, 0.0).is_some());
            assert_eq!(key_at(title, 0, 30.0).map(|k| k.value), Some(300.0));
            assert!((title.p[5].base - 0.5).abs() < 1e-9);
            let k = title.p[2].keys.keys();
            assert_eq!(k.len(), 2);
            let c = wavy_core::keys::segment_points(&k[0], &k[1]);
            assert!((c[2].x - 7.5).abs() < 1e-6 && (c[2].y - 2.0).abs() < 1e-6, "{} {}", c[2].x, c[2].y);
        }
        assert_eq!(run.evaluate("found"), "true");
        assert_eq!(run.evaluate("opacity"), "50");
        assert_eq!(run.evaluate("second"), "[300,100,0]");
        // An effect added twice is there twice, each by itself, as in After Effects.
        let ran = run.run_text(
            r#"
      var fx = comp.layer(1).property("ADBE Effect Parade");
      var one = fx.addProperty("ADBE Glo2"), two = fx.addProperty("ADBE Glo2");
      one.property("Glow Radius").setValue(5);
      two.property("Glow Radius").setValue(40);
      var three = two.duplicate();
      three.property("Glow Radius").setValueAtTime(1, 60);
      var names = [one, two, three].map(function (e) { return e.name + "/" + e.matchName + "/" + e.property(1).value; }).join(" ");
      var there = fx.numProperties + " " + fx.property(2).name + " " + fx.property("Glow 3").property(1).numKeys;
      two.remove();
      there += " " + fx.numProperties + " " + (fx.property("Glow 2") === null);
    "#,
            "ae-effects.jsx",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("names"), "Glow/ADBE Glo2/5 Glow 2/ADBE Glo2/40 Glow 3/ADBE Glo2/60");
        assert_eq!(run.evaluate("there"), "3 Glow 2 1 2 true");
        assert_eq!(named(&link.borrow().host.scene, "AE Title").expect("the layer").glow, 5.0);
        // setValue on a keyed property is refused, as After Effects refuses it.
        let refused = run.run_text("app.project.activeItem.layer(1).transform.position.setValue([1, 2]);", "refused.jsx").unwrap_err();
        assert!(refused.contains("keyframes") && refused.contains("line 1"), "{refused}");
    }

    /// #include, and an error placed in the file and line it was written on.
    #[test]
    fn includes_and_where_errors_are() {
        let place = place();
        std::fs::write(place.join("part.jsxinc"), "var fromPart = 41;\nfunction broken() {\n  return missing.thing;\n}\n").unwrap();
        std::fs::write(place.join("main.jsx"), "#target aftereffects\n#include \"part.jsxinc\"\nvar total = fromPart + 1;\nbroken();\n").unwrap();
        let (_, mut run) = rig(Scene::default());
        let error = run.run_file(&slashed(&place.join("main.jsx"))).unwrap_err();
        assert_eq!(run.evaluate("total"), "42");
        assert!(error.starts_with("part.jsxinc, line 3:"), "{error}");
        assert!(run.evaluate("$.fileName").ends_with("main.jsx"), "{}", run.evaluate("$.fileName"));
        // A compiled script that is not whole says so, by name.
        std::fs::write(place.join("broken.jsxbin"), "@JSXBIN@ES@2.0@MyBbyBn0AB").unwrap();
        let error = run.run_file(&slashed(&place.join("broken.jsxbin"))).unwrap_err();
        assert!(error.contains("broken.jsxbin"), "{error}");
        // A script that does not read says where.
        let error = run.run_text("var a = 1;\nvar b = ;\n", "bad.js").unwrap_err();
        assert!(error.starts_with("bad.js, line 2:"), "{error}");
        let _ = std::fs::remove_dir_all(place);
    }

    /// ScriptUI: a palette from a resource string, its button pressed and its
    /// slider moved; a dialog's OK closes it with 1.
    #[test]
    fn scriptui_windows() {
        let (_, mut run) = rig(Scene::default());
        let ran = run.run_text(
            r#"
      var clicks = 0, seen = -1, changed = "";
      var w = new Window("palette{text:'Tools', orientation:'column', alignChildren:['fill','top'], \
        row: Group{go: Button{text:'Go'}, amount: Slider{minvalue:0, maxvalue:10, value:5}}, \
        name: EditText{text:'abc', characters: 12}, pick: DropDownList{}}");
      w.row.go.onClick = function () { clicks++; };
      w.row.amount.onChange = function () { seen = Math.round(this.value); };
      w.pick.add("item", "One"); w.pick.add("item", "Two");
      w.pick.selection = 1;
      w.pick.onChange = function () { changed = this.selection.text; };
      w.show();
      var picked = w.pick.selection.text;
      var d = new Window("dialog", "Ask");
      d.add("statictext", undefined, "Sure?");
      var ok = d.add("button", undefined, "OK", { name: "ok" });
      var result = d.show();
    "#,
            "ui-test.jsx",
        );
        assert_eq!(ran, Ok(()));
        assert!(run.press("Go"));
        assert_eq!(run.evaluate("clicks"), "1");
        assert!(run.set_control_value("amount", V::Int(7)));
        assert_eq!(run.evaluate("seen"), "7");
        assert_eq!(run.evaluate("picked"), "Two");
        assert_eq!(run.evaluate("w.name.text"), "abc");
        assert!(run.set_control_value("pick", V::Int(0)));
        assert_eq!(run.evaluate("changed"), "One");
        assert!(run.alive());
    }

    /// Files and settings: written, read, listed; a setting kept.
    #[test]
    fn files_and_settings() {
        let place = place();
        let folder = slashed(&place);
        let (_, mut run) = rig(Scene::default());
        let ran = run.run_text(
            &r#"
      var f = new File("%1/note.txt");
      f.open("w"); f.writeln("first"); f.write("second"); f.close();
      f.open("r"); var one = f.readln(); var two = f.readln(); f.close();
      var listed = new Folder("%1").getFiles("*.txt").length;
      var size = f.length;
      app.settings.saveSetting("WavyFloSelfTestRS", "Answer", "42");
      var kept = app.settings.haveSetting("WavyFloSelfTestRS", "Answer") && app.settings.getSetting("WavyFloSelfTestRS", "Answer");
      wavy.fs.writeJSON("%1/data.json", { a: [1, 2] });
      var back = wavy.fs.readJSON("%1/data.json").a[1];
    "#
            .replace("%1", &folder),
            "files-test.jsx",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!((run.evaluate("one"), run.evaluate("two")), ("first".to_string(), "second".to_string()));
        assert_eq!(run.evaluate("listed"), "1");
        assert_eq!(run.evaluate("kept"), "42");
        assert_eq!(run.evaluate("back"), "2");
        settings::remove("WavyFloSelfTestRS");
        let _ = std::fs::remove_dir_all(place);
    }

    /// Nothing held back: a layer read and changed whole; groups; a frame rendered.
    #[test]
    fn layers_whole() {
        let place = place();
        let picture = slashed(&place.join("frame.png"));
        let (link, mut run) = rig(Scene { width: 64, height: 36, ..Scene::default() });
        let ran = run.run_text(
            &r#"
      var main = wavy.project.main;
      var box = main.addShape("rect", { name: "Box", width: 20, height: 10, color: [1, 0, 0, 1] });
      var dot = main.addShape("circle", { name: "Dot" });
      var data = box.data;
      box.patch({ blendMode: "screen", masks: [] });
      var grouped = main.group([box, dot], "Pair");
      var inside = grouped.layers.length;
      var rendered = main.render(0, "%1");
      var pre = app.project.activeItem.layers.precompose([1], "Again");
    "#
            .replace("%1", &picture),
            "deep-test.js",
        );
        assert_eq!(ran, Ok(()));
        {
            let d = link.borrow();
            let b = named(&d.host.scene, "Box").expect("the box");
            assert_eq!(b.blend_mode, "screen");
            assert!(!b.group_id.is_empty());
        }
        assert_eq!(run.evaluate("inside"), "2");
        assert_eq!(run.evaluate("typeof data.properties"), "object");
        assert!(std::path::Path::new(&picture).exists());
        assert_eq!(run.evaluate("pre.name"), "Again");
        let _ = std::fs::remove_dir_all(place);
    }

    /// What Wavy-Flo does that the API reaches: Pulse on Beats, Line Up in
    /// Time, Reverse Keyframes, more transforms, masks from paths, presets,
    /// pictures, the network.
    #[test]
    fn features() {
        use std::io::{Read, Write};
        let place = place();
        let preset = slashed(&place.join("look.wavypreset"));
        let picture = slashed(&place.join("dot.png"));
        std::fs::write(place.join("page.txt"), "{\"answer\": 42}").unwrap();
        // A web server of the test's own, on this machine: one answer to anything.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in server.incoming().take(4) {
                let Ok(mut s) = stream else { continue };
                // The whole request: its head, then as much body as it says.
                let mut asked = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let n = s.read(&mut buffer).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    asked.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&asked).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if asked.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let body = if asked.starts_with(b"POST") { "{\"posted\": true}" } else { "{\"answer\": 7}" };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let web = format!("http://127.0.0.1:{port}/");
        let page = format!("file:///{}", slashed(&place.join("page.txt")));
        let scene = Scene {
            frames: 120,
            markers: vec![Marker { frame: 10.0, label: Default::default(), beat: true, ..Default::default() }, Marker { frame: 40.0, label: Default::default(), beat: true, ..Default::default() }, Marker { frame: 70.0, label: Default::default(), beat: true, ..Default::default() }],
            ..Scene::default()
        };
        let (link, mut run) = rig(scene);
        let ran = run.run_text(
            &r#"
      var main = wavy.project.main;
      var a = main.addText('A', { name: 'A' }), b = main.addText('B', { name: 'B' }), c = main.addText('C', { name: 'C' });
      var pulses = a.pulseOnBeats({ move: 'scale', strength: 0.2, settle: 5 });
      var lined = wavy.project.lineUp([a, b, c], { from: 10, step: 5 });
      var starts = [a.start, b.start, c.start].join(',');
      b.opacity.setAt(0, 0);
      b.opacity.setAt(30, 1);
      var reversed = b.opacity.reverseKeys();
      var opacityAtStart = b.opacity.keyedAt(0);
      var t2 = c.addTransform('Wobble');
      t2.position = [5, 7];
      var transforms = c.transforms.length + ':' + c.transforms[0].name + ':' + t2.position.value.slice(0, 2).join(',');
      var mask = a.addMask(wavy.path.rect(0, 0, 50, 20), { mode: 'Subtract', feather: 3 });
      a.addMask(wavy.path.ellipse(25, 10, 8));
      var masks = a.masks.length + ':' + a.masks[0].mode + ':' + a.masks[1].points.length;
      a.glow = 9;
      a.tracking = 33;
      a.savePreset('%1');
      c.applyPreset('%1');
      var copied = c.glow + ':' + c.tracking + ':' + c.name;
      var pic = wavy.image.create(4, 3, [1, 0, 0, 1]);
      pic.setPixel(1, 1, [0, 0, 255]);
      var px = pic.pixel(1, 1).join(',') + '|' + pic.pixel(0, 0).join(',');
      var avg = Math.round(pic.average()[0]);
      pic.save('%2');
      var back = wavy.image.load('%2');
      var size = back.width + 'x' + back.height + ':' + back.pixel(1, 1).join(',');
      var frame = main.renderImage(0, 64);
      var rendered = frame.width + 'x' + frame.height;
      var got = wavy.net.get('%3');
      var fetched = got.ok + ':' + got.json().answer;
      var web = wavy.net.getJSON('%4').answer + ':' + wavy.net.post('%4', { hello: 1 }).json().posted;
    "#
            .replace("%1", &preset)
            .replace("%2", &picture)
            .replace("%3", &page)
            .replace("%4", &web),
            "features-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert!(run.evaluate("pulses").parse::<i32>().unwrap_or(0) >= 3, "{}", run.evaluate("pulses"));
        assert_eq!(run.evaluate("starts"), "10,15,20");
        assert_eq!((run.evaluate("reversed"), run.evaluate("opacityAtStart")), ("true".to_string(), "1".to_string()));
        assert_eq!(run.evaluate("transforms"), "1:Wobble:5,7");
        assert_eq!(run.evaluate("masks"), "2:Subtract:4");
        assert_eq!(run.evaluate("copied"), "9:33:C");
        assert_eq!(run.evaluate("px"), "0,0,255,255|255,0,0,255");
        assert_eq!(run.evaluate("avg"), "234");
        assert_eq!(run.evaluate("size"), "4x3:0,0,255,255");
        assert_eq!(run.evaluate("rendered"), "64x36");
        assert_eq!(run.evaluate("fetched"), "true:42", "{}", run.evaluate("JSON.stringify(got)"));
        assert_eq!(run.evaluate("web"), "7:true");
        assert_eq!(link.borrow().host.checkpoints, 1);
        let _ = std::fs::remove_dir_all(place);
    }

    /// Text Animations from a script: a preset and settings of its own, keyed,
    /// stacked, reordered, copied, switched off, taken away; a Range keyed.
    #[test]
    fn text_animations() {
        let (_, mut run) = rig(Scene { frames: 120, ..Scene::default() });
        let ran = run.run_text(
            r#"
      var t = wavy.project.main.addText('WAVY FLO', { name: 'Anim' });
      var a = t.addTextAnimator({ preset: 'Fade Up', from: 0, duration: 20 });
      var b = t.addTextAnimator({ y: 120, opacity: 0, order: 'random', basedOn: 'words', mode: 'alternate', name: 'Rise' });
      b.animateIn(5, 30);
      b.animateOut(60, 80, 'easeIn');
      var names = t.textAnimators.map(function (x) { return x.name; }).join(',');
      var aKeys = a['in'].keys.map(function (k) { return k.frame + '=' + k.value; }).join(' ');
      var bOwn = [b.get('order'), b.get('basedOn'), b.get('mode'), b.get('y'), b.edited, a.edited].join(':');
      var bOut = b.out.keys.length + ':' + b.out.keys[0].ease;
      a.set({ y: 30, fillColor: [1, 0, 0, 1], colorAmount: 50 });
      var aOwn = a.get('y') + ':' + a.get('fillColor') + ':' + a.summary;
      var c = a.duplicate();
      c.name = 'Copy';
      c.moveTo(0);
      var ordered = t.textAnimators.map(function (x) { return x.name; }).join(',');
      b.enabled = false;
      var off = b.enabled;
      c.remove();
      var left = t.textAnimators.map(function (x) { return x.name; }).join(',');
      var end = a.range('end');
      end.setAt(0, 100);
      end.setAt(30, 40);
      a.edit();
      var editedNow = a.edited + ':' + a['in'].keys.length;
      var old = wavy.project.main.addText('OLD', { name: 'Old' });
      var s = old.addTextAnimator({ y: 40, opacity: 0, smooth: true, from: 0, duration: 10, ease: 'linear' });
      var sKey = s['in'].keys[0], aKey = a['in'].keys[0];
      var smoothed = [String(s.get('smooth')), String(a.get('smooth')), sKey.custom, sKey.ease,
                      sKey.curve.map(function (c) { return Math.round(c * 1000) / 1000; }).join(','),
                      aKey.ease, aKey.custom].join(':');
      var presets = wavy.textPresets.map(function (p) { return p.name; }).join(',');
      var refused = '';
      try { wavy.project.main.addFill([0, 0, 0, 1]).addTextAnimator('Pop'); } catch (e) { refused = e.message; }
      var held = t.data.appliedEffects['Text-Animation'] + ':' + t.textAnimators.length + ':' +
                 (t.props().indexOf('TextAnim/' + a.uid + '/Range End') >= 0);
      wavy.project.main.layers.forEach(function (l) { if (l.name !== 'Anim') l.remove(); });
      t.remove();
      var seen = wavy.project.main.addText('O', { name: 'Seen', fontSize: 300, color: [1, 1, 1, 1] });
      seen.position = [wavy.project.width / 2, wavy.project.height / 2];
      seen.addTextAnimator({ preset: 'Fade Up', from: 0, duration: 10 });
      var dark = wavy.image.render(0, 192).average()[0], lit = wavy.image.render(20, 192).average()[0];
    "#,
            "text-animation-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("names"), "Fade Up,Rise");
        assert_eq!(run.evaluate("aKeys"), "0=0 20=100");
        assert_eq!(run.evaluate("bOwn"), "6:1:2:120:true:false");
        assert_eq!(run.evaluate("bOut"), "2:easeIn");
        assert!(run.evaluate("aOwn").starts_with("30:#ff0000:"), "{}", run.evaluate("aOwn"));
        assert_eq!(run.evaluate("ordered"), "Copy,Fade Up,Rise");
        assert_eq!(run.evaluate("off"), "false");
        assert_eq!(run.evaluate("left"), "Fade Up,Rise");
        assert_eq!(run.evaluate("editedNow"), "true:2");
        assert_eq!(run.evaluate("smoothed"), "undefined:undefined:true:custom:0.333,0,0.667,1:easeInOut:false");
        assert_eq!(run.evaluate("presets"), "Fade Up,Pop");
        assert!(run.evaluate("refused").contains("text layers"), "{}", run.evaluate("refused"));
        assert_eq!(run.evaluate("held"), "true:2:true");
        assert_eq!(run.evaluate("lit - dark > 2"), "true", "{} then {}", run.evaluate("dark"), run.evaluate("lit"));
    }

    /// Expression Controls from a script: made, keyed, read by an expression
    /// on another layer, renamed, a Layer control pointed, one taken away.
    /// Position's expression set whole and its error told, a colour given as
    /// its numbers, a layer given as itself, a Layer Struktur made: none of
    /// it passed over in silence.
    #[test]
    fn what_a_script_sets_is_heeded() {
        let (link, mut run) = rig(Scene { frames: 60, ..Scene::default() });
        let ran = run.run_text(
            r#"
      var main = wavy.project.main;
      var ball = main.addShape('circle', { name: 'Ball' });
      ball.position.expression = '[time * 30, 50]';
      var moved = ball.position.valueAt(20).join(',');
      ball.scale.expression = ['100', '50'];
      var scaled = ball.scale.valueAt(0).join(',');
      var fine = ball.position.expressionError;
      ball.anchor.expression = 'no such thing(';
      var wrong = ball.anchor.expressionError !== '' && ball.prop('anchorX').expressionError !== '';
      ball.anchor.expression = '';
      var right = ball.anchor.expressionError;
      ball.scale.expressionEnabled = false;
      var off = ball.scale.expressionEnabled;
      var map = main.addFill([1, 1, 1], { name: 'Map' });
      var shade = ball.addEffect('Drop Shadow', { color: [1, 0.5, 0, 0.5], place: [10, 20, 30], map: map });
      var colour = shade.get('color') + ' ' + shade.set('color', [0, 1, 0]).get('color') + ' ' + shade.set('color', '#123456').get('color');
      var place = shade.get('place').join(',');
      var pointed = shade.get('map') + ' ' + (shade.get('map/layer') === map.id);
      var blur = ball.addEffect('Gaussian Blur', { blur: 70 });
      var strength = blur.get('blur') + ' ' + ball.blur + ' ' + blur.set('radius', 30).get('radius') + ' ' + ball.blur;
      blur.curve('blur').setAt(10, 90);
      var keyed = ball.layerCurves === undefined ? '' + blur.curve('radius').valueAt(10) : '';
      strength += ' ' + shade.set('shadow', 5).get('softness') + ' ' + ball.shadow;
      var again = shade.duplicate();
      again.set('shadow', 44).set('color', [1, 0, 0]);
      var second = [again.name, again.get('softness'), again.get('color'), shade.get('softness'), ball.shadow, ball.effects.length, ball.effect(again.name) !== null].join(' ');
      var held = main.addStructure('Both', [ball, map]);
      var structure = held.type + ' ' + held.name + ' ' + (ball.data.structureId === held.id && map.data.structureId === held.id);
      var empty = main.add('structure', { name: 'None' }).type;
    "#,
            "heeded-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("moved"), "20,50");
        assert_eq!(run.evaluate("scaled"), "1,0.5");
        assert_eq!((run.evaluate("fine"), run.evaluate("right")), (String::new(), String::new()));
        assert_eq!((run.evaluate("wrong"), run.evaluate("off")), ("true".to_string(), "false".to_string()));
        assert_eq!(run.evaluate("colour"), "#80ff8000 #00ff00 #123456");
        assert_eq!(run.evaluate("place"), "10,20,30");
        assert_eq!(run.evaluate("pointed"), "0 true");
        assert_eq!(run.evaluate("strength"), "70 70 30 30 5 5");
        assert_eq!(run.evaluate("keyed"), "90");
        assert_eq!(run.evaluate("second"), "Drop Shadow#2 44 #ff0000 5 5 3 true");
        assert_eq!(run.evaluate("structure"), "structure Both true");
        assert_eq!(run.evaluate("empty"), "structure");
        assert_eq!(link.borrow().host.scene.layers.len(), 4);
    }

    /// Orientation from a script, by both of its ways of saying things: three angles of a layer
    /// in depth, each once around, going the shortest way between their keys; none of a flat
    /// layer's; a stacked transform's too.
    #[test]
    fn a_layers_orientation() {
        let (link, mut run) = rig(Scene { frames: 60, fps: 30, ..Scene::default() });
        let ran = run.run_text(
            r#"
      var box = wavy.project.main.addShape('rect', { name: 'Box' });
      box.threeD = true;
      box.orientation = [0, 370, -90];
      var still = box.orientation.value.join(',') + ' ' + box.prop('orientationY').value;
      box.orientation.setAt(0, [0, 350, 0]).setAt(20, [0, 10, 0]);
      var said = box.orientation.keyFrames.join(',') + ' ' + box.prop('orientationY').keys.map(function (k) { return k.value; }).join(',');
      var way = [0, 5, 10, 15, 20].map(function (f) { return Math.round(box.orientation.valueAt(f)[1] * 1000) / 1000; }).join(',');
      box.opacity.expression = 'transform.orientation[1]';
      var read = box.opacity.valueAt(20);

      var ae = app.project.activeItem.layer('Box').property('Transform').property('Orientation');
      var names = [ae.matchName, ae.numKeys, ae.keyValue(1).join('/'), ae.keyValue(2).join('/'), ae.unitsText].join(' ');
      ae.setValueAtTime(1, [30, 0, 0]);
      var added = ae.numKeys + ' ' + app.project.activeItem.layer('Box').orientation.keyValue(3).join('/');
      wavy.project.frame = 15;
      box.orientation.clearKeys();
      var held = box.orientation.keyFrames.length + ' ' + box.orientation.value.map(function (v) { return Math.round(v * 1000) / 1000; }).join(',');

      var more = box.addTransform('Lean');
      more.orientation = [0, 0, 400];
      var leaning = more.orientation.value.join(',');
      box.threeD = false;
      var flat = app.project.activeItem.layer('Box').property('Transform').property('Orientation');
    "#,
            "orientation-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("still"), "0,10,270 10");
        assert_eq!((run.evaluate("said"), run.evaluate("way")), ("0,20 350,10".to_string(), "350,355,0,5,10".to_string()));
        assert_eq!(run.evaluate("read"), "0.1");
        assert_eq!(run.evaluate("names"), "ADBE Orientation 2 0/350/0 0/10/0 degrees");
        assert_eq!(run.evaluate("added"), "3 30/0/0");
        assert_eq!(run.evaluate("held"), "0 0,5,0");
        assert_eq!(run.evaluate("leaning"), "0,0,40");
        assert_eq!(run.evaluate("flat"), "null");
        assert_eq!(link.borrow().host.scene.layers[0].p[wavy_core::project::slot::ORIENTATION_Y].base.round(), 5.0);
    }

    #[test]
    fn expression_controls() {
        let (link, mut run) = rig(Scene { frames: 60, ..Scene::default() });
        let ran = run.run_text(
            r#"
      var main = wavy.project.main;
      var rig = main.addEmpty({ name: 'Rig' });
      var speed = rig.addControl('slider', 'Speed', 10);
      speed.setAt(0, 0);
      speed.setAt(30, 90);
      var aim = rig.addControl('point', 'Aim', [200, 100]);
      var tint = rig.addControl('color', 'Tint', [0, 0.5, 1, 1]);
      var lead = rig.addControl('layer', 'Lead');
      var box = main.addShape('rect', { name: 'Box' });
      lead.value = box;
      box.rotation.expression = 'thisComp.layer("Rig").' + speed.reference;
      var turned = box.rotation.valueAt(15);
      var names = rig.controls.map(function (c) { return c.name + ':' + c.kind; }).join(',');
      var aimValue = aim.value.join(',');
      var tintValue = tint.value.join(',');
      var leadName = lead.value.name;
      speed.name = 'Pace';
      var renamed = speed.reference;
      var fromEffect = rig.addEffect('Checkbox Control').kind;
      aim.remove();
      var left = rig.controls.map(function (c) { return c.name; }).join(',');
      var found = rig.control('pace') !== null && rig.control('Aim') === null;
    "#,
            "controls-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("turned"), "45");
        assert_eq!(run.evaluate("names"), "Speed:slider,Aim:point,Tint:color,Lead:layer");
        assert_eq!((run.evaluate("aimValue"), run.evaluate("tintValue")), ("200,100".to_string(), "0,0.5,1,1".to_string()));
        assert_eq!(run.evaluate("leadName"), "Box");
        assert_eq!(run.evaluate("renamed"), "effect(\"Pace\")(\"Slider\")");
        assert_eq!(run.evaluate("fromEffect"), "checkbox");
        assert_eq!(run.evaluate("left"), "Pace,Tint,Lead,Checkbox Control");
        assert_eq!(run.evaluate("found"), "true");
        assert_eq!(link.borrow().host.checkpoints, 1);
    }

    /// Motion tracking from a script: footage made by the script itself (a
    /// dot drifting right and down, rendered to H.264), a point tracked
    /// through it, a title carried with it, and the shot held still about it.
    #[test]
    fn tracking() {
        let place = place();
        let movie = slashed(&place.join("dot.mp4"));
        let scene = Scene { width: 320, height: 180, frames: 30, background: wavy_core::project::Color::BLACK, ..Scene::default() };
        let (_, mut run) = rig(scene);
        let ran = run.run_text(
            &r#"
      var main = wavy.project.main;
      var dot = main.addShape('circle', { name: 'Dot', width: 24, height: 24, color: [1, 1, 1, 1] });
      dot.position.setAt(0, [80, 60]);
      dot.position.setAt(29, [200, 120]);
      main.renderVideo('%1', { format: 'mp4', audio: false });
      dot.remove();
      var shot = main.add('video', { name: 'Shot', path: '%1', duration: 30 });
      var point = shot.addTrackPoint('Dot', [80 - 160, 60 - 90], { frame: 0, feature: 31, search: 81 });
      var calls = 0;
      var result = point.track({ from: 0, to: 29, onProgress: function () { calls++; } });
      var samples = point.samples;
      var last = point.at(29);
      var title = main.addText('On it', { name: 'Label' });
      title.position = [100, 40];
      var keys = point.applyTo(title, 0);
      var carried = title.position.valueAt(29);
      var held = point.stabilize(0);
      var names = shot.trackPoints.map(function (p) { return p.name; }).join(',');
    "#
            .replace("%1", &movie),
            "tracking-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!((run.evaluate("result.frames"), run.evaluate("result.error")), ("29".to_string(), String::new()), "{}", run.evaluate("JSON.stringify(result)"));
        let number = |run: &mut Runner, e: &str| run.evaluate(e).parse::<f64>().unwrap_or(f64::NAN);
        let (x, y) = (number(&mut run, "last[0]"), number(&mut run, "last[1]"));
        assert!((x - 40.0).abs() <= 1.5 && (y - 30.0).abs() <= 1.5, "the point ended at {x},{y}");
        assert_eq!(run.evaluate("samples.length"), "30");
        assert_eq!(run.evaluate("calls > 0"), "true");
        let (cx, cy) = (number(&mut run, "carried[0]"), number(&mut run, "carried[1]"));
        assert!(number(&mut run, "keys") >= 20.0 && (cx - 220.0).abs() <= 2.0 && (cy - 100.0).abs() <= 2.0, "carried to {cx},{cy}");
        assert!(number(&mut run, "held") >= 20.0);
        assert_eq!(run.evaluate("names"), "Dot");
        let _ = std::fs::remove_dir_all(place);
    }

    /// A movie of the Main from a script: a PNG sequence of three frames, and
    /// one stopped part way by its progress.
    #[test]
    fn render_video() {
        let place = place();
        let out = slashed(&place.join("renders"));
        let (_, mut run) = rig(Scene { width: 320, height: 180, frames: 30, ..Scene::default() });
        let ran = run.run_text(
            &r#"
      wavy.project.main.addText('Frames', { name: 'F' });
      var seen = [];
      var folder = wavy.project.main.renderVideo('%1', { format: 'png', from: 0, to: 2, audio: false,
                                                         onProgress: function (done, total) { seen.push(done); } });
      var stopped = wavy.project.main.renderVideo('%1', { format: 'png', from: 0, to: 9, audio: false,
                                                          onProgress: function (done) { return done < 2; } });
      var bad = '';
      try { wavy.project.main.renderVideo('%1', { format: 'avi' }); } catch (e) { bad = e.message; }
      var gifSaid = '';
      try { wavy.project.main.renderVideo('%1', { format: 'gif' }); } catch (e) { gifSaid = e.message; }
    "#
            .replace("%1", &out),
            "render-test.js",
        );
        assert_eq!(ran, Ok(()));
        let folder = run.evaluate("folder");
        let pictures = std::fs::read_dir(&folder).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
        assert_eq!(pictures, 3, "in {folder}");
        assert_eq!(run.evaluate("stopped"), "null");
        assert_eq!(run.evaluate("seen.length > 0"), "true");
        assert!(run.evaluate("bad").contains("format"), "{}", run.evaluate("bad"));
        assert!(!run.evaluate("gifSaid").contains("format is one of"), "{}", run.evaluate("gifSaid"));
        let _ = std::fs::remove_dir_all(place);
    }

    /// A script on a thread of its own, its calls answered here: a dialog
    /// waited for while its OK is clicked, then a palette's button heard
    /// after the run has ended.
    #[test]
    fn on_a_thread_of_its_own() {
        use std::time::{Duration, Instant};
        let mut host = Rig::default();
        let code = r#"
      var d = new Window("dialog", "Ask");
      var ok = d.add("button", undefined, "OK", { name: "ok" });
      ok.onClick = function () { wavy.project.main.addText("Yes", { name: "Clicked" }); d.close(1); };
      var answer = d.show();
      wavy.log("answer " + answer);
      var p = new Window("palette", "P");
      var go = p.add("button", undefined, "Go", { name: "go" });
      go.onClick = function () { wavy.log("go " + wavy.project.main.layers.length); };
      p.show();
    "#;
        let mut script = Script::start("modal.jsx", Start::Text { code: code.into(), file_name: "modal.jsx".into() });
        let began = Instant::now();
        let shown = |s: &Script| s.bridge.ui.controls.values().any(|c| c.kind == "dialog" && c.shown);
        while !shown(&script) && began.elapsed() < Duration::from_secs(10) {
            script.service(&mut host, Duration::from_millis(20));
        }
        assert!(shown(&script), "the dialog was not shown");
        assert!(script.finished.is_none(), "show() did not wait");
        let ok = script.bridge.ui.find("ok").expect("its OK button");
        script.dispatch(ok, "click", V::Undef);
        while script.finished.is_none() && began.elapsed() < Duration::from_secs(10) {
            script.service(&mut host, Duration::from_millis(20));
        }
        assert_eq!(script.finished, Some(Ok(())));
        assert!(script.bridge.output.contains(&"answer 1".to_string()), "{:?}", script.bridge.output);
        assert!(named(&host.scene, "Clicked").is_some());
        assert!(script.alive(), "the palette keeps it");
        let go = script.bridge.ui.find("go").expect("the palette's button");
        script.dispatch(go, "click", V::Undef);
        while script.busy() && began.elapsed() < Duration::from_secs(10) {
            script.service(&mut host, Duration::from_millis(20));
        }
        assert!(script.bridge.output.contains(&"go 1".to_string()), "{:?}", script.bridge.output);
        // The click inside the dialog is part of the run's step; Go changes nothing.
        assert_eq!(host.checkpoints, 1);
        script.end(&mut host);
        assert!(!script.alive());
    }

    /// The Script Console: a variable kept from one run to the next, a value
    /// shown as the console shows it, an error placed, a name finished.
    #[test]
    fn script_console() {
        let (link, mut run) = rig(Scene::default());
        run.console_setup();
        assert_eq!(run.console("var a = 41"), (true, String::new()));
        assert_eq!(run.console("a + 1"), (true, "42".to_string()));
        assert_eq!(run.console("'hi'"), (true, "\"hi\"".to_string()));
        assert_eq!(run.console("wavy.project.main.addText('Typed', { name: 'Typed' }).name"), (true, "\"Typed\"".to_string()));
        assert!(named(&link.borrow().host.scene, "Typed").is_some());
        let (ok, text) = run.console("missing.thing");
        assert!(!ok && text.starts_with("Script Console, line 1:"), "{text}");
        assert!(run.completions("wavy.project.se").contains(&"selection".to_string()), "{:?}", run.completions("wavy.project.se"));
        assert!(run.completions("wav").contains(&"wavy".to_string()));
    }

    /// wavy.ui: a window of lines, its values read and set, its button pressed.
    #[test]
    fn wavy_ui() {
        let (link, mut run) = rig(Scene::default());
        let ran = run.run_text(
            r#"
      var made = '';
      var size, fill, glow, mode, words, amount, pic, folded;
      var w = wavy.ui.window('Title Tools', function (ui) {
        size = ui.slider('Size', 10, 400, 120);
        amount = ui.number('Amount', 2.5, { min: 0, max: 10, step: 0.5 });
        fill = ui.color('Fill', [1, 0.5, 0, 1]);
        glow = ui.checkbox('Glow', true);
        mode = ui.dropdown('Mode', ['Pop', 'Slide', 'Fade'], 1);
        words = ui.text('Words', 'Hello');
        ui.separator();
        ui.section('More', function (more) { folded = more.label('inside'); }, false);
        pic = ui.picture(wavy.image.create(8, 8, [0, 1, 0, 1]));
        ui.button('Make', function () {
          var t = wavy.project.main.addText(words.value, { name: 'Made', fontSize: size.value });
          t.color = fill.value;
          made = mode.text + ':' + glow.value + ':' + amount.value;
        });
      });
      size.value = 200;
      fill.value = [0, 0, 1, 1];
      amount.value = 7.5;
      var read = [Math.round(size.value), fill.value.join(','), amount.value, glow.value, mode.value, mode.text, words.value].join('|');
    "#,
            "ui-test.js",
        );
        assert_eq!(ran, Ok(()));
        assert_eq!(run.evaluate("read"), "200|0,0,1,1|7.5|true|1|Slide|Hello");
        assert!(run.press("Make"));
        assert_eq!(run.evaluate("made"), "Slide:true:7.5");
        {
            let d = link.borrow();
            let made = named(&d.host.scene, "Made").expect("the button's layer");
            assert_eq!(made.font_size, 200.0);
            assert_eq!(made.color.rgba(), wavy_core::project::Color::rgba8(0, 0, 255, 255).rgba());
        }
        assert_eq!(run.evaluate("folded.visible"), "false");
        assert!(run.alive());
    }
}
