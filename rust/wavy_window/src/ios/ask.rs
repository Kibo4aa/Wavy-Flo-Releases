//! What the system asks the person: a question, a file to open, where one goes to. By
//! the names rfd has for them on a computer, and like there each waits for the answer:
//! the system goes on meanwhile, the program's own picture stands.
//!
//! An iPad's program may read what lies in its own folder, and besides that only what the
//! person hands it in the system's panel: a file, or a folder with all that is in it.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{class, msg_send, sel};

use super::objc::{array, class_of, file_url, new, path_of, said, text, Id, Rect};
use super::{documents, page};

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, once: u8) -> i32;
}
#[link(name = "UniformTypeIdentifiers", kind = "framework")]
extern "C" {}

/// The system goes on until there is an answer.
fn wait<T>(answer: &Rc<RefCell<Option<T>>>) -> T {
    loop {
        if let Some(answer) = answer.borrow_mut().take() {
            return answer;
        }
        // SAFETY: the thread the window is on, which is the only one that asks.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 1) };
    }
}

/// `what` over the window.
fn present(what: &AnyObject) -> bool {
    let Some(mut over) = page() else { return false };
    // SAFETY: documented calls. What is up over the page already, it goes over that.
    unsafe {
        loop {
            let up: Option<Retained<AnyObject>> = msg_send![&*over, presentedViewController];
            match up {
                Some(up) => over = up,
                None => break,
            }
        }
        let () = msg_send![&*over, presentViewController: what, animated: true, completion: std::ptr::null_mut::<AnyObject>()];
    }
    true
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
        asked(&self.title, &self.description, None, buttons).map_or(otherwise, |a| a.0)
    }
}

/// A line of text asked for, which begins as `line`: what it says then, None where the
/// person left all as it is.
pub fn line(title: &str, description: &str, line: &str) -> Option<String> {
    let (yes, typed) = asked(title, description, Some(line), vec![("OK".to_owned(), true), ("Cancel".to_owned(), false)])?;
    yes.then_some(typed)
}

/// The system's question: `buttons`, each with what it means, the last (of several) the
/// one that leaves all as it is; with a line to type into that begins as `line`. The
/// answer and what the line says then; None where nothing could be asked.
fn asked<T: Clone + 'static>(title: &str, description: &str, line: Option<&str>, buttons: Vec<(String, T)>) -> Option<(T, String)> {
    let answer = Rc::new(RefCell::new(None));
    let count = buttons.len();
    // SAFETY: documented calls with texts, and blocks the question keeps for as long as
    // it is up.
    unsafe {
        const ALERT: isize = 1;
        let alert: Retained<AnyObject> = msg_send![class!(UIAlertController), alertControllerWithTitle: &*text(title), message: &*text(description), preferredStyle: ALERT];
        if let Some(line) = line {
            let line = text(line);
            let set = RcBlock::new(move |field: Id| {
                let () = msg_send![field, setText: &*line];
                let () = msg_send![field, setClearButtonMode: 1isize];
            });
            let () = msg_send![&*alert, addTextFieldWithConfigurationHandler: &*set];
        }
        for (k, (says, means)) in buttons.into_iter().enumerate() {
            let (answer, over) = (answer.clone(), Retained::as_ptr(&alert).cast_mut());
            let chosen = RcBlock::new(move |_: Id| {
                let fields: Id = msg_send![over, textFields];
                let field: Id = if fields.is_null() { fields } else { msg_send![fields, firstObject] };
                let typed: Id = if field.is_null() { field } else { msg_send![field, text] };
                *answer.borrow_mut() = Some((means.clone(), said(typed)));
            });
            // (The one that leaves all as it is: UIAlertActionStyleCancel.)
            let style = isize::from(count > 1 && k + 1 == count);
            let action: Retained<AnyObject> = msg_send![class!(UIAlertAction), actionWithTitle: &*text(&says), style: style, handler: &*chosen];
            let () = msg_send![&*alert, addAction: &*action];
        }
        present(&alert).then(|| wait(&answer))
    }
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
        self.pick(false, false)?.into_iter().next()
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.pick(false, true)
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        self.pick(true, false)?.into_iter().next()
    }

    /// Where a new file goes: the program's own folder, which Files shows (On My iPad,
    /// Wavy-Flo), under a name that is asked for. An iPad lets a program write nowhere
    /// else without the person handing the file on (`share`).
    pub fn save_file(self) -> Option<PathBuf> {
        let folder = self.folder.filter(|f| f.starts_with(documents())).unwrap_or_else(documents);
        let begins = Path::new(&self.name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let title = if self.title.is_empty() { "Save" } else { &self.title };
        let (yes, typed) = asked(title, "In Files, under On My iPad > Wavy-Flo", Some(&begins), vec![("Save".into(), true), ("Cancel".into(), false)])?;
        let name: String = typed.trim().chars().map(|c| if matches!(c, '/' | ':' | '\0') { '-' } else { c }).collect();
        if !yes || name.is_empty() {
            return None;
        }
        let mut path = folder.join(name);
        if let (None, Some(kind)) = (path.extension(), self.kinds.first()) {
            path.set_extension(kind);
        }
        Some(path)
    }

    fn pick(self, folder: bool, several: bool) -> Option<Vec<PathBuf>> {
        let answer: Answer = Rc::new(RefCell::new(None));
        // SAFETY: documented calls. The one that hears the answer is held here until it
        // is there: the panel does not hold it.
        unsafe {
            let known = |name: &str| -> Option<Retained<AnyObject>> { msg_send![class!(UTType), typeWithIdentifier: &*text(name)] };
            let mut kinds: Vec<Retained<AnyObject>> = Vec::new();
            if folder {
                kinds.extend(known("public.folder"));
            } else {
                for kind in &self.kinds {
                    let kind: Option<Retained<AnyObject>> = msg_send![class!(UTType), typeWithFilenameExtension: &*text(kind)];
                    kinds.extend(kind);
                }
                if kinds.is_empty() {
                    kinds.extend(known("public.item"));
                }
            }
            let panel: Id = msg_send![class!(UIDocumentPickerViewController), alloc];
            let panel: Id = msg_send![panel, initForOpeningContentTypes: &*array(&kinds), asCopy: false];
            let panel = Retained::from_raw(panel)?;
            let () = msg_send![&*panel, setAllowsMultipleSelection: several];
            let () = msg_send![&*panel, setShouldShowFileExtensions: true];
            if let Some(there) = self.folder.filter(|f| f.is_dir()) {
                let () = msg_send![&*panel, setDirectoryURL: &*file_url(&there)];
            }
            let hears = new(class_of(c"WavyPicked", class!(NSObject), &[c"UIDocumentPickerDelegate"], |class| {
                class.add_method(sel!(documentPicker:didPickDocumentsAtURLs:), picked as extern "C-unwind" fn(_, _, _, _));
                class.add_method(sel!(documentPickerWasCancelled:), left as extern "C-unwind" fn(_, _, _));
            }));
            ANSWERS.with_borrow_mut(|all| all.push((Retained::as_ptr(&hears) as usize, answer.clone())));
            let () = msg_send![&*panel, setDelegate: &*hears];
            let given = if present(&panel) { wait(&answer) } else { Vec::new() };
            ANSWERS.with_borrow_mut(|all| all.retain(|a| a.0 != Retained::as_ptr(&hears) as usize));
            Some(given).filter(|g| !g.is_empty())
        }
    }
}

type Answer = Rc<RefCell<Option<Vec<PathBuf>>>>;

thread_local! {
    /// Who waits for which panel's answer.
    static ANSWERS: RefCell<Vec<(usize, Answer)>> = const { RefCell::new(Vec::new()) };
}

fn answered(who: *const AnyObject, files: Vec<PathBuf>) {
    ANSWERS.with_borrow(|all| {
        if let Some((_, answer)) = all.iter().find(|a| a.0 == who as usize) {
            *answer.borrow_mut() = Some(files);
        }
    });
}

extern "C-unwind" fn picked(who: *mut AnyObject, _: Sel, _: Id, urls: Id) {
    // SAFETY: an array of NSURL.
    let files = unsafe {
        let count: usize = msg_send![urls, count];
        (0..count).filter_map(|k| handed(msg_send![urls, objectAtIndex: k])).collect()
    };
    answered(who, files);
}

extern "C-unwind" fn left(who: *mut AnyObject, _: Sel, _: Id) {
    answered(who, Vec::new());
}

/// What the person handed the program: read, and written, for as long as it runs.
///
/// # Safety
/// `url` is an NSURL.
pub unsafe fn handed(url: Id) -> Option<PathBuf> {
    let _: Bool = msg_send![url, startAccessingSecurityScopedResource];
    path_of(url)
}

/// Files handed on: the system's sheet of all that takes them (Photos, AirDrop, Files,
/// other programs), out of the place `from` in the window, in points.
pub fn share(files: &[PathBuf], from: egui::Rect) {
    let urls: Vec<_> = files.iter().map(|f| file_url(f)).collect();
    // SAFETY: documented calls.
    unsafe {
        let sheet: Id = msg_send![class!(UIActivityViewController), alloc];
        let sheet: Id = msg_send![sheet, initWithActivityItems: &*array(&urls), applicationActivities: std::ptr::null_mut::<AnyObject>()];
        let Some(sheet) = Retained::from_raw(sheet) else { return };
        // On an iPad it hangs at what was touched, and must be told at what.
        let hangs: Option<Retained<AnyObject>> = msg_send![&*sheet, popoverPresentationController];
        if let (Some(hangs), Some(page)) = (hangs, page()) {
            let view: Id = msg_send![&*page, view];
            let () = msg_send![&*hangs, setSourceView: view];
            let () = msg_send![&*hangs, setSourceRect: Rect::of(from)];
        }
        present(&sheet);
    }
}
