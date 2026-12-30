//! A text layer's letters, laid out as Qt's text document lays them out
//! (engine.cpp's textDocument) and drawn as drawLayer draws them, still or
//! animated letter by letter (character_animation.h).
//!
//! The layout follows what probing Qt found (scratchpad probe textlay.cpp):
//! a face's ascent and descent taken from its hhea table or, overriding it,
//! its OS/2 table (the typographic numbers where the face asks for them,
//! else the Windows ones), each rounded to a whole pixel; every glyph's
//! advance, kerning in it, rounded to a whole pixel and the tracking added;
//! a line as tall as its ascent, descent and gap rounded up, times the
//! Leading, cut to sixty-fourths of a pixel; a line placed by its alignment
//! on the widest line's width; the block moved down by half of what Leading
//! adds to a line (textLeadingOffset). The system's faces and the fallback
//! for what a face lacks are cosmic-text's; a paragraph is then shaped by
//! runs of one script and one face, each whole, as Qt itemizes and shapes it
//! (cosmic-text's own shaping goes word by word, and CJK letters are words
//! of their own there, so they would not kern); outlines are swash's.
//!
//! Each letter (each grapheme that is not space) is a glyph of its own with
//! its word and line, as buildCharacterGlyphs makes them, so a Text
//! Animation moves letters, words or lines: every animator's pose of a
//! letter is wavy_core's text_pose (bit for bit with the C++), composed as
//! composePoses composes them; a blurred letter is drawn small, blurred by
//! the same box passes and laid back over its place.
//!
//! A Text Animation that writes uncovers the letters as a pen would
//! (`handwriting`): what it has written so far masks their drawing.
//!
//! Character strokes (and the Stroke effect on the letters) are worked from
//! the letters' distance, as the C++ raster stage works them (strokefield.rs).
//!
//! Still to come: rich text.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight, Wrap};
use swash::scale::ScaleContext;
use swash::zeno::{Command, PathData};
use swash::TableProvider;
use tiny_skia::{FillRule, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Transform as Sk};
use unicode_segmentation::UnicodeSegmentation;
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, TextStroke, Wtf8};
use wavy_core::text_pose::{animator_pose_wiggly, animator_turns, range_weight, seeded_word, PoseQuestion, PoseSettings, Scramble, TurnSettings, Wiggly};

use crate::dress::Dress;
use crate::raster::Rect;
use crate::textpath::AlongPath;
use crate::{colour, Placed};

/// One letter: its outline in the document's space, its colour, its middle,
/// and which word and line of the text it is in.
#[derive(Clone)]
pub struct Glyph {
    pub path: Path,
    /// An emoji's own colours (its `path` is then its silhouette).
    pub painted: Option<crate::painted::Painted>,
    pub fill: [f32; 4],
    pub center: (f64, f64),
    pub bounds: Rect,
    pub word: usize,
    pub line: usize,
    /// Its line's baseline.
    pub baseline: f64,
    /// Its paragraph and the bytes it covers there (after Capitals).
    pub paragraph: usize,
    pub bytes: (usize, usize),
    /// The character as written, and the face and pen it was set with: what
    /// a Scramble needs to stand another in its place.
    character: Box<str>,
    face: Face,
    origin: (f64, f64),
}

/// A text laid out: its size, how far it is moved down for its Leading,
/// its letters, and where their ink lies.
pub struct TextDoc {
    pub width: f64,
    pub height: f64,
    pub leading_offset: f64,
    pub glyphs: Vec<Glyph>,
    pub ink: Option<Rect>,
    /// Each line's top and height (its ascent and descent), by `Glyph::line`.
    pub lines: Vec<(f64, f64)>,
    /// Each line's letters as a caret walks them, by `Glyph::line`.
    pub rows: Vec<CaretRow>,
    /// The paragraphs as set (after Capitals), by `Glyph::paragraph`.
    pub paragraphs: Vec<String>,
}

/// One line as a caret walks it: its paragraph, where the caret stands on a
/// line with no letters, and each cluster's bytes and left and right.
pub struct CaretRow {
    pub paragraph: usize,
    pub x0: f64,
    pub rtl: bool,
    pub clusters: Vec<(usize, usize, f64, f64)>,
}

/// Where a caret stands: across the document, its line's top and foot, and
/// the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: f64,
    pub top: f64,
    pub foot: f64,
    pub line: usize,
}

impl TextDoc {
    /// The caret before each character of `text` (the layer's, as written),
    /// and one after the last.
    pub fn carets(&self, text: &str) -> Vec<Caret> {
        let mut carets = Vec::with_capacity(text.len() + 1);
        let (mut paragraph, mut byte) = (0, 0);
        for c in text.chars() {
            carets.push(self.caret(paragraph, byte));
            match c {
                '\n' => (paragraph, byte) = (paragraph + 1, 0),
                '\r' => {}
                _ => byte += cased_len(self.paragraphs.get(paragraph), byte, c),
            }
        }
        carets.push(self.caret(paragraph, byte));
        carets
    }

    /// The caret before byte `byte` of paragraph `paragraph` as set.
    fn caret(&self, paragraph: usize, byte: usize) -> Caret {
        // The line holding the byte, else the paragraph's last.
        let mut found = None;
        for (line, row) in self.rows.iter().enumerate().filter(|(_, r)| r.paragraph == paragraph) {
            found = Some((line, row));
            if row.clusters.iter().any(|c| c.0 <= byte && byte < c.1) {
                break;
            }
        }
        let Some((line, row)) = found else { return Caret { x: 0.0, top: 0.0, foot: 0.0, line: 0 } };
        let (top, height) = self.lines.get(line).copied().unwrap_or((0.0, 0.0));
        let text = self.paragraphs.get(paragraph).map_or("", String::as_str);
        let along = |from: f64, to: f64, share: f64| if row.rtl { to - (to - from) * share } else { from + (to - from) * share };
        let x = match row.clusters.iter().find(|c| c.0 <= byte && byte < c.1) {
            // Within a cluster (a ligature's letters): its share of it.
            Some(&(start, end, left, right)) => {
                let chars = |a: usize, b: usize| text.get(a..b).map_or(0, |t| t.chars().count()) as f64;
                along(left, right, chars(start, byte) / chars(start, end).max(1.0))
            }
            None => row.clusters.iter().filter(|c| c.1 <= byte).max_by_key(|c| c.1).map_or(row.x0, |&(_, _, left, right)| along(left, right, 1.0)),
        };
        Caret { x, top, foot: top + height, line }
    }

    /// textDocumentPlacement: the document's space to the layer's, centred
    /// and moved down for its Leading; vertical text turned a quarter
    /// clockwise about the layer's middle, which the document's stays on.
    pub fn placement(&self, vertical: bool) -> Transform {
        let origin = Transform::from_translate(-self.width / 2.0, -self.height / 2.0 + self.leading_offset);
        if !vertical {
            return origin;
        }
        let mut turn = Transform::identity();
        turn.rotate(90.0);
        origin.then(&turn)
    }
}

/// How many bytes the letter `c` takes as set, at byte `at` of its paragraph:
/// Capitals may set it in the other case.
fn cased_len(paragraph: Option<&String>, at: usize, c: char) -> usize {
    let Some(rest) = paragraph.and_then(|p| p.get(at..)) else { return c.len_utf8() };
    if rest.starts_with(c) {
        return c.len_utf8();
    }
    [c.to_uppercase().collect::<String>(), c.to_lowercase().collect::<String>()]
        .into_iter()
        .find(|other| rest.starts_with(other.as_str()))
        .map_or_else(|| rest.chars().next().map_or(c.len_utf8(), char::len_utf8), |other| other.len())
}

/// textVertical: a text whose lines run down in columns, the first on the
/// right. Not one along a path, which places its letters itself.
pub(crate) fn vertical(l: &Layer) -> bool {
    l.kind == "text" && l.extra.bool_or("vertical", false) && !crate::textpath::applied(l)
}

/// How a character stands in a vertical text's column.
#[derive(Clone, Copy, PartialEq)]
enum Stand {
    /// On its side, as the line was turned.
    Sideways,
    /// Turned back to stand upright.
    Upright,
    /// Upright where the font set its vertical form, else on its side, which
    /// is the same shape.
    UprightIfVerticalForm,
}

/// columnStandOf, after Unicode's Vertical_Orientation (UAX #50): brackets,
/// dashes and the long vowel mark by their vertical forms; Hangul, kana,
/// ideographs, fullwidth forms, emoji and the symbols that keep their way up
/// upright; the rest on their side.
fn column_stand(c: char) -> Stand {
    match u32::from(c) {
        0x2329..=0x232A | 0x2E3A..=0x2E3B | 0x3008..=0x3011 | 0x3014..=0x301F | 0x3030 | 0x30A0 | 0x30FC | 0xFE59..=0xFE5E | 0xFF08..=0xFF09 | 0xFF0D | 0xFF1A..=0xFF1E | 0xFF3B | 0xFF3D | 0xFF3F | 0xFF5B..=0xFF60 | 0xFFE3 => Stand::UprightIfVerticalForm,
        0x1100..=0x11FF | 0x2E80..=0x2FFF | 0x3000..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xE000..=0xFAFF | 0xFE10..=0xFE1F | 0xFE30..=0xFE6F | 0xFF01..=0xFF60 | 0xFFE0..=0xFFE7 | 0x1F000..=0x1FAFF | 0x20000..=0x3FFFD => Stand::Upright,
        0xA7 | 0xA9 | 0xAE | 0xB1 | 0xBC..=0xBE | 0xD7 | 0xF7 | 0x2016 | 0x2020..=0x2021 | 0x2030..=0x2031 | 0x203B..=0x203C | 0x2047..=0x2049 | 0x2100..=0x218F | 0x221E | 0x2234..=0x2235 | 0x2300..=0x2307 | 0x230C..=0x231F | 0x2460..=0x24FF | 0x25A0..=0x2767 | 0x2776..=0x2793 | 0x2B50..=0x2B59 => Stand::Upright,
        _ => Stand::Sideways,
    }
}

/// What lays out and draws letters: the system's faces, read once, and the
/// texts laid out, kept by what decides them.
pub struct Letters {
    fonts: FontSystem,
    scale: ScaleContext,
    /// The layouts kept, each with when it was last asked for: the longest
    /// unasked let go past DOCS_KEPT (a Main of a thousand titles cleared and
    /// laid out every one of them again each frame when this held 256 and
    /// was emptied whole).
    docs: HashMap<Vec<u8>, (Arc<TextDoc>, u64)>,
    docs_asked: u64,
    /// The letters' spines, for handwriting.
    spines: crate::handwriting::Spines,
    /// The emoji read from their faces.
    painted: crate::painted::Known,
}

/// What a pen writing the letters leaves of them at a moment.
enum Written {
    /// Nothing is being written: the letters are drawn as they stand.
    Not,
    /// The pen has not started (or all it wrote is taken away).
    Nothing,
    /// What it has written, over the picture.
    Mask(Mask),
}

impl Default for Letters {
    fn default() -> Letters {
        Letters::new()
    }
}

/// QFixed::fromReal: to sixty-fourths, toward nought.
fn fixed(x: f64) -> f64 {
    ((x * 64.0) as i64) as f64 / 64.0
}

/// QFixed::round: to a whole pixel, halves up.
fn fixed_round(x: f64) -> f64 {
    let v = (x * 64.0) as i64;
    (((v + 32) & !63) as f64) / 64.0
}

fn be_i16(t: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([t[at], t[at + 1]])
}

fn be_u16(t: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([t[at], t[at + 1]])
}

/// The screen's scale, as text is laid out for it: at 100 % Qt hints text
/// fully -- metrics and advances on whole pixels -- and at any other scale it
/// does not.
static SCREEN_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub fn set_screen_scale(scale: f32) {
    SCREEN_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

fn fully_hinted() -> bool {
    (f32::from_bits(SCREEN_SCALE.load(std::sync::atomic::Ordering::Relaxed)) - 1.0).abs() < 1e-3
}

/// The shaper's positions in font units as QFixed sixty-fourths (HarfBuzz's
/// em_scale, its font scaled to the pixel size in 26.6).
fn em_scale(units: i64, pixel: f64, upem: i64) -> i64 {
    let mult = (((pixel * 64.0) as i64) << 16) / upem.max(1);
    (units * mult + (1 << 15)) >> 16
}

/// A face's ascent, descent and gap at `pixel`, as Qt's DirectWrite engine
/// works them out: each from the hhea table, then OS/2 (processHheaTable,
/// processOS2Table), and each rounded to a whole pixel on its own, as text
/// with full hinting is. A face with bitmap strikes of its own (Calibri,
/// Cambria, the CJK faces) keeps DirectWrite's numbers, unrounded: OS/2's
/// ascent and descent, and as a gap what hhea's line holds over them. Checked
/// against the Qt program's line heights at every size from 8 to 130; Courier
/// New's strikes hold next to nothing, and it is rounded like the rest.
fn qt_metrics(font: &swash::FontRef, pixel: f64) -> (f64, f64, f64) {
    let upem = f64::from(font.metrics(&[]).units_per_em.max(1));
    let strikes = [b"EBDT", b"CBDT", b"bdat"].iter().any(|tag| font.table_by_tag(u32::from_be_bytes(**tag)).is_some_and(|t| t.len() > 4096));
    // QFixed's division: to the nearest sixty-fourth.
    let scaled = |units: f64| (units * pixel * 64.0 / upem + 0.5).floor() / 64.0;
    let whole = |v: f64| (v + 0.5).floor();
    let (mut ascent, mut descent, mut gap) = (0.0, 0.0, 0.0);
    // hhea's whole line, in font units.
    let mut line = 0.0;
    if let Some(hhea) = font.table_by_tag(u32::from_be_bytes(*b"hhea")) {
        if hhea.len() >= 10 {
            let (a, d, g) = (be_i16(hhea, 4), be_i16(hhea, 6), be_i16(hhea, 8));
            line = f64::from(a) - f64::from(d) + f64::from(g);
            if !(a == 0 && d == 0) {
                ascent = scaled(f64::from(a));
                descent = -scaled(f64::from(d));
                gap = scaled(f64::from(g));
            }
        }
    }
    if let Some(os2) = font.table_by_tag(u32::from_be_bytes(*b"OS/2")) {
        if os2.len() >= 78 {
            let selection = be_u16(os2, 62);
            let (ta, td, tg) = (be_i16(os2, 68), be_i16(os2, 70), be_i16(os2, 72));
            let (wa, wd) = (be_u16(os2, 74), be_u16(os2, 76));
            if selection & 0x80 != 0 {
                if !(ta == 0 && td == 0) {
                    ascent = scaled(f64::from(ta));
                    descent = -scaled(f64::from(td));
                    gap = scaled(f64::from(tg));
                }
            } else if !(wa == 0 && wd == 0) {
                ascent = scaled(f64::from(wa));
                descent = scaled(f64::from(wd));
                gap = if strikes { scaled((line - f64::from(wa) - f64::from(wd)).max(0.0)) } else { 0.0 };
            }
        }
    }
    // A line leaves a gap below nought out (QScriptLine::height).
    if strikes || !fully_hinted() {
        return (ascent, descent, gap.max(0.0));
    }
    (whole(ascent), whole(descent), whole(gap).max(0.0))
}

/// The weight and slant a face's style name gives (QFontDatabase::weight,
/// ::italic, as the style names say).
pub(crate) fn style_of(name: &str) -> Option<(u16, bool)> {
    let n = name.to_lowercase().replace(['-', ' ', '_'], "");
    if n.is_empty() {
        return None;
    }
    let italic = n.contains("italic") || n.contains("oblique");
    let weight = if n.contains("thin") || n.contains("hairline") {
        100
    } else if n.contains("extralight") || n.contains("ultralight") {
        200
    } else if n.contains("semilight") || n.contains("demilight") {
        350
    } else if n.contains("light") {
        300
    } else if n.contains("medium") {
        500
    } else if n.contains("semibold") || n.contains("demibold") {
        600
    } else if n.contains("extrabold") || n.contains("ultrabold") {
        800
    } else if n.contains("black") || n.contains("heavy") {
        900
    } else if n.contains("bold") {
        700
    } else {
        400
    };
    Some((weight, italic))
}

/// The face a character is drawn from, as cosmic-text's fallback picks it.
#[derive(Clone, Copy, PartialEq)]
struct Face {
    id: cosmic_text::fontdb::ID,
    weight: Weight,
    size: f32,
    made_bold: bool,
}

/// The families Qt takes a character from where the face asked for has it
/// not, as the Qt program draws them on Windows: kana and the Japanese kanji
/// from MS UI Gothic, the other Han from SimSun, Hangul from Malgun Gothic,
/// symbols from MS UI Gothic first. Empty: as cosmic-text picks.
fn qt_fallbacks(c: char) -> &'static [&'static str] {
    use unicode_script::{Script as S, UnicodeScript};
    match c.script() {
        S::Han | S::Bopomofo => &["MS UI Gothic", "SimSun"],
        S::Hiragana | S::Katakana => &["MS UI Gothic"],
        S::Hangul => &["Malgun Gothic"],
        S::Thai => &["Tahoma"],
        S::Common if matches!(u32::from(c), 0x2000..=0x2BFF | 0x3000..=0x33FF | 0xFF00..=0xFFEF) => &["MS UI Gothic", "Segoe UI Symbol", "SimSun"],
        _ => &[],
    }
}

/// Scripts Qt has no font of its own choosing for: it takes the first
/// installed family, by name, that has the letter (Catamaran for Tamil,
/// Calibri for Georgian, Nirmala Text for Bengali).
fn by_family_name(c: char) -> bool {
    use unicode_script::{Script as S, UnicodeScript};
    matches!(c.script(), S::Devanagari | S::Bengali | S::Gurmukhi | S::Gujarati | S::Oriya | S::Tamil | S::Telugu | S::Kannada | S::Malayalam | S::Sinhala | S::Georgian | S::Lao | S::Khmer | S::Myanmar | S::Tibetan)
}

/// The first installed family, by name, whose upright face has `c`: found
/// once for each script and kept.
fn first_family_with(db: &cosmic_text::fontdb::Database, c: char) -> Option<&'static str> {
    use unicode_script::{Script, UnicodeScript};
    static FOUND: std::sync::Mutex<Vec<(Script, Option<&'static str>)>> = std::sync::Mutex::new(Vec::new());
    let script = c.script();
    let mut found = FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, name)) = found.iter().find(|(s, _)| *s == script) {
        return *name;
    }
    let mut upright: Vec<(&str, cosmic_text::fontdb::ID)> = db.faces().filter(|f| f.style == cosmic_text::fontdb::Style::Normal).filter_map(|f| f.families.first().map(|(n, _)| (n.as_str(), f.id))).collect();
    upright.sort_by_cached_key(|(n, _)| n.to_lowercase());
    let has = |id| db.with_face_data(id, |data, index| swash::FontRef::from_index(data, index as usize).is_some_and(|f| f.charmap().map(c) != 0)) == Some(true);
    let name = upright.into_iter().find(|(_, id)| has(*id)).map(|(n, _)| &*Box::leak(n.to_string().into_boxed_str()));
    found.push((script, name));
    name
}

/// The weight a face is set at for `asked`: a variable face takes what is
/// asked, within its wght axis (shaped, hinted and drawn at that instance, as
/// Qt takes its named ones through DirectWrite); a static one keeps its own.
fn set_weight(fonts: &mut FontSystem, id: cosmic_text::fontdb::ID, asked: u16) -> u16 {
    let Some(own) = fonts.db().face(id).map(|f| f.weight) else { return asked };
    let wght = swash::tag_from_bytes(b"wght");
    match fonts.get_font(id, own).and_then(|f| f.as_swash().variations().find_by_tag(wght).map(|v| (v.min_value(), v.max_value()))) {
        Some((min, max)) => f32::from(asked).clamp(min, max) as u16,
        None => own.0,
    }
}

/// A variable face's normalized coordinates at `weight`; none for a static one.
fn coords_at(font: &swash::FontRef, weight: cosmic_text::fontdb::Weight) -> Vec<swash::NormalizedCoord> {
    let wght = swash::tag_from_bytes(b"wght");
    match font.variations().find_by_tag(wght) {
        Some(v) => font.variations().normalized_coords([(wght, f32::from(weight.0).clamp(v.min_value(), v.max_value()))]).collect(),
        None => Vec::new(),
    }
}

/// The faces of a paragraph as Qt takes them: a character the family asked
/// for has not, from the families of `qt_fallbacks`, else (`by_family_name`)
/// the first by name. `asked`: each span's family and weight, by the byte it
/// ends before.
/// `painted`: emoji come from a face that has them in colour.
fn qt_faces(fonts: &mut FontSystem, text: &str, faces: &mut [Option<Face>], asked: &[(usize, String, u16)], style: cosmic_text::Style, painted: bool) {
    use cosmic_text::fontdb;
    use unicode_script::{Script, UnicodeScript};
    fn face_of<'a>(fonts: &FontSystem, found: &mut HashMap<(&'a str, u16), Option<fontdb::ID>>, name: &'a str, weight: u16, style: cosmic_text::Style) -> Option<fontdb::ID> {
        *found.entry((name, weight)).or_insert_with(|| fonts.db().query(&fontdb::Query { families: &[fontdb::Family::Name(name)], weight: fontdb::Weight(weight), stretch: fontdb::Stretch::Normal, style }))
    }
    fn has(fonts: &mut FontSystem, id: fontdb::ID, c: char) -> bool {
        let Some(weight) = fonts.db().face(id).map(|f| f.weight) else { return false };
        fonts.get_font(id, weight).is_some_and(|f| f.as_swash().charmap().map(c) != 0)
    }
    let mut found: HashMap<(&str, u16), Option<fontdb::ID>> = HashMap::new();
    let mut span = 0;
    // The face given to the letter before, for the marks and joiners on it.
    let mut given: Option<Face> = None;
    // An emoji, and one it is joined to: the next is part of it.
    let (mut emoji, mut joined) = (false, false);
    for (i, c) in text.char_indices() {
        while span + 1 < asked.len() && i >= asked[span].0 {
            span += 1;
        }
        // (The letters of a flag's name are tags on it.)
        if matches!(c, '\u{200c}' | '\u{200d}' | '\u{E0020}'..='\u{E007F}') || c.script() == Script::Inherited {
            if let Some(face) = given {
                faces.iter_mut().skip(i).take(c.len_utf8()).for_each(|f| *f = Some(face));
            }
            joined = emoji && c == '\u{200d}';
            continue;
        }
        emoji = painted && (joined || crate::painted::is_emoji(c, text[i + c.len_utf8()..].chars().next()));
        joined = false;
        if emoji {
            // From the emoji face, but for a text set in one of its own.
            let own = asked.get(span).filter(|a| a.1.to_lowercase().contains("emoji")).map(|a| a.1.as_str());
            let found = own.into_iter().chain(crate::painted::FACES).find_map(|name| face_of(fonts, &mut found, name, 400, cosmic_text::Style::Normal).filter(|&id| has(fonts, id, c)));
            if let (Some(id), Some(Some(face))) = (found, faces.get(i).copied()) {
                let weight = fonts.db().face(id).map_or(face.weight, |f| f.weight);
                let face = Face { id, weight, ..face };
                faces.iter_mut().skip(i).take(c.len_utf8()).for_each(|f| *f = Some(face));
                given = Some(face);
                continue;
            }
            emoji = false;
        }
        given = None;
        let others = qt_fallbacks(c);
        let named = others.is_empty() && by_family_name(c);
        let (Some((_, family, weight)), Some(Some(face))) = (asked.get(span), faces.get(i).copied()) else { continue };
        if others.is_empty() && !named {
            continue;
        }
        if face_of(fonts, &mut found, family.as_str(), *weight, style).is_some_and(|id| has(fonts, id, c)) {
            continue;
        }
        let first = if named { first_family_with(fonts.db(), c) } else { None };
        for name in others.iter().copied().chain(first) {
            let Some(id) = face_of(fonts, &mut found, name, *weight, style) else { continue };
            if has(fonts, id, c) {
                let weight = fontdb::Weight(set_weight(fonts, id, *weight));
                let face = Face { id, weight, ..face };
                faces.iter_mut().skip(i).take(c.len_utf8()).for_each(|f| *f = Some(face));
                given = Some(face);
                break;
            }
        }
    }
}

/// The installed family `name` names, case aside as Qt matches it; Tahoma
/// for one that is not installed ("Arial Black" is such a name: its face files
/// itself under "Arial").
fn installed_family(db: &cosmic_text::fontdb::Database, name: &str) -> String {
    if db.faces().any(|f| f.families.iter().any(|(n, _)| n == name)) {
        return name.to_string();
    }
    db.faces().find_map(|f| f.families.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, _)| n.clone())).unwrap_or_else(|| crate::fontplaces::for_one_missing(db).to_string())
}

/// An outline grown by `strength` up and to the right of each edge, as
/// FreeType's FT_Outline_EmboldenXY grows one: which way it turns taken from
/// its contours' areas added up, then each contour's points moved out.
fn emboldened(commands: &[Command], strength: f32) -> Vec<Command> {
    let mut points: Vec<swash::zeno::Vector> = Vec::new();
    let mut contours: Vec<std::ops::Range<usize>> = Vec::new();
    let mut start = 0;
    for command in commands {
        match *command {
            Command::MoveTo(p) => {
                if points.len() > start {
                    contours.push(start..points.len());
                }
                start = points.len();
                points.push(p);
            }
            Command::LineTo(p) => points.push(p),
            Command::QuadTo(a, p) => points.extend([a, p]),
            Command::CurveTo(a, b, p) => points.extend([a, b, p]),
            Command::Close => {}
        }
    }
    if points.len() > start {
        contours.push(start..points.len());
    }
    let area: f32 = contours
        .iter()
        .map(|range| {
            let contour = &points[range.clone()];
            let mut prev = contour[contour.len() - 1];
            contour.iter().map(|&p| {
                let piece = (p.y - prev.y) * (p.x + prev.x);
                prev = p;
                piece
            })
            .sum::<f32>()
        })
        .sum();
    // Clockwise, as TrueType draws its outer contours (going up).
    let truetype = area <= 0.0;
    for range in contours {
        embolden_contour(&mut points[range], truetype, strength);
    }
    let mut moved = points.into_iter();
    let mut next = move |p: swash::zeno::Vector| moved.next().unwrap_or(p);
    commands
        .iter()
        .map(|command| match *command {
            Command::MoveTo(p) => Command::MoveTo(next(p)),
            Command::LineTo(p) => Command::LineTo(next(p)),
            Command::QuadTo(a, p) => {
                let a = next(a);
                Command::QuadTo(a, next(p))
            }
            Command::CurveTo(a, b, p) => {
                let a = next(a);
                let b = next(b);
                Command::CurveTo(a, b, next(p))
            }
            Command::Close => Command::Close,
        })
        .collect()
}

/// One contour's points moved out, its corners mitred (FreeType's loop, as
/// swash has it).
fn embolden_contour(points: &mut [swash::zeno::Vector], truetype: bool, strength: f32) {
    if points.is_empty() {
        return;
    }
    let last = points.len() - 1;
    let step = |i: usize| if i < last { i + 1 } else { 0 };
    let (mut i, mut j, mut k) = (last, 0, usize::MAX);
    let (mut in_x, mut in_y, mut in_len) = (0.0_f32, 0.0_f32, 0.0_f32);
    let (mut anchor_x, mut anchor_y, mut anchor_len) = (0.0_f32, 0.0_f32, 0.0_f32);
    while j != i && i != k {
        let (out_x, out_y, out_len);
        if j != k {
            let (dx, dy) = (points[j].x - points[i].x, points[j].y - points[i].y);
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0.0 {
                j = step(j);
                continue;
            }
            (out_x, out_y, out_len) = (dx / len, dy / len, len);
        } else {
            (out_x, out_y, out_len) = (anchor_x, anchor_y, anchor_len);
        }
        if in_len != 0.0 {
            if k == usize::MAX {
                k = i;
                (anchor_x, anchor_y, anchor_len) = (in_x, in_y, in_len);
            }
            let mut d = in_x * out_x + in_y * out_y;
            let (mut sx, mut sy) = (0.0, 0.0);
            if d > -0.9396 {
                d += 1.0;
                sx = in_y + out_y;
                sy = in_x + out_x;
                if truetype {
                    sx = -sx;
                } else {
                    sy = -sy;
                }
                let mut q = out_x * in_y - out_y * in_x;
                if truetype {
                    q = -q;
                }
                let l = in_len.min(out_len);
                sx = if strength * q <= l * d { sx * strength / d } else { sx * l / q };
                sy = if strength * q <= l * d { sy * strength / d } else { sy * l / q };
            }
            while i != j {
                points[i].x += strength + sx;
                points[i].y += strength + sy;
                i = step(i);
            }
        } else {
            i = j;
        }
        (in_x, in_y, in_len) = (out_x, out_y, out_len);
        j = step(j);
    }
}

/// Whether a paragraph has letters written right to left: it keeps
/// cosmic-text's shaping and ordering, as does one with tabs.
fn keeps_cosmic_shaping(text: &str) -> bool {
    text.chars().any(|c| c == '\t' || matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF))
}

/// A line's glyphs, held in the order read, as they are seen left to right:
/// the bidirectional algorithm's runs, right-to-left ones turned over.
fn visual_order(info: &unicode_bidi::BidiInfo, glyphs: Vec<Shaped>) -> Vec<Shaped> {
    let (Some(start), Some(end)) = (glyphs.iter().map(|g| g.start).min(), glyphs.iter().map(|g| g.end).max()) else { return glyphs };
    let Some(para) = info.paragraphs.iter().find(|p| p.range.contains(&start)) else { return glyphs };
    let (levels, runs) = info.visual_runs(para, start..end.min(para.range.end));
    let mut seen = Vec::with_capacity(glyphs.len());
    for run in runs {
        let from = seen.len();
        seen.extend(glyphs.iter().filter(|g| run.contains(&g.start)).copied());
        if levels[run.start].is_rtl() {
            seen[from..].reverse();
        }
    }
    seen
}

/// A paragraph cut where its script changes, as QUnicodeTools::initScripts
/// cuts it: characters of no script of their own (Common, Inherited) stay in
/// the run they are in, and those leading the paragraph join the first
/// script after them. Byte ranges.
fn script_runs(text: &str) -> Vec<(usize, usize, unicode_script::Script)> {
    use unicode_script::{Script as S, UnicodeScript};
    let weak = |s: S| matches!(s, S::Common | S::Inherited | S::Unknown);
    let mut runs = Vec::new();
    let (mut start, mut script) = (0, S::Common);
    for (i, c) in text.char_indices() {
        let s = c.script();
        if weak(s) || s == script {
            continue;
        }
        if weak(script) {
            script = s;
            continue;
        }
        runs.push((start, i, script));
        (start, script) = (i, s);
    }
    if start < text.len() {
        runs.push((start, text.len(), script));
    }
    runs
}

/// Scripts whose ligatures are not just looks: Qt keeps them under tracking
/// (shapeTextWithHarfbuzzNG's scriptRequiresOpenType).
fn needs_ligatures(script: unicode_script::Script) -> bool {
    use unicode_script::Script as S;
    matches!(
        script,
        S::Syriac | S::Thaana | S::Devanagari | S::Bengali | S::Gurmukhi | S::Gujarati | S::Oriya | S::Tamil | S::Telugu | S::Kannada | S::Malayalam | S::Sinhala | S::Khmer | S::Nko
    )
}

/// One glyph as shaped and placed on its line.
#[derive(Clone, Copy)]
struct Shaped {
    font_id: cosmic_text::fontdb::ID,
    glyph_id: u16,
    size: f32,
    weight: cosmic_text::fontdb::Weight,
    /// Its byte range in the paragraph.
    start: usize,
    end: usize,
    advance: f64,
    x_offset: f64,
    y_offset: f64,
    space: bool,
    /// From a face made bold, the family having no bold one.
    made_bold: bool,
}

/// One line of the document.
struct Line {
    glyphs: Vec<Shaped>,
    ascent: f64,
    descent: f64,
    gap: f64,
    /// The advance that counts for alignment: trailing spaces left out.
    advance: f64,
    /// The trailing spaces' width, and whether the paragraph reads right to
    /// left (they are then at its left).
    trailing: f64,
    rtl: bool,
    paragraph: usize,
    text: Arc<String>,
}

/// The room round each paragraph (spaceParagraphs): above every one but the
/// first, at its sides, and how far its first line starts in -- a hanging one
/// back no further than the start indent.
#[derive(Clone, Copy, Debug, Default)]
struct Spacing {
    above: f64,
    start: f64,
    end: f64,
    first: f64,
}

fn spacing_of(l: &Layer) -> Spacing {
    if l.extra.is_empty() {
        return Spacing::default();
    }
    let number = |key: &str| l.extra.get(key).map_or(0.0, |v| v.to_double(0.0));
    let start = number("indentStart").clamp(0.0, 10000.0);
    Spacing {
        above: number("paragraphSpace").clamp(0.0, 10000.0),
        start,
        end: number("indentEnd").clamp(0.0, 10000.0),
        first: number("indentFirst").clamp(-10000.0, 10000.0).max(-start),
    }
}

/// Font Features (Character panel): each tag asked for, on or off (-tag).
/// Vertical text takes the font's vertical forms too ('vert'), and leaves the
/// proportional-width features be (applyTextFeatures).
fn features_of(l: &Layer) -> Vec<([u8; 4], u32)> {
    if l.extra.is_empty() {
        return Vec::new();
    }
    let column = vertical(l);
    let kept = l.extra.text("fontFeatures");
    let asked = kept
        .to_str()
        .split(' ')
        .filter_map(|word| {
            let (tag, on) = word.strip_prefix('-').map_or((word, 1), |t| (t, 0));
            let tag: [u8; 4] = tag.as_bytes().try_into().ok()?;
            tag.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).then_some((tag, on))
        })
        .filter(|(tag, _)| !(column && (tag == b"palt" || tag == b"halt")))
        .take(64)
        .collect::<Vec<_>>();
    column.then_some((*b"vert", 1)).into_iter().chain(asked).collect()
}

/// An emoji by itself, as the program's own lists and fields show one in a
/// name or in words being typed.
pub struct EmojiPicture {
    pub picture: Pixmap,
    /// Where its top left lies from the pen, y down from the baseline.
    pub at: [f32; 2],
    /// How far the pen moves on.
    pub advance: f32,
}

/// The emoji `cluster` writes, `size` pixels an em; none for what is no emoji,
/// or where no face here has it in colour.
pub fn emoji_picture(cluster: &str, size: f32) -> Option<EmojiPicture> {
    let mut chars = cluster.chars();
    if !crate::painted::is_emoji(chars.next()?, chars.next()) {
        return None;
    }
    static LETTERS: std::sync::Mutex<Option<Letters>> = std::sync::Mutex::new(None);
    let mut letters = LETTERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut l = Layer::new();
    l.kind = "text".into();
    l.text = cluster.into();
    l.font = "Arial".into();
    l.font_size = f64::from(size);
    l.align = 0;
    let doc = letters.get_or_insert_with(Letters::new).doc(&l)?;
    let [g] = &doc.glyphs[..] else { return None };
    let ink = g.painted.as_ref()?.ink()?;
    let (x, y) = (ink.x.floor() - 1.0, ink.y.floor() - 1.0);
    let mut picture = Pixmap::new((ink.right() - x).ceil() as u32 + 1, (ink.bottom() - y).ceil() as u32 + 1)?;
    let world = Transform::from_translate(-x, -y);
    g.painted.as_ref()?.draw(&mut picture, &Placed { world: &world, view: Sk::identity() }, [0.5, 0.5, 0.5, 1.0], 1.0);
    Some(EmojiPicture { picture, at: [(x - g.origin.0) as f32, (y - g.baseline) as f32], advance: doc.width as f32 })
}

/// Whether the layer's emoji are in the text's colour, as any letter, rather
/// than in their own (Character panel).
fn plain_emoji(l: &Layer) -> bool {
    l.extra.bool_or("plainEmoji", false)
}

/// All of a text's settings that are kept beside its fields (`extra`), in
/// bytes: for the key of its layout, and of its kept picture (keys.rs). One
/// more of them belongs here.
pub(crate) fn kept_apart(l: &Layer) -> Vec<u8> {
    let mut k = Vec::new();
    if l.extra.is_empty() {
        return k;
    }
    k.extend_from_slice(&[u8::from(vertical(l)), u8::from(plain_emoji(l))]);
    let spacing = spacing_of(l);
    for v in [spacing.above, spacing.start, spacing.end, spacing.first] {
        k.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    for (tag, on) in features_of(l) {
        k.extend_from_slice(&tag);
        k.push(on as u8);
    }
    k
}

/// Break a paragraph's glyphs into lines no wider than `first` for the first
/// and `width` after it: at word boundaries, anywhere inside a word wider than
/// a line (WrapAtWordBoundaryOrAnywhere).
fn break_lines(shaped: Vec<Shaped>, first: f64, width: f64) -> Vec<Vec<Shaped>> {
    let mut pieces: Vec<Vec<Shaped>> = Vec::new();
    let mut current: Vec<Shaped> = Vec::new();
    let mut used = 0.0;
    let mut word: Vec<Shaped> = Vec::new();
    let mut word_width = 0.0;
    let flush = |current: &mut Vec<Shaped>, used: &mut f64, word: &mut Vec<Shaped>, word_width: &mut f64, pieces: &mut Vec<Vec<Shaped>>| {
        if word.is_empty() {
            return;
        }
        let limit = if pieces.is_empty() { first } else { width };
        if *used + *word_width > limit + 1e-9 && current.iter().any(|g| !g.space) {
            pieces.push(std::mem::take(current));
            *used = 0.0;
        }
        for g in word.drain(..) {
            let limit = if pieces.is_empty() { first } else { width };
            if *used + g.advance > limit + 1e-9 && !current.is_empty() && !g.space {
                pieces.push(std::mem::take(current));
                *used = 0.0;
            }
            *used += g.advance;
            current.push(g);
        }
        *word_width = 0.0;
    };
    for g in shaped {
        let space = g.space;
        if !space {
            word_width += g.advance;
        }
        word.push(g);
        if space {
            flush(&mut current, &mut used, &mut word, &mut word_width, &mut pieces);
        }
    }
    flush(&mut current, &mut used, &mut word, &mut word_width, &mut pieces);
    if !current.is_empty() || pieces.is_empty() {
        pieces.push(current);
    }
    pieces
}

/// The texts a renderer has laid out, by what decides their layout.
pub(crate) type Docs = HashMap<Vec<u8>, Arc<TextDoc>>;

/// How many layouts a renderer keeps: a Main of thousands of titles keeps
/// each from one frame to the next.
const DOCS_KEPT: usize = 4096;

/// The system's fonts, read once for the whole program: every renderer wants them --
/// the preview's, each lane's of a pre-render or an export, each moment's of a motion
/// blur.
pub(crate) use crate::fontplaces::system as system_fonts;

/// The layouts any renderer holds, found by all: a font system's first layout
/// takes a tenth of a second, which the window's renderer would otherwise take
/// again, a drag waiting, for a title the preview's worker has long drawn.
static LAID: std::sync::Mutex<Option<HashMap<Vec<u8>, std::sync::Weak<TextDoc>>>> = std::sync::Mutex::new(None);

fn laid_elsewhere(key: &[u8]) -> Option<Arc<TextDoc>> {
    LAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()?.get(key)?.upgrade()
}

fn laid_here(key: &[u8], doc: &Arc<TextDoc>) {
    let mut held = LAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let laid = held.get_or_insert_with(HashMap::new);
    if laid.len() >= 4096 {
        laid.retain(|_, doc| doc.strong_count() > 0);
    }
    laid.insert(key.to_vec(), Arc::downgrade(doc));
}

impl Letters {
    pub fn new() -> Letters {
        Letters { fonts: system_fonts(), scale: ScaleContext::new(), docs: HashMap::new(), docs_asked: 0, spines: crate::handwriting::Spines::default(), painted: Default::default() }
    }

    /// The layouts kept, for another renderer to draw from: a font system's
    /// first layout takes a tenth of a second, drawing what is laid out none
    /// of it.
    /// Those of `layers` only: what the frame being drawn shows.
    pub(crate) fn laid_for<'a>(&self, layers: impl Iterator<Item = &'a Layer>) -> Docs {
        layers
            .filter_map(|l| {
                let key = Letters::key(l);
                let doc = self.docs.get(&key)?.0.clone();
                Some((key, doc))
            })
            .collect()
    }

    pub(crate) fn lend(&mut self, docs: &Docs) {
        for (key, doc) in docs {
            if !self.docs.contains_key(key) {
                self.docs.insert(key.clone(), (doc.clone(), self.docs_asked));
            }
        }
    }

    /// What decides a text's layout (textDocumentKey).
    fn key(l: &Layer) -> Vec<u8> {
        let mut k = Vec::new();
        for part in [&l.text, &l.rich_html, &l.font, &l.font_style] {
            k.extend_from_slice(part.as_bytes());
            k.push(0xff);
        }
        for v in [l.font_size, l.tracking, l.leading, l.paragraph_width] {
            k.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        k.extend_from_slice(&[u8::from(l.bold), u8::from(l.faux_bold), u8::from(l.faux_italic), l.capitals as u8, l.align as u8]);
        for v in [l.color.red, l.color.green, l.color.blue, l.color.alpha] {
            k.extend_from_slice(&v.to_le_bytes());
        }
        k.push(u8::from(fully_hinted()));
        k.extend_from_slice(&kept_apart(l));
        k
    }

    /// The text laid out, kept.
    pub fn doc(&mut self, l: &Layer) -> Option<Arc<TextDoc>> {
        let key = Letters::key(l);
        self.docs_asked += 1;
        let asked = self.docs_asked;
        if let Some((d, used)) = self.docs.get_mut(&key) {
            *used = asked;
            return Some(d.clone());
        }
        let doc = match laid_elsewhere(&key) {
            Some(doc) => doc,
            None => {
                let doc = Arc::new(self.lay_out(l)?);
                laid_here(&key, &doc);
                doc
            }
        };
        if self.docs.len() >= DOCS_KEPT {
            // The quarter asked for longest ago let go, together.
            let mut ages: Vec<u64> = self.docs.values().map(|(_, used)| *used).collect();
            let (_, &mut cut, _) = ages.select_nth_unstable(DOCS_KEPT / 4);
            self.docs.retain(|_, (_, used)| *used > cut);
        }
        self.docs.insert(key, (doc.clone(), asked));
        Some(doc)
    }

    /// textDocument and buildCharacterGlyphs.
    fn lay_out(&mut self, l: &Layer) -> Option<TextDoc> {
        let raw = l.text.to_str().into_owned();
        let in_case = |capitals: i32, t: &str| match capitals {
            1 | 2 => t.to_uppercase(),
            3 => t.to_lowercase(),
            _ => t.to_string(),
        };
        let pixel = f64::from(crate::raster::qround(l.font_size).max(1));
        let family = installed_family(self.fonts.db(), &l.font.to_str());
        let (weight, italic) = match style_of(&l.font_style.to_str()) {
            Some(s) => s,
            None => (if l.bold { 700 } else { 400 }, false),
        };
        let asked_weight = weight;
        // The face of the family nearest what is asked, as the system's font
        // matching finds it for Qt (a family of one Ultra face is that face
        // whatever weight is asked); the letters then come from it.
        let primary = {
            use cosmic_text::fontdb;
            let families = [fontdb::Family::Name(&family)];
            let query = fontdb::Query {
                families: &families,
                weight: fontdb::Weight(weight),
                stretch: fontdb::Stretch::Normal,
                style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
            };
            self.fonts.db().query(&query)
        };
        let (weight, style) = match primary.and_then(|id| self.fonts.db().face(id).map(|f| (id, f.style))) {
            Some((id, style)) => (set_weight(&mut self.fonts, id, weight), style),
            None => (weight, if italic { Style::Italic } else { Style::Normal }),
        };
        let attrs = Attrs::new().family(Family::Name(&family)).weight(Weight(weight)).style(style);
        let tracking = l.tracking;
        let leading = l.leading;
        let width = l.paragraph_width;
        let spacing = spacing_of(l);
        let features = features_of(l);
        let column = vertical(l);
        let painted = !plain_emoji(l);
        // The primary face's metrics: a line's at least, and the Leading's.
        let primary_metrics = primary
            .and_then(|id| self.fonts.get_font(id, Weight(weight)))
            .map(|f| qt_metrics(&f.as_swash(), pixel))
            .unwrap_or((pixel * 0.8, pixel * 0.2, 0.0));
        let mut lines: Vec<Line> = Vec::new();
        let raw_paragraphs: Vec<&str> = raw.split('\n').map(|p| p.strip_suffix('\r').unwrap_or(p)).collect();
        let mut metrics_of: HashMap<(cosmic_text::fontdb::ID, u32), (f64, f64, f64)> = HashMap::new();
        // Styled letter by letter (a rich text the Qt program kept): its runs,
        // when they are the text's own letters, each in its own capitals (or
        // the text's).
        let rich: Option<Vec<Vec<(String, crate::rich::Style)>>> = (!l.rich_html.is_empty())
            .then(|| crate::rich::paragraphs(&l.rich_html.to_str()))
            .flatten()
            .filter(|ps| ps.len() == raw_paragraphs.len() && ps.iter().zip(&raw_paragraphs).all(|(p, plain)| p.text() == *plain))
            .map(|ps| ps.into_iter().map(|p| p.runs.into_iter().map(|(t, mut s)| {
                s.family = s.family.map(|f| installed_family(self.fonts.db(), &f));
                (in_case(s.capitals.map_or(l.capitals, i32::from), &t), s)
            }).collect::<Vec<_>>()).collect::<Vec<_>>());
        let paragraphs: Vec<String> = match &rich {
            Some(ps) => ps.iter().map(|runs| runs.iter().map(|(t, _)| t.as_str()).collect()).collect(),
            None => raw_paragraphs.iter().map(|p| in_case(l.capitals, p)).collect(),
        };
        // Each paragraph's colours by the bytes they cover, where styled.
        let mut colours: Vec<Vec<(usize, usize, [f32; 4])>> = vec![Vec::new(); paragraphs.len()];
        for (pi, paragraph) in paragraphs.iter().enumerate() {
            let shared = Arc::new(paragraph.to_string());
            let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(pixel as f32, pixel as f32));
            buffer.set_wrap(Wrap::None);
            buffer.set_size(None, None);
            match rich.as_ref().and_then(|r| r.get(pi)) {
                Some(runs) => {
                    // Each run in its own face, size, weight and slant.
                    let mut at = 0;
                    for (t, style) in runs {
                        if let Some(c) = style.color {
                            colours[pi].push((at, at + t.len(), c));
                        }
                        at += t.len();
                    }
                    // Each run's weight as its own family sets it (set_weight).
                    let slant = style;
                    let weights: Vec<u16> = runs
                        .iter()
                        .map(|(_, run)| {
                            use cosmic_text::fontdb;
                            let wanted = run.weight.unwrap_or(asked_weight);
                            let name = run.family.as_deref().unwrap_or(&family);
                            let style = run.italic.map_or(slant, |i| if i { Style::Italic } else { Style::Normal });
                            let query = fontdb::Query { families: &[fontdb::Family::Name(name)], weight: fontdb::Weight(wanted), stretch: fontdb::Stretch::Normal, style };
                            self.fonts.db().query(&query).map_or(wanted, |id| set_weight(&mut self.fonts, id, wanted))
                        })
                        .collect();
                    let spans: Vec<(&str, Attrs)> = runs
                        .iter()
                        .zip(&weights)
                        .map(|((t, style), &weight)| {
                            let mut a = attrs.clone().weight(Weight(weight));
                            if let Some(f) = &style.family {
                                a = a.family(Family::Name(f));
                            }
                            if let Some(italic) = style.italic {
                                a = a.style(if italic { Style::Italic } else { Style::Normal });
                            }
                            if let Some(size) = style.size {
                                let px = crate::raster::qround(size).max(1) as f32;
                                a = a.metrics(Metrics::new(px, px));
                            }
                            (t.as_str(), a)
                        })
                        .collect();
                    buffer.set_rich_text(spans, &attrs, Shaping::Advanced, None);
                }
                None => buffer.set_text(paragraph, &attrs, Shaping::Advanced, None),
            }
            buffer.shape_until_scroll(&mut self.fonts, false);
            let mut shaped: Vec<Shaped> = Vec::new();
            // The face cosmic-text's fallback gives each byte of the paragraph.
            let mut faces: Vec<Option<Face>> = vec![None; paragraph.len()];
            // Right-to-left text (Hebrew, Arabic) is ordered by the Unicode
            // bidirectional algorithm, as Qt orders it.
            let bidi = keeps_cosmic_shaping(paragraph).then(|| unicode_bidi::BidiInfo::new(paragraph, None));
            for run in buffer.layout_runs() {
                // As seen, left to right: right-to-left text comes back
                // with its x falling.
                let mut glyphs: Vec<_> = run.glyphs.iter().collect();
                glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
                for (i, g) in glyphs.iter().enumerate() {
                    let advance = if i + 1 < glyphs.len() { glyphs[i + 1].x - g.x } else { g.w };
                    let space = paragraph.get(g.start..g.end).is_some_and(|s| s.chars().all(char::is_whitespace));
                    shaped.push(Shaped {
                        font_id: g.font_id,
                        glyph_id: g.glyph_id,
                        size: g.font_size,
                        weight: g.font_weight,
                        start: g.start,
                        end: g.end,
                        advance: fixed_round(f64::from(advance)) + tracking,
                        x_offset: f64::from(g.x_offset * g.font_size),
                        y_offset: f64::from(g.y_offset * g.font_size),
                        space,
                        made_bold: false,
                    });
                    for f in faces.iter_mut().take(g.end.min(paragraph.len())).skip(g.start) {
                        f.get_or_insert(Face { id: g.font_id, weight: g.font_weight, size: g.font_size, made_bold: false });
                    }
                }
            }
            // Back to the order read, so that lines break as Qt breaks them;
            // a right-to-left cluster's glyphs kept the other way round, for
            // visual_order to turn back with its run.
            if let Some(info) = &bidi {
                let count = shaped.len();
                let mut order: Vec<usize> = (0..count).collect();
                order.sort_by_key(|&i| {
                    let start = shaped[i].start;
                    let rtl = info.levels.get(start).is_some_and(|l| l.is_rtl());
                    (start, if rtl { count - i } else { i })
                });
                shaped = order.iter().map(|&i| shaped[i]).collect();
            }
            // The family and weight asked for, run by run.
            let asked: Vec<(usize, String, u16)> = match rich.as_ref().and_then(|r| r.get(pi)) {
                Some(runs) => {
                    let mut end = 0;
                    runs.iter()
                        .map(|(t, s)| {
                            end += t.len();
                            (end, s.family.clone().unwrap_or_else(|| family.clone()), s.weight.unwrap_or(asked_weight))
                        })
                        .collect()
                }
                None => vec![(paragraph.len(), family.clone(), asked_weight)],
            };
            qt_faces(&mut self.fonts, paragraph, &mut faces, &asked, style, painted);
            // Shaped again as Qt shapes it: cosmic-text shapes word by word,
            // so letters on either side of a break (any two CJK letters) do
            // not kern.
            if !keeps_cosmic_shaping(paragraph) {
                // Where a rich text's format changes (its colour too), Qt
                // shapes afresh: no kerning across.
                let mut breaks = Vec::new();
                if let Some(runs) = rich.as_ref().and_then(|r| r.get(pi)) {
                    let mut at = 0;
                    for (k, (t, style)) in runs.iter().enumerate() {
                        if k > 0 && *style != runs[k - 1].1 {
                            breaks.push(at);
                        }
                        at += t.len();
                    }
                }
                if let Some(whole) = self.shape_runs(paragraph, &faces, tracking, &features, &breaks) {
                    shaped = whole;
                }
            }
            // Bold asked of a family with none: Qt makes it, each letter a
            // pixel further on.
            for k in 0..shaped.len() {
                let start = shaped[k].start;
                let weight = asked.iter().find(|a| start < a.0).map_or(asked_weight, |a| a.2);
                if weight < 600 || !self.lighter_than_bold(shaped[k].font_id) {
                    continue;
                }
                shaped[k].made_bold = true;
                if shaped.get(k + 1).is_none_or(|n| n.start != start) {
                    shaped[k].advance += 1.0;
                }
            }
            for g in &shaped {
                let key = (g.font_id, g.size.to_bits());
                if !metrics_of.contains_key(&key) {
                    let m = self.fonts.get_font(g.font_id, g.weight).map(|f| qt_metrics(&f.as_swash(), f64::from(g.size))).unwrap_or(primary_metrics);
                    metrics_of.insert(key, m);
                }
            }
            let room = width - spacing.start - spacing.end;
            let pieces = if width > 0.0 { break_lines(shaped, room - spacing.first, room) } else { vec![shaped] };
            for glyphs in pieces {
                let (mut ascent, mut descent, mut gap) = primary_metrics;
                for g in &glyphs {
                    let (a, d, l) = metrics_of[&(g.font_id, g.size.to_bits())];
                    // Qt holds a line's ascent and gap together: the gap is
                    // what the tallest of the two sums passes the ascent by
                    // (QTextLine::layout_helper).
                    gap = (ascent + gap).max(a + l) - ascent.max(a);
                    ascent = ascent.max(a);
                    descent = descent.max(d);
                }
                let mut advance: f64 = glyphs.iter().map(|g| g.advance).sum();
                let mut trailing = 0.0;
                for g in glyphs.iter().rev() {
                    if !g.space {
                        break;
                    }
                    advance -= g.advance;
                    trailing += g.advance;
                }
                let rtl = bidi.as_ref().is_some_and(|b| b.paragraphs.first().is_some_and(|p| p.level.is_rtl()));
                let glyphs = match &bidi {
                    Some(info) => visual_order(info, glyphs),
                    None => glyphs,
                };
                lines.push(Line { glyphs, ascent, descent, gap, advance, trailing, rtl, paragraph: pi, text: shared.clone() });
            }
        }
        // How far each line starts in: a paragraph's first by its own indent too.
        let starts: Vec<f64> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| spacing.start + if i == 0 || lines[i - 1].paragraph != line.paragraph { spacing.first } else { 0.0 })
            .collect();
        let doc_width = if width > 0.0 { width } else { lines.iter().zip(&starts).map(|(l, start)| start + l.advance + spacing.end).fold(0.0, f64::max) };
        let mut y = 0.0;
        let mut glyphs = Vec::new();
        let mut word = usize::MAX;
        let mut in_word = false;
        let mut last_paragraph = usize::MAX;
        let mut boxes = Vec::with_capacity(lines.len());
        let mut rows = Vec::with_capacity(lines.len());
        for (ln, line) in lines.iter().enumerate() {
            if line.paragraph != last_paragraph {
                // Room above every paragraph but the first.
                if ln > 0 {
                    y += spacing.above;
                }
                // A new paragraph starts a new word.
                in_word = false;
                last_paragraph = line.paragraph;
            }
            // As tall as its faces, rounded up, times the Leading.
            let raw = (line.ascent + line.descent + line.gap).ceil();
            let height = fixed(raw * (leading * 100.0) / 100.0);
            // A first line's indent is at the side it starts from: the right
            // for right-to-left text, as Qt has it.
            let indent = starts[ln] - spacing.start;
            let (left, right) = if line.rtl { (spacing.start, doc_width - spacing.end - indent) } else { (starts[ln], doc_width - spacing.end) };
            // Left and Justify are the side the text starts from (no
            // AlignAbsolute): the right for right-to-left text.
            let x0 = match (l.align, line.rtl) {
                (0 | 3, false) | (2, true) => left,
                (0 | 3, true) | (2, false) => right - line.advance,
                _ => left + (right - left - line.advance) / 2.0,
            };
            // Trailing spaces hang off the end: at the left, right to left.
            let x0 = if line.rtl { x0 - line.trailing } else { x0 };
            let baseline = y + line.ascent;
            let mut x = x0;
            let xs: Vec<f64> = line
                .glyphs
                .iter()
                .map(|g| {
                    let at = x;
                    x += g.advance;
                    at
                })
                .collect();
            let mut clusters: Vec<(usize, usize, f64, f64)> = Vec::with_capacity(line.glyphs.len());
            for (g, &at) in line.glyphs.iter().zip(&xs) {
                match clusters.iter_mut().find(|c| c.0 == g.start) {
                    Some(c) => (c.2, c.3) = (c.2.min(at), c.3.max(at + g.advance)),
                    None => clusters.push((g.start, g.end, at, at + g.advance)),
                }
            }
            rows.push(CaretRow { paragraph: line.paragraph, x0, rtl: line.rtl, clusters });
            // Graphemes of the line, each a letter unless it is space.
            let start = line.glyphs.iter().map(|g| g.start).min().unwrap_or(0);
            let end = line.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
            let part = line.text.get(start..end).unwrap_or("");
            for (offset, grapheme) in part.grapheme_indices(true) {
                let (a, b) = (start + offset, start + offset + grapheme.len());
                if grapheme.trim().is_empty() {
                    in_word = false;
                    continue;
                }
                if !in_word {
                    word = word.wrapping_add(1);
                }
                in_word = true;
                let mut pb = PathBuilder::new();
                let mut own = crate::painted::Painted::default();
                let mut set_with = None;
                for (k, g) in line.glyphs.iter().enumerate() {
                    if g.start < a || g.start >= b {
                        continue;
                    }
                    let face = Face { id: g.font_id, weight: g.weight, size: g.size, made_bold: g.made_bold };
                    let (x, y) = (xs[k] + g.x_offset, baseline - g.y_offset);
                    set_with.get_or_insert((face, (x, y)));
                    match self.emoji(&face, g.glyph_id) {
                        Some(emoji) if painted => own.add(&mut pb, emoji, face.size, (x, y), l.faux_italic),
                        Some(emoji) if emoji.is_picture() => emoji.silhouette_into(&mut pb, face.size, (x, y), l.faux_italic),
                        _ => self.outline_into(&mut pb, &face, g.glyph_id, (x, y), l.faux_italic, l.faux_bold),
                    }
                }
                let Some((face, origin)) = set_with else { continue };
                let Some(mut path) = pb.finish() else { continue };
                // Upright in its column where it stands so: turned a quarter
                // back against the turn of the whole text.
                if column {
                    if let Some(turn) = self.upright_turn(&line.glyphs, &xs, (a, b), baseline, grapheme, &metrics_of) {
                        path = match path.transform(turn) {
                            Some(turned) => turned,
                            None => continue,
                        };
                        own = own.turned(turn);
                    }
                }
                let bb = path.compute_tight_bounds().unwrap_or_else(|| path.bounds());
                let bounds = Rect::new(f64::from(bb.left()), f64::from(bb.top()), f64::from(bb.width()), f64::from(bb.height()));
                let bounds = own.ink().map_or(bounds, |ink| ink.united(&bounds));
                let painted = (!own.is_empty()).then_some(own);
                // Its run's colour where the text is styled, else the layer's.
                let fill = colours.get(line.paragraph).and_then(|c| c.iter().find(|(from, to, _)| a >= *from && a < *to)).map_or(l.color.rgba_f(), |(_, _, c)| *c);
                glyphs.push(Glyph { path, painted, fill, center: bounds.center(), bounds, baseline, word, line: ln, paragraph: line.paragraph, bytes: (a, b), character: grapheme.into(), face, origin });
            }
            boxes.push((y, line.ascent + line.descent));
            y += height;
        }
        let ink = glyphs.iter().map(|g| g.bounds).reduce(|a, b| a.united(&b));
        // textLeadingOffset: half of what Leading adds to the face's line.
        let (a, d, g) = primary_metrics;
        let leading_offset = 0f64.max((a + d + g) * (leading - 1.0) / 2.0);
        Some(TextDoc { width: doc_width, height: y, leading_offset, glyphs, ink, lines: boxes, rows, paragraphs })
    }

    /// A paragraph shaped as QTextEngine shapes it (itemize,
    /// shapeTextWithHarfbuzzNG): each run of one script and one face, and
    /// none across `breaks`, shaped whole, left to right, kerning on and, under tracking, ligatures off
    /// where the script does not need them; each advance rounded to a whole
    /// pixel and the tracking added after each cluster. None when a face
    /// cannot be had.
    fn shape_runs(&mut self, text: &str, faces: &[Option<Face>], tracking: f64, asked: &[([u8; 4], u32)], breaks: &[usize]) -> Option<Vec<Shaped>> {
        use harfrust::{Direction, Feature, Tag, UnicodeBuffer};
        let mut pieces: Vec<(usize, usize, unicode_script::Script, Face)> = Vec::new();
        let mut last: Option<Face> = faces.iter().flatten().next().copied();
        for (a, b, script) in script_runs(text) {
            let mut from = a;
            let mut face: Option<Face> = None;
            for (i, _) in text[a..b].char_indices() {
                let at = a + i;
                let f = faces[at].or(last);
                last = f;
                if face.is_some() && (f != face || breaks.contains(&at)) {
                    pieces.push((from, at, script, face?));
                    from = at;
                }
                face = f;
            }
            pieces.push((from, b, script, face?));
        }
        let mut shaped = Vec::new();
        for (a, b, script, face) in pieces {
            let font = self.fonts.get_font(face.id, face.weight)?;
            let shaper = font.shaper();
            let upem = i64::from(shaper.units_per_em().max(1));
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(&text[a..b]);
            buffer.set_direction(Direction::LeftToRight);
            if let Ok(s) = script.short_name().parse::<harfrust::Script>() {
                buffer.set_script(s);
            }
            let mut features = vec![Feature::new(Tag::new(b"kern"), 1, ..)];
            if tracking != 0.0 && !needs_ligatures(script) {
                for tag in [b"liga", b"clig", b"dlig", b"hlig"] {
                    features.push(Feature::new(Tag::new(tag), 0, ..));
                }
            }
            // What the text asks for, last: it has the say.
            for (tag, on) in asked {
                features.push(Feature::new(Tag::new(tag), *on, ..));
            }
            let out = shaper.shape(buffer, &features);
            let (infos, positions) = (out.glyph_infos(), out.glyph_positions());
            // Where the glyphs' own widths come from: DirectWrite's hinted
            // ones at 100 %, with the shaper's kerning on top.
            let ids: Vec<u16> = infos.iter().map(|i| u16::try_from(i.glyph_id).unwrap_or(0)).collect();
            let pixel = f64::from(face.size);
            let hinted = if fully_hinted() {
                // A variable face is asked at the instance it is shaped at.
                let instance = font.as_swash().variations().find_by_tag(swash::tag_from_bytes(b"wght")).map(|_| face.weight.0);
                self.fonts.db().face(face.id).and_then(|f| match &f.source {
                    cosmic_text::fontdb::Source::File(path) | cosmic_text::fontdb::Source::SharedFile(path, _) => crate::hinted::advances(path, f.index, instance, pixel, &ids),
                    cosmic_text::fontdb::Source::Binary(_) => None,
                })
            } else {
                None
            };
            for (k, (info, pos)) in infos.iter().zip(positions).enumerate() {
                let start = a + info.cluster as usize;
                let end = infos[k + 1..].iter().map(|n| a + n.cluster as usize).find(|&s| s > start).unwrap_or(b);
                let cluster_ends = k + 1 == infos.len() || infos[k + 1].cluster != info.cluster;
                shaped.push(Shaped {
                    font_id: face.id,
                    glyph_id: u16::try_from(info.glyph_id).unwrap_or(0),
                    size: face.size,
                    weight: face.weight,
                    start,
                    end,
                    advance: {
                        let units = i64::from(pos.x_advance);
                        let sixty_fourths = match hinted.as_ref().and_then(|h| h.get(k)) {
                            Some(&(width, design)) => width + em_scale(units - design, pixel, upem),
                            None => em_scale(units, pixel, upem),
                        };
                        let advance = sixty_fourths as f64 / 64.0;
                        (if fully_hinted() { fixed_round(advance) } else { advance }) + if cluster_ends { tracking } else { 0.0 }
                    },
                    x_offset: {
                        let offset = em_scale(i64::from(pos.x_offset), pixel, upem) as f64 / 64.0;
                        if fully_hinted() {
                            fixed_round(offset)
                        } else {
                            offset
                        }
                    },
                    y_offset: em_scale(i64::from(pos.y_offset), pixel, upem) as f64 / 64.0,
                    space: text.get(start..end).is_some_and(|s| s.chars().all(char::is_whitespace)),
                    made_bold: false,
                });
            }
        }
        Some(shaped)
    }

    /// Whether a face is lighter than DemiBold and cannot be set heavier (a
    /// variable face can).
    fn lighter_than_bold(&mut self, id: cosmic_text::fontdb::ID) -> bool {
        let Some(weight) = self.fonts.db().face(id).map(|f| f.weight) else { return false };
        if weight.0 >= 600 {
            return false;
        }
        let wght = swash::tag_from_bytes(b"wght");
        !self.fonts.get_font(id, weight).is_some_and(|f| f.as_swash().variations().any(|v| v.tag() == wght))
    }

    /// The quarter turn back that stands a letter upright in a vertical
    /// text's column, about the middle of its em square
    /// (buildCharacterGlyphs): half way along its glyphs' advances, and half
    /// way between the ascent and the descent above its baseline. None where
    /// it lies on its side, as the whole line was turned.
    fn upright_turn(&mut self, glyphs: &[Shaped], xs: &[f64], (a, b): (usize, usize), baseline: f64, grapheme: &str, metrics_of: &HashMap<(cosmic_text::fontdb::ID, u32), (f64, f64, f64)>) -> Option<Sk> {
        let stand = column_stand(grapheme.chars().next()?);
        if stand == Stand::Sideways {
            return None;
        }
        let (mut from, mut to) = (f64::MAX, f64::MIN);
        let mut first = None;
        let mut used = Vec::new();
        for (k, g) in glyphs.iter().enumerate().filter(|(_, g)| g.start >= a && g.start < b) {
            let font = self.fonts.get_font(g.font_id, g.weight)?;
            let advance = font.as_swash().glyph_metrics(&coords_at(&font.as_swash(), g.weight)).scale(g.size).advance_width(g.glyph_id);
            let x = xs[k] + g.x_offset;
            from = from.min(x);
            to = to.max(x + f64::from(advance));
            used.push(g.glyph_id);
            first.get_or_insert(g);
        }
        let first = first?;
        if from >= to {
            return None;
        }
        // Set in its vertical form: a glyph other than the character's own.
        if stand == Stand::UprightIfVerticalForm {
            let font = self.fonts.get_font(first.font_id, first.weight)?;
            let charmap = font.as_swash().charmap();
            if used.iter().copied().eq(grapheme.chars().map(|c| charmap.map(c))) {
                return None;
            }
        }
        let &(ascent, descent, _) = metrics_of.get(&(first.font_id, first.size.to_bits()))?;
        let (x, y) = ((from + to) / 2.0, baseline - first.y_offset - (ascent - descent) / 2.0);
        Some(quarter_back(x, y))
    }

    /// scrambleGlyphs: every letter its pose has scrambling takes another
    /// character's outline, its middle kept. None when none does.
    fn scrambled(&mut self, glyphs: &[Glyph], poses: &[Pose], l: &Layer) -> Option<Vec<Glyph>> {
        if poses.iter().all(|p| p.scramble.is_none()) {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let text: Vec<String> = glyphs.iter().map(|g| &*g.character).filter(|c| !c.trim().is_empty() && seen.insert(*c)).map(str::to_owned).collect();
        let mut shown = glyphs.to_vec();
        for (g, pose) in shown.iter_mut().zip(poses) {
            let Some((s, custom)) = &pose.scramble else { continue };
            let choices = crate::scramble::choices(s.set, &g.character, custom, &text);
            let Some(at) = crate::scramble::picked(&choices, &g.character, s.pick, s.roll) else { continue };
            let Some(path) = self.stand_in(g, &choices[at], l) else { continue };
            let b = path.compute_tight_bounds().unwrap_or_else(|| path.bounds());
            g.bounds = Rect::new(f64::from(b.left()), f64::from(b.top()), f64::from(b.width()), f64::from(b.height()));
            g.path = path;
            g.painted = None;
        }
        Some(shown)
    }

    /// scrambledLetterPath: `character` in letter `g`'s face on its baseline,
    /// centred across on its middle. None where the face has not got it.
    fn stand_in(&mut self, g: &Glyph, character: &str, l: &Layer) -> Option<Path> {
        let font = self.fonts.get_font(g.face.id, g.face.weight)?;
        let charmap = font.as_swash().charmap();
        let ids: Vec<u16> = character.chars().map(|c| charmap.map(c)).collect();
        if ids.is_empty() || ids.contains(&0) {
            return None;
        }
        let coords = coords_at(&font.as_swash(), g.face.weight);
        let metrics = font.as_swash().glyph_metrics(&coords).scale(g.face.size);
        let advances: Vec<f64> = ids.iter().map(|&id| f64::from(metrics.advance_width(id))).collect();
        let mut pb = PathBuilder::new();
        let mut pen = g.origin.0;
        for (&id, advance) in ids.iter().zip(advances) {
            self.outline_into(&mut pb, &g.face, id, (pen, g.origin.1), l.faux_italic, l.faux_bold);
            pen += advance;
        }
        let mut path = pb.finish()?;
        // In a column, one that stands upright stands so here too.
        if vertical(l) && column_stand(character.chars().next()?) == Stand::Upright {
            let (ascent, descent, _) = qt_metrics(&font.as_swash(), f64::from(g.face.size));
            path = path.transform(quarter_back((g.origin.0 + pen) / 2.0, g.origin.1 - (ascent - descent) / 2.0))?;
        }
        let b = path.compute_tight_bounds().unwrap_or_else(|| path.bounds());
        path.transform(Sk::from_translate((g.center.0 - f64::from(b.left() + b.width() / 2.0)) as f32, 0.0))
    }

    /// The glyph with colours of its own, where the face has it so.
    fn emoji(&mut self, face: &Face, glyph_id: u16) -> Option<Arc<crate::painted::Emoji>> {
        let font = self.fonts.get_font(face.id, face.weight)?;
        self.painted.of(&mut self.scale, face.id, &font.as_swash(), glyph_id)
    }

    /// A glyph's outline at (x, y) on its baseline, into `pb`.
    fn outline_into(&mut self, pb: &mut PathBuilder, face: &Face, glyph_id: u16, (x, y): (f64, f64), faux_italic: bool, faux_bold: bool) {
        let Some(font) = self.fonts.get_font(face.id, face.weight) else { return };
        // The coordinates always given, even none: the scaler keeps the last.
        let coords = coords_at(&font.as_swash(), face.weight);
        let mut scaler = self.scale.builder(font.as_swash()).size(face.size).hint(false).normalized_coords(&coords).build();
        let Some(outline) = scaler.scale_outline(glyph_id) else { return };
        let mut commands: Vec<Command> = outline.path().commands().collect();
        // A face made bold: grown up and to the right by a fiftieth of the
        // size, as DirectWrite simulates it for Qt.
        if face.made_bold {
            commands = emboldened(&commands, face.size * 0.01);
        }
        // Faux Bold: grown all round by .0225 of the size, as a round pen of
        // .045 of it grows it in the Qt program.
        let mut back = 0.0;
        if faux_bold {
            back = (face.size * 0.0225).max(0.25);
            commands = emboldened(&commands, back);
        }
        // swash's outlines go up; the document's space goes down. Faux
        // italic slants each letter about its own baseline.
        let at = |v: swash::zeno::Vector| {
            let (vx, vy) = (f64::from(v.x - back), -f64::from(v.y - back));
            let vx = if faux_italic { vx - 0.21 * vy } else { vx };
            ((x + vx) as f32, (y + vy) as f32)
        };
        for command in commands {
            match command {
                Command::MoveTo(p) => {
                    let (px, py) = at(p);
                    pb.move_to(px, py);
                }
                Command::LineTo(p) => {
                    let (px, py) = at(p);
                    pb.line_to(px, py);
                }
                Command::QuadTo(c, p) => {
                    let ((cx, cy), (px, py)) = (at(c), at(p));
                    pb.quad_to(cx, cy, px, py);
                }
                Command::CurveTo(c1, c2, p) => {
                    let ((x1, y1), (x2, y2), (px, py)) = (at(c1), at(c2), at(p));
                    pb.cubic_to(x1, y1, x2, y2, px, py);
                }
                Command::Close => pb.close(),
            }
        }
    }

    /// measuredTextSize and measuredTextInk: the block's size, and the box
    /// its letters' ink covers, both about the layer's middle.
    pub fn measure(&mut self, l: &Layer) -> Option<(f64, f64, Option<Rect>)> {
        let doc = self.doc(l)?;
        let place = doc.placement(vertical(l));
        let ink = doc.ink.map(|i| crate::raster::map_rect(&place, i));
        // The size is the document's own, as measuredTextSize gives it.
        Some((doc.width, doc.height, ink))
    }

    /// The letters onto `onto`, centred on the layer; animated letter by
    /// letter when its Text Animation is on, and, while one of its
    /// animators writes, only as far as the pen has written them: whatever
    /// is drawn is masked, so the letters keep their colour, strokes and
    /// animation while the pen uncovers them.
    #[allow(clippy::too_many_arguments)]
    /// The letters onto `onto`: whether anything was drawn, and the box it
    /// was drawn in where that is known (so the picture need not be looked
    /// through for it). `dress`: their backgrounds and textures.
    pub fn draw(&mut self, onto: &mut Pixmap, l: &Layer, place: &Placed, frames: &Frames, li: usize, t: f64, fps: i32, along: Option<&AlongPath>, dress: Option<&Dress>) -> (bool, Option<[u32; 4]>) {
        let strokes = stroke_stack(l);
        if !strokes.is_empty() {
            return self.draw_stroked(onto, l, place, frames, li, t, fps, along, dress, &strokes);
        }
        match self.written((onto.width(), onto.height()), l, place, frames, li, t) {
            Written::Not => self.draw_letters(onto, l, place, frames, li, t, fps, along, dress),
            Written::Nothing => (false, None),
            Written::Mask(mask) => {
                let Some(mut own) = Pixmap::new(onto.width(), onto.height()) else { return (false, None) };
                let (drew, area) = self.draw_letters(&mut own, l, place, frames, li, t, fps, along, dress);
                if !drew {
                    return (false, None);
                }
                own.apply_mask(&mask);
                let laid = crate::lay::lay_within(onto, &mut own, area, 1.0, tiny_skia::BlendMode::SourceOver, None);
                (true, laid)
            }
        }
    }

    /// cachedHandwritingMask: while an animator that writes is part way,
    /// what its pen has written of the letters by layer frame `t` -- In
    /// drives the pen, the layer's Out takes the ink away after it -- grown
    /// round by as far as the strokes reach outside the letters.
    fn written(&mut self, size: (u32, u32), l: &Layer, place: &Placed, frames: &Frames, li: usize, t: f64) -> Written {
        let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
        if !animated {
            return Written::Not;
        }
        let (progress, nib) = {
            let list = animators(l);
            let Some(writer) = list.iter().find(|a| a.settings.bool_or("write", false)) else { return Written::Not };
            // Read without the per-character delay: the pen crosses the whole line once.
            ((frames.value(li, writer.in_curve, t) / 100.0).clamp(0.0, 1.0), writer.settings.double_or("writeNib", 115.0).clamp(20.0, 400.0) / 100.0)
        };
        let erased = (frames.value(li, 7, t) / 100.0).clamp(0.0, 1.0);
        if progress >= 1.0 && erased <= 0.0 {
            return Written::Not;
        }
        if progress <= 0.0 || erased >= progress {
            return Written::Nothing;
        }
        let Some(doc) = self.doc(l) else { return Written::Nothing };
        let world = doc.placement(vertical(l)).then(place.world);
        let placed = Placed { world: &world, view: place.view };
        let scale = {
            let a = placed.affine();
            ((a.sx * a.sy - a.kx * a.ky).abs()).sqrt()
        };
        let spines: Vec<crate::handwriting::PenPath> = doc.glyphs.iter().map(|g| self.spines.of(&g.path)).collect();
        let glyphs: Vec<&Path> = doc.glyphs.iter().map(|g| &g.path).collect();
        let mut fill = |m: &mut Mask, p: &Path| {
            if let Some((p, transform)) = through(p, &placed) {
                m.fill_path(&p, FillRule::Winding, true, transform);
            }
        };
        let Some(mut mask) = crate::handwriting::reveal(&glyphs, &spines, progress, erased, nib, size.0, size.1, scale, &mut fill) else { return Written::Nothing };
        // What the pen has written carries its strokes with it: an Outside
        // stroke would be cut away whole, clipped to the letters alone. A
        // mitred corner reaches half as far again at the miter limit.
        let reach: f64 = stroke_stack(l)
            .iter()
            .map(|s| match s.mode {
                1 => s.width.max(0.0),
                2 => s.width.max(0.0) / 2.0,
                _ => 0.0,
            })
            .sum();
        if reach > 0.0 {
            crate::handwriting::grow(&mut mask, (reach * 1.6 + 1.5) * f64::from(scale));
        }
        Written::Mask(mask)
    }

    /// What a stroked text's picture needs beyond its box: its box with the
    /// Character strokes' reach made a whole number of 16 (so a Width dragged
    /// keeps one raster) and out to the tips of Miter corners, and how far
    /// past what shows the strokes of letters beyond it reach in.
    pub fn stroke_room(&mut self, l: &Layer, bounds: Rect) -> (Rect, f64) {
        let stack = stroke_stack(l);
        let mut reach = outward(&stack);
        let Some(doc) = self.doc(l) else { return (bounds, reach) };
        // Letters on the move keep their own box, which holds every stroke.
        let still = !animated(l) && !crate::textpath::applied(l);
        let place = doc.placement(vertical(l));
        let ink = doc.ink.map(|i| crate::raster::map_rect(&place, i));
        let mitred = stack.iter().any(|s| s.join == 0 && s.mode != 0 && s.width > 0.0);
        let corners = if mitred && reach > 0.0 {
            let round = (reach / 16.0).ceil() * 16.0;
            doc.glyphs
                .iter()
                .map(|g| {
                    let [x0, y0, x1, y1] = crate::strokefield::mitred_box(&g.path, round);
                    Rect::new(x0, y0, x1 - x0, y1 - y0)
                })
                .reduce(|a, b| a.united(&b))
                .map(|r| crate::raster::map_rect(&place, r))
        } else {
            None
        };
        if let (Some(c), Some(i)) = (&corners, &ink) {
            reach = reach.max(i.x - c.x).max(c.right() - i.right()).max(i.y - c.y).max(c.bottom() - i.bottom());
        }
        if !still {
            return (bounds, reach);
        }
        let exact = stroke_reach(l);
        let stable = if exact > 0.0 { (exact / 16.0).ceil() * 16.0 } else { 0.0 };
        let grown = bounds.adjusted(exact - stable, exact - stable, stable - exact, stable - exact);
        (corners.map_or(grown, |c| grown.united(&c)), reach)
    }

    /// The letters drawn whole (or as their animation poses them), and the
    /// box they were drawn in where every letter knows its own.
    #[allow(clippy::too_many_arguments)]
    fn draw_letters(&mut self, onto: &mut Pixmap, l: &Layer, place: &Placed, frames: &Frames, li: usize, t: f64, fps: i32, along: Option<&AlongPath>, dress: Option<&Dress>) -> (bool, Option<[u32; 4]>) {
        let Some(doc) = self.doc(l) else { return (false, None) };
        if doc.glyphs.is_empty() {
            return (false, None);
        }
        let mut drew_in = Reach::default();
        // The document's space to the layer's: centred, moved down for its
        // Leading, turned where the text is vertical.
        let world = doc.placement(vertical(l)).then(place.world);
        // Standing along a path, each letter is drawn on its own too.
        if !animated(l) && along.is_none() {
            let placed = Placed { world: &world, view: place.view };
            // The backgrounds go down first, under every letter.
            if let Some(d) = dress {
                for b in 0..d.backgrounds.len() {
                    drew_in.add(d.draw(onto, b, &placed, d.opacity));
                }
            }
            draw_still(onto, l, &doc, &placed, dress, &mut drew_in);
            return (true, drew_in.known());
        }
        let poses = poses(&doc.glyphs, l, frames, li, t, fps, along);
        // The letters as shown: a scrambling one as another character.
        let stood = self.scrambled(&doc.glyphs, &poses, l);
        let glyphs: &[Glyph] = stood.as_deref().unwrap_or(&doc.glyphs);
        let world_scale = scale_of(place);
        // Each background goes with the letter that carries it -- under all the
        // letters; a blurred letter's is blurred with it.
        if let Some(d) = dress {
            for (b, &i) in d.carriers.iter().enumerate() {
                let (Some(g), Some(pose)) = (glyphs.get(i), poses.get(i)) else { continue };
                if pose.opacity <= 0.0 || pose.blur * world_scale >= 0.4 {
                    continue;
                }
                let local = letter_transform(g, pose).then(&world);
                drew_in.add(d.draw(onto, b, &Placed { world: &local, view: place.view }, pose.opacity * d.opacity));
            }
        }
        let texture = dress.and_then(|d| d.letters.as_ref());
        let mut blurred = Vec::new();
        for i in drawing_order(&poses).into_iter().filter(|&i| i < glyphs.len()) {
            let pose = &poses[i];
            if pose.opacity <= 0.0 {
                continue;
            }
            if pose.blur * world_scale >= 0.4 {
                blurred.push(i);
                continue;
            }
            let local = letter_transform(&glyphs[i], pose).then(&world);
            let fill = tinted(glyphs[i].fill, pose);
            drew_in.add(draw_glyph(onto, &glyphs[i], &Placed { world: &local, view: place.view }, pose.opacity, fill, |paint| match texture {
                Some(texture) => *paint = texture.paint(pose.opacity),
                None => paint.set_color(tiny_skia::Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(tiny_skia::Color::BLACK)),
            }));
        }
        // Each blurred letter drawn small, blurred, and laid over its place.
        for i in blurred {
            let (g, pose) = (&glyphs[i], &poses[i]);
            let local = letter_transform(g, pose).then(&world);
            let radius = pose.blur * world_scale;
            // The backgrounds this letter carries, blurred with it.
            let carried: Vec<usize> = dress.map_or_else(Vec::new, |d| (0..d.carriers.len()).filter(|&b| d.carriers[b] == i).collect());
            let b = carried.iter().fold(g.bounds, |all, &b| dress.map_or(all, |d| all.united(&d.bounds(b)))).adjusted(-2.0, -2.0, 2.0, 2.0);
            let Some(on) = Small::new(&b, &local, place.view, radius) else { continue };
            let Some(mut small) = Pixmap::new(on.w, on.h) else { continue };
            let small_place = Placed { world: &local, view: on.view };
            let fill = tinted(g.fill, pose);
            if let Some(d) = dress {
                for &b in &carried {
                    d.draw(&mut small, b, &small_place, d.opacity);
                }
            }
            draw_glyph(&mut small, g, &small_place, 1.0, fill, |paint| match texture {
                Some(texture) => *paint = texture.paint(1.0),
                None => paint.set_color(tiny_skia::Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(tiny_skia::Color::BLACK)),
            });
            let Some(soft) = crate::effects::full_resolution_blur(&small, on.blur) else { continue };
            drew_in.add(crate::draw_smooth(onto, &soft, on.back, pose.opacity as f32));
        }
        (true, drew_in.known())
    }

    /// The letters with their strokes, as the C++ raster stage makes them:
    /// the letters painted alone into a picture of their own, stroked there
    /// from their distance (strokefield.rs), laid over their backgrounds, and
    /// the blurred letters of an animated text -- each stroked on its own --
    /// over the rest.
    #[allow(clippy::too_many_arguments)]
    fn draw_stroked(&mut self, onto: &mut Pixmap, l: &Layer, place: &Placed, frames: &Frames, li: usize, t: f64, fps: i32, along: Option<&AlongPath>, dress: Option<&Dress>, strokes: &[TextStroke]) -> (bool, Option<[u32; 4]>) {
        let (width, height) = (onto.width(), onto.height());
        let mask = match self.written((width, height), l, place, frames, li, t) {
            Written::Nothing => return (false, None),
            Written::Mask(mask) => Some(mask),
            Written::Not => None,
        };
        let Some(doc) = self.doc(l) else { return (false, None) };
        if doc.glyphs.is_empty() {
            return (false, None);
        }
        let Some(mut own) = Pixmap::new(width, height) else { return (false, None) };
        let world = doc.placement(vertical(l)).then(place.world);
        // Strokes are measured in the layer's pixels: as far in the picture as
        // the layer is scaled into it.
        let scale = scale_of(place);
        let hollow = l.text_stroke_only || (crate::surface::vector_stroke(l) && effect_stroke_only(l));
        let mut drew_in = Reach::default();
        // The letters' outlines in the picture's pixels, and, for an animated
        // text, their opacity and size.
        let (mut outlines, mut shown, mut size) = (Vec::new(), Vec::new(), Vec::new());
        let mut posed = None;
        if !animated(l) && along.is_none() {
            let placed = Placed { world: &world, view: place.view };
            draw_still(&mut own, l, &doc, &placed, dress, &mut Reach::default());
            outlines.extend(doc.glyphs.iter().filter_map(|g| device(&g.path, &placed)));
        } else {
            let poses = poses(&doc.glyphs, l, frames, li, t, fps, along);
            let stood = self.scrambled(&doc.glyphs, &poses, l);
            let glyphs: Vec<Glyph> = stood.map_or_else(|| doc.glyphs.clone(), |g| g);
            let texture = dress.and_then(|d| d.letters.as_ref());
            for i in drawing_order(&poses).into_iter().filter(|&i| i < glyphs.len()) {
                let (g, pose) = (&glyphs[i], &poses[i]);
                if pose.opacity <= 0.0 || pose.blur * scale >= 0.4 {
                    continue;
                }
                // Whole, at full strength: its opacity is applied once its
                // strokes are on, to all of it at once.
                let move_ = letter_transform(g, pose);
                let local = move_.then(&world);
                let placed = Placed { world: &local, view: place.view };
                let Some(outline) = device(&g.path, &placed) else { continue };
                let fill = tinted(g.fill, pose);
                draw_glyph(&mut own, g, &placed, 1.0, fill, |paint| match texture {
                    Some(texture) => *paint = texture.paint(1.0),
                    None => paint.set_color(tiny_skia::Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(tiny_skia::Color::BLACK)),
                });
                outlines.push(outline);
                shown.push(pose.opacity);
                size.push((move_.m11() * move_.m22() - move_.m12() * move_.m21()).abs().sqrt());
            }
            posed = Some((glyphs, poses));
        }
        // Inside whatever the pen has written of them.
        if let Some(mask) = &mask {
            own.apply_mask(mask);
        }
        // Which letter each pixel went with, where a background fades with its
        // letter.
        let fades = dress.is_some() && shown.iter().any(|&o| o < 1.0 - 1e-9);
        let mut owners = Vec::new();
        let pass = crate::strokefield::StrokePass { strokes, scale, letters: &outlines, stroke_only: hollow, opacity: &shown, size: &size };
        crate::strokefield::stroke_pass(&mut own, &pass, fades.then_some(&mut owners));
        // The blurred letters, each stroked on its own and blurred.
        let mut overlays: Vec<(usize, Pixmap, Sk, f64)> = Vec::new();
        if let Some((glyphs, poses)) = &posed {
            let texture = dress.and_then(|d| d.letters.as_ref());
            let outward = outward(strokes);
            let mitred = strokes.iter().any(|s| s.join == 0 && s.mode != 0);
            for (i, (g, pose)) in glyphs.iter().zip(poses).enumerate() {
                if pose.opacity <= 0.0 || pose.blur * scale < 0.4 {
                    continue;
                }
                let local = letter_transform(g, pose).then(&world);
                let radius = pose.blur * scale;
                let b = if mitred {
                    let [x0, y0, x1, y1] = crate::strokefield::mitred_box(&g.path, outward);
                    Rect::new(x0, y0, x1 - x0, y1 - y0)
                } else {
                    g.bounds.adjusted(-outward, -outward, outward, outward)
                };
                let Some(on) = Small::new(&b.adjusted(-2.0, -2.0, 2.0, 2.0), &local, place.view, radius) else { continue };
                let Some(mut small) = Pixmap::new(on.w, on.h) else { continue };
                let small_place = Placed { world: &local, view: on.view };
                let Some(outline) = device(&g.path, &small_place) else { continue };
                let fill = tinted(g.fill, pose);
                draw_glyph(&mut small, g, &small_place, 1.0, fill, |paint| match texture {
                    Some(texture) => *paint = texture.paint(1.0),
                    None => paint.set_color(tiny_skia::Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(tiny_skia::Color::BLACK)),
                });
                let letters = [outline];
                let pass = crate::strokefield::StrokePass { strokes, scale: scale_of(&small_place), letters: &letters, stroke_only: hollow, opacity: &[], size: &[] };
                crate::strokefield::stroke_pass(&mut small, &pass, None);
                let Some(soft) = crate::effects::full_resolution_blur(&small, on.blur) else { continue };
                overlays.push((i, soft, on.back, pose.opacity));
            }
        }
        // The backgrounds, under the letters and their strokes.
        if let Some(d) = dress.filter(|d| !d.backgrounds.is_empty()) {
            if let Some(mut under) = Pixmap::new(width, height) {
                match &posed {
                    None => {
                        let placed = Placed { world: &world, view: place.view };
                        for b in 0..d.backgrounds.len() {
                            drew_in.add(d.draw(&mut under, b, &placed, d.opacity));
                        }
                    }
                    Some((glyphs, poses)) => {
                        let carried = Carried { d, glyphs, poses, world: &world, view: place.view, scale, own: &own, owners: &owners, shown: &shown, overlays: &overlays };
                        for b in 0..d.carriers.len() {
                            drew_in.add(carried.lay(&mut under, b));
                        }
                    }
                }
                if let Some(mask) = &mask {
                    under.apply_mask(mask);
                }
                onto.draw_pixmap(0, 0, under.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
            }
        }
        onto.draw_pixmap(0, 0, own.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
        drew_in.add(extent(&outlines, strokes, scale, &size, width, height));
        for (_, soft, back, opacity) in overlays {
            match &mask {
                None => drew_in.add(crate::draw_smooth(onto, &soft, back, opacity as f32)),
                Some(mask) => {
                    let Some(mut apart) = Pixmap::new(width, height) else { continue };
                    drew_in.add(crate::draw_smooth(&mut apart, &soft, back, opacity as f32));
                    apart.apply_mask(mask);
                    onto.draw_pixmap(0, 0, apart.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
                }
            }
        }
        (true, drew_in.known())
    }
}

/// Whether the layer's Text Animation poses its letters.
fn animated(l: &Layer) -> bool {
    l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false)
}

/// How much `place` scales the layer into the picture.
fn scale_of(place: &Placed) -> f64 {
    let a = place.affine();
    f64::from((a.sx * a.sy - a.kx * a.ky).abs()).sqrt()
}

/// A letter's outline in the picture's pixels.
fn device(path: &Path, place: &Placed) -> Option<Path> {
    through(path, place).and_then(|(p, t)| p.transform(t))
}

/// The letters together, in the layer's colour -- or, styled letter by letter,
/// each colour's letters together in it -- or in the letters' texture.
fn draw_still(onto: &mut Pixmap, l: &Layer, doc: &TextDoc, placed: &Placed, dress: Option<&Dress>, drew_in: &mut Reach) {
    let folded = !crate::surface::folded_effects(l).is_empty();
    let brush = crate::surface::drawing_paint(l, Rect::new(0.0, 0.0, doc.width, doc.height));
    // The letters' texture, where no folded fill or Stroke effect draws them
    // in its own colours.
    let texture = dress.and_then(|d| d.letters.as_ref()).filter(|_| !folded && !crate::surface::vector_stroke(l));
    let mut fills: Vec<[f32; 4]> = Vec::new();
    for g in &doc.glyphs {
        if !fills.contains(&g.fill) {
            fills.push(g.fill);
        }
    }
    if folded || texture.is_some() || fills.len() <= 1 {
        fills = vec![l.color.rgba_f()];
    }
    let one = fills.len() == 1;
    for fill in fills {
        let mut silhouette = PathBuilder::new();
        for g in doc.glyphs.iter().filter(|g| (one || g.fill == fill) && (folded || g.painted.is_none())) {
            silhouette.push_path(&g.path);
        }
        let Some(all) = silhouette.finish() else { continue };
        drew_in.add(draw_letter(onto, &all, placed, 1.0, |paint| {
            if let Some(texture) = texture {
                *paint = texture.paint(1.0);
            } else if folded {
                *paint = brush.clone();
            } else if one {
                paint.set_color(colour(l.color, 1.0));
            } else {
                paint.set_color(tiny_skia::Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(tiny_skia::Color::WHITE));
            }
        }));
    }
    // Emoji in their own colours, but where an effect gives every letter its.
    for (g, painted) in doc.glyphs.iter().filter_map(|g| Some((g, g.painted.as_ref()?))).filter(|_| !folded) {
        drew_in.add(painted.draw(onto, placed, g.fill, f64::from(g.fill[3])));
    }
}

/// One letter filled by `fill`, or an emoji in its own colours, as strong as
/// `colour`, the letter's, is: the box it drew in (draw_letter).
fn draw_glyph<'p>(onto: &mut Pixmap, g: &Glyph, place: &Placed, opacity: f64, colour: [f32; 4], fill: impl Fn(&mut Paint<'p>)) -> Option<[u32; 4]> {
    match &g.painted {
        Some(painted) => painted.draw(onto, place, colour, opacity * f64::from(colour[3])),
        None => draw_letter(onto, &g.path, place, opacity, fill),
    }
}

/// Where a blurred letter is drawn small: its picture's size, the view into
/// it, the way back onto the frame's picture, and its blur there.
struct Small {
    w: u32,
    h: u32,
    view: Sk,
    back: Sk,
    blur: f64,
}

impl Small {
    /// For the box `b` of the document's space, where `local` puts it.
    fn new(b: &Rect, local: &Transform, view: Sk, radius: f64) -> Option<Small> {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (cx, cy) in [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())] {
            let (wx, wy) = local.map(cx, cy);
            let mut p = [tiny_skia::Point::from_xy(wx as f32, wy as f32)];
            view.map_points(&mut p);
            x0 = x0.min(f64::from(p[0].x));
            y0 = y0.min(f64::from(p[0].y));
            x1 = x1.max(f64::from(p[0].x));
            y1 = y1.max(f64::from(p[0].y));
        }
        let on = Rect::new(x0 - radius * 3.0, y0 - radius * 3.0, x1 - x0 + radius * 6.0, y1 - y0 + radius * 6.0);
        if on.is_empty() {
            return None;
        }
        let shrink = (6.0 / radius.max(1.0)).clamp(0.05, 1.0);
        let (w, h) = (((on.w * shrink).ceil() as u32).clamp(1, 2048), ((on.h * shrink).ceil() as u32).clamp(1, 2048));
        let into = Sk::from_translate(-on.x as f32, -on.y as f32).post_concat(Sk::from_scale(w as f32 / on.w as f32, h as f32 / on.h as f32));
        let back = Sk::from_scale(on.w as f32 / w as f32, on.h as f32 / h as f32).post_translate(on.x as f32, on.y as f32);
        Some(Small { w, h, view: view.post_concat(into), back, blur: radius * shrink })
    }
}

/// An animated text's backgrounds under its stroked letters: each where the
/// letter carrying it is and as much as that letter shows, a blurred letter's
/// blurred with it. A letter fading in or out fades as one picture with its
/// background: where a letter showing as much lies over it, the background
/// shows only as much as it would through them whole.
struct Carried<'a> {
    d: &'a Dress,
    glyphs: &'a [Glyph],
    poses: &'a [Pose],
    world: &'a Transform,
    view: Sk,
    scale: f64,
    /// The letters and their strokes, and which letter each pixel went with.
    own: &'a Pixmap,
    owners: &'a [u16],
    shown: &'a [f64],
    overlays: &'a [(usize, Pixmap, Sk, f64)],
}

impl Carried<'_> {
    fn lay(&self, under: &mut Pixmap, b: usize) -> Option<[u32; 4]> {
        let i = self.d.carriers[b];
        let (Some(g), Some(pose)) = (self.glyphs.get(i), self.poses.get(i)) else { return Some([0; 4]) };
        if pose.opacity <= 0.0 {
            return Some([0; 4]);
        }
        let local = letter_transform(g, pose).then(self.world);
        let radius = pose.blur * self.scale;
        let fading = pose.opacity < 1.0 - 1e-9;
        if radius < 0.4 {
            let placed = Placed { world: &local, view: self.view };
            if !fading {
                return self.d.draw(under, b, &placed, pose.opacity * self.d.opacity);
            }
            let mut apart = Pixmap::new(under.width(), under.height())?;
            let drew = self.d.draw(&mut apart, b, &placed, pose.opacity * self.d.opacity);
            let own = self.own.data();
            cut(&mut apart, pose.opacity, |k| {
                let o = usize::from(*self.owners.get(k)?).checked_sub(1)?;
                (self.shown.get(o).is_some_and(|&s| (s - pose.opacity).abs() <= 1e-9))
                    .then(|| (f32::from(own[k * 4 + 3]) / 255.0 / pose.opacity as f32).min(1.0))
            });
            under.draw_pixmap(0, 0, apart.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
            return drew;
        }
        let bounds = self.d.bounds(b).adjusted(-2.0, -2.0, 2.0, 2.0);
        let on = Small::new(&bounds, &local, self.view, radius)?;
        let mut small = Pixmap::new(on.w, on.h)?;
        self.d.draw(&mut small, b, &Placed { world: &local, view: on.view }, pose.opacity * self.d.opacity);
        let soft = crate::effects::full_resolution_blur(&small, on.blur)?;
        let mut apart = Pixmap::new(under.width(), under.height())?;
        let drew = crate::draw_smooth(&mut apart, &soft, on.back, 1.0);
        if fading {
            if let Some((_, letter, back, _)) = self.overlays.iter().find(|o| o.0 == i) {
                let mut cover = Pixmap::new(under.width(), under.height())?;
                crate::draw_smooth(&mut cover, letter, *back, 1.0);
                let cover = cover.data();
                cut(&mut apart, pose.opacity, |k| Some(f32::from(cover[k * 4 + 3]) / 255.0));
            }
        }
        under.draw_pixmap(0, 0, apart.as_ref(), &PixmapPaint::default(), Sk::identity(), None);
        drew
    }
}

/// A faded background cut where a letter `shown` as much lies over it: as much
/// of the letter as `whole` says, at full strength.
fn cut(picture: &mut Pixmap, shown: f64, whole: impl Fn(usize) -> Option<f32>) {
    let shown = shown as f32;
    for (k, pixel) in picture.data_mut().chunks_exact_mut(4).enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let Some(whole) = whole(k).filter(|&w| w > 0.0) else { continue };
        // Under the faded letter it is laid at (1 - shown * whole): left at
        // (1 - whole), as under the letter whole.
        let keep = if whole >= 1.0 { 0.0 } else { (1.0 - whole) / (1.0 - shown * whole) };
        for v in pixel.iter_mut() {
            *v = (f32::from(*v) * keep + 0.5) as u8;
        }
    }
}

/// Where the stroked letters can have drawn, in the picture's pixels.
fn extent(outlines: &[Path], strokes: &[TextStroke], scale: f64, size: &[f64], width: u32, height: u32) -> Option<[u32; 4]> {
    let widths: f64 = strokes.iter().map(|s| s.width.max(0.0)).sum();
    let largest = size.iter().fold(1.0f64, |a, &b| a.max(b));
    let grow = (widths * scale * largest * crate::strokefield::MITER_LIMIT + 2.0) as f32;
    let Some(first) = outlines.first().map(|p| p.bounds()) else { return Some([0; 4]) };
    let all = outlines.iter().fold([first.left(), first.top(), first.right(), first.bottom()], |a, p| {
        let b = p.bounds();
        [a[0].min(b.left()), a[1].min(b.top()), a[2].max(b.right()), a[3].max(b.bottom())]
    });
    let (w, h) = (width as f32, height as f32);
    Some([
        (all[0] - grow).floor().clamp(0.0, w) as u32,
        (all[1] - grow).floor().clamp(0.0, h) as u32,
        (all[2] + grow).ceil().clamp(0.0, w) as u32,
        (all[3] + grow).ceil().clamp(0.0, h) as u32,
    ])
}

/// Where a run of drawings drew: the box round them all, while each says
/// where it drew (an empty box: nowhere).
#[derive(Default)]
struct Reach {
    unknown: bool,
    area: Option<[u32; 4]>,
}

impl Reach {
    fn add(&mut self, drawn: Option<[u32; 4]>) {
        match drawn {
            None => self.unknown = true,
            Some(b) if b[2] > b[0] && b[3] > b[1] => {
                self.area = Some(match self.area {
                    Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
                    None => b,
                });
            }
            Some(_) => {}
        }
    }

    /// The box, or None where some drawing did not say.
    fn known(&self) -> Option<[u32; 4]> {
        (!self.unknown).then(|| self.area.unwrap_or([0; 4]))
    }
}

impl Letters {
    /// The letters 3D Extrude gives depth to, in the layer's space: each
    /// where its animation puts it, with how much it shows
    /// (layerExtrudePieces).
    pub fn extrude_letters(&mut self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, along: Option<&AlongPath>) -> Vec<(Path, f64)> {
        let Some(doc) = self.doc(l) else { return Vec::new() };
        let shift = doc.placement(vertical(l));
        let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
        // Each letter out to the edge of its strokes.
        let edge = stroke_edge(l);
        let grown = |path: &Path| match edge {
            Some((outside, join, _)) => grown_to_edge(path, outside, join).unwrap_or_else(|| path.clone()),
            None => path.clone(),
        };
        if !animated && along.is_none() {
            let mut all = PathBuilder::new();
            for g in &doc.glyphs {
                all.push_path(&grown(&g.path));
            }
            return all.finish().and_then(|p| p.transform(crate::affine(&shift))).map(|p| vec![(p, 1.0)]).unwrap_or_default();
        }
        let poses = poses(&doc.glyphs, l, frames, li, t, fps, along);
        // Being written: only what the pen has reached has depth -- a letter
        // part way, as far as the pen has swept it.
        let writer = animators(l).into_iter().find(|a| animated && a.settings.bool_or("write", false));
        let parts: Option<Vec<Option<Path>>> = writer.map(|w| {
            let progress = (frames.value(li, w.in_curve, t) / 100.0).clamp(0.0, 1.0);
            let nib = w.settings.double_or("writeNib", 115.0).clamp(20.0, 400.0) / 100.0;
            let erased = (frames.value(li, 7, t) / 100.0).clamp(0.0, 1.0);
            let spines: Vec<crate::handwriting::PenPath> = doc.glyphs.iter().map(|g| self.spines.of(&g.path)).collect();
            let glyphs: Vec<&Path> = doc.glyphs.iter().map(|g| &g.path).collect();
            crate::handwriting::written_parts(&glyphs, &spines, progress, erased, nib, 1.0)
        });
        doc.glyphs
            .iter()
            .zip(&poses)
            .enumerate()
            .filter(|(_, (_, pose))| pose.opacity > 0.0)
            .filter_map(|(i, (g, pose))| {
                let outline = match &parts {
                    Some(parts) => grown(&parts.get(i).cloned().flatten()?),
                    None => grown(&g.path),
                };
                let placed = letter_transform(g, pose).then(&shift);
                through(&outline, &Placed { world: &placed, view: Sk::identity() }).and_then(|(p, t)| p.transform(t)).map(|p| (p, pose.opacity.clamp(0.0, 1.0)))
            })
            .collect()
    }
}

/// Whether the letters are stroked (their strokes built from their distance).
pub(crate) fn stroked(l: &Layer) -> bool {
    l.kind == "text" && !stroke_stack(l).is_empty()
}

/// textStrokeEdge: how far the Character strokes reach outside the letters,
/// as far as they show (a stroke with no colour leaves no edge), with the
/// corners and colour of the one that reaches farthest -- the edge the face is
/// seen to have.
pub(crate) fn stroke_edge(l: &Layer) -> Option<(f64, i32, wavy_core::project::Color)> {
    let strokes = layer_strokes(l);
    let mut outside = 0.0;
    let mut edge: Option<(f64, i32, wavy_core::project::Color)> = None;
    for s in strokes {
        let width = s.width.max(0.0);
        outside += match s.mode {
            1 => width,
            2 => width / 2.0,
            _ => 0.0,
        };
        if width > 0.0 && s.color.alpha >> 8 > 0 && outside > edge.map_or(0.0, |e| e.0) {
            edge = Some((outside, s.join, s.color));
        }
    }
    edge
}

/// grownToStrokeEdge: a letter grown out to the edge its strokes give it,
/// with the stroke's own corners, so the sides of an extruded title meet its
/// face at the outer edge of the stroke and not at the letter inside it.
fn grown_to_edge(letter: &Path, outside: f64, join: i32) -> Option<Path> {
    let stroke = tiny_skia::Stroke {
        width: (outside * 2.0) as f32,
        miter_limit: 4.0,
        line_join: if join == 1 { tiny_skia::LineJoin::Round } else { tiny_skia::LineJoin::Miter },
        ..tiny_skia::Stroke::default()
    };
    let outline = letter.stroke(&stroke, 4.0)?;
    let both = [crate::booleans::flatten_fine(letter), crate::booleans::flatten_fine(&outline)];
    crate::booleans::path_of(&crate::booleans::combine(&both, "unite")?, 0.0, 0.0)
}

/// How far the strokes of a stack reach outside the letters.
fn outward(strokes: &[TextStroke]) -> f64 {
    strokes.iter().map(|s| match s.mode { 1 => s.width.max(0.0), 2 => s.width.max(0.0) / 2.0, _ => 0.0 }).sum()
}

/// layerTextStrokes: a text's Character strokes -- the old single stroke
/// where there are none (a stroke width a script set, say).
pub(crate) fn layer_strokes(l: &Layer) -> Vec<TextStroke> {
    if l.kind != "text" {
        Vec::new()
    } else if !l.text_strokes.is_empty() {
        l.text_strokes.clone()
    } else if l.stroke_width > 0.0 {
        vec![TextStroke { width: l.stroke_width, color: l.stroke_color, mode: l.stroke_mode, join: 0 }]
    } else {
        Vec::new()
    }
}

/// textStrokeOutwardReach: how far a text's Character strokes reach outside
/// its letters.
pub(crate) fn stroke_reach(l: &Layer) -> f64 {
    outward(&layer_strokes(l))
}

/// textStrokeStack: the Character strokes (layerTextStrokes), the Stroke
/// effect after them when it strokes the letters.
fn stroke_stack(l: &Layer) -> Vec<TextStroke> {
    let mut strokes = layer_strokes(l);
    if crate::surface::vector_stroke(l) {
        let st = crate::surface::kept(l, "Stroke");
        let width = st.map_or(4.0, |s| s.double_or("width", 4.0)).clamp(0.0, 200.0);
        let color = crate::surface::colour_of(st, "color", "#ffffff");
        let mode = crate::surface::int_of(st.and_then(|s| s.get("mode")), 1).clamp(0, 2);
        let join = if st.and_then(|s| s.get("join")).is_some_and(|j| j.to_text().as_bytes() == b"round") { 1 } else { 0 };
        if width > 0.0 {
            strokes.push(TextStroke { width, color, mode, join });
        }
    }
    strokes
}

fn effect_stroke_only(l: &Layer) -> bool {
    crate::surface::on(l, "Stroke") && crate::surface::kept(l, "Stroke").is_some_and(|s| s.bool_or("strokeOnly", false))
}

/// A path of the space `place` starts from, and the transform tiny-skia
/// draws it with: as it is, with the whole transform, when that is affine;
/// seen in 3D, every point put through the projection, and its curves led as
/// they are seen there (perspective.rs).
pub(crate) fn through(path: &Path, place: &Placed) -> Option<(Path, Sk)> {
    let transform = place.affine();
    if place.is_affine() {
        return Some((path.clone(), transform));
    }
    let mut going = crate::perspective::Going::by(place);
    let of = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    for segment in path.segments() {
        match segment {
            tiny_skia::PathSegment::MoveTo(p) => going.move_to(of(p)),
            tiny_skia::PathSegment::LineTo(p) => going.line_to(of(p)),
            tiny_skia::PathSegment::QuadTo(c, p) => going.quad_to(of(c), of(p)),
            tiny_skia::PathSegment::CubicTo(a, b, p) => going.cubic_to(of(a), of(b), of(p)),
            tiny_skia::PathSegment::Close => going.close(),
        }
    }
    going.made.finish().map(|p| (p, transform))
}

/// One letter (or all of them together) filled by `fill`, at `opacity`: the
/// box it drew in, in the picture's pixels (empty for nothing), None where it
/// is not known.
pub(crate) fn draw_letter<'p>(onto: &mut Pixmap, path: &Path, place: &Placed, opacity: f64, fill: impl Fn(&mut Paint<'p>)) -> Option<[u32; 4]> {
    let Some((path, transform)) = through(path, place) else { return Some([0; 4]) };
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    fill(&mut paint);
    if opacity < 1.0 {
        if let tiny_skia::Shader::SolidColor(mut c) = paint.shader {
            c.apply_opacity(opacity as f32);
            paint.shader = tiny_skia::Shader::SolidColor(c);
        }
    }
    // Where it lands, its curves cut into lines (bands.rs): drawn in strips on
    // the workers. Where the lines cannot be made, in one piece.
    let Some(lines) = crate::crossings::lines_of(&path, transform) else {
        onto.fill_path(&path, &paint, FillRule::Winding, transform, None);
        return None;
    };
    // The fill's shader put where the letter lands, as its lines are.
    paint.shader.transform(transform);
    let grow = 2.0;
    let rows = crate::bands::rows_of(&path, transform, grow, onto.height());
    crate::bands::strips(onto, rows, &|strip: &mut tiny_skia::PixmapMut, top: f32| {
        lines.fill(strip, &paint, FillRule::Winding, (0.0, top), None);
    });
    let Some(b) = lines.reach() else { return Some([0; 4]) };
    let (w, h) = (onto.width() as f32, onto.height() as f32);
    Some([
        (b.left() - grow).floor().clamp(0.0, w) as u32,
        (b.top() - grow).floor().clamp(0.0, h) as u32,
        (b.right() + grow).ceil().clamp(0.0, w) as u32,
        (b.bottom() + grow).ceil().clamp(0.0, h) as u32,
    ])
}

/// A letter's pose (CharacterPose): every animator's move, composed.
#[derive(Clone)]
pub struct Pose {
    /// The letter's move about its middle, a Flip seen in perspective.
    pub matrix: Transform,
    pub opacity: f64,
    pub blur: f64,
    pub tint: [f32; 3],
    pub tint_amount: f64,
    /// What it shows in place of itself, and the Custom set's characters.
    pub scramble: Option<(Scramble, Arc<str>)>,
    /// How far in depth Position Z puts it, above nought away from the viewer.
    pub depth: f64,
}

/// The order the letters are drawn in: far to near where Position Z puts any
/// in depth, the farthest first -- as the text runs among those as far --
/// else as the text runs.
fn drawing_order(poses: &[Pose]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..poses.len()).collect();
    if poses.iter().any(|p| p.depth.abs() > 1e-9) {
        order.sort_by(|&a, &b| poses[b].depth.total_cmp(&poses[a].depth));
    }
    order
}

/// The letter's place: moved about its middle.
fn letter_transform(g: &Glyph, pose: &Pose) -> Transform {
    let (cx, cy) = g.center;
    Transform::from_translate(-cx, -cy).then(&pose.matrix).then(&Transform::from_translate(cx, cy))
}

/// QTransform::rotate about the X axis (the Y axis when `upright`) seen from
/// 2000 away: a letter turned over in depth (kLetterFlipDistance).
fn turned_over(degrees: f64, upright: bool) -> Transform {
    let (sin, cos) = if degrees == 90.0 || degrees == -270.0 {
        (1.0, 0.0)
    } else if degrees == 270.0 || degrees == -90.0 {
        (-1.0, 0.0)
    } else if degrees == 180.0 {
        (0.0, -1.0)
    } else {
        let r = 0.017453292519943295769 * degrees;
        (r.sin(), r.cos())
    };
    let far = -sin * (1.0 / 2000.0);
    if upright {
        Transform::projective(cos, 0.0, far, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0)
    } else {
        Transform::projective(1.0, 0.0, 0.0, 0.0, cos, far, 0.0, 0.0, 1.0)
    }
}

/// QTransform::determinant, of all nine.
fn determinant(t: &Transform) -> f64 {
    let m = &t.m;
    m[0][0] * (m[2][2] * m[1][1] - m[2][1] * m[1][2]) - m[1][0] * (m[2][2] * m[0][1] - m[2][1] * m[0][2]) + m[2][0] * (m[1][2] * m[0][1] - m[1][1] * m[0][2])
}

/// A quarter turn anticlockwise about (x, y).
fn quarter_back(x: f64, y: f64) -> Sk {
    Sk::from_row(0.0, -1.0, 1.0, 0.0, (x - y) as f32, (x + y) as f32)
}

/// A letter's fill with its animation's colour laid over it.
fn tinted(base: [f32; 4], pose: &Pose) -> [f32; 4] {
    if pose.tint_amount <= 0.0 {
        return base;
    }
    let k = pose.tint_amount;
    let mix = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * k) as f32;
    [mix(base[0], pose.tint[0]), mix(base[1], pose.tint[1]), mix(base[2], pose.tint[2]), base[3]]
}

/// One animator of the stack (TextAnimator), its settings read once.
struct Animator<'a> {
    settings: &'a Object,
    pose: PoseSettings,
    /// What the Wiggle has beyond the C++'s: Correlation, Phase, Seed...
    wiggly: Wiggly,
    /// In and Out: the layer's properties 6 and 7, or extra curves.
    in_curve: i32,
    out_curve: i32,
    range: [Option<i32>; 3],
    delay: f64,
    out_delay: f64,
    turns_about_units: bool,
    tint: [f32; 3],
    /// A Range Amount: an expression saying how much reaches each letter.
    amount: Option<Wtf8>,
    turns: TurnSettings,
    /// The Custom scramble characters.
    custom: Arc<str>,
}

/// The Range Amount written in an animator's settings, when there is one.
fn range_amount(a: &Object) -> Option<Wtf8> {
    let text = a.text("rangeExpression");
    (!text.to_str().trim().is_empty()).then_some(text)
}

/// How much of the animator reaches the letter asked about: its Range's answer,
/// or what its Range Amount makes of that -- from 0 to 100, for the letter, word
/// or line `index` of `total`.
fn reach_of(a: &Animator, q: &PoseQuestion, frames: &Frames, li: usize, index: usize, total: usize) -> f64 {
    let reach = range_weight(a.pose.range_shape, q.range_start, q.range_end, q.range_offset, q.from, q.to);
    let Some(amount) = &a.amount else { return reach };
    let given = frames.selector_amount(li, amount, q.time, index as i32 + 1, total as i32, reach * 100.0).unwrap_or(reach * 100.0);
    (given / 100.0).clamp(0.0, 1.0)
}

/// Whether an expression says how much of what animates its letters reaches each of
/// them, which may read anything.
pub(crate) fn amounts_asked(l: &Layer) -> bool {
    animators(l).iter().any(|a| a.amount.is_some())
}

/// What the Range Amounts reading other layers or data files give now, for a
/// raster's key: their answers change while this layer's own numbers do not.
pub fn range_amounts_key(l: &Layer, frames: &Frames, li: usize, t: f64) -> Vec<f64> {
    let mut key = Vec::new();
    for a in animators(l) {
        let Some(amount) = &a.amount else { continue };
        let text = amount.to_str();
        // Generous on purpose: a false yes only costs the cache some reuse.
        if !["thisComp", "layer(", "index", "effect(", "marker", "reach(", "footage("].iter().any(|w| text.contains(w)) {
            continue;
        }
        let total = l.text.len16().clamp(1, 64);
        for index in 1..=total {
            key.push(frames.selector_amount(li, amount, t, index as i32, total as i32, 100.0).unwrap_or(100.0));
        }
    }
    key
}

fn num(o: &Object, key: &str, fallback: f64) -> f64 {
    o.double_or(key, fallback)
}

fn int(o: &Object, key: &str, fallback: i32) -> i32 {
    crate::surface::int_of(o.get(key), fallback)
}

/// The Wiggle's Correlation (percent), Temporal and Spatial Phase (degrees),
/// Lock Dimensions, Random Seed and Min and Max Amount (percent), as an
/// animator's settings have them; left out, the C++'s wiggle.
fn wiggly_of(a: &Object) -> Wiggly {
    Wiggly {
        correlation: (num(a, "wiggleCorrelation", 0.0) / 100.0).clamp(0.0, 1.0),
        temporal_phase: num(a, "wiggleTemporalPhase", 0.0),
        spatial_phase: num(a, "wiggleSpatialPhase", 0.0),
        lock: a.bool_or("wiggleLock", false),
        seed: int(a, "wiggleSeed", 0),
        min: num(a, "wiggleMin", -100.0),
        max: num(a, "wiggleMax", 100.0),
    }
}

/// readTextAnimator.
fn read_animator(settings: &Object, in_curve: i32, out_curve: i32, range: [Option<i32>; 3]) -> Animator<'_> {
    let a = settings;
    let pose = PoseSettings {
        x: num(a, "x", 0.0),
        y: num(a, "y", 80.0),
        scale: num(a, "scale", 100.0),
        rotation: num(a, "rotation", 0.0),
        opacity: num(a, "opacity", 0.0),
        out_x: num(a, "outX", 0.0),
        out_y: num(a, "outY", -80.0),
        out_scale: num(a, "outScale", 100.0),
        out_rotation: num(a, "outRotation", 0.0),
        out_opacity: num(a, "outOpacity", 0.0),
        tracking: num(a, "tracking", 0.0),
        out_tracking: num(a, "outTracking", 0.0),
        skew: num(a, "skew", 0.0),
        out_skew: num(a, "outSkew", 0.0),
        blur: num(a, "blur", 0.0),
        out_blur: num(a, "outBlur", 0.0),
        color_amount: num(a, "colorAmount", 0.0),
        wiggle_speed: num(a, "wiggleSpeed", 0.0),
        wiggle_posterize: num(a, "wigglePosterize", 0.0),
        wiggle_position: num(a, "wigglePosition", 0.0),
        wiggle_scale: num(a, "wiggleScale", 0.0),
        wiggle_rotation: num(a, "wiggleRotation", 0.0),
        wiggle_opacity: num(a, "wiggleOpacity", 0.0),
        mode: int(a, "mode", 0),
        seed: int(a, "seed", 1),
        range_shape: int(a, "rangeShape", 0),
        separate: u8::from(a.bool_or("separateOut", false)),
        pop: u8::from(a.bool_or("pop", false)),
    };
    let tint = if pose.color_amount > 0.0 {
        let c = crate::surface::colour_of(Some(a), "fillColor", "#FF4FA3").rgba_f();
        [c[0], c[1], c[2]]
    } else {
        [0.0; 3]
    };
    let turns = TurnSettings {
        flip_x: num(a, "flipX", 0.0),
        flip_y: num(a, "flipY", 0.0),
        out_flip_x: num(a, "outFlipX", 0.0),
        out_flip_y: num(a, "outFlipY", 0.0),
        scramble: a.bool_or("scramble", false),
        rate: num(a, "scrambleRate", 15.0),
        set: int(a, "scrambleSet", 0),
        roll: a.bool_or("roll", false),
        steps: num(a, "rollSteps", 10.0),
        depth: num(a, "positionZ", 0.0),
        out_depth: num(a, "outPositionZ", 0.0),
    };
    Animator {
        settings,
        pose,
        wiggly: wiggly_of(a),
        turns,
        custom: Arc::from(&*a.text("scrambleChars").to_str()),
        in_curve,
        out_curve,
        range,
        delay: num(a, "delay", 2.0),
        out_delay: num(a, "outDelay", 2.0),
        turns_about_units: int(a, "basedOn", 0) > 0,
        tint,
        amount: range_amount(a),
    }
}

/// textAnimators: every animator that is on, top first.
fn animators(l: &Layer) -> Vec<Animator<'_>> {
    let a = &l.character_animation;
    let uid = |o: &Object| match o.get("uid") {
        Some(Json::String(s)) => s.to_str().into_owned(),
        _ => "1".to_string(),
    };
    let here = uid(a);
    let mut order: Vec<String> = Vec::new();
    for v in a.get("stackOrder").and_then(Json::as_array).unwrap_or(&[]) {
        if let Json::String(s) = v {
            let s = s.to_str().into_owned();
            if !s.is_empty() && !order.contains(&s) {
                order.push(s);
            }
        }
    }
    if !order.contains(&here) {
        order.insert(0, here.clone());
    }
    let waiting: Vec<&Object> = a.get("stack").and_then(Json::as_array).unwrap_or(&[]).iter().filter_map(Json::as_object).collect();
    let extra = |name: String| l.find_extra(&Wtf8::from(name)).map(|i| i as i32);
    let mut list = Vec::new();
    for id in order {
        let (settings, in_curve, out_curve) = if id == here {
            (a, 6, 7)
        } else {
            let found = waiting.iter().find(|o| match o.get("uid") {
                Some(Json::String(u)) => u.to_str() == id.as_str(),
                _ => false,
            });
            let Some(s) = found else { continue };
            let (Some(i), Some(o)) = (extra(format!("TextAnim/{id}/In")), extra(format!("TextAnim/{id}/Out"))) else { continue };
            (*s, i, o)
        };
        if settings.bool_or("off", false) {
            continue;
        }
        let range = [extra(format!("TextAnim/{id}/Range Start")), extra(format!("TextAnim/{id}/Range End")), extra(format!("TextAnim/{id}/Range Offset"))];
        list.push(read_animator(settings, in_curve, out_curve, range));
    }
    list
}

/// textAnimationReach, but for the path's part: how far every animator at its
/// furthest can put a letter past the text's box, each one's moves counted in
/// the scale of those above.
pub fn animation_reach(l: &Layer) -> f64 {
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    if l.kind != "text" || !animated {
        return 0.0;
    }
    let (mut travel, mut scale, mut soft, mut lean, mut unit) = (0.0f64, 1.0f64, 0.0f64, 0.0f64, 1.0f64);
    let (mut turns, mut scrambles) = (false, false);
    let mut nearest = 0.0f64;
    // Tracking spreads a line from its middle: the end letters go furthest.
    let half_line = 1f64.max(l.text.len16() as f64) / 2.0;
    for animator in animators(l) {
        let a = animator.settings;
        let number = |key: &str, fallback: f64| a.double_or(key, fallback).abs();
        let separate = a.bool_or("separateOut", false);
        let out = |key: &str, fallback: f64, otherwise: f64| if separate { number(key, fallback) } else { otherwise };
        let mut moves = number("x", 0.0)
            .hypot(number("y", 80.0))
            .max(if separate { number("outX", 0.0).hypot(number("outY", 80.0)) } else { 0.0 });
        // A wiggle may be asked to go further than its amounts (Max Amount past 100).
        moves += number("wigglePosition", 0.0) * 1.5 * animator.wiggly.swing();
        moves += number("tracking", 0.0).max(out("outTracking", 0.0, 0.0)) * half_line;
        soft += number("blur", 0.0).max(out("outBlur", 0.0, 0.0)) * 3.0 * scale;
        lean = lean.max(number("skew", 0.0).max(out("outSkew", 0.0, 0.0)));
        // A whole word or line turns and grows about its own middle: further
        // out than one letter does.
        let based = int(a, "basedOn", 0);
        unit = unit.max(if based == 2 { half_line } else if based == 1 { 3.0 } else { 1.0 });
        travel += moves * scale;
        let mut grows = 1f64.max(number("scale", 100.0) / 100.0).max(out("outScale", 100.0, 100.0) / 100.0);
        grows *= 1.0 + number("wiggleScale", 0.0) / 100.0 * animator.wiggly.swing();
        scale *= grows;
        turns = turns || number("rotation", 0.0) > 0.0 || (separate && number("outRotation", 0.0) > 0.0) || number("wiggleRotation", 0.0) > 0.0;
        scrambles = scrambles || a.bool_or("scramble", false) || a.bool_or("roll", false);
        // Position Z: the nearest it brings a letter, coming in or going out.
        let z = a.double_or("positionZ", 0.0);
        nearest += z.min(if separate { a.double_or("outPositionZ", 0.0) } else { -z }).min(0.0);
    }
    // Near the eye the letters grow out from the text's middle: the end
    // letters go furthest (held to 4000, past which they are off the
    // picture whatever the box).
    let grown = wavy_core::text_pose::depth_scale(nearest).unwrap_or(50.0).min(50.0) - 1.0;
    let near = (grown * (half_line * 0.6 + 1.0) * 1f64.max(l.font_size)).min(4000.0);
    // A letter grown or turned about its own middle reaches past its own box.
    let letter = 1f64.max(l.font_size) * unit;
    // A scrambling letter's stand-in may be wider than it is (a W for an i).
    let stand_in = if scrambles { 1f64.max(l.font_size) * 0.6 * scale } else { 0.0 };
    travel + letter * (scale - 1.0) * 0.75
        + if turns { letter * 0.5 } else { 0.0 }
        + soft
        + letter * (lean.min(85.0) * std::f64::consts::PI / 180.0).tan() * 0.6
        + stand_in
        + near
        + 4.0
}

/// The order an animator takes its units in (ranksFor's comparison).
fn unit_less(direction: i32, centers: &[(f64, f64)], center: f64, random: &dyn Fn(usize) -> u32, p: usize, q: usize) -> bool {
    let (a, b) = (centers[p], centers[q]);
    match direction {
        1 => p > q,
        2 => {
            if a.1 == b.1 {
                a.0 < b.0
            } else {
                a.1 < b.1
            }
        }
        3 => {
            if a.1 == b.1 {
                a.0 < b.0
            } else {
                a.1 > b.1
            }
        }
        4 => (a.0 - center).abs() < (b.0 - center).abs(),
        5 => (a.0 - center).abs() > (b.0 - center).abs(),
        6 => random(p) < random(q),
        _ => p < q,
    }
}

/// Where Tracking takes a letter `track` places from its line's middle, as
/// animator_pose_reached works it out.
fn spread(a: &PoseSettings, q: &PoseQuestion, reach: f64, track: f64) -> f64 {
    let out_tracking = if a.separate != 0 { a.out_tracking } else { a.tracking };
    track * (a.tracking * ((1.0 - q.t) * reach) + out_tracking * (q.out * reach))
}

/// animatedCharacterPoses: every letter's pose at the layer's frame `t`.
fn poses(glyphs: &[Glyph], l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, along: Option<&AlongPath>) -> Vec<Pose> {
    let count = glyphs.len();
    // The units an animation moves: letters, words or lines.
    let mut unit_of: [Vec<usize>; 3] = [vec![0; count], vec![0; count], vec![0; count]];
    let mut unit_center: [Vec<(f64, f64)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for based in 0..3 {
        let mut seen: HashMap<usize, usize> = HashMap::new();
        let mut boxes: Vec<Rect> = Vec::new();
        for (i, g) in glyphs.iter().enumerate() {
            let id = match based {
                0 => i,
                1 => g.word,
                _ => g.line,
            };
            let unit = match seen.get(&id) {
                Some(&u) => {
                    boxes[u] = boxes[u].united(&g.bounds);
                    u
                }
                None => {
                    boxes.push(g.bounds);
                    seen.insert(id, boxes.len() - 1);
                    boxes.len() - 1
                }
            };
            unit_of[based][i] = unit;
        }
        unit_center[based] = boxes.iter().map(Rect::center).collect();
    }
    // Each letter's place along its line, for Tracking.
    let mut track = vec![0.0; count];
    {
        let mut lines: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, g) in glyphs.iter().enumerate() {
            lines.entry(g.line).or_default().push(i);
        }
        for members in lines.values() {
            for (k, &i) in members.iter().enumerate() {
                track[i] = k as f64 - (members.len() as f64 - 1.0) / 2.0;
            }
        }
    }
    // Vertical text: the animators move, turn and scale the letters in the
    // layer's own frame -- Position Y still lifts them, Tracking spreads them
    // down their column -- and the poses are turned into the document's after.
    let column = vertical(l);
    // Text Along Path alone stands the letters as they are, unanimated.
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    let list = if animated { animators(l) } else { Vec::new() };
    let ranks: Vec<Vec<usize>> = list
        .iter()
        .map(|a| {
            let based = int(a.settings, "basedOn", 0).clamp(0, 2) as usize;
            let centers = &unit_center[based];
            let units = centers.len();
            let direction = int(a.settings, "order", 0);
            let center = if units > 0 { (centers[0].0 + centers[units - 1].0) / 2.0 } else { 0.0 };
            let seed = int(a.settings, "seed", 1);
            let random = |i: usize| seeded_word((seed as u32).wrapping_add((i as u32).wrapping_mul(7193)));
            let mut order: Vec<usize> = (0..units).collect();
            // A stable sort by the comparison Qt's std::stable_sort uses.
            order.sort_by(|&p, &q| {
                if unit_less(direction, centers, center, &random, p, q) {
                    std::cmp::Ordering::Less
                } else if unit_less(direction, centers, center, &random, q, p) {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            });
            let mut unit_rank = vec![0; units];
            for (r, &u) in order.iter().enumerate() {
                unit_rank[u] = r;
            }
            (0..count).map(|i| unit_rank[unit_of[based][i]]).collect()
        })
        .collect();
    let at = |index: i32, time: f64| frames.value(li, index, time);
    // Where letters in depth (Position Z) are drawn in towards and spread out
    // from: the middle of all of them, or, along a path, each its own.
    let middle = glyphs.iter().map(|g| g.bounds).filter(|b| !b.is_empty()).reduce(|a, b| a.united(&b)).map_or((0.0, 0.0), |b| b.center());
    let mut posed: Vec<Pose> = (0..count)
        .map(|i| {
            let mut m = Transform::identity();
            let mut depth = 0.0;
            let mut opacity = 1.0;
            let mut blur = 0.0;
            let mut tint = [0f32; 3];
            let mut tint_amount: f64 = 0.0;
            let mut scramble = None;
            for (k, a) in list.iter().enumerate() {
                let based = int(a.settings, "basedOn", 0).clamp(0, 2) as usize;
                let unit = unit_of[based][i];
                let units = unit_center[based].len().max(1);
                let rank = ranks[k][i];
                let range = |n: usize, key: &str, fallback: f64| match a.range[n] {
                    Some(c) => at(c, t),
                    None => a.settings.double_or(key, fallback),
                };
                let q = PoseQuestion {
                    time: t,
                    rank: rank as i32,
                    count: units as i32,
                    fps,
                    from: unit as f64 / units as f64,
                    to: (unit + 1) as f64 / units as f64,
                    track: if column { 0.0 } else { track[i] },
                    t: at(a.in_curve, t - rank as f64 * a.delay) / 100.0,
                    out: at(a.out_curve, t - rank as f64 * a.out_delay) / 100.0,
                    range_start: range(0, "rangeStart", 0.0),
                    range_end: range(1, "rangeEnd", 100.0),
                    range_offset: range(2, "rangeOffset", 0.0),
                };
                let reach = reach_of(a, &q, frames, li, unit, units);
                let mut p = animator_pose_wiggly(&a.pose, &q, reach, &a.wiggly);
                let mut pivot = if a.turns_about_units {
                    let c = unit_center[based][unit];
                    (c.0 - glyphs[i].center.0, c.1 - glyphs[i].center.1)
                } else {
                    (0.0, 0.0)
                };
                if column {
                    p.offset_y += spread(&a.pose, &q, reach, track[i]);
                    pivot = (-pivot.1, pivot.0);
                }
                // composePoses: each in the frame the ones above left it in.
                let turn = animator_turns(&a.turns, &a.pose, &q, reach, i as u32);
                depth += turn.depth;
                let above = determinant(&m).abs().sqrt();
                m.translate(p.offset_x, p.offset_y);
                m.translate(pivot.0, pivot.1);
                m.rotate(p.rotation);
                if turn.flip_x.abs() > 1e-6 {
                    m = turned_over(turn.flip_x, false).then(&m);
                }
                if turn.flip_y.abs() > 1e-6 {
                    m = turned_over(turn.flip_y, true).then(&m);
                }
                // The first animator scrambling the letter says what it shows.
                if scramble.is_none() {
                    scramble = turn.scramble.map(|s| (s, a.custom.clone()));
                }
                if p.skew.abs() > 1e-6 {
                    let sh = (p.skew.clamp(-85.0, 85.0) * std::f64::consts::PI / 180.0).tan();
                    m = Transform::affine(1.0, 0.0, sh, 1.0, 0.0, 0.0).then(&m);
                }
                m.scale(p.scale, p.scale);
                m.translate(-pivot.0, -pivot.1);
                opacity *= p.opacity;
                blur += p.blur * above;
                if p.tint_amount > 0.0 {
                    let below = if tint_amount > 0.0 { tint } else { a.tint };
                    let kk = p.tint_amount;
                    let mix = |x: f32, y: f32| (f64::from(x) + (f64::from(y) - f64::from(x)) * kk) as f32;
                    tint = [mix(below[0], a.tint[0]), mix(below[1], a.tint[1]), mix(below[2], a.tint[2])];
                    tint_amount = 1.0 - (1.0 - tint_amount) * (1.0 - kk);
                }
            }
            if column {
                let (mut turn, mut back) = (Transform::identity(), Transform::identity());
                turn.rotate(90.0);
                back.rotate(-90.0);
                m = turn.then(&m).then(&back);
            }
            // Position Z: the letter as far in depth as its animators put
            // it, seen from Flip's distance -- smaller and drawn in towards
            // the middle away, larger and out from it near, and not seen at
            // the eye or past it.
            if depth.abs() > 1e-9 {
                match wavy_core::text_pose::depth_scale(depth) {
                    Some(k) => {
                        let c = glyphs[i].center;
                        let towards = if along.is_some() { c } else { middle };
                        m = m.then(&Transform::affine(k, 0.0, 0.0, k, (1.0 - k) * (towards.0 - c.0), (1.0 - k) * (towards.1 - c.1)));
                        blur *= k;
                    }
                    None => opacity = 0.0,
                }
            }
            Pose { matrix: m, opacity: opacity.clamp(0.0, 1.0), blur, tint, tint_amount, scramble, depth }
        })
        .collect();
    if let Some(along) = along {
        crate::textpath::stand(glyphs, &mut posed, along, l.align);
    }
    posed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stroke width set the old way (a script's strokeWidth, no stroke
    /// list) is a Character stroke everywhere the Qt program's
    /// layerTextStrokes makes it one: it widens the text's box as the same
    /// stroke in the list does, and keeps a colour effect from taking the
    /// text for one flat fill.
    #[test]
    fn an_old_stroke_width_counts_as_a_stroke() {
        use wavy_core::project::{slot, Scene};
        let mut listed = Layer::new();
        listed.kind = "text".into();
        listed.text = "Hi".into();
        listed.font_size = 60.0;
        listed.duration = 10.0;
        listed.p[slot::POSITION_X].base = 200.0;
        listed.p[slot::POSITION_Y].base = 100.0;
        listed.text_strokes = vec![TextStroke { width: 30.0, color: wavy_core::project::Color::BLACK, mode: 1, join: 1 }];
        listed.sync_legacy_text_stroke();
        let mut old = listed.clone();
        old.text_strokes.clear();
        assert_eq!((old.stroke_width, old.stroke_mode), (30.0, 1));
        assert_eq!(stroke_reach(&old), 30.0);
        assert_eq!(layer_strokes(&old).len(), 1);
        let mut r = crate::Renderer::new();
        let mut box_of = |l: &Layer| {
            let scene = Scene { width: 400, height: 200, fps: 30, frames: 10, layers: vec![std::sync::Arc::new(l.clone())], ..Scene::default() };
            r.bounds(&scene, 0, 0.0)
        };
        let (a, b) = (box_of(&listed), box_of(&old));
        assert!((a.w - b.w).abs() < 1e-6 && (a.h - b.h).abs() < 1e-6, "the old stroke's room as the listed one's: {a:?} {b:?}");
        let mut bare = old.clone();
        bare.stroke_width = 0.0;
        assert!(box_of(&old).w >= box_of(&bare).w + 59.0, "room for 30 px a side");
        assert!(!crate::surface::vector_stroke(&{
            let mut fx = old.clone();
            fx.applied_effects.insert("Stroke", wavy_core::project::Json::Bool(true));
            fx
        }), "the Stroke effect goes over the old stroke, not instead of it");
    }

    /// Two clockwise squares far apart, closed by the path and not by a point:
    /// the edges between them turn the other way, and both still grow.
    #[test]
    fn emboldening_grows_every_contour() {
        use swash::zeno::Vector;
        let square = |points: [(f32, f32); 4]| {
            let [a, b, c, d] = points.map(|(x, y)| Vector::new(x, y));
            [Command::MoveTo(a), Command::LineTo(b), Command::LineTo(c), Command::LineTo(d), Command::Close]
        };
        let mut two = square([(1.0, 0.0), (0.0, 0.0), (0.0, 1.0), (1.0, 1.0)]).to_vec();
        two.extend(square([(-10.0, 1.0), (-9.0, 1.0), (-9.0, 0.0), (-10.0, 0.0)]));
        let grown = emboldened(&two, 0.1);
        let span = |commands: &[Command]| {
            let points: Vec<Vector> = commands.iter().filter_map(|c| match *c { Command::MoveTo(p) | Command::LineTo(p) => Some(p), _ => None }).collect();
            let xs: Vec<f32> = points.iter().map(|p| p.x).collect();
            let ys: Vec<f32> = points.iter().map(|p| p.y).collect();
            let low = |v: &[f32]| v.iter().copied().fold(f32::MAX, f32::min);
            let high = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max);
            [low(&xs), low(&ys), high(&xs), high(&ys)].map(|v| (v * 100.0).round() / 100.0)
        };
        assert_eq!(span(&grown[..5]), [0.0, 0.0, 1.2, 1.2]);
        assert_eq!(span(&grown[5..]), [-10.0, 0.0, -8.8, 1.2]);
    }

    /// What the system's faces of a family are called and weigh, as the
    /// font database has them (run by hand: `-- --ignored font_names`).
    #[test]
    #[ignore]
    fn font_names() {
        let fonts = FontSystem::new();
        for face in fonts.db().faces() {
            let names: Vec<_> = face.families.iter().map(|(n, _)| n.clone()).collect();
            if names.iter().any(|n| n.contains("GenEi")) {
                println!("{:?} weight {:?} style {:?} post {}", names, face.weight, face.style, face.post_script_name);
            }
        }
        let mut fonts = fonts;
        for weight in [400, 900] {
            let attrs = Attrs::new().family(Family::Name("GenEi Kiwami Gothic")).weight(Weight(weight));
            let mut buffer = Buffer::new(&mut fonts, Metrics::new(100.0, 100.0));
            buffer.set_text("\u{30cf}A", &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts, false);
            for run in buffer.layout_runs() {
                for g in run.glyphs {
                    let name = fonts.db().face(g.font_id).map(|f| f.post_script_name.clone()).unwrap_or_default();
                    println!("weight {weight}: glyph {} from {name}", g.glyph_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod probe {
    use wavy_core::project::frame::Frames;

    /// A text's In at each letter's own time (run by hand, on the project WAVY_TEXT_PROJECT
    /// names: `-- --ignored in_curve`).
    #[test]
    #[ignore]
    fn in_curve() {
        let text = std::fs::read(std::env::var("WAVY_TEXT_PROJECT").expect("WAVY_TEXT_PROJECT names no project")).expect("a project");
        let scene = wavy_core::project::read_project(&text).expect("a Main");
        let frames = Frames::new(&scene);
        for (li, l) in scene.layers.iter().enumerate() {
            let name = l.text.to_str().into_owned();
            if name.ends_with("line 28") {
                let delay = l.character_animation.double_or("delay", 2.0);
                println!("{name}: start {} delay {delay} keys {:?}", l.start, l.p[6].keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>());
                for r in 0..17 {
                    println!("  rank {r}: in {}", frames.value(li, 6, 90.0 - f64::from(r) * delay));
                }
            }
        }
    }

    /// How a line is shaped: each glyph's place and advance, against Qt's
    /// (run by hand: `-- --ignored shaped_line`).
    #[test]
    #[ignore]
    fn shaped_line() {
        use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
        let mut fonts = FontSystem::new();
        for (text, size, weight) in [("\u{30b3}\u{30c8}\u{30ce}\u{30cf}", 230.0, 700), ("\u{30b3}\u{30c8}\u{30ce}\u{30cf}", 230.0, 400), ("Kotonoha - tuki.", 62.0, 700)] {
            let attrs = Attrs::new().family(Family::Name("Yu Gothic")).weight(Weight(weight));
            let mut buffer = Buffer::new(&mut fonts, Metrics::new(size, size));
            buffer.set_text(text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts, false);
            for run in buffer.layout_runs() {
                let line: Vec<String> = run.glyphs.iter().map(|g| format!("{}@{:.4}(w {:.4} xo {:.4})", g.glyph_id, g.x, g.w, g.x_offset * g.font_size)).collect();
                let face = run.glyphs.first().and_then(|g| fonts.db().face(g.font_id)).map(|f| f.post_script_name.clone()).unwrap_or_default();
                println!("{text} {size} w{weight} [{face}]: {}", line.join(" "));
            }
        }
    }
}

/// characterPoseAtRest: every animator in all the way and not yet out, for
/// every letter, so the text stands as it would without its animation.
pub fn at_rest(l: &Layer, frames: &Frames, li: usize, t: f64) -> bool {
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    if !animated || !l.rich_html.is_empty() {
        return false;
    }
    let count = l.text.len16();
    if !(1..=400).contains(&count) {
        return false;
    }
    for a in animators(l) {
        if a.settings.double_or("wiggleSpeed", 0.0) > 0.0 {
            return false;
        }
        for rank in 0..count {
            let r = rank as f64;
            let inn = frames.value(li, a.in_curve, t - r * a.delay) / 100.0;
            let out = frames.value(li, a.out_curve, t - r * a.out_delay) / 100.0;
            if (inn - 1.0).abs() > 1e-9 || out.abs() > 1e-9 {
                return false;
            }
        }
    }
    true
}

/// characterPose without a place: rank `rank` of `count`, every animator
/// composed; its offset, scale, turn, opacity and how far it is turned over.
fn rank_pose(list: &[Animator], frames: &Frames, li: usize, time: f64, rank: usize, count: usize, fps: i32) -> ((f64, f64), f64, f64, f64, (f64, f64)) {
    let mut flips = (0.0, 0.0);
    let mut depth = 0.0;
    let mut m = Transform::identity();
    let mut opacity = 1.0;
    for a in list {
        let range = |n: usize, key: &str, fallback: f64| match a.range[n] {
            Some(c) => frames.value(li, c, time),
            None => a.settings.double_or(key, fallback),
        };
        let q = PoseQuestion {
            time,
            rank: rank as i32,
            count: count as i32,
            fps,
            from: rank as f64 / count.max(1) as f64,
            to: (rank + 1) as f64 / count.max(1) as f64,
            track: 0.0,
            t: frames.value(li, a.in_curve, time - rank as f64 * a.delay) / 100.0,
            out: frames.value(li, a.out_curve, time - rank as f64 * a.out_delay) / 100.0,
            range_start: range(0, "rangeStart", 0.0),
            range_end: range(1, "rangeEnd", 100.0),
            range_offset: range(2, "rangeOffset", 0.0),
        };
        // Asked about a rank alone, the rank stands in for which one it is.
        let reach = reach_of(a, &q, frames, li, rank, count.max(1));
        let p = animator_pose_wiggly(&a.pose, &q, reach, &a.wiggly);
        let turn = animator_turns(&a.turns, &a.pose, &q, reach, rank as u32);
        flips = (flips.0 + turn.flip_x, flips.1 + turn.flip_y);
        depth += turn.depth;
        m.translate(p.offset_x, p.offset_y);
        m.rotate(p.rotation);
        if turn.flip_x.abs() > 1e-6 {
            m = turned_over(turn.flip_x, false).then(&m);
        }
        if turn.flip_y.abs() > 1e-6 {
            m = turned_over(turn.flip_y, true).then(&m);
        }
        if p.skew.abs() > 1e-6 {
            let sh = (p.skew.clamp(-85.0, 85.0) * std::f64::consts::PI / 180.0).tan();
            m = Transform::affine(1.0, 0.0, sh, 1.0, 0.0, 0.0).then(&m);
        }
        m.scale(p.scale, p.scale);
        opacity *= p.opacity;
    }
    // As large as its depth shows it.
    let scale = (m.m11() * m.m22() - m.m12() * m.m21()).abs().sqrt() * wavy_core::text_pose::depth_scale(depth).unwrap_or(0.0);
    let rotation = m.m12().atan2(m.m11()) * 180.0 / std::f64::consts::PI;
    (m.map(0.0, 0.0), scale, rotation, opacity.clamp(0.0, 1.0), flips)
}

/// How far a text's letters themselves move across the shutter, in the
/// layer's units (layerBlurSampleCountNow's `letters`); `shutter` where it
/// opens and closes, in frames from `t`.
pub fn letters_travel(l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, shutter: (f64, f64)) -> f64 {
    let list = animators(l);
    let count = l.text.len16().clamp(1, 400);
    let mut letters: f64 = 0.0;
    for rank in 0..count {
        let (a, b) = (rank_pose(&list, frames, li, t + shutter.0, rank, count, fps), rank_pose(&list, frames, li, t + shutter.1, rank, count, fps));
        letters = letters
            .max((b.0 .0 - a.0 .0).hypot(b.0 .1 - a.0 .1))
            .max((b.1 - a.1).abs() * l.font_size)
            .max((b.2 - a.2).abs() * std::f64::consts::PI / 180.0 * l.font_size * 0.5)
            .max((b.4 .0 - a.4 .0).abs() * std::f64::consts::PI / 180.0 * l.font_size * 0.5)
            .max((b.4 .1 - a.4 .1).abs() * std::f64::consts::PI / 180.0 * l.font_size * 0.5)
            .max((b.3 - a.3).abs() * 4.0);
    }
    letters
}

#[cfg(test)]
mod vertical_tests {
    use super::*;

    /// Vertical Text: the block turned a quarter about its middle; a Latin
    /// letter lies on its side in its column, a kanji stands upright.
    #[test]
    fn vertical_text_stands_in_columns() {
        let mut letters = Letters::new();
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = "LL\u{4E00}".into();
        l.font = "MS Gothic".into();
        l.font_size = 100.0;
        let flat = letters.measure(&l).expect("laid out").2.expect("ink");
        let across: Vec<(f64, f64)> = letters.doc(&l).expect("letters").glyphs.iter().map(|g| (g.bounds.w, g.bounds.h)).collect();
        l.extra.insert("vertical", Json::Bool(true));
        let tall = letters.measure(&l).expect("laid out").2.expect("ink");
        let doc = letters.doc(&l).expect("letters");
        let place = doc.placement(true);
        let placed: Vec<Rect> = doc.glyphs.iter().map(|g| crate::raster::map_rect(&place, g.bounds)).collect();
        assert!(flat.w > flat.h && tall.h > tall.w, "{flat:?} {tall:?}");
        // "L" on its side: as wide as it stood tall.
        assert!((placed[0].w - across[0].1).abs() < 1.0 && (placed[0].h - across[0].0).abs() < 1.0, "{placed:?} {across:?}");
        // The kanji upright, as wide and as flat as across.
        assert!((placed[2].w - across[2].0).abs() < 1.0 && (placed[2].h - across[2].1).abs() < 1.0, "{placed:?} {across:?}");
        // The column runs down.
        assert!(placed[1].y > placed[0].y && placed[2].y > placed[1].y, "{placed:?}");
    }

    /// A variable face is shaped and drawn at the weight asked, not only at
    /// its default: Bahnschrift's bold strokes are wider than its regular.
    #[test]
    fn a_variable_face_is_set_bold() {
        let mut letters = Letters::new();
        if installed_family(letters.fonts.db(), "Bahnschrift") != "Bahnschrift" {
            return;
        }
        let mut stem = |bold: bool| {
            let mut l = Layer::new();
            l.kind = "text".into();
            l.text = "I".into();
            l.font = "Bahnschrift".into();
            l.font_size = 200.0;
            l.bold = bold;
            letters.doc(&l).expect("letters").glyphs[0].bounds.w
        };
        let (regular, bold) = (stem(false), stem(true));
        assert!(bold > regular * 1.2, "{regular} {bold}");
    }

    /// A line holds its ascent and gap together, as Qt's does: Bengali in
    /// Arial is as tall as in the face it falls back to, not that face's gap
    /// on top of Arial's ascent.
    #[test]
    fn a_line_holds_ascent_and_gap_together() {
        let mut letters = Letters::new();
        if installed_family(letters.fonts.db(), "Nirmala Text") != "Nirmala Text" {
            return;
        }
        let mut height = |font: &str| {
            let mut l = Layer::new();
            l.kind = "text".into();
            l.text = "\u{9ac}\u{9be}\u{982}\u{9b2}\u{9be}".into();
            l.font = font.into();
            l.font_size = 110.0;
            letters.measure(&l).expect("laid out").1
        };
        let (fallen, own) = (height("Arial"), height("Nirmala Text"));
        assert!((fallen - own).abs() < 0.5, "{fallen} {own}");
    }

    /// Right-to-left text is laid out right to left, what reads left to
    /// right inside it staying so, and "left" meaning its start.
    #[test]
    fn right_to_left_text_runs_from_the_right() {
        let mut letters = Letters::new();
        // Where each letter's middle is, in the order read, and its line.
        let mut at = |text: &str, align: i32| {
            let mut l = Layer::new();
            l.kind = "text".into();
            l.text = text.into();
            l.font = "Arial".into();
            l.font_size = 100.0;
            l.align = align;
            let doc = letters.doc(&l).expect("letters");
            let mut seen: Vec<(usize, usize, f64, f64)> = doc.glyphs.iter().map(|g| (g.paragraph, g.bytes.0, g.center.0, g.bounds.x + g.bounds.w)).collect();
            seen.sort_by_key(|g| (g.0, g.1));
            seen
        };
        // Alef, bet, gimel: the first read is furthest right.
        let hebrew = at("\u{5d0}\u{5d1}\u{5d2}", 1);
        assert!(hebrew[0].2 > hebrew[1].2 && hebrew[1].2 > hebrew[2].2, "{hebrew:?}");
        // "ab" inside it keeps its order, with the Hebrew round it turned.
        let mixed = at("\u{5d0}\u{5d1} ab \u{5d2}\u{5d3}", 1);
        let x: Vec<f64> = mixed.iter().map(|g| g.2).collect();
        // Seen from the left: the dalet, gimel, a, b, bet, alef.
        assert!(x[0] > x[1] && x[1] > x[3] && x[3] > x[2] && x[2] > x[4] && x[4] > x[5], "{x:?}");
        // Left aligned, both paragraphs end at the right, where they start.
        let two = at("\u{5d0}\u{5d1}\u{5d2}\u{5d3}\n\u{5d0}", 0);
        let right = |line: usize| two.iter().filter(|g| g.0 == line).map(|g| g.3).fold(f64::MIN, f64::max);
        assert!((right(0) - right(1)).abs() < 4.0, "{two:?}");
    }
}

#[cfg(test)]
mod wiggly_tests {
    use super::*;
    use wavy_core::project::Scene;

    /// The Wiggle's extras are read from the animation's settings, in percent
    /// and degrees as the panel writes them; left out, they are the C++'s wiggle.
    #[test]
    fn the_wiggle_extras_are_read_from_the_animation() {
        let mut settings = Object::default();
        assert_eq!(wiggly_of(&settings), Wiggly::default());
        for (key, value) in [
            ("wiggleCorrelation", Json::Double(60.0)),
            ("wiggleTemporalPhase", Json::Double(45.0)),
            ("wiggleSpatialPhase", Json::Double(-90.0)),
            ("wiggleLock", Json::Bool(true)),
            ("wiggleSeed", Json::Integer(7)),
            ("wiggleMin", Json::Double(0.0)),
            ("wiggleMax", Json::Double(250.0)),
        ] {
            settings.insert(key, value);
        }
        assert_eq!(wiggly_of(&settings), Wiggly { correlation: 0.6, temporal_phase: 45.0, spatial_phase: -90.0, lock: true, seed: 7, min: 0.0, max: 250.0 });
        settings.insert("wiggleCorrelation", Json::Double(400.0));
        assert_eq!(wiggly_of(&settings).correlation, 1.0, "no more than all of them as one");
    }

    /// A word that wiggles: where each letter has gone, from the poses a frame
    /// is drawn with, so the settings are read as a project's are.
    fn wandered(extras: &[(&str, Json)], time: f64) -> Vec<(f64, f64)> {
        let mut scene = Scene { width: 640, height: 360, fps: 30, frames: 90, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = "Wavy".into();
        l.font = "Arial".into();
        l.font_size = 80.0;
        l.character_animation.insert("enabled", Json::Bool(true));
        for (key, value) in [("wiggleSpeed", Json::Double(2.0)), ("wigglePosition", Json::Double(30.0))].into_iter().chain(extras.iter().cloned()) {
            l.character_animation.insert(key, value);
        }
        scene.layers.push(Arc::new(l));
        let frames = Frames::new(&scene);
        let mut letters = Letters::new();
        let doc = letters.doc(&scene.layers[0]).expect("letters");
        poses(&doc.glyphs, &scene.layers[0], &frames, 0, time, 30, None).iter().map(|p| p.matrix.map(0.0, 0.0)).collect()
    }

    /// Position Z: a word all the way out of place 2000 px away is half as
    /// large, drawn in towards its middle; in place it is as it was; going
    /// on towards the eye as it leaves, it grows, and at the eye it is gone.
    #[test]
    fn letters_far_in_depth_are_drawn_first() {
        let at = |depth: f64| Pose { matrix: Transform::identity(), opacity: 1.0, blur: 0.0, tint: [0.0; 3], tint_amount: 0.0, scramble: None, depth };
        // The farthest first, the nearest last, those as far as the text runs.
        assert_eq!(drawing_order(&[at(0.0), at(50.0), at(-20.0), at(50.0)]), vec![1, 3, 0, 2]);
        // None in depth: as the text runs, as before.
        assert_eq!(drawing_order(&[at(0.0), at(0.0), at(0.0)]), vec![0, 1, 2]);
    }

    #[test]
    fn letters_in_depth_are_seen_smaller_and_drawn_in() {
        let mut scene = Scene { width: 640, height: 360, fps: 30, frames: 90, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = "Wavy".into();
        l.font = "Arial".into();
        l.font_size = 80.0;
        for (key, value) in [("enabled", Json::Bool(true)), ("x", Json::Double(0.0)), ("y", Json::Double(0.0)), ("opacity", Json::Double(100.0)), ("positionZ", Json::Double(2000.0))] {
            l.character_animation.insert(key, value);
        }
        scene.layers.push(Arc::new(l));
        let mut letters = Letters::new();
        let doc = letters.doc(&scene.layers[0]).expect("letters");
        let at = |scene: &Scene, strength_in: f64, strength_out: f64| {
            let mut scene = scene.clone();
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[wavy_core::project::slot::STRENGTH_IN].base = strength_in;
            l.p[wavy_core::project::slot::STRENGTH_OUT].base = strength_out;
            let frames = Frames::new(&scene);
            poses(&doc.glyphs, &scene.layers[0], &frames, 0, 0.0, 30, None)
        };
        let middle = doc.glyphs.iter().map(|g| g.bounds).reduce(|a, b| a.united(&b)).unwrap().center();
        // Where letter i's middle is drawn, and how large it is.
        let seen = |poses: &[Pose], i: usize| {
            let g = &doc.glyphs[i];
            let m = letter_transform(g, &poses[i]);
            (m.map(g.center.0, g.center.1), determinant(&m).abs().sqrt(), poses[i].opacity)
        };
        let placed = at(&scene, 100.0, 0.0);
        let away = at(&scene, 0.0, 0.0);
        let near = at(&scene, 100.0, 50.0);
        let gone = at(&scene, 100.0, 100.0);
        for i in [0, 3] {
            let c = doc.glyphs[i].center;
            let ((x, y), k, _) = seen(&placed, i);
            assert!((x - c.0).abs() < 1e-6 && (y - c.1).abs() < 1e-6 && (k - 1.0).abs() < 1e-9, "in place as it was");
            let ((x, y), k, _) = seen(&away, i);
            assert!((k - 0.5).abs() < 1e-9, "half as large: {k}");
            assert!((x - (middle.0 + (c.0 - middle.0) / 2.0)).abs() < 1e-6 && (y - (middle.1 + (c.1 - middle.1) / 2.0)).abs() < 1e-6, "drawn in halfway to the middle");
            let (_, k, _) = seen(&near, i);
            assert!((k - 2.0).abs() < 1e-9, "1000 px nearer, twice as large: {k}");
            assert_eq!(seen(&gone, i).2, 0.0, "at the eye, not seen");
        }
        assert!(animation_reach(&scene.layers[0]) > animation_reach(&{
            let mut flat = (*scene.layers[0]).clone();
            flat.character_animation.remove("positionZ");
            flat
        }), "room for the letters that come near");
    }

    /// Through a whole text layer: Correlation makes the letters wiggle as
    /// one, Lock Dimensions along the diagonal, Spatial Phase a wave, and a
    /// Seed another wander.
    #[test]
    fn a_text_layer_wiggles_as_the_extras_say() {
        let apart = wandered(&[], 17.0);
        assert_eq!(apart.len(), 4);
        assert!(apart.windows(2).all(|w| (w[0].0 - w[1].0).abs() > 1e-3), "{apart:?}");
        let together = wandered(&[("wiggleCorrelation", Json::Double(100.0))], 17.0);
        assert!(together.windows(2).all(|w| (w[0].0 - w[1].0).abs() < 1e-9 && (w[0].1 - w[1].1).abs() < 1e-9), "{together:?}");
        let locked = wandered(&[("wiggleLock", Json::Bool(true))], 17.0);
        assert!(locked.iter().all(|p| (p.0 - p.1).abs() < 1e-9), "{locked:?}");
        // A wave: the second letter is the first one a quarter wiggle (3.75 frames) on.
        let wave = wandered(&[("wiggleCorrelation", Json::Double(100.0)), ("wiggleSpatialPhase", Json::Double(90.0))], 17.0);
        let first_later = wandered(&[("wiggleCorrelation", Json::Double(100.0))], 17.0 + 3.75);
        assert!((wave[1].0 - first_later[0].0).abs() < 1e-9 && (wave[1].1 - first_later[0].1).abs() < 1e-9, "{wave:?} {first_later:?}");
        let other = wandered(&[("wiggleSeed", Json::Integer(3))], 17.0);
        assert!(other.iter().zip(&apart).all(|(a, b)| (a.0 - b.0).abs() > 1e-6), "{other:?} {apart:?}");
        // Asked for nothing, the wander of the C++.
        assert_eq!(wandered(&[("wiggleCorrelation", Json::Double(0.0)), ("wiggleMin", Json::Double(-100.0)), ("wiggleMax", Json::Double(100.0))], 17.0), apart);
    }
}

#[cfg(test)]
mod emoji_tests {
    use super::*;
    use wavy_core::project::{slot, Color, Scene};

    fn text(words: &str) -> Layer {
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = words.into();
        l.font = "Arial".into();
        l.font_size = 100.0;
        l.duration = 10.0;
        l.color = Color::rgba8(255, 255, 255, 255);
        l.p[slot::POSITION_X].base = 200.0;
        l.p[slot::POSITION_Y].base = 100.0;
        l
    }

    fn scene(l: &Layer) -> Scene {
        Scene { width: 400, height: 200, fps: 30, frames: 10, layers: vec![Arc::new(l.clone())], ..Scene::default() }
    }

    /// How many of a frame's pixels are of a colour, and not white or grey.
    fn coloured(p: &Pixmap) -> usize {
        p.pixels().iter().filter(|p| p.alpha() > 200 && p.red().abs_diff(p.blue()) > 60).count()
    }

    /// Whether this system has a face emoji come from in colour.
    fn have(letters: &mut Letters) -> bool {
        letters.doc(&text("\u{1F98B}")).is_some_and(|d| d.glyphs.iter().any(|g| g.painted.is_some()))
    }

    /// A face that lays its emoji of coloured outlines, as Microsoft's does,
    /// from the words to the picture; and Emoji in the Text's Color.
    #[test]
    fn from_a_face_of_coloured_outlines() {
        for version in [0, 1] {
            let mut letters = Letters::new();
            letters.fonts.db_mut().load_font_data(crate::painted::tests::layered_face(version));
            let mut l = text("\u{1F98B}");
            l.font = "Wavy Test Emoji".into();
            // (The family has no bold: its outlines would be made so.)
            l.bold = false;
            l.color = Color::rgba8(0, 0, 255, 255);
            let mut picture = |l: &Layer| {
                let doc = letters.doc(l).expect("laid out");
                assert_eq!(doc.glyphs.len(), 1);
                let g = &doc.glyphs[0];
                assert!((g.bounds.w - 80.0).abs() < 0.1 && (g.bounds.h - 80.0).abs() < 0.1, "{:?}", g.bounds);
                let mut out = Pixmap::new(100, 100).unwrap();
                let middle = Transform::from_translate(50.0 - g.center.0, 50.0 - g.center.1);
                draw_still(&mut out, l, &doc, &Placed { world: &middle, view: Sk::identity() }, None, &mut Reach::default());
                [15, 35, 50].map(|x| out.pixel(x, 50).map(|p| [p.red(), p.green(), p.blue(), p.alpha()]).unwrap())
            };
            assert_eq!(picture(&l), [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
            l.extra.insert("plainEmoji", Json::Bool(true));
            assert_eq!(picture(&l), [[0, 0, 255, 255]; 3]);
        }
    }

    /// One letter each, however many characters it is written with; and text
    /// where it is told to be text.
    #[test]
    fn one_letter_each() {
        let mut letters = Letters::new();
        if !have(&mut letters) {
            return;
        }
        let mut of = |words: &str| {
            let doc = letters.doc(&text(words)).expect("laid out");
            doc.glyphs.iter().map(|g| g.painted.is_some()).collect::<Vec<bool>>()
        };
        // A butterfly; a woman at a computer, her skin told; a heart told to
        // be an emoji; a shrugging man; a hand whose skin is told; a digit on
        // its key; a flag by its letters.
        let mut all = vec!["\u{1F98B}", "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}", "\u{2764}\u{FE0F}", "\u{1F937}\u{200D}\u{2642}\u{FE0F}", "\u{261D}\u{1F3FD}", "1\u{FE0F}\u{20E3}"];
        // (Microsoft's face has no flags of lands.)
        if cfg!(target_os = "macos") {
            all.push("\u{1F1EE}\u{1F1E9}");
        }
        for words in all {
            assert_eq!(of(words), [true], "{words}");
        }
        assert_eq!(of("a\u{1F98B}1"), [false, true, false]);
        assert!(!of("\u{2764}\u{FE0E}").contains(&true), "a heart told to be text");
        assert!(!of("Wavy 123 #*").contains(&true));
    }

    /// Its colours show, whatever its letters do; an effect that colours the
    /// letters colours it; and the picture kept of one text is not taken for
    /// another whose emoji are in its colour.
    #[test]
    fn in_its_own_colours() {
        if !have(&mut Letters::new()) {
            return;
        }
        let l = text("\u{1F98B}");
        let mut kept = crate::Renderer::new();
        let mut frame = |l: &Layer| kept.render(&scene(l), 0.0, 400, 200);
        let own = coloured(&frame(&l));
        assert!(own > 1500, "{own}");
        let mut plain = l.clone();
        plain.extra.insert("plainEmoji", Json::Bool(true));
        assert_eq!(coloured(&frame(&plain)), 0, "in the text's colour, white");
        assert_eq!(coloured(&frame(&l)), own);
        // Letter by letter, standing where they end: the same colours.
        let mut moved = l.clone();
        moved.character_animation.insert("enabled", Json::Bool(true));
        moved.p[slot::STRENGTH_IN].base = 100.0;
        let still = coloured(&frame(&moved));
        assert!(still.abs_diff(own) < own / 20, "{still} for {own}");
        // Stroked, the stroke round it and it as it was.
        let mut stroked = l.clone();
        stroked.text_strokes = vec![TextStroke { width: 8.0, color: Color::rgba8(255, 0, 0, 255), mode: 1, join: 1 }];
        stroked.sync_legacy_text_stroke();
        assert!(coloured(&frame(&stroked)) > own + 500);
        let mut filled = l;
        filled.applied_effects.insert("Fill", Json::Bool(true));
        filled.effect_order.push(Json::String("Fill".into()));
        let mut colour = Object::default();
        colour.insert("color", Json::String("#ffffff".into()));
        filled.surface_effects.insert("Fill", Json::Object(colour));
        assert_eq!(coloured(&frame(&filled)), 0, "a white Fill makes it white");
    }
}
