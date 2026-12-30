//! The window on Android, a phone's or a tablet's.
//!
//! Made of the system's own parts (its NDK, and Java for the few things only Java has) and
//! nothing between: what touches it, the screen's refreshes (AChoreographer), pictures of
//! the window written into the memory the system puts up (screen.rs). In each refresh for
//! which something is wanted there is a pass of the program, as egui has it, and what it
//! shows is laid by the processor (paint.rs). With nothing wanted nothing runs.
//!
//! The system calls a program on a thread that must never be long at anything. So the
//! program has one of its own, on which all of it happens, as on a computer; the system's
//! only notes what it was told ([`Told`]) and does what has to do with Java's views
//! (`ask::give`). The system may take the window away and bring another, and does whenever
//! the program is left: the program goes on through all of that.

pub mod ask;
pub mod board;
mod java;
mod keys;
mod lends;
mod screen;
mod system;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_int, c_long, c_void, CStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use egui::{pos2, vec2, Event, ImeEvent, Pos2, TouchPhase, ViewportCommand, ViewportId};

use crate::fingers::{Events, Finger};
use crate::frame::{higher, is_touched, keyboard_told, lifted, App, CreationContext, Frame};
use crate::paint::Painter;
use crate::Writing;
use java::{i, l, Java, Native, Object, NONE};
pub use lends::{exchange, japanese, opens};
use screen::{surface, Screen, Surface};
use system::Activity;

/// The widest and highest picture egui's letters may be on (as in wavy_app's ownwindow).
const LETTERS: usize = 4000;

/// How long the last pass took, in seconds.
static TOOK: AtomicU32 = AtomicU32::new(0);

/// How many seconds the last pass of the window took.
pub fn cost() -> Option<f32> {
    let took = f32::from_bits(TOOK.load(Ordering::Relaxed));
    (took > 0.0).then_some(took)
}

// ---- When there is a pass --------------------------------------------------------

/// When the next pass is wanted, and what makes it come.
struct Wanted {
    at: Option<Instant>,
    /// The screen's clock runs: it looks at `at` in every refresh. Else the program's
    /// thread waits until shortly before, and starts it again.
    runs: bool,
    /// The last refresh of the screen, and the seconds between two.
    beat: Option<(Instant, f64)>,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted { at: None, runs: false, beat: None });

/// What the program's thread waits in (ALooper), once it does.
static LOOPER: AtomicPtr<c_void> = AtomicPtr::new(NONE);

fn wanted() -> MutexGuard<'static, Wanted> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The screen's last refresh, and the seconds between two, while its clock runs.
pub fn refresh() -> Option<(Instant, f64)> {
    wanted().beat
}

/// The program's thread looks what there is, if it waits.
fn wake() {
    let looper = LOOPER.load(Ordering::Acquire);
    if !looper.is_null() {
        // SAFETY: a loop that is never let go of; to be woken from any thread.
        unsafe { system::ALooper_wake(looper) };
    }
}

/// A pass wanted at `at`, or sooner where one is already. From any thread.
fn want(at: Instant) {
    let mut wanted = wanted();
    if wanted.at.is_none_or(|sooner| at < sooner) {
        wanted.at = Some(at);
        if !wanted.runs {
            drop(wanted);
            wake();
        }
    }
}

/// The screen's refreshes are told from now on, one by one.
fn start_clock() {
    {
        let mut wanted = wanted();
        if std::mem::replace(&mut wanted.runs, true) {
            return;
        }
    }
    next_refresh();
}

fn next_refresh() {
    // SAFETY: on a thread with a loop, which calls it.
    unsafe { system::AChoreographer_postFrameCallback(system::AChoreographer_getInstance(), tick, NONE) };
}

/// The seconds between two refreshes: the shortest there was of the last few, where the
/// clock has run through them.
fn between(beat: i64) -> f64 {
    thread_local!(static BEATS: RefCell<VecDeque<i64>> = const { RefCell::new(VecDeque::new()) });
    BEATS.with_borrow_mut(|beats| {
        if beats.back().is_some_and(|&last| beat - last > 250_000_000 || beat <= last) {
            beats.clear();
        }
        beats.push_back(beat);
        if beats.len() > 12 {
            beats.pop_front();
        }
        let shortest = beats.iter().zip(beats.iter().skip(1)).map(|(a, b)| b - a).filter(|&n| n > 4_000_000).min();
        let told = INPUT.with_borrow(|i| i.rate);
        shortest.map_or(1.0 / told, |n| n as f64 / 1e9).clamp(0.004, 0.1)
    })
}

/// A refresh of the screen: a pass, where one is wanted by the middle of it. (Only noted:
/// `turn` makes it, once the loop that calls this is done. The program may ask the person
/// something in a pass, and hears the system meanwhile by that same loop, which does not
/// bear to be called out of one of its own calls.)
extern "C" fn tick(beat: c_long, _: *mut c_void) {
    let period = between(beat);
    let now = Instant::now();
    let since = Duration::from_nanos((system::nanoseconds() - beat).max(0) as u64);
    let front = INPUT.with_borrow(|i| i.front);
    let due = {
        let mut wanted = wanted();
        wanted.beat = now.checked_sub(since.min(Duration::from_secs(1))).map(|at| (at, period));
        let ahead = wanted.at.map(|at| at.saturating_duration_since(now).as_secs_f64());
        let due = front && ahead.is_some_and(|ahead| ahead <= period / 2.0);
        if due {
            wanted.at = None;
        } else if !front || ahead.is_none_or(|ahead| ahead > period * 2.0) {
            wanted.runs = false;
            return;
        }
        due
    };
    // (Asked for before the pass: one that takes long has the next refresh told at once.)
    next_refresh();
    if due {
        DUE.set(true);
    }
}

// ---- What there is ----------------------------------------------------------------

type Make = Box<dyn FnOnce(&CreationContext<'_>) -> Box<dyn App>>;

/// The program and its window.
struct Shell {
    ctx: egui::Context,
    make: Option<Make>,
    app: Option<Box<dyn App>>,
    frame: Frame,
    painter: Painter,
    screen: Screen,
    began: Instant,
}

/// What came in since the last pass, and how things are.
struct Input {
    events: Events,
    laid: Laid,
    /// The program's own scale over the system's.
    zoom: f32,
    modifiers: egui::Modifiers,
    /// The buttons of a mouse that are held.
    mouse: i32,
    /// In front, to be seen.
    front: bool,
    /// The screen's refreshes a second, by what the system says.
    rate: f64,
    /// Files the person opened with the program from elsewhere.
    opened: Vec<PathBuf>,
    /// What an input method has not made up its mind about yet.
    composing: String,
    /// By how many points the window is shown higher than it is, so that the keyboard does
    /// not cover what is typed.
    lift: f32,
}

/// How the system lays the window out: how many pixels one of its points is, how many of
/// them lie under its bars and the camera's hole -- left, top, right, bottom -- and how
/// many the keyboard covers from below.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Laid {
    scale: f32,
    insets: [i32; 4],
    keyboard: i32,
    rate: f32,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static INPUT: RefCell<Input> = const {
        RefCell::new(Input {
            events: Events::new(),
            laid: Laid { scale: 2.0, insets: [0; 4], keyboard: 0, rate: 60.0 },
            zoom: 1.0,
            modifiers: egui::Modifiers::NONE,
            mouse: 0,
            front: false,
            rate: 60.0,
            opened: Vec::new(),
            composing: String::new(),
            lift: 0.0,
        })
    };
    /// Nothing but the picture: without the system's bars.
    static IMMERSED: Cell<bool> = const { Cell::new(false) };
    /// The screen is refreshed, and a pass is wanted for it.
    static DUE: Cell<bool> = const { Cell::new(false) };
    /// A pass was wanted while there was one.
    static MISSED: Cell<bool> = const { Cell::new(false) };
    /// A text is typed: the keyboard is out.
    static TYPING: Cell<bool> = const { Cell::new(false) };
    /// When what is kept is let go of, behind.
    static MOMENT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// What is kept was to be let go of while there was a pass.
    static SLIMS: Cell<bool> = const { Cell::new(false) };
    /// Who is told that the program has left the screen, or is about to be back.
    static HIDES: Cell<fn(bool)> = const { Cell::new(|_| ()) };
}

/// `told` whenever the program has left the screen (true), after all else is done for that,
/// and before anything when it comes back (false): not a word of it is ever missed, whatever
/// the program is at.
pub fn when_hidden(told: fn(bool)) {
    HIDES.set(told);
}

/// The activity as Java has it (kept); it is another when the system made another.
static ACTIVITY: AtomicPtr<c_void> = AtomicPtr::new(NONE);
/// And as the NDK has it: for as long as the system does not say it is over.
static SELF: Mutex<Itself> = Mutex::new(Itself(std::ptr::null_mut()));

struct Itself(*mut Activity);
// SAFETY: used by one thread at a time, for calls that may be made from any.
unsafe impl Send for Itself {}

fn activity() -> Object {
    ACTIVITY.load(Ordering::Acquire)
}

/// Where the system lets the program write: a folder only the program sees, and one the
/// person reaches as well (over a cable, and in the system's Files).
struct Places {
    inner: PathBuf,
    outer: PathBuf,
}

static PLACES: OnceLock<Places> = OnceLock::new();

/// The program's own folder, which a computer it is joined to shows under
/// Android/data/<the program>/files.
pub fn documents() -> PathBuf {
    PLACES.get().map(|p| p.outer.clone()).unwrap_or_default()
}

/// Where what comes with the program lies (`unpacked`).
pub fn shipped() -> PathBuf {
    PLACES.get().map(|p| p.inner.join("program")).unwrap_or_default()
}

/// What the program was started with besides its name: only one made to be tried out is
/// (`adb shell am start ... --es words "--play"`), nobody else's program may tell it.
pub fn words() -> Vec<OsString> {
    WORDS.lock().map(|w| w.clone()).unwrap_or_default()
}

static WORDS: Mutex<Vec<OsString>> = Mutex::new(Vec::new());

/// The files the person opened with the program since this was last asked.
pub fn opened() -> Vec<PathBuf> {
    INPUT.with_borrow_mut(|i| std::mem::take(&mut i.opened))
}

/// While `on` the screen does not go dark for want of a hand on it: for playing, and for
/// a render, which people put down to wait for.
pub fn awake(on: bool) {
    static NOW: AtomicBool = AtomicBool::new(false);
    if NOW.swap(on, Ordering::Relaxed) != on {
        let (add, remove) = if on { (system::KEEP_SCREEN_ON, 0) } else { (0, system::KEEP_SCREEN_ON) };
        if let Some(activity) = SELF.lock().ok().filter(|a| !a.0.is_null()) {
            // SAFETY: held while it is there; to be called from any thread.
            unsafe { system::ANativeActivity_setWindowFlags(activity.0, add, remove) };
        }
    }
}

/// While `on` nothing is seen but the program: without the system's bars, which come back
/// for a moment when one of the screen's edges is pulled in.
pub fn immersed(on: bool) {
    if IMMERSED.replace(on) != on {
        ask::give(move |java| {
            bars(java, !on);
        });
    }
}

fn bars(java: Java, shown: bool) -> Option<()> {
    let window = java.get(activity(), c"getWindow", c"()Landroid/view/Window;", &[])?;
    if version() >= 30 {
        let bars = java.call_static(c"android/view/WindowInsets$Type", c"systemBars", c"()I", &[])?;
        let hand = java.get(window, c"getInsetsController", c"()Landroid/view/WindowInsetsController;", &[])?;
        const FOR_A_MOMENT: i32 = 2;
        java.call(hand, c"setSystemBarsBehavior", c"(I)V", &[i(FOR_A_MOMENT)]);
        return java.call(hand, if shown { c"show" } else { c"hide" }, c"(I)V", &[bars]).map(|_| ());
    }
    // LAYOUT_STABLE, LAYOUT_HIDE_NAVIGATION, LAYOUT_FULLSCREEN; and HIDE_NAVIGATION,
    // FULLSCREEN, IMMERSIVE_STICKY.
    let how = 0x100 | 0x200 | 0x400 | if shown { 0 } else { 0x2 | 0x4 | 0x1000 };
    let view = java.get(window, c"getDecorView", c"()Landroid/view/View;", &[])?;
    java.call(view, c"setSystemUiVisibility", c"(I)V", &[i(how)]).map(|_| ())
}

/// The program goes behind the others, as Back does at the end of the way.
pub fn leave() {
    ask::give(|java| {
        java.call(activity(), c"moveTaskToBack", c"(Z)Z", &[java::z(true)]);
    });
}

/// The system's version, by its number (30 is Android 11).
fn version() -> i32 {
    static VERSION: OnceLock<i32> = OnceLock::new();
    *VERSION.get_or_init(|| java::with(|java| java.constant(c"android/os/Build$VERSION", c"SDK_INT", c"I").map(|v| v.int())).flatten().unwrap_or(26))
}

// ---- A pass -----------------------------------------------------------------------

/// So many times something was put up; those who wait for it are told.
static SHOWN: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

/// The program shown once more. (Taken out while it runs: what the system tells meanwhile,
/// under a question of its own, is only noted, and the pass it asked for comes after this
/// one. egui asks for a pass once and takes it to be coming: lost, there would be none
/// until the next touch.)
fn pass() {
    let Some(mut shell) = SHELL.take() else { return MISSED.set(true) };
    MISSED.set(false);
    shell.pass();
    SHELL.set(Some(shell));
    if SLIMS.take() {
        slim();
    }
    if MISSED.take() {
        want(Instant::now());
    }
}

/// What is only kept to be quicker let go of.
fn slim() {
    let Some(mut shell) = SHELL.take() else { return SLIMS.set(true) };
    if let Some(app) = &mut shell.app {
        app.slims();
    }
    SHELL.set(Some(shell));
}

impl Shell {
    fn pass(&mut self) {
        let begun = Instant::now();
        let Some(pixels) = surface().as_ref().map(Surface::size).filter(|s| !s.contains(&0)) else { return };
        let (events, next, laid, zoom, front) = INPUT.with_borrow_mut(|i| {
            i.zoom = self.ctx.zoom_factor();
            (i.events.pass(i.modifiers, begun), i.events.next(begun), i.laid, i.zoom, i.front)
        });
        if let Some(at) = next {
            want(at);
        }
        let per_point = laid.scale * zoom;
        let rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(pixels[0] as f32, pixels[1] as f32) / per_point);
        let info = egui::ViewportInfo {
            native_pixels_per_point: Some(laid.scale),
            monitor_size: Some(rect.size()),
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            fullscreen: Some(true),
            focused: Some(front),
            occluded: Some(!front),
            ..Default::default()
        };
        let [left, top, right, bottom] = laid.insets.map(|v| v as f32 / per_point);
        let mut raw = egui::RawInput {
            screen_rect: Some(rect),
            safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left, right, top, bottom })),
            max_texture_side: Some(LETTERS),
            time: Some(self.began.elapsed().as_secs_f64()),
            events,
            focused: front,
            ..Default::default()
        };
        raw.viewports.insert(ViewportId::ROOT, info);
        let lift = INPUT.with_borrow(|i| i.lift);
        let app = self.app.get_or_insert_with(|| self.make.take().expect("made once")(&CreationContext::new(self.ctx.clone())));
        app.raw_input_hook(&self.ctx, &mut raw);
        let touched = is_touched(&raw);
        let frame = &mut self.frame;
        let out = self.ctx.run_ui(raw, |ui| app.ui(ui, frame));
        let egui::FullOutput { platform_output, textures_delta, shapes, pixels_per_point, viewport_output } = out;
        for command in platform_output.commands {
            obey(command);
        }
        let kind = self.ctx.data_mut(|d| {
            let id = egui::Id::unique(crate::TYPED);
            let kind = d.get_temp::<Writing>(id);
            d.remove::<Writing>(id);
            kind
        });
        KIND.store(kind.map_or(0, |kind| 1 + kind as u8), Ordering::Release);
        typing(platform_output.ime.as_ref(), touched);
        // What is typed is not to lie under the keyboard: the window is moved up by as much
        // as it would. (What touches it from the next pass on goes by that.)
        let wants = lifted(platform_output.ime.as_ref(), rect.height(), laid.keyboard as f32 / per_point);
        if wants != lift {
            INPUT.with_borrow_mut(|i| i.lift = wants);
            self.ctx.request_repaint();
        }
        let ground = app.clear_color(&self.ctx.global_style().visuals).map(|v| (v * 255.0).round() as u8);
        self.painter.take(textures_delta);
        let ground = egui::Color32::from_rgb(ground[0], ground[1], ground[2]);
        let mut shapes = shapes;
        higher(&mut shapes, wants, top, ground);
        let shapes = self.ctx.tessellate(shapes, pixels_per_point);
        if self.screen.show(&mut self.painter, pixels, pixels_per_point, &shapes, ground) {
            if let Ok(mut shown) = SHOWN.0.lock() {
                *shown += 1;
            }
            SHOWN.1.notify_all();
        }
        TOOK.store(begun.elapsed().as_secs_f32().max(1e-6).to_bits(), Ordering::Relaxed);
        self.frame.info.cpu_usage = cost();
        for (_, output) in viewport_output {
            for command in output.commands {
                match command {
                    ViewportCommand::Screenshot(ask) => {
                        if let Some(picture) = self.screen.picture() {
                            ask.complete(Arc::new(picture));
                        }
                    }
                    // (A run that ends by itself: a picture of the window taken.)
                    ViewportCommand::Close => {
                        app.on_exit(None);
                        ended();
                    }
                    _ => {}
                }
            }
        }
    }
}

pub use system::end;

/// The program is over: the system is told, so that it does not start it again.
fn ended() -> ! {
    ask::on_the_systems_thread(|java| java.call(activity(), c"finishAndRemoveTask", c"()V", &[]).map(|_| ()));
    system::end(0)
}

/// What egui asks of the system besides. (What is copied the program gives the system
/// itself: board.rs.)
fn obey(command: egui::OutputCommand) {
    if let egui::OutputCommand::OpenUrl(open) = command {
        ask::give(move |java| {
            open_page(java, &open.url);
        });
    }
}

fn open_page(java: Java, address: &str) -> Option<()> {
    let uri = java.call_static(c"android/net/Uri", c"parse", c"(Ljava/lang/String;)Landroid/net/Uri;", &[l(java.text(address))])?;
    let intent = java.new(java.class(c"android/content/Intent")?, c"(Ljava/lang/String;Landroid/net/Uri;)V", &[l(java.text("android.intent.action.VIEW")), uri])?;
    java.call(activity(), c"startActivity", c"(Landroid/content/Intent;)V", &[l(intent)]).map(|_| ())
}

// ---- Typing -------------------------------------------------------------------------

/// What an input method types into (the program's own `Typing`, a view with nothing on it),
/// kept.
static FIELD: AtomicPtr<c_void> = AtomicPtr::new(NONE);

/// Of which kind what is typed is: one more than its [`Writing`], 0 for a line of words.
static KIND: AtomicU8 = AtomicU8::new(0);

/// The keyboard out while a text is typed, and away after.
fn typing(typed: Option<&egui::output::IMEOutput>, touched: bool) {
    let Some(now) = keyboard_told(TYPING.get(), typed, touched) else { return };
    TYPING.set(now);
    INPUT.with_borrow_mut(|i| i.composing.clear());
    ask::give(move |java| {
        keyboard(java, now);
    });
}

fn keyboard(java: Java, out: bool) -> Option<()> {
    let hand = java.get(activity(), c"getSystemService", c"(Ljava/lang/String;)Ljava/lang/Object;", &[l(java.text("input_method"))])?;
    let mut field = FIELD.load(Ordering::Acquire);
    if !out {
        let token = java.get(field, c"getWindowToken", c"()Landroid/os/IBinder;", &[])?;
        java.call(hand, c"hideSoftInputFromWindow", c"(Landroid/os/IBinder;I)Z", &[l(token), i(0)]);
        return java.call(field, c"clearFocus", c"()V", &[]).map(|_| ());
    }
    if field.is_null() {
        let made = java.new(java.ours("com.wavyflo.Typing")?, c"(Landroid/content/Context;)V", &[l(activity())])?;
        java.call(made, c"setFocusable", c"(Z)V", &[java::z(true)]);
        java.call(made, c"setFocusableInTouchMode", c"(Z)V", &[java::z(true)]);
        let size = java.new(java.class(c"android/view/ViewGroup$LayoutParams")?, c"(II)V", &[i(1), i(1)])?;
        java.call(activity(), c"addContentView", c"(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V", &[l(made), l(size)])?;
        field = java.keep(made);
        FIELD.store(field, Ordering::Release);
    }
    java.call(field, c"requestFocus", c"()Z", &[])?;
    java.call(hand, c"restartInput", c"(Landroid/view/View;)V", &[l(field)]);
    java.call(hand, c"showSoftInput", c"(Landroid/view/View;I)Z", &[l(field), i(0)]).map(|_| ())
}

extern "C" fn is_typed_into(_: *mut c_void, _: Object) -> u8 {
    1
}

/// An input method asks for one to give its words to (`Typing.onCreateInputConnection`).
extern "C" fn connected(_: *mut c_void, field: Object, about: Object) -> Object {
    let made = java::with(|java| {
        // A text, without guesses at what it will be; and no page of its own over the
        // window when the phone lies on its side.
        const TEXT_WITHOUT_GUESSES: i32 = 0x1 | 0x8_0000;
        const DONE_OVER_THE_WINDOW: i32 = 0x6 | 0x1000_0000 | 0x200_0000;
        const SEVERAL_LINES: u8 = 1 + Writing::Lines as u8;
        const A_NUMBER: u8 = 1 + Writing::Number as u8;
        let [kind, does] = match KIND.load(Ordering::Acquire) {
            // With a key for the next one, not for having done.
            SEVERAL_LINES => [TEXT_WITHOUT_GUESSES | 0x2_0000, DONE_OVER_THE_WINDOW | 0x4000_0000],
            // As a phone number's: large digits at once, and + * / besides, which a plain
            // number's has not.
            A_NUMBER => [0x3, DONE_OVER_THE_WINDOW],
            _ => [TEXT_WITHOUT_GUESSES, DONE_OVER_THE_WINDOW],
        };
        java.set_number(about, c"inputType", kind);
        java.set_number(about, c"imeOptions", does);
        let made = java.new(java.ours("com.wavyflo.Words")?, c"(Landroid/view/View;Z)V", &[l(field), java::z(false)])?;
        Some(java.keep(made) as usize)
    });
    // (Held once more until the next one is asked for: what this gives is let go of with
    // all else the call left lying.)
    static LAST: AtomicPtr<c_void> = AtomicPtr::new(NONE);
    let made = made.flatten().map_or(NONE, |m| m as Object);
    let before = LAST.swap(made, Ordering::AcqRel);
    java::with(|java| java.let_go(before));
    java::lent(made)
}

/// Words that are being made up (`Words.setComposingText`), and ones that are (`commitText`).
extern "C" fn composes(_: *mut c_void, _: Object, text: Object, _: i32) -> u8 {
    let text = java::with(|java| java.said(text)).unwrap_or_default();
    tell(Told::Typed(Typed::Making(text)));
    1
}

extern "C" fn commits(_: *mut c_void, _: Object, text: Object, _: i32) -> u8 {
    let text = java::with(|java| java.said(text)).unwrap_or_default();
    tell(Told::Typed(Typed::Made(text)));
    1
}

/// What was being made up stays as it is (`finishComposingText`).
extern "C" fn settles(_: *mut c_void, _: Object) -> u8 {
    tell(Told::Typed(Typed::Stays));
    1
}

extern "C" fn rubs_out(_: *mut c_void, _: Object, before: i32, after: i32) -> u8 {
    tell(Told::Typed(Typed::RubbedOut(before.max(0) as usize, after.max(0) as usize)));
    1
}

/// Enter, by whichever name the input method has for it.
extern "C" fn acts(_: *mut c_void, _: Object, _: i32) -> u8 {
    tell(Told::Key { code: 66, down: true, meta: 0 });
    tell(Told::Key { code: 66, down: false, meta: 0 });
    1
}

/// A key of the keyboard on the screen (`Words.sendKeyEvent`).
extern "C" fn keyed(_: *mut c_void, _: Object, event: Object) -> u8 {
    java::with(|java| {
        let number = |name: &CStr| java.call(event, name, c"()I", &[]).map_or(0, |v| v.int());
        let (action, code, meta) = (number(c"getAction"), number(c"getKeyCode"), number(c"getMetaState"));
        if action > 1 {
            return;
        }
        tell(Told::Key { code, down: action == 0, meta });
        let letter = number(c"getUnicodeChar");
        if let Some(letter) = (action == 0 && keys::held(meta).ctrl == false).then(|| char::from_u32(letter as u32)).flatten().filter(|c| !c.is_control()) {
            tell(Told::Typed(Typed::Made(letter.to_string())));
        }
    });
    1
}

enum Typed {
    Making(String),
    Made(String),
    Stays,
    RubbedOut(usize, usize),
}

fn typed(what: Typed) {
    let commit = |text: String| vec![Event::Ime(ImeEvent::Commit(text))];
    let events = INPUT.with_borrow_mut(|i| {
        let was = std::mem::take(&mut i.composing);
        match what {
            Typed::Making(text) => {
                let count = text.chars().count();
                i.composing = text.clone();
                vec![Event::Ime(ImeEvent::Preedit { text, active_range_chars: Some(count..count) })]
            }
            Typed::Made(text) if text == "\n" => [true, false].map(|pressed| key_alone(egui::Key::Enter, pressed)).to_vec(),
            Typed::Made(text) => commit(text),
            Typed::Stays if was.is_empty() => Vec::new(),
            Typed::Stays => commit(was),
            // (Nothing is being made up: rubbed out as by hand.)
            Typed::RubbedOut(before, 0) if was.is_empty() => (0..before).flat_map(|_| [true, false].map(|pressed| key_alone(egui::Key::Backspace, pressed))).collect(),
            Typed::RubbedOut(before_chars, after_chars) => {
                i.composing = was;
                vec![Event::Ime(ImeEvent::DeleteSurrounding { before_chars, after_chars })]
            }
        }
    });
    note(events);
}

fn key_alone(key: egui::Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }
}

// ---- What the system tells ----------------------------------------------------------

/// What the system's thread was told, for the program's.
enum Told {
    /// There is a window, or it is another size.
    Window,
    Laid(Laid),
    Front(bool),
    LowMemory,
    Queue,
    Key { code: i32, down: bool, meta: i32 },
    Typed(Typed),
    /// The addresses of files opened with the program.
    Opened(Vec<String>),
    /// They are here.
    Here(Vec<PathBuf>),
}

static TOLD: Mutex<VecDeque<Told>> = Mutex::new(VecDeque::new());
/// So many of them the program has done with; who waits for that is told.
static DONE: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
/// So many there were.
static COUNT: Mutex<u64> = Mutex::new(0);

fn tell(what: Told) {
    if let Ok(mut all) = TOLD.lock() {
        all.push_back(what);
        if let Ok(mut count) = COUNT.lock() {
            *count += 1;
        }
    }
    wake();
}

/// The system's thread waits until the program has done with all it was told, `most` at
/// the longest.
fn until_done(most: Duration) {
    let count = COUNT.lock().map_or(0, |c| *c);
    if let Ok(done) = DONE.0.lock() {
        let _ = DONE.1.wait_timeout_while(done, most, |done| *done < count);
    }
}

/// On the program's thread: what was told since.
fn hear() {
    loop {
        let Some(told) = TOLD.lock().ok().and_then(|mut all| all.pop_front()) else { return };
        match told {
            Told::Window => {
                if let Some(mut shell) = SHELL.take() {
                    shell.screen.forget();
                    SHELL.set(Some(shell));
                }
                want(Instant::now());
            }
            Told::Laid(laid) => {
                let was = INPUT.with_borrow_mut(|i| {
                    i.rate = f64::from(laid.rate.clamp(20.0, 250.0));
                    std::mem::replace(&mut i.laid, laid)
                });
                if was != laid {
                    want(Instant::now());
                }
            }
            Told::Front(front) => in_front(front),
            Told::LowMemory => {
                slim();
                want(Instant::now());
            }
            Told::Queue => listen(),
            Told::Key { code, down, meta } => pressed(code, down, meta),
            Told::Typed(what) => typed(what),
            Told::Opened(all) => {
                let _ = std::thread::Builder::new().name("fetches".into()).spawn(move || tell(Told::Here(all.iter().filter_map(|a| ask::fetch(a)).collect())));
            }
            Told::Here(files) => {
                INPUT.with_borrow_mut(|i| i.opened.extend(files));
                want(Instant::now());
            }
        }
        if let Ok(mut done) = DONE.0.lock() {
            *done += 1;
        }
        DONE.1.notify_all();
    }
}

fn note(events: impl IntoIterator<Item = Event>) {
    INPUT.with_borrow_mut(|i| events.into_iter().for_each(|event| i.events.push(event)));
    want(Instant::now());
}

/// What touches the window and what is pressed on a keyboard comes in here (AInputQueue);
/// the system takes it back when it likes, and waits for that.
struct Queue(*mut c_void);
// SAFETY: a queue may be read by any thread, by one at a time.
unsafe impl Send for Queue {}
static QUEUE: Mutex<Queue> = Mutex::new(Queue(NONE));

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

fn listen() {
    let queue = queue();
    if !queue.0.is_null() {
        const HEARD_BY_ITSELF: c_int = -2;
        // SAFETY: a queue that is there while its lock is held, heard by this thread's loop.
        unsafe { system::AInputQueue_attachLooper(queue.0, LOOPER.load(Ordering::Acquire), HEARD_BY_ITSELF, Some(came), NONE) };
    }
}

extern "C" fn came(_: c_int, _: c_int, _: *mut c_void) -> c_int {
    let mut keys = Vec::new();
    {
        let queue = queue();
        if queue.0.is_null() {
            return 1;
        }
        // SAFETY: a queue that is there while its lock is held, and its events until each
        // is said to be done with.
        unsafe {
            let mut event: *mut c_void = NONE;
            while system::AInputQueue_getEvent(queue.0, &mut event) >= 0 {
                if system::AInputQueue_preDispatchEvent(queue.0, event) != 0 {
                    continue;
                }
                let handled = match system::AInputEvent_getType(event) {
                    system::MOTION => {
                        moved(event);
                        want(Instant::now());
                        true
                    }
                    system::KEY => {
                        let (code, action) = (system::AKeyEvent_getKeyCode(event), system::AKeyEvent_getAction(event));
                        // (How loud it is and whether it is on is the system's.)
                        let ours = action < 2 && self::keys::key(code).is_some();
                        if ours {
                            keys.push((code, action == 0, system::AKeyEvent_getMetaState(event), system::AInputEvent_getDeviceId(event), system::AKeyEvent_getRepeatCount(event)));
                        }
                        ours
                    }
                    _ => false,
                };
                system::AInputQueue_finishEvent(queue.0, event, handled.into());
            }
        }
    }
    for (code, down, meta, device, _) in keys {
        pressed(code, down, meta);
        let modifiers = self::keys::held(meta);
        if down && TYPING.get() && !modifiers.ctrl {
            note(letter(device, code, meta).map(|c| Event::Text(c.to_string())));
        }
    }
    1
}

/// What a key of a keyboard joined to it writes.
fn letter(device: i32, code: i32, meta: i32) -> Option<char> {
    let written = java::with(|java| {
        let map = java.call_static(c"android/view/KeyCharacterMap", c"load", c"(I)Landroid/view/KeyCharacterMap;", &[i(device)])?.object();
        Some(java.call(map, c"get", c"(II)I", &[i(code), i(meta)])?.int())
    })??;
    char::from_u32(written as u32).filter(|c| !c.is_control())
}

/// Fingers, a pen, and a mouse.
///
/// # Safety
/// `event` is a motion event that is not done with yet.
unsafe fn moved(event: *const c_void) {
    use system::action;
    let told = system::AMotionEvent_getAction(event);
    let (what, which) = (told & 0xff, (told >> 8 & 0xff) as usize);
    let mouse = system::AInputEvent_getSource(event) & system::MOUSE == system::MOUSE;
    INPUT.with_borrow_mut(|i| {
        i.modifiers = keys::held(system::AMotionEvent_getMetaState(event));
        let per_point = i.laid.scale * i.zoom;
        let lift = i.lift;
        let place = |k: usize| pos2(system::AMotionEvent_getX(event, k), system::AMotionEvent_getY(event, k)) / per_point + vec2(0.0, lift);
        let modifiers = i.modifiers;
        if mouse {
            let pos = place(0);
            match what {
                action::SCROLL => {
                    let delta = vec2(system::AMotionEvent_getAxisValue(event, system::ACROSS, 0), system::AMotionEvent_getAxisValue(event, system::DOWNWARD, 0));
                    i.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, phase: TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers });
                }
                action::HOVER_EXIT => {}
                _ => {
                    i.events.push(Event::PointerMoved(pos));
                    let was = std::mem::replace(&mut i.mouse, system::AMotionEvent_getButtonState(event));
                    for (bit, button) in [(1, egui::PointerButton::Primary), (2, egui::PointerButton::Secondary), (4, egui::PointerButton::Middle)] {
                        if (was ^ i.mouse) & bit != 0 {
                            i.events.push(Event::PointerButton { pos, button, pressed: i.mouse & bit != 0, modifiers });
                        }
                    }
                }
            }
            return;
        }
        // (-1 where it is another program that touches the screen, one the phone is worked with
        // from afar: a device like any other, and not the one of what is kept aside.)
        let (device, now) = (u64::from(system::AInputEvent_getDeviceId(event) as u32), Instant::now());
        let mut one = |k: usize, phase: TouchPhase| {
            let pen = system::PENS.contains(&system::AMotionEvent_getToolType(event, k));
            let finger = Finger { device, id: system::AMotionEvent_getPointerId(event, k) as u64, at: place(k), force: Some(system::AMotionEvent_getPressure(event, k)), pen };
            i.events.finger(finger, phase, modifiers, now);
        };
        let count = system::AMotionEvent_getPointerCount(event);
        match what {
            action::DOWN | action::POINTER_DOWN => one(which.min(count - 1), TouchPhase::Start),
            action::UP | action::POINTER_UP => one(which.min(count - 1), TouchPhase::End),
            action::MOVE => (0..count).for_each(|k| one(k, TouchPhase::Move)),
            action::CANCEL => (0..count).for_each(|k| one(k, TouchPhase::Cancel)),
            _ => {}
        }
    });
}

/// A key, of a keyboard joined to it or the one on the screen, or Back.
fn pressed(code: i32, down: bool, meta: i32) {
    let modifiers = keys::held(meta);
    INPUT.with_borrow_mut(|i| i.modifiers = modifiers);
    let Some(key) = keys::key(code) else { return };
    let asks = match key {
        egui::Key::C if down && modifiers.command => Some(Event::Copy),
        egui::Key::X if down && modifiers.command => Some(Event::Cut),
        // (What is there the program asks for itself, when it sees this: board.rs.)
        egui::Key::V if down && modifiers.command => Some(Event::Paste(String::new())),
        _ => None,
    };
    note(asks);
    note([Event::Key { key, physical_key: None, pressed: down, repeat: false, modifiers }]);
}

/// How long after it was left the program still has all it keeps, for one who only looks
/// something up; then it lets go of it (`App::slims`).
const MOMENT_BEHIND: Duration = Duration::from_secs(14);

/// In front again, or behind: there nothing is shown, and the system may end the program
/// whenever it likes.
fn in_front(front: bool) {
    let was = INPUT.with_borrow_mut(|i| std::mem::replace(&mut i.front, front));
    MOMENT.set((!front).then(|| Instant::now() + MOMENT_BEHIND));
    if front {
        if !was {
            HIDES.get()(false);
        }
        want(Instant::now());
    } else if was {
        if let Some(mut shell) = SHELL.take() {
            // Told that it is behind, and what it keeps for next time kept.
            shell.hidden();
            SHELL.set(Some(shell));
        }
        HIDES.get()(true);
    }
}

impl Shell {
    fn hidden(&mut self) {
        let mut raw = egui::RawInput { focused: false, ..Default::default() };
        if let Some(app) = &mut self.app {
            app.raw_input_hook(&self.ctx, &mut raw);
            app.on_exit(None);
        }
    }
}

/// A turn of the program's thread: it waits until something comes or a pass is due, `most`
/// at the longest, and does what is to be done for it. (Also under a question the program
/// waits for the answer of; a pass is then only noted.)
fn turn(most: Option<Duration>) {
    let now = Instant::now();
    let front = INPUT.with_borrow(|i| i.front);
    let mut wait = most.unwrap_or(Duration::from_secs(600));
    {
        let wanted = wanted();
        if front && !wanted.runs {
            if let Some(at) = wanted.at {
                let period = Duration::from_secs_f64(wanted.beat.map_or(1.0 / 60.0, |b| b.1));
                wait = wait.min(at.saturating_duration_since(now).saturating_sub(period));
            }
        }
    }
    if let Some(at) = MOMENT.get() {
        wait = wait.min(at.saturating_duration_since(now));
    }
    let none = std::ptr::null_mut();
    // SAFETY: the loop of this thread; it calls `came` and `tick`.
    unsafe { system::ALooper_pollOnce(wait.as_micros().div_ceil(1000) as c_int, none, none, std::ptr::null_mut()) };
    hear();
    if DUE.take() {
        pass();
    }
    if INPUT.with_borrow(|i| i.front) {
        let soon = {
            let wanted = wanted();
            let period = wanted.beat.map_or(1.0 / 60.0, |b| b.1);
            !wanted.runs && wanted.at.is_some_and(|at| at.saturating_duration_since(Instant::now()).as_secs_f64() <= period * 1.5)
        };
        if soon {
            start_clock();
        }
    }
    if MOMENT.get().is_some_and(|at| at <= Instant::now()) {
        MOMENT.set(None);
        slim();
    }
}

/// The program `make` makes, in its window, for as long as the system lets it. On the
/// thread `begin` made for it.
pub fn run(make: impl FnOnce(&CreationContext<'_>) -> Box<dyn App> + 'static) -> ! {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(true);
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(2).unwrap());
    ctx.set_request_repaint_callback(|ask| {
        if let Some(at) = Instant::now().checked_add(ask.delay) {
            want(at);
        }
    });
    SHELL.set(Some(Shell { ctx, make: Some(Box::new(make)), app: None, frame: Frame::default(), painter: Painter::default(), screen: Screen::default(), began: Instant::now() }));
    want(Instant::now());
    loop {
        turn(None);
    }
}

// ---- The system's thread --------------------------------------------------------------

/// The window as the system lays it out now, told if it is another than before.
fn measure() {
    ask::give(|java| {
        if let Some(laid) = laid(java, None) {
            tell(Told::Laid(laid));
        }
    });
}

fn laid(java: Java, insets: Option<Object>) -> Option<Laid> {
    let resources = java.get(activity(), c"getResources", c"()Landroid/content/res/Resources;", &[])?;
    let about = java.get(resources, c"getDisplayMetrics", c"()Landroid/util/DisplayMetrics;", &[])?;
    let scale = java.real(about, c"density")?;
    let window = java.get(activity(), c"getWindow", c"()Landroid/view/Window;", &[])?;
    let windows = java.get(activity(), c"getWindowManager", c"()Landroid/view/WindowManager;", &[])?;
    let rate = java.get(windows, c"getDefaultDisplay", c"()Landroid/view/Display;", &[]).and_then(|d| java.call(d, c"getRefreshRate", c"()F", &[])).map_or(60.0, |r| r.float());
    let insets = insets.or_else(|| {
        let view = java.get(window, c"getDecorView", c"()Landroid/view/View;", &[])?;
        java.get(view, c"getRootWindowInsets", c"()Landroid/view/WindowInsets;", &[])
    });
    let (insets, keyboard) = insets.and_then(|insets| covered(java, insets)).unwrap_or_default();
    Some(Laid { scale: if scale > 0.1 { scale } else { 1.0 }, insets, keyboard, rate })
}

/// What the system's bars and the camera's hole cover of each side, and the keyboard from
/// below.
fn covered(java: Java, insets: Object) -> Option<([i32; 4], i32)> {
    if version() >= 30 {
        let of = |kinds: &[&CStr]| {
            let kinds = kinds.iter().filter_map(|kind| java.call_static(c"android/view/WindowInsets$Type", kind, c"()I", &[])).fold(0, |all, kind| all | kind.int());
            let all = java.get(insets, c"getInsets", c"(I)Landroid/graphics/Insets;", &[i(kinds)])?;
            Some([c"left", c"top", c"right", c"bottom"].map(|side| java.number(all, side).unwrap_or(0)))
        };
        return Some((of(&[c"systemBars", c"displayCutout"])?, of(&[c"ime"])?[3]));
    }
    let of = |on: Object, names: [&CStr; 4]| names.map(|name| java.call(on, name, c"()I", &[]).map_or(0, |v| v.int()));
    let bars = of(insets, [c"getSystemWindowInsetLeft", c"getSystemWindowInsetTop", c"getSystemWindowInsetRight", c"getSystemWindowInsetBottom"]);
    let hole = (version() >= 28).then(|| java.get(insets, c"getDisplayCutout", c"()Landroid/view/DisplayCutout;", &[])).flatten();
    let hole = hole.map_or([0; 4], |hole| of(hole, [c"getSafeInsetLeft", c"getSafeInsetTop", c"getSafeInsetRight", c"getSafeInsetBottom"]));
    // (Before Android 11 the bars and the keyboard come as one; no bar is a fifth of the
    // screen.)
    let high = surface().as_ref().map_or(0, |s| s.size()[1] as i32);
    let keyboard = if high > 0 && bars[3] > high / 5 { bars[3] } else { 0 };
    let mut sides: [i32; 4] = std::array::from_fn(|k| bars[k].max(hole[k]));
    if keyboard > 0 {
        sides[3] = hole[3];
    }
    Some((sides, keyboard))
}

/// Java's call when what covers the window changes (`Heard.onApplyWindowInsets`).
extern "C" fn covers(_: *mut c_void, _: Object, _: Object, insets: Object) -> Object {
    java::with(|java| {
        if let Some(laid) = laid(java, Some(insets)) {
            tell(Told::Laid(laid));
        }
    });
    insets
}

/// The window all over the screen, under the system's bars too, whose signs are light over
/// the program's dark ground.
fn dress(java: Java) -> Option<()> {
    let window = java.get(activity(), c"getWindow", c"()Landroid/view/Window;", &[])?;
    let view = java.get(window, c"getDecorView", c"()Landroid/view/View;", &[])?;
    java.call(view, c"setOnApplyWindowInsetsListener", c"(Landroid/view/View$OnApplyWindowInsetsListener;)V", &[l(ask::heard(java, 0)?)]);
    java.call(window, c"setStatusBarColor", c"(I)V", &[i(0)]);
    java.call(window, c"setNavigationBarColor", c"(I)V", &[i(0)]);
    if version() >= 28 {
        // Beside the camera's hole as well (LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES).
        let about = java.get(window, c"getAttributes", c"()Landroid/view/WindowManager$LayoutParams;", &[])?;
        java.set_number(about, c"layoutInDisplayCutoutMode", 1);
        java.call(window, c"setAttributes", c"(Landroid/view/WindowManager$LayoutParams;)V", &[l(about)]);
    }
    if version() >= 30 {
        java.call(window, c"setDecorFitsSystemWindows", c"(Z)V", &[java::z(false)]);
        return Some(());
    }
    bars(java, true)
}

/// What an intent asks: words for one that is tried out, files to be opened.
fn asked_for(java: Java, intent: Object) {
    let Some(what) = java.get(intent, c"getAction", c"()Ljava/lang/String;", &[]).map(|a| java.said(a)) else { return };
    if what == "android.intent.action.VIEW" || what == "android.intent.action.SEND" {
        let all = ask::addresses(java, intent);
        if !all.is_empty() {
            tell(Told::Opened(all));
        }
    }
}

/// Whether this program was packed to be tried out (ApplicationInfo.FLAG_DEBUGGABLE).
fn to_be_tried(java: Java) -> bool {
    let about = java.get(activity(), c"getApplicationInfo", c"()Landroid/content/pm/ApplicationInfo;", &[]);
    about.and_then(|a| java.number(a, c"flags")).is_some_and(|flags| flags & 2 != 0)
}

/// The words of a line, by its spaces; what stands between ' and ' is one.
fn split(line: &str) -> Vec<OsString> {
    let mut all = Vec::new();
    for (k, part) in line.split('\'').enumerate() {
        if k % 2 == 1 {
            all.push(part.into());
        } else {
            all.extend(part.split_whitespace().map(OsString::from));
        }
    }
    all
}

extern "C" fn opened_again(_: *mut c_void, _: Object, intent: Object) {
    java::with(|java| asked_for(java, intent));
}

unsafe extern "C" fn start(_: *mut Activity) {
    tell(Told::Front(true));
    measure();
}
unsafe extern "C" fn stop(_: *mut Activity) {
    tell(Told::Front(false));
    // What is not saved yet is: the system may end the program at once.
    until_done(Duration::from_secs(3));
}
unsafe extern "C" fn quiet(_: *mut Activity) {}
unsafe extern "C" fn saves(_: *mut Activity, size: *mut usize) -> *mut c_void {
    *size = 0;
    NONE
}
unsafe extern "C" fn destroy(gone: *mut Activity) {
    if let Ok(mut itself) = SELF.lock() {
        // (Another may be there already.)
        if itself.0 == gone {
            itself.0 = std::ptr::null_mut();
        }
    }
}
unsafe extern "C" fn focus(_: *mut Activity, has: c_int) {
    if has != 0 {
        measure();
    }
}
unsafe extern "C" fn window(_: *mut Activity, given: *mut c_void) {
    let made = Surface::new(given);
    *surface() = Some(made);
    tell(Told::Window);
    measure();
}
unsafe extern "C" fn window_changed(_: *mut Activity, _: *mut c_void) {
    tell(Told::Window);
    measure();
}
/// The system waits to show it until it is painted at its new size, so that it is not seen
/// pulled out of shape; not for long.
unsafe extern "C" fn window_redraw(_: *mut Activity, _: *mut c_void) {
    let before = SHOWN.0.lock().map_or(0, |s| *s);
    tell(Told::Window);
    if let Ok(shown) = SHOWN.0.lock() {
        let _ = SHOWN.1.wait_timeout_while(shown, Duration::from_millis(250), |shown| *shown == before);
    }
}
unsafe extern "C" fn window_gone(_: *mut Activity, _: *mut c_void) {
    // (Waits for one who paints into it.)
    *surface() = None;
}
unsafe extern "C" fn queue_there(_: *mut Activity, given: *mut c_void) {
    *queue() = Queue(given);
    tell(Told::Queue);
}
unsafe extern "C" fn queue_gone(_: *mut Activity, gone: *mut c_void) {
    let mut queue = queue();
    system::AInputQueue_detachLooper(gone);
    queue.0 = NONE;
}
unsafe extern "C" fn laid_out(_: *mut Activity, _: *mut c_void) {
    measure();
}
unsafe extern "C" fn turned(_: *mut Activity) {
    measure();
}
unsafe extern "C" fn short_of_memory(_: *mut Activity) {
    tell(Told::LowMemory);
}

/// The program's own calls, given to the classes that came with it (packed by
/// wavy_android's `pack`), which only name them.
fn answer(java: Java) -> Option<()> {
    let native = |name: &'static CStr, how: &'static CStr, call: *const c_void| Native { name: name.as_ptr(), how: how.as_ptr(), call };
    java.answer(
        java.ours("com.wavyflo.Window")?,
        &[
            native(c"onActivityResult", c"(IILandroid/content/Intent;)V", ask::chosen as *const c_void),
            native(c"onNewIntent", c"(Landroid/content/Intent;)V", opened_again as *const c_void),
        ],
    );
    java.answer(
        java.ours("com.wavyflo.Heard")?,
        &[
            native(c"onClick", c"(Landroid/content/DialogInterface;I)V", ask::clicked as *const c_void),
            native(c"onCancel", c"(Landroid/content/DialogInterface;)V", ask::cancelled as *const c_void),
            native(c"onApplyWindowInsets", c"(Landroid/view/View;Landroid/view/WindowInsets;)Landroid/view/WindowInsets;", covers as *const c_void),
        ],
    );
    java.answer(
        java.ours("com.wavyflo.Typing")?,
        &[
            native(c"onCheckIsTextEditor", c"()Z", is_typed_into as *const c_void),
            native(c"onCreateInputConnection", c"(Landroid/view/inputmethod/EditorInfo;)Landroid/view/inputmethod/InputConnection;", connected as *const c_void),
        ],
    );
    java.answer(
        java.ours("com.wavyflo.Words")?,
        &[
            native(c"setComposingText", c"(Ljava/lang/CharSequence;I)Z", composes as *const c_void),
            native(c"commitText", c"(Ljava/lang/CharSequence;I)Z", commits as *const c_void),
            native(c"finishComposingText", c"()Z", settles as *const c_void),
            native(c"deleteSurroundingText", c"(II)Z", rubs_out as *const c_void),
            native(c"performEditorAction", c"(I)Z", acts as *const c_void),
            native(c"sendKeyEvent", c"(Landroid/view/KeyEvent;)Z", keyed as *const c_void),
        ],
    );
    Some(())
}

/// What came packed with the program laid out beside each other as on a computer: once,
/// and again when it is another's. (`shipped`: the stamp's line, then for each file its
/// name and its size on a line, and its bytes.)
fn unpack(assets: *mut c_void, into: &Path) -> Option<()> {
    // SAFETY: opened, looked at while it is open, closed.
    let all = unsafe {
        let asset = system::AAssetManager_open(assets, c"shipped".as_ptr(), system::ALL_AT_ONCE);
        if asset.is_null() {
            return None;
        }
        let (at, count) = (system::AAsset_getBuffer(asset), system::AAsset_getLength64(asset));
        let all = if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at.cast::<u8>(), count.max(0) as usize).to_vec() };
        system::AAsset_close(asset);
        all
    };
    let mut rest = all.as_slice();
    let mut line = || {
        let end = rest.iter().position(|&b| b == b'\n')?;
        let line = std::str::from_utf8(&rest[..end]).ok()?.to_owned();
        rest = &rest[end + 1..];
        let (name, size) = line.rsplit_once(' ')?;
        let size: usize = size.parse().ok()?;
        let bytes = rest.get(..size)?;
        rest = &rest[size..];
        Some((name.to_owned(), bytes))
    };
    let (stamp, _) = line()?;
    let kept = into.join("stamp");
    if std::fs::read_to_string(&kept).is_ok_and(|was| was == stamp) {
        return Some(());
    }
    while let Some((name, bytes)) = line() {
        let file = into.join(&name);
        std::fs::create_dir_all(file.parent()?).ok()?;
        std::fs::write(file, bytes).ok()?;
    }
    std::fs::write(kept, stamp).ok()
}

/// The system has made an activity for the program, the first or another: the window is to
/// be its, and `main` is begun if it was not yet, on a thread of its own.
///
/// # Safety
/// Called by the system, on its own thread, with what it calls every program with.
pub unsafe fn begin(given: *mut c_void, main: fn()) {
    let itself = given.cast::<Activity>();
    let a = &*itself;
    *a.callbacks = system::Callbacks {
        start: Some(start),
        resume: Some(quiet),
        save: Some(saves),
        pause: Some(quiet),
        stop: Some(stop),
        destroy: Some(destroy),
        focus: Some(focus),
        window: Some(window),
        window_resized: Some(window_changed),
        window_redraw: Some(window_redraw),
        window_gone: Some(window_gone),
        queue: Some(queue_there),
        queue_gone: Some(queue_gone),
        content: Some(laid_out),
        configuration: Some(turned),
        low_memory: Some(short_of_memory),
    };
    java::begin(a.vm, a.env, a.object);
    java::with(|java| {
        let before = ACTIVITY.swap(java.keep(a.object), Ordering::AcqRel);
        let field = FIELD.swap(NONE, Ordering::AcqRel);
        java.let_go(field);
        java.let_go(before);
    });
    if let Ok(mut held) = SELF.lock() {
        held.0 = itself;
    }
    ask::begin();
    let first = PLACES.get().is_none();
    let path = |at: *const std::ffi::c_char| (!at.is_null()).then(|| PathBuf::from(CStr::from_ptr(at).to_string_lossy().into_owned()));
    java::with(|java| {
        if first {
            answer(java);
        }
        dress(java);
        let intent = java.get(activity(), c"getIntent", c"()Landroid/content/Intent;", &[]);
        if let Some(intent) = intent {
            if first && to_be_tried(java) {
                let line = java.get(intent, c"getStringExtra", c"(Ljava/lang/String;)Ljava/lang/String;", &[l(java.text("words"))]).map(|t| java.said(t));
                if let (Some(line), Ok(mut words)) = (line, WORDS.lock()) {
                    *words = split(&line);
                }
            }
            asked_for(java, intent);
        }
    });
    if !first {
        return;
    }
    let inner = path(a.inner).unwrap_or_default();
    let outer = path(a.outer).unwrap_or_else(|| inner.join("Documents"));
    let _ = std::fs::create_dir_all(&outer);
    // What the program asks its surroundings for, as on a computer. (No thread of the
    // program's is there yet.)
    let brief = inner.parent().map_or_else(|| inner.join("brief"), |own| own.join("cache"));
    let _ = std::fs::create_dir_all(&brief);
    std::env::set_var("HOME", &inner);
    std::env::set_var("TMPDIR", &brief);
    let _ = PLACES.set(Places { inner, outer });
    system::print_to_log();
    let assets = a.assets as usize;
    let ready = Arc::new((Mutex::new(false), Condvar::new()));
    let told = ready.clone();
    let program = std::thread::Builder::new().name("Wavy-Flo".into()).stack_size(16 << 20).spawn(move || {
        // SAFETY: this thread's own loop, held for good.
        unsafe {
            let looper = system::ALooper_prepare(system::PREPARE_WITH_IDENTS);
            system::ALooper_acquire(looper);
            LOOPER.store(looper, Ordering::Release);
        }
        if let Ok(mut there) = told.0.lock() {
            *there = true;
        }
        told.1.notify_all();
        unpack(assets as *mut c_void, &shipped());
        main();
        system::end(0)
    });
    if program.is_ok() {
        if let Ok(there) = ready.0.lock() {
            let _ = ready.1.wait_timeout_while(there, Duration::from_secs(5), |there| !*there);
        }
    }
}
