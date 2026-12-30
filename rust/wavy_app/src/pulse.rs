//! When the screen puts up its next picture.
//!
//! Painted at every refresh while the Main plays, the window is mostly painted for
//! nothing: at 30 frames a second on a screen of 100 every picture three times and
//! more, a third of a core here and most of one on a slow processor, which the
//! frames ahead could be drawn with. Painted just when a frame falls due, it would
//! go by unevenly: handed over now a little before the screen takes it and now a
//! little after, a picture is up for a refresh too many or too few.
//!
//! So the screen is asked for its pulse -- when it refreshed, and how often it does
//! -- and playing keeps to it. Which frame a picture of the window shows is settled by
//! the refresh it goes up at (`up_at`), not by whatever moment it happens to be painted
//! at; and it is painted once for each frame, to be handed over well between two
//! refreshes (`paint_at`), where a few milliseconds either way change nothing.
//!
//! A screen that does not tell is painted at every refresh, as before
//! (`--every-refresh` has it so on any).

use std::time::{Duration, Instant};

use eframe::egui;

/// A screen's refreshes: one of them, and the seconds between two.
#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    beat: Instant,
    period: f64,
}

impl Pulse {
    /// The refresh at which a picture begun at `now` goes up, `cost` seconds in the
    /// making: the next one once it is handed over, which it has to be a little before
    /// (a tenth of a refresh on a Mac of 100 a second, measured with a window that says
    /// when its pictures were up). Each takes one picture: where the last one is still to
    /// go up then, at `last`, it is the one after.
    pub fn up_at(&self, now: Instant, cost: f64, last: Option<Instant>) -> Instant {
        let next = (self.beats(now) + cost / self.period + 0.1).floor() + 1.0;
        let taken = last.is_some_and(|last| self.beats(last).round() >= next);
        self.nth(next + f64::from(u8::from(taken)))
    }

    /// So many refreshes before `at`.
    pub fn earlier(&self, at: Instant, refreshes: f64) -> Instant {
        self.nth(self.beats(at) - refreshes)
    }

    /// When to begin painting the frame due at `due`, which takes `cost` seconds: it is
    /// handed over after the first refresh by which it is due and well before the next,
    /// at which it goes up. (What takes long begins before it is due: a window painted
    /// now and then takes two and three times as long for it as one that always is, on a
    /// processor that rests in between.)
    pub fn paint_at(&self, due: Instant, cost: f64) -> Instant {
        // (Due on a refresh to the microsecond is due at that one.)
        self.nth((self.beats(due) - 1e-6 / self.period).ceil() + 0.4 - cost / self.period)
    }

    /// How many seconds late a window can be woken and still keep to it.
    pub fn most_late(&self) -> f64 {
        self.period * 0.4
    }

    /// Whether one woken `late` by so many can.
    pub fn bears(&self, late: f64) -> bool {
        late < self.most_late()
    }

    #[cfg(test)]
    pub fn every(beat: Instant, period: f64) -> Pulse {
        Pulse { beat, period }
    }

    /// `at` in refreshes from the one known.
    fn beats(&self, at: Instant) -> f64 {
        let seconds = match at.checked_duration_since(self.beat) {
            Some(after) => after.as_secs_f64(),
            None => -self.beat.duration_since(at).as_secs_f64(),
        };
        seconds / self.period
    }

    fn nth(&self, n: f64) -> Instant {
        let away = Duration::from_secs_f64((n * self.period).abs());
        if n >= 0.0 { self.beat + away } else { self.beat.checked_sub(away).unwrap_or(self.beat) }
    }

    /// One a screen can have: 20 to 1000 a second, and told of not long ago.
    fn sound(self, now: Instant) -> Option<Pulse> {
        let fresh = now.checked_duration_since(self.beat).is_none_or(|ago| ago < Duration::from_secs(2));
        (fresh && (0.001..=0.05).contains(&self.period)).then_some(self)
    }
}

/// Whether the screen is listened to at all.
fn asked() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| !wavy_core::place::words().any(|a| a == "--every-refresh"))
}

/// The screen's pulse, where it is known; `listen` first.
pub fn now() -> Option<Pulse> {
    // (What the tests play goes by the clock alone.)
    if cfg!(test) {
        return None;
    }
    told()
}

/// The first refresh after `at`, where the screen tells of them.
#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
pub fn refresh_after(at: Instant) -> Option<Instant> {
    let pulse = now()?;
    Some(pulse.nth(pulse.beats(at).floor() + 1.0))
}

fn told() -> Option<Pulse> {
    asked().then(screen::pulse).flatten()?.sound(Instant::now())
}

/// The screen the window is on listened to while the Main plays, and no longer.
pub fn listen(on: bool, ctx: &egui::Context) {
    if asked() {
        screen::listen(on, if on { middle(ctx) } else { None });
    }
}

/// The middle of the window, in what the system places its screens by: points on a Mac,
/// pixels elsewhere.
fn middle(ctx: &egui::Context) -> Option<[i32; 2]> {
    let window = ctx.input(|i| i.viewport().outer_rect.or(i.viewport().inner_rect))?;
    let per = if cfg!(target_os = "macos") { ctx.zoom_factor() } else { ctx.pixels_per_point() };
    Some([window.center().x, window.center().y].map(|v| (v * per).round() as i32))
}

/// The compositor's clock: a refresh and the time between two. They are the main
/// screen's; on another the window is painted at every refresh.
#[cfg(windows)]
mod screen {
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

    use super::Pulse;

    /// Where the window was looked for last, and whether that is on the main screen.
    static ON: Mutex<(Option<[i32; 2]>, bool)> = Mutex::new((None, true));

    pub fn listen(_: bool, middle: Option<[i32; 2]>) {
        let mut on = ON.lock().unwrap_or_else(PoisonError::into_inner);
        if on.0 != middle {
            // (Where it is unknown, on the main one.)
            *on = (middle, middle.is_none_or(on_the_main_one));
        }
    }

    fn on_the_main_one([x, y]: [i32; 2]) -> bool {
        let mut about = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: it fills in what it is given.
        let told = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut about) };
        told.as_bool() && about.dwFlags & MONITORINFOF_PRIMARY != 0
    }

    pub fn pulse() -> Option<Pulse> {
        if !ON.lock().unwrap_or_else(PoisonError::into_inner).1 {
            return None;
        }
        let mut told = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        let (mut ticks, mut second) = (0i64, 0i64);
        // SAFETY: each fills in what it is given.
        unsafe {
            DwmGetCompositionTimingInfo(HWND::default(), &mut told).ok()?;
            QueryPerformanceFrequency(&mut second).ok()?;
            QueryPerformanceCounter(&mut ticks).ok()?;
        }
        let now = Instant::now();
        let second = second as f64;
        // (Instant goes by the same counter. The refresh may lie a little ahead.)
        let ago = (ticks - told.qpcVBlank as i64) as f64 / second;
        let away = Duration::try_from_secs_f64(ago.abs()).ok()?;
        let beat = if ago >= 0.0 { now.checked_sub(away)? } else { now + away };
        Some(Pulse { beat, period: told.qpcRefreshPeriod as f64 / second })
    }
}

/// A display link: called at each refresh with when the next one is.
#[cfg(target_os = "macos")]
mod screen {
    use std::ffi::c_void;
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use super::Pulse;

    /// CVTimeStamp.
    #[repr(C)]
    struct Stamp {
        version: u32,
        time_scale: i32,
        video_time: i64,
        host_time: u64,
        rate: f64,
        refresh_period: i64,
        smpte: [u32; 6],
        flags: u64,
        reserved: u64,
    }
    type Link = *mut c_void;
    type Called = extern "C" fn(Link, *const Stamp, *const Stamp, u64, *mut u64, *mut c_void) -> i32;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGGetDisplaysWithPoint(point: Point, most: u32, displays: *mut u32, found: *mut u32) -> i32;
    }
    /// CGPoint.
    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreVideo", kind = "framework")]
    extern "C" {
        fn CVDisplayLinkSetCurrentCGDisplay(link: Link, display: u32) -> i32;
        fn CVDisplayLinkCreateWithActiveCGDisplays(link: *mut Link) -> i32;
        fn CVDisplayLinkSetOutputCallback(link: Link, called: Called, with: *mut c_void) -> i32;
        fn CVDisplayLinkStart(link: Link) -> i32;
        fn CVDisplayLinkStop(link: Link) -> i32;
    }
    extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    }

    /// The link, once there was one, whether it runs, and where the window was looked
    /// for last with the display it was on.
    struct Listening {
        link: usize,
        on: bool,
        middle: Option<[i32; 2]>,
        display: Option<u32>,
    }
    static LISTENING: Mutex<Option<Listening>> = Mutex::new(None);
    static HEARD: Mutex<Option<Pulse>> = Mutex::new(None);

    fn seconds(ticks: u64) -> f64 {
        static TICK: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        ticks as f64
            * TICK.get_or_init(|| {
                let mut base = [0u32; 2];
                // SAFETY: two numbers, which it fills in.
                unsafe { mach_timebase_info(&mut base) };
                f64::from(base[0]) / f64::from(base[1].max(1)) * 1e-9
            })
    }

    extern "C" fn heard(_: Link, _: *const Stamp, next: *const Stamp, _: u64, _: *mut u64, _: *mut c_void) -> i32 {
        // SAFETY: the link gives a stamp for as long as the call lasts.
        let Some(next) = (unsafe { next.as_ref() }) else { return 0 };
        if next.time_scale > 0 && next.refresh_period > 0 {
            // SAFETY: only read.
            let (now, ticks) = (Instant::now(), unsafe { mach_absolute_time() });
            let beat = match next.host_time.checked_sub(ticks) {
                Some(ahead) => now + Duration::from_secs_f64(seconds(ahead)),
                None => now.checked_sub(Duration::from_secs_f64(seconds(ticks - next.host_time))).unwrap_or(now),
            };
            let period = next.refresh_period as f64 / f64::from(next.time_scale);
            *HEARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(Pulse { beat, period });
        }
        0
    }

    fn display_at([x, y]: [i32; 2]) -> Option<u32> {
        let (mut display, mut found) = (0, 0);
        // SAFETY: room for the one display asked for.
        let told = unsafe { CGGetDisplaysWithPoint(Point { x: f64::from(x), y: f64::from(y) }, 1, &mut display, &mut found) };
        (told == 0 && found > 0).then_some(display)
    }

    pub fn listen(on: bool, middle: Option<[i32; 2]>) {
        let mut listening = LISTENING.lock().unwrap_or_else(PoisonError::into_inner);
        if listening.as_ref().map_or(!on, |l| l.on == on && (!on || l.middle == middle)) {
            return;
        }
        let l = listening.get_or_insert_with(|| {
            let mut link: Link = std::ptr::null_mut();
            // SAFETY: the link is kept for as long as the program runs.
            let made = unsafe { CVDisplayLinkCreateWithActiveCGDisplays(&mut link) == 0 && !link.is_null() && CVDisplayLinkSetOutputCallback(link, heard, std::ptr::null_mut()) == 0 };
            Listening { link: if made { link as usize } else { 0 }, on: false, middle: None, display: None }
        });
        // The screen the window is on now, where that is another.
        let mut other = false;
        if on && l.middle != middle {
            l.middle = middle;
            let display = middle.and_then(display_at);
            other = display.is_some() && display != l.display;
            l.display = display.or(l.display);
        }
        if l.link != 0 {
            // SAFETY: the link made above.
            unsafe {
                if let Some(display) = l.display.filter(|_| other) {
                    CVDisplayLinkSetCurrentCGDisplay(l.link as Link, display);
                }
                match (l.on, on) {
                    (false, true) => CVDisplayLinkStart(l.link as Link),
                    (true, false) => CVDisplayLinkStop(l.link as Link),
                    _ => 0,
                };
            }
        }
        // What was heard before it stopped is not gone by, nor of another screen.
        if l.on != on || other {
            *HEARD.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        l.on = on;
    }

    pub fn pulse() -> Option<Pulse> {
        *HEARD.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// On an iPad and on Android the window itself lives by the screen's clock.
#[cfg(any(target_os = "ios", target_os = "android"))]
mod screen {
    pub fn listen(_: bool, _: Option<[i32; 2]>) {}
    pub fn pulse() -> Option<super::Pulse> {
        wavy_window::refresh().map(|(beat, period)| super::Pulse { beat, period })
    }
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
mod screen {
    pub fn listen(_: bool, _: Option<[i32; 2]>) {}
    pub fn pulse() -> Option<super::Pulse> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, most: f64) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f64 / (1u64 << 24) as f64 * most
        }
    }

    /// How a window is painted in the simulation below.
    #[derive(Clone, Copy)]
    struct Window {
        /// It is woken up to so many seconds after it asked to be.
        late: f64,
        /// A paint takes between half of this and all of it.
        cost: f64,
        /// Painted besides, for something else, once in so many seconds on the average.
        besides: f64,
        /// Whether it keeps to the pulse, or is woken just when a frame falls due.
        keeps: bool,
    }

    /// Playing at `fps` on a screen of `hertz`, which takes one picture of the window at
    /// each refresh, the next waiting for it: for how many refreshes each frame is up,
    /// and how many paints that took.
    fn played(fps: f64, hertz: f64, w: Window) -> (Vec<i64>, usize) {
        let began = Instant::now() + Duration::from_secs(5);
        let pulse = Pulse { beat: began + Duration::from_secs_f64(0.0031), period: 1.0 / hertz };
        let seconds = Duration::from_secs_f64;
        let mut rng = Rng(20_261_226);
        let (mut now, mut paints, mut up) = (began, 0, None);
        // When each frame went up, and until which refresh the screen has its pictures.
        let (mut first_up, mut taken) = (Vec::<i64>::new(), 0);
        while first_up.len() < 600 {
            let moment = if w.keeps {
                up = Some(pulse.up_at(now, w.cost, up));
                pulse.earlier(up.unwrap(), 1.0)
            } else {
                now
            };
            let frame = (moment.saturating_duration_since(began).as_secs_f64() * fps + 1e-4).floor();
            // Painted, handed over once the last one is up, and up at the next refresh.
            // (A tenth of a refresh before that, at the latest.)
            let painted = now + seconds(w.cost / 2.0 + rng.below(w.cost / 2.0));
            let handed = painted.max(pulse.nth((taken - 1) as f64));
            taken = ((pulse.beats(handed) + 0.1).floor() as i64 + 1).max(taken + 1);
            paints += 1;
            while (first_up.len() as f64) <= frame {
                first_up.push(taken);
            }
            let due = began + seconds((frame + 1.0) / fps);
            let ask = if w.keeps { pulse.paint_at(due, w.cost) } else { due };
            now = handed.max(ask) + seconds(rng.below(w.late));
            // Something else before that?
            if w.besides > 0.0 {
                let other = handed + seconds(rng.below(2.0 * w.besides));
                now = now.min(other);
            }
        }
        (first_up.windows(2).map(|w| w[1] - w[0]).skip(2).collect(), paints)
    }

    /// The rates of projects and screens that go together.
    fn rates() -> impl Iterator<Item = (f64, f64)> {
        [12.0, 23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 60.0].into_iter().flat_map(|fps| [59.94, 60.0, 75.0, 99.98, 100.0, 120.0, 144.0, 165.0, 240.0].into_iter().map(move |hertz| (fps, hertz))).filter(|(fps, hertz)| hertz >= fps)
    }

    /// Every frame is up for as many refreshes as go to it, one more or one less only
    /// where they do not come out even, and is painted once: at every rate, though the
    /// window wakes up to a fifth of a refresh late, and takes now all the time it is
    /// thought to and now half. Woken just when a frame falls due it is not so.
    #[test]
    fn each_frame_is_painted_once_and_goes_by_evenly() {
        let mut uneven = 0;
        for (fps, hertz) in rates() {
            // Short paints, and such as take most of a refresh.
            for cost in [0.4, 0.8] {
                let window = Window { late: 0.2 / hertz, cost: cost / hertz, besides: 0.0, keeps: true };
                let (up, paints) = played(fps, hertz, window);
                let least = (hertz / fps + 1e-6).floor() as i64;
                assert!(up.iter().all(|&n| n == least || n == least + 1), "{fps} on {hertz}: {up:?}");
                // The odd ones as far apart as they can be.
                let whole: i64 = up.iter().sum();
                assert!((whole as f64 - up.len() as f64 * hertz / fps).abs() <= 1.01, "{fps} on {hertz}: {whole}");
                assert!(paints <= 602, "{fps} on {hertz}: {paints} paints for 600 frames");
                let (up, _) = played(fps, hertz, Window { keeps: false, ..window });
                uneven += usize::from(up.iter().any(|&n| n < least || n > least + 1));
            }
        }
        assert!(uneven > 5, "waking when a frame falls due was as even: {uneven}");
    }

    /// Painted for something else in between -- the pointer over it, frames that come --
    /// they go by as evenly, but for the few such paints that are handed over just as the
    /// screen refreshes.
    #[test]
    fn paints_in_between_do_not_shift_the_frames() {
        for (fps, hertz) in rates() {
            let window = Window { late: 0.2 / hertz, cost: 0.2 / hertz, besides: 0.7 / fps, keeps: true };
            let (up, paints) = played(fps, hertz, window);
            assert!(paints > 700 || hertz / fps < 1.7, "{fps} on {hertz}: nothing in between, {paints}");
            let least = (hertz / fps + 1e-6).floor() as i64;
            let odd = up.iter().filter(|&&n| n != least && n != least + 1).count();
            assert!(odd * 100 <= up.len() * 6, "{fps} on {hertz}: {odd} of {} uneven", up.len());
        }
    }

    /// The refreshes are counted from any one of them, before it as after it, and each
    /// takes one picture.
    #[test]
    fn refreshes_before_and_after_the_one_known() {
        let beat = Instant::now() + Duration::from_secs(3);
        let pulse = Pulse { beat, period: 0.01 };
        let ms = |ms: f64| if ms >= 0.0 { beat + Duration::from_secs_f64(ms / 1000.0) } else { beat - Duration::from_secs_f64(-ms / 1000.0) };
        let near = |a: Instant, b: Instant| a.max(b).duration_since(a.min(b)) < Duration::from_micros(2);
        // Begun at 25 and handed over by 27, up at 30; by 29.5 or 31, at 40.
        assert!(near(pulse.up_at(ms(25.0), 0.002, None), ms(30.0)));
        assert!(near(pulse.up_at(ms(25.0), 0.0045, None), ms(40.0)));
        assert!(near(pulse.up_at(ms(25.0), 0.006, None), ms(40.0)));
        assert!(near(pulse.up_at(ms(-25.0), 0.002, None), ms(-20.0)));
        // Where the last one goes up at 30, this one does at 40, and at 30 where it was up
        // before. No more than one waits: painted ever so often, it does not run ahead.
        assert!(near(pulse.up_at(ms(25.0), 0.002, Some(ms(30.0))), ms(40.0)));
        assert!(near(pulse.up_at(ms(25.0), 0.002, Some(ms(20.0))), ms(30.0)));
        assert!(near(pulse.up_at(ms(25.0), 0.002, Some(ms(90.0))), ms(40.0)));
        assert!(near(pulse.earlier(ms(30.0), 1.5), ms(15.0)));
        // Due at 21, painted for the refresh at 30, handed over by 34: begun 2 before.
        assert!(near(pulse.paint_at(ms(21.0), 0.002), ms(32.0)));
        assert!(near(pulse.paint_at(ms(30.0), 0.002), ms(32.0)));
        assert!(near(pulse.paint_at(ms(-21.0), 0.002), ms(-18.0)));
        // One that takes longer than that begins before it, and is painted for it all the
        // same.
        assert!(near(pulse.paint_at(ms(21.0), 0.009), ms(25.0)));
        assert!(near(pulse.up_at(ms(25.0), 0.009, Some(ms(30.0))), ms(40.0)));
        // What no screen has is not gone by, nor what was told long ago.
        let now = Instant::now();
        assert!(Pulse { beat: now, period: 0.01 }.sound(now).is_some());
        assert!(Pulse { beat: now, period: 0.0 }.sound(now).is_none());
        assert!(Pulse { beat: now, period: 1.0 }.sound(now).is_none());
        assert!(Pulse { beat: now, period: 0.01 }.sound(now + Duration::from_secs(3)).is_none());
    }

    /// The screen of this computer, where it has one: listened to, it tells a rate
    /// screens have; no longer listened to, nothing.
    #[test]
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    fn this_screen_tells_its_pulse() {
        let ctx = egui::Context::default();
        listen(true, &ctx);
        let heard = || {
            (0..100).find_map(|_| {
                std::thread::sleep(Duration::from_millis(10));
                told()
            })
        };
        let Some(pulse) = heard() else {
            // (No screen: a computer that only runs the tests.)
            eprintln!("this screen does not tell");
            return listen(false, &ctx);
        };
        println!("{:.2} refreshes a second", 1.0 / pulse.period);
        let from = Instant::now();
        // (Within a tenth of a refresh it is the one after.)
        assert!(pulse.up_at(from, 0.0, None).duration_since(from).as_secs_f64() <= pulse.period * 1.1 + 1e-6);
        // The window moved to the main screen's corner, which is on it: as before.
        screen::listen(true, Some([1, 1]));
        assert!(heard().is_some());
        listen(false, &ctx);
        #[cfg(target_os = "macos")]
        assert!(told().is_none());
    }
}
