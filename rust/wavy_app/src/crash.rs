//! Turns a force close into something anyone can act on (crash_report.cpp):
//! every warning goes to wavy-flo-log.txt beside the program, or where a Mac
//! application, a tablet and a phone keep the person's settings (the run before
//! kept as wavy-flo-log-previous.txt), and a fault or a panic writes
//! crash-report.txt -- the cause, the faulting address, what was reported just
//! before and the call stack -- and says so on screen. The next start says so
//! again (`Notice`). Help > Report a Bug sends both files.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

use eframe::egui;

/// Where the program writes this: beside its exe; where nobody writes into that folder
/// (a Mac application's, a tablet's, a phone's), where it keeps the rest.
pub fn program_dir() -> PathBuf {
    if wavy_core::place::sealed() {
        let folder = wavy_script::places::kept();
        let _ = std::fs::create_dir_all(&folder);
        return folder;
    }
    wavy_core::place::folder().unwrap_or_default()
}

// ---- The log -------------------------------------------------------------

/// The last messages before a fault: a fixed ring, so it reads back when the
/// heap is what broke.
const TRAIL_SLOTS: usize = 32;
const TRAIL_WIDTH: usize = 400;

struct Trail {
    lines: [[u8; TRAIL_WIDTH]; TRAIL_SLOTS],
    lengths: [usize; TRAIL_SLOTS],
    written: usize,
}

static TRAIL: Mutex<Trail> = Mutex::new(Trail { lines: [[0; TRAIL_WIDTH]; TRAIL_SLOTS], lengths: [0; TRAIL_SLOTS], written: 0 });

struct LogFile {
    path: PathBuf,
    file: Option<std::fs::File>,
    previous: String,
    repeats: u64,
    written: u64,
}

static LOG: Mutex<Option<LogFile>> = Mutex::new(None);
const LOG_LIMIT: u64 = 4 * 1024 * 1024;

fn record_trail(text: &str) {
    let mut trail = TRAIL.lock().unwrap_or_else(|e| e.into_inner());
    let slot = trail.written % TRAIL_SLOTS;
    let mut n = text.len().min(TRAIL_WIDTH);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    trail.lines[slot][..n].copy_from_slice(&text.as_bytes()[..n]);
    trail.lengths[slot] = n;
    trail.written += 1;
}

/// "hh:mm:ss.zzz " before a line of the log.
fn clock() -> String {
    #[cfg(windows)]
    {
        let t = win::now();
        format!("{:02}:{:02}:{:02}.{:03} ", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
    }
    #[cfg(not(windows))]
    crate::autosave::clock::written(c"%H:%M:%S ")
}

fn append_to_log(text: &str) {
    let mut guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let Some(log) = guard.as_mut() else { return };
    if log.written > LOG_LIMIT {
        return;
    }
    if log.file.is_none() {
        log.file = std::fs::OpenOptions::new().create(true).append(true).open(&log.path).ok();
    }
    let Some(file) = log.file.as_mut() else { return };
    // Painting can warn from inside the frame loop: a repeat is counted, not
    // written again.
    if text == log.previous {
        log.repeats += 1;
        return;
    }
    let mut out = String::new();
    if log.repeats == 1 {
        out.push_str("             the line above repeated once\r\n");
    } else if log.repeats > 1 {
        out.push_str(&format!("             the line above repeated {} times\r\n", log.repeats));
    }
    log.repeats = 0;
    log.previous = text.to_string();
    out.push_str(&clock());
    out.push_str(text);
    out.push_str("\r\n");
    log.written += out.len() as u64;
    if log.written > LOG_LIMIT {
        out.push_str("log stopped here: it reached its size limit\r\n");
    }
    let _ = file.write_all(out.as_bytes());
    let _ = file.flush();
}

/// One message: kept for a report, printed, and (a warning or worse) logged.
fn note(text: &str, to_log: bool) {
    record_trail(text);
    eprintln!("{text}");
    if to_log {
        append_to_log(text);
    }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let severity = match record.level() {
            log::Level::Error => "CRITICAL",
            log::Level::Warn => "warning ",
            log::Level::Info => "info    ",
            _ => "debug   ",
        };
        let mut text = format!("{severity} {}", record.args());
        if let (Some(file), Some(line)) = (record.file(), record.line()) {
            text.push_str(&format!(" [{file}:{line}]"));
        }
        note(&text, record.level() <= log::Level::Warn);
    }

    fn flush(&self) {}
}

static LOGGER: Logger = Logger;

// ---- Installing ----------------------------------------------------------

/// Once, before anything that could fault.
pub fn install() {
    let dir = program_dir();
    // The run before often explains this one: its log is kept.
    let log = dir.join("wavy-flo-log.txt");
    let previous = dir.join("wavy-flo-log-previous.txt");
    if log.exists() {
        let _ = std::fs::remove_file(&previous);
        let _ = std::fs::rename(&log, &previous);
    }
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(LogFile { path: log.clone(), file: None, previous: String::new(), repeats: 0, written: 0 });
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);
    // A dialog would hang a run nobody watches.
    let alerts = !wavy_core::place::words().skip(1).any(|a| {
        let a = a.to_string_lossy();
        a.contains("self-test") || a.contains("benchmark") || a.contains("screenshot") || a == "--crash-report"
    });
    #[cfg(windows)]
    win::install(&dir.join("crash-report.txt"), &log, alerts);
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    by_signal::install(&dir.join("crash-report.txt"), &log);
    #[cfg(not(windows))]
    let _ = alerts;
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "of an unrecognised type".into());
        let mut detail = format!("Unhandled error: {message}");
        if let Some(at) = info.location() {
            detail.push_str(&format!(" at {}:{}", at.file(), at.line()));
        }
        // Only where a panic ends the program (the release build): elsewhere
        // it may still be caught.
        if cfg!(panic = "abort") {
            fatal(&detail);
        } else {
            note(&format!("FATAL    {detail}"), true);
        }
        default(info);
    }));
}

const CAUSE_PANIC: &str = "the program hit an error no part of it was written to recover from";

fn fatal(detail: &str) {
    note(&format!("FATAL    {detail}"), true);
    #[cfg(windows)]
    win::report_fatal(CAUSE_PANIC, detail);
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    by_signal::report_fatal(CAUSE_PANIC, detail);
}

/// A panic inside an effect pack, which ends the program without reaching the
/// program's own panic hook (wavy_sdk's `report_panics` finds this export).
#[no_mangle]
pub extern "C" fn WavyReportPanic(text: *const u8, len: usize) {
    if text.is_null() {
        return;
    }
    // SAFETY: the pack hands over its message and its length.
    let message = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(text, len) }).into_owned();
    fatal(&format!("Unhandled error in an effect pack: {message}"));
}

/// `--crash-on-purpose`: proves the reporter works.
pub fn on_purpose() -> ! {
    // SAFETY: none -- this is the fault asked for.
    unsafe { std::ptr::without_provenance_mut::<i32>(0x10).write_volatile(1) };
    std::process::abort()
}

/// The file the program's own code is in: one in a folder that has another name each time
/// the program is installed.
#[cfg(target_os = "android")]
pub use by_signal::own_file;

// ---- The next start ------------------------------------------------------

/// The report of a run that ended in a crash, moved aside under its time so it
/// is told once and kept.
pub fn take_pending() -> Option<PathBuf> {
    let dir = program_dir();
    let report = dir.join("crash-report.txt");
    if !report.exists() {
        return None;
    }
    #[cfg(windows)]
    let stamp = {
        let t = win::now();
        format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    };
    #[cfg(not(windows))]
    let stamp = crate::autosave::clock::written(c"%Y%m%d-%H%M%S");
    let kept = dir.join(format!("crash-report-{stamp}.txt"));
    std::fs::rename(&report, &kept).ok().map(|()| kept)
}

/// `--crash-report`: the last run's report, taken, into crash-report-read.txt;
/// the exit code 1 when there was none.
pub fn read_report() -> i32 {
    let dir = program_dir();
    let path = dir.join("crash-report.txt");
    let report = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    let text = if report.is_empty() { "no crash recorded" } else { &report };
    let _ = std::fs::write(dir.join("crash-report-read.txt"), text);
    i32::from(report.is_empty())
}

/// What closed the program last time, said over the window when it starts.
pub struct Notice {
    path: PathBuf,
    report: String,
    details: bool,
}

impl Notice {
    pub fn read(path: PathBuf) -> Notice {
        let report = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        Notice { path, report, details: false }
    }

    /// The lines that say what happened, then where the whole report is.
    fn informative(&self) -> String {
        let cause: Vec<&str> = self
            .report
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("Cause:") || l.starts_with("Detail:") || l.starts_with("Tried to"))
            .collect();
        let what = if cause.is_empty() {
            "The report is empty, so the program did not live long enough to finish writing it.".to_string()
        } else {
            cause.join("\n")
        };
        format!("{what}\n\nThe full report is saved at:\n{}", self.path.display())
    }

    /// The box, over everything; true once it is closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let informative = self.informative();
        let shown = egui::Modal::new(egui::Id::unique("crash notice")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(egui::RichText::new("Wavy-Flo closed unexpectedly").size(14.0).strong());
            ui.add_space(6.0);
            ui.label("Wavy-Flo closed unexpectedly the last time it ran.");
            ui.add_space(4.0);
            ui.label(&informative);
            if self.details {
                ui.add_space(4.0);
                egui::ScrollArea::both().max_height(260.0).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&self.report).monospace().size(11.0)).extend());
                });
            }
            ui.add_space(8.0);
            let mut close = false;
            // As a message box has them on Windows: OK, then Show Details, at
            // the right.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.report.trim().is_empty() {
                    let label = if self.details { "Hide Details..." } else { "Show Details..." };
                    if crate::modal::button(ui, label).clicked() {
                        self.details = !self.details;
                    }
                }
                if crate::modal::button(ui, "OK").clicked() {
                    close = true;
                }
            });
            close
        });
        // Enter or Escape closes it, as a message box; a click beside it not.
        shown.inner || ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter))
    }
}

// ---- Writing the report --------------------------------------------------

/// A line built without the heap.
struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    fn new() -> Self {
        Text { bytes: [0; N], len: 0 }
    }
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

impl<const N: usize> std::fmt::Write for Text<N> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let mut n = s.len().min(N - self.len);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

/// What the program reported just before, a line each. (Not waited for: the
/// thread that broke may be the one adding to it.)
fn write_trail(line: &mut dyn FnMut(&str)) {
    use std::fmt::Write as _;
    line("What the program reported just before");
    match TRAIL.try_lock() {
        Ok(trail) if trail.written > 0 => {
            for i in trail.written.saturating_sub(TRAIL_SLOTS)..trail.written {
                let slot = i % TRAIL_SLOTS;
                let mut out = Text::<512>::new();
                let _ = write!(out, "  {}", std::str::from_utf8(&trail.lines[slot][..trail.lengths[slot]]).unwrap_or_default());
                line(out.as_str());
            }
        }
        _ => line("  nothing was logged"),
    }
}

/// The report's last lines: the log it goes with.
fn write_where(log: &str, line: &mut dyn FnMut(&str)) {
    use std::fmt::Write as _;
    let mut last = Text::<1024>::new();
    let _ = write!(last, "The full message log is at {log}");
    line(last.as_str());
    line("Please send both files. They name the code that failed.");
}

const CAUSE_MEMORY: &str = "the program read or wrote memory it does not own";
const CAUSE_STACK: &str = "the program ran out of stack, usually endless recursion";
const CAUSE_DIVIDED: &str = "the program divided a whole number by zero";
const CAUSE_INSTRUCTION: &str = "the processor was handed an instruction it does not have";
const CAUSE_OTHER: &str = "the processor hit a fault it could not continue past";

/// A Mac, an iPad and Android tell the program of a fault as a signal, on the thread
/// that broke. What follows does without the heap and waits for no lock, for
/// either may be what broke; once the report is written the fault goes its way,
/// and the system makes the report of its own.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
mod by_signal {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::fmt::Write as _;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::OnceLock;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::Text;

    struct Places {
        report: CString,
        log: String,
        /// How far the clock here is ahead of the world's, in seconds.
        ahead: i64,
    }

    static PLACES: OnceLock<Places> = OnceLock::new();

    /// One report a run: none yet, one being written, or written.
    static REPORT: AtomicU8 = AtomicU8::new(NONE);
    const NONE: u8 = 0;
    const BEGUN: u8 = 1;
    const WRITTEN: u8 = 2;

    /// `struct sigaction`.
    #[cfg(target_vendor = "apple")]
    #[repr(C)]
    struct Action {
        told: usize,
        _held_back: u32,
        how: c_int,
    }
    #[cfg(target_os = "android")]
    #[repr(C)]
    struct Action {
        how: c_int,
        told: usize,
        _held_back: u64,
        _back: usize,
    }

    impl Action {
        /// (Nothing else is held back meanwhile.)
        const fn new(told: usize, how: c_int) -> Action {
            #[cfg(target_vendor = "apple")]
            return Action { told, _held_back: 0, how };
            #[cfg(target_os = "android")]
            return Action { how, told, _held_back: 0, _back: 0 };
        }
    }

    /// `Dl_info`: whose code an address is in, and the name nearest before it.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Found {
        file: *const c_char,
        base: usize,
        name: *const c_char,
        start: usize,
    }

    extern "C" {
        fn sigaction(signal: c_int, action: *const Action, before: *mut Action) -> c_int;
        fn alarm(seconds: u32) -> u32;
        fn open(path: *const c_char, how: c_int, ...) -> c_int;
        fn write(file: c_int, bytes: *const c_void, size: usize) -> isize;
        fn close(file: c_int) -> c_int;
        fn dladdr(address: usize, into: *mut Found) -> c_int;
        #[cfg(test)]
        fn _exit(code: c_int) -> !;
        fn pthread_self() -> usize;
    }

    const SIGILL: c_int = 4;
    const SIGTRAP: c_int = 5;
    const SIGABRT: c_int = 6;
    const SIGFPE: c_int = 8;
    const SIGBUS: c_int = if cfg!(target_vendor = "apple") { 10 } else { 7 };
    const SIGSEGV: c_int = 11;
    /// On the stack kept for it, for the thread's own may have run out; and told
    /// what happened, not only that something did.
    const ON_ITS_STACK_AND_TOLD: c_int = if cfg!(target_vendor = "apple") { 0x0001 | 0x0040 } else { 0x0800_0000 | 0x0004 };
    const HEARD: [c_int; 6] = [SIGILL, SIGTRAP, SIGABRT, SIGFPE, SIGBUS, SIGSEGV];

    /// Who heard of them before: Android's own writer of reports.
    static BEFORE: OnceLock<[Action; 6]> = OnceLock::new();

    pub fn install(report: &Path, log: &Path) {
        // "+0700".
        let zone = crate::autosave::clock::written(c"%z");
        let number = |digits: std::ops::Range<usize>| zone.get(digits).and_then(|d| d.parse::<i64>().ok()).unwrap_or(0);
        let ahead = (number(1..3) * 60 + number(3..5)) * if zone.starts_with('-') { -60 } else { 60 };
        let _ = PLACES.set(Places { report: CString::new(report.as_os_str().as_bytes()).unwrap_or_default(), log: log.to_string_lossy().into_owned(), ahead });
        let action = Action::new(on_fault as *const () as usize, ON_ITS_STACK_AND_TOLD);
        let _ = BEFORE.set(HEARD.map(|signal| {
            let mut before = Action::new(0, 0);
            // SAFETY: the process's own handlers, set once at the start.
            unsafe { sigaction(signal, &action, &mut before) };
            before
        }));
    }

    /// Of an error the program found itself: its stack as Rust tells it.
    pub fn report_fatal(cause: &str, detail: &str) {
        report(cause, detail, "", &mut |line| {
            for call in std::backtrace::Backtrace::force_capture().to_string().lines() {
                line(call);
            }
        });
    }

    fn report(cause: &str, detail: &str, tried: &str, stack: &mut dyn FnMut(&mut dyn FnMut(&str))) {
        let Some(places) = PLACES.get() else { return };
        if REPORT.compare_exchange(NONE, BEGUN, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            // Another thread's is being written: not cut off halfway. (Unless it
            // broke itself: ending beats hanging.)
            for _ in 0..50 {
                if REPORT.load(Ordering::SeqCst) == WRITTEN {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            return;
        }
        // SAFETY: a path that ends, and bytes with their number. The alarm ends
        // the program should what is asked here wait for what broke.
        unsafe {
            alarm(5);
            // Written anew, readable by all: O_WRONLY | O_CREAT | O_TRUNC.
            const ANEW: c_int = if cfg!(target_vendor = "apple") { 0x0601 } else { 0x0241 };
            let file = open(places.report.as_ptr(), ANEW, 0o644 as c_int);
            let mut line = |text: &str| {
                for part in [text, "\n"] {
                    write(file, part.as_ptr().cast(), part.len());
                }
            };
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) + places.ahead;
            let (year, month, day) = crate::autosave::clock::date(now.div_euclid(86_400));
            let second = now.rem_euclid(86_400);
            let mut out = Text::<128>::new();
            let _ = write!(out, "Wavy-Flo closed unexpectedly at {year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", second / 3600, second / 60 % 60, second % 60);
            line(out.as_str());
            let mut out = Text::<2048>::new();
            let _ = write!(out, "Cause: {cause}\nDetail: {detail}");
            line(out.as_str());
            if !tried.is_empty() {
                line(tried);
            }
            line("");
            super::write_trail(&mut line);
            line("");
            line("Call stack, innermost first");
            stack(&mut line);
            line("");
            super::write_where(&places.log, &mut line);
            close(file);
            alarm(0);
        }
        REPORT.store(WRITTEN, Ordering::SeqCst);
    }

    #[cfg(target_os = "android")]
    pub fn own_file() -> String {
        let mut found = Found { file: std::ptr::null(), base: 0, name: std::ptr::null(), start: 0 };
        // SAFETY: asked of a function that is there, and so is the name of its file.
        unsafe {
            if dladdr(own_file as *const () as usize, &mut found) == 0 || found.file.is_null() {
                return String::new();
            }
            CStr::from_ptr(found.file).to_string_lossy().into_owned()
        }
    }

    /// Where an address lives: whose code and how far in it, and the function.
    unsafe fn describe(address: usize, line: &mut dyn FnMut(&str)) {
        let mut found = Found { file: std::ptr::null(), base: 0, name: std::ptr::null(), start: 0 };
        let mut out = Text::<1024>::new();
        if dladdr(address, &mut found) == 0 || found.file.is_null() {
            let _ = write!(out, "  ?+0x{address:x}");
        } else {
            let text = |at: *const c_char| std::str::from_utf8(CStr::from_ptr(at).to_bytes()).unwrap_or("?");
            let _ = write!(out, "  {}+0x{:x}", text(found.file).rsplit('/').next().unwrap_or("?"), address - found.base);
            if !found.name.is_null() {
                let _ = write!(out, "  {}+0x{:x}", text(found.name), address - found.start);
            }
        }
        line(out.as_str());
    }

    /// What the thread was at: its instruction, the one it was to return to, its
    /// frame and its stack, and whether it was writing.
    struct At {
        code: usize,
        back: usize,
        frame: usize,
        stack: usize,
        writing: bool,
    }

    impl At {
        /// Read from the `ucontext_t` a fault is told with: its `uc_mcontext` begins at
        /// 176 with where it was, the registers after it, and further on what kind it was.
        #[cfg(target_os = "android")]
        unsafe fn of(context: *const u8) -> At {
            let number = |offset: usize| *context.add(offset).cast::<usize>();
            let half = |offset: usize| *context.add(offset).cast::<u32>();
            // (Parts one after the other, each with its name and length; none has none.)
            const KIND: u32 = 0x4553_5201;
            let (mut part, mut writing) = (464, false);
            while part < 464 + 4000 && half(part) != 0 && half(part + 4) != 0 {
                if half(part) == KIND {
                    writing = number(part + 8) >> 6 & 1 == 1;
                    break;
                }
                part += half(part + 4) as usize;
            }
            At { code: number(440), back: number(424), frame: number(416), stack: number(432), writing }
        }

        /// Read from the `ucontext_t` a fault is told with: its `uc_mcontext`,
        /// whose first part says of the fault and whose second is the registers.
        #[cfg(target_vendor = "apple")]
        unsafe fn of(context: *const u8) -> At {
            let state = *context.add(48).cast::<*const u8>();
            let number = |offset: usize| *state.add(offset).cast::<usize>();
            let half = |offset: usize| *state.add(offset).cast::<u32>();
            #[cfg(target_arch = "aarch64")]
            return At { code: number(272), back: number(256), frame: number(248), stack: number(264), writing: half(8) >> 6 & 1 == 1 };
            #[cfg(target_arch = "x86_64")]
            return At { code: number(144), back: 0, frame: number(64), stack: number(72), writing: half(4) >> 1 & 1 == 1 };
        }

        /// The calls that led there, by the frame each leaves on the stack; one
        /// that called itself over and over is told once, and how often.
        unsafe fn walk(&self, line: &mut dyn FnMut(&str)) {
            // (An address signed by the processor is its lower 47 bits.)
            let plain = |address: usize| address & 0x7fff_ffff_ffff;
            let (low, high) = stack_of_this_thread();
            let (mut last, mut again, mut told) = (0, 0, 0);
            let mut call = |address: usize| {
                if address == last {
                    again += 1;
                    return;
                }
                // (Two that call each other are not worth a page for each time.)
                if told > 200 {
                    return;
                }
                if again > 0 {
                    let mut out = Text::<64>::new();
                    let _ = write!(out, "  and that {again} times more");
                    line(out.as_str());
                }
                (last, again) = (address, 0);
                if address != 0 {
                    describe(address, line);
                    told += 1;
                }
            };
            call(self.code);
            // What makes no frame of its own, or was never there, was called from here.
            let mut called_from = plain(self.back);
            if called_from != 0 {
                call(called_from);
            }
            let mut frame = self.frame;
            while frame >= low && frame + 16 <= high && frame % 8 == 0 {
                let [next, back] = *(frame as *const [usize; 2]);
                if plain(back) != std::mem::take(&mut called_from) {
                    call(plain(back));
                }
                if next <= frame || plain(back) == 0 {
                    break;
                }
                frame = next;
            }
            call(0);
        }
    }

    /// Its lowest address and the one after its highest.
    #[cfg(target_os = "android")]
    unsafe fn stack_of_this_thread() -> (usize, usize) {
        extern "C" {
            fn pthread_getattr_np(thread: usize, into: *mut [u64; 7]) -> c_int;
            fn pthread_attr_getstack(of: *const [u64; 7], low: *mut usize, size: *mut usize) -> c_int;
        }
        let (mut of, mut low, mut size) = ([0; 7], 0, 0);
        if pthread_getattr_np(pthread_self(), &mut of) != 0 || pthread_attr_getstack(&of, &mut low, &mut size) != 0 {
            return (0, 0);
        }
        (low, low + size)
    }

    /// Its lowest address and the one after its highest.
    #[cfg(target_vendor = "apple")]
    unsafe fn stack_of_this_thread() -> (usize, usize) {
        extern "C" {
            fn pthread_get_stackaddr_np(thread: usize) -> usize;
            fn pthread_get_stacksize_np(thread: usize) -> usize;
        }
        let me = pthread_self();
        let high = pthread_get_stackaddr_np(me);
        (high - pthread_get_stacksize_np(me), high)
    }

    unsafe extern "C" fn on_fault(signal: c_int, about: *const u8, context: *const u8) {
        let at = At::of(context);
        // `si_addr`.
        let address = *about.add(if cfg!(target_vendor = "apple") { 24 } else { 16 }).cast::<usize>();
        let touched = matches!(signal, SIGSEGV | SIGBUS);
        let low = stack_of_this_thread().0;
        let cause = match signal {
            // Both at the end of what the stack may grow to.
            SIGSEGV | SIGBUS if at.stack.abs_diff(low) < 1 << 17 && address.abs_diff(at.stack) < 1 << 17 => super::CAUSE_STACK,
            SIGSEGV | SIGBUS => super::CAUSE_MEMORY,
            SIGFPE => super::CAUSE_DIVIDED,
            SIGILL => super::CAUSE_INSTRUCTION,
            SIGABRT | SIGTRAP => "a part of the program or of the system found an error it does not go on from",
            _ => super::CAUSE_OTHER,
        };
        let mut detail = Text::<128>::new();
        let _ = write!(detail, "Signal {signal}");
        let mut tried = Text::<128>::new();
        if touched {
            let _ = write!(tried, "Tried to {} address 0x{address:x}", if at.writing { "write" } else { "read" });
        }
        report(cause, detail.as_str(), tried.as_str(), &mut |line| at.walk(line));
        // As if nobody had been told: the same again, and the program ends.
        let before = BEFORE.get().zip(HEARD.iter().position(|&s| s == signal)).map(|(all, k)| &all[k]);
        sigaction(signal, before.unwrap_or(&Action::new(0, 0)), std::ptr::null_mut());
        // (A test's ends here, and leaves the Mac no report to make.)
        #[cfg(test)]
        _exit(70);
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::fmt::Write as _;
    use std::path::Path;
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
    use std::sync::OnceLock;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE, HANDLE, HMODULE, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::{CreateFileW, WriteFile, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE};
    use windows::Win32::System::Diagnostics::Debug::*;
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Threading::{CreateThread, GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, Sleep, WaitForSingleObject, INFINITE, THREAD_CREATION_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST};

    use super::Text;

    struct Places {
        /// Where the .pdb is looked for: beside the program (the exe names it
        /// without a folder).
        symbols: Vec<u16>,
        report: Vec<u16>,
        report_text: String,
        log_text: String,
        alerts: bool,
    }

    static PLACES: OnceLock<Places> = OnceLock::new();
    static REPORTING: AtomicI32 = AtomicI32::new(0);
    static REPORTING_THREAD: AtomicU32 = AtomicU32::new(0);

    pub fn now() -> SYSTEMTIME {
        // SAFETY: fills a value.
        unsafe { GetLocalTime() }
    }

    pub fn install(report: &Path, log: &Path, alerts: bool) {
        let wide = |p: &Path| p.to_string_lossy().encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let _ = PLACES.set(Places {
            symbols: wide(report.parent().unwrap_or(Path::new("."))),
            report: wide(report),
            report_text: report.to_string_lossy().into_owned(),
            log_text: log.to_string_lossy().into_owned(),
            alerts,
        });
        // SAFETY: the process's own handlers, set once at the start.
        unsafe {
            SetUnhandledExceptionFilter(Some(on_exception));
            // A fault handled elsewhere would skip the filter.
            let before = SetErrorMode(SEM_NOGPFAULTERRORBOX);
            SetErrorMode(THREAD_ERROR_MODE(before.0 | SEM_NOGPFAULTERRORBOX.0));
        }
    }

    /// One report a run. Rendering runs on many threads: the others that fault
    /// wait, so the one writing is not cut off halfway.
    fn claim() -> bool {
        // SAFETY: this thread's id.
        let me = unsafe { GetCurrentThreadId() };
        if REPORTING.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            REPORTING_THREAD.store(me, Ordering::SeqCst);
            return true;
        }
        // Unless the handler itself faulted: dying beats hanging.
        if REPORTING_THREAD.load(Ordering::SeqCst) == me {
            return false;
        }
        // SAFETY: waits for the process to end.
        unsafe { Sleep(INFINITE) };
        false
    }

    pub fn report_fatal(cause: &str, detail: &str) {
        if PLACES.get().is_none() || !claim() {
            return;
        }
        // SAFETY: writes a report of the running process.
        unsafe { write_report(cause, detail, std::ptr::null()) };
        alert(cause, detail);
    }

    impl<const N: usize> Text<N> {
        fn push_wide(&mut self, wide: &[u16]) {
            for c in char::decode_utf16(wide.iter().copied()) {
                let _ = self.write_char(c.unwrap_or('?'));
            }
        }
    }

    fn leaf(path: &[u16]) -> &[u16] {
        path.iter().rposition(|&c| c == u16::from(b'\\')).map_or(path, |at| &path[at + 1..])
    }

    /// Where an address lives: module and offset, and the function and line
    /// where the .pdb is beside the program.
    unsafe fn describe(process: HANDLE, address: u64, out: &mut Text<1024>) {
        let mut module = HMODULE::default();
        let mut name = [0u16; 520];
        let mut length = 0;
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address as usize as *const u16),
            &mut module,
        )
        .is_ok()
        {
            length = GetModuleFileNameW(Some(module), &mut name) as usize;
        }
        let _ = out.write_str("  ");
        let offset = if length > 0 {
            out.push_wide(leaf(&name[..length]));
            address.wrapping_sub(module.0 as usize as u64)
        } else {
            let _ = out.write_str("?");
            0
        };
        let _ = write!(out, "+0x{offset:x}");

        #[repr(C)]
        struct Symbol {
            info: SYMBOL_INFOW,
            more: [u16; 256],
        }
        let mut symbol: Symbol = std::mem::zeroed();
        symbol.info.SizeOfStruct = std::mem::size_of::<SYMBOL_INFOW>() as u32;
        symbol.info.MaxNameLen = 255;
        let mut displacement = 0u64;
        let named = SymFromAddrW(process, address, Some(&mut displacement), std::ptr::addr_of_mut!(symbol).cast()).is_ok() && symbol.info.NameLen > 0;
        let mut line = IMAGEHLP_LINEW64 { SizeOfStruct: std::mem::size_of::<IMAGEHLP_LINEW64>() as u32, ..Default::default() };
        let mut column = 0u32;
        let located = SymGetLineFromAddrW64(process, address, &mut column, &mut line).is_ok() && !line.FileName.is_null();
        if named {
            let start = std::ptr::addr_of!(symbol).cast::<u8>().add(std::mem::offset_of!(SYMBOL_INFOW, Name)).cast::<u16>();
            let _ = out.write_str("  ");
            out.push_wide(std::slice::from_raw_parts(start, (symbol.info.NameLen as usize).min(255)));
            if located {
                let _ = out.write_str("  (");
                out.push_wide(leaf(line.FileName.as_wide()));
                let _ = write!(out, ":{})", line.LineNumber);
            } else {
                let _ = write!(out, "+0x{displacement:x}");
            }
        }
    }

    unsafe extern "system" fn table_access(process: HANDLE, base: u64) -> *mut c_void {
        SymFunctionTableAccess64(process, base)
    }

    unsafe extern "system" fn module_base(process: HANDLE, address: u64) -> u64 {
        SymGetModuleBase64(process, address)
    }

    /// The call stack of the faulting thread (from its context), else of this one.
    unsafe fn stack(process: HANDLE, context: *const CONTEXT, line: &mut dyn FnMut(&str)) {
        #[cfg(target_arch = "x86_64")]
        if !context.is_null() {
            #[repr(C, align(16))]
            struct Aligned(CONTEXT);
            let mut walking = Aligned(*context);
            let address = |offset: u64| ADDRESS64 { Offset: offset, Segment: 0, Mode: AddrModeFlat };
            let mut frame = STACKFRAME64 { AddrPC: address(walking.0.Rip), AddrFrame: address(walking.0.Rbp), AddrStack: address(walking.0.Rsp), ..Default::default() };
            for _ in 0..62 {
                let more = StackWalk64(
                    0x8664, // AMD64
                    process,
                    GetCurrentThread(),
                    &mut frame,
                    std::ptr::addr_of_mut!(walking.0).cast(),
                    None,
                    Some(table_access),
                    Some(module_base),
                    None,
                );
                if !more.as_bool() || frame.AddrPC.Offset == 0 {
                    break;
                }
                let mut out = Text::new();
                describe(process, frame.AddrPC.Offset, &mut out);
                line(out.as_str());
            }
            return;
        }
        let mut frames = [std::ptr::null_mut::<c_void>(); 62];
        let count = RtlCaptureStackBackTrace(0, &mut frames, None);
        for &at in frames.iter().take(usize::from(count)) {
            let mut out = Text::new();
            describe(process, at as usize as u64, &mut out);
            line(out.as_str());
        }
    }

    unsafe fn write_report(cause: &str, detail: &str, exception: *const EXCEPTION_POINTERS) {
        let Some(places) = PLACES.get() else { return };
        let Ok(file) = CreateFileW(PCWSTR(places.report.as_ptr()), GENERIC_WRITE.0, FILE_SHARE_MODE(0), None, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, None) else {
            return;
        };
        let mut line = |text: &str| {
            let _ = WriteFile(file, Some(text.as_bytes()), None, None);
            let _ = WriteFile(file, Some(b"\r\n"), None, None);
        };
        let t = now();
        let mut head = Text::<128>::new();
        let _ = write!(head, "Wavy-Flo closed unexpectedly at {:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
        line(head.as_str());
        let mut said = Text::<1024>::new();
        let _ = write!(said, "Cause: {cause}");
        line(said.as_str());
        if !detail.is_empty() {
            let mut more = Text::<2048>::new();
            let _ = write!(more, "Detail: {detail}");
            line(more.as_str());
        }
        let record = exception.as_ref().and_then(|e| e.ExceptionRecord.as_ref());
        if let Some(r) = record.filter(|r| r.ExceptionCode.0 as u32 == 0xC000_0005 && r.NumberParameters >= 2) {
            let mut tried = Text::<128>::new();
            let _ = write!(tried, "Tried to {} address 0x{:x}", if r.ExceptionInformation[0] != 0 { "write" } else { "read" }, r.ExceptionInformation[1]);
            line(tried.as_str());
        }
        let process = GetCurrentProcess();
        SymSetOptions(SYMOPT_DEFERRED_LOADS | SYMOPT_UNDNAME | SYMOPT_LOAD_LINES);
        let _ = SymInitializeW(process, PCWSTR(places.symbols.as_ptr()), true);
        if let Some(r) = record {
            line("");
            line("Faulting instruction");
            let mut out = Text::new();
            describe(process, r.ExceptionAddress as usize as u64, &mut out);
            line(out.as_str());
        }
        line("");
        super::write_trail(&mut line);
        line("");
        line("Call stack, innermost first");
        stack(process, exception.as_ref().map_or(std::ptr::null(), |e| e.ContextRecord), &mut line);
        line("");
        super::write_where(&places.log_text, &mut line);
        let _ = CloseHandle(file);
    }

    /// Said on screen while it happens; on a thread of its own, since a stack
    /// overflow leaves the faulting one no room.
    fn alert(cause: &str, detail: &str) {
        let Some(places) = PLACES.get().filter(|p| p.alerts) else { return };
        let text = format!(
            "Wavy-Flo had to close.\r\n\r\nWhat happened:\r\n{cause}\r\n{detail}\r\n\r\nA report naming the code that failed was saved to:\r\n{}\r\n\r\nPlease send that file.",
            places.report_text
        );
        let boxed = Box::into_raw(Box::new(text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>()));
        // SAFETY: the text lives until the process ends.
        unsafe {
            if let Ok(thread) = CreateThread(None, 0, Some(show_alert), Some(boxed.cast_const().cast()), THREAD_CREATION_FLAGS(0), None) {
                WaitForSingleObject(thread, 120_000);
                let _ = CloseHandle(thread);
            }
        }
    }

    unsafe extern "system" fn show_alert(text: *mut c_void) -> u32 {
        let text = &*(text as *const Vec<u16>);
        MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Wavy-Flo closed unexpectedly"), MB_OK | MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND);
        0
    }

    unsafe extern "system" fn on_exception(exception: *const EXCEPTION_POINTERS) -> i32 {
        if !claim() {
            return EXCEPTION_EXECUTE_HANDLER;
        }
        let code = exception.as_ref().and_then(|e| e.ExceptionRecord.as_ref()).map_or(0, |r| r.ExceptionCode.0 as u32);
        let cause = match code {
            0xC000_0005 => super::CAUSE_MEMORY,
            0xE06D_7363 => "a C++ error was thrown and no part of the program caught it",
            0xC000_00FD => super::CAUSE_STACK,
            0xC000_0094 => super::CAUSE_DIVIDED,
            0xC000_001D => super::CAUSE_INSTRUCTION,
            _ => super::CAUSE_OTHER,
        };
        let mut detail = Text::<128>::new();
        let _ = write!(detail, "Exception code 0x{code:08x}");
        write_report(cause, detail.as_str(), exception);
        alert(cause, detail.as_str());
        EXCEPTION_EXECUTE_HANDLER
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::path::Path;

    #[inline(never)]
    fn deeper(n: u64) -> u64 {
        let room = std::hint::black_box([n; 64]);
        if room[0] == u64::MAX { 0 } else { deeper(n + 1) + room[(n % 64) as usize] }
    }

    #[inline(never)]
    fn falls(how: &str) {
        match how {
            // SAFETY: none -- these are the faults asked for.
            "memory" => unsafe { std::ptr::without_provenance_mut::<i32>(0x10).write_volatile(1) },
            "nowhere" => unsafe { std::mem::transmute::<usize, extern "C" fn()>(std::hint::black_box(0x20))() },
            "stack" => drop(std::hint::black_box(deeper(0))),
            "thread" => drop(std::thread::spawn(|| falls("memory")).join()),
            "together" => {
                let all: Vec<_> = (0..8).map(|_| std::thread::spawn(|| falls("memory"))).collect();
                all.into_iter().for_each(|t| drop(t.join()));
            }
            _ => std::process::abort(),
        }
    }

    /// Falls only in the programs the next test starts.
    #[test]
    fn falls_when_told() {
        let (Ok(how), Ok(report)) = (std::env::var("WAVY_FALL"), std::env::var("WAVY_FALL_REPORT")) else { return };
        by_signal::install(Path::new(&report), Path::new("/there/wavy-flo-log.txt"));
        record_trail("info     the last thing said");
        falls(&how);
    }

    /// Whatever ends the program, the report says what it was and where.
    #[test]
    fn a_fall_is_written_down() {
        let program = std::env::current_exe().unwrap();
        let fallen = |how: &'static str| {
            let report = std::env::temp_dir().join(format!("wavy-fall-{}-{how}.txt", std::process::id()));
            let ran = std::process::Command::new(&program).args(["--exact", "crash::tests::falls_when_told"]).env("WAVY_FALL", how).env("WAVY_FALL_REPORT", &report).output().unwrap();
            let text = std::fs::read_to_string(&report).unwrap_or_default();
            let _ = std::fs::remove_file(&report);
            assert_eq!(ran.status.code(), Some(70), "{how}: {}", ran.status);
            text
        };
        for (how, says) in [
            ("memory", vec![CAUSE_MEMORY, "Signal 11", "Tried to write address 0x10\n"]),
            ("nowhere", vec![CAUSE_MEMORY, "Tried to read address 0x20\n"]),
            ("stack", vec![CAUSE_STACK, "deeper", " times more\n"]),
            ("thread", vec![CAUSE_MEMORY, "Tried to write address 0x10\n"]),
            ("together", vec![CAUSE_MEMORY, "Tried to write address 0x10\n"]),
            ("given up", vec!["an error it does not go on from", "Signal 6", "abort"]),
        ] {
            let text = fallen(how);
            let stack = text.split("Call stack, innermost first\n").nth(1).unwrap_or_default();
            assert!(says.iter().all(|s| text.contains(s)), "{how}: {text}");
            assert!(text.contains("\n  info     the last thing said\n") && stack.contains("falls"), "{how}: {text}");
            assert_eq!(text.matches("Please send both files.").count(), 1, "{how}: written once and to its end: {text}");
            assert_eq!(text.lines().next().map(|l| l.get(..39)), Some(Some(&*format!("Wavy-Flo closed unexpectedly at {}", &crate::autosave::clock::now()[..7]))), "{how}");
        }
    }
}
