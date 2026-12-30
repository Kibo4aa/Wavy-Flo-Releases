//! Autosave (main.cpp's startAutosave, autosaveTick, offerRecovery): a copy
//! of unsaved work kept apart from the project, never written over it, and
//! offered back after the program closed without saving -- a crash, a power
//! cut, a process killed. The copy is taken in an instant (a Main shares its
//! layers) and written on a thread of its own. Each session holds a lock
//! file of its own while it runs (opened sharing nothing, so no other
//! program can take it away); a copy whose lock can be taken away was left
//! by a session that is gone.
//!
//! The Rust program keeps its copies in a folder of its own beside the Qt
//! program's (Autosave-RS), so neither offers the other's.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use wavy_core::project::{self, write_object_text, Json, Object, Scene};

use crate::app::State;

pub struct Autosave {
    folder: PathBuf,
    session: String,
    _lock: Option<File>,
    pub minutes: u32,
    last: Instant,
    writing: Arc<Mutex<bool>>,
    last_written: Arc<Mutex<Option<Vec<u8>>>>,
}

/// Where the copies are kept.
pub fn folder() -> PathBuf {
    wavy_script::places::local().join("Autosave-RS")
}

/// A session's lock, held while the program runs and let go of when it ends,
/// however it ends: Windows gives the file to nobody else meanwhile, elsewhere
/// it is held against whoever asks (`released`).
fn lock_file(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut file = options.open(path).ok()?;
    #[cfg(not(windows))]
    file.try_lock().ok()?;
    let _ = std::io::Write::write_all(&mut file, format!("{}\n", std::process::id()).as_bytes());
    Some(file)
}

/// A lock whose session is gone, taken away. One a living program holds stays.
fn released(lock: &Path) -> bool {
    #[cfg(not(windows))]
    if File::open(lock).is_ok_and(|file| file.try_lock().is_err()) {
        return false;
    }
    std::fs::remove_file(lock).is_ok()
}

impl Autosave {
    pub fn start() -> Autosave {
        let folder = folder();
        let _ = std::fs::create_dir_all(&folder);
        let session = project::new_id().to_string();
        let lock = lock_file(&folder.join(format!("{session}.lock")));
        Autosave {
            folder,
            session,
            _lock: lock,
            // As chosen in File > Autosave; 0 is off.
            minutes: wavy_script::settings::app_int("autosave", "minutes").map_or(2, |m| m.clamp(0, 120) as u32),
            last: Instant::now(),
            writing: Arc::new(Mutex::new(false)),
            last_written: Arc::new(Mutex::new(None)),
        }
    }

    /// Every few minutes, while the work is unsaved and nothing is moving:
    /// the Main written on a thread of its own, with a note of what it is.
    pub fn tick(&mut self, scene: &Scene, original: Option<&Path>, dirty: bool, busy: bool) {
        if self.minutes == 0 || !dirty || busy || self.last.elapsed() < Duration::from_secs(u64::from(self.minutes) * 60) {
            return;
        }
        let _ = self.write(scene, original);
    }

    /// Now, and waited for: the system may end the program at once.
    #[cfg(any(target_os = "ios", target_os = "android", test))]
    pub fn now(&mut self, scene: &Scene, original: Option<&Path>) {
        // (One being written is of what was there a moment ago.)
        for _ in 0..200 {
            if let Some(writes) = self.write(scene, original) {
                let _ = writes.join();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// None while the last one is still being written.
    fn write(&mut self, scene: &Scene, original: Option<&Path>) -> Option<std::thread::JoinHandle<()>> {
        if *self.writing.lock().unwrap_or_else(|e| e.into_inner()) {
            return None;
        }
        self.last = Instant::now();
        *self.writing.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let snapshot = scene.clone();
        let (folder, session) = (self.folder.clone(), self.session.clone());
        let original = original.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let (writing, last_written) = (self.writing.clone(), self.last_written.clone());
        Some(std::thread::spawn(move || {
            let bytes = project::write_project(&snapshot, true);
            let same = last_written.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(&bytes[..]);
            if !same {
                let copy = folder.join(format!("{session}.wavyflo"));
                let partial = folder.join(format!("{session}.wavyflo.saving"));
                if std::fs::write(&partial, &bytes).and_then(|_| std::fs::rename(&partial, &copy)).is_ok() {
                    let name = Path::new(&original).file_stem().map_or_else(|| "Untitled".to_string(), |n| n.to_string_lossy().into_owned());
                    let _ = std::fs::write(folder.join(format!("{session}.json")), note_text(&original, &name, snapshot.layers.len(), bytes.len(), &clock::now()));
                    *last_written.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
                }
            }
            *writing.lock().unwrap_or_else(|e| e.into_inner()) = false;
        }))
    }

    /// A copy restored is this session's own from now on, so the work is on
    /// disk under a living session at once rather than after the next save.
    pub fn take_over(&mut self, copy: &Path) {
        let mine = self.folder.join(format!("{}.wavyflo", self.session));
        let note = self.folder.join(format!("{}.json", self.session));
        let _ = std::fs::remove_file(&mine);
        let _ = std::fs::remove_file(&note);
        let _ = std::fs::rename(copy, mine);
        let _ = std::fs::rename(copy.with_extension("json"), note);
        *self.last_written.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.last = Instant::now();
    }

    /// The work saved or let go on purpose: its copy is not needed.
    pub fn forget(&mut self) {
        let _ = std::fs::remove_file(self.folder.join(format!("{}.wavyflo", self.session)));
        let _ = std::fs::remove_file(self.folder.join(format!("{}.json", self.session)));
        *self.last_written.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.last = Instant::now();
    }
}

impl Drop for Autosave {
    fn drop(&mut self) {
        self._lock = None;
        let _ = std::fs::remove_file(self.folder.join(format!("{}.lock", self.session)));
    }
}

/// The note beside a copy: what it is a copy of, and when it was made.
fn note_text(original: &str, name: &str, layers: usize, bytes: usize, saved_at: &str) -> Vec<u8> {
    let mut note = Object::new();
    note.insert("original", Json::String(original.into()));
    note.insert("name", Json::String(name.into()));
    note.insert("layers", Json::Integer(layers as i64));
    note.insert("bytes", Json::Integer(bytes as i64));
    note.insert("savedAt", Json::String(saved_at.into()));
    let mut text = Vec::new();
    write_object_text(&note, true, &mut text);
    text.push(b'\n');
    text
}

/// A copy left by a session that is gone, as its note says it.
pub struct Candidate {
    pub copy: PathBuf,
    pub name: String,
    /// The project it was a copy of ("" when it had never been saved).
    pub original: String,
    pub layers: i64,
    /// When it was written, as the system writes a time short.
    pub when: String,
    saved_at: String,
}

impl Candidate {
    fn read(copy: PathBuf) -> Candidate {
        let note = std::fs::read(copy.with_extension("json")).unwrap_or_default();
        let doc = wavy_core::json::parse(&note);
        let note = Json::read(&doc, doc.root()).as_object().cloned().unwrap_or_default();
        let saved_at = note.text("savedAt").to_string();
        let name = note.text("name").to_string();
        Candidate {
            copy,
            name: if name.is_empty() { "Untitled".to_string() } else { name },
            original: wavy_script::places::found_again(note.text("original").to_string()),
            layers: note.double_or("layers", 0.0) as i64,
            when: clock::short(&saved_at).unwrap_or_else(|| "an unknown time".to_string()),
            saved_at,
        }
    }
}

/// Copies left by sessions that are gone, the newest first. A lock left by a
/// session that closed before its first copy is cleared on the way.
pub fn left_behind() -> Vec<Candidate> {
    #[allow(unused_mut)]
    let mut found = left_behind_in(&folder(), released);
    // A Mac's copies lay in the folder for passing things before, their locks
    // held by nobody: there a session is gone when its program is.
    #[cfg(target_os = "macos")]
    if std::env::var_os("WAVY_FLO_HOME").is_none() {
        let before = std::env::temp_dir().join("Wavy-Flo").join("Wavy-Flo").join("Autosave-RS");
        found.extend(left_behind_in(&before, |lock| {
            let by = std::fs::read_to_string(lock).ok().and_then(|t| t.trim().parse().ok());
            !by.is_some_and(crate::prerender::running) && std::fs::remove_file(lock).is_ok()
        }));
    }
    found
}

fn left_behind_in(folder: &Path, released: impl Fn(&Path) -> bool) -> Vec<Candidate> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let Some(session) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
        match path.extension().and_then(|e| e.to_str()) {
            Some("wavyflo") => {
                let lock = folder.join(format!("{session}.lock"));
                if !lock.exists() || released(&lock) {
                    found.push(Candidate::read(path));
                }
            }
            Some("lock") if !folder.join(format!("{session}.json")).exists() => {
                released(&path);
            }
            _ => {}
        }
    }
    found.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    found
}

/// The work offered back (offerRecovery), one copy at a time.
pub struct Recovery {
    waiting: VecDeque<Candidate>,
    /// A copy that would not read: why, and where it is left.
    unread: Option<(String, PathBuf)>,
}

impl Recovery {
    /// What there is to offer, if anything.
    pub fn find() -> Option<Recovery> {
        let found = left_behind();
        (!found.is_empty()).then(|| Recovery { waiting: found.into(), unread: None })
    }
}

/// The system's own question, on a tablet and a phone: its buttons are made for a finger.
/// (Once the first page is there to be asked over.)
#[cfg(any(target_os = "ios", target_os = "android"))]
fn question(ctx: &egui::Context, paragraphs: &[&str], buttons: &[&str]) -> Option<usize> {
    if ctx.cumulative_pass_nr() < 20 {
        ctx.request_repaint();
        return None;
    }
    let name = |k: usize| buttons[k].to_owned();
    let named = match buttons.len() {
        1 => rfd::MessageButtons::OkCustom(name(0)),
        2 => rfd::MessageButtons::OkCancelCustom(name(0), name(1)),
        _ => rfd::MessageButtons::YesNoCancelCustom(name(0), name(1), name(2)),
    };
    let said = rfd::MessageDialog::new().set_title("Recover unsaved work").set_description(paragraphs.join("\n\n")).set_buttons(named).show();
    // (Waved away it is the last of them.)
    let which = if let rfd::MessageDialogResult::Custom(name) = said { buttons.iter().position(|b| *b == name) } else { None };
    Some(which.unwrap_or(buttons.len() - 1))
}

/// A question in the program's own look: the answer is the button pressed,
/// Enter the first and Esc the last.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn question(ctx: &egui::Context, paragraphs: &[&str], buttons: &[&str]) -> Option<usize> {
    let shown = egui::Modal::new(egui::Id::unique("recover unsaved work")).show(ctx, |ui| {
        ui.set_width(520.0_f32.min(ctx.content_rect().width() - 40.0));
        ui.label(egui::RichText::new("Recover unsaved work").size(14.0).strong());
        ui.add_space(6.0);
        for paragraph in paragraphs {
            ui.label(*paragraph);
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
        let mut picked = None;
        ui.horizontal(|ui| {
            for (k, button) in buttons.iter().enumerate() {
                if ui.button(*button).clicked() {
                    picked = Some(k);
                }
            }
        });
        if picked.is_none() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            picked = Some(0);
        }
        // A click beside the box answers nothing: only a button or a key does.
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            picked = Some(buttons.len() - 1);
        }
        picked
    });
    shown.inner
}

/// The box, while something waits to be offered. Restoring takes the copy
/// over as this session's own; any others stay for the next start.
pub fn show_recovery(ctx: &egui::Context, s: &mut State) {
    let Some(mut recovery) = s.recovery.take() else { return };
    if let Some((error, copy)) = &recovery.unread {
        let text = format!("The copy could not be read: {error}\n\nIt is left where it is:\n{}", copy.display());
        if question(ctx, &[&text], &["OK"]).is_some() {
            recovery.unread = None;
        }
    } else if let Some(c) = recovery.waiting.front() {
        let closed = format!("Wavy-Flo closed before \"{}\" was saved.", c.name);
        let kept = format!("A copy of it was kept at {}, with {} layers.\n\nRestore it now? Nothing is written over your project until you save.", c.when, c.layers);
        match question(ctx, &[&closed, &kept], &["Restore", "Discard", "Later"]) {
            Some(0) => {
                if let Some(c) = recovery.waiting.pop_front() {
                    match restore(s, &c) {
                        Ok(()) => return,
                        Err(error) => recovery.unread = Some((error, c.copy)),
                    }
                }
            }
            Some(1) => {
                if let Some(c) = recovery.waiting.pop_front() {
                    discard(&c.copy);
                }
            }
            Some(2) => {
                recovery.waiting.pop_front();
            }
            _ => {}
        }
    }
    if recovery.unread.is_some() || !recovery.waiting.is_empty() {
        s.recovery = Some(recovery);
    }
}

fn restore(s: &mut State, c: &Candidate) -> Result<(), String> {
    let bytes = std::fs::read(&c.copy).map_err(|e| e.to_string())?;
    let scene = project::read_project(&bytes).map_err(|e| e.to_string())?;
    s.adopt(scene, (!c.original.is_empty()).then(|| PathBuf::from(&c.original)));
    s.dirty = true; // restored, not saved
    if let Some(autosave) = s.autosave.as_mut() {
        autosave.take_over(&c.copy);
    }
    s.status = format!("Restored \"{}\" from {}. Save to keep it.", c.name, c.when);
    Ok(())
}

/// The computer's clock: when a copy is written, and how that is shown.
pub mod clock {
    /// Now, local, as ISO 8601 writes it.
    #[cfg(windows)]
    pub fn now() -> String {
        // SAFETY: fills a value.
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }

    /// Year, month and day, so many days after the first of January 1970
    /// (Howard Hinnant's civil from days).
    pub fn date(days: i64) -> (i64, i64, i64) {
        // By years that begin in March: the day some do not have is their last.
        let days = days + 719_468;
        let (times, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        (times * 400 + year + i64::from(month >= 10), if month < 10 { month + 3 } else { month - 9 }, day - (153 * month + 2) / 5 + 1)
    }

    #[cfg(not(windows))]
    pub fn now() -> String {
        written(c"%Y-%m-%dT%H:%M:%S")
    }

    /// The time here, written as `strftime` is told to.
    #[cfg(not(windows))]
    pub fn written(how: &std::ffi::CStr) -> String {
        written_of(std::time::SystemTime::now(), how)
    }

    /// The same of another time.
    #[cfg(not(windows))]
    pub fn written_of(when: std::time::SystemTime, how: &std::ffi::CStr) -> String {
        use std::ffi::{c_char, c_int, c_long};
        /// `struct tm`, of a Mac's library, of Android's and of glibc.
        #[repr(C)]
        struct Parts {
            _numbers: [c_int; 9],
            _east: c_long,
            _zone: *const c_char,
        }
        extern "C" {
            fn localtime_r(seconds: *const i64, into: *mut Parts) -> *mut Parts;
            fn strftime(into: *mut c_char, size: usize, how: *const c_char, time: *const Parts) -> usize;
        }
        let seconds = when.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut parts = Parts { _numbers: [0; 9], _east: 0, _zone: std::ptr::null() };
        let mut text = [0u8; 128];
        // SAFETY: numbers and places of the sizes the library's functions are declared with.
        let n = unsafe {
            if localtime_r(&seconds, &mut parts).is_null() {
                return String::new();
            }
            strftime(text.as_mut_ptr().cast(), text.len(), how.as_ptr(), &parts)
        };
        String::from_utf8_lossy(&text[..n]).into_owned()
    }

    /// A time written by `now`, as the system writes a short one (Qt's
    /// QLocale::ShortFormat).
    #[cfg(windows)]
    pub fn short(iso: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS};
        let parts: Vec<u16> = iso.split(['-', 'T', ':']).filter_map(|p| p.parse().ok()).collect();
        let [year, month, day, hour, minute, second] = parts[..] else { return None };
        let t = SYSTEMTIME { wYear: year, wMonth: month, wDay: day, wHour: hour, wMinute: minute, wSecond: second, ..Default::default() };
        let mut date = [0u16; 80];
        let mut time = [0u16; 80];
        // SAFETY: each writes into its buffer, the length passed with it.
        let (d, m) = unsafe {
            (
                GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&t), PCWSTR::null(), Some(&mut date), PCWSTR::null()),
                GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&t), PCWSTR::null(), Some(&mut time)),
            )
        };
        if d <= 0 || m <= 0 {
            return None;
        }
        Some(format!("{} {}", String::from_utf16_lossy(&date[..d as usize - 1]), String::from_utf16_lossy(&time[..m as usize - 1])))
    }

    #[cfg(not(windows))]
    pub fn short(iso: &str) -> Option<String> {
        // To the minute: "2026-12-26 01:05".
        (!iso.is_empty()).then(|| iso.get(..16).unwrap_or(iso).replace('T', " "))
    }
}

/// A copy offered back and not wanted: gone.
pub fn discard(copy: &Path) {
    let _ = std::fs::remove_file(copy);
    let _ = std::fs::remove_file(copy.with_extension("json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Copies of gone sessions are offered newest first with what their notes
    /// say; a living session's stays its own, and a lock alone is cleared.
    #[test]
    fn copies_left_behind_are_found_newest_first() {
        let folder = std::env::temp_dir().join(format!("wavy-recovery-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let put = |session: &str, name: &str, saved: &str| {
            std::fs::write(folder.join(format!("{session}.wavyflo")), project::write_project(&Scene::default(), true)).unwrap();
            std::fs::write(folder.join(format!("{session}.json")), note_text(&format!("C:\\work\\{name}.wavyflo"), name, 3, 10, saved)).unwrap();
        };
        put("a", "Old \u{2728}\u{fe0f}", "2026-01-02T03:04:05");
        put("b", "New", "2026-11-12T13:14:15");
        put("c", "Living", "2026-12-12T13:14:15");
        let held = lock_file(&folder.join("c.lock"));
        std::fs::write(folder.join("d.lock"), "1\n").unwrap();
        let found = left_behind_in(&folder, released);
        assert_eq!(found.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["New", "Old \u{2728}\u{fe0f}"]);
        let new = found.iter().find(|c| c.name == "New").unwrap();
        assert_eq!((new.layers, new.original.as_str()), (3, "C:\\work\\New.wavyflo"));
        assert!(new.when.contains("2026") || new.when.contains("26"), "{}", new.when);
        assert!(!folder.join("d.lock").exists(), "a lock with nothing to offer is cleared");
        assert!(folder.join("c.lock").exists(), "a living session keeps its lock");
        assert!(project::read_project(&std::fs::read(&new.copy).unwrap()).is_ok());
        // Gone, however it went: its copy is offered from then on.
        drop(held);
        assert!(left_behind_in(&folder, released).iter().any(|c| c.name == "Living"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The program left for another one, what is not saved is on disk at once, however short
    /// a while ago the last copy was; and that is what is offered back.
    #[test]
    fn work_is_kept_the_moment_it_is_left() {
        let folder = std::env::temp_dir().join(format!("wavy-left-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut kept = Autosave { folder: folder.clone(), session: "s".into(), _lock: lock_file(&folder.join("s.lock")), minutes: 2, last: Instant::now(), writing: Default::default(), last_written: Default::default() };
        let mut scene = Scene { fps: 48, ..Default::default() };
        kept.tick(&scene, None, true, false);
        assert!(!folder.join("s.wavyflo").exists(), "two minutes are not over");
        let read = || project::read_project(&std::fs::read(folder.join("s.wavyflo")).unwrap()).unwrap().fps;
        kept.now(&scene, Some(Path::new("Film.wavyflo")));
        assert_eq!(read(), 48);
        scene.fps = 50;
        kept.now(&scene, Some(Path::new("Film.wavyflo")));
        assert_eq!(read(), 50, "and once more a moment later");
        assert!(left_behind_in(&folder, released).is_empty(), "the program is still there");
        kept._lock = None;
        assert_eq!(left_behind_in(&folder, released).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Film"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The time here, as a note keeps it and as it is shown.
    #[test]
    fn the_clock_writes_a_time() {
        let now = clock::now();
        let numbers: Vec<u32> = now.split(['-', 'T', ':']).map(|p| p.parse().expect("a number")).collect();
        assert!(matches!(numbers[..], [year, 1..=12, 1..=31, 0..=23, 0..=59, 0..=60] if year >= 2026), "{now}");
        assert!(clock::short(&now).is_some_and(|t| !t.is_empty()));
    }
}
