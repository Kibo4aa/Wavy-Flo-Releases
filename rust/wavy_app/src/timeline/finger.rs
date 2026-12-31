//! A layer's row on a phone. Beside the time there are five marks, each as broad as a finger:
//! the arrow that opens what is under the layer, and of the layer whether it is seen, alone
//! and heard, and what it hangs on. All else that is told of it is on its bar: what it is, its
//! name, and at the bar's end the switches 3D, Motion Blur and Matte. They stay in sight as
//! the bar is pushed along. Over a bar that is too short for them they take the whole row, all
//! rows alike, and the bar is a quiet field under them with its colour along its foot
//! ([`Tag`]).
//!
//! What one finger does to a bar goes by which layer is picked: the bar of that one is moved
//! and trimmed, and by its picture it is taken to another place among the layers. On all the
//! others it pushes the rows and the time along, so that nothing is moved in passing.
//!
//! In the Graph Editor there are no bars: the names stand beside the graph ([`Cols::names`]).

use super::*;

/// How many marks there are, each as broad as the others.
pub(super) const MARKS: f32 = 5.0;
/// The room before frame 0 and after the last one.
pub(super) const BEFORE_TIME: f32 = 7.0;
pub(super) const AFTER_TIME: f32 = 8.0;

/// The switches among the marks, in this order: after the arrow, and before what a layer
/// hangs on.
pub(super) const SWITCHES: [Switch; 3] = [Switch::Hide, Switch::Isolate, Switch::Audio];

// ---- Beside the time ----------------------------------------------------------------------

/// The hole a switch lies in, as the panels of a computer have them.
fn hole(painter: &egui::Painter, c: Pos2) {
    let shade = |a: u8| Color32::from_black_alpha(if theme::look() == theme::Look::Light { a / 6 } else { a });
    painter.rect(Rect::from_center_size(c, Vec2::new(19.0, ROW() - 4.0)), 1.5, shade(105), Stroke::new(1.0, shade(70)), StrokeKind::Inside);
}

/// The pick whip's coil: what a layer hangs on.
fn coil(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let turn = |k: usize| {
        let (angle, far) = (k as f32 * 0.42, 0.7 + k as f32 * 0.19);
        c + Vec2::new(angle.cos(), angle.sin()) * far
    };
    painter.add(Shape::line((0..=25).map(turn).collect(), Stroke::new(1.2, ink)));
}

/// What stands beside the time on layer `i`'s row.
pub(super) fn cells(s: &State, painter: &egui::Painter, cols: Cols, i: usize, top: f32, picked: bool) {
    let l = &s.scene.layers[i];
    if picked {
        painter.rect_filled(Rect::from_min_size(Pos2::new(cols.left, top), Vec2::new(cols.shown, ROW())), 0.0, theme::two(0x253548, 0x4E4E4E));
    }
    let faint = theme::two(0x5E5E68, 0x767676);
    let lit = theme::two(0xFFC94D, 0xE2AD49);
    let mid = top + ROW() / 2.0;
    let place = |x: f32| {
        hole(painter, Pos2::new(x, mid));
        Pos2::new(x, mid)
    };
    larger_arrow(painter, Pos2::new(cols.arrow(), mid), l.expanded, theme::hex(0xD0D0D0));
    // (A sound is not seen.)
    if l.kind != "audio" {
        let (c, seen) = (place(cols.switch(Switch::Hide)), shown_on(&s.scene, i, Switch::Hide));
        tlpaint::eye(painter, c.x, c.y, seen);
    }
    if l.group_id.is_empty() {
        let (c, alone) = (place(cols.switch(Switch::Isolate)), shown_on(&s.scene, i, Switch::Isolate));
        if alone {
            painter.circle_filled(c, 3.6, lit);
        } else {
            painter.circle_stroke(c, 3.0, Stroke::new(1.1, faint));
        }
    }
    if has_sound(&s.scene, i) {
        let (c, heard) = (place(cols.switch(Switch::Audio)), shown_on(&s.scene, i, Switch::Audio));
        tlpaint::speaker(painter, c.x, c.y, heard, if heard { theme::hex(0xE2E2E2) } else { faint });
    }
    if !l.is_structure() {
        let c = place(cols.parent() + cols.mark() / 2.0);
        coil(painter, c, if l.parent_id.is_empty() { faint } else { lit });
    }
}

/// What opens a layer's rows, large enough for a finger to be told by it.
fn larger_arrow(painter: &egui::Painter, c: Pos2, open: bool, ink: Color32) {
    let points = if open { [(-5.0, -2.8), (5.0, -2.8), (0.0, 4.0)] } else { [(-2.8, -5.0), (4.0, 0.0), (-2.8, 5.0)] };
    painter.add(Shape::convex_polygon(points.map(|(x, y)| c + Vec2::new(x, y)).to_vec(), ink, Stroke::NONE));
}

/// The marks' headings at the height `mid`, but for the eye's.
pub(super) fn heading(painter: &egui::Painter, cols: Cols, mid: f32) {
    let ink = theme::hex(0xC8C8D0);
    painter.circle_filled(Pos2::new(cols.switch(Switch::Isolate), mid), 3.2, ink);
    tlpaint::speaker(painter, cols.switch(Switch::Audio), mid, true, ink);
    coil(painter, Pos2::new(cols.parent() + cols.mark() / 2.0, mid), ink);
}

// ---- On the bar ---------------------------------------------------------------------------

/// What is touched there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    /// What it is: by this it is taken to another place among the layers.
    Picture,
    Name,
    /// There while it is locked.
    Lock,
    Three,
    Blur,
    Matte,
}

/// The switches at a bar's end.
const CHIPS: [Part; 3] = [Part::Three, Part::Blur, Part::Matte];

/// All that is on a layer's bar, or over it, and where.
pub(super) struct Tag {
    pub layer: usize,
    bar: Rect,
    /// Whether all of it is on the bar.
    pub inside: bool,
    /// How many Layer Struktur it is in.
    depth: usize,
    /// From left to right, each as it is touched: as high as the row, none over another.
    parts: Vec<(Part, Rect)>,
}

const PICTURE: f32 = 23.0;
const LOCK: f32 = 15.0;
/// How broad each of the switches is.
const CHIP: f32 = 25.0;
/// How far a layer within another stands in.
const DEEPER: f32 = 9.0;
/// What a bar's end keeps free of them.
const END: f32 = 6.0;
/// The least of a name where there is not room for all.
const LEAST: f32 = 44.0;
/// How high the colour of a bar is that they lie over.
const FOOT: f32 = 2.5;

fn letters() -> FontId {
    FontId::proportional(11.0)
}

/// Whether a layer has that switch: none where there is no picture of its own.
fn has(l: &Layer, part: Part) -> bool {
    match part {
        Part::Lock => l.locked,
        Part::Three | Part::Blur | Part::Matte if l.is_structure() || l.kind == "audio" => false,
        Part::Three => !matches!(l.kind.as_bytes(), b"camera" | b"light"),
        Part::Matte => takes_blend(l),
        _ => true,
    }
}

/// Whether it is on, and whether that is the matte turned over.
fn is_on(scene: &Scene, l: &Layer, part: Part) -> (bool, bool) {
    match part {
        Part::Three => (l.three_d, false),
        Part::Blur => (l.motion_blur, false),
        Part::Matte => (!l.track_matte_id.is_empty() && scene.layers.iter().any(|o| o.id == l.track_matte_id), l.track_matte_inverted),
        _ => (false, false),
    }
}

impl Tag {
    /// That of layer `i`, whose bar is `bar`, in the `time` that is in sight: in what is seen
    /// of the bar, the switches at its end; or, where that is too little for them, over the
    /// whole of the row.
    pub fn of(s: &State, painter: &egui::Painter, i: usize, bar: Rect, time: Rect) -> Tag {
        let l = &s.scene.layers[i];
        let sight = Rect::from_x_y_ranges(time.left() + BEFORE_TIME..=time.right() - AFTER_TIME, bar.y_range());
        let seen = bar.intersect(sight);
        let depth = depth_of(&s.scene, i);
        let deep = depth as f32 * DEEPER;
        let lock = if l.locked { LOCK } else { 0.0 };
        let name = painter.layout_no_wrap(l.name.to_string(), letters(), Color32::WHITE).size().x + 9.0;
        // (One that a layer does not have is a gap, that the others stand under those of the
        // rows above; with none at all the name has the room.)
        let wide = if CHIPS.iter().any(|&part| has(l, part)) { CHIPS.len() as f32 * CHIP } else { 0.0 };
        let least = deep + PICTURE + name.min(LEAST) + lock + wide + END;
        // (One that fills all that is in sight has the same room either way.)
        let inside = seen.width() >= least.min(sight.width() - 1.0);
        let on = if inside { seen } else { sight };
        // Each with where it ends.
        let first = on.right() - END - wide;
        let picture = on.left() + deep + PICTURE;
        let mut ends = vec![(Part::Picture, picture), (Part::Name, first - lock), (Part::Lock, first)];
        if wide > 0.0 {
            ends.extend(CHIPS.iter().zip(1..).map(|(&part, n)| (part, first + n as f32 * CHIP)));
        }
        let row = egui::Rangef::new(bar.top() - 2.0, bar.bottom() + 2.0);
        let mut x = on.left();
        let parts = ends.into_iter().filter_map(|(part, to)| {
            let room = Rect::from_x_y_ranges(x..=to.max(x), row);
            x = room.right();
            has(l, part).then_some((part, room))
        });
        Tag { layer: i, bar, inside, depth, parts: parts.collect() }
    }

    /// What of it is at `at`.
    pub fn part(&self, at: Pos2) -> Option<Part> {
        self.parts.iter().find(|(_, room)| room.contains(at)).map(|&(part, _)| part)
    }

    /// Where `part` is touched: nowhere, where there is none.
    pub fn room(&self, part: Part) -> Rect {
        self.parts.iter().find(|&&(p, _)| p == part).map_or(Rect::NOTHING, |&(_, room)| room)
    }

    /// All of it.
    pub fn whole(&self) -> Rect {
        self.parts.iter().fold(Rect::NOTHING, |all, (_, room)| all.union(*room))
    }

    /// The bar under it, where that is too short for it: a quiet field that a name can be read
    /// over, with its colour along its foot.
    pub fn field(&self, painter: &egui::Painter, colour: Color32, picked: bool, locked: bool) {
        let bar = self.bar;
        let lit = mix(colour, Color32::WHITE, if picked { 0.24 } else { 0.1 });
        painter.rect_filled(bar, 0.0, mix(theme::two(0x202227, 0x2C2C2C), lit, if picked { 0.58 } else { 0.46 }));
        painter.rect_filled(Rect::from_min_max(Pos2::new(bar.left(), bar.bottom() - FOOT), bar.max), 0.0, lit);
        if picked {
            painter.rect_stroke(bar, 0.0, Stroke::new(1.0, Color32::from_white_alpha(140)), StrokeKind::Inside);
            // Its ends, by which it is trimmed: under what is written there.
            let wide = 2.5f32.min(bar.width() / 3.0);
            for x in [bar.left(), bar.right() - wide].into_iter().filter(|_| !locked) {
                painter.rect_filled(Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new(wide, bar.height())), 0.0, Color32::WHITE);
            }
        }
    }

    /// `held`: what of it a finger is on.
    pub fn paint(&self, s: &State, painter: &egui::Painter, picked: bool, held: Option<Part>) {
        let l = &s.scene.layers[self.layer];
        let (bar, colour) = (self.bar, identity(l));
        // (A Layer Struktur's is a band one sees through.)
        let solid = !l.is_structure();
        let bright = 0.299 * f32::from(colour.r()) + 0.587 * f32::from(colour.g()) + 0.114 * f32::from(colour.b()) > 120.0;
        let dark = self.inside && solid && (theme::classic() || bright);
        let ink = if dark { Color32::from_rgb(0x1B, 0x1B, 0x1B) } else { theme::hex(if picked { 0xFFFFFF } else { 0xDCDCE0 }) };
        let picture = self.room(Part::Picture);
        for level in 0..self.depth {
            let x = picture.left() + level as f32 * DEEPER + 6.0;
            painter.line_segment([Pos2::new(x, picture.top() + 1.0), Pos2::new(x, picture.bottom() - 1.0)], Stroke::new(1.0, ink.gamma_multiply(0.45)));
        }
        let c = Pos2::new(picture.right() - PICTURE / 2.0 + 0.5, bar.center().y);
        painter.rect_filled(Rect::from_center_size(c, Vec2::splat(bar.height() - 2.0)), 2.0, theme::two(0x1C1C20, 0x2A2A2A));
        tlpaint::kind(painter, c.x, c.y, l.kind.as_bytes(), l.is_structure(), theme::pick(mix(colour, Color32::WHITE, 0.25), colour));
        let room = self.room(Part::Name);
        let room = Rect::from_min_max(room.min + Vec2::new(3.0, 0.0), room.max - Vec2::new(5.0, 0.0));
        // (A Reference Layer's is fainter.)
        let faint = if crate::layertools::switched(l, "reference") { ink.gamma_multiply(0.6) } else { ink };
        elided(painter, room, &l.name.to_string(), letters(), faint);
        if l.locked {
            let c = self.room(Part::Lock).center();
            tlpaint::padlock(painter, c.x, c.y, true, if dark { ink } else { theme::two(0xFFBE32, 0xE2AD49) });
        }
        for part in CHIPS.into_iter().filter(|&part| has(l, part)) {
            self.chip(painter, part, is_on(&s.scene, l, part), dark.then_some(ink), held == Some(part), l.locked);
        }
        // By its ends it is trimmed.
        if picked && solid && self.inside && !l.locked {
            for x in [bar.left() + 2.5, bar.right() - 2.5] {
                painter.rect(Rect::from_center_size(Pos2::new(x, bar.center().y), Vec2::new(2.5, bar.height() - 6.0)), 1.0, Color32::WHITE, Stroke::new(0.5, Color32::from_black_alpha(120)), StrokeKind::Outside);
            }
        }
    }

    /// One of its switches: sunk in the bar while it is off (`dark`: what is written on that),
    /// lit while it is on.
    fn chip(&self, painter: &egui::Painter, part: Part, (on, inverted): (bool, bool), dark: Option<Color32>, held: bool, locked: bool) {
        // (Clear of the colour along a bar's foot.)
        let below = if self.inside { 1.5 } else { FOOT + 0.5 };
        let across = self.room(part).x_range().shrink(1.5);
        let plate = Rect::from_x_y_ranges(across, self.bar.top() + 1.5..=self.bar.bottom() - below);
        let hole = theme::two(0x1C1C20, if held { 0x3C3C3C } else { 0x262626 });
        let (fill, line, ink) = if on {
            let gold = theme::two(0, 0xF0BE5C);
            theme::pick((hole, gold.gamma_multiply(0.75), gold), (theme::HIGHLIGHT(), Color32::TRANSPARENT, Color32::WHITE))
        } else if let Some(ink) = dark {
            (Color32::from_black_alpha(if held { 100 } else { 42 }), Color32::from_black_alpha(60), ink.gamma_multiply(0.8))
        } else {
            (hole, theme::two(0x44444C, 0x505050), theme::two(0x9A9AA6, 0xAEAEAE))
        };
        painter.rect(plate, 2.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
        let (c, ink) = (plate.center(), if locked { ink.gamma_multiply(0.5) } else { ink });
        // (They are ten high as a computer has them.)
        let large = (plate.height() - 2.0) / 10.0;
        match part {
            Part::Three => tlpaint::cube_of(painter, c, large, ink),
            Part::Blur => tlpaint::blur_dots_of(painter, c, large, ink),
            _ => tlpaint::matte(painter, c, large * 0.9, on && inverted, ink),
        }
    }
}

/// What a touch on a layer's row leaves to be done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum After {
    Nothing,
    /// The layer is picked by it.
    Pick,
    /// It is asked what it hangs on, or (`true`) which its matte is.
    Choose(bool),
}

/// `part` of layer `i` touched.
pub(super) fn touch(s: &mut State, i: usize, part: Part, modifiers: egui::Modifiers) -> After {
    match part {
        Part::Name | Part::Picture => return After::Pick,
        Part::Matte if s.scene.layers[i].locked => s.status = locked_words(&s.scene.layers[i]),
        Part::Matte => return After::Choose(true),
        Part::Lock => tap_switch(s, i, Switch::Lock, modifiers),
        Part::Three => {
            tap_switch(s, i, Switch::Three, modifiers);
            if !s.scene.layers[i].locked {
                s.status = format!("3D Layer: {}", if s.scene.layers[i].three_d { "on" } else { "off" });
            }
        }
        Part::Blur => {
            tap_switch(s, i, Switch::Blur, modifiers);
            if !s.scene.layers[i].locked {
                let on = s.scene.layers[i].motion_blur;
                // Without the Main's own there would be nothing to be seen of it.
                if on && !s.scene.motion_blur {
                    s.scene.motion_blur = true;
                    s.mark();
                }
                s.status = format!("Motion Blur: {}", if on { "on, for what moves in this layer" } else { "off for this layer" });
            }
        }
    }
    After::Nothing
}

/// One of the marks beside the time touched, at `x`.
pub(super) fn touch_mark(s: &mut State, cols: Cols, i: usize, x: f32, modifiers: egui::Modifiers) -> After {
    let l = &s.scene.layers[i];
    if cols.on_arrow(x) {
        // How it is shown, kept in the project, not a step to undo.
        let open = !l.expanded;
        open_layer(s, i, open);
        s.dirty = true;
        return After::Nothing;
    }
    match switch_at(cols, x) {
        Some(Switch::Hide) if l.kind == "audio" => return After::Pick,
        Some(Switch::Audio) if !has_sound(&s.scene, i) => return After::Pick,
        Some(Switch::Isolate) if !l.group_id.is_empty() => return After::Pick,
        Some(switch) => tap_switch(s, i, switch, modifiers),
        None if l.is_structure() => return After::Pick,
        None if l.locked => s.status = locked_words(l),
        None => return After::Choose(false),
    }
    After::Nothing
}

/// The menu of what a layer hangs on, or of its matte, by the finger that `asked` for it.
pub(super) fn choose(ui: &egui::Ui, s: &mut State, response: &egui::Response, asked: bool) {
    let Some((i, matte, at)) = s.timeline.choosing.filter(|&(i, ..)| i < s.scene.layers.len() && ui.is_enabled()) else { return };
    // (Where it was touched: the pointer is gone with the finger that is lifted.)
    let menu = egui::Popup::menu(response).id(response.id.with("choose")).open_memory(asked.then_some(egui::SetOpenCommand::Bool(true))).at_position(at);
    let shown = menu.show(|ui| {
        ui.label(RichText::new(if matte { "Track Matte" } else { "Parent" }).size(10.0).color(theme::QUIET()));
        if matte {
            matte_choice(ui, s, i);
        } else {
            parent_menu(ui, s, i);
        }
    });
    if shown.is_none() {
        s.timeline.choosing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Window;
    use super::*;
    use eframe::egui::{Event, PointerButton, TouchPhase};
    use wavy_core::project::Marker;

    /// As wide as the panels are on a phone of 412 points, and on one of 360.
    const PHONES: [f32; 2] = [343.0, 300.0];

    /// What is on layer `i`'s bar, whose row is the `i`th.
    fn tag(w: &Window, i: usize) -> Tag {
        let (area, origin, first, per) = w.s.timeline.time_map.expect("laid out");
        let l = &w.s.scene.layers[i];
        let x = |frame: f64| origin + ((frame - first) * f64::from(per)) as f32;
        let row = w.at(0.0, i).y;
        let bar = Rect::from_min_max(Pos2::new(x(l.start), row - ROW() / 2.0 + 2.0), Pos2::new(x(l.start + l.duration), row + ROW() / 2.0 - 2.0));
        Tag::of(&w.s, &w.ctx.layer_painter(egui::LayerId::background()), i, bar, area)
    }

    /// How wide what is beside the time is.
    fn beside(w: &Window) -> f32 {
        w.s.timeline.time_map.expect("laid out").0.left() - w.full.left()
    }

    /// The middle of the `n`th mark of row `i`.
    fn mark(w: &Window, n: usize, i: usize) -> Pos2 {
        w.at(beside(w) / MARKS * (n as f32 + 0.5), i)
    }

    /// A finger put down at `from`, drawn on `by` in small steps, and lifted; then a while
    /// without any. (As it is lifted the pointer is gone with it, in the same pass.)
    fn finger(w: &mut Window, from: Pos2, by: Vec2) {
        let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(1), phase, pos, force: None };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        w.frame(vec![touch(TouchPhase::Start, from), Event::PointerMoved(from), button(from, true)]);
        for k in (1..=6).filter(|_| by != Vec2::ZERO) {
            let to = from + by * (k as f32 / 6.0);
            w.frame(vec![touch(TouchPhase::Move, to), Event::PointerMoved(to)]);
        }
        w.frame(vec![touch(TouchPhase::End, from + by), button(from + by, false), Event::PointerGone]);
        for _ in 0..12 {
            w.frame(Vec::new());
        }
    }

    /// The words of a menu that is open, pressed.
    fn choose_word(w: &mut Window, word: &str) {
        let words = w.shown(Vec::new(), 400.0);
        let (_, at) = words.iter().rfind(|(text, _)| text == word).unwrap_or_else(|| panic!("no {word} in {words:?}"));
        finger(w, at.center(), Vec2::ZERO);
    }

    /// Beside the time a layer's arrow is before its eye, and after that whether it is alone
    /// and heard; 3D, Blur and Matte are on the bar, and the lock: each turns its own and
    /// nothing else, and what a layer does not have is not there. With Blur the Main shows it.
    /// A locked layer keeps its own.
    #[test]
    fn each_mark_and_each_switch_on_a_bar_turns_its_own() {
        use Switch::*;
        let _phone = small::Phone::new();
        let mut w = Window::of(PHONES[0]);
        w.s.change(|scene| {
            for (i, kind) in [(1, "video"), (2, "audio")] {
                Arc::make_mut(&mut scene.layers[i]).kind = kind.into();
            }
            scene.motion_blur = false;
        });
        w.frame(Vec::new());
        let all = [Hide, Isolate, Audio, Lock, Three, Blur, Tuck];
        let turned = |w: &mut Window, i: usize, at: Pos2| {
            let now = |w: &Window| all.map(|switch| shown_on(&w.s.scene, i, switch));
            let was = now(w);
            finger(w, at, Vec2::ZERO);
            all.into_iter().zip(was.into_iter().zip(now(w))).filter(|(_, (was, is))| was != is).map(|(switch, _)| switch).collect::<Vec<_>>()
        };
        // (A shape has no sound, and a sound is not seen: there the layer is picked.)
        for (i, n, is) in [(1, 1, Some(Hide)), (1, 2, Some(Isolate)), (1, 3, Some(Audio)), (2, 3, Some(Audio)), (2, 2, Some(Isolate)), (0, 3, None), (2, 1, None)] {
            w.s.deselect();
            let at = mark(&w, n, i);
            assert_eq!(turned(&mut w, i, at), Vec::from_iter(is), "mark {n} of layer {i}");
            assert_eq!(w.s.chosen, if is.is_none() { Some(i) } else { None }, "mark {n} of layer {i}");
        }
        let at = |w: &Window, i: usize, part: Part| tag(w, i).room(part).center();
        for (part, switch) in [(Part::Three, Three), (Part::Blur, Blur)] {
            assert!(!tag(&w, 2).room(part).is_positive(), "a sound has no {part:?}");
            let steps = w.s.history.steps().0;
            let there = at(&w, 0, part);
            assert_eq!(turned(&mut w, 0, there), [switch]);
            assert_eq!(w.s.history.steps().0, steps + 1, "{part:?}: one step");
        }
        assert!(w.s.scene.motion_blur, "it is to be seen");
        w.s.undo();
        assert!(!w.s.scene.motion_blur && !w.s.scene.layers[0].motion_blur && w.s.scene.layers[0].three_d);
        // Its rows; and on the bar nothing is written but its name.
        let there = mark(&w, 0, 1);
        for open in [true, false] {
            assert!(turned(&mut w, 1, there).is_empty());
            assert_eq!(w.s.scene.layers[1].expanded, open);
        }
        let (whole, words) = (tag(&w, 1).whole(), w.shown(Vec::new(), 400.0));
        let on_it: Vec<&str> = words.iter().filter(|(_, at)| whole.contains(at.center())).map(|(text, _)| text.as_str()).collect();
        assert_eq!(on_it, [w.s.scene.layers[1].name.to_string()]);
        // Locked: the switches say so, and by the lock it is opened again.
        w.s.change(|scene| Arc::make_mut(&mut scene.layers[0]).locked = true);
        w.frame(Vec::new());
        for part in [Part::Three, Part::Blur, Part::Matte] {
            w.s.status.clear();
            let there = at(&w, 0, part);
            assert!(turned(&mut w, 0, there).is_empty() && w.s.timeline.choosing.is_none());
            assert_eq!(w.s.status, locked_words(&w.s.scene.layers[0]), "{part:?}");
        }
        let there = at(&w, 0, Part::Lock);
        assert_eq!(turned(&mut w, 0, there), [Lock]);
        assert!(!tag(&w, 0).room(Part::Lock).is_positive());
    }

    /// What a layer hangs on is chosen by its mark, or a wire pulled from there to another
    /// layer; its matte, and whether that is turned over, by the switch on its bar.
    #[test]
    fn a_parent_and_a_matte_are_chosen_with_a_finger() {
        let _phone = small::Phone::new();
        let mut w = Window::of(PHONES[0]);
        for i in 0..3 {
            w.s.change(|scene| Arc::make_mut(&mut scene.layers[i]).name = format!("L{i}").as_str().into());
        }
        let id = |w: &Window, i: usize| w.s.scene.layers[i].id.clone();
        let there = mark(&w, 4, 0);
        finger(&mut w, there, Vec2::ZERO);
        choose_word(&mut w, "2. L1");
        assert_eq!(w.s.scene.layers[0].parent_id, id(&w, 1));
        assert_eq!(w.s.timeline.choosing, None, "and the menu is gone");
        finger(&mut w, there, Vec2::ZERO);
        choose_word(&mut w, "None");
        assert!(w.s.scene.layers[0].parent_id.is_empty());
        // The wire: first to the side, then on to a row below.
        let from = mark(&w, 4, 0);
        let to = w.at(200.0, 2);
        finger(&mut w, from, to - from);
        assert_eq!(w.s.scene.layers[0].parent_id, id(&w, 2));
        let there = tag(&w, 1).room(Part::Matte).center();
        finger(&mut w, there, Vec2::ZERO);
        choose_word(&mut w, "3. L2");
        assert_eq!(w.s.scene.layers[1].track_matte_id, id(&w, 2));
        finger(&mut w, there, Vec2::ZERO);
        choose_word(&mut w, "Inverted");
        assert!(w.s.scene.layers[1].track_matte_inverted);
        finger(&mut w, there, Vec2::ZERO);
        choose_word(&mut w, "No Matte");
        assert!(w.s.scene.layers[1].track_matte_id.is_empty());
    }

    /// However short a bar is and wherever it lies: what is said of a layer stands under what
    /// is said of the one above, none over another, the name cut before the switches. Where
    /// all of it has room on a bar that begins farther on, it is there.
    #[test]
    fn the_rows_line_up_however_short_a_bar_is() {
        let _phone = small::Phone::new();
        for wide in PHONES {
            let mut w = Window::of(wide);
            let whole = f64::from(w.s.scene.frames);
            w.s.change(|scene| {
                for (l, (from, to)) in scene.layers.iter_mut().zip([(0.0, 1.0), (0.4, 0.5), (0.95, 1.0)]) {
                    let l = Arc::make_mut(l);
                    (l.start, l.duration, l.name) = (whole * from, whole * (to - from), "Nama layer yang panjang sekali".into());
                }
            });
            let words = w.shown(Vec::new(), 400.0);
            let tags = [0, 1, 2].map(|i| tag(&w, i));
            assert_eq!(tags.each_ref().map(|t| t.inside), [true, false, false], "{wide}");
            for (t, first) in tags.iter().map(|t| (t, &tags[0])) {
                let mut x = w.full.left() + beside(&w);
                for (part, room) in &t.parts {
                    assert!(room.left() >= x - 0.01 && room.right() <= w.full.right() && room.width() > 12.0, "{wide}: {part:?} at {room:?}, after {x}");
                    let above = first.room(*part);
                    assert!((room.left() - above.left()).abs() < 1.0 && (room.right() - above.right()).abs() < 1.0, "{wide}: {part:?} at {room:?} under {above:?}");
                    x = room.right();
                }
            }
            let named: Vec<Rect> = words.iter().filter(|(text, _)| text.starts_with("Nama")).map(|(_, at)| *at).collect();
            assert!(named.len() == 3 && named.iter().zip(&tags).all(|(name, t)| t.room(Part::Name).contains_rect(*name)), "{wide}: {named:?}");
            // Nearer, the second's bar has room, and begins farther on than the marks end.
            let from = beside(&w);
            let per = (wide - from) * 1.2 / (whole * 0.1) as f32;
            (w.s.timeline.zoom, w.s.timeline.first) = (per, whole * 0.4 - f64::from(4.0 / per));
            w.frame(Vec::new());
            w.frame(Vec::new());
            let near = tag(&w, 1);
            assert!(near.inside && near.bar.left() > w.full.left() + from + BEFORE_TIME + 2.0, "{wide}: {:?}", near.bar);
            assert_eq!(near.room(Part::Picture).left(), near.bar.left());
            assert!(near.room(Part::Matte).right() < near.bar.right());
        }
    }

    /// One finger moves and trims the bar of the layer that is picked, and by its picture
    /// takes it to another place among them; on the others it only pushes along what is seen.
    #[test]
    fn a_finger_takes_hold_of_the_picked_layer_alone() {
        let _phone = small::Phone::new();
        let mut w = Window::of(PHONES[0]);
        let whole = f64::from(w.s.scene.frames);
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[1]);
            (l.start, l.duration) = (whole * 0.3, whole * 0.3);
        });
        w.frame(Vec::new());
        let span = |w: &Window| (w.s.scene.layers[1].start, w.s.scene.layers[1].duration);
        let was = span(&w);
        for at in [tag(&w, 1).bar.center(), tag(&w, 1).bar.right_center()] {
            finger(&mut w, at, Vec2::new(40.0, 0.0));
            assert_eq!((span(&w), w.s.chosen), (was, None), "from {at:?}");
        }
        let name = tag(&w, 1).room(Part::Name).center();
        finger(&mut w, name, Vec2::ZERO);
        assert_eq!(w.s.chosen, Some(1));
        let middle = tag(&w, 1).bar.center();
        finger(&mut w, middle, Vec2::new(30.0, 0.0));
        let moved = span(&w);
        assert!(moved.0 > was.0 + 1.0 && moved.1 == was.1, "{was:?} {moved:?}");
        let end = tag(&w, 1).bar.right_center();
        finger(&mut w, end, Vec2::new(-30.0, 0.0));
        let cut = span(&w);
        assert!(cut.0 == moved.0 && cut.1 < moved.1 - 1.0, "{moved:?} {cut:?}");
        // Up and down it stays where it is, but by its picture.
        let ids = |w: &Window| w.s.scene.layers.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        let order = ids(&w);
        let name = tag(&w, 1).room(Part::Name).center();
        finger(&mut w, name, Vec2::new(0.0, ROW() * 1.4));
        assert_eq!((ids(&w), span(&w)), (order.clone(), cut));
        let picture = tag(&w, 0).room(Part::Picture).center();
        finger(&mut w, picture, Vec2::new(0.0, ROW() * 1.4));
        assert_eq!(ids(&w), order, "the first is not the one picked");
        let picture = tag(&w, 1).room(Part::Picture).center();
        finger(&mut w, picture, Vec2::new(0.0, ROW() * 1.4));
        assert_eq!(ids(&w), [order[0].clone(), order[2].clone(), order[1].clone()]);
    }

    /// Where Opacity's row is, what it takes, and the words in it.
    fn opacity(w: &mut Window) -> (Rect, Vec<(String, Rect)>) {
        let words = w.shown(Vec::new(), 400.0);
        let rows = rows_of(&w.s);
        let r = rows.iter().position(|r| matches!(r, Row::Property(p) if p.axes == [slot::OPACITY])).expect("Opacity's row");
        let (tops, total) = tops_of(&rows);
        let top = w.full.top() + title_high(&w.s) + RULER() - w.s.timeline.scroll;
        let row = Rect::from_min_max(Pos2::new(w.full.left(), top + tops[r]), Pos2::new(w.full.right(), top + tops.get(r + 1).copied().unwrap_or(total)));
        let words = words.into_iter().filter(|(_, at)| row.y_range().contains(at.center().y)).collect();
        (row, words)
    }

    /// A property is beside the time, over the bars as by the graph: its name with its value
    /// under it, and at the right of both where a key is put; what opens its group is under
    /// the arrow of the layer. One finger pushes the rows along from all of it, and by its
    /// picture a layer goes to another place among them.
    #[test]
    fn a_property_is_beside_the_time() {
        let _phone = small::Phone::new();
        for (wide, graph) in [(PHONES[0], false), (PHONES[1], false), (PHONES[0], true)] {
            let mut w = Window::of(wide);
            w.s.timeline.graph = graph;
            // (More of them than the window has room for, so that there is something to push.)
            w.s.change(|scene| {
                for l in scene.layers.iter_mut().map(Arc::make_mut) {
                    (l.expanded, l.transform_expanded, l.contents_expanded) = (true, true, false);
                }
            });
            w.frame(Vec::new());
            let edge = w.full.left() + beside(&w);
            let words = w.shown(Vec::new(), 400.0);
            let group = words.iter().find(|(word, _)| word == "Transform").expect("its group").1;
            assert!(group.right() < edge && group.left() > w.full.left() + 20.0, "{group:?}");
            let (row, words) = opacity(&mut w);
            let place = |words: &[(String, Rect)], what: &str| words.iter().find(|(word, _)| word.starts_with(what)).unwrap_or_else(|| panic!("no {what} in {words:?}")).1;
            let (name, value) = (place(&words, "Opacity"), place(&words, "100"));
            assert!(row.height() == PROP() && value.top() > name.bottom() - 3.0 && value.bottom() <= row.bottom() && (value.left() - name.left()).abs() < 8.0 && value.right() < edge, "{row:?}: {name:?} {value:?}");
            // A key here, and none; and it is seen in the time, level with the row's middle.
            let keys = |w: &Window| w.s.scene.layers[0].p[slot::OPACITY].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>();
            let here = Pos2::new(edge - KEY_HERE / 2.0, row.center().y);
            for there in [vec![0.0], Vec::new()] {
                finger(&mut w, here, Vec2::ZERO);
                assert_eq!(keys(&w), there);
            }
            // By the icon it is animated, and no longer.
            let watch = Pos2::new(name.left() - 13.0, row.center().y);
            finger(&mut w, watch, Vec2::ZERO);
            assert_eq!(keys(&w), [0.0]);
            // From all of these, which only answer a tap.
            for from in [watch, name.center(), value.center(), here] {
                (w.s.timeline.scroll, w.s.timeline.glides) = (0.0, Vec2::ZERO);
                w.frame(Vec::new());
                finger(&mut w, from, Vec2::new(0.0, -60.0));
                assert!(w.s.timeline.scroll > 30.0 && keys(&w) == [0.0], "from {from:?}: {}", w.s.timeline.scroll);
            }
            (w.s.timeline.scroll, w.s.timeline.glides) = (0.0, Vec2::ZERO);
            w.frame(Vec::new());
            finger(&mut w, watch, Vec2::ZERO);
            assert!(keys(&w).is_empty());
            // Its group closed and opened again, under the arrow of its layer.
            let fold = w.at(beside(&w) / MARKS * 0.5, 1);
            for open in [false, true] {
                finger(&mut w, fold, Vec2::ZERO);
                assert_eq!(w.s.scene.layers[0].transform_expanded, open);
            }
        }
        // By the graph any of the names is taken to another place by its picture.
        let mut w = Window::of(PHONES[0]);
        w.s.timeline.graph = true;
        w.frame(Vec::new());
        let order: Vec<Wtf8> = w.s.scene.layers.iter().map(|l| l.id.clone()).collect();
        let picture = w.at(Cols::names(0.0, beside(&w)).no() + 10.0, 0);
        finger(&mut w, picture, Vec2::new(0.0, ROW() * 1.4));
        assert_eq!(w.s.scene.layers.iter().map(|l| l.id.clone()).collect::<Vec<_>>(), [order[1].clone(), order[0].clone(), order[2].clone()]);
    }

    /// What is done with all of a group is at the far end of its row, and its eye where a
    /// property's key is; by the graph there is only the eye.
    #[test]
    fn a_groups_own_is_at_the_ends_of_its_row() {
        let _phone = small::Phone::new();
        let mut w = Window::of(PHONES[0]);
        w.s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            (l.expanded, l.transform_expanded, l.contents_expanded) = (true, false, false);
            l.p[slot::OPACITY].base = 0.5;
        });
        w.frame(Vec::new());
        let reset = |w: &mut Window| w.shown(Vec::new(), 400.0).into_iter().find(|(word, _)| word == "Reset").map(|(_, at)| at);
        let there = reset(&mut w).expect("the Transform's Reset");
        assert!(there.right() < w.full.right() && there.left() > w.full.right() - 60.0, "{there:?}");
        // (Pushed from there, nothing is reset.)
        finger(&mut w, there.center(), Vec2::new(-40.0, 0.0));
        assert_eq!(w.s.scene.layers[0].p[slot::OPACITY].base, 0.5);
        finger(&mut w, there.center(), Vec2::ZERO);
        assert_eq!(w.s.scene.layers[0].p[slot::OPACITY].base, 1.0);
        w.s.undo();
        w.s.timeline.graph = true;
        w.frame(Vec::new());
        assert!(reset(&mut w).is_none());
        finger(&mut w, there.center(), Vec2::ZERO);
        assert_eq!(w.s.scene.layers[0].p[slot::OPACITY].base, 0.5);
    }

    /// At the end of a mask's row is how it goes with those before it, in full, whatever it is
    /// called: touched, another is chosen there. By the graph it is said after the name.
    #[test]
    fn how_a_mask_goes_with_others_is_at_the_end_of_its_row() {
        let _phone = small::Phone::new();
        for wide in PHONES {
            let mut w = Window::of(wide);
            w.s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[0]);
                (l.expanded, l.transform_expanded, l.contents_expanded, l.masks_expanded) = (true, false, false, true);
                let mask = [("name", Json::String("Bingkai yang panjang".into())), ("mode", Json::String("Subtract".into())), ("inverted", Json::Bool(true)), ("locked", Json::Bool(true))];
                l.masks.push(Json::Object(mask.into_iter().fold(JsonObject::default(), |mut o, (key, value)| {
                    o.insert(key, value);
                    o
                })));
            });
            w.frame(Vec::new());
            let edge = w.full.left() + beside(&w);
            let says = |w: &mut Window, what: &str| w.shown(Vec::new(), 400.0).into_iter().find(|(word, _)| word.starts_with(what)).map(|(_, at)| at);
            let there = says(&mut w, "Subtract, locked").expect("how it goes with others, in full");
            assert!(there.left() > edge && there.right() < w.full.right(), "{wide}: {there:?}");
            let name = says(&mut w, "Bingkai").expect("its name");
            assert!(name.right() < edge && (name.center().y - there.center().y).abs() < 2.0, "{wide}: {name:?} {there:?}");
            let steps = w.s.history.steps().0;
            finger(&mut w, there.center(), Vec2::ZERO);
            choose_word(&mut w, "Intersect");
            let mask = |w: &Window| w.s.scene.layers[0].masks[0].as_object().cloned().expect("a mask");
            assert_eq!((mask_mode(&mask(&w)).as_str(), mask(&w).bool_or("inverted", true)), ("Intersect", false));
            let there = says(&mut w, "Intersect, locked").expect("the new one, and its choice gone");
            finger(&mut w, there.center(), Vec2::ZERO);
            choose_word(&mut w, "Locked");
            assert!(!mask(&w).bool_or("locked", true));
            assert_eq!(w.s.history.steps().0, steps + 2, "a step each");
            assert!(says(&mut w, "Darken").is_none(), "what is chosen from is gone");
            w.s.timeline.graph = true;
            w.frame(Vec::new());
            let (name, said) = (says(&mut w, "Bingkai").expect("its name"), says(&mut w, "Inter").expect("said by the graph too"));
            assert!(name.right() < said.left() && said.right() < w.full.left() + beside(&w), "{wide}: {name:?} {said:?}");
        }
    }

    /// Of a value with several numbers each is seen, none over another, in the little there is
    /// for them under the name, a unit told once; each rotation has a row of its own. Typed
    /// into, one has the line to itself; pulled from side to side each is itself, also where it
    /// goes round then.
    #[test]
    fn a_phone_shows_every_number_of_a_value() {
        let _phone = small::Phone::new();
        let mark = params::decimal_mark();
        let written = |text: &str| text.replace('.', &mark.to_string());
        let shown: [(&str, &[&str]); 6] =
            [("Position", &["1920.0", "1080.0", "-1500.0"]), ("Scale", &["100.0", "50.0", "25.0", "%"]), ("Orientation", &["312.5", "\u{b0}", "270.0", "\u{b0}", "125.0", "\u{b0}"]), ("X Rotation", &["0", "+45.0"]), ("Y Rotation", &["0", "-90.0"]), ("Z Rotation", &["0", "+355.0"])];
        for (wide, graph) in [(PHONES[0], false), (PHONES[1], false), (PHONES[0], true)] {
            let mut w = Window::of(wide);
            w.s.timeline.graph = graph;
            w.s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[0]);
                (l.expanded, l.transform_expanded, l.contents_expanded) = (true, true, false);
                (l.three_d, l.lock_scale) = (true, false);
                let values = [(slot::POSITION_X, 1920.0), (slot::POSITION_Y, 1080.0), (slot::POSITION_Z, -1500.0), (slot::ROTATION_X, 45.0), (slot::ROTATION_Y, -90.0), (slot::ROTATION, 355.0), (slot::SCALE_X, 1.0), (slot::SCALE_Y, 0.5), (slot::SCALE_Z, 0.25), (slot::ORIENTATION_X, 312.5), (slot::ORIENTATION_Y, -90.0), (slot::ORIENTATION_Z, 485.0)];
                for (p, v) in values {
                    edit::set_property(scene, 0, p, 0.0, v);
                }
            });
            w.frame(Vec::new());
            let right = w.full.left() + beside(&w);
            let words = w.shown(Vec::new(), 400.0);
            for (name, numbers) in shown {
                let at = words.iter().find(|(word, _)| word == name).expect(name).1;
                let mut end = 0.0;
                let below = at.center().y..=at.top() + PROP();
                for number in numbers.iter().map(|n| written(n)) {
                    let place = words.iter().find(|(word, r)| *word == number && below.contains(&r.center().y) && r.left() > end - 0.5).unwrap_or_else(|| panic!("{wide} {name}: no {number} in {words:?}")).1;
                    assert!(place.left() > end - 0.5 && place.right() < right, "{wide} {name}: {number} at {place:?}, after {end}");
                    end = place.right();
                }
            }
            // The one that is typed into has the line to itself, level with what stood there.
            let place = |w: &mut Window, number: &str| w.shown(Vec::new(), 400.0).into_iter().find(|(word, _)| *word == number).map(|(_, at)| at);
            let depth = place(&mut w, &written("-1500.0")).expect("the depth");
            w.drag(depth.center(), &[]);
            assert!(place(&mut w, &written("1920.0")).is_none() && place(&mut w, &written("1080.0")).is_none());
            let typed = place(&mut w, &written("-1500.0")).expect("what is typed over");
            assert!((typed.center().y - depth.center().y).abs() < 1.1 && typed.right() < right, "{typed:?} for {depth:?}");
            let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            w.frame(vec![Event::Text("250".into())]);
            w.frame(vec![enter(true)]);
            w.frame(vec![enter(false)]);
            assert_eq!([slot::POSITION_X, slot::POSITION_Z].map(|p| w.s.scene.layers[0].p[p].keyed_at(0.0)), [1920.0, 250.0]);
            assert!(place(&mut w, &written("1920.0")).is_some() && place(&mut w, &written("250.0")).is_some());
            // An angle pulled on past a turn, and then its turns down to none again.
            let pull = |w: &mut Window, number: &str, by: f32| {
                let at = w.shown(Vec::new(), 400.0).into_iter().find(|(word, _)| *word == number).unwrap_or_else(|| panic!("no {number}")).1.center();
                w.drag(at, &[at + Vec2::new(by / 2.0, 0.0), at + Vec2::new(by, 0.0)]);
            };
            let steps = w.s.history.steps().0;
            pull(&mut w, &written("+355.0"), 30.0);
            let turned = w.s.scene.layers[0].p[slot::ROTATION].keyed_at(0.0);
            assert!((361.0..=385.0).contains(&turned), "{turned}");
            pull(&mut w, "1", -12.0);
            assert_eq!(w.s.scene.layers[0].p[slot::ROTATION].keyed_at(0.0), turned - 360.0);
            assert_eq!(w.s.history.steps().0, steps + 2, "a step each");
            assert_eq!([slot::ROTATION_X, slot::ROTATION_Y].map(|p| w.s.scene.layers[0].p[p].keyed_at(0.0)), [45.0, -90.0]);
        }
    }

    /// On a phone's short ruler a marker's name ends before the time of the Main's end, and no
    /// time is written half under a marker.
    #[test]
    fn nothing_on_the_ruler_is_written_over_another() {
        let _look = theme::wear(theme::Look::Classic);
        let _phone = small::Phone::new();
        for wide in PHONES {
            let mut w = Window::of(wide);
            let whole = f64::from(w.s.scene.frames);
            let half = f64::from(w.s.scene.frames / 2);
            w.s.change(|scene| {
                for (frame, label) in [(half + 2.0, ""), (whole * 0.75, "Nama penanda yang panjang")] {
                    scene.markers.push(Marker { frame, label: label.into(), ..Marker::default() });
                }
            });
            let words = w.shown(Vec::new(), 400.0);
            let fps = w.s.scene.fps;
            let end = words.iter().find(|(text, _)| *text == ruler_time(w.s.scene.frames, fps)).expect("the end's time").1;
            if let Some((_, name)) = words.iter().find(|(text, _)| text.starts_with("Nama")) {
                assert!(name.right() < end.left() - 1.0, "{wide}: {name:?} over {end:?}");
            }
            let (area, origin, first, per) = w.s.timeline.time_map.expect("laid out");
            let ruler = area.top() - RULER()..=area.top() + RULER();
            let marks = w.s.scene.markers.iter().map(|m| origin + ((m.frame - first) * f64::from(per)) as f32).collect::<Vec<_>>();
            let times = words.iter().filter(|(text, at)| ruler.contains(&at.center().y) && at.left() > w.full.left() + beside(&w) && text.ends_with(['s', 'f'])).collect::<Vec<_>>();
            assert!(!times.is_empty() && times.iter().filter(|(_, at)| *at != end).all(|(_, at)| marks.iter().all(|x| !(at.left() - 4.0..at.right() + 4.0).contains(x))), "{wide}: {times:?} with markers at {marks:?}");
        }
    }
}
