//! Letters with colours of their own: emoji. Apple's face (and Google's)
//! keeps each as a picture, at a few sizes; Microsoft's as outlines laid one
//! over another, each in its colour. Either is drawn as it is wherever a
//! letter is, moved, turned and faded with it; its silhouette stands for it
//! wherever an outline is wanted: strokes, masks, shapes, extruded walls.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use swash::scale::{ScaleContext, Source, StrikeWith};
use swash::zeno::{Command, PathData};
use swash::{FontRef, TableProvider};
use tiny_skia::{Color, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Transform as Sk};
use wavy_core::project::transform::Transform;

use crate::raster::{Rect, Way};
use crate::Placed;

/// The faces emoji are taken from: the first of them that is installed.
pub(crate) const FACES: [&str; 4] = ["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", "Twemoji Mozilla"];

/// Characters that are emoji unless told to be text (Unicode's
/// Emoji_Presentation, emoji-data.txt 16.0).
const BY_DEFAULT: [(u32, u32); 80] = [
    (0x231A, 0x231B),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F1E6, 0x1F1FF),
    (0x1F201, 0x1F201),
    (0x1F21A, 0x1F21A),
    (0x1F22F, 0x1F22F),
    (0x1F232, 0x1F236),
    (0x1F238, 0x1F23A),
    (0x1F250, 0x1F251),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA89),
    (0x1FA8F, 0x1FAC6),
    (0x1FACE, 0x1FADC),
    (0x1FADF, 0x1FAE9),
    (0x1FAF0, 0x1FAF8),
];

/// Whether `c`, with `next` after it, is written as an emoji: told so by the
/// selector after it (U+FE0F, or U+FE0E for text) or by a skin's colour, else
/// as Unicode has it.
pub(crate) fn is_emoji(c: char, next: Option<char>) -> bool {
    match next {
        Some('\u{FE0E}') => false,
        Some('\u{FE0F}') => true,
        Some('\u{1F3FB}'..='\u{1F3FF}') if c > '\u{2000}' => true,
        _ => {
            let c = u32::from(c);
            c >= BY_DEFAULT[0].0 && BY_DEFAULT.binary_search_by(|&(from, to)| if to < c { std::cmp::Ordering::Less } else if from > c { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }).is_ok()
        }
    }
}

/// One such letter of a face, for any size it is set at: its point (0, 0) is
/// the pen on the baseline, y down, as large as the face at `em` pixels.
pub(crate) struct Emoji {
    em: f32,
    look: Look,
    /// What it covers by half or more, wound so that a winding fill covers
    /// the same; and the box of all it touches.
    silhouette: Path,
    ink: Rect,
}

enum Look {
    /// A picture and its halves, the quarter of each other's pixels, down to
    /// a few; where the first one's top left lies; and it twice and four times
    /// as large, made once wanted so.
    Picture(Vec<Pixmap>, (f32, f32), [OnceLock<Option<Pixmap>>; 2]),
    /// Outlines from the lowest up, each in its colour (none: the text's).
    Layers(Vec<(Path, Option<[f32; 4]>)>),
}

/// Those met so far, and which faces have any.
#[derive(Default)]
pub(crate) struct Known {
    faces: HashMap<cosmic_text::fontdb::ID, bool>,
    letters: HashMap<(cosmic_text::fontdb::ID, u16), Option<Arc<Emoji>>>,
}

/// So many kept: their pictures take a tenth of a megabyte each.
const KEPT: usize = 512;

impl Known {
    /// The letter of `font` with colours of its own; none for one without.
    pub(crate) fn of(&mut self, scale: &mut ScaleContext, id: cosmic_text::fontdb::ID, font: &FontRef, glyph: u16) -> Option<Arc<Emoji>> {
        let coloured = *self.faces.entry(id).or_insert_with(|| [b"sbix", b"CBDT", b"COLR"].iter().any(|t| font.table_by_tag(swash::tag_from_bytes(t)).is_some()));
        if !coloured {
            return None;
        }
        if self.letters.len() >= KEPT {
            self.letters.clear();
        }
        self.letters.entry((id, glyph)).or_insert_with(|| read(scale, font, glyph).map(Arc::new)).clone()
    }
}

fn read(scale: &mut ScaleContext, font: &FontRef, glyph: u16) -> Option<Emoji> {
    pictured(scale, font, glyph).or_else(|| layered(scale, font, glyph))
}

/// The largest picture the face keeps of it.
fn pictured(scale: &mut ScaleContext, font: &FontRef, glyph: u16) -> Option<Emoji> {
    let em = f32::from(font.color_strikes().find_by_largest_ppem(glyph)?.ppem());
    let image = scale.builder(*font).size(em).build().scale_color_bitmap(glyph, StrikeWith::LargestSize)?;
    debug_assert!(matches!(image.source, Source::ColorBitmap(_)));
    let (w, h) = (image.placement.width, image.placement.height);
    let mut pixels = image.data;
    for p in pixels.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    cleaned(&mut pixels, w as usize, h as usize);
    let first = Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(w, h)?)?;
    let at = (image.placement.left as f32, -image.placement.top as f32);
    let silhouette = silhouette(&first)?.transform(Sk::from_translate(at.0, at.1))?;
    let touched = |k: usize| first.data()[k * 4 + 3] > 0;
    let (mut ink, w) = ([w, h, 0, 0], w as usize);
    for k in (0..w * h as usize).filter(|&k| touched(k)) {
        let (x, y) = ((k % w) as u32, (k / w) as u32);
        ink = [ink[0].min(x), ink[1].min(y), ink[2].max(x + 1), ink[3].max(y + 1)];
    }
    let ink = Rect::new(f64::from(ink[0]) + f64::from(at.0), f64::from(ink[1]) + f64::from(at.1), f64::from(ink[2] - ink[0]), f64::from(ink[3] - ink[1]));
    let mut pictures = vec![first];
    while let Some(half) = pictures.last().and_then(halved) {
        pictures.push(half);
    }
    Some(Emoji { em, look: Look::Picture(pictures, at, Default::default()), silhouette, ink })
}

/// The faint pixels with nothing round them, that Apple's pictures have in two
/// of their corners, taken out: they are no part of what is drawn, and to be
/// seen once it is large.
fn cleaned(pixels: &mut [u8], w: usize, h: usize) {
    let covers = |pixels: &[u8], x: isize, y: isize| (0..w as isize).contains(&x) && (0..h as isize).contains(&y) && pixels[(y as usize * w + x as usize) * 4 + 3] > 0;
    for i in 0..w * h {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        if (1..64).contains(&pixels[i * 4 + 3]) && (0..9).filter(|k| *k != 4).all(|k| !covers(pixels, x + k % 3 - 1, y + k / 3 - 1)) {
            pixels[i * 4..i * 4 + 4].fill(0);
        }
    }
}

/// A picture `by` (2 or 4) times as large, as sharp as it was small. Read
/// between its pixels by Catmull and Rom's curve, an edge that took a pixel to
/// cross takes `by` of them; so every value is then moved away from the middle
/// of the least and the most its neighbourhood holds, as steeply as makes that
/// way one pixel again, and never past the two. Where they are close together
/// -- a sheen, a soft shadow -- it is left as it was read.
fn enlarged(picture: &Pixmap, by: usize) -> Option<Pixmap> {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let (bw, bh) = (w * by, h * by);
    let from: Vec<[f32; 4]> = picture.data().chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]].map(f32::from)).collect();
    let within = |v: isize, most: usize| v.clamp(0, most as isize - 1) as usize;
    // The least and the most of each pixel and the eight about it.
    let bounds: Vec<[[f32; 4]; 2]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            let mut both = [from[i]; 2];
            for k in 0..9 {
                let p = &from[within(y + k / 3 - 1, h) * w + within(x + k % 3 - 1, w)];
                for c in 0..4 {
                    both[0][c] = both[0][c].min(p[c]);
                    both[1][c] = both[1][c].max(p[c]);
                }
            }
            both
        })
        .collect();
    // Where the middle of each of the `by` lies among the pixels' middles: the
    // first of the four read, their weights, and how far past the second.
    let reads: Vec<(isize, [f32; 4], f32)> = (0..by)
        .map(|k| {
            let at = (k as f32 + 0.5) / by as f32 - 0.5;
            let t = at - at.floor();
            let (tt, ttt) = (t * t, t * t * t);
            (at.floor() as isize - 1, [-0.5 * t + tt - 0.5 * ttt, 1.0 - 2.5 * tt + 1.5 * ttt, 0.5 * t + 2.0 * tt - 1.5 * ttt, -0.5 * tt + 0.5 * ttt], t)
        })
        .collect();
    let mut out = Pixmap::new(bw as u32, bh as u32)?;
    crate::share::each_row(out.data_mut(), bw * 4, bw, |y, row| {
        let (top, down, ty) = &reads[y % by];
        let rows = [0, 1, 2, 3].map(|k| within((y / by) as isize + top + k, h) * w);
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let (left, across, tx) = &reads[x % by];
            let columns = [0, 1, 2, 3].map(|k| within((x / by) as isize + left + k, w));
            let mut read = [0f32; 4];
            for (row, dy) in rows.iter().zip(down) {
                for (column, dx) in columns.iter().zip(across) {
                    let p = &from[row + column];
                    (0..4).for_each(|c| read[c] += p[c] * dx * dy);
                }
            }
            // The bounds between the four pixels round it.
            let mut both = [[0f32; 4]; 2];
            for (row, dy) in [(rows[1], 1.0 - ty), (rows[2], *ty)] {
                for (column, dx) in [(columns[1], 1.0 - tx), (columns[2], *tx)] {
                    let b = &bounds[row + column];
                    (0..4).for_each(|c| {
                        both[0][c] += b[0][c] * dx * dy;
                        both[1][c] += b[1][c] * dx * dy;
                    });
                }
            }
            let [least, most] = both;
            let read = read.map(|v| v.clamp(0.0, 255.0));
            let sharpened = |c: usize, apart: f32| {
                let sharp = ((apart - 40.0) / 80.0).clamp(0.0, 1.0);
                let middle = (least[c] + most[c]) / 2.0;
                let moved = ((read[c] - middle) * by as f32 + middle).clamp(least[c], most[c]);
                read[c] + (moved - read[c]) * sharp
            };
            let covered = sharpened(3, most[3] - least[3]);
            // Over an edge of the emoji itself its colour stays what it was
            // there: it fades with the cover, neither sooner nor later.
            let apart = (0..3).fold(0f32, |a, c| a.max(most[c] - least[c]));
            let rim = ((most[3] - least[3]) / 64.0).clamp(0.0, 1.0);
            let kept = covered / read[3].max(1.0);
            for c in 0..3 {
                let inner = sharpened(c, apart);
                p[c] = ((inner + (read[c] * kept - inner) * rim).clamp(0.0, covered) + 0.5) as u8;
            }
            p[3] = (covered + 0.5) as u8;
        }
    });
    Some(out)
}

/// A picture half as wide and as high, each pixel the middle of four; none
/// for one of a few pixels.
fn halved(picture: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    if w.min(h) < 8 {
        return None;
    }
    // (An odd last column or row counts for two.)
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = Pixmap::new(hw as u32, hh as u32)?;
    let from = picture.data();
    for (y, row) in out.data_mut().chunks_exact_mut(hw * 4).enumerate() {
        let (above, below) = (y * 2 * w * 4, (y * 2 + 1).min(h - 1) * w * 4);
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let (left, right) = (x * 2 * 4, (x * 2 + 1).min(w - 1) * 4);
            for (c, v) in p.iter_mut().enumerate() {
                let sum: u32 = [above + left, above + right, below + left, below + right].iter().map(|&at| u32::from(from[at + c])).sum();
                *v = ((sum + 2) / 4) as u8;
            }
        }
    }
    Some(out)
}

/// The outlines it is laid of (COLR and CPAL), as large as the face at a
/// thousand pixels.
fn layered(scale: &mut ScaleContext, font: &FontRef, glyph: u16) -> Option<Emoji> {
    let em = 1000.0;
    let outline = scale.builder(*font).size(em).hint(false).build().scale_color_outline(glyph)?;
    let palette = font.color_palettes().next()?;
    let mut layers = Vec::with_capacity(outline.len());
    let mut all = PathBuilder::new();
    for layer in (0..outline.len()).filter_map(|i| outline.get(i)) {
        let mut pb = PathBuilder::new();
        for command in layer.path().commands() {
            match command {
                Command::MoveTo(p) => pb.move_to(p.x, -p.y),
                Command::LineTo(p) => pb.line_to(p.x, -p.y),
                Command::QuadTo(c, p) => pb.quad_to(c.x, -c.y, p.x, -p.y),
                Command::CurveTo(a, b, p) => pb.cubic_to(a.x, -a.y, b.x, -b.y, p.x, -p.y),
                Command::Close => pb.close(),
            }
        }
        // (One of nothing is no layer.)
        let Some(path) = pb.finish() else { continue };
        all.push_path(&path);
        layers.push((path, layer.color_index().map(|i| palette.get(i).map(|c| f32::from(c) / 255.0))));
    }
    let silhouette = all.finish()?;
    let b = silhouette.compute_tight_bounds().unwrap_or_else(|| silhouette.bounds());
    let ink = Rect::new(f64::from(b.left()), f64::from(b.top()), f64::from(b.width()), f64::from(b.height()));
    Some(Emoji { em, look: Look::Layers(layers), silhouette, ink })
}

/// One of a text's letters: an emoji and the way from its own space to the
/// document's. More than one where the face lacks a sequence and writes it as
/// its parts.
#[derive(Clone, Default)]
pub struct Painted(Vec<(Arc<Emoji>, Sk)>);

impl Painted {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `emoji` set `size` large with its pen at (x, y), slanted about its
    /// baseline as Faux Italic slants a letter: its silhouette into `pb`.
    pub(crate) fn add(&mut self, pb: &mut PathBuilder, emoji: Arc<Emoji>, size: f32, (x, y): (f64, f64), slanted: bool) {
        let to = emoji.way(size, (x, y), slanted);
        if let Some(path) = emoji.silhouette.clone().transform(to) {
            pb.push_path(&path);
        }
        self.0.push((emoji, to));
    }

    /// Turned with the letter.
    pub(crate) fn turned(mut self, turn: Sk) -> Painted {
        self.0.iter_mut().for_each(|(_, to)| *to = to.post_concat(turn));
        self
    }

    /// The box of all it touches in the document.
    pub(crate) fn ink(&self) -> Option<Rect> {
        self.0.iter().map(|(emoji, to)| crate::raster::map_rect(&spread(to), emoji.ink)).reduce(|a, b| a.united(&b))
    }

    /// Drawn in its own colours, those the face leaves to the text in `fill`:
    /// the box it drew in, None where that is not known.
    pub(crate) fn draw(&self, onto: &mut Pixmap, place: &Placed, fill: [f32; 4], opacity: f64) -> Option<[u32; 4]> {
        self.0.iter().map(|(emoji, to)| emoji.draw(onto, to, place, fill, opacity)).try_fold([0; 4], |all, one| one.map(|one| both(all, one)))
    }
}

/// The box round two, one of nothing left out.
fn both(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let empty = |r: [u32; 4]| r[2] <= r[0] || r[3] <= r[1];
    if empty(a) {
        b
    } else if empty(b) {
        a
    } else {
        [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
    }
}

fn spread(t: &Sk) -> Transform {
    Transform::affine(f64::from(t.sx), f64::from(t.ky), f64::from(t.kx), f64::from(t.sy), f64::from(t.tx), f64::from(t.ty))
}

impl Emoji {
    /// From its own space to the document's.
    fn way(&self, size: f32, (x, y): (f64, f64), slanted: bool) -> Sk {
        let k = size / self.em;
        Sk::from_row(k, 0.0, if slanted { -0.21 * k } else { 0.0 }, k, x as f32, y as f32)
    }

    /// Its silhouette alone, for a letter in the text's colour.
    pub(crate) fn silhouette_into(&self, pb: &mut PathBuilder, size: f32, at: (f64, f64), slanted: bool) {
        if let Some(path) = self.silhouette.clone().transform(self.way(size, at, slanted)) {
            pb.push_path(&path);
        }
    }

    /// Whether the face gives it as a picture, with no outline of its own.
    pub(crate) fn is_picture(&self) -> bool {
        matches!(self.look, Look::Picture(..))
    }

    fn draw(&self, onto: &mut Pixmap, to: &Sk, place: &Placed, fill: [f32; 4], opacity: f64) -> Option<[u32; 4]> {
        let world = spread(to).then(place.world);
        let whole = world.then(&spread(&place.view));
        match &self.look {
            Look::Picture(pictures, at, larger) => {
                // How large one of its pixels becomes, about its middle: of the
                // pictures the smallest that need not be enlarged, or the
                // largest there is.
                let (cx, cy) = self.ink.center();
                let ((x, y), (ax, ay), (bx, by)) = (whole.map(cx, cy), whole.map(cx + 1.0, cy), whole.map(cx, cy + 1.0));
                let one = ((ax - x) * (by - y) - (ay - y) * (bx - x)).abs().sqrt();
                let shrunk = if one > 0.0 { (0.5 / one).log2().ceil().max(0.0) as usize } else { 0 };
                let enlarge = |k: usize| larger[k].get_or_init(|| enlarged(&pictures[0], 2 << k)).as_ref();
                let picture = match one {
                    one if one > 2.0 => enlarge(1),
                    one if one > 1.05 => enlarge(0),
                    _ => pictures.get(shrunk.min(pictures.len() - 1)),
                }
                .unwrap_or(&pictures[0]);
                let (w, h) = (f64::from(pictures[0].width()), f64::from(pictures[0].height()));
                let (kx, ky) = (w / f64::from(picture.width()), h / f64::from(picture.height()));
                let all = Transform::affine(kx, 0.0, 0.0, ky, f64::from(at.0), f64::from(at.1)).then(&whole);
                if all.is_affine() {
                    return crate::draw_smooth(onto, picture, crate::affine(&all), opacity as f32);
                }
                let dress = (opacity < 1.0).then(|| crate::lay::Dress::new(None, opacity as f32));
                Way::Through(all).lay(onto, picture, tiny_skia::FilterQuality::Bilinear, &|| None, dress.as_ref())
            }
            Look::Layers(layers) => {
                let placed = Placed { world: &world, view: place.view };
                let paint = |onto: &mut Pixmap, placed: &Placed, opacity: f64| {
                    layers.iter().map(|(path, colour)| {
                        let [r, g, b, a] = colour.unwrap_or([fill[0], fill[1], fill[2], 1.0]);
                        crate::text::draw_letter(onto, path, placed, opacity, |paint: &mut Paint| paint.set_color(Color::from_rgba(r, g, b, a).unwrap_or(Color::BLACK)))
                    })
                    .try_fold([0; 4], |all, one| one.map(|one| both(all, one)))
                };
                if opacity >= 1.0 || layers.len() == 1 {
                    return paint(onto, &placed, opacity);
                }
                // See-through as one, not each outline over the last.
                let outline = crate::text::through(&self.silhouette, &placed).and_then(|(p, t)| p.transform(t))?;
                let b = outline.bounds();
                let (w, h) = (onto.width() as f32, onto.height() as f32);
                let (x0, y0) = ((b.left() - 2.0).floor().clamp(0.0, w), (b.top() - 2.0).floor().clamp(0.0, h));
                let (x1, y1) = ((b.right() + 2.0).ceil().clamp(0.0, w), (b.bottom() + 2.0).ceil().clamp(0.0, h));
                let Some(mut apart) = Pixmap::new((x1 - x0) as u32, (y1 - y0) as u32) else { return Some([0; 4]) };
                paint(&mut apart, &Placed { world: &world, view: place.view.post_translate(-x0, -y0) }, 1.0);
                onto.draw_pixmap(x0 as i32, y0 as i32, apart.as_ref(), &PixmapPaint { opacity: opacity as f32, ..PixmapPaint::default() }, Sk::identity(), None);
                Some([x0 as u32, y0 as u32, x1 as u32, y1 as u32])
            }
        }
    }
}

/// The edge of what a picture covers by half or more, in its pixels: marching
/// squares over the middles of its pixels, each crossing where the alpha
/// passes the half. What is covered lies on the same side all along, so round
/// a hole it runs the other way about and a winding fill covers the same.
fn silhouette(picture: &Pixmap) -> Option<Path> {
    const HALF: f32 = 127.5;
    let (w, h) = (picture.width() as i32, picture.height() as i32);
    let data = picture.data();
    let alpha = |x: i32, y: i32| if x < 0 || y < 0 || x >= w || y >= h { 0.0 } else { f32::from(data[((y * w + x) * 4 + 3) as usize]) };
    // An edge between two pixels' middles by its left or upper one, and
    // whether it goes across; from each crossing on the way, the next.
    type Edge = (i32, i32, bool);
    let mut next: HashMap<Edge, Edge> = HashMap::new();
    let mut order: Vec<Edge> = Vec::new();
    for y in -1..h {
        for x in -1..w {
            // The corners clockwise from the top left, and the edges after them.
            let corner = [alpha(x, y), alpha(x + 1, y), alpha(x + 1, y + 1), alpha(x, y + 1)];
            let inside = corner.map(|a| a > HALF);
            if inside == [false; 4] || inside == [true; 4] {
                continue;
            }
            let edges: [Edge; 4] = [(x, y, true), (x + 1, y, false), (x, y + 1, true), (x, y, false)];
            let leaves = |k: usize| inside[k] && !inside[(k + 1) % 4];
            let enters = |k: usize| !inside[k] && inside[(k + 1) % 4];
            // Two corners across from each other are one where the middle is
            // covered: then out over one and in over the next, else back.
            let joined = corner.iter().sum::<f32>() / 4.0 > HALF;
            for from in (0..4).filter(|&k| leaves(k)) {
                let to = if joined { (1..4).map(|d| (from + d) % 4).find(|&k| enters(k)) } else { (1..4).rev().map(|d| (from + d) % 4).find(|&k| enters(k)) };
                if let Some(to) = to {
                    next.insert(edges[from], edges[to]);
                    order.push(edges[from]);
                }
            }
        }
    }
    let point = |(x, y, across): Edge| {
        let (a, b) = (alpha(x, y), if across { alpha(x + 1, y) } else { alpha(x, y + 1) });
        let t = ((HALF - a) / (b - a)).clamp(0.0, 1.0);
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        if across { (px + t, py) } else { (px, py + t) }
    };
    let mut pb = PathBuilder::new();
    for start in order {
        let mut ring = Vec::new();
        let mut at = start;
        while let Some(to) = next.remove(&at) {
            ring.push(point(at));
            at = to;
        }
        let ring = plainer(&ring);
        let area: f32 = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f32>() / 2.0;
        // (A speck is no outline.)
        if ring.len() < 3 || area.abs() < 1.0 {
            continue;
        }
        pb.move_to(ring[0].0, ring[0].1);
        ring[1..].iter().for_each(|p| pb.line_to(p.0, p.1));
        pb.close();
    }
    pb.finish()
}

/// A ring with the points left out that lie within a seventh of a pixel of
/// the line without them (Douglas and Peucker's way).
fn plainer(ring: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let n = ring.len();
    if n < 4 {
        return ring.to_vec();
    }
    // Cut at the point furthest from the first.
    let far = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
    let cut = (1..n).max_by(|&a, &b| far(ring[a], ring[0]).total_cmp(&far(ring[b], ring[0]))).unwrap_or(n / 2);
    let mut keep = vec![false; n];
    (keep[0], keep[cut]) = (true, true);
    let mut spans = vec![(0, cut), (cut, n)];
    while let Some((a, b)) = spans.pop() {
        let (p, q) = (ring[a], ring[b % n]);
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let long = (dx * dx + dy * dy).sqrt().max(1e-6);
        let off = |k: usize| ((ring[k].0 - p.0) * dy - (ring[k].1 - p.1) * dx).abs() / long;
        if let Some(k) = (a + 1..b).max_by(|&i, &j| off(i).total_cmp(&off(j))).filter(|&k| off(k) > 0.15) {
            keep[k] = true;
            spans.extend([(a, k), (k, b)]);
        }
    }
    ring.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small face with one emoji, a butterfly, as Microsoft's faces have
    /// them: laid of a red square from 100 to 900, a green one from 300 to 700
    /// and, in the text's own colour, one from 450 to 550, of a thousand; the
    /// letter without colours is the red one's. `version` 1 as the newer
    /// tables begin, with room for gradients.
    pub(crate) fn layered_face(version: u16) -> Vec<u8> {
        let be16 = |v: &[i32]| v.iter().flat_map(|v| (*v as u16).to_be_bytes()).collect::<Vec<u8>>();
        let be32 = |v: &[u32]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let square = |a: i32, b: i32| {
            let mut g = be16(&[1, a, a, b, b, 3, 0]);
            g.extend([1u8; 4]);
            g.extend(be16(&[a, 0, b - a, 0, a, b - a, 0, a - b]));
            g.resize(g.len().next_multiple_of(4), 0);
            g
        };
        let letters = [Vec::new(), square(100, 900), square(100, 900), square(300, 700), square(450, 550)];
        let mut loca = vec![0u32];
        letters.iter().for_each(|g| loca.push(loca[loca.len() - 1] + g.len() as u32));
        // (Family, style and PostScript name.)
        let (mut names, mut words) = (be16(&[0, 3, 6 + 36]), Vec::new());
        for (id, name) in [(1, "Wavy Test Emoji"), (2, "Regular"), (6, "WavyTestEmoji")] {
            names.extend(be16(&[3, 1, 0x409, id, name.len() as i32 * 2, words.len() as i32]));
            words.extend(name.encode_utf16().flat_map(u16::to_be_bytes));
        }
        names.extend(words);
        let mut head = be32(&[0x0001_0000, 0, 0, 0x5F0F_3CF5]);
        head.extend(be16(&[0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 100, 100, 900, 900, 0, 8, 2, 1, 0]));
        let mut hhea = be32(&[0x0001_0000]);
        hhea.extend(be16(&[900, -200, 0, 1000, 0, 0, 900, 1, 0, 0, 0, 0, 0, 0, 0, 5]));
        let mut maxp = be32(&[0x0001_0000]);
        maxp.extend(be16(&[5, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
        let mut cmap = be16(&[0, 1, 3, 10]);
        cmap.extend(be32(&[12]));
        cmap.extend(be16(&[12, 0]));
        cmap.extend(be32(&[28, 0, 1, 0x1F98B, 0x1F98B, 1]));
        let more = if version > 0 { 20 } else { 0 };
        let mut colr = be16(&[i32::from(version), 1]);
        colr.extend(be32(&[14 + more, 20 + more]));
        colr.extend(be16(&[3]));
        colr.resize(14 + more as usize, 0);
        colr.extend(be16(&[1, 0, 3, 2, 0, 3, 1, 4, 0xFFFF]));
        let mut cpal = be16(&[0, 2, 1, 2]);
        cpal.extend(be32(&[14]));
        cpal.extend(be16(&[0]));
        cpal.extend([0, 0, 255, 255, 0, 255, 0, 255]);
        let tables: [(&[u8; 4], Vec<u8>); 10] = [
            (b"COLR", colr),
            (b"CPAL", cpal),
            (b"cmap", cmap),
            (b"glyf", letters.concat()),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", be16(&[1000, 0, 1000, 100, 1000, 100, 1000, 300, 1000, 450])),
            (b"loca", be32(&loca)),
            (b"maxp", maxp),
            (b"name", names),
        ];
        let mut face = be32(&[0x0001_0000]);
        face.extend(be16(&[tables.len() as i32, 128, 3, 32]));
        let mut at = face.len() + tables.len() * 16;
        for (tag, table) in &tables {
            face.extend(*tag);
            face.extend(be32(&[0, at as u32, table.len() as u32]));
            at += table.len().next_multiple_of(4);
        }
        for (_, mut table) in tables {
            table.resize(table.len().next_multiple_of(4), 0);
            face.extend(table);
        }
        face
    }

    fn drawn(emoji: Emoji, opacity: f64) -> Pixmap {
        let mut letter = Painted::default();
        letter.add(&mut PathBuilder::new(), Arc::new(emoji), 100.0, (0.0, 100.0), false);
        let mut out = Pixmap::new(100, 100).unwrap();
        let world = Transform::identity();
        let place = Placed { world: &world, view: Sk::identity() };
        letter.draw(&mut out, &place, [0.0, 0.0, 1.0, 1.0], opacity).expect("its box is known");
        out
    }

    fn at(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    /// Microsoft's kind: each outline in its colour, the one without a colour
    /// in the text's; half seen through, as one and not each through the next.
    #[test]
    fn outlines_laid_over_each_other() {
        for version in [0, 1] {
            let face = layered_face(version);
            let font = FontRef::from_index(&face, 0).expect("a face");
            let read = || read(&mut ScaleContext::new(), &font, 1).expect("an emoji");
            assert!(!read().is_picture());
            let whole = drawn(read(), 1.0);
            // (Its middle is 50 above the baseline of 100.)
            assert_eq!([at(&whole, 5, 50), at(&whole, 20, 50), at(&whole, 40, 50), at(&whole, 50, 50)], [[0; 4], [255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
            let half = drawn(read(), 0.5);
            for x in [20, 40, 50] {
                let (a, b) = (at(&whole, x, 50), at(&half, x, 50));
                assert!((0..4).all(|c| (i32::from(a[c]) / 2 - i32::from(b[c])).abs() <= 1), "{a:?} half seen through is {b:?}");
            }
            // One no table names has no colours.
            assert!(super::read(&mut ScaleContext::new(), &font, 3).is_none());
        }
    }

    #[test]
    fn emoji_by_default_or_told_so() {
        assert!(BY_DEFAULT.windows(2).all(|w| w[0].0 <= w[0].1 && w[0].1 < w[1].0), "in order");
        for c in ['\u{1F98B}', '\u{2B50}', '\u{231A}', '\u{1FAF8}', '\u{1F1E6}'] {
            assert!(is_emoji(c, None) && is_emoji(c, Some('a')) && !is_emoji(c, Some('\u{FE0E}')), "{c}");
        }
        for c in ['A', '1', '#', '\u{2764}', '\u{2600}', '\u{A9}', '\u{1F321}'] {
            assert!(!is_emoji(c, None) && is_emoji(c, Some('\u{FE0F}')), "{c}");
        }
        assert!(is_emoji('\u{261D}', Some('\u{1F3FD}')) && !is_emoji('A', Some('\u{1F3FD}')), "a hand whose skin is told");
    }

    /// What enlarging one costs, once for each (run by hand: `-- --ignored
    /// what_enlarging_costs --nocapture`).
    #[test]
    #[ignore]
    fn what_enlarging_costs() {
        let small = target(160.0);
        for by in [2, 4] {
            let began = std::time::Instant::now();
            (0..20).for_each(|_| drop(std::hint::black_box(enlarged(&small, by))));
            println!("{by} times as large: {:.2} ms", began.elapsed().as_secs_f64() * 50.0);
        }
        let began = std::time::Instant::now();
        (0..20).for_each(|_| drop(std::hint::black_box(silhouette(&small))));
        println!("its outline: {:.2} ms", began.elapsed().as_secs_f64() * 50.0);
    }

    /// A round thing `size` across with a hole and a dot in it.
    fn target(size: f32) -> Pixmap {
        let mut out = Pixmap::new(size as u32, size as u32).unwrap();
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        let (c, k) = (size / 2.0, size / 64.0);
        let mut pb = PathBuilder::new();
        [29.0, 15.0, 6.0].iter().for_each(|r| pb.push_circle(c, c, r * k));
        paint.set_color_rgba8(255, 160, 20, 255);
        out.fill_path(&pb.finish().unwrap(), &paint, tiny_skia::FillRule::EvenOdd, Sk::identity(), None);
        out
    }

    fn off(a: &Pixmap, b: &Pixmap) -> f64 {
        a.data().iter().zip(b.data()).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.data().len() as f64
    }

    /// The silhouette covers what the picture does, its hole left open by a
    /// winding fill.
    #[test]
    fn a_silhouette_covers_what_the_picture_does() {
        let picture = target(64.0);
        let path = silhouette(&picture).expect("an outline");
        assert_eq!(path.segments().filter(|s| matches!(s, tiny_skia::PathSegment::MoveTo(_))).count(), 3, "the round, its hole and the dot");
        let mut filled = Pixmap::new(64, 64).unwrap();
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color_rgba8(255, 160, 20, 255);
        filled.fill_path(&path, &paint, tiny_skia::FillRule::Winding, Sk::identity(), None);
        assert!(off(&picture, &filled) < 1.5, "{}", off(&picture, &filled));
        // Touching corner to corner, and up to the picture's sides.
        let mut squares = Pixmap::new(8, 8).unwrap();
        for i in 0..64 {
            if (i % 8 < 4) == (i / 8 < 4) {
                squares.data_mut()[i * 4..i * 4 + 4].fill(255);
            }
        }
        let b = silhouette(&squares).expect("an outline").bounds();
        assert!(b.left() < 0.5 && b.top() < 0.5 && b.right() > 7.5 && b.bottom() > 7.5, "{b:?}");
    }

    /// Four times as large it is nearer to what is drawn so large than a
    /// picture merely read between its pixels; and a slow change of colour
    /// goes on as slowly.
    #[test]
    fn enlarged_it_stays_sharp() {
        let (small, large) = (target(64.0), target(256.0));
        let made = enlarged(&small, 4).expect("a picture");
        let mut read = Pixmap::new(256, 256).unwrap();
        crate::draw_smooth(&mut read, &small, Sk::from_scale(4.0, 4.0), 1.0);
        assert!(off(&made, &large) * 2.5 < off(&read, &large), "{} and {}", off(&made, &large), off(&read, &large));
        assert!(made.pixels().iter().all(|p| p.red() <= p.alpha() && p.green() <= p.alpha() && p.blue() <= p.alpha()));
        let mut slow = Pixmap::new(40, 40).unwrap();
        for (i, p) in slow.data_mut().chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&[(i % 40 * 6) as u8, 100, (i / 40 * 5) as u8, 255]);
        }
        let made = enlarged(&slow, 4).expect("a picture");
        for x in 16..144 {
            let wanted = ((f64::from(x) + 0.5) / 4.0 - 0.5) * 6.0;
            assert!((f64::from(at(&made, x, 80)[0]) - wanted).abs() <= 1.0, "{x}: {} for {wanted}", at(&made, x, 80)[0]);
        }
    }

    /// Halved, each pixel is the middle of four, an odd one out counted twice.
    #[test]
    fn halved_pictures() {
        let mut odd = Pixmap::new(9, 8).unwrap();
        odd.data_mut().chunks_exact_mut(4).enumerate().for_each(|(i, p)| p.fill((i % 9 * 20) as u8));
        let half = halved(&odd).expect("half of it");
        assert_eq!((half.width(), half.height()), (5, 4));
        assert_eq!([0, 1, 4].map(|x| at(&half, x, 2)[3]), [10, 50, 160]);
        assert!(halved(&Pixmap::new(7, 30).unwrap()).is_none());
    }

    /// The lone faint pixels in Apple's corners go; one beside others stays.
    #[test]
    fn lone_faint_pixels_go() {
        let mut pixels = vec![0u8; 6 * 6 * 4];
        for (x, y, a) in [(5, 0, 40), (0, 5, 40), (2, 2, 40), (3, 2, 40), (0, 0, 200)] {
            pixels[(y * 6 + x) * 4 + 3] = a;
        }
        cleaned(&mut pixels, 6, 6);
        let left: Vec<usize> = (0..36).filter(|i| pixels[i * 4 + 3] > 0).collect();
        assert_eq!(left, [0, 14, 15]);
    }
}
