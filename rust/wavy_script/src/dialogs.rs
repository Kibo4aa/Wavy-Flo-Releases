//! A script's own dialogs -- alert, confirm, prompt, and the file dialogs --
//! as Windows or a Mac draws them, over the editor's window (set_owner). They
//! are waited for on the script's own thread, so the editor goes on drawing
//! meanwhile. Where there is no window to show one over (a render from the
//! command line on a Mac), it is said on the console and answered for.

use std::sync::atomic::{AtomicIsize, Ordering};

static OWNER: AtomicIsize = AtomicIsize::new(0);

/// The window the dialogs belong to (the editor's), 0 for none.
pub fn set_owner(hwnd: isize) {
    OWNER.store(hwnd, Ordering::Relaxed);
}

/// The editor's window taken as the dialogs' owner, from its own thread,
/// until one is known.
pub fn adopt_active_window() {
    #[cfg(windows)]
    if OWNER.load(Ordering::Relaxed) == 0 {
        // SAFETY: asks Windows which window of this thread is active.
        let active = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        if !active.0.is_null() {
            OWNER.store(active.0 as isize, Ordering::Relaxed);
        }
    }
}

/// What asks for a line of text where neither Windows nor a Mac is there to do it (on a
/// tablet, on a phone): a question's title, its words, and what the line begins as.
#[cfg(not(any(windows, target_os = "macos")))]
pub type AsksLine = fn(&str, &str, &str) -> Option<String>;

/// That, and the only thread it may ask on.
#[cfg(not(any(windows, target_os = "macos")))]
static ASKS_LINE: std::sync::OnceLock<(std::thread::ThreadId, AsksLine)> = std::sync::OnceLock::new();

/// A line is asked for by `asks` from now on, on the thread this is called on (the window's).
#[cfg(not(any(windows, target_os = "macos")))]
pub fn ask_lines_with(asks: AsksLine) {
    let _ = ASKS_LINE.set((std::thread::current().id(), asks));
}

fn title_or_script(title: &str) -> &str {
    if title.is_empty() {
        "Script"
    } else {
        title
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The window the dialogs belong to.
#[cfg(windows)]
pub fn owner() -> windows::Win32::Foundation::HWND {
    windows::Win32::Foundation::HWND(OWNER.load(Ordering::Relaxed) as *mut _)
}

pub fn alert(message: &str, title: &str, error: bool) {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK};
        let (text, caption) = (wide(message), wide(title_or_script(title)));
        // SAFETY: Windows' own message box, with text that outlives it.
        unsafe {
            MessageBoxW(Some(owner()), PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), MB_OK | if error { MB_ICONWARNING } else { MB_ICONINFORMATION });
        }
    }
    #[cfg(target_os = "macos")]
    if mac::ask(title_or_script(title), message, error, &["OK"], 0, None).is_some() {
        return;
    }
    #[cfg(not(windows))]
    eprintln!("{}{}: {message}", title_or_script(title), if error { " (error)" } else { "" });
}

pub fn confirm(message: &str, title: &str, no_as_default: bool) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MESSAGEBOX_STYLE};
        let (text, caption) = (wide(message), wide(title_or_script(title)));
        let default = if no_as_default { MB_DEFBUTTON2 } else { MESSAGEBOX_STYLE(0) };
        // SAFETY: as alert.
        unsafe { MessageBoxW(Some(owner()), PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), MB_YESNO | MB_ICONQUESTION | default) == IDYES }
    }
    #[cfg(target_os = "macos")]
    if let Some((button, _)) = mac::ask(title_or_script(title), message, false, &["Yes", "No"], usize::from(no_as_default), None) {
        return button == 0;
    }
    #[cfg(not(windows))]
    {
        let _ = (message, title, no_as_default);
        true
    }
}

/// A line of text asked for: None when the person cancels.
pub fn prompt(message: &str, preset: &str, title: &str) -> Option<String> {
    #[cfg(windows)]
    {
        win::prompt(message, preset, title_or_script(title))
    }
    #[cfg(target_os = "macos")]
    if let Some((button, typed)) = mac::ask(title_or_script(title), message, false, &["OK", "Cancel"], 0, Some(preset)) {
        return (button == 0).then_some(typed);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    if let Some((_, asks)) = ASKS_LINE.get().filter(|a| a.0 == std::thread::current().id()) {
        return asks(title_or_script(title), message, preset);
    }
    #[cfg(not(windows))]
    {
        let _ = (message, title);
        Some(preset.to_string())
    }
}

/// dialogFilter: ExtendScript's "Scripts:*.jsx;*.js" or Qt's own
/// "Scripts (*.jsx *.js)", as name and patterns.
pub fn filters(filter: &str) -> Vec<(String, String)> {
    if filter.is_empty() {
        return Vec::new();
    }
    if filter.contains('(') {
        return filter
            .split(";;")
            .filter_map(|part| {
                let open = part.find('(')?;
                let close = part.rfind(')')?;
                let patterns = part[open + 1..close].split_whitespace().collect::<Vec<_>>().join(";");
                Some((part.trim().to_string(), patterns))
            })
            .collect();
    }
    filter
        .split(',')
        .filter(|e| !e.trim().is_empty())
        .map(|entry| match entry.find(':') {
            Some(colon) => (entry[..colon].trim().to_string(), entry[colon + 1..].trim().to_string()),
            None => (entry.trim().replace(';', " "), entry.trim().to_string()),
        })
        .collect()
}

/// What a file dialog is to find.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
enum Kind {
    Open { multiple: bool },
    Save,
    Folder,
}

#[cfg(target_os = "macos")]
use mac::file_dialog;
#[cfg(windows)]
use win::file_dialog;

#[cfg(not(any(windows, target_os = "macos")))]
fn file_dialog(_: Kind, _: &str, _: &[(String, String)], _: &str) -> Vec<String> {
    Vec::new()
}

pub fn open_files(title: &str, filter: &str, multiple: bool, start: &str) -> Vec<String> {
    file_dialog(Kind::Open { multiple }, title, &filters(filter), start)
}

pub fn save_file(title: &str, filter: &str, start: &str) -> Option<String> {
    file_dialog(Kind::Save, title, &filters(filter), start).into_iter().next()
}

pub fn folder(title: &str, start: &str) -> Option<String> {
    file_dialog(Kind::Folder, title, &[], start).into_iter().next()
}

/// A Mac makes and runs its dialogs on the thread that draws the window, and
/// on no other: from a script's they are handed over and waited for.
#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, Sel};
    use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSEvent, NSEventModifierFlags, NSTextField};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    use super::Kind;

    define_class!(
        /// A line to type in that knows the keys for cut, copy, paste, all of it
        /// and back. A Mac takes those from a program's Edit menu; this one's menus
        /// are its own, of which a Mac knows nothing.
        // SAFETY: NSTextField asks nothing of a class made from it, and this one
        // has nothing to do when it goes.
        #[unsafe(super(NSTextField))]
        #[thread_kind = MainThreadOnly]
        #[name = "WavyFloLine"]
        struct Line;

        // SAFETY: nothing is asked of who says it is one.
        unsafe impl NSObjectProtocol for Line {}

        impl Line {
            #[unsafe(method(performKeyEquivalent:))]
            fn key(&self, event: &NSEvent) -> bool {
                let held = event.modifierFlags() & (NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Shift);
                let letter = event.charactersIgnoringModifiers().map(|c| c.to_string()).unwrap_or_default();
                let typed_in = self.currentEditor();
                match does(&letter).filter(|_| held == NSEventModifierFlags::Command && typed_in.is_some()) {
                    // SAFETY: what a Mac's own Edit menu sends, to what is typed in.
                    Some(what) => unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(what, typed_in.as_deref().map(|e| e.as_ref()), Some(self)) },
                    // SAFETY: the same, asked of the class it is made from.
                    None => unsafe { msg_send![super(self), performKeyEquivalent: event] },
                }
            }
        }
    );

    fn does(letter: &str) -> Option<Sel> {
        Some(match letter {
            "x" => sel!(cut:),
            "c" => sel!(copy:),
            "v" => sel!(paste:),
            "a" => sel!(selectAll:),
            "z" => sel!(undo:),
            _ => return None,
        })
    }

    /// Whether there is a window's program here to show a dialog in: from another
    /// thread it must also be at work, or nobody would ever take it up.
    fn shows() -> bool {
        #[link(name = "AppKit", kind = "framework")]
        extern "C" {
            static NSApp: *const NSApplication;
        }
        // SAFETY: set once, by the system, as the program's window is made.
        let app = unsafe { NSApp.as_ref() };
        app.is_some_and(|app| MainThreadMarker::new().is_some() || app.isRunning())
    }

    /// A box with a message and buttons, `chosen` the one Return presses, and a
    /// line to type in where one is given, that text in it: the button pressed
    /// and what was typed. None where there is nowhere to show it.
    pub fn ask(title: &str, message: &str, warning: bool, buttons: &[&str], chosen: usize, line: Option<&str>) -> Option<(usize, String)> {
        let show = |here: MainThreadMarker| {
            let alert = NSAlert::new(here);
            alert.setAlertStyle(if warning { NSAlertStyle::Warning } else { NSAlertStyle::Informational });
            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(message));
            for (i, name) in buttons.iter().enumerate() {
                let button = alert.addButtonWithTitle(&NSString::from_str(name));
                // Return for the one, Escape for the last.
                let key = if i == chosen { "\r" } else if i + 1 == buttons.len() { "\u{1b}" } else { "" };
                button.setKeyEquivalent(&NSString::from_str(key));
            }
            let line = line.map(|text| {
                let place = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0));
                // SAFETY: NSTextField's own init.
                let line: Retained<Line> = unsafe { msg_send![Line::alloc(here), initWithFrame: place] };
                line.setStringValue(&NSString::from_str(text));
                alert.setAccessoryView(Some(&line));
                alert.window().setInitialFirstResponder(Some(&line));
                line
            });
            // (The window that had the keyboard has it again afterwards.)
            let before = NSApplication::sharedApplication(here).keyWindow();
            let pressed = alert.runModal() - NSAlertFirstButtonReturn;
            if let Some(window) = before {
                window.makeKeyAndOrderFront(None);
            }
            (usize::try_from(pressed).unwrap_or(buttons.len() - 1), line.map(|l| l.stringValue().to_string()).unwrap_or_default())
        };
        shows().then(|| dispatch2::run_on_main(show))
    }

    /// The endings of ExtendScript's patterns, "*.jsx;*.js"; none for every file.
    pub fn endings(patterns: &str) -> Vec<&str> {
        patterns.split([';', ' ']).map(|p| p.trim().trim_start_matches('*').trim_start_matches('.')).filter(|e| !matches!(*e, "" | "*")).collect()
    }

    pub fn file_dialog(kind: Kind, title: &str, filters: &[(String, String)], start: &str) -> Vec<String> {
        if !shows() {
            return Vec::new();
        }
        let mut dialog = rfd::FileDialog::new();
        if !title.is_empty() {
            dialog = dialog.set_title(title);
        }
        // (A Mac has no list to choose a filter from: all of them at once, and
        // none as soon as one lets everything through.)
        if filters.iter().all(|(_, patterns)| !endings(patterns).is_empty()) {
            for (name, patterns) in filters {
                dialog = dialog.add_filter(name, &endings(patterns));
            }
        }
        if !start.is_empty() {
            let at = Path::new(start);
            let (folder, name) = if at.is_dir() { (Some(at), None) } else { (at.parent(), at.file_name()) };
            if let Some(folder) = folder.filter(|f| f.is_dir()) {
                dialog = dialog.set_directory(folder);
            }
            if let Some(name) = name.filter(|_| matches!(kind, Kind::Save)) {
                dialog = dialog.set_file_name(name.to_string_lossy());
            }
        }
        let found = match kind {
            Kind::Open { multiple: true } => dialog.pick_files().unwrap_or_default(),
            Kind::Open { multiple: false } => dialog.pick_file().into_iter().collect(),
            Kind::Save => dialog.save_file().into_iter().collect(),
            Kind::Folder => dialog.pick_folder().into_iter().collect(),
        };
        found.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }
}

#[cfg(windows)]
mod win {
    use super::{owner, wide, Kind};
    use windows::core::{Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_ALLOWMULTISELECT, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DialogBoxIndirectParamW, EndDialog, GetDlgItemTextW, GetWindowTextLengthW, GetDlgItem, SendMessageW, SetDlgItemTextW, DLGTEMPLATE, WINDOW_LONG_PTR_INDEX, WM_COMMAND, WM_INITDIALOG};

    fn path_of(item: &IShellItem) -> Option<String> {
        // SAFETY: the shell's text, freed once read.
        unsafe {
            let p: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            text.map(|t| t.replace('\\', "/"))
        }
    }

    pub fn file_dialog(kind: Kind, title: &str, filters: &[(String, String)], start: &str) -> Vec<String> {
        // SAFETY: COM on this thread, the dialog's own calls, text that outlives them.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dialog: IFileDialog = match kind {
                Kind::Save => match CoCreateInstance::<_, IFileDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) {
                    Ok(d) => d,
                    Err(_) => return Vec::new(),
                },
                _ => match CoCreateInstance::<_, IFileDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
                    Ok(d) => d,
                    Err(_) => return Vec::new(),
                },
            };
            if !title.is_empty() {
                let t = wide(title);
                let _ = dialog.SetTitle(PCWSTR(t.as_ptr()));
            }
            let names: Vec<(Vec<u16>, Vec<u16>)> = filters.iter().map(|(n, p)| (wide(n), wide(p))).collect();
            let specs: Vec<COMDLG_FILTERSPEC> = names.iter().map(|(n, p)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(p.as_ptr()) }).collect();
            if !specs.is_empty() {
                let _ = dialog.SetFileTypes(&specs);
            }
            if let Ok(options) = dialog.GetOptions() {
                let more = match kind {
                    Kind::Open { multiple: true } => options | FOS_ALLOWMULTISELECT,
                    Kind::Folder => options | FOS_PICKFOLDERS,
                    _ => options,
                };
                let _ = dialog.SetOptions(more);
            }
            if !start.is_empty() {
                let p = std::path::Path::new(start);
                let (folder, name) = if p.is_dir() { (Some(start.to_string()), None) } else { (p.parent().map(|f| f.to_string_lossy().into_owned()), p.file_name().map(|n| n.to_string_lossy().into_owned())) };
                if let Some(folder) = folder.filter(|f| !f.is_empty()) {
                    let w = wide(&folder.replace('/', "\\"));
                    if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) {
                        let _ = dialog.SetFolder(&item);
                    }
                }
                if let Some(name) = name.filter(|_| matches!(kind, Kind::Save)) {
                    let w = wide(&name);
                    let _ = dialog.SetFileName(PCWSTR(w.as_ptr()));
                }
            }
            if dialog.Show(Some(owner())).is_err() {
                return Vec::new();
            }
            if let Kind::Open { multiple: true } = kind {
                let Ok(open) = dialog.cast::<IFileOpenDialog>() else { return Vec::new() };
                let Ok(items) = open.GetResults() else { return Vec::new() };
                let count = items.GetCount().unwrap_or(0);
                return (0..count).filter_map(|i| items.GetItemAt(i).ok()).filter_map(|item| path_of(&item)).collect();
            }
            dialog.GetResult().ok().and_then(|item| path_of(&item)).into_iter().collect()
        }
    }

    struct Asked {
        preset: Vec<u16>,
        answer: Option<String>,
    }

    const EDIT: i32 = 100;
    const EM_SETSEL: u32 = 0x00B1;
    /// DWLP_USER: after the dialog's own result and procedure.
    const DWLP_USER: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(2 * std::mem::size_of::<usize>() as i32);
    const OK: usize = 1;
    const CANCEL: usize = 2;

    unsafe extern "system" fn dialog_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
        // SAFETY: the Asked handed to DialogBoxIndirectParamW lives until it returns.
        unsafe {
            match message {
                WM_INITDIALOG => {
                    windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(window, DWLP_USER, lparam.0);
                    let asked = &*(lparam.0 as *const Asked);
                    let _ = SetDlgItemTextW(window, EDIT, PCWSTR(asked.preset.as_ptr()));
                    if let Ok(edit) = GetDlgItem(Some(window), EDIT) {
                        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                    }
                    1
                }
                WM_COMMAND => {
                    let id = wparam.0 & 0xFFFF;
                    if id == OK || id == CANCEL {
                        let asked = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(window, DWLP_USER) as *mut Asked;
                        if id == OK && !asked.is_null() {
                            let length = GetDlgItem(Some(window), EDIT).map(|e| GetWindowTextLengthW(e)).unwrap_or(0).max(0) as usize;
                            let mut buffer = vec![0u16; length + 1];
                            let got = GetDlgItemTextW(window, EDIT, &mut buffer) as usize;
                            (*asked).answer = Some(String::from_utf16_lossy(&buffer[..got.min(length)]));
                        }
                        let _ = EndDialog(window, id as isize);
                        return 1;
                    }
                    0
                }
                _ => 0,
            }
        }
    }

    /// A dialog template made in memory: the message, a line to type in, OK and Cancel.
    fn template(message: &str, title: &str) -> Vec<u16> {
        let mut t: Vec<u16> = Vec::new();
        let push32 = |t: &mut Vec<u16>, v: u32| {
            t.push((v & 0xFFFF) as u16);
            t.push((v >> 16) as u16);
        };
        let text = |t: &mut Vec<u16>, s: &str| {
            t.extend(s.encode_utf16());
            t.push(0);
        };
        let align = |t: &mut Vec<u16>| {
            if t.len() % 2 == 1 {
                t.push(0);
            }
        };
        const DS_SETFONT: u32 = 0x40;
        const DS_MODALFRAME: u32 = 0x80;
        const DS_CENTER: u32 = 0x800;
        const WS_POPUP: u32 = 0x8000_0000;
        const WS_CAPTION: u32 = 0x00C0_0000;
        const WS_SYSMENU: u32 = 0x0008_0000;
        const WS_CHILD: u32 = 0x4000_0000;
        const WS_VISIBLE: u32 = 0x1000_0000;
        const WS_TABSTOP: u32 = 0x0001_0000;
        const WS_BORDER: u32 = 0x0080_0000;
        const ES_AUTOHSCROLL: u32 = 0x80;
        const BS_DEFPUSHBUTTON: u32 = 1;
        let lines = message.lines().count().clamp(1, 12) as u16;
        let text_height = 9 * lines;
        let height = 12 + text_height + 4 + 14 + 8 + 14 + 8;
        push32(&mut t, DS_SETFONT | DS_MODALFRAME | DS_CENTER | WS_POPUP | WS_CAPTION | WS_SYSMENU);
        push32(&mut t, 0);
        t.push(4);
        t.extend([0, 0, 260, height]);
        t.push(0);
        t.push(0);
        text(&mut t, title);
        t.push(9);
        text(&mut t, "Segoe UI");
        let item = |t: &mut Vec<u16>, style: u32, rect: [u16; 4], id: u16, class: u16, caption: &str| {
            align(t);
            push32(t, style | WS_CHILD | WS_VISIBLE);
            push32(t, 0);
            t.extend(rect);
            t.push(id);
            t.push(0xFFFF);
            t.push(class);
            text(t, caption);
            t.push(0);
        };
        item(&mut t, 0, [8, 8, 244, text_height], 0xFFFF, 0x0082, message);
        item(&mut t, WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL, [8, 12 + text_height, 244, 14], EDIT as u16, 0x0081, "");
        let buttons_y = 12 + text_height + 4 + 14 + 8;
        item(&mut t, WS_TABSTOP | BS_DEFPUSHBUTTON, [146, buttons_y, 50, 14], OK as u16, 0x0080, "OK");
        item(&mut t, WS_TABSTOP, [202, buttons_y, 50, 14], CANCEL as u16, 0x0080, "Cancel");
        t
    }

    pub fn prompt(message: &str, preset: &str, title: &str) -> Option<String> {
        let template = template(message, title);
        let mut asked = Asked { preset: wide(preset), answer: None };
        // SAFETY: the template is a whole DLGTEMPLATE, aligned as u16 and
        // living through the call; `asked` too.
        unsafe {
            let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
            DialogBoxIndirectParamW(
                Some(instance.into()),
                template.as_ptr() as *const DLGTEMPLATE,
                Some(owner()),
                Some(dialog_proc),
                LPARAM(&mut asked as *mut Asked as isize),
            );
        }
        asked.answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ways a filter is written, and what a Mac makes of it.
    #[test]
    fn filters_as_written() {
        let two = vec![("Scripts".to_string(), "*.jsx;*.js".to_string()), ("All".to_string(), "*.*".to_string())];
        assert_eq!(filters("Scripts:*.jsx;*.js,All:*.*"), two);
        assert_eq!(filters("Scripts (*.jsx *.js);;All (*.*)").iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["*.jsx;*.js", "*.*"]);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(mac::endings("*.jsx;*.js"), ["jsx", "js"]);
            assert_eq!(mac::endings("*.wavypreset *.tar.gz"), ["wavypreset", "tar.gz"]);
            assert!(mac::endings("*.*").is_empty() && mac::endings("*").is_empty());
        }
    }

    /// With no window there is nobody to ask: answered for at once.
    #[test]
    #[cfg(target_os = "macos")]
    fn answered_for_without_a_window() {
        alert("said on the console", "", false);
        assert!(confirm("Go on?", "", true));
        assert_eq!(prompt("Name:", "Mask 1", "Rename"), Some("Mask 1".to_string()));
        assert!(open_files("", "", true, "").is_empty() && save_file("", "", "").is_none() && folder("", "").is_none());
    }
}
