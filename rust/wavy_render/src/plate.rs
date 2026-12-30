//! What lies beneath the layers being changed, drawn once and kept (engine.cpp's
//! renderOverPlate). From one step of a drag to the next only those layers
//! change, yet every step drew the whole frame again: a music video's layers
//! beneath a title were drawn anew for each pixel it moved. Each step paints the
//! changed layers, and those above them, onto a copy of the kept picture -- the
//! pass the whole frame makes, with the layers beneath already painted, so the
//! pixels are the same.

use std::sync::{Arc, Mutex, PoisonError};

use tiny_skia::Pixmap;
use wavy_core::project::frame::has_text_expressions;
use wavy_core::project::{layer_json, Json, Layer, Scene, Wtf8};

use crate::packs::{self, Packs};
use crate::{matte_source, shutter, Renderer};

/// The kept picture of one drag, shared by the workers drawing its steps.
#[derive(Default)]
pub struct Plate {
    made: Mutex<Option<Arc<Made>>>,
}

struct Made {
    /// The lowest layer that changes, or that may be blurred together with it:
    /// the picture holds those beneath.
    low: usize,
    /// The layers that had changed when it was made.
    changed: Vec<usize>,
    /// The Main as it was then.
    scene: Scene,
    frame: f64,
    size: (u32, u32),
    tag: u64,
    picture: Pixmap,
}

impl Plate {
    /// Whether a picture is kept (the drag has drawn a step over it).
    pub fn made(&self) -> bool {
        self.made.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }
}

/// A layer that can be moved over a kept picture: drawn where it stands in the
/// stack, and neither lighting nor seeing what lies beneath.
fn plain(l: &Layer) -> bool {
    !l.three_d && l.group_id.is_empty() && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio")
}

/// The settings of the Main besides its layers that decide its pixels.
pub(crate) fn same_settings(a: &Scene, b: &Scene) -> bool {
    (a.width, a.height, a.fps, a.frames, a.processing_depth, a.motion_blur, a.linear_light, a.view_camera_on) == (b.width, b.height, b.fps, b.frames, b.processing_depth, b.motion_blur, b.linear_light, b.view_camera_on)
        && a.exposure == b.exposure
        && a.background == b.background
        && a.markers == b.markers
        && a.assets == b.assets
        && a.plugin_settings == b.plugin_settings
        && a.extra == b.extra
        && a.composition_extra == b.composition_extra
}

impl Made {
    /// `low`: the lowest layer that must be drawn over it.
    fn stands(&self, s: &Scene, changed: &[usize], low: usize, frame: f64, size: (u32, u32), tag: u64) -> bool {
        self.tag == tag
            && low <= self.low
            && self.frame == frame
            && self.size == size
            && self.scene.layers.len() == s.layers.len()
            && changed.iter().all(|i| self.changed.contains(i) && plain(&s.layers[*i]))
            && same_settings(&self.scene, s)
            && (self.low + 1..s.layers.len()).all(|i| Arc::ptr_eq(&self.scene.layers[i], &s.layers[i]))
    }
}

/// Whether an expression may read another layer: thisComp.layer(), a Layer
/// control, a parent. Taken as yes whenever it might.
fn reads_layers(l: &Layer) -> bool {
    l.p.iter().chain(&l.extra_curves).any(|p| {
        p.has_expression() && {
            let text = String::from_utf16_lossy(p.expression.text());
            text.to_lowercase().contains("layer") || text.contains("effect(") || text.contains("parent")
        }
    })
}

/// Whether anything the project keeps of the layer names one of `ids`: a parent,
/// a matte, a picture cast from a camera, an effect's layer, a particle source.
fn names(v: &Json, ids: &[&Wtf8]) -> bool {
    match v {
        Json::String(s) => ids.iter().any(|id| !id.is_empty() && s.as_bytes().windows(id.as_bytes().len()).any(|w| w == id.as_bytes())),
        Json::Array(a) => a.iter().any(|v| names(v, ids)),
        Json::Object(o) => o.members().iter().any(|m| ids.iter().any(|&id| m.key == *id) || names(&m.value, ids)),
        _ => false,
    }
}

/// layerMayRead: whether layer `j` may be shaped by one of the layers
/// `changed`, hang from one or read one -- itself, or through its matte or
/// what it hangs from.
pub(crate) fn may_read(s: &Scene, j: usize, changed: &[usize], packs: &Packs, depth: u32) -> bool {
    let l = &s.layers[j];
    let ids: Vec<&Wtf8> = changed.iter().map(|&i| &s.layers[i].id).collect();
    // A member of a changed group is drawn in it rather than reading it.
    let kept = layer_json(l);
    let named = kept.as_object().is_some_and(|o| o.members().iter().any(|m| m.key != "groupId" && names(&m.value, &ids)));
    if reads_layers(l) || named {
        return true;
    }
    // An effect that picks a layer by its place in the stack, or takes in
    // other layers or the sound.
    let picks = packs.applied(l).any(|e| e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_HEARS_SOUND) != 0 || packs::parameters(&e.api).iter().any(|p| p.kind == wavy_sdk::WFX_LAYER));
    if picks || crate::host::host_effects().is_some_and(|h| crate::host::hosted(h.as_ref(), l).next().is_some()) {
        return true;
    }
    let parent = (!l.parent_id.is_empty()).then(|| s.layers.iter().position(|o| o.id == l.parent_id)).flatten();
    [matte_source(s, j), parent].into_iter().flatten().any(|k| changed.contains(&k) || depth >= 32 || may_read(s, k, changed, packs, depth + 1))
}

/// plateHolds: whether what lies beneath the layer `low` stays as it is while
/// the layers `changed` change.
fn holds(s: &Scene, changed: &[usize], low: usize, packs: &Packs) -> bool {
    changed.iter().all(|&i| plain(&s.layers[i]))
        && s.layers.iter().enumerate().all(|(j, l)| {
            // Those beneath, and any light or camera, which light and see them.
            let bears = j > low || matches!(l.kind.as_bytes(), b"light" | b"camera");
            !bears || !may_read(s, j, changed, packs, 0)
        })
}

impl Renderer {
    /// `s` at `frame` drawn over the kept picture of what lies beneath the
    /// layers that differ from `since` -- the Main's layers as the drag found
    /// them. `tag` stands for whatever else the pictures depend on (footage
    /// arrived, files read again). None where nothing differs, or where that
    /// could not come out as the whole frame does: draw it whole.
    #[allow(clippy::too_many_arguments)]
    pub fn render_over_plate(&mut self, s: &Scene, since: &[Arc<Layer>], frame: f64, width: u32, height: u32, tag: u64, plate: &Plate) -> Option<Pixmap> {
        if s.layers.len() != since.len() || crate::isolates(s) || has_text_expressions(s) {
            return None;
        }
        let changed: Vec<usize> = (0..since.len()).filter(|&i| !Arc::ptr_eq(&s.layers[i], &since[i])).collect();
        let mut low = *changed.last()?;
        // Layers that may be blurred together with it are drawn with it.
        if self.motion_blur && s.motion_blur {
            low = shutter::run_beneath(s, low, frame);
        }
        let size = (width.max(1), height.max(1));
        // (Not held while the picture is made: a step drawn at once must not
        // wait for one drawn beside it.)
        let kept = || plate.made.lock().unwrap_or_else(PoisonError::into_inner);
        let made = {
            let stands = kept().as_ref().filter(|m| m.stands(s, &changed, low, frame, size, tag)).cloned();
            match stands {
                Some(made) => made,
                None => {
                    if !holds(s, &changed, low, self.packs()) {
                        return None;
                    }
                    // Hidden rather than taken out: a layer left out still has
                    // to be there for whatever is parented to it.
                    let mut beneath = s.clone();
                    for l in beneath.layers.iter_mut().take(low + 1) {
                        if plain(l) || (l.three_d && l.group_id.is_empty()) {
                            Arc::make_mut(l).visible = false;
                        }
                    }
                    let picture = self.render(&beneath, frame, size.0, size.1);
                    // Given up (Renderer::set_quick): not what lies beneath, and
                    // not kept as it.
                    if self.gave_up() {
                        return Some(picture);
                    }
                    let made = Arc::new(Made { low, changed, scene: s.clone(), frame, size, tag, picture });
                    // Nor is one with a layer drawn by its last picture kept.
                    if !self.lacked() {
                        *kept() = Some(made.clone());
                    }
                    made
                }
            }
        };
        let mut canvas = made.picture.clone();
        self.over = Some(made.low);
        self.paint_frame(&mut canvas, s, frame);
        self.over = None;
        Some(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Color};

    fn shape(name: &str, kind: &str, x: f64, y: f64, side: f64, colour: Color) -> Arc<Layer> {
        let mut l = Layer::new();
        l.name = name.into();
        l.kind = "shape".into();
        l.shape_kind = kind.into();
        l.duration = 30.0;
        l.color = colour;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = y;
        l.p[slot::SHAPE_WIDTH].base = side;
        l.p[slot::SHAPE_HEIGHT].base = side;
        Arc::new(l)
    }

    /// Top first: a glowing, screened circle and a shape cut by a matte above
    /// the dragged square, blurred shapes beneath it.
    fn stack() -> Scene {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 30, ..Scene::default() };
        let mut glow = shape("glow", "circle", 100.0, 80.0, 70.0, Color::rgba8(250, 200, 40, 200));
        let g = Arc::make_mut(&mut glow);
        g.glow = 8.0;
        g.blend_mode = "screen".into();
        let mut matted = shape("matted", "rect", 210.0, 90.0, 110.0, Color::rgba8(40, 220, 120, 255));
        let mut matte = shape("matte", "star", 215.0, 95.0, 100.0, Color::rgba8(255, 255, 255, 255));
        Arc::make_mut(&mut matte).p[slot::OUTER_RADIUS].base = 60.0;
        Arc::make_mut(&mut matte).p[slot::INNER_RADIUS].base = 30.0;
        Arc::make_mut(&mut matted).track_matte_id = matte.id.clone();
        let square = shape("square", "rect", 150.0, 90.0, 90.0, Color::rgba8(220, 50, 60, 255));
        let mut under = shape("under", "circle", 170.0, 100.0, 120.0, Color::rgba8(30, 90, 230, 255));
        Arc::make_mut(&mut under).blur = 6.0;
        let back = shape("back", "rect", 160.0, 90.0, 300.0, Color::rgba8(40, 40, 46, 255));
        s.layers = vec![glow, matted, matte, square, under, back];
        s
    }

    fn moved(s: &Scene, i: usize, x: f64) -> Scene {
        let mut next = s.clone();
        Arc::make_mut(&mut next.layers[i]).p[slot::POSITION_X].base = x;
        next
    }

    #[test]
    fn each_step_over_the_kept_picture_is_the_whole_frame() {
        let start = stack();
        let plate = Plate::default();
        let mut r = Renderer::new();
        for (step, x) in [40.0, 90.0, 170.0, 250.0].into_iter().enumerate() {
            let next = moved(&start, 3, x);
            let over = r.render_over_plate(&next, &start.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
            assert_eq!(over.data(), Renderer::new().render(&next, 4.0, 320, 180).data(), "step {step}");
        }
        let kept = plate.made.lock().unwrap().clone().expect("kept");
        assert_eq!(kept.low, 3);
        // Two dragged together: the picture stops above the lower one.
        let two = moved(&moved(&start, 3, 60.0), 0, 200.0);
        let over = r.render_over_plate(&two, &start.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
        assert_eq!(over.data(), Renderer::new().render(&two, 4.0, 320, 180).data());
        // Something beneath changed: made again from what stands now.
        let mut other = moved(&start, 3, 90.0);
        Arc::make_mut(&mut other.layers[5]).color = Color::rgba8(90, 20, 20, 255);
        let over = r.render_over_plate(&other, &start.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
        assert_eq!(over.data(), Renderer::new().render(&other, 4.0, 320, 180).data());
        assert_eq!(plate.made.lock().unwrap().as_ref().map(|m| m.low), Some(5));
    }

    /// Every project in $WAVY_PLATE_DEMOS, each of its layers dragged a little
    /// at the frames given, over a kept picture and drawn whole: the same
    /// bytes. `cargo test -p wavy_render --release plate:: -- --ignored`
    #[test]
    #[ignore]
    fn dragging_a_layer_of_a_project_gives_the_whole_frame() {
        let folder = std::path::PathBuf::from(std::env::var_os("WAVY_PLATE_DEMOS").expect("a folder of projects"));
        let effects = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(Packs::load(&effects));
        let (mut over, mut whole, mut wrong) = (0, 0, Vec::new());
        let mut projects: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wavyflo")).collect();
        projects.sort();
        for path in projects {
            let Ok(s) = wavy_core::project::read_project(&std::fs::read(&path).unwrap()) else { continue };
            let (width, height) = ((s.width / 4).max(1) as u32, (s.height / 4).max(1) as u32);
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let began = std::time::Instant::now();
            for frame in [f64::from(s.frames / 7), f64::from(s.frames / 2)] {
                let on: Vec<usize> = (0..s.layers.len())
                    .filter(|&i| {
                        let l = &s.layers[i];
                        plain(l) && l.visible && frame >= l.start && frame < l.start + l.duration
                    })
                    .collect();
                for &i in on.iter().step_by((on.len() / 10).max(1)) {
                    let plate = Plate::default();
                    let mut r = Renderer::new();
                    r.set_packs(packs.clone());
                    for by in [23.0, 57.0] {
                        let mut next = s.clone();
                        let p = &mut Arc::make_mut(&mut next.layers[i]).p[slot::POSITION_X];
                        p.base += by;
                        if !p.keys.is_empty() {
                            p.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by));
                        }
                        let Some(got) = r.render_over_plate(&next, &s.layers, frame, width, height, 1, &plate) else {
                            whole += 1;
                            continue;
                        };
                        over += 1;
                        let mut fresh = Renderer::new();
                        fresh.set_packs(packs.clone());
                        let full = fresh.render(&next, frame, width, height);
                        let differ = got.data().iter().zip(full.data()).filter(|(a, b)| a != b).count();
                        if differ > 0 {
                            println!("DIFFER {name} frame {frame} layer {i} by {by}: {differ} bytes");
                            wrong.push(format!("{name} frame {frame} layer {i} by {by}: {differ} bytes"));
                        }
                    }
                }
            }
            println!("{name}: {over} over, {whole} whole, {:.1} s", began.elapsed().as_secs_f64());
        }
        println!("{over} steps over a kept picture, {whole} drawn whole, {} differ", wrong.len());
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Blurred, the dragged layer is averaged together with those next to it
    /// that move too: the kept picture ends beneath them, whether or not they
    /// are on the move at the frame.
    #[test]
    fn what_blurs_together_is_drawn_together_over_the_kept_picture() {
        let keyed = |s: &Scene, i: usize, from: f64, to: f64| {
            let mut next = s.clone();
            let l = Arc::make_mut(&mut next.layers[i]);
            l.motion_blur = true;
            l.p[slot::POSITION_X].keys.edit(|list| {
                list.clear();
                wavy_core::keys::set(list, 0.0, from);
                wavy_core::keys::set(list, 8.0, to);
            });
            next
        };
        let mut still = stack();
        still.motion_blur = true;
        // The dragged square alone blurs; with the circle beneath it; with that
        // and what lies between them, hidden, in a group or a light.
        let alone = keyed(&still, 3, 0.0, 300.0);
        let together = keyed(&alone, 4, 40.0, 340.0);
        let mut between = together.clone();
        let mut hidden = Arc::unwrap_or_clone(shape("hidden", "rect", 0.0, 0.0, 9.0, Color::rgba8(1, 2, 3, 255)));
        hidden.visible = false;
        let mut member = Arc::unwrap_or_clone(shape("member", "rect", 0.0, 0.0, 9.0, Color::rgba8(1, 2, 3, 255)));
        member.group_id = "nowhere".into();
        between.layers.insert(4, Arc::new(hidden));
        between.layers.insert(4, Arc::new(member));
        for (start, low, what) in [(alone, 3, "alone"), (together, 4, "together"), (between, 6, "with others between")] {
            let (mut r, plate) = (Renderer::new(), Plate::default());
            for by in [-30.0, 20.0, 55.0] {
                let next = keyed(&start, 3, by, 300.0 + by);
                let over = r.render_over_plate(&next, &start.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
                assert_eq!(over.data(), Renderer::new().render(&next, 4.0, 320, 180).data(), "{what}, by {by}");
                assert_eq!(plate.made.lock().unwrap().as_ref().map(|m| m.low), Some(low), "{what}");
            }
        }
        // Its switch put on as it is dragged: a picture that held what now
        // blurs with it no longer serves.
        let circle = keyed(&still, 4, 40.0, 340.0);
        let (mut r, plate) = (Renderer::new(), Plate::default());
        let _ = r.render_over_plate(&moved(&circle, 3, 90.0), &circle.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
        assert_eq!(plate.made.lock().unwrap().as_ref().map(|m| m.low), Some(3));
        let next = keyed(&circle, 3, 0.0, 300.0);
        let over = r.render_over_plate(&next, &circle.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
        assert_eq!(over.data(), Renderer::new().render(&next, 4.0, 320, 180).data());
        assert_eq!(plate.made.lock().unwrap().as_ref().map(|m| m.low), Some(4));
    }

    /// A group dragged: its members, further down the list, are drawn in it.
    #[test]
    fn a_dragged_group_is_drawn_over_a_kept_picture_too() {
        let mut start = stack();
        let mut group = Layer::new();
        group.kind = "group".into();
        group.duration = 30.0;
        group.p[slot::POSITION_X].base = 160.0;
        group.p[slot::POSITION_Y].base = 90.0;
        let mut member = shape("member", "star", 190.0, 60.0, 80.0, Color::rgba8(240, 240, 240, 255));
        Arc::make_mut(&mut member).group_id = group.id.clone();
        start.layers.insert(3, Arc::new(group));
        start.layers.push(member);
        let plate = Plate::default();
        let mut r = Renderer::new();
        for x in [120.0, 200.0] {
            let next = moved(&start, 3, x);
            let over = r.render_over_plate(&next, &start.layers, 4.0, 320, 180, 1, &plate).expect("a plate");
            assert_eq!(over.data(), Renderer::new().render(&next, 4.0, 320, 180).data());
        }
    }

    /// What a step of a drag takes, over the kept picture and drawn whole, on
    /// renderers kept warm: the topmost layers of the projects in
    /// $WAVY_PLATE_DEMOS named in $WAVY_PLATE_TIMED, at full size.
    #[test]
    #[ignore]
    fn what_a_step_of_a_drag_takes() {
        let folder = std::path::PathBuf::from(std::env::var_os("WAVY_PLATE_DEMOS").expect("a folder of projects"));
        let effects = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(Packs::load(&effects));
        for name in std::env::var("WAVY_PLATE_TIMED").expect("project names").split(',') {
            let s = wavy_core::project::read_project(&std::fs::read(folder.join(format!("{name}.wavyflo"))).unwrap()).expect("a project");
            let (width, height, frame) = (s.width as u32, s.height as u32, f64::from(s.frames / 2));
            let Some(i) = (0..s.layers.len()).find(|&i| {
                let l = &s.layers[i];
                plain(l) && l.visible && frame >= l.start && frame < l.start + l.duration && !matches!(l.kind.as_bytes(), b"effect")
            }) else {
                continue;
            };
            let (mut over, mut whole) = (Renderer::new(), Renderer::new());
            over.set_packs(packs.clone());
            whole.set_packs(packs.clone());
            let plate = Plate::default();
            let (mut took_over, mut took_whole) = (Vec::new(), Vec::new());
            for step in 0..8 {
                let mut next = s.clone();
                let p = &mut Arc::make_mut(&mut next.layers[i]).p[slot::POSITION_X];
                let by = f64::from(step * 9 + 5);
                p.base += by;
                p.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by));
                let began = std::time::Instant::now();
                let kept = over.render_over_plate(&next, &s.layers, frame, width, height, 1, &plate).is_some();
                let a = began.elapsed().as_secs_f64() * 1000.0;
                let began = std::time::Instant::now();
                whole.render(&next, frame, width, height);
                let b = began.elapsed().as_secs_f64() * 1000.0;
                // The first step makes the picture.
                if step > 1 {
                    took_over.push(if kept { a } else { f64::NAN });
                    took_whole.push(b);
                }
            }
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            println!("{name}: layer {i} of {}, {width}x{height}: over {:.1} ms, whole {:.1} ms", s.layers.len(), mean(&took_over), mean(&took_whole));
        }
    }

    #[test]
    fn nothing_is_kept_where_what_is_beneath_could_change_too() {
        let mut start = stack();
        let square = start.layers[3].id.clone();
        let mut r = Renderer::new();
        // The layer under the square hangs from it: it moves with the drag.
        Arc::make_mut(&mut start.layers[4]).parent_id = square;
        let next = moved(&start, 3, 40.0);
        assert!(r.render_over_plate(&next, &start.layers, 4.0, 320, 180, 1, &Plate::default()).is_none());
        // Nothing changed: nothing to draw over a kept picture.
        assert!(r.render_over_plate(&start, &start.layers, 4.0, 320, 180, 1, &Plate::default()).is_none());
        // A 3D layer moved: seen by the camera in its place among the others.
        let mut deep = stack();
        Arc::make_mut(&mut deep.layers[3]).three_d = true;
        assert!(r.render_over_plate(&moved(&deep, 3, 40.0), &deep.layers, 4.0, 320, 180, 1, &Plate::default()).is_none());
    }
}
