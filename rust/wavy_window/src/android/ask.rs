//! What the system asks the person: a question, a file to open, where one goes to. By
//! the names rfd has for them on a computer, and like there each waits for the answer:
//! the window hears the system meanwhile, its own picture stands.
//!
//! The dialogs are Java's and live on the system's thread, the program on one of its own.
//! A program here may read what lies in its own folder, and besides that only what the
//! person hands it in the system's list of files. What is handed so has no name in the
//! file system most of the time: it is copied into the program's folder, `Opened`.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void, CStr};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use super::java::{self, i, l, z, Java, Object, NONE};
use super::{activity, documents, system};

// ---- The system's thread -----------------------------------------------------------

type Work = Box<dyn FnOnce(Java) + Send>;

/// What it has yet to do, and the bell it is woken by (a pipe its loop looks at).
static WORK: Mutex<VecDeque<Work>> = Mutex::new(VecDeque::new());
static BELL: AtomicI32 = AtomicI32::new(-1);

/// On the system's thread: from now on it does what the program gives it (`give`).
pub fn begin() {
    if BELL.load(Ordering::Acquire) >= 0 {
        return;
    }
    let mut ends = [0; 2];
    // SAFETY: a pipe of our own, looked at by the loop of this thread for good.
    unsafe {
        if system::pipe(ends.as_mut_ptr()) == 0 {
            const HEARD_BY_ITSELF: c_int = -2;
            system::ALooper_addFd(system::ALooper_forThread(), ends[0], HEARD_BY_ITSELF, system::TO_BE_READ, Some(rung), NONE);
            BELL.store(ends[1], Ordering::Release);
        }
    }
}

extern "C" fn rung(bell: c_int, _: c_int, _: *mut c_void) -> c_int {
    let mut rings = [0u8; 64];
    // SAFETY: into as much room as said; there is something, or the loop had not called.
    unsafe { system::read(bell, rings.as_mut_ptr().cast(), rings.len()) };
    loop {
        let Some(work) = WORK.lock().ok().and_then(|mut w| w.pop_front()) else { return 1 };
        java::with(work);
    }
}

/// `work` done on the system's thread when it gets to it: what has to do with its views.
pub fn give(work: impl FnOnce(Java) + Send + 'static) {
    if let Ok(mut all) = WORK.lock() {
        all.push_back(Box::new(work));
    }
    // SAFETY: a byte into our own pipe.
    unsafe { system::write(BELL.load(Ordering::Acquire), [1u8].as_ptr().cast(), 1) };
}

/// The same waited for, a moment at the most: that thread may be waiting for this one.
pub fn on_the_systems_thread<R: Send + 'static>(work: impl FnOnce(Java) -> Option<R> + Send + 'static) -> Option<R> {
    let (tell, told) = mpsc::channel();
    give(move |java| {
        let _ = tell.send(work(java));
    });
    told.recv_timeout(Duration::from_secs(2)).ok().flatten()
}

// ---- Answers --------------------------------------------------------------------

/// What came of a question.
enum Answer {
    /// The button (AlertDialog's number for it), and what the line said then.
    Pressed(i32, String),
    /// The files chosen, by the addresses other programs give theirs.
    Chosen(Vec<String>),
    /// They lie here now.
    Here(Vec<PathBuf>),
}

static ANSWERS: Mutex<Vec<(i32, Answer)>> = Mutex::new(Vec::new());
/// The lines typed into, each held (`Java::keep`) until its question is answered.
static LINES: Mutex<Vec<(i32, usize)>> = Mutex::new(Vec::new());

fn number() -> i32 {
    static LAST: AtomicI32 = AtomicI32::new(100);
    LAST.fetch_add(1, Ordering::Relaxed)
}

fn answer(id: i32, answer: Answer) {
    if let Ok(mut all) = ANSWERS.lock() {
        all.push((id, answer));
    }
    super::wake();
}

/// The window hears the system until there is an answer.
fn wait(id: i32) -> Answer {
    loop {
        let there = ANSWERS.lock().ok().and_then(|mut all| all.iter().position(|a| a.0 == id).map(|k| all.swap_remove(k).1));
        if let Some(answer) = there {
            return answer;
        }
        super::turn(Some(Duration::from_millis(200)));
    }
}

/// Java's call when a button of a question is pressed (`Heard.onClick`).
pub extern "C" fn clicked(env: *mut c_void, heard: Object, _: Object, which: i32) {
    pressed(env, heard, which);
}

/// And when it is waved away (`Heard.onCancel`).
pub extern "C" fn cancelled(env: *mut c_void, heard: Object, _: Object) {
    pressed(env, heard, 0);
}

fn pressed(_: *mut c_void, heard: Object, which: i32) {
    java::with(|java| {
        let Some(id) = java.number(heard, c"id") else { return };
        let line = LINES.lock().ok().and_then(|mut all| all.iter().position(|a| a.0 == id).map(|k| all.swap_remove(k).1));
        let typed = line.map(|line| {
            let line = line as Object;
            let typed = java.get(line, c"getText", c"()Landroid/text/Editable;", &[]).map(|t| java.said(t)).unwrap_or_default();
            java.let_go(line);
            typed
        });
        answer(id, Answer::Pressed(which, typed.unwrap_or_default()));
    });
}

/// Java's call when the system's list of files has been left (`Window.onActivityResult`).
pub extern "C" fn chosen(_: *mut c_void, _: Object, id: i32, how: i32, intent: Object) {
    const RESULT_OK: i32 = -1;
    let all = java::with(|java| if how == RESULT_OK { addresses(java, intent) } else { Vec::new() });
    answer(id, Answer::Chosen(all.unwrap_or_default()));
}

/// The addresses of what an intent brings: one, or several of them.
pub fn addresses(java: Java, intent: Object) -> Vec<String> {
    let clip = java.get(intent, c"getClipData", c"()Landroid/content/ClipData;", &[]);
    let several = clip.map(|clip| {
        let count = java.call(clip, c"getItemCount", c"()I", &[]).map_or(0, |n| n.int());
        (0..count)
            .filter_map(|k| java.get(clip, c"getItemAt", c"(I)Landroid/content/ClipData$Item;", &[i(k)]))
            .filter_map(|item| java.get(item, c"getUri", c"()Landroid/net/Uri;", &[]))
            .map(|uri| java.said(uri))
            .collect::<Vec<_>>()
    });
    several.filter(|all| !all.is_empty()).unwrap_or_else(|| java.get(intent, c"getData", c"()Landroid/net/Uri;", &[]).map(|uri| java.said(uri)).into_iter().collect())
}

// ---- Questions ------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageLevel {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MessageButtons {
    #[default]
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
    OkCustom(String),
    OkCancelCustom(String, String),
    YesNoCancelCustom(String, String, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageDialogResult {
    Yes,
    No,
    Ok,
    Cancel,
    Custom(String),
}

#[derive(Clone, Debug, Default)]
pub struct MessageDialog {
    title: String,
    description: String,
    buttons: MessageButtons,
}

impl MessageDialog {
    pub fn new() -> MessageDialog {
        MessageDialog::default()
    }

    pub fn set_level(self, _: MessageLevel) -> Self {
        self
    }

    pub fn set_title(self, title: impl Into<String>) -> Self {
        MessageDialog { title: title.into(), ..self }
    }

    pub fn set_description(self, description: impl Into<String>) -> Self {
        MessageDialog { description: description.into(), ..self }
    }

    pub fn set_buttons(self, buttons: MessageButtons) -> Self {
        MessageDialog { buttons, ..self }
    }

    pub fn show(self) -> MessageDialogResult {
        use MessageDialogResult as R;
        let custom = |t: String| (t.clone(), R::Custom(t));
        let plain = |t: &str, r: R| (t.to_string(), r);
        let buttons = match self.buttons {
            MessageButtons::Ok => vec![plain("OK", R::Ok)],
            MessageButtons::OkCancel => vec![plain("OK", R::Ok), plain("Cancel", R::Cancel)],
            MessageButtons::YesNo => vec![plain("Yes", R::Yes), plain("No", R::No)],
            MessageButtons::YesNoCancel => vec![plain("Yes", R::Yes), plain("No", R::No), plain("Cancel", R::Cancel)],
            MessageButtons::OkCustom(a) => vec![custom(a)],
            MessageButtons::OkCancelCustom(a, b) => vec![custom(a), custom(b)],
            MessageButtons::YesNoCancelCustom(a, b, c) => vec![custom(a), custom(b), custom(c)],
        };
        let otherwise = if buttons.iter().any(|b| b.1 == R::Cancel) { R::Cancel } else { buttons.last().map_or(R::Ok, |b| b.1.clone()) };
        asked(&self.title, &self.description, None, &buttons).map_or(otherwise, |a| a.0)
    }
}

/// A line of text asked for, which begins as `line`: what it says then, None where the
/// person left all as it is.
pub fn line(title: &str, description: &str, line: &str) -> Option<String> {
    let (yes, typed) = asked(title, description, Some(line), &[("OK".to_owned(), true), ("Cancel".to_owned(), false)])?;
    yes.then_some(typed)
}

/// AlertDialog's numbers for its buttons, and what sets each.
const BUTTONS: [(i32, &CStr); 3] = [(-1, c"setPositiveButton"), (-3, c"setNeutralButton"), (-2, c"setNegativeButton")];

/// The system's question: `buttons` (three at the most), each with what it means, the last
/// (of several) the one that leaves all as it is; with a line to type into that begins as
/// `line`. The answer and what the line says then; None where it was waved away.
fn asked<T: Clone>(title: &str, description: &str, line: Option<&str>, buttons: &[(String, T)]) -> Option<(T, String)> {
    let id = number();
    // One is the first of the three places, two the outer ones.
    let places: &[usize] = match buttons.len() {
        0 | 1 => &[0],
        2 => &[0, 2],
        _ => &[0, 1, 2],
    };
    let says: Vec<String> = buttons.iter().map(|b| b.0.clone()).collect();
    let (title, description, line) = (title.to_owned(), description.to_owned(), line.map(str::to_owned));
    give(move |java| {
        if ask(java, id, &title, &description, line.as_deref(), &says, places).is_none() {
            answer(id, Answer::Pressed(0, String::new()));
        }
    });
    let Answer::Pressed(which, typed) = wait(id) else { return None };
    let k = places.iter().position(|&p| BUTTONS[p].0 == which)?;
    Some((buttons.get(k)?.1.clone(), typed))
}

fn ask(java: Java, id: i32, title: &str, description: &str, line: Option<&str>, says: &[String], places: &[usize]) -> Option<()> {
    const BUILT: &CStr = c"(Ljava/lang/CharSequence;)Landroid/app/AlertDialog$Builder;";
    // The system's own dark look, as dark as the program is.
    let look = java.constant(c"android/R$style", c"Theme_DeviceDefault_Dialog_Alert", c"I").map_or(0, |v| v.int());
    let builder = java.new(java.class(c"android/app/AlertDialog$Builder")?, c"(Landroid/content/Context;I)V", &[l(activity()), i(look)])?;
    java.call(builder, c"setTitle", BUILT, &[l(java.text(title))])?;
    if !description.is_empty() {
        java.call(builder, c"setMessage", BUILT, &[l(java.text(description))])?;
    }
    if let Some(line) = line {
        let about = java.get(builder, c"getContext", c"()Landroid/content/Context;", &[])?;
        let field = java.new(java.class(c"android/widget/EditText")?, c"(Landroid/content/Context;)V", &[l(about)])?;
        java.call(field, c"setSingleLine", c"(Z)V", &[z(true)]);
        java.call(field, c"setSelectAllOnFocus", c"(Z)V", &[z(true)]);
        java.call(field, c"setText", c"(Ljava/lang/CharSequence;)V", &[l(java.text(line))]);
        // (As far in as what is written over it: a view by itself takes the whole width.)
        let around = java.new(java.class(c"android/widget/FrameLayout")?, c"(Landroid/content/Context;)V", &[l(about)])?;
        let dense = java.get(about, c"getResources", c"()Landroid/content/res/Resources;", &[]).and_then(|r| java.get(r, c"getDisplayMetrics", c"()Landroid/util/DisplayMetrics;", &[])).and_then(|m| java.real(m, c"density"));
        let side = (20.0 * dense.unwrap_or(2.0)) as i32;
        java.call(around, c"setPadding", c"(IIII)V", &[i(side), i(0), i(side), i(0)]);
        java.call(around, c"addView", c"(Landroid/view/View;)V", &[l(field)])?;
        java.call(builder, c"setView", c"(Landroid/view/View;)Landroid/app/AlertDialog$Builder;", &[l(around)])?;
        LINES.lock().ok()?.push((id, java.keep(field) as usize));
    }
    let heard = heard(java, id)?;
    for (k, says) in says.iter().enumerate().take(places.len()) {
        java.call(builder, BUTTONS[places[k]].1, c"(Ljava/lang/CharSequence;Landroid/content/DialogInterface$OnClickListener;)Landroid/app/AlertDialog$Builder;", &[l(java.text(says)), l(heard)])?;
    }
    java.call(builder, c"setOnCancelListener", c"(Landroid/content/DialogInterface$OnCancelListener;)Landroid/app/AlertDialog$Builder;", &[l(heard)])?;
    java.get(builder, c"show", c"()Landroid/app/AlertDialog;", &[]).map(|_| ())
}

/// One who hears what is asked under `id` (the program's own class, whose calls are here).
pub fn heard(java: Java, id: i32) -> Option<Object> {
    let heard = java.new(java.ours("com.wavyflo.Heard")?, c"()V", &[])?;
    java.set_number(heard, c"id", id);
    Some(heard)
}

/// A line at the bottom of the screen that goes away by itself.
fn whisper(line: String) {
    give(move |java| {
        let shown = java.call_static(c"android/widget/Toast", c"makeText", c"(Landroid/content/Context;Ljava/lang/CharSequence;I)Landroid/widget/Toast;", &[l(activity()), l(java.text(&line)), i(0)]);
        if let Some(shown) = shown {
            java.call(shown.object(), c"show", c"()V", &[]);
        }
    });
}

// ---- Files ----------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct FileDialog {
    title: String,
    kinds: Vec<String>,
    folder: Option<PathBuf>,
    name: String,
}

impl FileDialog {
    pub fn new() -> FileDialog {
        FileDialog::default()
    }

    pub fn set_title(self, title: impl Into<String>) -> Self {
        FileDialog { title: title.into(), ..self }
    }

    pub fn add_filter(mut self, _: impl Into<String>, kinds: &[impl ToString]) -> Self {
        self.kinds.extend(kinds.iter().map(|k| k.to_string()));
        self
    }

    pub fn set_directory(self, folder: impl AsRef<Path>) -> Self {
        FileDialog { folder: Some(folder.as_ref().into()), ..self }
    }

    pub fn set_file_name(self, name: impl Into<String>) -> Self {
        FileDialog { name: name.into(), ..self }
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        self.pick(false)?.into_iter().next()
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.pick(true)
    }

    /// A folder in the program's own, by the name that is asked for; made where there is
    /// none. (One elsewhere could be neither read nor written by its path.)
    pub fn pick_folder(self) -> Option<PathBuf> {
        let folder = self.within(if self.title.is_empty() { "Folder" } else { &self.title }, "Choose")?;
        std::fs::create_dir_all(&folder).ok()?;
        Some(folder)
    }

    /// Where a new file goes: the program's own folder, under a name that is asked for.
    /// It is handed on from there (`share`).
    pub fn save_file(self) -> Option<PathBuf> {
        let mut path = self.within(if self.title.is_empty() { "Save" } else { &self.title }, "Save")?;
        if let (None, Some(kind)) = (path.extension(), self.kinds.first()) {
            path.set_extension(kind);
        }
        Some(path)
    }

    /// A place in the program's own folder, by its name.
    fn within(&self, title: &str, yes: &str) -> Option<PathBuf> {
        let folder = self.folder.clone().filter(|f| f.starts_with(documents())).unwrap_or_else(documents);
        let begins = Path::new(&self.name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (yes, typed) = asked(title, "In Wavy-Flo's own folder", Some(&begins), &[(yes.to_owned(), true), ("Cancel".into(), false)])?;
        let name: String = typed.trim().chars().map(|c| if matches!(c, '/' | ':' | '\0') { '-' } else { c }).collect();
        (yes && !name.is_empty() && name != "." && name != "..").then(|| folder.join(name))
    }

    fn pick(self, several: bool) -> Option<Vec<PathBuf>> {
        let id = number();
        let kinds = self.kinds;
        give(move |java| {
            if list(java, id, &kinds, several).is_none() {
                answer(id, Answer::Chosen(Vec::new()));
            }
        });
        let Answer::Chosen(all) = wait(id) else { return None };
        if all.is_empty() {
            return None;
        }
        // Fetched on a thread of its own: it may come from somewhere far away.
        let id = number();
        let _ = std::thread::Builder::new().name("fetches".into()).spawn(move || answer(id, Answer::Here(all.iter().filter_map(|a| fetch(a)).collect())));
        let Answer::Here(all) = wait(id) else { return None };
        (!all.is_empty()).then_some(all)
    }
}

/// The system's list of files, for those of `kinds`.
fn list(java: Java, id: i32, kinds: &[String], several: bool) -> Option<()> {
    const WITH_TEXT: &CStr = c"(Ljava/lang/String;)Landroid/content/Intent;";
    let intent = java.new(java.class(c"android/content/Intent")?, c"(Ljava/lang/String;)V", &[l(java.text("android.intent.action.OPEN_DOCUMENT"))])?;
    java.call(intent, c"addCategory", WITH_TEXT, &[l(java.text("android.intent.category.OPENABLE"))])?;
    java.call(intent, c"setType", WITH_TEXT, &[l(java.text("*/*"))])?;
    // The system tells files apart by what they hold, not by their names: of a kind it does
    // not know, a project's among them, all have to be shown.
    let map = java.call_static(c"android/webkit/MimeTypeMap", c"getSingleton", c"()Landroid/webkit/MimeTypeMap;", &[])?.object();
    let known: Option<Vec<String>> = kinds
        .iter()
        .map(|kind| java.get(map, c"getMimeTypeFromExtension", c"(Ljava/lang/String;)Ljava/lang/String;", &[l(java.text(&kind.to_lowercase()))]).map(|t| java.said(t)))
        .collect();
    if let Some(known) = known.filter(|k| !k.is_empty()) {
        java.call(intent, c"putExtra", c"(Ljava/lang/String;[Ljava/lang/String;)Landroid/content/Intent;", &[l(java.text("android.intent.extra.MIME_TYPES")), l(java.texts(&known)?)])?;
    }
    java.call(intent, c"putExtra", c"(Ljava/lang/String;Z)Landroid/content/Intent;", &[l(java.text("android.intent.extra.ALLOW_MULTIPLE")), z(several)])?;
    java.call(activity(), c"startActivityForResult", c"(Landroid/content/Intent;I)V", &[l(intent), i(id)]).map(|_| ())
}

/// What lies at an address somebody gave, as a file the program can open again: where it
/// lies, if it may be read there, else a copy of it in the program's folder.
pub fn fetch(address: &str) -> Option<PathBuf> {
    let (file, name) = java::with(|java| {
        let uri = java.call_static(c"android/net/Uri", c"parse", c"(Ljava/lang/String;)Landroid/net/Uri;", &[l(java.text(address))])?.object();
        if let Some(path) = address.strip_prefix("file://") {
            let path = java.get(uri, c"getPath", c"()Ljava/lang/String;", &[]).map_or_else(|| path.to_owned(), |p| java.said(p));
            return Some((std::fs::File::open(&path).ok()?, path));
        }
        let all = java.get(activity(), c"getContentResolver", c"()Landroid/content/ContentResolver;", &[])?;
        let opened = java.get(all, c"openFileDescriptor", c"(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;", &[l(uri), l(java.text("r"))])?;
        let number = java.call(opened, c"detachFd", c"()I", &[])?.int();
        // SAFETY: a file that was opened for us and is ours from here on.
        let file = unsafe { std::fs::File::from_raw_fd(number) };
        Some((file, named(java, all, uri).unwrap_or_else(|| "Opened".into())))
    })??;
    // The same one by its own name.
    use std::os::fd::AsRawFd;
    let there = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok().filter(|p| p.is_absolute() && std::fs::File::open(p).is_ok());
    if let Some(there) = there {
        return Some(there);
    }
    let name = Path::new(&name).file_name()?.to_string_lossy().into_owned();
    whisper(format!("Copying {name}\u{2026}"));
    copied(file, &documents().join("Opened"), &name)
}

/// What the program that has it calls it.
fn named(java: Java, all: Object, uri: Object) -> Option<String> {
    const ASK: &CStr = c"(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;";
    let which = java.texts(&["_display_name".into()])?;
    let rows = java.get(all, c"query", ASK, &[l(uri), l(which), l(NONE), l(NONE), l(NONE)])?;
    let name = java.call(rows, c"moveToFirst", c"()Z", &[]).filter(|yes| yes.yes()).and_then(|_| java.get(rows, c"getString", c"(I)Ljava/lang/String;", &[i(0)])).map(|n| java.said(n));
    java.call(rows, c"close", c"()V", &[]);
    name.filter(|n| !n.is_empty())
}

/// `from` as a file in `folder` under `name`: the one that is there if it is the same,
/// else beside it under a number.
fn copied(mut from: std::fs::File, folder: &Path, name: &str) -> Option<PathBuf> {
    std::fs::create_dir_all(folder).ok()?;
    let part = folder.join(format!(".{name}.part"));
    let mut into = std::fs::File::create(&part).ok()?;
    let mut some = vec![0u8; 1 << 20];
    loop {
        match from.read(&mut some).ok()? {
            0 => break,
            n => into.write_all(&some[..n]).ok()?,
        }
    }
    into.sync_all().ok()?;
    drop(into);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem.to_owned(), format!(".{ending}")),
        _ => (name.to_owned(), String::new()),
    };
    for n in 1..1000 {
        let there = folder.join(if n == 1 { name.to_owned() } else { format!("{stem} {n}{ending}") });
        if !there.exists() {
            std::fs::rename(&part, &there).ok()?;
            return Some(there);
        }
        if same(&part, &there) {
            let _ = std::fs::remove_file(&part);
            return Some(there);
        }
    }
    None
}

fn same(a: &Path, b: &Path) -> bool {
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    if a.metadata().map(|m| m.len()).ok() != b.metadata().map(|m| m.len()).ok() {
        return false;
    }
    let (mut some, mut other) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let Ok(n) = a.read(&mut some) else { return false };
        if n == 0 {
            return true;
        }
        if b.read_exact(&mut other[..n]).is_err() || some[..n] != other[..n] {
            return false;
        }
    }
}

// ---- Handed on --------------------------------------------------------------------

/// Files handed on: each put among the person's own movies or pictures, where the Gallery
/// shows it, and offered from there to whatever takes it.
pub fn share(files: &[PathBuf], _: egui::Rect) {
    let files = files.to_vec();
    let _ = std::thread::Builder::new().name("hands on".into()).spawn(move || {
        let all: Vec<(String, &'static str)> = files.iter().filter_map(|f| into_the_gallery(f)).collect();
        if all.is_empty() {
            whisper("It could not be handed on.".into());
            return;
        }
        give(move |java| {
            offer(java, &all);
        });
    });
}

/// What a file is by its ending: its kind, where the system lists such ones and the
/// folder they lie in.
fn kind(file: &Path) -> (&'static str, &'static CStr, &'static str) {
    const MOVIES: &CStr = c"android/provider/MediaStore$Video$Media";
    const PICTURES: &CStr = c"android/provider/MediaStore$Images$Media";
    const SOUNDS: &CStr = c"android/provider/MediaStore$Audio$Media";
    let ending = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ending.as_str() {
        "mp4" | "m4v" => ("video/mp4", MOVIES, "Movies/Wavy-Flo"),
        "mov" => ("video/quicktime", MOVIES, "Movies/Wavy-Flo"),
        "webm" => ("video/webm", MOVIES, "Movies/Wavy-Flo"),
        "mkv" => ("video/x-matroska", MOVIES, "Movies/Wavy-Flo"),
        "png" => ("image/png", PICTURES, "Pictures/Wavy-Flo"),
        "jpg" | "jpeg" => ("image/jpeg", PICTURES, "Pictures/Wavy-Flo"),
        "gif" => ("image/gif", PICTURES, "Pictures/Wavy-Flo"),
        "webp" => ("image/webp", PICTURES, "Pictures/Wavy-Flo"),
        "wav" => ("audio/x-wav", SOUNDS, "Music/Wavy-Flo"),
        "m4a" => ("audio/mp4", SOUNDS, "Music/Wavy-Flo"),
        _ => ("application/octet-stream", c"android/provider/MediaStore$Downloads", "Download/Wavy-Flo"),
    }
}

/// A copy of `file` where the Gallery looks: its address there and its kind.
pub fn into_the_gallery(file: &Path) -> Option<(String, &'static str)> {
    let (kind, list, folder) = kind(file);
    let name = file.file_name()?.to_string_lossy().into_owned();
    let mut from = std::fs::File::open(file).ok()?;
    let (address, mut into) = java::with(|java| {
        let what = java.new(java.class(c"android/content/ContentValues")?, c"()V", &[])?;
        for (key, value) in [("_display_name", name.as_str()), ("mime_type", kind), ("relative_path", folder)] {
            java.call(what, c"put", c"(Ljava/lang/String;Ljava/lang/String;)V", &[l(java.text(key)), l(java.text(value))])?;
        }
        let list = java.constant(list, c"EXTERNAL_CONTENT_URI", c"Landroid/net/Uri;")?.object();
        let all = java.get(activity(), c"getContentResolver", c"()Landroid/content/ContentResolver;", &[])?;
        let uri = java.get(all, c"insert", c"(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;", &[l(list), l(what)])?;
        let opened = java.get(all, c"openFileDescriptor", c"(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;", &[l(uri), l(java.text("w"))])?;
        let number = java.call(opened, c"detachFd", c"()I", &[])?.int();
        // SAFETY: opened for us, and ours from here on.
        Some((java.said(uri), unsafe { std::fs::File::from_raw_fd(number) }))
    })??;
    std::io::copy(&mut from, &mut into).ok()?;
    Some((address, kind))
}

/// The system's sheet of all that takes them.
pub fn offer(java: Java, all: &[(String, &'static str)]) -> Option<()> {
    let intent = java.new(java.class(c"android/content/Intent")?, c"(Ljava/lang/String;)V", &[l(java.text("android.intent.action.SEND"))])?;
    let (address, kind) = all.first()?;
    let uri = java.call_static(c"android/net/Uri", c"parse", c"(Ljava/lang/String;)Landroid/net/Uri;", &[l(java.text(address))])?;
    java.call(intent, c"setType", c"(Ljava/lang/String;)Landroid/content/Intent;", &[l(java.text(kind))])?;
    java.call(intent, c"putExtra", c"(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;", &[l(java.text("android.intent.extra.STREAM")), uri])?;
    // As one cut out and carried over, too: only then may the sheet itself look at it, and
    // show its name and a small picture of it.
    let carried = java.call_static(c"android/content/ClipData", c"newRawUri", c"(Ljava/lang/CharSequence;Landroid/net/Uri;)Landroid/content/ClipData;", &[l(java.text("")), uri])?;
    java.call(intent, c"setClipData", c"(Landroid/content/ClipData;)V", &[carried])?;
    const MAY_BE_READ: i32 = 1;
    java.call(intent, c"addFlags", c"(I)Landroid/content/Intent;", &[i(MAY_BE_READ)])?;
    let sheet = java.call_static(c"android/content/Intent", c"createChooser", c"(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;", &[l(intent), l(NONE)])?;
    // To everyone but ourselves, who take such files too.
    let own = java.get(activity(), c"getComponentName", c"()Landroid/content/ComponentName;", &[])?;
    let but = java.array(java.class(c"android/content/ComponentName")?, [own].into_iter())?;
    java.call(sheet.object(), c"putExtra", c"(Ljava/lang/String;[Landroid/os/Parcelable;)Landroid/content/Intent;", &[l(java.text("android.intent.extra.EXCLUDE_COMPONENTS")), l(but)])?;
    java.call(activity(), c"startActivity", c"(Landroid/content/Intent;)V", &[sheet]).map(|_| ())
}
