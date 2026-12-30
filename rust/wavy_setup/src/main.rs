//! Wavy-Flo Setup: the installer (tools/setup.cpp), one .exe with nothing to
//! unpack first and no DLL it needs, so it runs on a machine that has nothing
//! of Wavy-Flo yet. The program it installs rides at the end of this same file
//! (payload.rs); `Wavy-Flo Setup.exe --pack <folder> <out.exe> <version>` makes
//! such a file from the bare installer.
//!
//! Run as `--update --dir <folder> --wait-pid <pid>` (what Wavy-Flo's updater
//! does) it waits for Wavy-Flo to close, puts the new files over the old ones
//! with a small progress window, and opens Wavy-Flo again. `--silent` does the
//! same with no window at all. `--uninstall` takes away exactly what was
//! installed.

#![windows_subsystem = "windows"]
#![cfg(windows)]

mod install;
mod newest;
mod payload;
mod registry;
mod window;

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK};

use crate::install::Options;

pub const APP_NAME: &str = "Wavy-Flo";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A string as Windows takes one, NUL-ended.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Args(Vec<OsString>);

impl Args {
    fn has(&self, flag: &str) -> bool {
        self.0.iter().any(|a| a == flag)
    }
    fn value(&self, flag: &str) -> Option<&OsString> {
        let at = self.0.iter().position(|a| a == flag)?;
        self.0.get(at + 1)
    }
}

/// The copy in the temporary folder that uninstalls, so the installed one can go too.
fn uninstall_from_temp(own: &Path, silent: bool, wait_pid: u32) -> i32 {
    let dir = own.parent().map(Path::to_path_buf).unwrap_or_default();
    let temp = install::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData).join(r"Temp\Wavy-Flo-Uninstall.exe");
    if !own.to_string_lossy().eq_ignore_ascii_case(&temp.to_string_lossy()) && std::fs::copy(own, &temp).is_ok() {
        let mut command = std::process::Command::new(&temp);
        command.arg("--uninstall-from").arg(&dir).args(["--wait-pid", &std::process::id().to_string()]);
        if silent {
            command.arg("--silent");
        }
        if command.spawn().is_ok() {
            return 0;
        }
    }
    install::uninstall(&dir, silent, wait_pid)
}

fn run() -> i32 {
    // SAFETY: said once, before any window.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: COM for this thread.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let args = Args(std::env::args_os().skip(1).collect());
    let own = std::env::current_exe().unwrap_or_default();
    // Making an installer: --pack <folder> <out.exe> <version>. Printed to a console when there is one.
    if args.has("--pack") {
        // SAFETY: only attaches to the console that started this, if any.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        let at = args.0.iter().position(|a| a == "--pack").unwrap_or(0);
        let [folder, out, version] = match args.0.get(at + 1..at + 4) {
            Some(rest) => [rest[0].clone(), rest[1].clone(), rest[2].clone()],
            None => {
                eprintln!("--pack <folder> <out.exe> <version>");
                return 2;
            }
        };
        return payload::pack(&own, Path::new(&folder), Path::new(&out), &version.to_string_lossy());
    }
    let silent = args.has("--silent");
    let wait_pid = args.value("--wait-pid").map_or(0, |v| v.to_string_lossy().trim().parse().unwrap_or(0));
    if args.has("--uninstall") {
        return uninstall_from_temp(&own, silent, wait_pid);
    }
    if args.has("--uninstall-from") {
        let dir = args.value("--uninstall-from").map(PathBuf::from).unwrap_or_default();
        let result = install::uninstall(&dir, silent, wait_pid);
        // This copy in the temporary folder, gone a moment after it closes.
        let _ = std::process::Command::new("cmd.exe")
            .raw_arg(format!("/c ping 127.0.0.1 -n 3 > nul & del /q \"{}\"", own.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        return result;
    }
    // Carrying no program, this is the Wavy-Flo Installer: made once, it always
    // fetches and installs the newest Wavy-Flo, so it never needs replacing.
    let payload = payload::Payload::read(&own).map(Arc::new);
    let mut online = false;
    if payload.is_none() {
        if silent || args.has("--update") || args.has("--continue") {
            // Never a window when asked for none.
            if !silent {
                install::message("This copy of Wavy-Flo Setup carries no program. Download Setup again.", APP_NAME, MB_OK | MB_ICONERROR);
            }
            return 3;
        }
        online = true;
    }
    // Where it goes: where it went last time, else a folder of the person's own.
    let dir = args
        .value("--dir")
        .map(PathBuf::from)
        .filter(|d| !d.as_os_str().is_empty())
        .or_else(|| registry::string(install::UNINSTALL_KEY, Some("InstallLocation")).filter(|d| !d.is_empty()).map(PathBuf::from))
        .unwrap_or_else(|| install::known_folder(&windows::Win32::UI::Shell::FOLDERID_UserProgramFiles).join("Wavy-Flo"));
    let mut options = Options { dir, desktop: true, associate: true, launch: true, wait_pid };
    // An update keeps the choices made when it was installed.
    if let Some(value) = registry::dword(install::UNINSTALL_KEY, "DesktopShortcut") {
        options.desktop = value != 0;
    }
    if let Some(value) = registry::dword(install::UNINSTALL_KEY, "Associated") {
        options.associate = value != 0;
    }
    if silent {
        options.launch = args.has("--launch");
        let Some(payload) = payload else { return 3 };
        let done = install::install(&payload, &own, &options, &mut |_, _| {});
        if done.is_ok() && options.launch {
            let _ = std::process::Command::new(options.dir.join(install::PROGRAM)).current_dir(&options.dir).spawn();
        }
        return i32::from(done.is_err());
    }
    let update_mode = args.has("--update");
    let mut start_at_once = false;
    // Handed over from an older Setup: the choices made there, installed at once.
    if args.has("--continue") {
        start_at_once = true;
        if args.has("--desktop") {
            options.desktop = args.value("--desktop").is_some_and(|v| v == "1");
        }
        if args.has("--associate") {
            options.associate = args.value("--associate").is_some_and(|v| v == "1");
        }
    }
    // Wavy-Flo's own updater has already fetched the newest; so has a Setup that handed over.
    let ask_newest = online || (!update_mode && !start_at_once && !args.has("--offline"));
    window::run(window::Setup { payload, own_exe: own, options, update_mode, ask_newest, online, start_at_once })
}

fn main() {
    std::process::exit(run());
}
