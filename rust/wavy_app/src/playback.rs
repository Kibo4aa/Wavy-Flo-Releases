//! How the playhead goes while playing.
//!
//! As After Effects plays: the playhead goes to a frame when that frame's
//! picture is there (the pre-render draws them ahead of it, several at once,
//! and keeps them), so the picture and the Timeline are never apart. Where the
//! frames take longer to draw than to show, they go by at the pace they come
//! in, evenly (`Pace::each`), the sound quiet; once there is a second of them
//! ahead -- the next time round, at the latest, where they are kept -- it plays
//! at the Main's rate, with the sound. So also with the cache off: the frames
//! playing comes to are drawn ahead all the same (prerender.rs). View > Playback >
//! Skip Frames to Stay in Time plays by the clock instead, the sound from the
//! start and the frames too slow for it left out.
//!
//! View > Playback Frames: playing shows every frame, or only every 2nd to
//! 5th -- half the drawing or less on a machine that cannot keep up -- the
//! sound and the timing as they are. Stopped or scrubbed, every frame
//! shows, and what is exported keeps every frame (main.cpp's playbackFrame
//! and playbackShows).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::app::State;
use crate::prerender::ComingIn;

/// How playing keeps up.
#[derive(Default)]
pub struct Pace {
    /// The frames come slower than the Main's rate: the playhead goes with
    /// them, and the sound is quiet.
    pub behind: bool,
    /// The passes of the window, and the last in which the viewer had frames
    /// drawn ahead: one that nobody sees draws none, and is not waited for.
    passes: u64,
    drawn_in: u64,
    /// When the frames of the last seconds were shown.
    shown: VecDeque<Instant>,
    /// When the last frame came from the lanes, and how many had by then.
    came: Option<(Instant, u64)>,
    /// The moment the playhead went by last (`moment`), and when what was painted for
    /// it goes up.
    moment: Option<Instant>,
    up: Option<Instant>,
    /// How many seconds the last passes of the window took until they were handed over;
    /// when the next was asked for, and about how much later than that they begin.
    took: [f64; 8],
    asked: Option<Instant>,
    late: f64,
    /// Too late to keep to the screen's pulse: until when it is let be, and for how long.
    again: Option<Instant>,
    rest: Duration,
}

/// The rate said is that of so long.
const RATE_OVER: Duration = Duration::from_secs(3);

impl Pace {
    /// Playing begins: in time once the frames for it are there (`advance`).
    pub fn begin(&mut self) {
        self.falls_behind();
        self.came = None;
        (self.asked, self.late) = (None, 0.0);
        (self.again, self.rest) = (None, Duration::ZERO);
    }

    fn falls_behind(&mut self) {
        self.behind = true;
        self.shown.clear();
    }

    /// So many frames have come by now.
    fn comes(&mut self, frames: u64, now: Instant) {
        if self.came.is_none_or(|(_, before)| before != frames) {
            self.came = Some((now, frames));
        }
    }

    /// The frames that come a second: as the last ones did, but no quicker than those
    /// can that the lanes are at, none of which has come for so long.
    fn comes_at(&self, come: &ComingIn, now: Instant) -> Option<f64> {
        let quiet = self.came.map_or(0.0, |(last, _)| now.duration_since(last).as_secs_f64());
        come.rate.map(|rate| rate.min(come.lanes as f64 / quiet.max(1e-6)))
    }

    /// Behind, how long a frame is up, in frames of the Main: at the pace they
    /// come. The lanes hand them in several at a time; shown as they came, they ran
    /// and stood in turn. So some are held in hand -- as many as the lanes draw at
    /// once, or most of a second's -- and they go by a little slower with fewer than
    /// that, a little quicker with more.
    fn each(&self, every: i32, fps: f64, ahead: usize, come: &ComingIn, now: Instant) -> f64 {
        let least = f64::from(every.max(1));
        let Some(rate) = self.comes_at(come, now) else { return least };
        let level = (come.lanes as f64).max(rate * 0.75);
        let lean = 1.0 + 0.25 * ((level - ahead as f64) / level).max(-2.0);
        (fps / rate * lean).max(least)
    }

    /// The viewer has the frames ahead drawn in this pass.
    pub fn draws_ahead(&mut self) {
        self.drawn_in = self.passes;
    }

    fn seen(&self) -> bool {
        self.passes > 0 && self.drawn_in + 1 >= self.passes
    }

    /// A pass took so many seconds.
    pub fn painted(&mut self, seconds: f64) {
        self.took.rotate_left(1);
        self.took[7] = seconds;
    }

    /// What the next pass will take: as long as most of the last ones, but for the two
    /// slowest. (The first of all takes ten times as long as any after it.)
    fn cost(&self) -> f64 {
        let mut took = self.took;
        took.sort_by(f64::total_cmp);
        took[5]
    }

    /// A pass begins, so much later than it was asked for.
    fn woken(&mut self, now: Instant) {
        if let Some(late) = self.asked.take().and_then(|asked| now.checked_duration_since(asked)) {
            self.late += 0.2 * (late.as_secs_f64().min(0.05) - self.late);
        }
    }

    /// Whether the window is woken soon enough to be painted as each frame falls due. Where
    /// it is not, on a processor with more to do than it can, it is painted at every
    /// refresh, twice as often as there is something new -- but for a second only, then it
    /// is tried again; and for twice as long each time that it was too late once more.
    fn keeps_to(&mut self, pulse: &crate::pulse::Pulse, now: Instant) -> bool {
        if pulse.bears(self.late) {
            return true;
        }
        match self.again {
            Some(again) if now >= again => {
                // (Late but once, now, is too late.)
                (self.again, self.late) = (None, pulse.most_late() * 0.99);
                true
            }
            Some(_) => false,
            None => {
                self.rest = (self.rest * 2).clamp(Duration::from_secs(1), Duration::from_secs(16));
                self.again = Some(now + self.rest);
                false
            }
        }
    }

    fn show(&mut self) {
        let now = Instant::now();
        self.shown.push_back(now);
        while self.shown.front().is_some_and(|&t| now.duration_since(t) > RATE_OVER) {
            self.shown.pop_front();
        }
    }

    /// The frames shown a second, while they are slower than the Main's rate.
    pub fn rate(&self) -> Option<f64> {
        let (&first, &last) = (self.shown.front()?, self.shown.back()?);
        let over = last.duration_since(first).max(last.elapsed()).as_secs_f64();
        (self.behind && self.shown.len() > 1 && over > 0.0).then(|| (self.shown.len() - 1) as f64 / over)
    }
}

/// `--play-log <file>`: what playing showed, for measuring it. A line for each
/// pass in which the playhead or the picture up is another: the milliseconds
/// since it began, the playhead's frame, the picture's, whether the frames
/// came too slow for it, how many there are ahead of it, one after another,
/// and, where the system tells it, how hot the computer is (`wavy_media::heat`).
#[derive(Default)]
pub struct Log {
    into: Option<std::path::PathBuf>,
    began: Option<Instant>,
    last: (f64, Option<f64>, bool),
    lines: String,
}

impl Log {
    pub fn asked() -> Log {
        let mut words = wavy_core::place::words().skip_while(|a| a != "--play-log").skip(1);
        Log { into: words.next().map(Into::into), ..Log::default() }
    }

    /// The end of a pass: what it put up.
    pub fn note(&mut self, s: &State) {
        if self.into.is_none() || s.playing.is_none() {
            return;
        }
        let began = *self.began.get_or_insert_with(Instant::now);
        let now = (s.scene.frame, s.drawn.map(|d| d.0), s.pace.behind);
        if now != self.last || self.lines.is_empty() {
            self.last = now;
            let hot = wavy_media::heat().map_or_else(String::new, |h| h.to_string());
            self.lines += &format!("{:.1},{},{},{},{},{hot}\n", began.elapsed().as_secs_f64() * 1000.0, now.0, now.1.map_or(-1.0, |f| f), u8::from(now.2), s.prerender.there_after(now.0.floor() as i32));
        }
    }

    pub fn write(&self) {
        if let Some(path) = &self.into {
            let _ = std::fs::write(path, format!("ms,playhead,picture,behind,ahead,hot\n{}", self.lines));
        }
    }
}

/// Whether playing goes by the clock, whatever is drawn: asked for, or with
/// nothing that draws the frames ahead -- the picture held (Preview Audio
/// Only), motion being recorded, a side view, no viewer.
pub fn by_the_clock(s: &State) -> bool {
    s.viewer.shows.skip_frames || s.viewer.audio_only || s.recording.is_some() || s.viewer.side.view != 0 || !s.pace.seen()
}

/// The frame shown after `f` in the range played, round to its first; None
/// where it is played `once` and `f` is its last.
fn after(f: i32, (first, last): (i32, i32), every: i32, once: bool) -> Option<i32> {
    let every = every.clamp(1, (last - first + 1).max(1));
    if f < first || f > last {
        return Some(first);
    }
    let next = first + ((f - first) / every + 1) * every;
    if next <= last {
        Some(next)
    } else {
        (!once).then_some(first)
    }
}

/// Whether the frames of the next `ahead` are all there: enough to play in
/// time from here.
fn ready(f: i32, range: (i32, i32), every: i32, once: bool, ahead: i32, there: impl Fn(i32) -> bool) -> bool {
    let every = every.max(1);
    let steps = (ahead / every).min((range.1 - range.0) / every).max(1);
    let mut f = f;
    for _ in 0..steps {
        match after(f, range, every, once) {
            Some(next) if there(next) => f = next,
            Some(_) => return false,
            None => break,
        }
    }
    true
}

/// How many of the frames that follow are there, one after another: `most` at
/// the most.
fn in_hand(f: i32, range: (i32, i32), every: i32, once: bool, most: usize, there: impl Fn(i32) -> bool) -> usize {
    let mut f = f;
    (0..most).take_while(|_| after(f, range, every, once).filter(|&next| there(next)).inspect(|&next| f = next).is_some()).count()
}

/// The moment this pass is painted for: where the screen tells of its refreshes
/// (pulse.rs), the last one before it goes up, so that a frame is up from the same one
/// whenever the window happens to be painted. And what the clock is set to where it
/// starts to play in time: half a refresh before, so that where refreshes and frames
/// go together none falls due just on one.
fn moment(s: &mut State) -> (Instant, Instant) {
    let now = Instant::now();
    s.pace.woken(now);
    let pulse = crate::pulse::now();
    s.pace.up = pulse.map(|p| p.up_at(now, s.pace.cost(), s.pace.up));
    let (moment, start) = pulse.zip(s.pace.up).map_or((now, now), |(p, up)| (p.earlier(up, 1.0), p.earlier(up, 1.5)));
    // (Never back: the screen begins to tell while it plays already.)
    let moment = s.pace.moment.map_or(moment, |last| moment.max(last));
    s.pace.moment = Some(moment);
    (moment, start)
}

/// So many frames have gone by from `began` to the `moment`: what is due on it to two
/// microseconds has.
fn gone(began: Instant, moment: Instant, fps: f64) -> f64 {
    (moment.saturating_duration_since(began).as_secs_f64() + 2e-6) * fps
}

/// What the window is painted for next, playing.
#[derive(Debug, PartialEq)]
enum Next {
    /// The frame that falls due then.
    Due(Instant),
    /// This one, once it has come from the lanes.
    Come(i32),
}

/// What comes after the frame that is up.
fn next(s: &State, (began, from): (Instant, f64)) -> Next {
    let range = (s.scene.play_first(), s.scene.play_last());
    let fps = f64::from(s.scene.fps.max(1));
    let every = i32::from(s.viewer.shows.play_every);
    let due = if s.pace.behind && !by_the_clock(s) {
        let at = s.scene.frame.floor() as i32;
        if let Some(next) = after(at, range, every, s.viewer.shows.play_once).filter(|&next| !s.prerender.holds(next)) {
            return Next::Come(next);
        }
        stays(s, at).0
    } else {
        // (As it was when the playhead was moved: what has fallen due since is next.)
        let gone = gone(began, s.pace.moment.unwrap_or_else(Instant::now), fps);
        next_due(from - f64::from(range.0), gone, every, range.1 - range.0 + 1)
    };
    Next::Due(began + Duration::from_secs_f64((due / fps).clamp(0.0, 1e6)))
}

/// Behind, how long frame `at` is up, in frames of the Main, and whether there are
/// enough after it to play in time.
fn stays(s: &State, at: i32) -> (f64, bool) {
    let range = (s.scene.play_first(), s.scene.play_last());
    let (every, once) = (i32::from(s.viewer.shows.play_every), s.viewer.shows.play_once);
    let there = |f| s.prerender.holds(f);
    if (range.0..=range.1).contains(&at) && ready(at, range, every, once, s.prerender.enough(s.scene.fps.max(1)), there) {
        return (f64::from(every.max(1)), true);
    }
    // For as long as it is played for, at least.
    let ahead = in_hand(at, range, every, once, 4 * s.scene.fps.max(1) as usize, there);
    (s.pace.each(every, f64::from(s.scene.fps.max(1)), ahead, &s.prerender.coming_in(), Instant::now()), false)
}

/// How many frames into playing the next one falls due, `gone` frames into it: of a run
/// of `length` played round from `from` frames into it, only every `every`th shown.
fn next_due(from: f64, gone: f64, every: i32, length: i32) -> f64 {
    let length = f64::from(length.max(1));
    let every = f64::from(every).clamp(1.0, length);
    let into = (from + gone).rem_euclid(length);
    gone + (((into / every).floor() + 1.0) * every).min(length) - into
}

/// At the end of a pass: the window painted again as another frame goes up, and no
/// sooner; at every refresh only where the screen does not tell of them, where it is
/// woken too late for that, and while motion is being recorded. The frame waited for
/// wakes it (and a look now and then).
pub fn ask(s: &mut State, ctx: &egui::Context) {
    let Some(playing) = s.playing else { return };
    if s.recording.is_some() {
        return ctx.request_repaint();
    }
    match (next(s, playing), crate::pulse::now()) {
        (Next::Come(f), _) => {
            s.prerender.wake_for(f, ctx);
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        (Next::Due(at), Some(pulse)) if s.pace.keeps_to(&pulse, Instant::now()) => {
            let (now, at) = (Instant::now(), pulse.paint_at(at, s.pace.cost() + s.pace.late));
            s.pace.asked = Some(at.max(now));
            // (No wait at all would be two passes.)
            ctx.request_repaint_after(at.saturating_duration_since(now).max(Duration::from_micros(1)));
        }
        (Next::Due(_), _) => ctx.request_repaint(),
    }
}

/// Each pass of the window: the playhead moved on, playing.
pub fn advance(s: &mut State) {
    s.pace.passes += 1;
    let Some((began, from)) = s.playing else {
        s.pace.behind = false;
        return;
    };
    let range = (s.scene.play_first(), s.scene.play_last());
    let (first, last) = range;
    let fps = f64::from(s.scene.fps.max(1));
    let every = i32::from(s.viewer.shows.play_every);
    let once = s.viewer.shows.play_once;
    let (moment, start) = moment(s);
    let gone = gone(began, moment, fps);
    let stop = |s: &mut State| {
        s.playing = None;
        s.pace.behind = false;
        s.viewer.audio_only = false;
        s.scene.frame = f64::from(last);
    };
    if by_the_clock(s) {
        s.pace.behind = false;
        if over(once, from + gone, last) {
            return stop(s);
        }
        s.scene.frame = f64::from(frame(from + gone, first, last - first + 1, every));
        return;
    }
    // (What the lanes have made since the last pass is there for this one.)
    s.prerender.take_in(s.scene.frame, first, last);
    let now = s.scene.frame.floor() as i32;
    let come = s.prerender.coming_in();
    s.pace.comes(come.frames, Instant::now());
    if s.pace.behind {
        // A second of frames ahead: in time from here, and the sound with it. From the
        // next one, as that falls due; from the one that is up only where it has just
        // come up, as playing begins. (From that one always, it was up twice as long as
        // any other: a hitch each time.)
        let (each, ready) = stays(s, now);
        if ready && gone < each * 0.25 {
            s.pace.behind = false;
            s.playing = Some((start, f64::from(now)));
            return;
        }
        if gone < each {
            return;
        }
        match after(now, range, every, once) {
            None => stop(s),
            Some(next) if s.prerender.holds(next) => {
                let late = Duration::from_secs_f64(((gone - each) / fps).min(each / fps));
                s.scene.frame = f64::from(next);
                s.playing = Some((if ready { start } else { moment - late }, f64::from(next)));
                s.pace.behind = !ready;
                s.pace.show();
            }
            // Not there yet: the playhead waits with the picture.
            Some(_) => {}
        }
        return;
    }
    // In time: to where the clock is, as far as the frames are there.
    if over(once, from + gone, last) {
        return stop(s);
    }
    let due = frame(from + gone, first, last - first + 1, every);
    let mut at = now;
    let grid = first + (now - first).max(0) / every.max(1) * every.max(1);
    if due != grid {
        for _ in first..=last {
            match after(at, range, every, once) {
                Some(next) if s.prerender.holds(next) => at = next,
                _ => {
                    s.pace.falls_behind();
                    break;
                }
            }
            if at == due {
                break;
            }
        }
    }
    s.scene.frame = f64::from(at);
    if s.pace.behind {
        s.playing = Some((moment, f64::from(at)));
    }
}

/// View > Playback > Play at the Resolution Chosen.
pub fn toggle_whole(s: &mut State) {
    let on = !s.viewer.shows.play_whole;
    s.viewer.shows.play_whole = on;
    wavy_script::settings::app_set("preview", "playEveryPixel", &wavy_script::V::from(on));
    s.status = if on {
        "Playing and dragging draw the resolution chosen, however small the viewer shows it.".into()
    } else {
        "Playing and dragging draw as many pixels as the viewer shows; at rest the frame has the resolution chosen.".into()
    };
}

/// View > Playback > Skip Frames to Stay in Time.
pub fn toggle_skip(s: &mut State) {
    let on = !s.viewer.shows.skip_frames;
    s.viewer.shows.skip_frames = on;
    wavy_script::settings::app_set("preview", "skipFrames", &wavy_script::V::from(on));
    s.status = if on { "Playback keeps to the clock and the sound; frames too slow to draw are left out.".into() } else { "Playback shows every frame as it is drawn, then plays them in time with the sound.".into() };
}

/// The frame playback shows `elapsed` frames into a run over
/// [first, first + length): every frame, or with `every` above 1 only every
/// so many -- counted from `first`, so the same frames come round each time
/// and the pre-render can draw just those (`shows`).
pub fn frame(elapsed: f64, first: i32, length: i32, every: i32) -> i32 {
    let length = length.max(1);
    let every = every.clamp(1, length);
    let mut into = (elapsed - f64::from(first)) % f64::from(length);
    into = into.floor();
    let mut into = into as i32;
    if into < 0 {
        into += length;
    }
    first + into / every * every
}

/// Whether playback over a run that starts at `first` shows `frame`.
pub fn shows(frame: i32, first: i32, every: i32) -> bool {
    every <= 1 || frame < first || (frame - first) % every == 0
}

/// View > Playback > Loop Playback: the play range over and over, or once, the
/// playhead resting on its last frame.
pub fn toggle_loop(s: &mut State) {
    let once = !s.viewer.shows.play_once;
    s.viewer.shows.play_once = once;
    wavy_script::settings::app_set("preview", "playOnce", &wavy_script::V::from(once));
    s.status = if once { "Playback stops at the end of the play range.".into() } else { "Playback goes round the play range until it is stopped.".into() };
}

/// Whether playing once is over `elapsed` frames in, the range ending at `last`.
pub fn over(once: bool, elapsed: f64, last: i32) -> bool {
    once && elapsed >= f64::from(last) + 1.0
}

/// View > Playback Frames > Every Frame ... Every 5th Frame.
pub fn set_every(s: &mut State, every: i32) {
    choose(s, every);
    wavy_script::settings::app_set("preview", "playEvery", &wavy_script::V::from(s.viewer.shows.play_every as i32));
}

/// The choice made and said (the settings are written by `set_every`).
fn choose(s: &mut State, every: i32) {
    let every = every.clamp(1, 5);
    s.viewer.shows.play_every = every as u8;
    let name = ["Every Frame", "Every 2nd Frame", "Every 3rd Frame", "Every 4th Frame", "Every 5th Frame"][(every - 1) as usize];
    s.status = if every == 1 {
        "Playback shows every frame.".into()
    } else {
        format!("Playback shows {}: lighter to play. Stopped or scrubbed, every frame shows, and exports keep them all.", name.to_lowercase())
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_counts_its_frames_from_the_first() {
        // The Qt program's own checks.
        assert_eq!((frame(13.7, 10, 20, 1), frame(13.7, 10, 20, 2), frame(14.2, 10, 20, 2)), (13, 12, 14));
        assert_eq!((frame(28.2, 10, 20, 3), frame(29.9, 10, 20, 3), frame(31.5, 10, 20, 3), frame(33.1, 10, 20, 3)), (28, 28, 10, 13));
        assert_eq!((frame(55.0, 0, 120, 5), frame(59.9, 0, 120, 5), frame(4.0, 10, 20, 2)), (55, 55, 24));
        assert!(shows(12, 10, 2) && !shows(13, 10, 2) && shows(13, 10, 1) && shows(16, 10, 3) && !shows(17, 10, 3) && shows(5, 10, 3));
    }

    #[test]
    fn the_next_frame_goes_round_the_range() {
        let range = (10, 29);
        assert_eq!((after(10, range, 1, false), after(29, range, 1, false), after(29, range, 1, true)), (Some(11), Some(10), None));
        // Every 3rd, counted from the first: 10, 13, ... 28.
        assert_eq!((after(10, range, 3, false), after(12, range, 3, false), after(28, range, 3, false)), (Some(13), Some(13), Some(10)));
        // From outside it, from its first.
        assert_eq!((after(3, range, 1, false), after(40, range, 1, true)), (Some(10), Some(10)));
        let kept = |f: i32| (10..=20).contains(&f);
        assert!(ready(12, range, 1, false, 8, kept) && !ready(12, range, 1, false, 9, kept));
        // Round its end, and once: as far as it goes.
        assert!(!ready(25, range, 1, false, 5, kept) && ready(27, range, 1, true, 8, |f| f <= 29) && ready(28, range, 1, false, 5, |f| f >= 28 || f < 15));
        let hand = |f, every, once, most, there: &dyn Fn(i32) -> bool| in_hand(f, range, every, once, most, there);
        assert_eq!((hand(12, 1, false, 60, &kept), hand(12, 1, false, 3, &kept), hand(25, 1, false, 60, &kept)), (8, 3, 0));
        assert_eq!((hand(13, 3, false, 60, &kept), hand(27, 1, true, 60, &|_| true), hand(27, 1, false, 60, &|_| true)), (2, 2, 60));
    }

    #[test]
    fn frames_that_come_in_bunches_go_by_evenly() {
        // Eight at once every 800 milliseconds: ten a second.
        let (began, mut pace) = (Instant::now(), Pace::default());
        let at = |ms: u64| began + Duration::from_millis(ms);
        let come = |frames, ms: Option<f64>| ComingIn { frames, lanes: 8, rate: ms.map(|ms| 8000.0 / ms) };
        pace.comes(0, at(0));
        assert_eq!(pace.each(1, 30.0, 0, &come(0, None), at(0)), 1.0, "nothing is known yet");
        let come = come(8, Some(800.0));
        pace.comes(8, at(4000));
        pace.comes(8, at(4500));
        assert!((pace.comes_at(&come, at(4700)).unwrap() - 10.0).abs() < 1e-6, "until the next are due");
        assert!(pace.comes_at(&come, at(6000)).unwrap() < 8.0, "and slower once they are late");
        // Shown one every three of the Main's frames, with as many in hand as they come at once.
        let up = |ahead: usize| pace.each(1, 30.0, ahead, &come, at(4000));
        assert!((up(8) - 3.0).abs() < 1e-6 && up(1) > 3.2 && up(1) < 3.8 && up(16) < 2.4 && up(60) >= 1.0, "{} {} {}", up(1), up(8), up(16));
        // Never quicker than they are to be played.
        assert_eq!((pace.each(5, 30.0, 8, &come, at(4000)), pace.each(1, 5.0, 8, &come, at(4000))), (5.0, 1.0));
        // Played so, eight every 800 milliseconds from the start: once under way, all of
        // them go by, and none is up much longer than another.
        let (mut pace, mut there, mut shown, mut up) = (Pace::default(), 0u64, 0u64, Vec::new());
        let mut since = 0;
        for ms in (0..24_000).step_by(10) {
            there = there.max(ms / 800 * 8);
            pace.comes(there, at(ms));
            let come = ComingIn { frames: there, lanes: 8, rate: (there > 0).then_some(10.0) };
            let each = pace.each(1, 30.0, (there - shown) as usize, &come, at(ms));
            if there > shown && (ms - since) as f64 * 0.03 >= each {
                shown += 1;
                up.push(ms - since);
                since = ms;
            }
        }
        let steady = &up[up.len() / 4..];
        assert!(there - shown <= 16 && steady.iter().all(|&ms| (70..=130).contains(&ms)), "{shown} of {there}: {steady:?}");
    }

    /// One slow pass, or two, are not what the next one is thought to take; many are.
    #[test]
    fn a_slow_pass_or_two_change_nothing() {
        let mut pace = Pace::default();
        (0..8).for_each(|_| pace.painted(0.004));
        (pace.painted(0.3), pace.painted(0.12));
        assert_eq!(pace.cost(), 0.004);
        (0..4).for_each(|n| pace.painted(0.004 + f64::from(n) / 1000.0));
        assert_eq!(pace.cost(), 0.007);
        (0..3).for_each(|_| pace.painted(0.02));
        assert_eq!(pace.cost(), 0.02);
    }

    /// The window is painted next just as another frame goes up: the one there is until
    /// then, and another from then on, round the range and every so many of them.
    #[test]
    fn woken_late_for_a_while_it_keeps_to_the_pulse_again_after() {
        let start = Instant::now();
        let pulse = crate::pulse::Pulse::every(start, 1.0 / 60.0);
        let mut pace = Pace::default();
        pace.begin();
        // 30 frames a second on a screen of 60, for so many seconds, each pass `late` by so
        // many: how often it was painted, and how often a frame was up a refresh too long.
        let mut now = start;
        let mut play = |pace: &mut Pace, seconds: u64, late: f64| {
            let (mut passes, mut missed) = (0, 0);
            let end = now + Duration::from_secs(seconds);
            while now < end {
                passes += 1;
                pace.woken(now);
                if pace.keeps_to(&pulse, now) {
                    now += Duration::from_secs_f64(1.0 / 30.0);
                    pace.asked = Some(now);
                    now += Duration::from_secs_f64(late);
                    missed += i32::from(late > pulse.most_late());
                } else {
                    now += Duration::from_secs_f64(1.0 / 60.0);
                }
            }
            (passes, missed)
        };
        let (passes, missed) = play(&mut pace, 10, 0.0);
        assert!((299..=302).contains(&passes) && missed == 0, "in time: {passes}, {missed}");
        // Busy: every refresh, and the pulse tried now and then, once each time.
        let (passes, missed) = play(&mut pace, 30, 0.012);
        assert!(passes > 1700 && (4..=16).contains(&missed), "late: {passes}, {missed}");
        // No longer: before it is given up for good it is tried again.
        let (_, missed) = play(&mut pace, 17, 0.0);
        let (passes, late) = play(&mut pace, 10, 0.0);
        assert!((299..=302).contains(&passes) && missed + late == 0, "after: {passes}, {missed}, {late}");
    }

    #[test]
    fn the_next_one_falls_due_as_the_picture_changes() {
        for (first, length, every) in [(0, 60, 1), (10, 20, 1), (10, 20, 3), (0, 10, 4), (5, 1, 1), (0, 7, 5)] {
            for step in 0..400 {
                let (from, gone) = (f64::from(first) + f64::from(step % 9) * 0.7, f64::from(step) * 0.17);
                let shown = |gone: f64| frame(from + gone, first, length, every);
                let due = next_due(from - f64::from(first), gone, every, length);
                assert!(due > gone && due - gone <= f64::from(every) + 1e-9, "{first} {length} {every}: {gone} then {due}");
                assert_eq!(shown(gone), shown(due - 1e-6), "{first} {length} {every}: {from} and {gone}");
                assert!(length == 1 || shown(due + 1e-6) != shown(gone), "{first} {length} {every}: {from} and {gone}, due {due}");
            }
        }
    }

    /// Behind, it is painted when the frame there is has been up for long enough, and for
    /// one that is not there once it comes; in time, as the clock has it.
    #[test]
    fn it_is_painted_for_what_comes_next() {
        let mut s = State::for_tests();
        (s.scene.frames, s.scene.fps, s.scene.frame) = (120, 30, 0.0);
        advance(&mut s);
        s.pace.draws_ahead();
        s.toggle_play();
        let next = |s: &State| next(s, s.playing.expect("playing"));
        assert_eq!(next(&s), Next::Come(1));
        s.prerender.keep_for_tests(1..=1);
        let began = s.playing.expect("playing").0;
        assert_eq!(next(&s), Next::Due(began + Duration::from_secs_f64(1.0 / 30.0)));
        later(&mut s, 40);
        assert_eq!((s.scene.frame, next(&s)), (1.0, Next::Come(2)));
        // All there: in time, each as it falls due from where that began.
        s.prerender.keep_for_tests(0..=119);
        later(&mut s, 1);
        assert!(!s.pace.behind);
        later(&mut s, 510);
        let began = s.playing.expect("playing").0;
        assert_eq!((s.scene.frame, next(&s)), (16.0, Next::Due(began + Duration::from_secs_f64(16.0 / 30.0))));
        // Nothing is asked for once it stands.
        s.playing = None;
        let (ctx, asked) = (egui::Context::default(), std::sync::Arc::new(std::sync::Mutex::new(0)));
        let count = asked.clone();
        ctx.set_request_repaint_callback(move |_| *count.lock().unwrap() += 1);
        ask(&mut s, &ctx);
        assert_eq!(*asked.lock().unwrap(), 0);
    }

    /// Time goes on for the playhead: as if it had begun `ms` ago.
    fn later(s: &mut State, ms: u64) {
        let from = s.playing.expect("playing").1;
        s.playing = Some((Instant::now() - Duration::from_millis(ms), from));
        advance(s);
        s.pace.draws_ahead();
    }

    #[test]
    fn the_playhead_goes_with_the_frames_as_they_are_drawn() {
        let mut s = State::for_tests();
        (s.scene.frames, s.scene.fps, s.scene.frame) = (120, 30, 0.0);
        advance(&mut s);
        s.pace.draws_ahead();
        s.toggle_play();
        // Nothing drawn yet: it stays with the picture, whatever the clock says.
        later(&mut s, 2000);
        assert_eq!((s.scene.frame, s.pace.behind), (0.0, true));
        // A few are: one after the other, and no further than they go.
        s.prerender.keep_for_tests(1..=3);
        for frame in [1.0, 2.0, 3.0, 3.0] {
            later(&mut s, 400);
            assert_eq!((s.scene.frame, s.pace.behind), (frame, true));
        }
        assert!(s.pace.rate().is_some_and(|r| r > 0.0));
        // Not sooner than the Main's rate has them.
        s.prerender.keep_for_tests(4..=5);
        later(&mut s, 40);
        assert_eq!(s.scene.frame, 4.0);
        later(&mut s, 1);
        assert_eq!(s.scene.frame, 4.0);
        // A second of them ahead: in time from there, the sound with it.
        s.prerender.keep_for_tests(5..=60);
        later(&mut s, 1);
        assert_eq!((s.scene.frame, s.pace.behind, s.playing.map(|p| p.1)), (4.0, false, Some(4.0)));
        later(&mut s, 510);
        assert_eq!((s.scene.frame, s.pace.behind, s.playing.map(|p| p.1)), (19.0, false, Some(4.0)));
        // As far as they are there, the clock past them.
        later(&mut s, 3000);
        assert_eq!((s.scene.frame, s.pace.behind), (60.0, true));
        // Enough of them while one is up: in time from the next, once this has been up
        // for as long as any.
        s.prerender.keep_for_tests(60..=100);
        later(&mut s, 20);
        assert_eq!((s.scene.frame, s.pace.behind), (60.0, true));
        later(&mut s, 34);
        assert_eq!((s.scene.frame, s.pace.behind, s.playing.map(|p| p.1)), (61.0, false, Some(61.0)));
        later(&mut s, 3000);
        assert_eq!((s.scene.frame, s.pace.behind), (100.0, true));
        // All there: round the range, never out of time.
        s.prerender.keep_for_tests(0..=119);
        later(&mut s, 1);
        assert!(!s.pace.behind);
        later(&mut s, 2110);
        assert_eq!((s.scene.frame, s.pace.behind), (43.0, false));
    }

    #[test]
    fn by_the_clock_the_playhead_waits_for_nothing() {
        let mut s = State::for_tests();
        (s.scene.frames, s.scene.fps, s.scene.frame) = (120, 30, 0.0);
        advance(&mut s);
        s.pace.draws_ahead();
        s.viewer.shows.skip_frames = true;
        s.toggle_play();
        later(&mut s, 1010);
        assert_eq!((s.scene.frame, s.pace.behind), (30.0, false));
        // No viewer to draw them: the same, without being asked.
        s.viewer.shows.skip_frames = false;
        s.playing = Some((Instant::now() - Duration::from_millis(1060), 0.0));
        advance(&mut s);
        assert_eq!((s.scene.frame, s.pace.behind, s.playing.map(|p| p.1)), (30.0, true, Some(30.0)));
        s.playing = Some((Instant::now() - Duration::from_millis(510), 30.0));
        advance(&mut s);
        assert_eq!((s.scene.frame, s.pace.behind), (45.0, false));
    }

    #[test]
    fn played_once_it_stops_at_the_end() {
        assert!(!over(false, 500.0, 99) && !over(true, 99.9, 99) && over(true, 100.0, 99));
    }

    #[test]
    fn the_menu_sets_and_says_it() {
        let mut s = State::for_tests();
        choose(&mut s, 3);
        assert_eq!(s.viewer.shows.play_every, 3);
        assert!(s.status.starts_with("Playback shows every 3rd frame: lighter to play."), "{}", s.status);
        choose(&mut s, 1);
        assert_eq!(s.status, "Playback shows every frame.");
        choose(&mut s, 9);
        assert_eq!(s.viewer.shows.play_every, 5);
    }
}
