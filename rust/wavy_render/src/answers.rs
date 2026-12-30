//! What expressions ask of the renderer (wavy_core's project::services): a
//! mask's or a shape's outline, sourceRectAtTime's box and sampleImage's
//! colour. Installed once, by the first renderer made.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

use wavy_core::project::frame::{shown_layer, with_shown, Frames};
use wavy_core::project::services::{self, Outline, Sample, Services};
use wavy_core::project::{Json, Object};

use crate::{maskshapes, packs, shapes, Renderer};

/// The effect packs the app's renderer runs, for sampleImage to run too.
static PACKS: Mutex<Option<Arc<packs::Packs>>> = Mutex::new(None);

pub fn install() {
    services::install(Box::new(Answers));
}

pub fn set_packs(packs: Arc<packs::Packs>) {
    if let Ok(mut kept) = PACKS.lock() {
        *kept = Some(packs);
    }
}

pub(crate) struct Answers;

thread_local! {
    /// The renderer sampleImage and a text's box are measured with, one a thread.
    static SPARE: RefCell<Option<Box<Renderer>>> = const { RefCell::new(None) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// A renderer to measure with, given back after; one asked for while it is
/// out (a layer sampling a layer that samples) is made for the moment.
fn with_renderer<R>(run: impl FnOnce(&mut Renderer) -> R) -> R {
    let mut renderer = SPARE.with(|s| s.borrow_mut().take()).unwrap_or_else(|| Box::new(Renderer::aside()));
    if let Some(packs) = PACKS.lock().ok().and_then(|p| p.clone()) {
        renderer.packs = packs;
    }
    let result = run(&mut renderer);
    SPARE.with(|s| *s.borrow_mut() = Some(renderer));
    result
}

impl Services for Answers {
    fn outline(&self, frames: &Frames, li: usize, mask: Option<usize>, t: f64) -> Result<Outline, String> {
        let l = &frames.scene.layers[li];
        let mut out = Outline::default();
        if let Some(m) = mask {
            let object = l.masks.get(m).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
            let carried = maskshapes::offset_at(l, &object, frames, li, t);
            for (i, node) in maskshapes::points_at(l, m, t).iter().enumerate() {
                let Some(o) = node.as_object() else { continue };
                if i > 0 && o.bool_or("break", false) {
                    break;
                }
                let p = maskshapes::point(node, "p");
                out.points.push((p.0 + carried.0, p.1 + carried.1));
                out.ins.push(maskshapes::point(node, "in"));
                out.outs.push(maskshapes::point(node, "out"));
            }
            out.closed = maskshapes::closed(&object);
            return Ok(out);
        }
        match shapes::own_outline(l, frames, li, t) {
            Some(found) => Ok(found),
            None => Err("a layer that is not a shape has no path of its own: ask one of its masks, mask(\"Mask 1\").maskPath".to_string()),
        }
    }

    fn source_rect(&self, frames: &Frames, li: usize, t: f64, extents: bool) -> [f64; 4] {
        let s = frames.scene;
        let l = &s.layers[li];
        if l.kind == "shape" || shapes::parametric(l) {
            return shapes::source_box(l, frames, li, t, extents);
        }
        with_renderer(|renderer| {
            // The letters as they show at that frame: the Source Text worked out.
            let shown = shown_layer(s, li, t + l.start);
            let l = shown.as_ref().unwrap_or(l);
            if l.kind == "text" {
                if let Some((_, _, Some(ink))) = renderer.letters.measure(l) {
                    return [ink.x, ink.y, ink.w, ink.h];
                }
            }
            let b = renderer.layer_own_bounds(l, s, frames, li, s.frame - l.start);
            [b.x, b.y, b.w, b.h]
        })
    }

    fn sample(&self, frames: &Frames, li: usize, sample: Sample) -> [f64; 4] {
        let nothing = [0.0; 4];
        // Two layers sampling each other would draw each other for ever.
        if DEPTH.with(Cell::get) >= 2 {
            return nothing;
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let result = with_renderer(|renderer| sample_with(renderer, frames, li, sample));
        DEPTH.with(|d| d.set(d.get() - 1));
        result
    }
}

/// The average colour of a layer's own picture over the box round a point.
fn sample_with(renderer: &mut Renderer, frames: &Frames, li: usize, sample: Sample) -> [f64; 4] {
    let nothing = [0.0; 4];
    let shown = with_shown(frames.scene, sample.frame);
    let mut scene = shown.unwrap_or_else(|| frames.scene.clone());
    if !sample.effects {
        let l = Arc::make_mut(&mut scene.layers[li]);
        l.applied_effects = Object::new();
        l.blur = 0.0;
        l.glow = 0.0;
        l.shadow = 0.0;
    }
    let found = renderer.content_bounds(&scene, li, sample.frame);
    let (mut rx, mut ry) = sample.radius;
    if found.is_empty() || !rx.is_finite() || !ry.is_finite() {
        return nothing;
    }
    let Some(picture) = renderer.layer_alone(&scene, li, sample.frame) else { return nothing };
    // Layer units to the picture's pixels: one to one, unless the layer is
    // larger than such a picture is made.
    let (width, height) = (f64::from(picture.width()), f64::from(picture.height()));
    let sx = width / found.w.ceil().max(1.0);
    let sy = height / found.h.ceil().max(1.0);
    let px = (sample.at.0 - found.x) * sx;
    let py = (sample.at.1 - found.y) * sy;
    rx = (rx * sx).max(1e-3);
    ry = (ry * sy).max(1e-3);
    if !px.is_finite() || !py.is_finite() {
        return nothing;
    }
    let x0 = ((px - rx).max(-1.0).floor() as i64).max(0);
    let x1 = ((px + rx).min(width + 1.0).ceil() as i64).min(i64::from(picture.width()));
    let y0 = ((py - ry).max(-1.0).floor() as i64).max(0);
    let y1 = ((py + ry).min(height + 1.0).ceil() as i64).min(i64::from(picture.height()));
    if x1 <= x0 || y1 <= y0 {
        return nothing;
    }
    let data = picture.data();
    let mut sum = [0.0f64; 4];
    for y in y0..y1 {
        let wy = ((y + 1) as f64).min(py + ry) - (y as f64).max(py - ry);
        if wy <= 0.0 {
            continue;
        }
        for x in x0..x1 {
            let wx = ((x + 1) as f64).min(px + rx) - (x as f64).max(px - rx);
            if wx <= 0.0 {
                continue;
            }
            let at = (y as usize * picture.width() as usize + x as usize) * 4;
            for k in 0..4 {
                sum[k] += f64::from(f32::from(data[at + k]) / 255.0) * wx * wy;
            }
        }
    }
    let mut r = nothing;
    let alpha = sum[3] / (4.0 * rx * ry);
    if sum[3] > 1e-12 {
        for k in 0..3 {
            r[k] = (sum[k] / sum[3]).clamp(0.0, 1.0);
        }
    }
    r[3] = alpha.clamp(0.0, 1.0);
    r
}

#[cfg(test)]
mod tests {
    use wavy_core::project::frame::Frames;
    use wavy_core::project::{read_project, slot, Scene};

    fn scene(layers: &str) -> Scene {
        let text = format!(r##"{{"format": "wavy-flo", "composition": {{"width": 320, "height": 180, "fps": 30, "duration": 90}}, "layers": [{layers}]}}"##);
        read_project(text.as_bytes()).expect("the project reads")
    }

    /// Layer 0's rotation as `expression` makes it, and why it failed.
    fn ask(s: &Scene, expression: &str) -> (f64, Option<String>) {
        let mut s = s.clone();
        let l = std::sync::Arc::make_mut(&mut s.layers[0]);
        wavy_core::edit::set_expression_text(&mut l.p[slot::ROTATION], expression);
        let f = Frames::new(&s);
        (f.value(0, slot::ROTATION as i32, 0.0), f.expression_failure(0, slot::ROTATION, 0.0))
    }

    fn gives(s: &Scene, expression: &str, wanted: f64, within: f64) {
        let (got, why) = ask(s, expression);
        assert!(why.is_none() && (got - wanted).abs() <= within, "{expression}: {got}, not {wanted} ({why:?})");
    }

    #[test]
    fn a_layers_box_colour_and_paths_are_asked_of_the_renderer() {
        let _renderer = crate::Renderer::new();
        let s = scene(
            r##"{"id": "r", "name": "Reader", "type": "shape", "shapeKind": "rect", "duration": 90},
                {"id": "b", "name": "Box", "type": "shape", "shapeKind": "rect", "duration": 90, "color": "#ff0000",
                 "properties": {"positionX": {"value": 160}, "positionY": {"value": 90}, "shapeWidth": {"value": 100}, "shapeHeight": {"value": 40}},
                 "masks": [{"name": "Mask 1", "closed": true, "inverted": false, "points": [{"p": [-10, -10]}, {"p": [10, -10]}, {"p": [10, 10]}, {"p": [-10, 10]}]}]},
                {"id": "t", "name": "Title", "type": "text", "text": "Hello", "duration": 90}"##,
        );
        gives(&s, "thisComp.layer('Box').sourceRectAtTime().width", 100.0, 1e-6);
        gives(&s, "thisComp.layer('Box').sourceRectAtTime().left", -50.0, 1e-6);
        let (letters, why) = ask(&s, "thisComp.layer('Title').sourceRectAtTime().width");
        assert!(why.is_none() && letters > 20.0, "{letters} {why:?}");
        // A shape's own outline, and a mask's.
        gives(&s, "thisComp.layer('Box').mask('Mask 1').maskPath.points().length", 4.0, 0.0);
        gives(&s, "thisComp.layer('Box').mask(1).maskPath.points()[2][0]", 10.0, 1e-9);
        gives(&s, "thisComp.layer('Box').mask(1).maskPath.pointOnPath(0.375)[1]", 0.0, 1e-9);
        gives(&s, "thisComp.layer('Box').mask(1).maskPath.tangentOnPath(0.375)[1]", 1.0, 1e-9);
        gives(&s, "thisComp.layer('Box').mask(1).maskPath.isClosed()", 1.0, 0.0);
        gives(&s, "thisComp.layer('Box').mask(1).maskOpacity", 100.0, 0.0);
        // The colour of the box's own picture: red inside, nothing outside.
        gives(&s, "thisComp.layer('Box').sampleImage([0, 0], [1, 1])[0]", 1.0, 0.01);
        gives(&s, "thisComp.layer('Box').sampleImage([0, 0], [1, 1])[3]", 1.0, 0.01);
        gives(&s, "thisComp.layer('Box').sampleImage([200, 0], [1, 1])[3]", 0.0, 0.0);
    }

    #[test]
    fn a_source_text_is_drawn_as_that_text_typed_would_be() {
        let text = |typed: &str, expression: &str| {
            scene(&format!(
                r##"{{"id": "t", "name": "Title", "type": "text", "text": "{typed}", "duration": 90, "textExpression": "{expression}",
                     "properties": {{"positionX": {{"value": 160}}, "positionY": {{"value": 90}}}}}}"##
            ))
        };
        let mut renderer = crate::Renderer::new();
        let worked = renderer.render(&text("Hi", "Math.floor(time) + ' s'"), 45.0, 320, 180);
        let typed = renderer.render(&text("1 s", ""), 45.0, 320, 180);
        let before = renderer.render(&text("Hi", "Math.floor(time) + ' s'"), 20.0, 320, 180);
        assert!(worked.data() == typed.data(), "drawn as typed");
        assert!(before.data() != worked.data(), "and it changes over time");
        let s = text("Hi", "Math.floor(time) + ' s'");
        let box_of = |renderer: &mut crate::Renderer, s: &Scene| renderer.own_bounds(s, 0, 45.0);
        let a = box_of(&mut renderer, &s);
        let b = box_of(&mut renderer, &text("1 s", ""));
        assert!((a.w - b.w).abs() < 1e-9 && a.w > 0.0, "{} and {}", a.w, b.w);
    }

    #[test]
    fn a_range_amount_says_how_much_reaches_each_letter() {
        let text = |animation: &str| {
            let mut s = scene(&format!(
                r##"{{"id": "t", "name": "Title", "type": "text", "text": "Wavy", "duration": 90, "characterAnimation": {animation},
                     "properties": {{"positionX": {{"value": 160}}, "positionY": {{"value": 90}}}}}}"##
            ));
            std::sync::Arc::make_mut(&mut s.layers[0]).p[slot::STRENGTH_IN].base = 0.0;
            s
        };
        let mut renderer = crate::Renderer::new();
        let mut draw = |animation: &str| renderer.render(&text(animation), 0.0, 320, 180);
        let plain = draw("{}");
        let moved = draw(r##"{"enabled": true, "y": 40, "opacity": 100}"##);
        assert!(plain.data() != moved.data(), "held at In 0 the letters stand below");
        // Its letters drawn one by one, standing where they are.
        let standing = draw(r##"{"enabled": true, "y": 0, "opacity": 100}"##);
        assert!(draw(r##"{"enabled": true, "y": 40, "opacity": 100, "rangeExpression": "0"}"##).data() == standing.data(), "an Amount of 0 reaches nothing");
        assert!(draw(r##"{"enabled": true, "y": 40, "opacity": 100, "rangeExpression": "selectorValue"}"##).data() == moved.data(), "the Range's own answer");
        let some = draw(r##"{"enabled": true, "y": 40, "opacity": 100, "rangeExpression": "textIndex % 2 ? selectorValue : 0"}"##);
        assert!(some.data() != moved.data() && some.data() != standing.data(), "every other letter");
        assert!(draw(r##"{"enabled": true, "y": 40, "opacity": 100, "rangeExpression": "nonsense("}"##).data() == moved.data(), "one that does not read is left out");
    }

    /// Letters drawn one by one (a Text Animation) keep their outlines under
    /// every letter: a wide stroke covers no more of the letters than it does
    /// with all of them drawn together.
    #[test]
    fn animated_letters_keep_their_strokes_underneath() {
        let text = |animation: &str| {
            scene(&format!(
                r##"{{"id": "t", "type": "text", "text": "WAVY", "duration": 90, "fontSize": 80, "color": "#ffffff", "tracking": -20,
                     "textStrokes": [{{"width": 12, "color": "#ff0000", "mode": 1}}], "characterAnimation": {animation},
                     "properties": {{"positionX": {{"value": 160}}, "positionY": {{"value": 90}}}}}}"##
            ))
        };
        let mut renderer = crate::Renderer::new();
        let mut white = |animation: &str| {
            let picture = renderer.render(&text(animation), 0.0, 320, 180);
            picture.data().chunks(4).filter(|p| p[0] > 240 && p[1] > 240 && p[2] > 240).count()
        };
        let together = white("{}");
        let apart = white(r##"{"enabled": true, "y": 0, "opacity": 100}"##);
        assert!(together > 500 && apart * 100 >= together * 98, "{apart} of {together}");
    }

    #[test]
    fn paragraphs_are_spaced_and_indented() {
        let mut renderer = crate::Renderer::new();
        let mut size = |more: &str| {
            let s = scene(&format!(r##"{{"id": "t", "type": "text", "text": "Wavy\nFlow", "duration": 90, "align": "left"{more}}}"##));
            renderer.text_size(&s.layers[0]).expect("letters")
        };
        let plain = size("");
        let spaced = size(r##", "paragraphSpace": 20"##);
        assert!((spaced.1 - plain.1 - 20.0).abs() < 1e-9 && spaced.0 == plain.0, "room between the paragraphs only: {plain:?} {spaced:?}");
        let inset = size(r##", "indentStart": 10, "indentEnd": 5"##);
        assert!((inset.0 - plain.0 - 15.0).abs() < 1e-9 && inset.1 == plain.1, "{plain:?} {inset:?}");
        let first = size(r##", "indentFirst": 25"##);
        assert!((first.0 - plain.0 - 25.0).abs() < 1e-9, "{plain:?} {first:?}");
        // A hanging first line goes back no further than the start indent.
        assert_eq!(size(r##", "indentFirst": -25"##), plain);
        // In a box, the room taken from the lines' width breaks them sooner.
        let boxed = size(r##", "paragraphWidth": 400"##);
        let narrow = size(r##", "paragraphWidth": 400, "indentStart": 370"##);
        assert!(narrow.1 > boxed.1, "{boxed:?} {narrow:?}");
    }
}
