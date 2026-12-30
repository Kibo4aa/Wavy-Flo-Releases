//! Installed, Wavy-Flo is in a folder of the person's own (no administrator
//! ever asked for), in the Start menu (and on the desktop if wanted), in
//! Settings > Apps with an uninstaller, and what opens .wavyflo projects if
//! wanted. Uninstalling takes away exactly what was installed: the files listed
//! when they were put there, never anything else in the folder.

use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND};
use windows::Win32::Storage::FileSystem::{CreateFileW, MoveFileExW, DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_MODE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, OPEN_EXISTING};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::{IShellLinkW, SHChangeNotify, SHGetKnownFolderPath, ShellLink, FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO};

use crate::payload::{self, Payload, Unpacker};
use crate::{registry, wide, APP_NAME};

pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WavyFlo";
const UNINSTALLER: &str = "Uninstall Wavy-Flo.exe";
const MANIFEST: &str = "installed-files.txt";
/// What Setup installs, and shortcuts start.
pub const PROGRAM: &str = "Wavy-Flo.exe";

pub struct Options {
    pub dir: PathBuf,
    pub desktop: bool,
    pub associate: bool,
    pub launch: bool,
    pub wait_pid: u32,
}

pub fn known_folder(id: &GUID) -> PathBuf {
    // SAFETY: the answer is a string the caller frees.
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(raw) => {
                let path = PathBuf::from(String::from_utf16_lossy(raw.as_wide()));
                CoTaskMemFree(Some(raw.0 as *const _));
                path
            }
            Err(_) => PathBuf::new(),
        }
    }
}

fn start_menu_link() -> PathBuf {
    known_folder(&FOLDERID_Programs).join("Wavy-Flo.lnk")
}

fn desktop_link() -> PathBuf {
    known_folder(&FOLDERID_Desktop).join("Wavy-Flo.lnk")
}

/// A shortcut to `target`, started in `folder`.
fn shortcut(link: &Path, target: &Path, folder: &Path) {
    let wide_path = |p: &Path| wide(&p.to_string_lossy());
    let (link, target, folder) = (wide_path(link), wide_path(target), wide_path(folder));
    let description = wide("Wavy-Flo: motion graphics and music videos");
    // SAFETY: the shell's own interfaces; COM is started on this thread.
    unsafe {
        let Ok(shell) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return };
        let _ = shell.SetPath(PCWSTR(target.as_ptr()));
        let _ = shell.SetWorkingDirectory(PCWSTR(folder.as_ptr()));
        let _ = shell.SetDescription(PCWSTR(description.as_ptr()));
        let _ = shell.SetIconLocation(PCWSTR(target.as_ptr()), 0);
        if let Ok(file) = shell.cast::<IPersistFile>() {
            let _ = file.Save(PCWSTR(link.as_ptr()), true);
        }
    }
}

/// Whether a shortcut points into `dir`: only those are ours to take away.
fn link_into(link: &Path, dir: &Path) -> bool {
    let link = wide(&link.to_string_lossy());
    // SAFETY: the shell's own interfaces; the buffer is filled within its length.
    unsafe {
        let Ok(shell) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
        let Ok(file) = shell.cast::<IPersistFile>() else { return false };
        let mut target = vec![0u16; 1040];
        if file.Load(PCWSTR(link.as_ptr()), STGM_READ).is_err() || shell.GetPath(&mut target, std::ptr::null_mut(), 0).is_err() {
            return false;
        }
        let target = String::from_utf16_lossy(&target[..target.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
        let prefix = format!("{}\\", dir.to_string_lossy().trim_end_matches('\\')).to_lowercase();
        target.starts_with(&prefix)
    }
}

/// Writes one file in place, waiting a little for a file Windows still holds.
fn write_over(path: &Path, bytes: &[u8]) -> bool {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".new");
    let temp = PathBuf::from(temp);
    if std::fs::write(&temp, bytes).is_err() {
        return false;
    }
    let (from, to) = (wide(&temp.to_string_lossy()), wide(&path.to_string_lossy()));
    for _ in 0..40 {
        // SAFETY: two NUL-ended paths.
        if unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let _ = std::fs::remove_file(&temp);
    false
}

fn wait_for(pid: u32, ms: u32) -> bool {
    // SAFETY: a process opened only to wait for its end.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return false };
        let _ = WaitForSingleObject(process, ms);
        let _ = CloseHandle(process);
    }
    true
}

/// The paths a manifest lists, those that stay inside the folder.
fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').filter(|rel| !rel.is_empty() && !payload::unsafe_path(rel))
}

/// The files `payload` (carried by `own_exe`) installed as `options` say,
/// `progress(fraction, what)` told as it goes. The error is what to tell the
/// person.
pub fn install(payload: &Payload, own_exe: &Path, options: &Options, progress: &mut dyn FnMut(f64, &str)) -> Result<(), String> {
    if options.wait_pid != 0 {
        progress(0.0, "Waiting for Wavy-Flo to close...");
        wait_for(options.wait_pid, 120_000);
    }
    let dir = &options.dir;
    let shown = dir.to_string_lossy();
    if std::fs::create_dir_all(dir).is_err() && !dir.exists() {
        return Err(format!("Cannot make the folder {shown}. Choose another one."));
    }
    // A folder that can be written to, before anything is put in it.
    let probe = std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(dir.join(".wavy-flo-setup-probe"));
    match probe {
        Ok(file) => drop(file),
        Err(_) => return Err(format!("Setup cannot write to {shown}.\nChoose a folder of your own, or run Setup as administrator.")),
    }
    let mut own = std::fs::File::open(own_exe).map_err(|_| "Setup cannot read itself.".to_string())?;
    let unpacker = Unpacker::new().ok_or("Windows cannot unpack the files.")?;
    let mut done = 0u64;
    let mut list = String::new();
    for e in &payload.entries {
        progress(if payload.total_raw != 0 { done as f64 / payload.total_raw as f64 } else { 0.0 }, &e.path);
        let damaged = || format!("A file of the program is damaged: {}. Download Setup again.", e.path);
        let mut packed = vec![0u8; usize::try_from(e.packed).map_err(|_| damaged())?];
        own.seek(SeekFrom::Start(e.offset)).and_then(|_| own.read_exact(&mut packed)).map_err(|_| damaged())?;
        let raw = unpacker.unpack(&packed, e.raw).ok_or_else(damaged)?;
        let target = dir.join(&e.path);
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if !write_over(&target, &raw) {
            return Err(format!("Cannot write {}.\nIs Wavy-Flo still open? Close it and try again.", target.display()));
        }
        list.push_str(&e.path);
        list.push('\n');
        done += e.raw;
    }
    progress(1.0, "Finishing...");
    // The uninstaller: this installer without the files it carries.
    if let Ok(mut me) = std::fs::read(own_exe) {
        me.truncate(usize::try_from(payload.offset).unwrap_or(usize::MAX));
        payload::drop_signature(&mut me);
        write_over(&dir.join(UNINSTALLER), &me);
        list.push_str(&format!("{UNINSTALLER}\n{MANIFEST}\n"));
    }
    // What the version before installed and this one no longer has (a file that
    // was renamed, an effect taken out) goes, so nothing old is left loading
    // beside its replacement. Only files from that list, never anything else.
    if let Ok(before) = std::fs::read(dir.join(MANIFEST)) {
        let now = format!("\n{list}");
        for rel in listed(&String::from_utf8_lossy(&before)) {
            if !now.contains(&format!("\n{rel}\n")) {
                let _ = std::fs::remove_file(dir.join(rel));
            }
        }
    }
    let _ = std::fs::write(dir.join(MANIFEST), list.as_bytes());
    let exe = dir.join(PROGRAM);
    // In the Start menu: what Windows search finds.
    shortcut(&start_menu_link(), &exe, dir);
    if options.desktop {
        shortcut(&desktop_link(), &exe, dir);
    }
    // Settings > Apps.
    let exe_text = exe.to_string_lossy().into_owned();
    let uninstaller = dir.join(UNINSTALLER).to_string_lossy().into_owned();
    let set = |name: &str, value: &str| registry::set(UNINSTALL_KEY, Some(name), value);
    set("DisplayName", APP_NAME);
    set("DisplayVersion", &payload.version);
    set("Publisher", "Wavy-Flo");
    set("DisplayIcon", &format!("{exe_text},0"));
    set("InstallLocation", &shown);
    set("URLInfoAbout", "https://github.com/Kibo4aa/Wavy-Flo-Releases");
    set("UninstallString", &format!("\"{uninstaller}\" --uninstall"));
    set("QuietUninstallString", &format!("\"{uninstaller}\" --uninstall --silent"));
    registry::set_dword(UNINSTALL_KEY, "NoModify", 1);
    registry::set_dword(UNINSTALL_KEY, "NoRepair", 1);
    registry::set_dword(UNINSTALL_KEY, "EstimatedSize", u32::try_from(payload.total_raw / 1024).unwrap_or(u32::MAX));
    registry::set_dword(UNINSTALL_KEY, "DesktopShortcut", u32::from(options.desktop));
    // .wavyflo projects open in Wavy-Flo, and so do those saved under the old name's .anjimn.
    if options.associate {
        registry::set(r"Software\Classes\.wavyflo", None, "WavyFlo.Project");
        registry::set(r"Software\Classes\.anjimn", None, "WavyFlo.Project");
        registry::set(r"Software\Classes\WavyFlo.Project", None, "Wavy-Flo Project");
        registry::set(r"Software\Classes\WavyFlo.Project\DefaultIcon", None, &format!("{exe_text},0"));
        registry::set(r"Software\Classes\WavyFlo.Project\shell\open\command", None, &format!("\"{exe_text}\" \"%1\""));
        registry::set_dword(UNINSTALL_KEY, "Associated", 1);
        // SAFETY: tells the shell that file types changed.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    Ok(())
}

/// A message box of `text` under `title`.
pub fn message(text: &str, title: &str, style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT {
    let (text, title) = (wide(text), wide(title));
    // SAFETY: two NUL-ended strings.
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), style) }
}

/// `--uninstall`: 0 done, 1 not wanted, 2 Wavy-Flo still open.
pub fn uninstall(dir: &Path, silent: bool, wait_pid: u32) -> i32 {
    if !silent && message("Remove Wavy-Flo from this computer?\n\nYour projects are not touched.", "Uninstall Wavy-Flo", MB_YESNO | MB_ICONQUESTION) != IDYES {
        return 1;
    }
    if wait_pid != 0 {
        wait_for(wait_pid, 30_000);
    }
    // Exactly the files that were installed, and the folders they leave empty.
    let mut files: Vec<String> = match std::fs::read(dir.join(MANIFEST)) {
        Ok(bytes) => listed(&String::from_utf8_lossy(&bytes)).map(str::to_string).collect(),
        Err(_) => Vec::new(),
    };
    let exe = wide(&dir.join(PROGRAM).to_string_lossy());
    for attempt in 0..20 {
        // Wavy-Flo still open holds its own exe.
        // SAFETY: a NUL-ended path; the handle closed at once.
        let free = unsafe {
            match CreateFileW(PCWSTR(exe.as_ptr()), DELETE.0, FILE_SHARE_MODE(0), None, OPEN_EXISTING, Default::default(), None) {
                Ok(h) => {
                    let _ = CloseHandle(h);
                    true
                }
                Err(_) => GetLastError() == ERROR_FILE_NOT_FOUND,
            }
        };
        if free {
            break;
        }
        if attempt == 19 {
            if !silent {
                message("Close Wavy-Flo first, then uninstall again.", "Uninstall Wavy-Flo", MB_OK | MB_ICONWARNING);
            }
            return 2;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    // What Wavy-Flo itself wrote beside its exe: its logs and crash reports.
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let ours = (lower.starts_with("wavy-flo-log") || lower.starts_with("crash-report-")) && lower.ends_with(".txt");
            if ours && entry.path().is_file() {
                files.push(name);
            }
        }
    }
    let mut folders = Vec::new();
    for rel in &files {
        let _ = std::fs::remove_file(dir.join(rel));
        let mut parent = rel.rfind('\\').map(|at| &rel[..at]);
        while let Some(folder) = parent.filter(|f| !f.is_empty()) {
            folders.push(folder.to_string());
            parent = folder.rfind('\\').map(|at| &folder[..at]);
        }
    }
    folders.sort_by_key(|f| std::cmp::Reverse(f.len()));
    for folder in folders {
        let _ = std::fs::remove_dir(dir.join(folder)); // only if empty
    }
    let _ = std::fs::remove_dir(dir); // likewise
    for link in [start_menu_link(), desktop_link()] {
        if link_into(&link, dir) {
            let _ = std::fs::remove_file(link);
        }
    }
    if registry::string(r"Software\Classes\.wavyflo", None).as_deref() == Some("WavyFlo.Project") {
        registry::delete_tree(r"Software\Classes\.wavyflo");
        if registry::string(r"Software\Classes\.anjimn", None).as_deref() == Some("WavyFlo.Project") {
            registry::delete_tree(r"Software\Classes\.anjimn");
        }
        registry::delete_tree(r"Software\Classes\WavyFlo.Project");
        // SAFETY: tells the shell that file types changed.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    registry::delete_tree(UNINSTALL_KEY);
    if !silent {
        message("Wavy-Flo has been removed.", "Uninstall Wavy-Flo", MB_OK | MB_ICONINFORMATION);
    }
    0
}
