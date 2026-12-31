//! main.cpp's ScrubSpin: a number shown as text, dragged right or up to raise
//! it (Shift a tenth as fast) and clicked to type it. An angle is written as
//! After Effects writes it, "0x+0,0°", its turns and the degrees past them
//! each dragged and typed on their own.

use std::hash::Hash;
use std::sync::OnceLock;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Frame, Id, Key, Margin, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::Edit;
use crate::theme::{self, hex};
use crate::touch::small::{self, Way};

pub const SCRUB_TIP: &str = "Click to enter a value \u{00B7} drag right/up to increase \u{00B7} left/down to decrease \u{00B7} Shift for precision";

/// What a number may hold and how it is written.
#[derive(Clone, Copy, Debug)]
pub struct Num<'a> {
    pub min: f64,
    pub max: f64,
    /// How much a pixel of drag adds (QDoubleSpinBox::singleStep).
    pub step: f64,
    pub decimals: usize,
    /// The places written, where fewer than are kept.
    pub shown: Option<usize>,
    pub prefix: &'a str,
    pub suffix: &'a str,
    /// An angle that turns: written "0x+0,0°", without prefix or suffix.
    pub angle: bool,
    /// Frames written as a time at this many a second, "00:00:12:00"; typed
    /// as one, as a number of frames, or as a step from it ("+12").
    pub timecode: Option<i32>,
    /// The colour of the number where not the usual blue (an expression's).
    pub ink: Option<u32>,
    /// The box of a panel page rather than the plain blue value of a line.
    pub boxed: bool,
    /// Written heavier, as the value cells of the Character panel write it.
    pub strong: bool,
    /// Written in the middle of its room, as a spin box centres its text.
    pub centred: bool,
    /// A dialog's value (Main Settings): 13 px semibold, and a dark field
    /// while it is typed into.
    pub dialog: bool,
    pub width: Option<f32>,
    pub tip: &'a str,
    /// Written instead of the number at its minimum (setSpecialValueText).
    pub special: &'a str,
    /// A spin box in a dialog ([`DialogNumber`]): Escape typed into it closes
    /// the dialog too, and it is dragged with a sideways pointer.
    pub spin: bool,
    /// How large it is written, of what it is otherwise: several in a narrow line.
    pub size: f32,
    /// There an angle that has not gone round once has no turns before it: "45,0°".
    pub short: bool,
    /// Pointed at with a sideways pointer, as a value of the Timeline is.
    pub sideways: bool,
}

impl<'a> Num<'a> {
    pub fn new(min: f64, max: f64) -> Num<'a> {
        Num { min, max, step: 1.0, decimals: 2, shown: None, prefix: "", suffix: "", angle: false, timecode: None, ink: None, boxed: false, strong: false, centred: false, dialog: false, width: None, tip: SCRUB_TIP, special: "", spin: false, size: 1.0, short: false, sideways: false }
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    /// Written to `places` while [`Num::decimals`] places are kept.
    pub fn shown(mut self, places: usize) -> Self {
        self.shown = Some(places);
        self
    }

    pub fn prefix(mut self, prefix: &'a str) -> Self {
        self.prefix = prefix;
        self
    }

    pub fn suffix(mut self, suffix: &'a str) -> Self {
        self.suffix = unit(suffix);
        self
    }

    /// Degrees that turn: written as After Effects writes an angle, to one
    /// place unless [`Num::shown`] says otherwise.
    pub fn angle(mut self) -> Self {
        self.angle = true;
        self.shown = self.shown.or(Some(1));
        self
    }

    pub fn timecode(mut self, fps: i32) -> Self {
        self.timecode = Some(fps.max(1));
        self.decimals = 0;
        self
    }

    pub fn ink(mut self, ink: u32) -> Self {
        self.ink = Some(ink);
        self
    }

    pub fn boxed(mut self) -> Self {
        self.boxed = true;
        self
    }

    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    pub fn centred(mut self) -> Self {
        self.centred = true;
        self
    }

    pub fn dialog(mut self) -> Self {
        self.dialog = true;
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn short(mut self) -> Self {
        self.short = true;
        self
    }

    pub fn sideways(mut self) -> Self {
        self.sideways = true;
        self
    }

    /// The font a number is written in.
    fn font(&self) -> FontId {
        let font = if self.dialog {
            theme::pick(FontId::proportional(11.5), theme::semibold(13.0))
        } else if self.boxed {
            theme::semibold(12.0)
        } else if self.strong {
            theme::semibold(11.0)
        } else {
            FontId::proportional(11.0)
        };
        FontId { size: font.size * self.size, ..font }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }

    /// Whether degrees in this range are a turn -- one that can go all the way
    /// round either way -- rather than a width or an amount (a field of view,
    /// a tilt of 0 to 90), which stays a plain "°".
    pub fn goes_round(&self) -> bool {
        self.min < 0.0 && self.max - self.min >= 360.0
    }

    /// `v` rounded to the decimals shown and kept in range, as
    /// QDoubleSpinBox::setValue keeps it.
    pub fn fit(&self, v: f64) -> f64 {
        let v = if v.is_finite() { v } else { 0.0 };
        let rounded: f64 = format!("{v:.*}", self.decimals).parse().unwrap_or(v);
        // Never a minus nought.
        rounded.clamp(self.min.min(self.max), self.max.max(self.min)) + 0.0
    }

    fn cursor(&self) -> CursorIcon {
        if self.spin || self.sideways {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::Move
        }
    }

    /// The number as written, without its prefix and suffix (an angle as its
    /// turns and degrees); `mark` is the decimal sign.
    pub fn text(&self, v: f64, mark: char) -> String {
        if let Some(fps) = self.timecode {
            let (f, fps) = (v.round() as i64, i64::from(fps));
            let seconds = f / fps;
            format!("{:02}:{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60, f % fps)
        } else if self.angle {
            self.pieces(v, mark).concat()
        } else {
            fixed(v, self.shown.unwrap_or(self.decimals), mark)
        }
    }

    /// An angle's four pieces: its turns, "x", the signed degrees past them
    /// and "°". (Written [`Num::short`] the first two may be empty.)
    fn pieces(&self, v: f64, mark: char) -> [String; 4] {
        let places = self.shown.unwrap_or(self.decimals);
        let (turns, degrees) = turns_and_degrees(v, places);
        if self.short && turns == 0.0 {
            return [String::new(), String::new(), fixed(degrees, places, mark), "\u{00B0}".into()];
        }
        let sign = if degrees < 0.0 { '-' } else { '+' };
        [format!("{turns:.0}"), "x".into(), format!("{sign}{}", fixed(degrees.abs(), places, mark)), "\u{00B0}".into()]
    }

    /// What a field to type into starts with: every place kept, but for noughts past
    /// those that are written.
    fn typed_text(&self, v: f64, mark: char) -> String {
        if self.timecode.is_some() {
            return self.text(v, mark);
        }
        let mut text = fixed(v, self.decimals, mark);
        let written = self.shown.unwrap_or(self.decimals);
        let mut places = self.decimals;
        while places > written && text.ends_with('0') {
            text.pop();
            places -= 1;
        }
        if places == 0 && text.ends_with(mark) {
            text.pop();
        }
        text
    }

    /// `v` as it is written, and after it its unit, which has an ink of its own.
    fn whole(&self, v: f64) -> (String, &'a str) {
        if !self.special.is_empty() && v <= self.min {
            (self.special.to_string(), "")
        } else if self.angle {
            (self.text(v, decimal_mark()), "")
        } else {
            (format!("{}{}", self.prefix, self.text(v, decimal_mark())), self.suffix)
        }
    }

    /// What typed text stands for, `None` when it is no number.
    fn read(&self, text: &str, marks: (char, char)) -> Option<f64> {
        lone_value(text, marks).or_else(|| sum_value(text, marks))
    }
}

fn fixed(v: f64, decimals: usize, mark: char) -> String {
    let mut text = format!("{:.*}", decimals, v + 0.0);
    if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
        text.remove(0);
    }
    if mark != '.' {
        text = text.replace('.', mark.encode_utf8(&mut [0; 4]));
    }
    text
}

/// `v` as whole turns and the degrees past them, as it is written to
/// `places`: -450 is -1 turn and -90.
fn turns_and_degrees(v: f64, places: usize) -> (f64, f64) {
    let v: f64 = format!("{v:.places$}").parse().unwrap_or(v);
    // (Never a minus nought.)
    let turns = (v / 360.0).trunc() + 0.0;
    (turns, v - turns * 360.0 + 0.0)
}

/// "Nx + D" or "Nx - D" (`-?\d+\s*x\s*[+-]\s*[\d.,]+` anywhere in `text`).
fn turns_value(text: &str) -> Option<f64> {
    let (left, right) = text.split_once('x')?;
    let left = left.trim_end();
    let mut from = left.len() - left.chars().rev().take_while(char::is_ascii_digit).count();
    if from == left.len() {
        return None;
    }
    if left[..from].ends_with('-') {
        from -= 1;
    }
    let turns: i64 = left[from..].parse().ok()?;
    let right = right.trim_start();
    let negative = match right.chars().next()? {
        '+' => false,
        '-' => true,
        _ => return None,
    };
    let degrees: String = right[1..].trim_start().chars().take_while(|&c| c.is_ascii_digit() || c == '.' || c == ',').collect();
    if degrees.is_empty() {
        return None;
    }
    let degrees: f64 = degrees.replace(',', ".").parse().unwrap_or(0.0);
    Some(turns as f64 * 360.0 + if negative { -degrees } else { degrees })
}

/// A plain number as the locale writes it: (decimal sign, thousands sign).
fn plain_value(text: &str, (mark, group): (char, char)) -> Option<f64> {
    let text = text.trim();
    let (whole, part) = match text.split_once(mark) {
        Some((whole, part)) => (whole, Some(part)),
        None => (text, None),
    };
    // Thousands are taken only grouped three by three, as Qt takes them, and
    // never after a nought: that is a sign for the decimals (0,125).
    let whole = if group != mark && whole.contains(group) {
        let unsigned = whole.trim_start_matches(['-', '+']);
        let pieces: Vec<&str> = unsigned.split(group).collect();
        if pieces[0].chars().all(|c| c == '0') || pieces[0].len() > 3 || pieces[1..].iter().any(|p| p.len() != 3) {
            return None;
        }
        whole.replace(group, "")
    } else {
        whole.to_string()
    };
    let joined = match part {
        Some(part) => format!("{whole}.{part}"),
        None => whole,
    };
    if !joined.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')) {
        return None;
    }
    joined.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number on its own: as the locale writes it, else with either sign for its
/// decimals. "0.5" and "0,5" are a half everywhere.
fn lone_value(text: &str, marks: (char, char)) -> Option<f64> {
    let text = text.trim();
    let point = |text: &str| text.parse::<f64>().ok().filter(|v| v.is_finite());
    let comma = || (!text.contains('.') && text.matches(',').count() == 1).then(|| point(&text.replace(',', "."))).flatten();
    plain_value(text, marks).or_else(|| point(text)).or_else(comma)
}

/// A sum typed for a value, as After Effects takes one ("1920/2",
/// "(100 + 20) * 1,5"): numbers as the panels read them, with + - * / and
/// brackets in the usual order. None for anything else, a lone number
/// included (`lone_value` reads that), and for a sum with no end (1/0).
fn sum_value(text: &str, marks: (char, char)) -> Option<f64> {
    let t: Vec<char> = text.trim().chars().collect();
    let sign_at = |i: usize| i > 0 && !matches!(t[i - 1], 'e' | 'E');
    if !t.iter().enumerate().any(|(i, &c)| matches!(c, '*' | '/' | '(' | ')') || (matches!(c, '+' | '-') && sign_at(i))) {
        return None;
    }
    struct Reader<'a> {
        t: &'a [char],
        at: usize,
        marks: (char, char),
    }
    impl Reader<'_> {
        fn skip(&mut self) {
            while self.t.get(self.at).is_some_and(|c| c.is_whitespace()) {
                self.at += 1;
            }
        }
        fn sum(&mut self, depth: u32) -> Option<f64> {
            let mut v = self.product(depth)?;
            loop {
                self.skip();
                match self.t.get(self.at) {
                    Some('+') => {
                        self.at += 1;
                        v += self.product(depth)?;
                    }
                    Some('-') => {
                        self.at += 1;
                        v -= self.product(depth)?;
                    }
                    _ => return Some(v),
                }
            }
        }
        fn product(&mut self, depth: u32) -> Option<f64> {
            let mut v = self.single(depth)?;
            loop {
                self.skip();
                match self.t.get(self.at) {
                    Some('*') => {
                        self.at += 1;
                        v *= self.single(depth)?;
                    }
                    Some('/') => {
                        self.at += 1;
                        v /= self.single(depth)?;
                    }
                    _ => return Some(v),
                }
            }
        }
        fn single(&mut self, depth: u32) -> Option<f64> {
            self.skip();
            match *self.t.get(self.at)? {
                '-' => {
                    self.at += 1;
                    Some(-self.single(depth)?)
                }
                '+' => {
                    self.at += 1;
                    self.single(depth)
                }
                '(' if depth < 32 => {
                    self.at += 1;
                    let v = self.sum(depth + 1)?;
                    self.skip();
                    (self.t.get(self.at) == Some(&')')).then(|| {
                        self.at += 1;
                        v
                    })
                }
                _ => {
                    let start = self.at;
                    while self.t.get(self.at).is_some_and(|&c| c.is_ascii_digit() || c == '.' || c == ',' || c == self.marks.0 || c == self.marks.1) {
                        self.at += 1;
                    }
                    let number: String = self.t[start..self.at].iter().collect();
                    lone_value(&number, self.marks)
                }
            }
        }
    }
    let mut r = Reader { t: &t, at: 0, marks };
    let v = r.sum(0)?;
    r.skip();
    (r.at == t.len() && v.is_finite()).then_some(v)
}

/// One of the user's own number signs (Control Panel's region settings),
/// which Qt's spin boxes follow.
#[cfg(windows)]
fn locale_sign(kind: u32) -> Option<char> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocaleInfoEx(name: *const u16, kind: u32, data: *mut u16, size: i32) -> i32;
    }
    let mut buffer = [0u16; 8];
    // SAFETY: the user's own locale, written into a buffer whose size is given.
    let written = unsafe { GetLocaleInfoEx(std::ptr::null(), kind, buffer.as_mut_ptr(), buffer.len() as i32) };
    (written > 1).then(|| char::from_u32(u32::from(buffer[0]))).flatten()
}

#[cfg(not(windows))]
fn locale_sign(_kind: u32) -> Option<char> {
    None
}

fn marks() -> (char, char) {
    static MARKS: OnceLock<(char, char)> = OnceLock::new();
    // LOCALE_SDECIMAL and LOCALE_STHOUSAND.
    *MARKS.get_or_init(|| (locale_sign(0x0E).unwrap_or('.'), locale_sign(0x0F).unwrap_or(',')))
}

/// The locale's decimal sign (a comma in Indonesia).
pub fn decimal_mark() -> char {
    marks().0
}

/// `v` to `decimals` places with the locale's decimal sign, for what draws its
/// own numbers (the Timeline's values, the Graph Editor's marks).
pub fn written(v: f64, decimals: usize) -> String {
    fixed(v, decimals, decimal_mark())
}

/// A unit as it stands after its number: "100.0%", as After Effects writes it; a word
/// (" px") keeps its gap.
pub fn unit(unit: &str) -> &str {
    if unit == " %" {
        "%"
    } else {
        unit
    }
}

/// The number typed into such a value, its unit left on or not: read as the
/// panels read one.
pub fn typed_value(text: &str) -> Option<f64> {
    value_with_unit(text, marks())
}

/// [`typed_value`] into a field that held `before`: "+=10", "-=5", "*=2" and
/// "/=2" go from there.
pub fn typed_over(text: &str, before: f64) -> Option<f64> {
    from_before(text, before, 1.0, marks()).or_else(|| typed_value(text))
}

/// "+=10" and its like worked out from `before`; none for any other text. What
/// is added or taken off is in `unit`s.
fn from_before(text: &str, before: f64, unit: f64, marks: (char, char)) -> Option<f64> {
    let text = text.trim();
    let (sign, by) = (text.chars().next()?, text.get(1..)?.trim_start().strip_prefix('=')?);
    let by = value_with_unit(&by.replace('\u{00B0}', ""), marks)?;
    let v = match sign {
        '+' => before + by * unit,
        '-' => before - by * unit,
        '*' => before * by,
        '/' if by != 0.0 => before / by,
        _ => return None,
    };
    v.is_finite().then_some(v)
}

fn value_with_unit(text: &str, marks: (char, char)) -> Option<f64> {
    let text = text.trim().trim_end_matches(|c: char| c.is_alphabetic() || c == '%').trim();
    lone_value(text, marks).or_else(|| sum_value(text, marks))
}

/// What of a number a press works on: all of it, or an angle's turns or the
/// degrees past them.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    Turns,
    Degrees,
}

impl Part {
    /// The value `moved` pixels right and up from `old`, a tenth as fast when
    /// `fine`: an angle's turns go one every 8 px, whole.
    fn dragged(self, spec: &Num, old: f64, moved: f64, fine: bool) -> f64 {
        let fine = if fine { 0.1 } else { 1.0 };
        spec.fit(match self {
            Part::Turns => {
                // As many as the range has room for, the degrees kept.
                let turns = (moved * fine / 8.0).trunc().max(((spec.min - old) / 360.0).ceil()).min(((spec.max - old) / 360.0).floor());
                old + turns * 360.0
            }
            _ => old + moved * spec.step * fine,
        })
    }

    /// What a field to type into starts with.
    fn typed_text(self, spec: &Num, v: f64, mark: char) -> String {
        match self {
            Part::Whole => spec.typed_text(v, mark),
            Part::Turns => format!("{:.0}", turns_and_degrees(v, spec.decimals).0),
            Part::Degrees => spec.typed_text(turns_and_degrees(v, spec.decimals).1, mark),
        }
    }

    /// What typed text stands for, `None` when it stands for nothing. Into an
    /// angle's part: a whole "1x+45", else a number for that part with the
    /// other part of `before` kept.
    fn read(self, spec: &Num, text: &str, before: f64, marks: (char, char)) -> Option<f64> {
        // An angle's turns count whole ones.
        let unit = if self == Part::Turns { 360.0 } else { 1.0 };
        if let Some(v) = from_before(text, before, unit, marks) {
            return Some(v);
        }
        if self == Part::Whole {
            return match spec.timecode {
                Some(fps) => wavy_core::edit::typed_frame(text, fps, before),
                None => spec.read(text, marks),
            };
        }
        if let Some(v) = turns_value(text) {
            return Some(v);
        }
        let n = value_with_unit(&text.replace('\u{00B0}', ""), marks)?;
        let (turns, degrees) = turns_and_degrees(before, spec.decimals);
        Some(if self == Part::Turns { n * 360.0 + degrees } else { turns * 360.0 + n })
    }
}

/// A drag of a number under way.
#[derive(Clone, Copy)]
struct Press {
    origin: Pos2,
    old: f64,
    moved: bool,
    began: bool,
}

/// A number being typed.
#[derive(Clone)]
struct Typing {
    text: String,
    before: f64,
    began: bool,
    /// The last frame the field was shown.
    seen: u64,
    fresh: bool,
}

/// An angle's two parts, told apart under its id.
const TURNS: &str = "turns";
const DEGREES: &str = "degrees";
/// The room an angle's part typed into has at least, for its field.
const FIELDS: [f32; 2] = [36.0, 44.0];
/// The grey of what is no number: a unit, an angle's "x" and "°", the comma between two values.
pub const UNIT: u32 = 0xA8A8A8;

/// That grey, where the number can be changed or not.
pub fn unit_ink(enabled: bool) -> Color32 {
    hex(if enabled { UNIT } else { 0x555555 })
}

/// The width `value` is written in.
pub fn text_width(ui: &egui::Ui, value: f64, spec: &Num) -> f32 {
    let wide = |text: String| ui.painter().layout_no_wrap(text, spec.font(), Color32::PLACEHOLDER).size().x;
    if spec.angle {
        spec.pieces(value, decimal_mark()).into_iter().map(wide).sum()
    } else {
        let (number, unit) = spec.whole(value);
        wide(number) + wide(unit.to_string())
    }
}

fn being_typed(ui: &egui::Ui, id: Id) -> bool {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data(|d| d.get_temp::<Typing>(id.with("typing"))).is_some_and(|t| frame.saturating_sub(t.seen) <= 1)
}

/// Whether the number of `id` is being typed into.
pub fn typing(ui: &egui::Ui, id: Id) -> bool {
    [id, id.with(TURNS), id.with(DEGREES)].into_iter().any(|part| being_typed(ui, part))
}

/// A number in the layout; `salt` tells it from another.
pub fn number(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, value: &mut f64, spec: &Num) -> Edit {
    let width = spec.width.unwrap_or(if spec.boxed { 120.0 } else { 96.0 });
    let height = small::pick(28.0, if spec.boxed { 22.0 } else { 18.0 });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.min(ui.available_width().max(24.0)), height), Sense::hover());
    let id = ui.scope_id().with(("params number", salt));
    number_at(ui, rect, id, value, spec)
}

/// A number filling `rect`.
pub fn number_at(ui: &mut egui::Ui, rect: Rect, id: Id, value: &mut f64, spec: &Num) -> Edit {
    if spec.angle {
        return angle_at(ui, rect, id, value, spec);
    }
    let (edit, lit) = press(ui, Part::Whole, rect, rect, id, value, spec);
    if let Some(lit) = lit {
        paint(ui, rect, *value, spec, lit);
    }
    edit
}

/// An angle filling `rect`, "0x+0,0°": the turns (with their "x") and the
/// degrees (with their "°") each pressed, dragged and typed on its own.
fn angle_at(ui: &mut egui::Ui, rect: Rect, id: Id, value: &mut f64, spec: &Num) -> Edit {
    let ids = [id.with(TURNS), id.with(DEGREES)];
    let mark = decimal_mark();
    let wide = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_string(), spec.font(), Color32::PLACEHOLDER).size().x;
    // What each part's number and mark take; one typed into has room for its field.
    let pieces = spec.pieces(*value, mark);
    let numbers: [f32; 2] = std::array::from_fn(|k| {
        let own = wide(ui, &pieces[2 * k]);
        if being_typed(ui, ids[k]) {
            own.max(FIELDS[k])
        } else {
            own
        }
    });
    let units = [wide(ui, &pieces[1]), wide(ui, &pieces[3])];
    let total = numbers[0] + units[0] + numbers[1] + units[1];
    let start = if spec.boxed || spec.centred { (rect.center().x - total / 2.0).max(rect.left()) } else { rect.left() };
    if spec.boxed {
        boxed(ui, rect, ui.is_enabled() && ui.rect_contains_pointer(rect));
    }

    let mut edit = Edit::default();
    let mut lit = [None; 2];
    let middle = start + numbers[0] + units[0];
    // The part typed into first: what it takes is in before the other starts. (Turns that are
    // not written are there for as long as they are changed.)
    let turns = !pieces[0].is_empty() || being_typed(ui, ids[0]) || ui.data(|d| d.get_temp::<Press>(ids[0].with("press"))).is_some();
    let order: &[usize] = if !turns { &[1] } else if being_typed(ui, ids[1]) { &[1, 0] } else { &[0, 1] };
    for &k in order {
        let (x, part) = if k == 0 { (start, Part::Turns) } else { (middle, Part::Degrees) };
        let end = x + numbers[k] + units[k];
        // The turns take what is before them, the degrees what is after.
        let hit = if k == 0 { Rect::from_x_y_ranges(rect.left()..=end, rect.y_range()) } else { Rect::from_x_y_ranges(x..=rect.right().max(end), rect.y_range()) };
        let field = Rect::from_x_y_ranges(x..=x + numbers[k], rect.y_range());
        let (did, shown) = press(ui, part, hit, field, ids[k], value, spec);
        edit.merge(did);
        lit[k] = shown;
    }

    // Written after both, so what one does shows in the other at once.
    let painter = ui.painter_at(rect);
    let enabled = ui.is_enabled();
    let pieces = spec.pieces(*value, mark);
    let grey = unit_ink(enabled);
    let mut x = start;
    for k in 0..2 {
        x += match lit[k] {
            Some(lit) => text_at(&painter, x, rect, &pieces[2 * k], spec.font(), ink(spec, enabled, lit)),
            // Its field stands there.
            None => numbers[k],
        };
        x += text_at(&painter, x, rect, &pieces[2 * k + 1], spec.font(), grey);
    }
    edit
}

/// The frame a number was last being typed into.
fn typed_at() -> Id {
    Id::unique("a number typed into")
}

/// This frame's Escape, kept for the number typed into.
fn escaped() -> Id {
    Id::unique("a number's Escape")
}

/// Escape while a number is typed into is that number's alone, as ScrubSpin
/// eats it: taken off the input before egui lets go of the field and before the
/// window's Escape, or a dialog's Cancel, can answer it too.
pub fn keep_escape(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let typing = ctx.data(|d| d.get_temp::<u64>(typed_at())).is_some_and(|at| ctx.cumulative_frame_nr() <= at + 1);
    let mut taken = false;
    if typing {
        raw.events.retain(|e| match e {
            egui::Event::Key { key: Key::Escape, pressed, .. } => {
                taken |= *pressed;
                false
            }
            _ => true,
        });
    }
    ctx.data_mut(|d| d.insert_temp(escaped(), taken));
}

/// Where the numbers of a frame stand, for Tab to go from one to the next.
#[derive(Clone, Default)]
struct Standing {
    frame: u64,
    now: Vec<Stand>,
    /// Those of the frame before, all of them.
    before: Vec<Stand>,
}

/// One of them: its field, its place, and the room of its panel.
#[derive(Clone, Copy)]
struct Stand {
    typing: Id,
    at: Pos2,
    room: Rect,
}

fn standing() -> Id {
    Id::unique("where the numbers stand")
}

/// The number that Tab went to, typed into from the next frame on.
fn gone_to() -> Id {
    Id::unique("the number Tab went to")
}

/// The number of `typing_id` stands in the middle of `hit` this frame.
fn stands(ui: &egui::Ui, typing_id: Id, hit: Rect) {
    let frame = ui.ctx().cumulative_frame_nr();
    let room = ui.clip_rect();
    ui.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Standing>(standing());
        if all.frame != frame {
            all.before = std::mem::take(&mut all.now);
            all.frame = frame;
        }
        all.now.push(Stand { typing: typing_id, at: hit.center(), room });
    });
}

/// The number after that of `typing_id` (or `back`, before it) as its panel is read: along
/// its line, then down.
fn next_to(ui: &egui::Ui, typing_id: Id, back: bool) -> Option<Id> {
    let all = ui.data(|d| d.get_temp::<Standing>(standing()))?;
    let own = *all.before.iter().find(|s| s.typing == typing_id)?;
    let mut panel: Vec<Stand> = all.before.into_iter().filter(|s| s.room == own.room && s.room.contains(s.at)).collect();
    panel.sort_by(|a, b| a.at.y.round().total_cmp(&b.at.y.round()).then(a.at.x.total_cmp(&b.at.x)));
    let at = panel.iter().position(|s| s.typing == typing_id)?;
    let to = if back { at.checked_sub(1)? } else { at + 1 };
    panel.get(to).map(|s| s.typing)
}

/// Whether Tab has just come to the field of `typing_id`.
fn come_to(ui: &egui::Ui, typing_id: Id) -> bool {
    let frame = ui.ctx().cumulative_frame_nr();
    let come = ui.data(|d| d.get_temp::<(Id, u64)>(gone_to())).is_some_and(|(to, at)| to == typing_id && frame <= at + 1);
    if come {
        ui.data_mut(|d| d.remove::<(Id, u64)>(gone_to()));
    }
    come
}

/// Tab pressed this frame, and whether it goes back.
fn tabbed(ui: &egui::Ui) -> Option<bool> {
    ui.input(|i| (i.key_pressed(Key::Tab) && !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt).then_some(i.modifiers.shift))
}

/// Tab goes on from the field of `typing_id` to the one after it, or `back` to the one before.
fn go_on(ui: &egui::Ui, typing_id: Id, back: bool) {
    if let Some(to) = next_to(ui, typing_id, back) {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|d| d.insert_temp(gone_to(), (to, frame)));
    }
}

/// Escape pressed this frame, kept for what is typed into or not.
fn escape_pressed(ui: &egui::Ui) -> bool {
    ui.input(|i| i.key_pressed(Key::Escape)) || ui.data(|d| d.get_temp::<bool>(escaped())) == Some(true)
}

/// A field at `at` that holds no number but stands among them (a colour's hex) is one Tab goes
/// through as well: whether it has just come to it.
pub fn tab_stop(ui: &egui::Ui, id: Id, at: Rect) -> bool {
    stands(ui, id, at);
    come_to(ui, id)
}

/// How the typing into such a field ends, asked every frame of it: its Escape is its own, and
/// Tab goes on to the next number. `Some(true)` when what was there before is to come back.
pub fn typed_out(ui: &egui::Ui, id: Id) -> Option<bool> {
    let escape = escape_pressed(ui);
    let tab = tabbed(ui).filter(|_| !escape);
    if let Some(back) = tab {
        go_on(ui, id, back);
    }
    let over = escape || tab.is_some();
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| {
        if over {
            d.remove::<u64>(typed_at());
        } else {
            d.insert_temp(typed_at(), frame);
        }
    });
    over.then_some(escape)
}

/// Press, drag and typing of `part` of a number: pressed on `hit`, typed into
/// in `field`. With it, whether it is lit (under the pointer or dragged);
/// `None` while it is typed into, its field being drawn.
fn press(ui: &mut egui::Ui, part: Part, hit: Rect, field: Rect, id: Id, value: &mut f64, spec: &Num) -> (Edit, Option<bool>) {
    let mut edit = Edit::default();
    let typing_id = id.with("typing");
    let frame = ui.ctx().cumulative_frame_nr();
    if ui.is_enabled() && !spec.spin {
        stands(ui, typing_id, hit);
    }
    if let Some(mut typing) = ui.data(|d| d.get_temp::<Typing>(typing_id)) {
        // Left behind (the panel showed something else meanwhile): forgotten.
        if frame.saturating_sub(typing.seen) <= 1 {
            typing.seen = frame;
            edit.merge(type_in(ui, part, field, typing_id, value, spec, typing));
            return (edit, None);
        }
        ui.data_mut(|d| d.remove::<Typing>(typing_id));
    }

    let enabled = ui.is_enabled();
    let response = ui.interact(hit, id, Sense::click_and_drag());
    let press_id = id.with("press");
    let press = ui.data(|d| d.get_temp::<Press>(press_id));
    let held = enabled && response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let went = small::way(ui, id, held);
    let mut type_now = false;
    if held {
        let mut p = press.unwrap_or_else(|| Press { origin: ui.input(|i| i.pointer.press_origin()).unwrap_or(hit.center()), old: *value, moved: false, began: false });
        if let Some(at) = ui.input(|i| i.pointer.latest_pos()) {
            let by = match went {
                // A finger changes it from side to side: up or down it pushes the panel.
                Some((way, from)) => {
                    p.moved |= way != Way::Still;
                    (way == Way::Across).then(|| at.x - from.x)
                }
                None => {
                    let delta = at - p.origin;
                    p.moved |= delta.length() > 3.0;
                    p.moved.then(|| delta.x - delta.y)
                }
            };
            if let Some(by) = by {
                let next = part.dragged(spec, p.old, f64::from(by), ui.input(|i| i.modifiers.shift));
                if next != *value {
                    edit.began |= !p.began;
                    p.began = true;
                    *value = next;
                    edit.changed = true;
                }
            }
        }
        ui.data_mut(|d| d.insert_temp(press_id, p));
        ui.ctx().set_cursor_icon(spec.cursor());
    } else if let Some(p) = press {
        ui.data_mut(|d| d.remove::<Press>(press_id));
        edit.ended |= p.began;
        type_now = !p.moved;
    } else {
        // Pressed and let go within one frame, or come to with Tab.
        type_now = enabled && (response.clicked() || come_to(ui, typing_id));
    }
    if type_now {
        start_typing(ui, part, typing_id, *value, spec);
    }

    let lit = enabled && (response.hovered() || held);
    let response = response.on_hover_cursor(spec.cursor());
    if !spec.tip.is_empty() {
        response.on_hover_text(spec.tip);
    }
    (edit, Some(lit))
}

/// The field a number is typed into: Enter or a click elsewhere takes it,
/// Tab too and goes on to the next (back with Shift), Escape puts the old
/// value back.
fn type_in(ui: &mut egui::Ui, part: Part, rect: Rect, typing_id: Id, value: &mut f64, spec: &Num, mut typing: Typing) -> Edit {
    let mut edit = Edit::default();
    let field_id = typing_id.with("field");
    if theme::classic() {
        // Whatever kind of number it is, a box while it is typed into.
        let height = rect.height().min(18.0);
        let at = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), height)).expand2(Vec2::new(2.0, 0.0));
        theme::field_box(ui.painter(), at, true);
    } else if spec.boxed {
        ui.painter().rect(rect, 3.0, hex(0x181818), Stroke::new(1.0, hex(0x2D8CFF)), StrokeKind::Inside);
    } else if spec.dialog {
        ui.painter().rect_filled(rect, 3.0, hex(0x141517));
    }
    let mut text = typing.text.clone();
    let field = egui::TextEdit::singleline(&mut text)
        .id(field_id)
        .font(spec.font())
        .frame(Frame::NONE)
        .margin(Margin::ZERO)
        .text_color(hex(if spec.dialog { 0xFFFFFF } else { 0x59A5FF }))
        .desired_width(rect.width())
        .lock_focus(!spec.spin)
        .align(if spec.boxed || spec.centred { Align2::CENTER_CENTER } else { Align2::LEFT_CENTER });
    // (A line of the Timeline is lower than what is pressed elsewhere: the field would hang out
    // of it, with what is typed under its middle.)
    let own = ui.spacing().interact_size.y;
    if own > rect.height() {
        ui.spacing_mut().interact_size.y = rect.height();
    }
    let response = ui.put(rect, field);
    if ui.spacing().interact_size.y != own {
        ui.spacing_mut().interact_size.y = own;
    }
    let fresh = typing.fresh;
    if fresh {
        typing.fresh = false;
        response.request_focus();
        let mut state = egui::TextEdit::load_state(ui.ctx(), field_id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
        egui::TextEdit::store_state(ui.ctx(), field_id, state);
    }
    crate::touch::a_number(&response);
    let mut set = |v: f64, typing: &mut Typing, edit: &mut Edit| {
        if v != *value {
            edit.began |= !typing.began;
            typing.began = true;
            *value = v;
            edit.changed = true;
        }
    };
    if response.changed() {
        typing.text = text.clone();
        // Live as it is typed, once what is there is a number in range.
        if let Some(v) = part.read(spec, &text, typing.before, marks()).filter(|&v| v >= spec.min && v <= spec.max) {
            set(spec.fit(v), &mut typing, &mut edit);
        }
    }
    let escape = escape_pressed(ui);
    let tab = tabbed(ui).filter(|_| !spec.spin);
    let over = !fresh && (escape || tab.is_some() || response.lost_focus() || response.clicked_elsewhere() || !response.has_focus());
    if over {
        // (What it began with stands for the value it had, past the places written too.)
        let to = if escape || typing.text == part.typed_text(spec, typing.before, decimal_mark()) {
            Some(typing.before)
        } else {
            part.read(spec, &typing.text, typing.before, marks()).map(|v| spec.fit(v))
        };
        if let Some(v) = to {
            set(v, &mut typing, &mut edit);
        }
        edit.ended |= typing.began;
        response.surrender_focus();
        ui.data_mut(|d| {
            d.remove::<Typing>(typing_id);
            d.remove::<u64>(typed_at());
        });
        if let Some(back) = tab.filter(|_| !escape) {
            go_on(ui, typing_id, back);
        }
        ui.ctx().request_repaint();
    } else {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|d| {
            d.insert_temp(typing_id, typing);
            if !spec.spin {
                d.insert_temp(typed_at(), frame);
            }
        });
    }
    edit
}

/// `part` of a number set to be typed into, all of it selected.
fn start_typing(ui: &egui::Ui, part: Part, typing_id: Id, value: f64, spec: &Num) {
    let text = part.typed_text(spec, value, decimal_mark());
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| {
        d.insert_temp(typing_id, Typing { text, before: value, began: false, seen: frame, fresh: true });
        if !spec.spin {
            d.insert_temp(typed_at(), frame);
        }
    });
    ui.ctx().request_repaint();
}

/// A number in a dialog (polishWavyDialog's ValueDrag on a QSpinBox or a
/// QDoubleSpinBox): the blue value without a box, as wide as its longest,
/// dragged right or up to change it -- a step a pixel, a tenth with Shift --
/// and clicked to type it. Set up as egui's DragValue is.
pub struct DialogNumber<'a> {
    /// The value, read and (given one) written.
    value: Box<dyn FnMut(Option<f64>) -> f64 + 'a>,
    min: f64,
    max: f64,
    step: f64,
    decimals: usize,
    suffix: String,
    special: &'a str,
    first: bool,
}

impl<'a> DialogNumber<'a> {
    pub fn new<N: egui::emath::Numeric>(value: &'a mut N) -> Self {
        let decimals = if N::INTEGRAL { 0 } else { 2 };
        let value = Box::new(move |new: Option<f64>| {
            if let Some(v) = new {
                *value = N::from_f64(v);
            }
            value.to_f64()
        });
        Self { value, min: N::MIN.to_f64(), max: N::MAX.to_f64(), step: 1.0, decimals, suffix: String::new(), special: "", first: false }
    }

    pub fn range<R: egui::emath::Numeric>(mut self, range: std::ops::RangeInclusive<R>) -> Self {
        self.min = range.start().to_f64();
        self.max = range.end().to_f64();
        self
    }

    /// The places kept and written (QDoubleSpinBox::setDecimals).
    pub fn fixed_decimals(mut self, places: usize) -> Self {
        self.decimals = places;
        self
    }

    /// As [`DialogNumber::fixed_decimals`]: a spin box writes all of them.
    pub fn max_decimals(self, places: usize) -> Self {
        self.fixed_decimals(places)
    }

    /// What a pixel of drag adds (singleStep), 1 unless said.
    pub fn speed(mut self, step: impl Into<f64>) -> Self {
        self.step = step.into();
        self
    }

    pub fn suffix(mut self, suffix: impl ToString) -> Self {
        self.suffix = suffix.to_string();
        self
    }

    /// Written instead of the number at its minimum (setSpecialValueText).
    pub fn special(mut self, text: &'a str) -> Self {
        self.special = text;
        self
    }

    /// Typed into, all selected, as the dialog comes up (askWavyNumber).
    pub fn first(mut self) -> Self {
        self.first = true;
        self
    }
}

impl egui::Widget for DialogNumber<'_> {
    fn ui(mut self, ui: &mut egui::Ui) -> egui::Response {
        let spec = Num {
            step: self.step,
            decimals: self.decimals,
            suffix: &self.suffix,
            special: self.special,
            dialog: true,
            spin: true,
            tip: "",
            ..Num::new(self.min, self.max)
        };
        // As wide as its longest number, 40 at least.
        let longest = text_width(ui, spec.min, &spec).max(text_width(ui, spec.max, &spec));
        let width = (longest + 10.0).clamp(40.0, 220.0);
        let (rect, mut response) = ui.allocate_exact_size(Vec2::new(width, ui.spacing().interact_size.y), Sense::hover());
        let held = (self.value)(None);
        // Kept as a spin box keeps what it is given: in range, to its places.
        let mut value = spec.fit(held);
        let id = response.id.with("number");
        if self.first && crate::modal::first_field(ui) {
            start_typing(ui, Part::Whole, id.with("typing"), value, &spec);
        }
        let edit = number_at(ui, rect, id, &mut value, &spec);
        if value != held {
            (self.value)(Some(value));
        }
        if edit.changed {
            response.mark_changed();
        }
        response
    }
}

/// The colour a number is written in.
fn ink(spec: &Num, enabled: bool, lit: bool) -> Color32 {
    hex(match spec.ink {
        _ if !enabled => 0x555555,
        Some(own) => own,
        None if !lit => 0x2D8CFF,
        None if spec.strong => 0x52A5FF,
        None => 0x59A5FF,
    })
}

/// The box of a panel page's number.
fn boxed(ui: &egui::Ui, rect: Rect, lit: bool) {
    // No dark box behind a value on Classic.
    if theme::classic() {
        return;
    }
    let (fill, edge) = if lit { (0x222222, 0x404040) } else { (0x181818, 0x303030) };
    ui.painter_at(rect).rect(rect, 3.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
}

/// `text` from `x` on, level with `rect`'s middle; its width.
fn text_at(painter: &Painter, x: f32, rect: Rect, text: &str, font: FontId, ink: Color32) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), font, ink);
    let size = galley.size();
    painter.galley(Pos2::new(x, rect.center().y - size.y / 2.0), galley, ink);
    size.x
}

fn paint(ui: &egui::Ui, rect: Rect, value: f64, spec: &Num, lit: bool) {
    let painter = ui.painter_at(rect);
    let enabled = ui.is_enabled();
    let ink = ink(spec, enabled, lit);
    let (number, unit) = spec.whole(value);
    if spec.boxed {
        boxed(ui, rect, lit);
    }
    let wide = text_width(ui, value, spec);
    let left = if spec.boxed {
        rect.center().x - wide / 2.0
    } else if spec.centred {
        (rect.center().x - wide / 2.0).max(rect.left())
    } else {
        rect.left()
    };
    let x = left + text_at(&painter, left, rect, &number, spec.font(), ink);
    if !unit.is_empty() {
        text_at(&painter, x, rect, unit, spec.font(), unit_ink(enabled));
    }
    if spec.boxed {
        value_bar(&painter, rect, value, spec, enabled);
    }
}

/// ValueBar: along the bottom of a number with a span a person can take in,
/// where it sits, filled from nought.
fn value_bar(painter: &Painter, rect: Rect, value: f64, spec: &Num, enabled: bool) {
    let (low, high) = (spec.min, spec.max);
    if theme::classic() || !(high > low && high - low <= 400.0 && low.abs() <= 400.0 && high.abs() <= 400.0) {
        return;
    }
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 3.0, rect.bottom() - 3.0), Vec2::new((rect.width() - 6.0).max(0.0), 2.0));
    painter.rect_filled(bar, 0.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22));
    let at = |v: f64| (((v - low) / (high - low)).clamp(0.0, 1.0) as f32 * bar.width()).round();
    let (zero, here) = (at(0.0), at(value));
    let (from, to) = (zero.min(here), zero.max(here));
    let filled = Rect::from_min_size(Pos2::new(bar.left() + from, bar.top()), Vec2::new((to - from).max(1.0), bar.height()));
    painter.rect_filled(filled, 0.0, Color32::from_rgba_unmultiplied(0, 212, 160, if enabled { 210 } else { 90 }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, finger, moved, Bench};
    use eframe::egui::{Event, Modifiers};

    /// On a phone a finger on a number changes it from side to side, and up and down pushes
    /// the panel it is in, the number as it was; a touch is for typing. The same on a slider,
    /// but a touch, which would make it jump, does nothing.
    #[test]
    fn a_finger_on_a_number_or_a_slider_goes_across_or_along() {
        let _phone = small::Phone::new();
        let at = Pos2::new(30.0, 114.0);
        for slides in [false, true] {
            for (by, changes, pushes) in [(Vec2::new(40.0, 4.0), true, false), (Vec2::new(4.0, -60.0), false, true), (Vec2::ZERO, false, false)] {
                let (mut bench, mut value, mut offset, mut typed) = (Bench::new(), 50.0, 0.0, false);
                for events in std::iter::once(Vec::new()).chain(finger(at, by)) {
                    bench.frame(events, |ui| {
                        let shown = egui::ScrollArea::vertical().animated(false).show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            ui.add_space(100.0);
                            if slides {
                                crate::params::slider(ui, "one", &mut value, (0.0, 100.0), 1.0, crate::params::SliderLook::PLAIN);
                            } else {
                                number(ui, "one", &mut value, &Num::new(0.0, 100.0));
                            }
                            ui.add_space(1000.0);
                        });
                        offset = shown.state.offset().y;
                        typed = ui.ctx().text_edit_focused();
                    });
                }
                assert_eq!((value != 50.0, offset > 20.0), (changes, pushes), "{slides} {by:?}: {value}, pushed by {offset}");
                assert_eq!(typed, !slides && by == Vec2::ZERO, "{slides} {by:?}");
            }
        }
    }

    #[test]
    fn numbers_are_written_as_qt_does_and_read_with_either_sign() {
        let n = Num::new(-100000.0, 100000.0);
        assert_eq!(n.text(0.0, ','), "0,00");
        assert_eq!(n.text(-0.0001, ','), "0,00");
        assert_eq!(Num::new(-1e3, 1e3).decimals(3).text(1.0, '.'), "1.000");
        assert_eq!(n.read("1.234,5", (',', '.')), Some(1234.5));
        // A point where the comma is the decimal sign is a thousands sign only
        // before three more, and never after a nought; the other way about too.
        for (marks, decimal, group) in [((',', '.'), ',', '.'), (('.', ','), '.', ',')] {
            let read = |text: &str| n.read(&text.replace('d', &decimal.to_string()).replace('g', &group.to_string()), marks);
            assert_eq!((read("1g5"), read("0g5"), read("-0g125"), read("g5")), (Some(1.5), Some(0.5), Some(-0.125), Some(0.5)), "{marks:?}");
            assert_eq!((read("1g234"), read("1g234d5"), read("12g345g678")), (Some(1234.0), Some(1234.5), Some(12_345_678.0)), "{marks:?}");
            assert_eq!((read("-12d25"), read(" 2d5 ")), (Some(-12.25), Some(2.5)), "{marks:?}");
            assert_eq!((read("1g2g3"), read("1g23d4"), read("abc"), read("g"), read("d"), read("")), (None, None, None, None, None, None), "{marks:?}");
            assert_eq!((read("(1+2)*0g5"), read("3/1g5")), (Some(1.5), Some(2.0)), "{marks:?}");
        }
        assert_eq!(Num::new(0.0, 100.0).fit(100.004), 100.0);
        assert_eq!(n.fit(1.0049), 1.0);
    }

    #[test]
    fn a_timeline_value_is_typed_with_a_comma_or_a_point() {
        let read = |text| value_with_unit(text, (',', '.'));
        assert_eq!(read("100,5 %"), Some(100.5));
        assert_eq!(read("100.5"), Some(100.5));
        assert_eq!(read("1.234,5 px"), Some(1234.5));
        assert_eq!(read("+3,00 dB"), Some(3.0));
        assert_eq!(read("-\u{221e} dB"), None);
        assert_eq!(read("abc"), None);
        assert_eq!(fixed(-0.04, 1, ','), "0,0");
    }

    /// "+=10" and its like go from what the field held: into an angle's turns,
    /// whole ones; anything else is read as it always was.
    #[test]
    fn a_change_is_typed_for_a_value() {
        let marks = ('.', ',');
        let from = |text, before| from_before(text, before, 1.0, marks);
        assert_eq!((from("+=10", 5.0), from("-= 2.5 px", 5.0), from("*=2", 5.0), from("/=2", 5.0)), (Some(15.0), Some(2.5), Some(10.0), Some(2.5)));
        assert_eq!((from("+=10/4", 5.0), from("/=0", 5.0), from("+=", 5.0), from("+10", 5.0), from("=10", 5.0), from("", 5.0)), (Some(7.5), None, None, None, None, None));
        let angle = Num::new(-36000.0, 36000.0).angle();
        assert_eq!(Part::Degrees.read(&angle, "+=45\u{00B0}", 405.0, marks), Some(450.0));
        assert_eq!(Part::Turns.read(&angle, "+=1", 405.0, marks), Some(765.0));
        assert_eq!(typed_over("7", 5.0), Some(7.0));
    }

    /// A sum typed for a value is worked out, as After Effects does: a
    /// comma or a point for the decimal sign, units left off; anything else,
    /// or a sum with no end, is no value.
    #[test]
    fn a_sum_is_typed_for_a_value() {
        let comma = |text| value_with_unit(text, (',', '.'));
        assert_eq!(comma("1920/2"), Some(960.0));
        assert_eq!(comma("(100 + 20) * 1,5"), Some(180.0));
        assert_eq!(comma("100 - 2.5 * 2"), Some(95.0));
        assert_eq!(comma("-5*2"), Some(-10.0));
        assert_eq!(comma("50 + 25 %"), Some(75.0));
        assert_eq!(comma("1.920/2"), Some(960.0), "grouped thousands, as the panels read them");
        assert_eq!(comma("2e3"), Some(2000.0));
        assert_eq!(comma("1/0"), None);
        assert_eq!(comma("(1+2"), None);
        assert_eq!(comma("12 + abc"), None);
        let point = |text| value_with_unit(text, ('.', ','));
        assert_eq!(point("3.5*2"), Some(7.0));
        assert_eq!(Num::new(-1000.0, 1000.0).read("640/2+10", ('.', ',')), Some(330.0));
    }

    #[test]
    fn an_angle_is_written_as_after_effects_writes_it() {
        let a = Num::new(-36000.0, 36000.0).angle();
        assert_eq!(a.text(0.0, ','), "0x+0,0\u{00B0}");
        assert_eq!(a.text(450.26, '.'), "1x+90.3\u{00B0}");
        assert_eq!(a.text(-45.5, ','), "0x-45,5\u{00B0}");
        assert_eq!(a.text(-450.0, ','), "-1x-90,0\u{00B0}");
        assert_eq!(a.text(-360.0, ','), "-1x+0,0\u{00B0}");
        assert_eq!(a.text(359.96, ','), "1x+0,0\u{00B0}");
        assert_eq!(a.text(-0.04, ','), "0x+0,0\u{00B0}");
        // Typed into, each part has every place kept.
        assert_eq!(Part::Turns.typed_text(&a, 405.25, ','), "1");
        assert_eq!(Part::Degrees.typed_text(&a, 405.25, ','), "45,25");
        assert_eq!(Part::Degrees.typed_text(&a, -45.0, ','), "-45,0", "no more noughts than are written");
        let marks = (',', '.');
        assert_eq!(Part::Turns.read(&a, "2", 405.25, marks), Some(765.25));
        assert_eq!(Part::Degrees.read(&a, "90,5", 405.25, marks), Some(450.5));
        assert_eq!(Part::Degrees.read(&a, "1x+90,0\u{00B0}", 0.0, marks), Some(450.0));
        assert_eq!(Part::Turns.read(&a, "-1x - 10.5", 0.0, marks), Some(-370.5));
        assert_eq!(Part::Degrees.read(&a, "45 deg", 360.0, marks), Some(405.0));
        assert_eq!(Part::Degrees.read(&a, "x", 360.0, marks), None);
        // A turn every eight pixels, as many as the range has room for.
        assert_eq!(Part::Turns.dragged(&a, 45.0, 17.0, false), 765.0);
        assert_eq!(Part::Turns.dragged(&Num::new(-360.0, 360.0).angle(), 45.0, 80.0, false), 45.0);
        assert_eq!(Part::Degrees.dragged(&a, 45.0, 10.0, true), 46.0);
        assert!(a.goes_round() && !Num::new(0.0, 360.0).goes_round() && !Num::new(-90.0, 90.0).goes_round());
    }

    #[test]
    fn an_angle_takes_its_turns_and_its_degrees_apart() {
        let spec = Num::new(-36000.0, 36000.0).angle();
        let mut bench = Bench::new();
        let mut value = 30.0;
        let mut frame = |events: Vec<Event>, value: &mut f64| {
            bench.frame(events, |ui| {
                let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0));
                number_at(ui, at, Id::unique("a"), value, &spec);
            });
        };
        let mut drag = |from: f32, to: f32, value: &mut f64| {
            frame(vec![], value);
            frame(vec![moved(from, 19.0)], value);
            frame(vec![button(from, 19.0, true)], value);
            frame(vec![moved(to, 19.0)], value);
            frame(vec![button(to, 19.0, false)], value);
        };
        // The degrees, past their text.
        drag(60.0, 80.0, &mut value);
        assert_eq!(value, 50.0);
        // The turns, at their number.
        drag(12.0, 28.0, &mut value);
        assert_eq!(value, 770.0);
        // A click on the turns types them: -1 of them, the degrees kept.
        drag(12.0, 12.0, &mut value);
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        frame(vec![Event::Text("-1".into())], &mut value);
        frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], &mut value);
        frame(vec![], &mut value);
        assert_eq!(value, -310.0);
        // Degrees typed, then a click on the turns: both are kept.
        frame(vec![moved(60.0, 19.0)], &mut value);
        frame(vec![button(60.0, 19.0, true)], &mut value);
        frame(vec![button(60.0, 19.0, false)], &mut value);
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        frame(vec![Event::Text("90".into())], &mut value);
        frame(vec![moved(12.0, 19.0)], &mut value);
        frame(vec![button(12.0, 19.0, true)], &mut value);
        frame(vec![button(12.0, 19.0, false)], &mut value);
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        frame(vec![Event::Text("2".into())], &mut value);
        frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], &mut value);
        frame(vec![], &mut value);
        assert_eq!(value, 810.0);
    }

    /// Dragged right and up it goes up, a tenth as fast with Shift, in one edit
    /// that begins at its first change and ends on release.
    #[test]
    fn a_drag_raises_the_value_as_one_edit() {
        let spec = Num::new(-1000.0, 1000.0);
        let mut bench = Bench::new();
        let mut value = 10.0;
        let mut edits = Vec::new();
        let mut frame = |events: Vec<Event>, value: &mut f64, edits: &mut Vec<Edit>| {
            bench.frame(events, |ui| {
                let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0));
                let e = number_at(ui, at, Id::unique("n"), value, &spec);
                if e != Edit::default() {
                    edits.push(e);
                }
            });
        };
        frame(vec![], &mut value, &mut edits);
        frame(vec![moved(20.0, 19.0)], &mut value, &mut edits);
        frame(vec![button(20.0, 19.0, true)], &mut value, &mut edits);
        // Under three pixels it is still a click in the making.
        frame(vec![moved(22.0, 19.0)], &mut value, &mut edits);
        assert_eq!(value, 10.0);
        frame(vec![moved(50.0, 19.0)], &mut value, &mut edits);
        assert_eq!(value, 40.0);
        frame(vec![moved(50.0, 9.0)], &mut value, &mut edits);
        assert_eq!(value, 50.0);
        frame(vec![button(50.0, 9.0, false)], &mut value, &mut edits);
        assert_eq!(value, 50.0);
        assert_eq!(
            edits,
            vec![Edit { began: true, changed: true, ended: false }, Edit { began: false, changed: true, ended: false }, Edit { began: false, changed: false, ended: true }]
        );
    }

    /// The app takes Escape off the input while a number is typed into: the
    /// number puts its old value back, and nothing else sees the key.
    #[test]
    fn a_typed_numbers_escape_reaches_only_the_number() {
        let spec = Num::new(-1000.0, 1000.0);
        let mut bench = Bench::new();
        let ctx = bench.ctx.clone();
        let mut value = 10.0;
        let mut frame = |events: Vec<Event>, value: &mut f64| {
            let mut raw = egui::RawInput { events, ..Default::default() };
            keep_escape(&ctx, &mut raw);
            let mut seen = false;
            bench.frame(raw.events, |ui| {
                seen |= ui.input(|i| i.key_pressed(Key::Escape));
                let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0));
                number_at(ui, at, Id::unique("n"), value, &spec);
            });
            seen
        };
        let escape = || Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        frame(vec![], &mut value);
        frame(vec![moved(20.0, 19.0)], &mut value);
        frame(vec![button(20.0, 19.0, true)], &mut value);
        frame(vec![button(20.0, 19.0, false)], &mut value);
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        frame(vec![Event::Text("42".into())], &mut value);
        assert_eq!(value, 42.0);
        assert!(!frame(vec![escape()], &mut value), "nothing else is to see it");
        assert_eq!(value, 10.0);
        // Nothing typed into any more: Escape is everyone's again.
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        assert!(frame(vec![escape()], &mut value));
    }

    /// A dialog's number: a step of one a pixel unless said, and Escape typed
    /// into it reaches the dialog too, as with its spin boxes.
    #[test]
    fn a_dialog_number_drags_by_ones_and_lets_escape_through() {
        let mut bench = Bench::new();
        let ctx = bench.ctx.clone();
        let mut value = 5.0_f64;
        let mut frame = |events: Vec<Event>, value: &mut f64| {
            let mut raw = egui::RawInput { events, ..Default::default() };
            keep_escape(&ctx, &mut raw);
            let (mut escaped, mut at) = (false, Rect::NOTHING);
            bench.frame(raw.events, |ui| {
                escaped |= ui.input(|i| i.key_pressed(Key::Escape));
                at = ui.add(DialogNumber::new(value).range(0.0..=100.0).suffix(" px")).rect;
            });
            (escaped, at)
        };
        let at = frame(vec![], &mut value).1.center();
        frame(vec![moved(at.x, at.y)], &mut value);
        frame(vec![button(at.x, at.y, true)], &mut value);
        frame(vec![moved(at.x + 20.0, at.y)], &mut value);
        frame(vec![button(at.x + 20.0, at.y, false)], &mut value);
        assert_eq!(value, 25.0);
        frame(vec![moved(at.x, at.y)], &mut value);
        frame(vec![button(at.x, at.y, true)], &mut value);
        frame(vec![button(at.x, at.y, false)], &mut value);
        frame(vec![], &mut value);
        frame(vec![], &mut value);
        frame(vec![Event::Text("42".into())], &mut value);
        assert_eq!(value, 42.0);
        let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert!(frame(vec![escape], &mut value).0, "the dialog sees it too");
        assert_eq!(value, 25.0);
    }

    /// Tab takes what is typed and goes on to the next number of the panel, as it is read and
    /// not as it is drawn, and with Shift to the one before. After the last there is none, and
    /// another panel's is not gone to.
    #[test]
    fn tab_goes_from_number_to_number() {
        let spec = Num::new(-1000.0, 1000.0).shown(1);
        let mut bench = Bench::new();
        let mut v = [1.0, 2.0, 3.0, 9.0];
        // The second of a line, its first, one under them, and another panel's.
        let places = [(60.0, 10.0), (10.0, 10.0), (10.0, 40.0), (210.0, 40.0)];
        let mut frame = |events: Vec<Event>, v: &mut [f64; 4]| {
            let mut typed = None;
            bench.frame(events, |ui| {
                for (k, (x, y)) in places.into_iter().enumerate() {
                    let panel = if k == 3 { 200.0..=400.0 } else { 0.0..=190.0 };
                    let id = Id::unique("n").with(k);
                    ui.set_clip_rect(Rect::from_x_y_ranges(panel, 0.0..=300.0));
                    number_at(ui, Rect::from_min_size(Pos2::new(x, y), Vec2::new(40.0, 18.0)), id, &mut v[k], &spec);
                    if typing(ui, id) {
                        typed = Some(k);
                    }
                }
            });
            typed
        };
        let tab = |modifiers| Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers };
        frame(vec![moved(20.0, 19.0)], &mut v);
        frame(vec![button(20.0, 19.0, true)], &mut v);
        frame(vec![button(20.0, 19.0, false)], &mut v);
        assert_eq!(frame(vec![], &mut v), Some(1));
        frame(vec![], &mut v);
        for (says, on, to) in [("5", Modifiers::NONE, Some(0)), ("6", Modifiers::NONE, Some(2)), ("7", Modifiers::SHIFT, Some(0)), ("8", Modifiers::NONE, Some(2)), ("9", Modifiers::NONE, None)] {
            frame(vec![Event::Text(says.into())], &mut v);
            frame(vec![Event::ModifiersChanged(on), tab(on)], &mut v);
            frame(vec![Event::ModifiersChanged(Modifiers::NONE)], &mut v);
            frame(vec![], &mut v);
            assert_eq!(frame(vec![], &mut v), to, "after {says}");
        }
        assert_eq!(v, [8.0, 5.0, 9.0, 9.0]);
    }

    /// Clicked and left with nothing typed, a number is what it was, also past the places it
    /// is written to; and what there is to type over has no more noughts than are written.
    #[test]
    fn a_number_left_as_it_was_is_not_rounded() {
        let spec = Num::new(-1000.0, 1000.0).decimals(3).shown(1);
        assert_eq!([540.0, 0.125, 2.5, 1.0 / 3.0].map(|v| spec.typed_text(v, '.')), ["540.0", "0.125", "2.5", "0.333"]);
        assert_eq!(Num::new(0.0, 9.0).decimals(2).shown(0).typed_text(4.0, ','), "4");
        let mut bench = Bench::new();
        let key = |k: Key| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        for over in [vec![key(Key::Enter)], vec![key(Key::Tab)], vec![moved(200.0, 200.0), button(200.0, 200.0, true)]] {
            let mut value = 1.0 / 3.0;
            let mut any = Edit::default();
            let mut frame = |events: Vec<Event>| {
                bench.frame(events, |ui| any.merge(number_at(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0)), Id::unique("n"), &mut value, &spec)));
            };
            frame(vec![moved(20.0, 19.0)]);
            frame(vec![button(20.0, 19.0, true)]);
            frame(vec![button(20.0, 19.0, false)]);
            frame(vec![]);
            frame(vec![]);
            frame(over);
            frame(vec![button(200.0, 200.0, false)]);
            frame(vec![]);
            assert_eq!((value, any), (1.0 / 3.0, Edit::default()));
        }
    }

    #[test]
    fn a_click_types_and_enter_takes_it_escape_puts_it_back() {
        let spec = Num::new(-1000.0, 1000.0);
        let mut bench = Bench::new();
        let mut value;
        let mut frame = |events: Vec<Event>, value: &mut f64| {
            bench.frame(events, |ui| {
                let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(96.0, 18.0));
                number_at(ui, at, Id::unique("n"), value, &spec);
            });
        };
        let key = |k: Key| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        for round in [Key::Enter, Key::Escape] {
            value = 10.0;
            frame(vec![], &mut value);
            frame(vec![moved(20.0, 19.0)], &mut value);
            frame(vec![button(20.0, 19.0, true)], &mut value);
            frame(vec![button(20.0, 19.0, false)], &mut value);
            frame(vec![], &mut value);
            frame(vec![], &mut value);
            // The whole number is selected: typing replaces it.
            frame(vec![Event::Text("42".into())], &mut value);
            assert_eq!(value, 42.0, "{round:?}: live as typed");
            frame(vec![key(round)], &mut value);
            frame(vec![], &mut value);
            assert_eq!(value, if round == Key::Enter { 42.0 } else { 10.0 }, "{round:?}");
        }
    }
}
