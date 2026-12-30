//! Where the program lies, what it was started with, and where a person's files go.
//!
//! On a computer that is its file's folder, the command line and what the system says. An
//! Android program is a library in a process of the system's: there is no file to look
//! beside and there are no words. There what has the program's window says all of it, once,
//! before anything else ([`tell`]); and as some things are to be had from Java alone, which
//! only it can speak to, it says also who asks for those.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A request of a page, its body told piece by piece with how much there will be, until
/// that says false: the status and the headers of the answer. (wavy_script's net.rs.)
pub type Exchange = fn(&str, &str, &[(String, String)], &[u8], i32, &mut dyn FnMut(&[u8], Option<u64>) -> bool) -> Result<(i32, Vec<(String, String)>), String>;

pub struct Told {
    /// What came with the program: Scripts, extensions, effects.
    pub folder: PathBuf,
    /// The words it was started with, the program's own name first.
    pub words: Vec<OsString>,
    /// The folder of the person's projects.
    pub documents: PathBuf,
    /// Opens an address, or a file by its name, with the program it belongs to.
    pub opens: fn(&str) -> bool,
    pub exchange: Exchange,
    /// Text of Windows' Japanese code page; None where it is not that.
    pub japanese: fn(&[u8]) -> Option<String>,
}

static TOLD: OnceLock<Told> = OnceLock::new();

pub fn tell(told: Told) {
    let _ = TOLD.set(told);
}

/// What was told; None on a computer, where all of it can be asked for.
pub fn told() -> Option<&'static Told> {
    TOLD.get()
}

/// The folder what came with the program lies in: its own file's. A Mac application has
/// one for it, apart from the program (`Wavy-Flo RS.app/Contents/Resources`).
pub fn folder() -> Option<PathBuf> {
    match TOLD.get() {
        Some(told) => Some(told.folder.clone()),
        None => std::env::current_exe().ok().and_then(|e| of_an_application(&e).or_else(|| e.parent().map(PathBuf::from))),
    }
}

/// Whether that is a folder nobody writes into: a tablet's, a phone's, and a Mac
/// application's. What was signed is another once anything in it is, and an application
/// opened where it was downloaded lies on a disk that cannot be written.
pub fn sealed() -> bool {
    cfg!(any(target_os = "ios", target_os = "android")) || std::env::current_exe().is_ok_and(|e| of_an_application(&e).is_some())
}

/// The folder for what comes with it of the Mac application this file is the program of.
fn of_an_application(file: &Path) -> Option<PathBuf> {
    let within = file.parent().filter(|p| cfg!(target_os = "macos") && p.ends_with("Contents/MacOS"))?;
    Some(within.parent()?.join("Resources")).filter(|r| r.is_dir())
}

/// The words the program was started with, its own name the first of them.
pub fn words() -> std::vec::IntoIter<OsString> {
    match TOLD.get() {
        Some(told) => told.words.clone().into_iter(),
        None => std::env::args_os().collect::<Vec<_>>().into_iter(),
    }
}

/// The same as texts.
pub fn texts() -> Vec<String> {
    words().map(|w| w.to_string_lossy().into_owned()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn on_a_computer_it_is_asked_for() {
        assert!(super::told().is_none());
        assert_eq!(super::words().collect::<Vec<_>>(), std::env::args_os().collect::<Vec<_>>());
        assert_eq!(super::texts().len(), super::words().len());
        assert!(super::folder().is_some_and(|f| f.is_dir()));
        assert_eq!(super::sealed(), cfg!(any(target_os = "ios", target_os = "android")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_application_has_a_folder_for_what_comes_with_it() {
        let app = std::env::temp_dir().join(format!("wavy-place-{}", std::process::id())).join("Wavy-Flo RS.app");
        let (program, parts) = (app.join("Contents/MacOS/Wavy-Flo-RS"), app.join("Contents/Resources"));
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        assert_eq!(super::of_an_application(&program), None, "an application without one");
        std::fs::create_dir_all(&parts).unwrap();
        assert_eq!(super::of_an_application(&program), Some(parts));
        assert_eq!(super::of_an_application(&app.join("Contents/Wavy-Flo-RS")), None, "a program that lies elsewhere");
        let _ = std::fs::remove_dir_all(app.parent().unwrap());
    }
}
