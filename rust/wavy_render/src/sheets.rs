//! A frame laid on the processor, its shapes drawn at once: what its layers
//! lay behind a shape that waits is gathered as sheets -- a kept picture and
//! where it goes, or the part of the layer's picture it drew in -- and laid in
//! turn. Anything that must see the frame as it is so far (an Effect Layer, a
//! group, a matte, another blend mode) has the sheets laid first
//! (Renderer::flush_sheets), so the order never changes. (On the card a frame
//! is put together another way: staged.rs.)

use std::sync::Arc;

use tiny_skia::{FilterQuality, Pixmap, Transform as Sk};
use wavy_gpu::Still;

pub(crate) enum Pixels {
    /// A picture kept between frames (a layer's raster), shared.
    Kept(Arc<Still>),
    /// The part of a layer's picture it drew in, cut out.
    Own(Pixmap),
    /// A shape still to be drawn apart, and the box it draws in: drawn with
    /// the others of its frame at once, on every core, when the sheets are
    /// laid.
    Shape(Box<crate::shapes::Prepared>, [u32; 4]),
    /// A shape that drew nothing.
    Nothing,
}

impl Pixels {
    fn pixmap(&self) -> Option<&Pixmap> {
        match self {
            Pixels::Kept(p) => Some(p.pixels()),
            Pixels::Own(p) => Some(p),
            Pixels::Shape(..) | Pixels::Nothing => None,
        }
    }
}

/// Where a sheet goes, as the processor would lay it.
#[derive(Clone, Copy)]
pub(crate) enum Way {
    /// At whole pixel (x, y), as it is.
    Put(i32, i32),
    /// Through a transform, read as asked.
    Read(Sk, FilterQuality),
}

pub(crate) struct Pending {
    pub pixels: Pixels,
    pub way: Way,
    pub opacity: f32,
}

/// The most the sheets waiting may hold, in bytes, before they are laid (each
/// thread that draws frames has sheets of its own).
const MOST_HERE: usize = 64 << 20;

/// How large a part of a layer's picture, in pixels, is cut out to wait on
/// the processor behind the shapes that do: so much for each of them, and
/// never more than `LARGE`. A larger one has everything laid at once instead:
/// copying it would cost more than the shapes gain drawn together (and past
/// `LARGE`, each copy is memory taken from the system anew: measured, a third
/// slower at four times it).
const FOR_EACH_SHAPE: usize = 4096;
const LARGE: usize = crate::share::WORK;

/// The sheets a pass of layers has gathered and not laid yet, in order.
///
/// Only shapes are worth waiting for (they are drawn at once when the sheets
/// are laid): what comes while none waits is laid as it comes, so nothing is
/// ever gathered ahead of the first of them.
#[derive(Default)]
pub(crate) struct Gathered {
    list: Vec<Pending>,
    /// What they hold, or will once their shapes are drawn.
    bytes: usize,
    /// How many shapes are still to be drawn.
    shapes: usize,
}

impl Gathered {
    pub(crate) fn push(&mut self, p: Pending) {
        self.bytes += match &p.pixels {
            Pixels::Shape(_, b) => (b[2] - b[0]) as usize * (b[3] - b[1]) as usize * 4,
            other => other.pixmap().map_or(0, |px| px.data().len()),
        };
        self.shapes += usize::from(matches!(p.pixels, Pixels::Shape(..)));
        self.list.push(p);
    }

    /// Whether they hold as much as they may: to be laid now.
    pub(crate) fn full(&self) -> bool {
        self.bytes >= MOST_HERE
    }

    /// Whether a picture that could be laid now is better gathered: only behind
    /// shapes that wait.
    pub(crate) fn wait(&self) -> bool {
        self.shapes > 0
    }

    /// The same for a part of a layer's picture that would be cut out to
    /// wait, `b` its box.
    pub(crate) fn wait_for_part(&self, b: [u32; 4]) -> bool {
        (b[2] - b[0]) as usize * (b[3] - b[1]) as usize <= (self.shapes * FOR_EACH_SHAPE).min(LARGE)
    }

    pub(crate) fn clear(&mut self) {
        self.list.clear();
        (self.bytes, self.shapes) = (0, 0);
    }
}

/// The sheets laid over `canvas` in turn and the list emptied: the shapes
/// among them drawn first, all at once.
pub(crate) fn flush(canvas: &mut Pixmap, gathered: &mut Gathered) {
    if gathered.list.is_empty() {
        return;
    }
    let shapes = gathered.shapes;
    let list = &mut gathered.list;
    let drawn = |p: &mut Pending| {
        if let Pixels::Shape(shape, b) = &p.pixels {
            p.pixels = shape.draw_apart(*b).map_or(Pixels::Nothing, Pixels::Own);
        }
    };
    // (One by itself is not worth handing to another thread.)
    if shapes > 1 {
        crate::share::chunks(list, 1, |_, one| one.iter_mut().for_each(drawn));
    } else if shapes == 1 {
        list.iter_mut().for_each(drawn);
    }
    for p in list.iter_mut() {
        on_the_processor(canvas, p);
    }
    gathered.clear();
}

/// One sheet laid as the frame was always laid.
fn on_the_processor(canvas: &mut Pixmap, p: &mut Pending) {
    match (&mut p.pixels, p.way) {
        (Pixels::Own(own), Way::Put(x, y)) => {
            if p.opacity < 1.0 {
                let all = [0, 0, own.width(), own.height()];
                crate::lay::fade_box(own, all, p.opacity, None);
            }
            crate::lay::put(canvas, own, x, y);
        }
        (pixels, Way::Put(x, y)) => {
            let Some(px) = pixels.pixmap() else { return };
            if p.opacity >= 1.0 {
                crate::lay::put(canvas, px, x, y);
            } else {
                let t = Sk::from_translate(x as f32, y as f32);
                crate::draw_read(canvas, px, t, p.opacity, FilterQuality::Nearest);
            }
        }
        (pixels, Way::Read(t, quality)) => {
            let Some(px) = pixels.pixmap() else { return };
            crate::draw_read(canvas, px, t, p.opacity, quality);
        }
    }
}

/// A frame whose shapes wait and are drawn at once is, to the byte, the frame
/// of its layers each drawn on its own and laid in turn.
#[cfg(test)]
mod gathered {
    use super::*;
    use crate::{lay, paint_order, Frames, Renderer};
    use wavy_core::project::{read_project, Scene};

    fn scene(layers: &[String]) -> Scene {
        let text = format!(
            r##"{{"format": "wavy-flo", "composition": {{"width": 1920, "height": 1080, "fps": 30, "duration": 60}}, "background": "#00000000", "layers": [{}]}}"##,
            layers.join(",")
        );
        read_project(text.as_bytes()).expect("the project reads")
    }

    fn layer(i: usize, kind: &str, at: (f64, f64), size: (f64, f64), more: &str) -> String {
        let value = |v: f64| format!(r#"{{"value": {v}, "keyframes": []}}"#);
        format!(
            r##"{{"id": "L{i}", "name": "L{i}", "type": "{kind}", "duration": 60, "appliedEffects": {{}}, "surfaceEffects": {{}}, "effectOrder": [], {more}
                "properties": {{"positionX": {}, "positionY": {}, "shapeWidth": {}, "shapeHeight": {}, "rotation": {}, "opacity": {}}}}}"##,
            value(at.0),
            value(at.1),
            value(size.0),
            value(size.1),
            value((i * 17 % 90) as f64),
            value(if i % 4 == 3 { 0.45 } else { 1.0 }),
        )
    }

    /// The frame drawn whole, and layer by layer; how many bytes differ.
    fn differing(s: &Scene) -> usize {
        let (w, h) = (1920, 1080);
        let mut whole = Pixmap::new(w, h).unwrap();
        Renderer::new().paint(&mut whole, s, 0.0, None, 0.0);
        let mut turn = Pixmap::new(w, h).unwrap();
        let mut r = Renderer::new();
        for i in paint_order(s, &Frames::new(s), 0.0) {
            let mut own = Pixmap::new(w, h).unwrap();
            r.paint(&mut own, s, 0.0, Some(i), 0.0);
            lay::lay(&mut turn, &mut own, 1.0, tiny_skia::BlendMode::SourceOver, None);
        }
        // (In colours enough that one laid out of its turn would show.)
        let colours: std::collections::HashSet<&[u8]> = turn.data().chunks_exact(4).filter(|p| p[3] == 255).collect();
        assert!(colours.len() > 40, "{} colours", colours.len());
        whole.data().iter().zip(turn.data()).filter(|(a, b)| a != b).count()
    }

    #[test]
    fn every_kind_of_shape_in_its_turn() {
        let mut layers = Vec::new();
        for i in 0..90usize {
            // Some past the frame's edges, some outside it altogether.
            let at = ((i * 211 % 2100) as f64 - 90.0 + i as f64 * 0.37, (i * 137 % 1240) as f64 - 80.0 + i as f64 * 0.21);
            let colour = format!(r##""fillColor": "#{:02x}{:02x}{:02x}""##, i * 53 % 256, i * 97 % 256, 255 - i * 31 % 256);
            let (kind, size, more) = match i % 9 {
                0 => ("rect", (90.0, 60.0), String::new()),
                1 => ("circle", (70.0, 70.0), r##""strokeWidth": 5.0, "strokeMode": 0, "strokeColor": "#80ffffff","##.to_string()),
                2 => ("star", (110.0, 100.0), r##""strokeWidth": 6.0, "strokeMode": 1, "strokeColor": "#ffffff","##.to_string()),
                3 => ("star", (90.0, 90.0), r##""strokeWidth": 4.0, "strokeMode": 2, "strokeColor": "#20c0ff","##.to_string()),
                // A hairline, a shape too large to be drawn apart, a gradient.
                4 => ("circle", (80.0, 50.0), r##""strokeWidth": 0.6, "strokeMode": 2, "strokeColor": "#ffffff","##.to_string()),
                5 => ("circle", (620.0, 480.0), String::new()),
                6 => ("rect", (120.0, 90.0), r##""blur": 3,"##.to_string()),
                7 => ("text", (0.0, 0.0), r##""text": "WAVY", "fontSize": 60, "fontFamily": "Arial", "textColor": "#ffe080","##.to_string()),
                _ => ("rect", (100.0, 80.0), String::new()),
            };
            let mut l = layer(i, kind, at, size, &format!("{more} {colour},"));
            if i % 9 == 8 {
                l = l.replace(r#""appliedEffects": {}, "surfaceEffects": {}"#, r##""appliedEffects": {"Gradient": true}, "surfaceEffects": {"Gradient": {"start": "#ff6a00", "end": "#6633ff", "angle": 30}}"##);
            }
            layers.push(l);
        }
        assert_eq!(differing(&scene(&layers)), 0);
    }

    /// More than may wait at once (`MOST_HERE`): laid in parts, in order.
    #[test]
    fn more_than_may_wait() {
        let bars: Vec<String> = (0..180).map(|i| layer(90 * i, "rect", (960.0, 20.0 + i as f64 * 5.7), (1900.0, 56.0), &format!(r##""fillColor": "#{:02x}40{:02x}","##, i * 53 % 256, i * 97 % 256))).collect();
        let s = scene(&bars);
        assert!(1900 * 56 * 4 * s.layers.len() > MOST_HERE);
        assert_eq!(differing(&s), 0);
    }
}
