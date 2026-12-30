//! `--drag <file>`: values dragged by the program itself, as a person drags a
//! slider, and how soon what they change is seen, for measuring it. A line of
//! the file is a drag, `frame|layer|value|from|to|ms`: the layer by its name or
//! `#` and its place, the value as `Effect/setting`, a property's key in a
//! project ("rotation") or its curve's id; `playhead` is the playhead itself,
//! dragged from one frame to another, `playhead by keys` the same without
//! anything being dragged. Each is begun once the frame it is at
//! stands still, goes there and back, and is let go of; `<file>.csv` has a line
//! for each, and the window closes after the last. With one more number, `|ms`,
//! the Main is played for so long from there, as by one who lets go and presses
//! the key.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui;
use wavy_core::project::model::PROPERTY_KEYS;
use wavy_core::project::Json;

use crate::app::State;

/// Dragged as a value of any layer's; and gone through frame by frame, as with a
/// key held down.
const PLAYHEAD: &str = "playhead";
const BY_KEYS: &str = "playhead by keys";
/// How long a frame stands before a drag, as it does before a person begins.
const LOOKED_AT: Duration = Duration::from_millis(900);
/// How long after letting go of it a person presses the key to play, about.
const REACHED_FOR: Duration = Duration::from_millis(300);
/// How long anything is waited for before it is given up.
const PATIENCE: Duration = Duration::from_secs(30);

struct Drag {
    frame: f64,
    layer: String,
    value: String,
    from: f64,
    to: f64,
    long: Duration,
    plays: Option<Duration>,
}

impl Drag {
    fn read(line: &str) -> Option<Drag> {
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        let [frame, layer, value, from, to, ms, plays @ ..] = parts.as_slice() else { return None };
        let long = |ms: &str| ms.parse().ok().map(Duration::from_millis);
        Some(Drag { frame: frame.parse().ok()?, layer: (*layer).into(), value: (*value).into(), from: from.parse().ok()?, to: to.parse().ok()?, long: long(ms)?, plays: plays.first().and_then(|ms| long(ms)) })
    }

    fn layer_in(&self, s: &State) -> Option<usize> {
        match self.layer.strip_prefix('#') {
            Some(n) => n.parse().ok().filter(|&n: &usize| n < s.scene.layers.len()),
            None => s.scene.layers.iter().position(|l| l.name == self.layer.as_str()),
        }
    }

    fn moves_playhead(&self) -> bool {
        self.value == PLAYHEAD || self.value == BY_KEYS
    }

    /// The frame it is let go at.
    fn ends_at(&self) -> f64 {
        if self.moves_playhead() { self.from.round() } else { self.frame }
    }

    fn set(&self, s: &mut State, li: usize, v: f64) {
        if self.moves_playhead() {
            s.scene.frame = v.round();
            return;
        }
        let index = PROPERTY_KEYS.iter().position(|k| *k == self.value).or_else(|| s.scene.layers[li].find_extra(&self.value.as_str().into()));
        match (index, self.value.split_once('/')) {
            (Some(index), _) => {
                crate::properties::set_value(s, li, index, v);
                s.mark();
            }
            (None, Some((effect, id))) => crate::effects::set_setting(s, li, effect, id, Json::Double(v)),
            _ => {}
        }
    }
}

enum Now {
    Begins(Instant),
    /// The frame up as it is since then.
    Stands(Instant, Instant),
    Dragging(Instant),
    LetGo(Instant),
    /// Let go of then, and seen as it is by now.
    Done(Instant),
    Playing(Instant, f64),
}

/// What one drag came to.
#[derive(Default)]
struct Seen {
    passes: u32,
    /// The change counts and the frames the values were set at, and when.
    set: Vec<((u64, u64), Instant)>,
    /// When a picture that differs from the one before went up, and how long
    /// after its value was set.
    changed: Vec<(Instant, f64)>,
    whole: u32,
    quick: Vec<f64>,
    /// The playhead's: how many frames from it the one up was, pass for pass.
    off: Vec<f64>,
    /// Played after it: each frame that went up, and when.
    played: Vec<(Instant, f64)>,
}

#[derive(Default)]
pub struct Drags {
    file: Option<std::path::PathBuf>,
    to_do: VecDeque<Drag>,
    now: Option<Now>,
    seen: Seen,
    up: Option<(usize, u64)>,
    lines: String,
}

pub fn asked() -> bool {
    wavy_core::place::words().any(|a| a == "--drag")
}

impl Drags {
    pub fn asked() -> Drags {
        let file = wavy_core::place::words().skip_while(|a| a != "--drag").nth(1).map(std::path::PathBuf::from);
        let to_do = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| t.lines().filter_map(Drag::read).collect()).unwrap_or_default();
        Drags { file, to_do, ..Drags::default() }
    }

    /// A drag's line ended, the file written with it: the next.
    fn next(&mut self, more: &str) {
        self.lines += &format!("{more}\n");
        if let Some(file) = &self.file {
            let head = "frame,layer,value,passes_s,changes_seen_s,whole_s,lag_ms,worst_lag_ms,longest_gap_ms,step_ms,let_go_ms,level,first_ms,off_frames,worst_off_frames,play_late_ms,play_stood_ms";
            let _ = std::fs::write(file.with_extension("csv"), format!("{head}\n{}", self.lines));
        }
        self.to_do.pop_front();
    }

    /// The start of a pass: the value as the drag has it by now.
    pub fn step(&mut self, ctx: &egui::Context, s: &mut State) {
        if self.file.is_none() {
            return;
        }
        ctx.request_repaint();
        let id = egui::Id::unique("a drag played");
        let Some(drag) = self.to_do.front() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let Some(li) = drag.layer_in(s) else {
            self.lines += &format!("{},{},{},,,,,,,,no such layer\n", drag.frame, drag.layer, drag.value);
            self.to_do.pop_front();
            return;
        };
        let now = Instant::now();
        let next = match self.now.take() {
            None => {
                s.scene.frame = drag.frame;
                s.chosen = Some(li);
                drag.set(s, li, drag.from);
                Now::Begins(now)
            }
            Some(Now::Begins(since)) if crate::preview::shown_as_it_is(s) || since.elapsed() > PATIENCE => Now::Stands(since, now),
            Some(Now::Stands(began, since)) if since.elapsed() >= LOOKED_AT => {
                let _ = began;
                self.seen = Seen::default();
                s.history.checkpoint(&s.scene);
                if drag.value != BY_KEYS {
                    ctx.set_dragged_id(id);
                }
                Now::Dragging(now)
            }
            Some(Now::Dragging(since)) if since.elapsed() >= drag.long => {
                ctx.stop_dragging();
                if drag.moves_playhead() {
                    s.scene.frame = drag.ends_at();
                }
                Now::LetGo(now)
            }
            Some(Now::LetGo(since)) if crate::preview::shown_as_it_is(s) || since.elapsed() > PATIENCE => {
                let let_go = since.elapsed().as_secs_f64() * 1000.0;
                let long = drag.long.as_secs_f64();
                let seen = &mut self.seen;
                let mut lags: Vec<f64> = seen.changed.iter().map(|c| c.1).filter(|late| !late.is_nan()).collect();
                lags.sort_by(f64::total_cmp);
                seen.quick.sort_by(f64::total_cmp);
                let mut off = std::mem::take(&mut seen.off);
                off.sort_by(f64::total_cmp);
                let middle = |v: &[f64]| v.get(v.len() / 2).copied().unwrap_or(f64::NAN);
                let first = seen.set.first().map(|s| s.1);
                let times: Vec<f64> = first.into_iter().chain(seen.changed.iter().map(|c| c.0)).chain([since]).zip(first.into_iter().flat_map(|f| std::iter::repeat(f))).map(|(t, f)| t.saturating_duration_since(f).as_secs_f64() * 1000.0).collect();
                let gap = times.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
                self.lines += &format!(
                    "{},{},{},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.0},{},{:.0},{:.0},{:.0}",
                    drag.frame,
                    drag.layer,
                    drag.value,
                    f64::from(seen.passes) / long,
                    seen.changed.len() as f64 / long,
                    f64::from(seen.whole) / long,
                    middle(&lags),
                    lags.last().copied().unwrap_or(f64::NAN),
                    gap,
                    middle(&seen.quick),
                    let_go,
                    s.live.drag.level,
                    times.get(1).copied().unwrap_or(f64::NAN),
                    middle(&off),
                    off.last().copied().unwrap_or(f64::NAN),
                );
                if drag.plays.is_none() {
                    self.next(",,");
                    return;
                }
                Now::Done(since)
            }
            Some(Now::Done(since)) if since.elapsed() >= REACHED_FOR => {
                let from = s.scene.frame;
                s.toggle_play();
                Now::Playing(now, from)
            }
            Some(Now::Playing(since, from)) if drag.plays.is_none_or(|long| since.elapsed() >= long) => {
                s.toggle_play();
                // How far behind the clock it was at the end, and the longest a
                // frame stood.
                let ms = |t: Instant| t.saturating_duration_since(since).as_secs_f64() * 1000.0;
                let played = std::mem::take(&mut self.seen.played);
                let late = played.last().map_or(f64::NAN, |&(t, f)| ms(t) - (f - from) * 1000.0 / f64::from(s.scene.fps.max(1)));
                let times: Vec<f64> = std::iter::once(0.0).chain(played.iter().map(|p| ms(p.0))).collect();
                let stood = times.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
                self.next(&format!(",{late:.0},{stood:.0}"));
                return;
            }
            Some(as_it_is) => as_it_is,
        };
        if let Now::Dragging(since) = &next {
            // (There and back again, a step for each pass.)
            let part = since.elapsed().as_secs_f64() / drag.long.as_secs_f64().max(1e-3);
            let way = 1.0 - (part * 2.0 - 1.0).abs();
            if drag.value != BY_KEYS {
                ctx.set_dragged_id(id);
            }
            drag.set(s, li, drag.from + (drag.to - drag.from) * way);
            self.seen.passes += 1;
            let set = (s.live.stamp(s.changes, s.viewer.side.stamp(), &s.group, s.draft), s.scene.frame.to_bits());
            if self.seen.set.last().is_none_or(|last| last.0 != set) {
                self.seen.set.push((set, now));
            }
        }
        self.now = Some(next);
    }

    /// The end of a pass: what is up.
    pub fn note(&mut self, s: &State) {
        if self.file.is_none() {
            return;
        }
        if let (Some(Now::Playing(..)), Some(k)) = (&self.now, s.drawn) {
            if self.seen.played.last().is_none_or(|last| last.1 != k.0) {
                self.seen.played.push((Instant::now(), k.0));
            }
            return;
        }
        let Some(picture) = s.shown_frame.as_ref() else { return };
        let dragging = matches!(self.now, Some(Now::Dragging(_)));
        let playhead = self.to_do.front().is_some_and(Drag::moves_playhead);
        if let Some(k) = s.drawn.filter(|_| dragging && playhead) {
            self.seen.off.push((k.0 - s.scene.frame).abs());
        }
        let at = std::sync::Arc::as_ptr(picture) as usize;
        if self.up.is_some_and(|u| u.0 == at) {
            return;
        }
        let marks = picture.data().chunks_exact(8).fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from_le_bytes(b.try_into().expect("eight"))).wrapping_mul(0x100000001b3).rotate_left(17));
        let other = self.up.is_none_or(|u| u.1 != marks);
        self.up = Some((at, marks));
        if !dragging {
            return;
        }
        self.seen.quick.push(s.live.quick_ms);
        self.seen.whole += u32::from(!s.live.shown_lacked);
        if let Some(k) = s.drawn.filter(|_| other) {
            let set = self.seen.set.iter().rev().find(|(set, _)| *set == (k.2, k.0.to_bits()));
            // (The playhead's: a frame it is not on is told by how far off it is.)
            if let Some(late) = set.map(|set| set.1.elapsed().as_secs_f64() * 1000.0).filter(|_| !playhead || k.0 == s.scene.frame).or(playhead.then_some(f64::NAN)) {
                self.seen.changed.push((Instant::now(), late));
            }
        }
    }
}
