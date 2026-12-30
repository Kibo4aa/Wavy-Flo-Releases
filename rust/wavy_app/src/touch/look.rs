//! How the face for a finger looks: its colours -- the logo's, a black with a little
//! green in it, white, and the mint of its F for what is on and what is asked for --, the
//! system's own face, and its marks.

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{self, Color32, CornerRadius, FontDefinitions, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, Vec2};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Transform};

use crate::theme;

pub const GROUND: Color32 = Color32::from_rgb(0x09, 0x0E, 0x0D);
pub const CARD: Color32 = Color32::from_rgb(0x14, 0x1B, 0x19);
pub const RAISED: Color32 = Color32::from_rgb(0x22, 0x2B, 0x29);
pub const LIFTED: Color32 = Color32::from_rgb(0x3C, 0x48, 0x45);
pub const TEXT: Color32 = Color32::from_rgb(0xF3, 0xF6, 0xF5);
pub const QUIET: Color32 = Color32::from_rgb(0x93, 0xA0, 0x9C);
pub const MINT: Color32 = Color32::from_rgb(0x00, 0xFF, 0x9C);
pub const AMBER: Color32 = Color32::from_rgb(0xFF, 0xC2, 0x4A);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x70);

/// What a page is painted in.
#[derive(Clone, Copy)]
pub struct Paints {
    /// Under everything, and what lies over that: a sheet, the mouse.
    pub ground: Color32,
    pub card: Color32,
    /// What is touched there, and that while it is held down.
    pub raised: Color32,
    pub lifted: Color32,
    /// What is slid on, at rest and held.
    pub sunk: [Color32; 2],
    /// Between two panels.
    pub gap: Color32,
    pub text: Color32,
    pub quiet: Color32,
    /// What is on, what is written over that, and a time.
    pub on: Color32,
    pub over_on: Color32,
    pub time: Color32,
    /// Round what lies over something else, and between two things beside each other.
    pub line: Color32,
    /// The panels' look, not the face's own: buttons with a line round them, corners hardly
    /// round.
    pub of_panels: bool,
}

impl Paints {
    /// The face's own: the projects', the player's, and an iPad's bars.
    pub const OWN: Paints = Paints {
        ground: GROUND,
        card: CARD,
        raised: RAISED,
        lifted: LIFTED,
        sunk: [GROUND, Color32::from_rgb(0x0E, 0x15, 0x13)],
        gap: GROUND,
        text: TEXT,
        quiet: QUIET,
        on: MINT,
        over_on: GROUND,
        time: AMBER,
        line: Color32::from_rgba_premultiplied(20, 20, 20, 20),
        of_panels: false,
    };

    /// The panels' own, for what stands round them on a phone: they fill it from edge to
    /// edge, and its bars are a part of them. (In Light the face's: the system writes the
    /// hour in white over them.)
    pub fn of_the_panels() -> Paints {
        if theme::look() == theme::Look::Light {
            return Paints::OWN;
        }
        Paints {
            ground: theme::two(0x18181B, 0x333333),
            card: theme::two(0x1E1E1E, 0x383838),
            raised: theme::BUTTON(),
            lifted: theme::two(0x3A3A3A, 0x585858),
            sunk: [theme::two(0x141416, 0x262626), theme::two(0x18181B, 0x2B2B2B)],
            gap: theme::SPLITTER(),
            text: theme::TEXT(),
            quiet: theme::QUIET(),
            on: theme::HIGHLIGHT(),
            over_on: theme::pick(Color32::from_rgb(0x1C, 0x1C, 0x1C), Color32::WHITE),
            time: theme::HIGHLIGHT(),
            line: theme::two(0x34343A, 0x232323),
            of_panels: true,
        }
    }

    pub fn hairline(&self) -> Stroke {
        Stroke::new(1.0, self.line)
    }

    /// The line round a button.
    pub fn edge(&self) -> Stroke {
        if self.of_panels { self.hairline() } else { Stroke::NONE }
    }

    /// A corner `r` round in the face's own look.
    pub fn round(&self, r: f32) -> u8 {
        if self.of_panels { r.min(3.0) as u8 } else { r as u8 }
    }

    /// The ground of what is touched on a bar.
    pub fn button(&self, painter: &egui::Painter, room: Rect, r: f32, fill: Color32) {
        painter.rect(room, CornerRadius::same(self.round(r)), fill, self.edge(), egui::StrokeKind::Inside);
    }
}

/// The least a finger is given to touch, each way.
pub const FINGER: f32 = 44.0;

pub fn plain(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("touch".into()))
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("touch strong".into()))
}

pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("touch heavy".into()))
}

/// The face the system writes with itself, in the three weights this one writes in, ahead
/// of the look's own; where it is not found, those.
pub fn faces(fonts: &mut FontDefinitions) {
    let there = |files: &[&str]| files.iter().find_map(|file| crate::theme::face(&crate::theme::faces_kept().join(file)));
    // (Where iPads of 2026 have it, those before, and a Mac; on Android all weights in one
    // file, up to 2021 a file for each.)
    let own = there(&["Core/SFUI.ttf", "CoreUI/SFUI.ttf", "SFNS.ttf", "Roboto-Regular.ttf"]);
    // How heavy, and for letters how large: small ones stand further apart.
    for (family, weight, size, behind) in [("touch", 400.0, 17.0, FontFamily::Proportional), ("touch strong", 590.0, 17.0, FontFamily::Name("semibold".into())), ("touch heavy", 700.0, 28.0, FontFamily::Name("bold".into()))] {
        let mut list = fonts.families.get(&behind).cloned().unwrap_or_default();
        let apart = match family {
            "touch strong" => there(&["Roboto-Medium.ttf"]),
            "touch heavy" => there(&["Roboto-Bold.ttf"]),
            _ => None,
        };
        if let Some(mut face) = apart.or_else(|| own.clone()) {
            face.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight), (b"opsz", size)]);
            fonts.font_data.insert(family.to_owned(), std::sync::Arc::new(face));
            list.insert(0, family.to_owned());
        }
        fonts.families.insert(FontFamily::Name(family.into()), list);
    }
}

// ---- Marks ------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Play,
    Pause,
    Back,
    StepBack,
    StepOn,
    Loop,
    Sound,
    NoSound,
    Share,
    Folder,
    Edit,
    Done,
    Missing,
    New,
    Less,
    Close,
    /// A mouse, and a keyboard.
    Mouse,
    Keys,
    /// What points, its tip at (4, 2) of the 24.
    Arrow,
    Undo,
    Redo,
    /// The menus, and one row of a list that opens another.
    Menu,
    Deeper,
    /// To the keyframe before, and after.
    KeyBack,
    KeyOn,
    Eye,
    Look,
    /// A timeline's bars, a spark for the effects, four panels.
    Bars,
    Spark,
    Panels,
}

/// A mark drawn in white, 24 units across, for so many pixels: tinted as it is laid.
fn drawn(mark: Mark, pixels: u32) -> egui::ColorImage {
    let mut picture = Pixmap::new(pixels, pixels).expect("not empty");
    let ts = Transform::from_scale(pixels as f32 / 24.0, pixels as f32 / 24.0);
    let mut white = Paint::default();
    white.set_color_rgba8(255, 255, 255, 255);
    white.anti_alias = true;
    let line = |points: &[(f32, f32)], closed: bool| -> Option<Path> {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        points[1..].iter().for_each(|p| path.line_to(p.0, p.1));
        if closed {
            path.close();
        }
        path.finish()
    };
    let rounded = |x: f32, y: f32, wide: f32, high: f32, r: f32| -> Option<Path> {
        let (right, foot) = (x + wide, y + high);
        let mut path = PathBuilder::new();
        path.move_to(x + r, y);
        path.line_to(right - r, y);
        // (A quarter of a circle, as near as a cubic comes to one.)
        let k = r * 0.4477;
        path.cubic_to(right - k, y, right, y + k, right, y + r);
        path.line_to(right, foot - r);
        path.cubic_to(right, foot - k, right - k, foot, right - r, foot);
        path.line_to(x + r, foot);
        path.cubic_to(x + k, foot, x, foot - k, x, foot - r);
        path.line_to(x, y + r);
        path.cubic_to(x, y + k, x + k, y, x + r, y);
        path.close();
        path.finish()
    };
    let pen = |wide: f32| tiny_skia::Stroke { width: wide, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    let mut stroke = |path: Option<Path>, wide: f32| {
        if let Some(path) = path {
            picture.stroke_path(&path, &white, &pen(wide), ts, None);
        }
    };
    let mut solid: Vec<Option<Path>> = Vec::new();
    match mark {
        // (A pen round the shape rounds its corners.)
        Mark::Play => {
            let shape = [(7.6, 5.2), (18.6, 12.0), (7.6, 18.8)];
            stroke(line(&shape, true), 2.4);
            solid.push(line(&shape, true));
        }
        Mark::Pause => {
            for x in [8.2, 15.8] {
                stroke(line(&[(x, 6.3), (x, 17.7)], false), 4.0);
            }
        }
        Mark::Back => stroke(line(&[(14.8, 5.0), (7.8, 12.0), (14.8, 19.0)], false), 2.3),
        Mark::StepBack | Mark::StepOn => {
            let to = |(x, y): (f32, f32)| if mark == Mark::StepOn { (24.0 - x, y) } else { (x, y) };
            let shape = [(17.4, 7.0), (9.4, 12.0), (17.4, 17.0)].map(to);
            stroke(line(&shape, true), 1.6);
            solid.push(line(&shape, true));
            stroke(line(&[(5.8, 6.6), (5.8, 17.4)].map(to), false), 2.2);
        }
        Mark::Loop => {
            let mut path = PathBuilder::new();
            path.move_to(4.4, 11.0);
            path.line_to(4.4, 10.0);
            path.quad_to(4.4, 6.6, 7.8, 6.6);
            path.line_to(19.2, 6.6);
            path.move_to(19.6, 13.0);
            path.line_to(19.6, 14.0);
            path.quad_to(19.6, 17.4, 16.2, 17.4);
            path.line_to(4.8, 17.4);
            stroke(path.finish(), 1.9);
            stroke(line(&[(16.6, 3.6), (19.6, 6.6), (16.6, 9.6)], false), 1.9);
            stroke(line(&[(7.4, 14.4), (4.4, 17.4), (7.4, 20.4)], false), 1.9);
        }
        Mark::Sound | Mark::NoSound => {
            let shape = [(3.6, 9.4), (7.4, 9.4), (11.6, 5.6), (11.6, 18.4), (7.4, 14.6), (3.6, 14.6)];
            stroke(line(&shape, true), 1.4);
            solid.push(line(&shape, true));
            if mark == Mark::NoSound {
                stroke(line(&[(15.8, 9.6), (20.6, 14.4)], false), 1.9);
                stroke(line(&[(20.6, 9.6), (15.8, 14.4)], false), 1.9);
            } else {
                for (from, over) in [((14.8, 9.3), 17.0), ((17.0, 6.6), 21.6)] {
                    let mut path = PathBuilder::new();
                    path.move_to(from.0, from.1);
                    path.quad_to(over, 12.0, from.0, 24.0 - from.1);
                    stroke(path.finish(), 1.9);
                }
            }
        }
        Mark::Share => {
            stroke(line(&[(8.4, 9.8), (6.0, 9.8), (6.0, 20.2), (18.0, 20.2), (18.0, 9.8), (15.6, 9.8)], false), 1.9);
            stroke(line(&[(12.0, 14.6), (12.0, 3.4)], false), 1.9);
            stroke(line(&[(8.6, 6.6), (12.0, 3.2), (15.4, 6.6)], false), 1.9);
        }
        Mark::Folder => stroke(line(&[(3.6, 6.4), (9.2, 6.4), (11.2, 8.8), (20.4, 8.8), (20.4, 18.4), (3.6, 18.4)], true), 1.9),
        Mark::Edit => {
            for (y, knob) in [(6.6, 15.4), (12.0, 8.4), (17.4, 13.6)] {
                stroke(line(&[(3.8, y), (knob - 2.4, y)], false), 1.9);
                stroke(line(&[(knob + 2.4, y), (20.2, y)], false), 1.9);
                stroke(PathBuilder::from_circle(knob, y, 2.2), 1.9);
            }
        }
        Mark::New | Mark::Less => {
            stroke(line(&[(5.2, 12.0), (18.8, 12.0)], false), 2.3);
            if mark == Mark::New {
                stroke(line(&[(12.0, 5.2), (12.0, 18.8)], false), 2.3);
            }
        }
        Mark::Done => stroke(line(&[(5.0, 12.8), (10.0, 17.6), (19.2, 7.0)], false), 2.6),
        Mark::Close => {
            stroke(line(&[(6.4, 6.4), (17.6, 17.6)], false), 2.3);
            stroke(line(&[(17.6, 6.4), (6.4, 17.6)], false), 2.3);
        }
        Mark::Mouse => {
            stroke(rounded(6.0, 2.8, 12.0, 18.4, 6.0), 1.9);
            stroke(line(&[(12.0, 6.8), (12.0, 10.2)], false), 2.2);
        }
        Mark::Keys => {
            stroke(rounded(2.4, 5.6, 19.2, 12.8, 2.6), 1.8);
            for (x, y) in [(6.4, 9.6), (10.1, 9.6), (13.9, 9.6), (17.6, 9.6)] {
                solid.push(PathBuilder::from_circle(x, y, 1.15));
            }
            stroke(line(&[(7.6, 14.4), (16.4, 14.4)], false), 1.9);
        }
        Mark::Arrow => {}
        Mark::Undo | Mark::Redo => {
            let to = |x: f32| if mark == Mark::Redo { 24.0 - x } else { x };
            stroke(line(&[(to(8.8), 4.6), (to(4.4), 9.0), (to(8.8), 13.4)], false), 2.1);
            let mut path = PathBuilder::new();
            path.move_to(to(4.8), 9.0);
            path.line_to(to(14.4), 9.0);
            path.cubic_to(to(17.4), 9.0, to(19.6), 11.2, to(19.6), 14.1);
            path.cubic_to(to(19.6), 17.0, to(17.4), 19.2, to(14.4), 19.2);
            path.line_to(to(10.2), 19.2);
            stroke(path.finish(), 2.1);
        }
        Mark::Menu => {
            for y in [6.6, 12.0, 17.4] {
                stroke(line(&[(4.2, y), (19.8, y)], false), 2.1);
            }
        }
        Mark::Deeper => stroke(line(&[(9.2, 5.0), (16.2, 12.0), (9.2, 19.0)], false), 2.3),
        Mark::KeyBack | Mark::KeyOn => {
            let to = |(x, y): (f32, f32)| if mark == Mark::KeyOn { (24.0 - x, y) } else { (x, y) };
            let shape = [(8.6, 8.6), (3.8, 12.0), (8.6, 15.4)].map(to);
            stroke(line(&shape, true), 1.4);
            solid.push(line(&shape, true));
            stroke(line(&[(16.2, 7.4), (20.8, 12.0), (16.2, 16.6), (11.6, 12.0)].map(to), true), 1.9);
        }
        Mark::Eye => {
            let mut path = PathBuilder::new();
            path.move_to(2.6, 12.0);
            path.quad_to(7.0, 5.4, 12.0, 5.4);
            path.quad_to(17.0, 5.4, 21.4, 12.0);
            path.quad_to(17.0, 18.6, 12.0, 18.6);
            path.quad_to(7.0, 18.6, 2.6, 12.0);
            path.close();
            stroke(path.finish(), 1.9);
            solid.push(PathBuilder::from_circle(12.0, 12.0, 3.1));
        }
        Mark::Look => {
            stroke(PathBuilder::from_circle(10.4, 10.4, 6.2), 2.0);
            stroke(line(&[(15.1, 15.1), (20.0, 20.0)], false), 2.3);
        }
        Mark::Bars => {
            for (y, from, to) in [(6.4, 4.4, 13.0), (12.0, 8.6, 19.6), (17.6, 5.8, 15.4)] {
                stroke(line(&[(from, y), (to, y)], false), 3.2);
            }
        }
        Mark::Spark => {
            let spark = |x: f32, y: f32, far: f32| {
                let near = far * 0.16;
                let mut path = PathBuilder::new();
                path.move_to(x, y - far);
                path.quad_to(x + near, y - near, x + far, y);
                path.quad_to(x + near, y + near, x, y + far);
                path.quad_to(x - near, y + near, x - far, y);
                path.quad_to(x - near, y - near, x, y - far);
                path.close();
                path.finish()
            };
            solid.push(spark(10.4, 13.2, 8.6));
            solid.push(spark(18.4, 5.8, 4.2));
        }
        Mark::Panels => {
            for (x, y) in [(4.0, 4.0), (13.6, 4.0), (4.0, 13.6), (13.6, 13.6)] {
                stroke(rounded(x, y, 6.4, 6.4, 1.6), 1.9);
            }
        }
        Mark::Missing => {
            stroke(line(&[(12.0, 4.4), (20.8, 19.4), (3.2, 19.4)], true), 1.9);
            stroke(line(&[(12.0, 10.2), (12.0, 14.0)], false), 1.9);
            solid.push(PathBuilder::from_circle(12.0, 16.7, 1.2));
        }
    }
    for path in solid.into_iter().flatten() {
        picture.fill_path(&path, &white, FillRule::Winding, ts, None);
    }
    if mark == Mark::Arrow {
        // White within a dark line, to be seen on anything.
        let shape = line(&[(4.0, 2.0), (4.0, 18.6), (8.0, 14.8), (10.8, 21.2), (13.8, 19.9), (11.1, 13.7), (16.6, 13.7)], true);
        let mut dark = Paint::default();
        dark.set_color_rgba8(10, 14, 13, 255);
        dark.anti_alias = true;
        if let Some(shape) = shape {
            picture.stroke_path(&shape, &dark, &pen(3.0), ts, None);
            picture.fill_path(&shape, &white, FillRule::Winding, ts, None);
        }
    }
    egui::ColorImage::from_rgba_premultiplied([pixels as usize; 2], picture.data())
}

/// The logo's W and F on nothing.
fn logo(pixels: u32) -> egui::ColorImage {
    // Its corners as they lie in resources/wavy-flo.png, what is between them alone.
    const LEFT: f32 = 73.0;
    const TOP: f32 = 288.0;
    const WIDE: f32 = 945.0;
    const HIGH: f32 = 506.0;
    let w = [(73.0, 563.0), (111.0, 499.0), (402.0, 673.0), (480.0, 288.0), (502.0, 288.0), (712.0, 631.0), (712.0, 776.0), (703.0, 761.0), (521.0, 463.0), (454.0, 794.0)];
    let f = [(703.0, 289.0), (1018.0, 289.0), (1018.0, 364.0), (778.0, 364.0), (778.0, 467.0), (1011.0, 467.0), (1011.0, 543.0), (778.0, 543.0), (778.0, 794.0), (723.0, 794.0), (703.0, 761.0)];
    let scale = pixels as f32 / WIDE;
    let mut picture = Pixmap::new(pixels, (HIGH * scale).ceil() as u32).expect("not empty");
    let ts = Transform::from_translate(-LEFT, -TOP).post_scale(scale, scale);
    for (points, colour) in [(&w[..], Color32::WHITE), (&f[..], MINT)] {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        points[1..].iter().for_each(|p| path.line_to(p.0, p.1));
        path.close();
        let mut paint = Paint::default();
        paint.set_color_rgba8(colour.r(), colour.g(), colour.b(), 255);
        paint.anti_alias = true;
        if let Some(path) = path.finish() {
            picture.fill_path(&path, &paint, FillRule::Winding, ts, None);
        }
    }
    egui::ColorImage::from_rgba_premultiplied([picture.width() as usize, picture.height() as usize], picture.data())
}

/// A picture made once for the screen it is on, and kept.
pub fn kept(ctx: &egui::Context, key: egui::Id, make: impl FnOnce() -> egui::ColorImage) -> egui::TextureHandle {
    if let Some(there) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return there;
    }
    let made = ctx.load_texture("touch", make(), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(key, made.clone()));
    made
}

/// `mark`, so many points across, its middle at `middle`.
pub fn mark(painter: &egui::Painter, mark: Mark, middle: Pos2, size: f32, colour: Color32) {
    let ctx = painter.ctx();
    let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let picture = kept(ctx, egui::Id::unique(("touch mark", mark, pixels)), || drawn(mark, pixels));
    // (Pixel on pixel, or it is laid soft.)
    let size = Vec2::splat(pixels as f32 / ctx.pixels_per_point());
    let at = (middle - size / 2.0).round_to_pixels(ctx.pixels_per_point());
    painter.image(picture.id(), Rect::from_min_size(at, size), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), colour);
}

/// The logo, `wide` points across, its left end's middle at `at`.
pub fn sign(painter: &egui::Painter, at: Pos2, wide: f32) {
    let ctx = painter.ctx();
    let pixels = (wide * ctx.pixels_per_point()).round().max(1.0) as u32;
    let picture = kept(ctx, egui::Id::unique(("touch logo", pixels)), || logo(pixels));
    let size = picture.size_vec2() / ctx.pixels_per_point();
    let at = Pos2::new(at.x, at.y - size.y / 2.0).round_to_pixels(ctx.pixels_per_point());
    painter.image(picture.id(), Rect::from_min_size(at, size), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
}

// ---- Written ----------------------------------------------------------------------

/// `text` on one line, no wider than `most`: cut short with three dots.
pub fn line(painter: &egui::Painter, text: &str, font: FontId, colour: Color32, most: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(most.max(1.0));
    painter.layout_job(job)
}

/// `text` on one line, in letters as large as fit: `(face, at the most, at the least)`.
pub fn fitted(painter: &egui::Painter, text: &str, (face, most, least): (fn(f32) -> FontId, f32, f32), colour: Color32, wide: f32) -> std::sync::Arc<egui::Galley> {
    line(painter, text, face(fitting(painter, &[text], (face, most, least), wide)), colour, wide)
}

/// The size of letters at which each of `words` fits.
fn fitting(painter: &egui::Painter, words: &[&str], (face, most, least): (fn(f32) -> FontId, f32, f32), wide: f32) -> f32 {
    let longest = words.iter().map(|w| line(painter, w, face(most), TEXT, 1e4).size().x).fold(1.0, f32::max);
    // (A half smaller at a time, and a hair of room: letters are not quite as wide as told.)
    ((most * (wide - 0.5) / longest * 2.0).floor() / 2.0).clamp(least, most)
}

/// `text` on as many lines as it takes.
pub fn lines(painter: &egui::Painter, text: &str, font: FontId, colour: Color32, most: f32) -> std::sync::Arc<egui::Galley> {
    painter.layout(text.to_owned(), font, colour, most)
}

/// Written so that what stands at `align` of it is at `at`.
pub fn write(painter: &egui::Painter, at: Pos2, align: egui::Align2, text: std::sync::Arc<egui::Galley>) -> Rect {
    let place = align.anchor_size(at, text.size());
    painter.galley(place.min, text, TEXT);
    place
}

/// Figures that do not stir as they change: each in a room as wide as a nought.
pub fn figures(painter: &egui::Painter, at: Pos2, align: egui::Align2, text: &str, font: FontId, colour: Color32) {
    let set = |c: char| painter.layout_no_wrap(c.to_string(), font.clone(), colour);
    let nought = set('0').size();
    let wide = |c: char| if c.is_ascii_digit() { nought.x } else { set(c).size().x };
    let all: f32 = text.chars().map(wide).sum();
    let mut place = align.anchor_size(at, Vec2::new(all, nought.y)).min;
    for c in text.chars() {
        let (room, glyph) = (wide(c), set(c));
        painter.galley(Pos2::new(place.x + (room - glyph.size().x) / 2.0, place.y), glyph, colour);
        place.x += room;
    }
}

// ---- Touched ----------------------------------------------------------------------

/// Something to touch, called `name` for who hears it read.
pub fn touched(ui: &egui::Ui, room: Rect, id: impl std::hash::Hash + std::fmt::Debug, name: &str) -> Response {
    let r = ui.interact(room, ui.scope_id().with(id), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    r
}

/// A mark to touch, in a room for a finger.
pub fn mark_button(ui: &egui::Ui, middle: Pos2, which: Mark, size: f32, colour: Color32, name: &str) -> Response {
    mark_within(ui, Rect::from_center_size(middle, Vec2::splat((size + 16.0).max(FINGER))), which, size, colour, name)
}

/// The same, in a room of its own size.
pub fn mark_within(ui: &egui::Ui, room: Rect, which: Mark, size: f32, colour: Color32, name: &str) -> Response {
    let r = touched(ui, room, (name, "mark"), name);
    if r.is_pointer_button_down_on() {
        ui.painter().circle_filled(room.center(), room.width().min(room.height()) / 2.0, Color32::from_white_alpha(26));
    }
    mark(ui.painter(), which, room.center(), size, colour);
    r
}

/// A word to touch on a ground of its own; `asked` for what the page is there for.
pub fn word_button(ui: &egui::Ui, room: Rect, which: Option<Mark>, word: &str, asked: bool) -> Response {
    let r = touched(ui, room, (word, "word"), word);
    let held = r.is_pointer_button_down_on();
    let (ground, ink) = match (asked, held) {
        (true, false) => (MINT, GROUND),
        (true, true) => (Color32::from_rgb(0x00, 0xC9, 0x7B), GROUND),
        (false, false) => (RAISED, TEXT),
        (false, true) => (LIFTED, TEXT),
    };
    let ink = if ui.is_enabled() { ink } else { QUIET };
    let painter = ui.painter();
    painter.rect_filled(room, CornerRadius::same(12), ground);
    let text = line(painter, word, strong(16.0), ink, room.width() - 24.0);
    let wide = text.size().x + if which.is_some() { 26.0 } else { 0.0 };
    let mut x = room.center().x - wide / 2.0;
    if let Some(which) = which {
        mark(painter, which, Pos2::new(x + 9.0, room.center().y), 20.0, ink);
        x += 26.0;
    }
    write(painter, Pos2::new(x, room.center().y), egui::Align2::LEFT_CENTER, text);
    r
}

/// How wide `word_button` would like to be.
pub fn word_width(painter: &egui::Painter, which: Option<Mark>, word: &str) -> f32 {
    line(painter, word, strong(16.0), TEXT, 1000.0).size().x + 36.0 + if which.is_some() { 26.0 } else { 0.0 }
}

/// A word to touch, or where there is little room its mark alone.
pub fn brief_button(ui: &egui::Ui, room: Rect, which: Mark, word: &str, asked: bool, small: bool) -> Response {
    if !small {
        return word_button(ui, room, Some(which), word, asked);
    }
    let r = touched(ui, room.expand(2.0), (word, "word"), word);
    let held = r.is_pointer_button_down_on();
    ui.painter().rect_filled(room, CornerRadius::same(12), if asked { MINT } else if held { LIFTED } else { RAISED });
    mark(ui.painter(), which, room.center(), 20.0, if asked { GROUND } else { TEXT });
    r
}

/// How wide `brief_button` would like to be.
pub fn brief_width(painter: &egui::Painter, which: Mark, word: &str, small: bool) -> f32 {
    if small { 42.0 } else { word_width(painter, Some(which), word) }
}

/// Two buttons side by side at a sheet's foot.
pub fn halves(room: Rect) -> (Rect, Rect) {
    let wide = (room.width() - 12.0) / 2.0;
    let at = |x: f32| Rect::from_min_size(Pos2::new(x, room.bottom() - 48.0), Vec2::new(wide, 48.0));
    (at(room.left()), at(room.left() + wide + 12.0))
}

/// A sheet over everything else, so `high` where there is room for that, coming up as
/// `there` goes from 0 to 1; `with` fills what is inside its edges. True: it was touched
/// beside it.
pub fn sheet(ctx: &egui::Context, id: &str, room: super::Room, there: f32, high: f32, with: impl FnOnce(&mut egui::Ui, Rect)) -> bool {
    let wide = (room.safe.width() - 32.0).min(480.0);
    // (A phone on its side is not as tall as that.)
    let has = f32::min(high, room.safe.height() - 8.0);
    let middle = room.safe.center() + Vec2::new(0.0, (1.0 - there) * 18.0);
    let sheet = Rect::from_center_size(middle, Vec2::new(wide, has));
    let mut beside = false;
    egui::Area::new(egui::Id::unique(("touch sheet", id))).order(egui::Order::Foreground).fixed_pos(room.whole.min).constrain(false).show(ctx, |ui| {
        let (_, behind) = ui.allocate_exact_size(room.whole.size(), Sense::click_and_drag());
        ui.set_opacity(there);
        ui.painter().rect_filled(room.whole, 0.0, Color32::from_black_alpha(150));
        ui.painter().rect(sheet, CornerRadius::same(20), CARD, hairline(), egui::StrokeKind::Inside);
        with(ui, sheet.shrink2(Vec2::new(24.0, if has < high { 14.0 } else { 24.0 })));
        beside = behind.clicked() && behind.interact_pointer_pos().is_some_and(|p| !sheet.contains(p));
    });
    beside
}

/// What a list to choose from lies on.
pub fn menu_frame() -> egui::Frame {
    egui::Frame::new().fill(RAISED).corner_radius(14.0).inner_margin(6.0).stroke(hairline()).shadow(egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(140) })
}

/// One of such a list; `on`: the one that is chosen now.
pub fn menu_row(ui: &mut egui::Ui, name: &str, ink: Color32, on: bool) -> Response {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let (row, _) = ui.allocate_exact_size(Vec2::new(210.0, 46.0), Sense::hover());
    let r = touched(ui, row, name, name);
    if r.is_pointer_button_down_on() {
        ui.painter().rect_filled(row, CornerRadius::same(9), LIFTED);
    }
    write(ui.painter(), row.left_center() + Vec2::new(14.0, 0.0), egui::Align2::LEFT_CENTER, line(ui.painter(), name, plain(17.0), ink, 170.0));
    if on {
        mark(ui.painter(), Mark::Done, row.right_center() - Vec2::new(22.0, 0.0), 20.0, MINT);
    }
    r
}

/// One of several, side by side: which is touched now.
pub fn one_of(ui: &egui::Ui, room: Rect, id: &str, names: &[&str], chosen: usize) -> usize {
    let painter = ui.painter();
    painter.rect_filled(room, CornerRadius::same(10), RAISED);
    let wide = room.width() / names.len() as f32;
    let letters = fitting(painter, names, (strong, 15.0, 11.0), wide - 10.0);
    let mut now = chosen;
    for (k, name) in names.iter().enumerate() {
        let part = Rect::from_min_size(Pos2::new(room.left() + wide * k as f32, room.top()), Vec2::new(wide, room.height()));
        let r = touched(ui, part, (id, k), name);
        if r.clicked() {
            now = k;
        }
        if k == chosen {
            painter.rect_filled(part.shrink(3.0), CornerRadius::same(8), LIFTED);
        }
        write(painter, part.center(), egui::Align2::CENTER_CENTER, line(painter, name, strong(letters), if k == chosen { TEXT } else { QUIET }, wide - 6.0));
    }
    now
}

/// On or off.
pub fn switch(ui: &egui::Ui, middle_right: Pos2, on: &mut bool, name: &str) {
    let room = Rect::from_min_size(Pos2::new(middle_right.x - 52.0, middle_right.y - 16.0), Vec2::new(52.0, 32.0));
    let r = touched(ui, room.expand2(Vec2::new(6.0, 6.0)), (name, "switch"), name);
    if r.clicked() {
        *on = !*on;
    }
    let there = ui.ctx().animate_bool_with_time(r.id, *on, 0.15);
    let painter = ui.painter();
    painter.rect_filled(room, CornerRadius::same(16), LIFTED.lerp_to_gamma(MINT, there));
    let x = egui::lerp(room.left() + 16.0..=room.right() - 16.0, there);
    painter.circle_filled(Pos2::new(x, room.center().y), 13.0, if *on { GROUND } else { TEXT });
}

/// Dark where something is written over a picture, all of `room` at the screen's top edge
/// or at its bottom, and over so many points past that no longer.
pub fn shade(painter: &egui::Painter, room: Rect, top: bool, past: f32) {
    const DARK: f32 = 0.74;
    let mut mesh = egui::Mesh::default();
    let mut level = |y: f32, dark: f32, first: bool| {
        let colour = Color32::from_black_alpha((dark * 255.0) as u8);
        mesh.colored_vertex(Pos2::new(room.left(), y), colour);
        mesh.colored_vertex(Pos2::new(room.right(), y), colour);
        if !first {
            let n = mesh.vertices.len() as u32 - 4;
            mesh.add_triangle(n, n + 1, n + 2);
            mesh.add_triangle(n + 1, n + 3, n + 2);
        }
    };
    let (edge, end, way) = if top { (room.top(), room.bottom(), past) } else { (room.bottom(), room.top(), -past) };
    level(edge, DARK, true);
    // (In steps, slow at both ends: no line is seen where it begins.)
    const STEPS: usize = 6;
    for k in 0..=STEPS {
        let at = k as f32 / STEPS as f32;
        level(end + way * at, DARK * (1.0 - at * at * (3.0 - 2.0 * at)), false);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The hairline round what lies on a picture or on the ground.
pub fn hairline() -> Stroke {
    Stroke::new(1.0, Color32::from_white_alpha(20))
}
