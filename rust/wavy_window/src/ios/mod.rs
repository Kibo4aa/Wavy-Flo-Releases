//! The window on an iPad and an iPhone.
//!
//! Made of the system's own parts (UIKit) and nothing between: a view that hears what
//! touches it, the screen's refreshes (CADisplayLink), pictures of the window in memory
//! that the graphics chip shares (screen.rs). In each refresh for which something is
//! wanted there is a pass of the program, as egui has it, and what it shows is laid by the
//! processor (paint.rs). With nothing wanted the clock stands still, and with it all the
//! rest: an iPad runs on its battery.
//!
//! The system calls the program, not the other way round: [`run`] never comes back. All
//! of it happens on the first thread but [`Wanted`], which any thread may ask for a pass.

pub mod ask;
pub mod board;
mod keys;
mod objc;
mod screen;

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{pos2, vec2, Event, Pos2, TouchPhase, ViewportCommand, ViewportId};
use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{class, msg_send, sel};

use crate::fingers::{Events, Finger};
use crate::frame::{higher, is_touched, keyboard_told, lifted, App, CreationContext, Frame};
use crate::paint::Painter;
use objc::{class_of, new, said, text, Id, Insets, Point, Rect};
use screen::Screen;

#[link(name = "UIKit", kind = "framework")]
extern "C" {
    static UIKeyboardWillChangeFrameNotification: Id;
    static UIKeyboardFrameEndUserInfoKey: Id;
    fn UIApplicationMain(count: c_int, words: *mut *mut c_char, program: *const AnyObject, delegate: *const AnyObject) -> c_int;
}
#[link(name = "QuartzCore", kind = "framework")]
extern "C" {
    fn CACurrentMediaTime() -> f64;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(allocator: *const c_void, at: f64, every: f64, flags: usize, order: isize, call: extern "C" fn(*mut c_void, *mut c_void), context: *mut c_void) -> *mut c_void;
    fn CFRunLoopAddTimer(on: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRunLoopTimerSetNextFireDate(timer: *mut c_void, at: f64);
}
extern "C" {
    fn _NSGetArgc() -> *mut c_int;
    fn _NSGetArgv() -> *mut *mut *mut c_char;
}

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
#[derive(Default)]
struct Wanted {
    at: Option<Instant>,
    /// The screen's clock runs: it looks at `at` in every refresh. Else the timer does,
    /// which starts it again.
    runs: bool,
    /// (CFRunLoopTimer, which any thread may set.)
    timer: usize,
    /// The last refresh of the screen, and the seconds between two.
    beat: Option<(Instant, f64)>,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted { at: None, runs: false, timer: 0, beat: None });

fn wanted() -> std::sync::MutexGuard<'static, Wanted> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The screen's last refresh, and the seconds between two, while its clock runs.
pub fn refresh() -> Option<(Instant, f64)> {
    wanted().beat
}

/// A pass wanted at `at`, or sooner where one is already. From any thread.
fn want(at: Instant) {
    let mut wanted = wanted();
    if wanted.at.is_none_or(|sooner| at < sooner) {
        wanted.at = Some(at);
        if !wanted.runs {
            set(&wanted);
        }
    }
}

/// The timer set for what is wanted: a refresh before, in which the clock begins to run.
fn set(wanted: &Wanted) {
    if let (Some(at), true) = (wanted.at, wanted.timer != 0) {
        let ahead = at.saturating_duration_since(Instant::now()).as_secs_f64() - wanted.beat.map_or(1.0 / 60.0, |b| b.1);
        // SAFETY: a timer that is never let go of; to be set from any thread.
        unsafe { CFRunLoopTimerSetNextFireDate(wanted.timer as *mut c_void, CFAbsoluteTimeGetCurrent() + ahead.max(0.0)) };
    }
}

extern "C" fn time_is_up(_: *mut c_void, _: *mut c_void) {
    if wanted().at.is_some() {
        start_clock();
    }
}

fn start_clock() {
    let front = INPUT.with_borrow(|i| i.front);
    let Some(clock) = CLOCK.with_borrow(Clone::clone).filter(|_| front) else { return };
    wanted().runs = true;
    // SAFETY: the screen's clock, made in `connected`.
    unsafe {
        let () = msg_send![&*clock, setPaused: false];
    }
}

/// A refresh of the screen: a pass, where one is wanted by the middle of it.
extern "C-unwind" fn tick(_: *mut AnyObject, _: Sel, clock: Id) {
    // SAFETY: the clock that calls.
    let (beat, next, now): (f64, f64, f64) = unsafe { (msg_send![clock, timestamp], msg_send![clock, targetTimestamp], CACurrentMediaTime()) };
    let now = (Instant::now(), now);
    let due = {
        let mut wanted = wanted();
        let period = (next - beat).clamp(0.002, 0.1);
        wanted.beat = now.0.checked_sub(Duration::from_secs_f64((now.1 - beat).clamp(0.0, 1.0))).map(|at| (at, period));
        let ahead = wanted.at.map(|at| at.saturating_duration_since(now.0).as_secs_f64());
        let due = ahead.is_some_and(|ahead| ahead <= period / 2.0);
        if due {
            wanted.at = None;
        } else if ahead.is_none_or(|ahead| ahead > period * 2.0) {
            wanted.runs = false;
            // SAFETY: as above.
            unsafe {
                let () = msg_send![clock, setPaused: true];
            }
            set(&wanted);
        }
        due
    };
    if due {
        pass();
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
    /// The view, in the system's points, how many pixels one is, and what of it lies under
    /// the clock and the bar at the bottom.
    size: egui::Vec2,
    scale: f32,
    insets: Insets,
    /// The program's own scale over that.
    zoom: f32,
    /// How much of the view the keyboard covers from below, in the system's points, and by
    /// how many of the program's it is shown higher for that.
    keyboard: f32,
    lift: f32,
    modifiers: egui::Modifiers,
    /// In front, to be seen.
    front: bool,
    /// Files the person opened with the program from elsewhere.
    opened: Vec<PathBuf>,
}

thread_local! {
    static MAKE: RefCell<Option<Make>> = const { RefCell::new(None) };
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static INPUT: RefCell<Input> = const {
        RefCell::new(Input {
            events: Events::new(),
            size: egui::Vec2::ZERO,
            scale: 1.0,
            insets: Insets { top: 0.0, left: 0.0, bottom: 0.0, right: 0.0 },
            zoom: 1.0,
            keyboard: 0.0,
            lift: 0.0,
            modifiers: egui::Modifiers::NONE,
            front: true,
            opened: Vec::new(),
        })
    };
    static WINDOW: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static PAGE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static VIEW: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static CLOCK: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    /// Nothing but the picture: without the clock at the top.
    static IMMERSED: Cell<bool> = const { Cell::new(false) };
    /// A pass was wanted while there was one.
    static MISSED: Cell<bool> = const { Cell::new(false) };
    /// A text is typed: the keyboard is out.
    static TYPING: Cell<bool> = const { Cell::new(false) };
    /// The system's leave to go on for a moment behind, by the number it gave it.
    static LEAVE: Cell<usize> = const { Cell::new(0) };
    /// When that moment is over (CFRunLoopTimer).
    static MOMENT: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// It has let go of what it keeps, and only what was under way is to end yet.
    static ENDS: Cell<bool> = const { Cell::new(false) };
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

/// The page the window shows: what the system's panels go over.
fn page() -> Option<Retained<AnyObject>> {
    PAGE.with_borrow(Clone::clone)
}

/// The program's own folder, which Files shows under On My iPad.
pub fn documents() -> PathBuf {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let folder = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Documents");
            let _ = std::fs::create_dir_all(&folder);
            folder
        })
        .clone()
}

/// The files the person opened with the program since this was last asked.
pub fn opened() -> Vec<PathBuf> {
    INPUT.with_borrow_mut(|i| std::mem::take(&mut i.opened))
}

/// While `on` the screen does not go dark for want of a hand on it: for playing, and for
/// a render, which people put down to wait for.
pub fn awake(on: bool) {
    thread_local!(static NOW: Cell<bool> = const { Cell::new(false) });
    if NOW.replace(on) != on {
        // SAFETY: documented calls, on the first thread.
        unsafe {
            let program: Id = msg_send![class!(UIApplication), sharedApplication];
            let () = msg_send![program, setIdleTimerDisabled: on];
        }
    }
}

/// While `on` nothing is seen but the program: not the system's clock, nor (after a
/// moment) the bar at the bottom.
pub fn immersed(on: bool) {
    if IMMERSED.replace(on) != on {
        if let Some(page) = page() {
            // SAFETY: documented calls.
            unsafe {
                let () = msg_send![&*page, setNeedsStatusBarAppearanceUpdate];
                let () = msg_send![&*page, setNeedsUpdateOfHomeIndicatorAutoHidden];
                // (Nothing else would have the view look how much of the top that takes:
                // laid_out.)
                let view: Id = msg_send![&*page, view];
                let window: Id = msg_send![view, window];
                let () = msg_send![window, setNeedsLayout];
                let () = msg_send![view, setNeedsLayout];
            }
        }
    }
}

// ---- A pass -----------------------------------------------------------------------

/// The program shown once more. (Taken out while it runs: what the system tells meanwhile,
/// under a question of its own, is only noted, and the pass it asked for comes after this
/// one. egui asks for a pass once and takes it to be coming: lost, there would be none
/// until the next touch.)
fn pass() {
    let Some(mut shell) = SHELL.take() else { return MISSED.set(true) };
    MISSED.set(false);
    autoreleasepool(|_| shell.pass());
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
        let (events, next, size, scale, insets, zoom, front, keyboard, lift) = INPUT.with_borrow_mut(|i| {
            i.zoom = self.ctx.zoom_factor();
            (i.events.pass(i.modifiers, begun), i.events.next(begun), i.size, i.scale, i.insets, i.zoom, i.front, i.keyboard, i.lift)
        });
        if let Some(at) = next {
            want(at);
        }
        if size.x < 1.0 || size.y < 1.0 {
            return;
        }
        let rect = egui::Rect::from_min_size(Pos2::ZERO, size / zoom);
        let info = egui::ViewportInfo {
            native_pixels_per_point: Some(scale),
            monitor_size: Some(rect.size()),
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            fullscreen: Some(true),
            focused: Some(front),
            occluded: Some(!front),
            ..Default::default()
        };
        let mut raw = egui::RawInput {
            screen_rect: Some(rect),
            safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left: insets.left as f32 / zoom, right: insets.right as f32 / zoom, top: insets.top as f32 / zoom, bottom: insets.bottom as f32 / zoom })),
            max_texture_side: Some(LETTERS),
            time: Some(self.began.elapsed().as_secs_f64()),
            events,
            focused: front,
            ..Default::default()
        };
        raw.viewports.insert(ViewportId::ROOT, info);
        let app = self.app.get_or_insert_with(|| self.make.take().expect("made once")(&CreationContext::new(self.ctx.clone())));
        app.raw_input_hook(&self.ctx, &mut raw);
        let touched = is_touched(&raw);
        let frame = &mut self.frame;
        let out = self.ctx.run_ui(raw, |ui| app.ui(ui, frame));
        let egui::FullOutput { platform_output, textures_delta, shapes, pixels_per_point, viewport_output } = out;
        for command in platform_output.commands {
            obey(command);
        }
        typing(platform_output.ime.as_ref(), touched);
        // (What touches it from the next pass on goes by that.)
        let wants = lifted(platform_output.ime.as_ref(), rect.height(), keyboard / zoom);
        if wants != lift {
            INPUT.with_borrow_mut(|i| i.lift = wants);
            self.ctx.request_repaint();
        }
        let ground = app.clear_color(&self.ctx.global_style().visuals).map(|v| (v * 255.0).round() as u8);
        let ground = egui::Color32::from_rgb(ground[0], ground[1], ground[2]);
        let mut shapes = shapes;
        higher(&mut shapes, wants, insets.top as f32 / zoom, ground);
        self.painter.take(textures_delta);
        let pixels = [(size.x * scale).round() as usize, (size.y * scale).round() as usize];
        let shapes = self.ctx.tessellate(shapes, pixels_per_point);
        self.screen.show(&mut self.painter, pixels, pixels_per_point, &shapes, ground);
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
                        std::process::exit(0);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// What egui asks of the system besides. (What is copied the program gives the system
/// itself: board.rs.)
fn obey(command: egui::OutputCommand) {
    // SAFETY: documented calls with texts.
    unsafe {
        match command {
            egui::OutputCommand::OpenUrl(open) => {
                let url: Option<Retained<AnyObject>> = msg_send![class!(NSURL), URLWithString: &*text(&open.url)];
                if let Some(url) = url {
                    let program: Id = msg_send![class!(UIApplication), sharedApplication];
                    let none: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
                    let () = msg_send![program, openURL: &*url, options: &*none, completionHandler: std::ptr::null_mut::<AnyObject>()];
                }
            }
            _ => {}
        }
    }
}

/// The keyboard out while a text is typed, and away after. (What hears it then is the
/// view; else the page, which hears a keyboard joined to the iPad.)
fn typing(typed: Option<&egui::output::IMEOutput>, touched: bool) {
    let Some(now) = keyboard_told(TYPING.get(), typed, touched) else { return };
    TYPING.set(now);
    if let (Some(view), Some(page)) = (VIEW.with_borrow(Clone::clone), page()) {
        // SAFETY: documented calls.
        unsafe {
            let _: Bool = if now { msg_send![&*view, becomeFirstResponder] } else { msg_send![&*page, becomeFirstResponder] };
        }
    }
}

// ---- What the system tells ----------------------------------------------------------

fn note(events: impl IntoIterator<Item = Event>) {
    INPUT.with_borrow_mut(|i| events.into_iter().for_each(|event| i.events.push(event)));
    want(Instant::now());
}

/// Fingers and the Pencil (and the button of a mouse joined to it).
fn touched(view: *mut AnyObject, touches: Id, phase: TouchPhase) {
    const FINGER: isize = 0;
    // SAFETY: a set of UITouch, as documented.
    let touches: Vec<(u64, Point, f64, f64, isize)> = unsafe {
        let all: Id = msg_send![touches, allObjects];
        let count: usize = msg_send![all, count];
        (0..count)
            .map(|k| {
                let touch: Id = msg_send![all, objectAtIndex: k];
                (touch as u64, msg_send![touch, preciseLocationInView: view], msg_send![touch, force], msg_send![touch, maximumPossibleForce], msg_send![touch, r#type])
            })
            .collect()
    };
    let now = Instant::now();
    INPUT.with_borrow_mut(|i| {
        for (id, at, force, most, kind) in touches {
            let at = pos2(at.x as f32, at.y as f32) / i.zoom + vec2(0.0, i.lift);
            let force = (most > 0.0).then_some((force / most) as f32);
            i.events.finger(Finger { device: 0, id, at, force, pen: kind != FINGER }, phase, i.modifiers, now);
        }
    });
    want(now);
}

extern "C-unwind" fn touches_began(view: *mut AnyObject, _: Sel, touches: Id, _: Id) {
    touched(view, touches, TouchPhase::Start);
}

extern "C-unwind" fn touches_moved(view: *mut AnyObject, _: Sel, touches: Id, _: Id) {
    touched(view, touches, TouchPhase::Move);
}

extern "C-unwind" fn touches_ended(view: *mut AnyObject, _: Sel, touches: Id, _: Id) {
    touched(view, touches, TouchPhase::End);
}

extern "C-unwind" fn touches_cancelled(view: *mut AnyObject, _: Sel, touches: Id, _: Id) {
    touched(view, touches, TouchPhase::Cancel);
}

extern "C-unwind" fn yes(_: *mut AnyObject, _: Sel) -> Bool {
    Bool::YES
}

/// The view as large as it is now.
extern "C-unwind" fn laid_out(view: *mut AnyObject, _: Sel) {
    // SAFETY: documented calls of a view.
    unsafe {
        let (bounds, mut insets): (Rect, Insets) = (msg_send![view, bounds], msg_send![view, safeAreaInsets]);
        let screen: Id = msg_send![class!(UIScreen), mainScreen];
        let scale: f64 = msg_send![screen, nativeScale];
        // Turned round while its clock was away, the system leaves no room for it when it
        // is back (iPadOS 26): it is asked how high that is.
        let all: Rect = msg_send![screen, bounds];
        if bounds.size.width == all.size.width && bounds.size.height == all.size.height {
            let window: Id = msg_send![view, window];
            let scene: Id = msg_send![window, windowScene];
            let clock: Id = msg_send![scene, statusBarManager];
            let bar: Rect = msg_send![clock, statusBarFrame];
            insets.top = insets.top.max(bar.size.height);
        }
        INPUT.with_borrow_mut(|i| (i.size, i.scale, i.insets) = (vec2(bounds.size.width as f32, bounds.size.height as f32), scale as f32, insets));
    }
    want(Instant::now());
}

/// The keyboard comes, goes, or is another: how much of the view is under it then. (One
/// that floats covers no edge, and is where the person put it.)
extern "C-unwind" fn keyboard_moves(view: *mut AnyObject, _: Sel, told: Id) {
    // SAFETY: documented calls: of the view, and of the note with the rect in it.
    unsafe {
        let about: Id = msg_send![told, userInfo];
        let value: Id = msg_send![about, objectForKey: UIKeyboardFrameEndUserInfoKey];
        if value.is_null() {
            return;
        }
        let rect: Rect = msg_send![value, CGRectValue];
        let screen: Id = msg_send![class!(UIScreen), mainScreen];
        let space: Id = msg_send![screen, coordinateSpace];
        let (rect, bounds): (Rect, Rect) = (msg_send![view, convertRect: rect, fromCoordinateSpace: space], msg_send![view, bounds]);
        let docked = rect.size.height > 0.0 && rect.origin.y + rect.size.height >= bounds.size.height - 1.0;
        let covered = if docked { (bounds.size.height - rect.origin.y).clamp(0.0, bounds.size.height) } else { 0.0 };
        INPUT.with_borrow_mut(|i| i.keyboard = covered as f32);
    }
    want(Instant::now());
}

extern "C-unwind" fn typed(_: *mut AnyObject, _: Sel, what: Id) {
    // SAFETY: an NSString.
    let what = unsafe { said(what) };
    let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    if what == "\n" { note([enter(true), enter(false)]) } else { note([Event::Text(what)]) }
}

extern "C-unwind" fn rubbed_out(_: *mut AnyObject, _: Sel) {
    let back = |pressed| Event::Key { key: egui::Key::Backspace, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    note([back(true), back(false)]);
}

/// Keys of a keyboard joined to it. (What they write comes as a text, while one is typed.)
fn pressed(presses: Id, down: bool) {
    // SAFETY: a set of UIPress, as documented.
    let keys: Vec<(isize, isize)> = unsafe {
        let all: Id = msg_send![presses, allObjects];
        let count: usize = msg_send![all, count];
        (0..count)
            .filter_map(|k| {
                let press: Id = msg_send![all, objectAtIndex: k];
                let key: Id = msg_send![press, key];
                (!key.is_null()).then(|| (msg_send![key, keyCode], msg_send![key, modifierFlags]))
            })
            .collect()
    };
    for (usage, flags) in keys {
        let modifiers = keys::held(flags);
        INPUT.with_borrow_mut(|i| i.modifiers = modifiers);
        // Written, a letter comes as a text besides, and Enter and Backspace as those.
        let writes = TYPING.get() && !modifiers.command && !modifiers.ctrl;
        let asks = match keys::key(usage).filter(|_| down && modifiers.command) {
            Some(egui::Key::C) => Some(Event::Copy),
            Some(egui::Key::X) => Some(Event::Cut),
            // (What is there the program asks for itself, when it sees this: board.rs.)
            Some(egui::Key::V) => Some(Event::Paste(String::new())),
            _ => None,
        };
        note(asks);
        match keys::key(usage) {
            Some(egui::Key::Enter | egui::Key::Backspace) if writes => {}
            Some(key) => note([Event::Key { key, physical_key: None, pressed: down, repeat: false, modifiers }]),
            None => {}
        }
    }
}

extern "C-unwind" fn presses_began(_: *mut AnyObject, _: Sel, presses: Id, _: Id) {
    pressed(presses, true);
}

extern "C-unwind" fn presses_ended(_: *mut AnyObject, _: Sel, presses: Id, _: Id) {
    pressed(presses, false);
}

extern "C-unwind" fn is_immersed(_: *mut AnyObject, _: Sel) -> Bool {
    Bool::new(IMMERSED.get())
}

/// UIStatusBarStyleLightContent: over a dark window.
extern "C-unwind" fn light(_: *mut AnyObject, _: Sel) -> isize {
    1
}

/// How long after it was left the program still has all it keeps, for one who only looks
/// something up; then it lets go of it (`App::slims`). And how long what was under way has
/// to end after that, and to leave what it held, before the program is held still where it
/// is. The system gives half a minute for both.
const MOMENT_BEHIND: f64 = 14.0;
const MOMENT_TO_END: f64 = 8.0;

/// Asks the system to let the program go on for that long, or tells it that it need not.
fn stay(on: bool) {
    // SAFETY: documented calls, on the first thread; the timer is never let go of.
    unsafe {
        let program: Id = msg_send![class!(UIApplication), sharedApplication];
        let had = LEAVE.take();
        if had != 0 {
            let () = msg_send![program, endBackgroundTask: had];
        }
        if on {
            let sooner = RcBlock::new(moment_is_over);
            LEAVE.set(msg_send![program, beginBackgroundTaskWithExpirationHandler: &*sooner]);
        }
    }
    ENDS.set(false);
    moment_in(if on { MOMENT_BEHIND } else { 1e9 });
}

fn moment_in(seconds: f64) {
    if !MOMENT.get().is_null() {
        // SAFETY: a documented call, on the first thread; the timer is never let go of.
        unsafe { CFRunLoopTimerSetNextFireDate(MOMENT.get(), CFAbsoluteTimeGetCurrent() + seconds) };
    }
}

fn moment_is_over() {
    slim();
    stay(false);
}

extern "C" fn moment(_: *mut c_void, _: *mut c_void) {
    if INPUT.with_borrow(|i| i.front) {
        return;
    }
    if ENDS.replace(true) {
        moment_is_over();
    } else {
        slim();
        moment_in(MOMENT_TO_END);
    }
}

/// In front again, or behind: there the clock stands still, and the system may end the
/// program whenever it likes.
fn in_front(front: bool) {
    let was = INPUT.with_borrow_mut(|i| std::mem::replace(&mut i.front, front));
    if front != was {
        stay(!front);
    }
    if front {
        if !was {
            HIDES.get()(false);
        }
        want(Instant::now());
        start_clock();
        return;
    }
    if let Some(clock) = CLOCK.with_borrow(Clone::clone) {
        wanted().runs = false;
        // SAFETY: the screen's clock.
        unsafe {
            let () = msg_send![&*clock, setPaused: true];
        }
    }
    if was {
        // Once more, so that the program knows, and what it keeps for next time kept.
        pass();
        if let Some(mut shell) = SHELL.take() {
            if let Some(app) = &mut shell.app {
                app.on_exit(None);
            }
            SHELL.set(Some(shell));
        }
        HIDES.get()(true);
    }
}

extern "C-unwind" fn comes_forward(_: *mut AnyObject, _: Sel, _: Id) {
    in_front(true);
}

extern "C-unwind" fn goes_behind(_: *mut AnyObject, _: Sel, _: Id) {
    in_front(false);
}

/// Files opened with the program: from Files, a mail, another program.
///
/// # Safety
/// `contexts` is a set of UIOpenURLContext.
unsafe fn opened_with(contexts: Id) {
    if contexts.is_null() {
        return;
    }
    let all: Id = msg_send![contexts, allObjects];
    let count: usize = msg_send![all, count];
    let files: Vec<PathBuf> = (0..count)
        .filter_map(|k| {
            let context: Id = msg_send![all, objectAtIndex: k];
            ask::handed(msg_send![context, URL])
        })
        .collect();
    INPUT.with_borrow_mut(|i| i.opened.extend(files));
    want(Instant::now());
}

extern "C-unwind" fn opens(_: *mut AnyObject, _: Sel, _: Id, contexts: Id) {
    // SAFETY: as documented.
    unsafe { opened_with(contexts) }
}

/// The system gives the program its window.
extern "C-unwind" fn connected(_: *mut AnyObject, _: Sel, scene: Id, _: Id, options: Id) {
    // (A second one is not asked for in the program's list, and would show the same.)
    if WINDOW.with_borrow(Option::is_some) {
        return;
    }
    // SAFETY: documented calls, on the first thread; what is made is kept for good.
    unsafe {
        let window: Id = msg_send![class!(UIWindow), alloc];
        let window: Id = msg_send![window, initWithWindowScene: scene];
        let window = Retained::from_raw(window).expect("a window");
        // The system's own panels as dark as the program is.
        const DARK: isize = 2;
        let () = msg_send![&*window, setOverrideUserInterfaceStyle: DARK];
        let page = new(class_of(c"WavyPage", class!(UIViewController), &[], |class| {
            class.add_method(sel!(prefersStatusBarHidden), is_immersed as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(prefersHomeIndicatorAutoHidden), is_immersed as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(preferredStatusBarStyle), light as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(canBecomeFirstResponder), yes as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(pressesBegan:withEvent:), presses_began as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(pressesEnded:withEvent:), presses_ended as extern "C-unwind" fn(_, _, _, _));
        }));
        let view = new(class_of(c"WavyView", class!(UIView), &[c"UIKeyInput"], |class| {
            class.add_method(sel!(layoutSubviews), laid_out as extern "C-unwind" fn(_, _));
            class.add_method(sel!(safeAreaInsetsDidChange), laid_out as extern "C-unwind" fn(_, _));
            class.add_method(sel!(touchesBegan:withEvent:), touches_began as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(touchesMoved:withEvent:), touches_moved as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(touchesEnded:withEvent:), touches_ended as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(touchesCancelled:withEvent:), touches_cancelled as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(canBecomeFirstResponder), yes as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(pressesBegan:withEvent:), presses_began as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(pressesEnded:withEvent:), presses_ended as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(hasText), yes as extern "C-unwind" fn(_, _) -> _);
            class.add_method(sel!(insertText:), typed as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(deleteBackward), rubbed_out as extern "C-unwind" fn(_, _));
            class.add_method(sel!(keyboardMoves:), keyboard_moves as extern "C-unwind" fn(_, _, _));
        }));
        let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
        let () = msg_send![center, addObserver: &*view, selector: sel!(keyboardMoves:), name: UIKeyboardWillChangeFrameNotification, object: std::ptr::null_mut::<AnyObject>()];
        let () = msg_send![&*view, setMultipleTouchEnabled: true];
        let layer: Retained<AnyObject> = msg_send![&*view, layer];
        let () = msg_send![&*layer, setOpaque: true];
        let () = msg_send![&*page, setView: &*view];
        let () = msg_send![&*window, setRootViewController: &*page];
        let () = msg_send![&*window, makeKeyAndVisible];
        let _: Bool = msg_send![&*page, becomeFirstResponder];
        let ears = new(class_of(c"WavyClock", class!(NSObject), &[], |class| {
            class.add_method(sel!(tick:), tick as extern "C-unwind" fn(_, _, _));
        }));
        // (It holds its ears itself.)
        let clock: Retained<AnyObject> = msg_send![class!(CADisplayLink), displayLinkWithTarget: &*ears, selector: sel!(tick:)];
        let turns: Id = msg_send![class!(NSRunLoop), mainRunLoop];
        let () = msg_send![&*clock, addToRunLoop: turns, forMode: kCFRunLoopCommonModes.cast::<AnyObject>()];
        let timer = CFRunLoopTimerCreate(std::ptr::null(), CFAbsoluteTimeGetCurrent() + 1e9, 1e9, 0, 0, time_is_up, std::ptr::null_mut());
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
        {
            let mut wanted = wanted();
            (wanted.timer, wanted.runs) = (timer as usize, true);
        }
        MOMENT.set(CFRunLoopTimerCreate(std::ptr::null(), CFAbsoluteTimeGetCurrent() + 1e9, 1e9, 0, 0, moment, std::ptr::null_mut()));
        CFRunLoopAddTimer(CFRunLoopGetMain(), MOMENT.get(), kCFRunLoopCommonModes);
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(true);
        ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(2).unwrap());
        ctx.set_request_repaint_callback(|ask| {
            if let Some(at) = Instant::now().checked_add(ask.delay) {
                want(at);
            }
        });
        let shell = Shell { ctx, make: MAKE.take(), app: None, frame: Frame::default(), painter: Painter::default(), screen: Screen::new(layer), began: Instant::now() };
        SHELL.set(Some(shell));
        WINDOW.set(Some(window));
        PAGE.set(Some(page));
        VIEW.set(Some(view));
        CLOCK.set(Some(clock));
        if !options.is_null() {
            opened_with(msg_send![options, URLContexts]);
        }
    }
    want(Instant::now());
}

extern "C-unwind" fn launched(_: *mut AnyObject, _: Sel, _: Id, _: Id) -> Bool {
    Bool::YES
}

/// The system is short of memory, or the program near all it may have.
extern "C-unwind" fn short_of_memory(_: *mut AnyObject, _: Sel, _: Id) {
    slim();
    want(Instant::now());
}

/// The program `make` makes, in its window, for as long as the system lets it.
pub fn run(make: impl FnOnce(&CreationContext<'_>) -> Box<dyn App> + 'static) -> ! {
    MAKE.set(Some(Box::new(make)));
    // SAFETY: what every program for an iPad begins with; the classes are there before.
    unsafe {
        class_of(c"WavyScene", class!(UIResponder), &[c"UIWindowSceneDelegate"], |class| {
            class.add_method(sel!(scene:willConnectToSession:options:), connected as extern "C-unwind" fn(_, _, _, _, _));
            class.add_method(sel!(scene:openURLContexts:), opens as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(sceneWillEnterForeground:), comes_forward as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(sceneDidEnterBackground:), goes_behind as extern "C-unwind" fn(_, _, _));
        });
        class_of(c"WavyProgram", class!(UIResponder), &[c"UIApplicationDelegate"], |class| {
            class.add_method(sel!(application:didFinishLaunchingWithOptions:), launched as extern "C-unwind" fn(_, _, _, _) -> _);
            class.add_method(sel!(applicationDidReceiveMemoryWarning:), short_of_memory as extern "C-unwind" fn(_, _, _));
        });
        let name = text("WavyProgram");
        std::process::exit(UIApplicationMain(*_NSGetArgc(), *_NSGetArgv(), std::ptr::null(), &*name));
    }
}
