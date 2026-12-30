//! Where things lie that are the person's, or the program's own: the folders
//! each system has for them. On Windows where the C++ kept them; on a Mac in
//! the person's Library, which a restart leaves alone. (Until 26 December 2026
//! a Mac's lay in the folder for passing things, which the system clears as it
//! sees fit.)

use std::path::{Path, PathBuf};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::process::Command;
#[cfg(not(windows))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(windows))]
static BEGUN: AtomicBool = AtomicBool::new(false);

/// Said first thing by the program itself. Until it is, as in every test,
/// nothing that is the person's is read or changed: what is kept is kept in
/// memory, or in the folder for passing things. (On Windows it always was the
/// person's own.)
pub fn begin() {
    #[cfg(not(windows))]
    BEGUN.store(true, Ordering::Relaxed);
}

#[cfg(not(windows))]
pub(crate) fn begun() -> bool {
    BEGUN.load(Ordering::Relaxed)
}

/// The person's folder.
pub fn home() -> PathBuf {
    let named = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    named.filter(|h| !h.is_empty()).map_or_else(std::env::temp_dir, PathBuf::from)
}

/// What the program keeps for the person: settings, lists, what it was told
/// to remember (QStandardPaths' AppDataLocation).
pub fn kept() -> PathBuf {
    #[cfg(windows)]
    {
        named("APPDATA")
    }
    #[cfg(not(windows))]
    {
        own("Library/Application Support", ".local/share", "")
    }
}

/// What it keeps on this computer alone: the copies of unsaved work.
pub fn local() -> PathBuf {
    #[cfg(windows)]
    {
        named("LOCALAPPDATA")
    }
    #[cfg(not(windows))]
    {
        kept()
    }
}

/// The folder every program keeps the person's things in, this one's among
/// them (After Effects' Folder.userData).
pub fn user_data() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default()
    } else {
        home().join(if cfg!(target_vendor = "apple") { "Library/Application Support" } else { ".local/share" })
    }
}

/// What can be made again at any time.
pub fn cache() -> PathBuf {
    #[cfg(windows)]
    {
        named("LOCALAPPDATA").join("cache")
    }
    #[cfg(not(windows))]
    {
        own("Library/Caches", ".cache", "cache")
    }
}

#[cfg(windows)]
fn named(variable: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Wavy-Flo").join("Wavy-Flo")
}

/// The program's folder in one of a Mac's, or of another system's of that
/// kind. `WAVY_FLO_HOME` names one in place of them all, `apart` within it:
/// what is tried out there leaves the person's own alone (tools/uji-preview).
#[cfg(not(windows))]
fn own(mac: &str, other: &str, apart: &str) -> PathBuf {
    if let Some(given) = std::env::var_os("WAVY_FLO_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(given).join(apart);
    }
    if !begun() {
        return std::env::temp_dir().join("Wavy-Flo").join("Wavy-Flo").join(apart);
    }
    home().join(if cfg!(target_vendor = "apple") { mac } else { other }).join("Wavy-Flo")
}

/// `text` where it names a file in the program's own folder by what that was called
/// before: as it is called now, if the file is there. An iPad gives the folder another name
/// each time the program is put on it anew (`.../Containers/Data/Application/<a number>/`),
/// with a free Apple account once a week.
pub fn found_again(text: String) -> String {
    called_now(&text).filter(|now| Path::new(now).exists()).unwrap_or(text)
}

/// The same without a look at whether it is there; None where it names nothing in such a
/// folder, or by the name it has.
pub fn called_now(text: &str) -> Option<String> {
    renamed(text, &home().to_string_lossy())
}

fn renamed(text: &str, home: &str) -> Option<String> {
    const WITHIN: &str = "/Containers/Data/Application/";
    let number = |path: &str| {
        let from = path.find(WITHIN)? + WITHIN.len();
        Some(from..path[from..].find('/').map_or(path.len(), |n| from + n))
    };
    let (was, is) = (number(text)?, &home[number(home)?]);
    (text[was.clone()] != *is).then(|| format!("{}{is}{}", &text[..was.start], &text[was.end..]))
}

// ---- Shown by the system -------------------------------------------------

/// An address opened by the program it belongs to; a folder, or a file where it lies, in
/// Files: an iPad's program opens nothing of another's itself. From the program's own
/// thread, which alone may ask.
#[cfg(target_os = "ios")]
pub(crate) fn handed(target: &str) -> bool {
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_foundation::{NSDictionary, NSString, NSURL};
    if objc2::MainThreadMarker::new().is_none() {
        return false;
    }
    let address = if target.contains("://") {
        NSString::from_str(target)
    } else {
        let Some(lies) = NSURL::fileURLWithPath(&NSString::from_str(target)).absoluteString() else { return false };
        NSString::from_str(&lies.to_string().replacen("file://", "shareddocuments://", 1))
    };
    let Some(address) = NSURL::URLWithString(&address) else { return false };
    // SAFETY: documented calls, from the thread they are for.
    unsafe {
        let program: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let none = NSDictionary::<AnyObject, AnyObject>::new();
        let () = msg_send![program, openURL: &*address, options: &*none, completionHandler: std::ptr::null_mut::<AnyObject>()];
    }
    true
}

/// The same on Android, by what has the window: it alone speaks to the system there. (A
/// movie is shown in the Gallery, another file handed on; a folder cannot be shown.)
#[cfg(target_os = "android")]
pub(crate) fn handed(target: &str) -> bool {
    wavy_core::place::told().is_some_and(|told| (told.opens)(target))
}

/// A folder shown, or a file opened by the program it belongs to. False when
/// nothing could be asked to.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn open(path: &Path) -> bool {
    handed(&path.to_string_lossy())
}

/// A folder shown, or a file opened by the program it belongs to. False when
/// nothing could be asked to.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn open(path: &Path) -> bool {
    let mut ask = Command::new(if cfg!(windows) { "explorer.exe" } else { "/usr/bin/open" });
    ask.arg(path);
    asked(ask)
}

/// A file shown in its folder, chosen there.
pub fn reveal(path: &Path) -> bool {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut ask = Command::new("explorer.exe");
        ask.raw_arg(format!("/select,\"{}\"", full.display()));
        asked(ask)
    }
    #[cfg(target_os = "ios")]
    {
        handed(&full.parent().unwrap_or(&full).to_string_lossy())
    }
    #[cfg(target_os = "android")]
    {
        handed(&full.to_string_lossy())
    }
    #[cfg(not(any(windows, target_os = "ios", target_os = "android")))]
    {
        let mut ask = Command::new("/usr/bin/open");
        ask.arg("-R").arg(full);
        asked(ask)
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn asked(mut ask: Command) -> bool {
    let Ok(mut child) = ask.spawn() else { return false };
    // Seen off when it ends, or it would stay listed until this program does.
    let _ = std::thread::Builder::new().name("shown".into()).spawn(move || child.wait());
    true
}

/// The drive `path` is on, as people call it: its letter ("C:"), on a Mac the
/// name Finder gives it.
pub fn drive(path: &Path) -> String {
    #[cfg(target_os = "macos")]
    {
        use std::sync::LazyLock;
        /// The one the system started from is listed as a way back to the root.
        static STARTED_FROM: LazyLock<String> = LazyLock::new(|| {
            let listed = std::fs::read_dir("/Volumes").into_iter().flatten().flatten();
            let own = listed.into_iter().find(|v| std::fs::read_link(v.path()).is_ok_and(|to| to == Path::new("/")));
            own.map_or_else(|| "Macintosh HD".into(), |v| v.file_name().to_string_lossy().into_owned())
        });
        match path.strip_prefix("/Volumes").ok().and_then(|p| p.iter().next()) {
            Some(name) => name.to_string_lossy().into_owned(),
            None => STARTED_FROM.clone(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    path.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    /// No test reads or changes what is the person's.
    #[test]
    #[cfg(not(windows))]
    fn tests_keep_to_themselves() {
        assert!(!super::begun());
        for folder in [super::kept(), super::local(), super::cache()] {
            assert!(folder.starts_with(std::env::temp_dir()), "{}", folder.display());
        }
    }

    #[test]
    fn a_folder_called_anew() {
        let home = "/var/mobile/Containers/Data/Application/0A1B2C3D-4E5F-4A6B-8C7D-9E0F1A2B3C4D";
        let was = "/private/var/mobile/Containers/Data/Application/F0E1D2C3-B4A5-4968-8778-695A4B3C2D1E/Documents/A/A b.wavyflo";
        let is = "/private/var/mobile/Containers/Data/Application/0A1B2C3D-4E5F-4A6B-8C7D-9E0F1A2B3C4D/Documents/A/A b.wavyflo";
        assert_eq!(super::renamed(was, home).as_deref(), Some(is));
        assert_eq!(super::renamed(&was[..was.find("/Documents").unwrap()], home).as_deref(), Some(&is[..is.find("/Documents").unwrap()]));
        // By the name it has; elsewhere; and on a computer nothing of the kind.
        assert_eq!(super::renamed(is, home), None);
        assert_eq!(super::renamed("/private/var/mobile/Library/Mobile Documents/A.wavyflo", home), None);
        assert_eq!(super::renamed(was, "/Users/a"), None);
        assert_eq!(super::found_again("C:\\Work\\cat.png".into()), "C:\\Work\\cat.png");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_drive_by_its_name() {
        use std::path::Path;
        assert_eq!(super::drive(Path::new("/Volumes/My Films/One/first.wavyflo")), "My Films");
        let own = super::drive(&std::env::temp_dir());
        assert!(!own.is_empty() && !own.contains('/'), "{own}");
        assert_eq!(super::drive(Path::new("/")), own);
    }
}
