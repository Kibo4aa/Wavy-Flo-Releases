//! The project's model in Rust (ALL-RUST.md, stage 1): the Main, its layers
//! and everything a project file holds, as engine.h holds them, read and
//! written byte for byte as engine.cpp's Scene::loadText and Scene::fileText
//! read and write them. `--precision-self-test` holds it to the C++ over
//! Mains made at random, damaged files and every project on the machine.

pub mod color;
pub mod data;
pub mod dimensions;
mod fold_table;
pub mod frame;
pub mod matrix;
pub mod model;
pub mod parts;
pub mod qtext;
pub mod reach;
pub mod read;
pub mod repeater;
pub mod roster;
pub mod services;
pub mod settings;
pub mod structures;
pub mod text;
pub mod transform;
pub mod value;
pub mod write;

pub use color::Color;
pub use dimensions::{Dimension, Whole, PLACING};
pub use model::*;
pub use read::read_project;
pub use repeater::{repeated_beside, REPEATED_AT_MOST};
pub use structures::{tidy_structures, tidy_structures_with};
pub use text::Wtf8;
pub use value::{write_object_text, Json, Member, Object};
pub use write::{layer_json, write_project};

pub mod ffi {
    use super::*;

    /// Bytes made by the core, freed by wavy_project_bytes_free.
    fn hand_over(bytes: Vec<u8>, length: *mut usize) -> *mut u8 {
        let boxed = bytes.into_boxed_slice();
        // SAFETY: the caller's out-parameter.
        unsafe { *length = boxed.len() };
        Box::into_raw(boxed) as *mut u8
    }

    /// A project file read by the model and written again (indented, or
    /// compact when `compact` is not 0): the text written, with `refused` 0;
    /// or, with `refused` 1, the message it was refused with (UTF-8).
    ///
    /// # Safety
    /// `text` holds `length` bytes; `out_length` and `refused` are writable.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_project_round(
        text: *const u8, length: usize, compact: i32, out_length: *mut usize, refused: *mut i32,
    ) -> *mut u8 {
        let text = if text.is_null() { &[][..] } else { std::slice::from_raw_parts(text, length) };
        match read_project(text) {
            Ok(scene) => {
                *refused = 0;
                hand_over(write_project(&scene, compact != 0), out_length)
            }
            Err(why) => {
                *refused = 1;
                hand_over(why.into_bytes(), out_length)
            }
        }
    }

    /// Bytes wavy_project_round handed over.
    ///
    /// # Safety
    /// `bytes` and `length` are what it handed over, freed once.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_project_bytes_free(bytes: *mut u8, length: usize) {
        if !bytes.is_null() {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes, length)));
        }
    }

    /// A Main the model opened, for a frame's values (stage 2).
    pub struct WavyFrameScene {
        scene: Scene,
    }

    /// The Main a project file holds, or null when it is refused.
    ///
    /// # Safety
    /// `text` holds `length` bytes.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_open(text: *const u8, length: usize) -> *mut WavyFrameScene {
        let text = if text.is_null() { &[][..] } else { std::slice::from_raw_parts(text, length) };
        match read_project(text) {
            Ok(scene) => Box::into_raw(Box::new(WavyFrameScene { scene })),
            Err(_) => std::ptr::null_mut(),
        }
    }

    /// # Safety
    /// What wavy_frame_open gave, closed once.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_close(s: *mut WavyFrameScene) {
        if !s.is_null() {
            drop(Box::from_raw(s));
        }
    }

    unsafe fn frames<'a>(s: *const WavyFrameScene, layer: i32) -> Option<(frame::Frames<'a>, usize)> {
        let scene = &(*s).scene;
        if layer < 0 || layer as usize >= scene.layers.len() {
            return None;
        }
        Some((frame::Frames::new(scene), layer as usize))
    }

    fn put_transform(t: &transform::Transform, out: *mut f64) {
        let m = &t.m;
        let values = [m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]];
        // SAFETY: the caller's room for nine.
        unsafe { std::slice::from_raw_parts_mut(out, 9) }.copy_from_slice(&values);
    }

    fn put_matrix(m: &matrix::Matrix4, out: *mut f32) -> i32 {
        // SAFETY: the caller's room for sixteen.
        let o = unsafe { std::slice::from_raw_parts_mut(out, 16) };
        for col in 0..4 {
            for row in 0..4 {
                o[col * 4 + row] = m.m[col][row];
            }
        }
        i32::from(m.flags)
    }

    /// `layer.at(index).at(t)` (a fixed property, or an extra curve from
    /// the count of fixed ones on), expression and all.
    ///
    /// # Safety
    /// `s` is what wavy_frame_open gave.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_value(s: *const WavyFrameScene, layer: i32, index: i32, t: f64) -> f64 {
        frames(s, layer).map_or(0.0, |(f, li)| f.value(li, index, t))
    }

    /// layerWorldTransform: m11 m12 m13 m21 m22 m23 dx dy m33.
    ///
    /// # Safety
    /// `s` is what wavy_frame_open gave; `out` has room for nine.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_world(s: *const WavyFrameScene, layer: i32, frame: f64, out: *mut f64) {
        if let Some((f, li)) = frames(s, layer) {
            put_transform(&f.world_transform(li, frame), out);
        }
    }

    /// layerParentTransform, as wavy_frame_world.
    ///
    /// # Safety
    /// As wavy_frame_world.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_parent(s: *const WavyFrameScene, layer: i32, frame: f64, out: *mut f64) {
        if let Some((f, li)) = frames(s, layer) {
            put_transform(&f.parent_transform(li, frame), out);
        }
    }

    /// layerWorldMatrix: sixteen floats column by column; its flags.
    ///
    /// # Safety
    /// `s` is what wavy_frame_open gave; `out` has room for sixteen.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_matrix(s: *const WavyFrameScene, layer: i32, frame: f64, out: *mut f32) -> i32 {
        frames(s, layer).map_or(-1, |(f, li)| put_matrix(&f.world_matrix(li, frame), out))
    }

    /// cameraView: the view (as wavy_frame_matrix) and the zoom.
    ///
    /// # Safety
    /// As wavy_frame_matrix; `zoom` is writable.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_frame_camera(s: *const WavyFrameScene, frame: f64, out: *mut f32, zoom: *mut f64) -> i32 {
        let f = frame::Frames::new(&(*s).scene);
        let (view, z) = f.camera_view(frame);
        *zoom = z;
        put_matrix(&view, out)
    }

    /// `qHash(QString)` of `length` UTF-16 units.
    ///
    /// # Safety
    /// `units` holds `length` units.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_qt_hash(units: *const u16, length: usize) -> u64 {
        qtext::qhash(if units.is_null() { &[] } else { std::slice::from_raw_parts(units, length) })
    }

    /// A QTransform made by `count` steps of seven numbers each -- 1
    /// translate(a, b), 2 rotate(a), 3 scale(a, b), 4 then QTransform(a..f),
    /// 5 QTransform(a..f) then it -- its nine numbers in `out`.
    ///
    /// # Safety
    /// `ops` holds 7 * count numbers; `out` has room for nine.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_transform_run(ops: *const f64, count: usize, out: *mut f64) {
        let ops = std::slice::from_raw_parts(ops, count * 7);
        let mut t = transform::Transform::identity();
        for r in ops.chunks_exact(7) {
            let affine = || transform::Transform::affine(r[1], r[2], r[3], r[4], r[5], r[6]);
            match r[0] as i32 {
                1 => {
                    t.translate(r[1], r[2]);
                }
                2 => {
                    t.rotate(r[1]);
                }
                3 => {
                    t.scale(r[1], r[2]);
                }
                4 => t = t.then(&affine()),
                5 => t = affine().then(&t),
                _ => {}
            }
        }
        put_transform(&t, out);
    }

    /// A QMatrix4x4 made by `count` steps of eight numbers each -- 1
    /// translate(a, b, c), 2 rotate(a, b, c, d), 3 scale(a, b, c), 4 times
    /// QMatrix4x4(QTransform(a..f)), 5 that times it, 6 inverted (the
    /// identity when it has none) -- in `out` as wavy_frame_matrix; its flags.
    ///
    /// # Safety
    /// `ops` holds 8 * count numbers; `out` has room for sixteen.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_matrix_run(ops: *const f64, count: usize, out: *mut f32) -> i32 {
        let ops = std::slice::from_raw_parts(ops, count * 8);
        let mut m = matrix::Matrix4::identity();
        for r in ops.chunks_exact(8) {
            let f = |i: usize| r[i] as f32;
            let other = || matrix::Matrix4::from_transform(&transform::Transform::affine(r[1], r[2], r[3], r[4], r[5], r[6]));
            match r[0] as i32 {
                1 => m.translate(f(1), f(2), f(3)),
                2 => m.rotate(f(1), f(2), f(3), f(4)),
                3 => m.scale(f(1), f(2), f(3)),
                4 => m = m.mul(&other()),
                5 => m = other().mul(&m),
                6 => m = m.inverted().unwrap_or_default(),
                _ => {}
            }
        }
        put_matrix(&m, out)
    }

    /// A colour's text read as the model reads it (`QColor(text)`): whether
    /// it is a colour, and its alpha, red, green and blue in `channels`.
    ///
    /// # Safety
    /// `text` holds `length` UTF-16 units; `channels` has room for four.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_project_color(text: *const u16, length: usize, channels: *mut u16) -> i32 {
        let units = if text.is_null() { &[][..] } else { std::slice::from_raw_parts(text, length) };
        let c = Color::from_name(units);
        let out = std::slice::from_raw_parts_mut(channels, 4);
        out.copy_from_slice(&[c.alpha, c.red, c.green, c.blue]);
        i32::from(c.valid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r##"{
    "format": "wavy-flo",
    "composition": {"width": 1280, "height": 720, "fps": 25, "duration": 100},
    "layers": [
        {"id": "a", "type": "text", "text": "Hello  there", "name": "Hello there", "textColor": "#80ff0000",
         "properties": {"positionX": {"value": 10, "keyframes": [{"time": 4, "value": 1}, {"time": 0, "value": 2, "easing": "hold"}]},
                        "opacity": {"value": 0.5, "expression": "value * 2", "expressionOn": false}},
         "mainTransform": {"opacity": 0.5},
         "characterAnimation": {"b": 1, "a": {"x": [1, 2.5, "s"]}, "smooth": true}},
        {"id": "s", "type": "structure", "startFrame": 50, "duration": 3},
        {"id": "m", "type": "rect", "structureId": "s", "startFrame": 7, "duration": 20}
    ],
    "markers": [{"frame": 9, "label": "b"}, {"frame": 3}, {"frame": 500}],
    "frame": 1000,
    "playRange": [10, 20]
}"##;

    #[test]
    fn read_and_written_again() {
        let s = read_project(SMALL.as_bytes()).expect("opens");
        assert_eq!((s.width, s.height, s.fps, s.frames), (1280, 720, 25, 100));
        assert_eq!(s.frame, 99.0);
        assert_eq!(s.layers.len(), 3);
        let text = &s.layers[0];
        assert!(!text.named_by_hand);
        assert_eq!(text.color.name_argb(), "#80ff0000");
        assert_eq!(text.p[slot::POSITION_X].keys.len(), 2);
        assert_eq!(text.p[slot::OPACITY].base, 0.25);
        assert!(!text.p[slot::OPACITY].expression_on);
        assert!(!text.character_animation.contains("smooth"));
        // The structure fitted to its member; the member follows it.
        assert_eq!((s.layers[1].start, s.layers[1].duration), (7.0, 20.0));
        assert_eq!(s.layers[2].kind, "shape");
        assert_eq!(s.layers[2].shape_kind, "rect");
        assert_eq!(s.markers.iter().map(|m| m.frame).collect::<Vec<_>>(), [3.0, 9.0]);
        assert!(s.has_play_range());
        let written = write_project(&s, false);
        let again = read_project(&written).expect("opens again");
        assert_eq!(write_project(&again, false), written);
        assert_eq!(write_project(&again, true), write_project(&s, true));
    }

    #[test]
    fn refused_as_engine_cpp_refuses() {
        let refused = |t: &str| read_project(t.as_bytes()).err().unwrap_or_default();
        assert_eq!(refused("not json"), "Unknown project format");
        assert_eq!(refused(r#"{"format":"wavy-flo","composition":{"processingDepth":12}}"#), "Invalid processing depth");
        assert_eq!(refused(r#"{"format":"anjim-native","composition":{"width":8}}"#), "Invalid Main size");
        let main = r#""composition":{"width":100,"height":100,"fps":30,"duration":10}"#;
        assert_eq!(refused(&format!(r#"{{"format":"wavy-flo",{main},"layers":[{{"type":"bogus"}}]}}"#)), "Unsupported layer type");
        assert_eq!(
            refused(&format!(r#"{{"format":"wavy-flo",{main},"layers":[{{"type":"text","properties":{{"rotation":{{"keyframes":[{{"value":1}}]}}}}}}]}}"#)),
            "Invalid keyframe time"
        );
    }

    /// One number out of bounds, or two keys on one frame, is put right as
    /// the project opens, rather than the whole project refused.
    #[test]
    fn a_number_out_of_bounds_is_put_right() {
        let main = r#""composition":{"width":100,"height":100,"fps":30,"duration":10}"#;
        let keys = r#""properties":{"rotation":{"keyframes":[{"time":4,"value":9},{"time":1,"value":5},{"time":1,"value":7}]}}"#;
        let s = read_project(format!(r#"{{"format":"wavy-flo",{main},"layers":[{{"type":"text","fontSize":0,"duration":0.25,{keys}}}]}}"#).as_bytes()).expect("opens");
        assert_eq!((s.layers[0].font_size, s.layers[0].duration), (1.0, 1.0));
        let kept: Vec<(f64, f64)> = s.layers[0].p[slot::ROTATION].keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        assert_eq!(kept, [(1.0, 7.0), (4.0, 9.0)]);
    }

    /// Trim In and Split Layer leave the keys they pass before the layer's
    /// start; sound turned into keys has one a frame. Saved, all of it opens
    /// again as it was.
    #[test]
    fn whatever_was_saved_opens_again() {
        let mut s = read_project(SMALL.as_bytes()).expect("opens");
        s.frames = 9000;
        {
            let l = std::sync::Arc::make_mut(&mut s.layers[2]);
            (l.start, l.duration) = (0.0, 9000.0);
            l.p[slot::ROTATION].keys.edit(|list| {
                for f in 0..9000 {
                    crate::keys::set(list, f64::from(f), f64::from(f % 7));
                }
            });
        }
        s.frame = 40.0;
        assert!(crate::edit::trim_to_playhead(&mut s, &[2], true));
        crate::edit::split_layer(&mut s, 2, 100.0).expect("split");
        let first = |s: &Scene, i: usize| s.layers[i].p[slot::ROTATION].keys.keys()[0].frame;
        assert_eq!((first(&s, 2), first(&s, 3)), (-100.0, -40.0));
        let again = read_project(&write_project(&s, false)).expect("opens again");
        assert_eq!((first(&again, 2), first(&again, 3)), (-100.0, -40.0));
        assert_eq!(again.layers[2].p[slot::ROTATION].keys.len(), 9000);
        let written = write_project(&again, false);
        let once_more = write_project(&read_project(&written).expect("opens once more"), false);
        assert!(once_more == written, "written the same again");
    }
}

#[cfg(test)]
mod unknown_keys {
    #[test]
    fn what_this_version_does_not_read_is_written_back() {
        let text = br##"{"format":"wavy-flo","version":1,"composition":{"width":1920,"height":1080,"fps":30,"duration":90,"shutterNote":"x"},
            "layers":[{"id":"a","name":"T","type":"text","text":"hi","textExpression":"time","markers":[{"frame":3,"number":1}],"soundEffects":[{"kind":"echo"}]}],
            "markers":[{"frame":10,"label":"v","number":2,"duration":5,"color":3}],
            "controlsBoard":[{"name":"c"}],"shutter":[90,-45],"hideTucked":true,"guides":{"x":[10],"y":[]}}"##;
        let scene = super::read::read_project(text).expect("read");
        assert_eq!(scene.markers[0].number, 2);
        assert_eq!(scene.markers[0].color, 3);
        let written = String::from_utf8(super::write::write_project(&scene, true)).unwrap();
        for part in ["\"controlsBoard\":[{\"name\":\"c\"}]", "\"shutter\":[90,-45]", "\"hideTucked\":true", "\"guides\":{\"x\":[10],\"y\":[]}",
            "\"textExpression\":\"time\"", "\"soundEffects\":[{\"kind\":\"echo\"}]", "\"markers\":[{\"frame\":3,\"number\":1}]", "\"shutterNote\":\"x\"",
            "\"color\":3", "\"duration\":5", "\"number\":2"] {
            assert!(written.contains(part), "{part} missing from {written}");
        }
        let again = super::read::read_project(written.as_bytes()).expect("read again");
        assert_eq!(super::write::write_project(&again, true), written.as_bytes());
    }
}

#[cfg(test)]
mod last_choices {
    /// The last entry of a list is read back as it was saved: Frame Blending's
    /// Pixel Motion, and the Environment light.
    #[test]
    fn pixel_motion_and_the_environment_light_are_kept() {
        let text = br##"{"format":"wavy-flo","version":1,"composition":{"width":640,"height":360,"fps":30,"duration":30},
            "layers":[{"id":"v","name":"V","type":"video","frameBlend":2},{"id":"l","name":"L","type":"light","lightKind":4}]}"##;
        let scene = super::read::read_project(text).expect("read");
        assert_eq!((scene.layers[0].frame_blend, scene.layers[1].light_kind), (2, 4));
    }
}

#[cfg(test)]
mod engine_properties {
    use super::slot;

    /// Every property engine.h numbers is read and written back: what has no
    /// drawing here yet (dashes, wiggle, taper, audio levels) must not be lost.
    #[test]
    fn dashes_wiggle_taper_and_audio_levels_are_kept() {
        let text = br##"{"format":"wavy-flo","version":1,"composition":{"width":1920,"height":1080,"fps":30,"duration":90},
            "layers":[{"id":"a","name":"S","type":"shape","shapeKind":"rect","properties":{
            "shapeDash":{"value":20,"keyframes":[]},"shapeDashOffset":{"value":0,"keyframes":[{"time":0,"value":0},{"time":30,"value":90}]},
            "shapeWiggleSize":{"value":12,"keyframes":[]},"shapeTaperEndWidth":{"value":40,"keyframes":[]},
            "audioLevels":{"value":-6,"keyframes":[{"time":0,"value":-96,"label":3},{"time":15,"value":-6,"label":99}]}}}]}"##;
        let scene = super::read::read_project(text).expect("read");
        let l = &scene.layers[0];
        assert_eq!(l.p[slot::SHAPE_DASH].base, 20.0);
        assert_eq!(l.p[slot::SHAPE_DASH_GAP].base, 10.0, "the gap waits at 10");
        assert_eq!(l.p[slot::SHAPE_DASH_OFFSET].keys.len(), 2);
        assert_eq!(l.p[slot::SHAPE_WIGGLE_SIZE].base, 12.0);
        assert_eq!(l.p[slot::SHAPE_TAPER_END_WIDTH].base, 40.0);
        assert_eq!((l.p[slot::AUDIO_LEVELS].base, l.p[slot::AUDIO_LEVELS].keys.len()), (-6.0, 2));
        assert_eq!(super::PROPERTY_KEYS[slot::AUDIO_LEVELS], "audioLevels");
        assert_eq!(super::PROPERTY_NAMES[slot::AUDIO_LEVELS], "Audio Levels");
        assert_eq!((slot::SHAPE_DASH, slot::TIME_REMAP, slot::AUDIO_LEVELS), (32, 55, 78), "engine.h's numbers");
        assert_eq!((slot::LIGHT_SHADOW_DIFFUSION, slot::ORIENTATION_X, slot::ORIENTATION_Z, slot::COUNT), (79, 80, 82, 83), "and those after them");
        let labels = |l: &super::Layer| l.p[slot::AUDIO_LEVELS].keys.keys().iter().map(|k| k.label).collect::<Vec<_>>();
        assert_eq!(labels(l), [3, 16], "a key's label colour is read, held to the 16 there are");
        let written = super::write::write_project(&scene, true);
        let again = super::read::read_project(&written).expect("read again");
        assert_eq!(labels(&again.layers[0]), [3, 16]);
        for at in 0..slot::COUNT {
            assert_eq!(again.layers[0].p[at].base, l.p[at].base, "{}", super::PROPERTY_KEYS[at]);
            assert_eq!(again.layers[0].p[at].keys.len(), l.p[at].keys.len(), "{}", super::PROPERTY_KEYS[at]);
        }
    }
}

#[cfg(test)]
mod camera_extras {
    #[test]
    fn follow_focus_depth_fog_and_keep_aimed_are_read_and_written_back() {
        let text = br##"{"format":"wavy-flo","version":1,"composition":{"width":1920,"height":1080,"fps":30,"duration":90},
            "layers":[{"id":"c","name":"Cam","type":"camera","keepAimedAt":"t","lens":{"focalLength":50,"dofEnabled":true,"focusDistance":900,"fStop":2.8,"blurLevel":100,
            "followFocus":"t","fog":{"enabled":true,"start":250,"end":800,"amount":90,"color":"#aabbcc"}}},
            {"id":"t","name":"T","type":"text","text":"hi","lens":{"focalLength":50}}]}"##;
        let scene = super::read::read_project(text).expect("read");
        let camera = &scene.layers[0];
        assert_eq!(camera.dof_follow_id.to_str(), "t");
        assert_eq!(camera.aim_at_id().to_str(), "t");
        assert!(camera.fog_enabled);
        assert_eq!((camera.fog_start, camera.fog_end, camera.fog_amount), (250.0, 800.0, 90.0));
        assert_eq!(camera.fog_color.name(), "#aabbcc");
        let plain = &scene.layers[1];
        assert!(plain.dof_follow_id.is_empty() && plain.aim_at_id().is_empty() && !plain.fog_enabled);
        let written = String::from_utf8(super::write::write_project(&scene, true)).unwrap();
        assert!(written.contains("\"followFocus\":\"t\""), "{written}");
        assert!(written.contains("\"keepAimedAt\":\"t\""), "{written}");
        assert!(written.contains("\"fog\":{\"amount\":90,\"color\":\"#aabbcc\",\"enabled\":true,\"end\":800,\"start\":250}"), "{written}");
        // The layer that never used them is saved as it was: one fog, one follow.
        assert_eq!(written.matches("\"fog\"").count(), 1);
        assert_eq!(written.matches("\"followFocus\"").count(), 1);
        let again = super::read::read_project(written.as_bytes()).expect("read again");
        assert_eq!(super::write::write_project(&again, true), written.as_bytes());
    }
}

#[cfg(test)]
mod turned {
    use std::sync::Arc;

    use super::{slot, transform_curve, Scene};
    use crate::{edit, orientation};

    const PLAIN: &[u8] = br##"{"format":"wavy-flo","version":1,"composition":{"width":1920,"height":1080,"fps":30,"duration":90},
        "layers":[{"id":"a","name":"A","type":"rect","threeD":true,"fromLater":{"kept":[1,2]},
            "additionalTransforms":[{"id":"t","name":"Transform 2"}],
            "extraCurves":[{"id":"Xform/t/PositionX","curve":{"value":12,"keyframes":[]}}]}]}"##;

    fn text(s: &Scene) -> String {
        String::from_utf8(super::write_project(s, true)).unwrap()
    }

    /// An Orientation is a member of its own, written once a layer has been turned by it -- one
    /// that has not is saved as it always was -- and read back with its keys and expressions. A
    /// stacked transform's likewise; one from before it can be turned too.
    #[test]
    fn an_orientation_is_kept_and_what_has_none_is_saved_as_it_was() {
        let mut s = super::read_project(PLAIN).expect("read");
        let plain = text(&s);
        assert!(!plain.to_lowercase().contains("orientation"), "{plain}");
        let stacked = transform_curve(&"t".into(), "OrientationY");
        let extra = s.layers[0].find_extra(&stacked).expect("one from before Orientation has it");

        let l = Arc::make_mut(&mut s.layers[0]);
        l.p[slot::ORIENTATION_X].base = 15.0;
        edit::set_expression_text(&mut l.p[slot::ORIENTATION_Z], "time * 10");
        l.at_mut(extra).unwrap().base = 45.0;
        edit::set_animated(&mut s, 0, slot::ORIENTATION_Y, 0.0, 350.0, true);
        edit::set_property(&mut s, 0, slot::ORIENTATION_Y, 30.0, 10.0);
        let written = text(&s);
        assert!(written.contains("\"orientation\":{\"x\":{"), "{written}");
        assert!(!written.contains("orientationX") && written.contains("Xform/t/OrientationY") && !written.contains("Xform/t/OrientationX"), "{written}");
        assert!(written.contains("\"fromLater\":{\"kept\":[1,2]}"), "what is not known is kept");
        let again = super::read_project(written.as_bytes()).expect("read again");
        for p in orientation::SLOTS {
            let (a, b) = (&s.layers[0].p[p], &again.layers[0].p[p]);
            assert_eq!((a.base, a.keys.keys(), a.expression.text()), (b.base, b.keys.keys(), b.expression.text()), "{}", super::PROPERTY_KEYS[p]);
        }
        assert_eq!(again.layers[0].at(again.layers[0].find_extra(&stacked).unwrap()).unwrap().base, 45.0);
        assert_eq!(text(&again), written);

        // Turned back, nothing of it is left in the file.
        let l = Arc::make_mut(&mut s.layers[0]);
        for p in orientation::SLOTS {
            l.p[p] = Default::default();
        }
        edit::reset_additional_transform(l, &"t".into());
        l.at_mut(super::PROPERTY_COUNT).unwrap().base = 12.0;
        assert_eq!(text(&s), plain);
    }
}
