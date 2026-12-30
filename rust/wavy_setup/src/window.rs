//! Setup's window: plain Win32, a dark band with the name at the top, where to
//! install and the two choices, then a progress bar. Updating shows only the
//! bar.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetSysColorBrush, SelectObject, SetBkMode, SetTextColor,
    UpdateWindow, COLOR_WINDOW, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FW_BOLD, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, PBM_SETPOS, PBM_SETRANGE32, PBS_SMOOTH, PROGRESS_CLASSW};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOLDERID_LocalAppData, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::install::{self, Options};
use crate::newest;
use crate::payload::Payload;
use crate::wide;

const PROGRESS_MESSAGE: u32 = WM_APP + 1;
const DONE_MESSAGE: u32 = WM_APP + 2;
const HANDED_OVER_MESSAGE: u32 = WM_APP + 3;

const ID_PATH: usize = 100;
const ID_BROWSE: usize = 101;
const ID_DESKTOP: usize = 102;
const ID_ASSOCIATE: usize = 103;
const ID_INSTALL: usize = 104;
const ID_CANCEL: usize = 105;
const ID_PROGRESS: usize = 106;
const ID_STATUS: usize = 107;
const ID_LAUNCH: usize = 108;
// Static control styles (winuser.h).
const SS_LEFTNOWORDWRAP: u32 = 0x0000_000C;
const SS_PATHELLIPSIS: u32 = 0x0000_8000;

/// What the window was opened for.
pub struct Setup {
    pub payload: Option<Arc<Payload>>,
    pub own_exe: PathBuf,
    pub options: Options,
    pub update_mode: bool,
    /// Look for a newer Setup before installing (not when one handed over to
    /// this one).
    pub ask_newest: bool,
    /// Carries no program: the Wavy-Flo Installer, which always fetches the
    /// newest.
    pub online: bool,
    /// Handed over from an older Setup: install with the choices it was given.
    pub start_at_once: bool,
}

#[derive(Clone, Copy, Default)]
struct Controls {
    window: HWND,
    path: HWND,
    browse: HWND,
    desktop: HWND,
    associate: HWND,
    install: HWND,
    cancel: HWND,
    progress: HWND,
    status: HWND,
    launch: HWND,
}

#[derive(Default)]
struct Ui {
    controls: Controls,
    font: HFONT,
    title: HFONT,
    subtitle: HFONT,
    setup: Option<Setup>,
    installing: bool,
    finished: bool,
    dpi: i32,
}

/// What the installing thread tells the window.
struct Told {
    fraction: f64,
    current: String,
    error: String,
}

static TOLD: Mutex<Told> = Mutex::new(Told { fraction: 0.0, current: String::new(), error: String::new() });

thread_local! {
    // Only the window's thread; never borrowed across a call that can come
    // back into the window procedure.
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

fn controls() -> Controls {
    ui(|u| u.controls)
}

fn scaled(v: i32) -> i32 {
    let dpi = ui(|u| u.dpi);
    ((i64::from(v) * i64::from(dpi) + 48) / 96) as i32
}

fn told() -> std::sync::MutexGuard<'static, Told> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_text(control: HWND, text: &str) {
    let text = wide(text);
    // SAFETY: a control of ours and a NUL-ended string.
    let _ = unsafe { SetWindowTextW(control, PCWSTR(text.as_ptr())) };
}

fn text_of(control: HWND) -> String {
    let mut buffer = vec![0u16; 1040];
    // SAFETY: the buffer is filled within its length.
    let n = unsafe { GetWindowTextW(control, &mut buffer) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

fn send(control: HWND, message: u32, w: usize, l: isize) -> isize {
    // SAFETY: a control of ours and plain numbers.
    unsafe { SendMessageW(control, message, Some(WPARAM(w)), Some(LPARAM(l))) }.0
}

fn checked(control: HWND) -> bool {
    send(control, BM_GETCHECK, 0, 0) == 1
}

fn warn(window: HWND, text: &str, style: MESSAGEBOX_STYLE) {
    let text = wide(text);
    // SAFETY: NUL-ended strings.
    unsafe { MessageBoxW(Some(window), PCWSTR(text.as_ptr()), w!("Wavy-Flo"), style) };
}

fn enable_choices(on: bool) {
    let c = controls();
    for control in [c.path, c.browse, c.desktop, c.associate, c.install] {
        // SAFETY: a control of ours.
        let _ = unsafe { EnableWindow(control, on) };
    }
}

fn start_install() {
    let c = controls();
    let mut dir = text_of(c.path);
    while dir.ends_with('\\') || dir.ends_with(' ') {
        dir.pop();
    }
    if dir.encode_utf16().count() < 3 {
        warn(c.window, "Choose a folder to install into.", MB_ICONWARNING);
        return;
    }
    let (desktop, associate) = (checked(c.desktop), checked(c.associate));
    let job = ui(|u| {
        u.installing = true;
        let s = u.setup.as_mut()?;
        s.options.dir = PathBuf::from(&dir);
        s.options.desktop = desktop;
        s.options.associate = associate;
        let options = Options { dir: s.options.dir.clone(), desktop, associate, launch: s.options.launch, wait_pid: s.options.wait_pid };
        Some((s.payload.clone(), s.own_exe.clone(), options, s.ask_newest, s.online))
    });
    let Some((payload, own_exe, options, ask_newest, online)) = job else { return };
    enable_choices(false);
    // SAFETY: controls of ours.
    unsafe {
        let _ = ShowWindow(c.progress, SW_SHOW);
        let _ = ShowWindow(c.status, SW_SHOW);
    }
    let window = c.window.0 as isize;
    std::thread::spawn(move || {
        // SAFETY: COM for this thread, undone when it ends.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let post = |message: u32| {
            // SAFETY: the window's handle; a window gone only drops the message.
            let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0)) };
        };
        let report = |fraction: f64, what: &str| {
            {
                let mut t = told();
                t.fraction = fraction;
                t.current = what.to_string();
            }
            post(PROGRESS_MESSAGE);
        };
        let done = |error: String| {
            told().error = error;
            post(DONE_MESSAGE);
            // SAFETY: matches CoInitializeEx above.
            unsafe { CoUninitialize() };
        };
        let version = payload.as_ref().map_or(String::new(), |p| p.version.clone());
        if ask_newest {
            report(0.0, "Looking for the newest Wavy-Flo...");
            if let Some(newest) = newest::newest_setup(6000).filter(|n| online || newest::compare_versions(&n.version, &version).is_gt()) {
                let saved = install::known_folder(&FOLDERID_LocalAppData).join(format!("Temp\\Wavy-Flo-{}-Setup.exe", newest.version));
                report(0.0, &format!("Downloading Wavy-Flo {}...", newest.version));
                let mut whole = newest::download(&newest.url, &saved, &mut |got, total| {
                    if total != 0 {
                        report(got as f64 / total as f64, &format!("Downloading Wavy-Flo {}...  {} of {} MB", newest.version, got / 1_048_576, total / 1_048_576));
                    }
                });
                if whole && !newest.sha256.is_empty() {
                    whole = wavy_core::sha256::file_sha256(&saved).as_deref() == Some(newest.sha256.as_str());
                }
                if whole {
                    // The newer Setup carries on with the same choices; this one steps aside.
                    let flag = |on: bool| if on { "1" } else { "0" };
                    let started = std::process::Command::new(&saved)
                        .arg("--continue")
                        .arg("--dir")
                        .arg(&options.dir)
                        .args(["--desktop", flag(options.desktop), "--associate", flag(options.associate)])
                        .spawn()
                        .is_ok();
                    if started {
                        // SAFETY: matches CoInitializeEx above.
                        unsafe { CoUninitialize() };
                        post(HANDED_OVER_MESSAGE);
                        return;
                    }
                }
                let _ = std::fs::remove_file(&saved);
                if !online {
                    report(0.0, &format!("Wavy-Flo {} could not be fetched; installing {version}.", newest.version));
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
            }
        }
        // The Installer has nothing of its own to fall back on.
        let Some(payload) = payload.filter(|_| !online) else {
            done("Wavy-Flo could not be downloaded.\nCheck the internet connection and press Install again.".into());
            return;
        };
        let error = install::install(&payload, &own_exe, &options, &mut |f, what| report(f, what)).err().unwrap_or_default();
        done(error);
    });
}

fn launch_app() {
    let dir = ui(|u| u.setup.as_ref().map(|s| s.options.dir.clone())).unwrap_or_default();
    let exe = wide(&dir.join(install::PROGRAM).to_string_lossy());
    let folder = wide(&dir.to_string_lossy());
    // SAFETY: NUL-ended strings.
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(exe.as_ptr()), PCWSTR::null(), PCWSTR(folder.as_ptr()), SW_SHOWNORMAL) };
}

fn browse_folder() {
    let c = controls();
    // SAFETY: the shell's folder dialog; the name it hands out is freed.
    unsafe {
        let Ok(dialog) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return };
        let flags = dialog.GetOptions().unwrap_or_default();
        let _ = dialog.SetOptions(flags | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(w!("Install Wavy-Flo into"));
        if dialog.Show(Some(c.window)).is_err() {
            return;
        }
        let Ok(item) = dialog.GetResult() else { return };
        let Ok(chosen) = item.GetDisplayName(SIGDN_FILESYSPATH) else { return };
        let mut folder = String::from_utf16_lossy(chosen.as_wide());
        CoTaskMemFree(Some(chosen.0 as *const _));
        // A folder of its own inside the one chosen, unless it already is one.
        let last = folder.rsplit('\\').next().unwrap_or("");
        if !last.eq_ignore_ascii_case("Wavy-Flo") {
            folder = format!("{}\\Wavy-Flo", folder.trim_end_matches('\\'));
        }
        set_text(c.path, &folder);
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn paint(window: HWND) {
    let (title_font, subtitle_font, online, update_mode, version) = ui(|u| {
        let s = u.setup.as_ref();
        (
            u.title,
            u.subtitle,
            s.is_some_and(|s| s.online),
            s.is_some_and(|s| s.update_mode),
            s.and_then(|s| s.payload.as_ref()).map_or(String::new(), |p| p.version.clone()),
        )
    });
    // SAFETY: painting between BeginPaint and EndPaint; brushes deleted after.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc: HDC = BeginPaint(window, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        FillRect(dc, &client, GetSysColorBrush(COLOR_WINDOW));
        // The band at the top: the name, the version, and a line of the accent.
        let band = RECT { left: 0, top: 0, right: client.right, bottom: scaled(86) };
        let dark = CreateSolidBrush(rgb(22, 24, 32));
        FillRect(dc, &band, dark);
        let _ = DeleteObject(dark.into());
        let accent = RECT { left: 0, top: band.bottom - scaled(3), right: client.right, bottom: band.bottom };
        let teal = CreateSolidBrush(rgb(0, 212, 160));
        FillRect(dc, &accent, teal);
        let _ = DeleteObject(teal.into());
        SetBkMode(dc, TRANSPARENT);
        SelectObject(dc, HGDIOBJ::from(title_font));
        SetTextColor(dc, rgb(78, 224, 181));
        let mut t = RECT { left: scaled(24), top: scaled(14), right: client.right - scaled(24), bottom: scaled(52) };
        let mut name: Vec<u16> = "Wavy-Flo".encode_utf16().collect();
        DrawTextW(dc, &mut name, &mut t, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
        SelectObject(dc, HGDIOBJ::from(subtitle_font));
        SetTextColor(dc, rgb(174, 180, 196));
        let mut st = RECT { left: scaled(26), top: scaled(50), right: client.right - scaled(24), bottom: scaled(76) };
        let sub = if online {
            "Installer \u{00B7} always installs the newest version".to_string()
        } else if update_mode {
            format!("Updating to version {version}")
        } else {
            format!("Setup \u{00B7} version {version}")
        };
        let mut sub: Vec<u16> = sub.encode_utf16().collect();
        DrawTextW(dc, &mut sub, &mut st, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
        let _ = EndPaint(window, &ps);
    }
}

fn done_installing(window: HWND) {
    let error = std::mem::take(&mut told().error);
    let c = controls();
    let update_mode = ui(|u| {
        u.finished = true;
        u.setup.as_ref().is_some_and(|s| s.update_mode)
    });
    if !error.is_empty() {
        ui(|u| {
            u.installing = false;
            u.finished = false;
        });
        set_text(c.status, "Not installed.");
        warn(window, &error, MB_ICONERROR);
        if update_mode {
            // SAFETY: our window.
            let _ = unsafe { DestroyWindow(window) };
            return;
        }
        enable_choices(true);
        return;
    }
    send(c.progress, PBM_SETPOS, 1000, 0);
    if update_mode {
        set_text(c.status, "Updated. Opening Wavy-Flo...");
        launch_app();
        // SAFETY: our window.
        unsafe { SetTimer(Some(window), 1, 900, None) };
        return;
    }
    set_text(c.status, "Wavy-Flo is installed. Find it in the Start menu, or search for \"Wavy-Flo\".");
    // SAFETY: controls of ours.
    unsafe {
        let _ = ShowWindow(c.launch, SW_SHOW);
    }
    set_text(c.install, "Finish");
    // SAFETY: controls of ours.
    unsafe {
        let _ = EnableWindow(c.install, true);
        let _ = EnableWindow(c.cancel, false);
    }
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_CTLCOLORSTATIC => {
            let dc = HDC(wparam.0 as *mut _);
            // SAFETY: the device context the static control hands over.
            unsafe {
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, rgb(40, 44, 56));
                return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize);
            }
        }
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_COMMAND => match wparam.0 & 0xFFFF {
            ID_BROWSE => {
                browse_folder();
                return LRESULT(0);
            }
            ID_INSTALL => {
                if ui(|u| u.finished) {
                    if checked(controls().launch) {
                        launch_app();
                    }
                    // SAFETY: our window.
                    let _ = unsafe { DestroyWindow(window) };
                } else {
                    start_install();
                }
                return LRESULT(0);
            }
            ID_CANCEL => {
                if ui(|u| !u.installing || u.finished) {
                    // SAFETY: our window.
                    let _ = unsafe { DestroyWindow(window) };
                }
                return LRESULT(0);
            }
            _ => {}
        },
        PROGRESS_MESSAGE => {
            let (fraction, current) = {
                let t = told();
                (t.fraction, t.current.clone())
            };
            let c = controls();
            send(c.progress, PBM_SETPOS, (fraction * 1000.0) as usize, 0);
            set_text(c.status, &current);
            return LRESULT(0);
        }
        DONE_MESSAGE => {
            done_installing(window);
            return LRESULT(0);
        }
        // A newer Setup has taken over; it has its own window.
        HANDED_OVER_MESSAGE => {
            ui(|u| u.finished = true);
            // SAFETY: our window.
            let _ = unsafe { DestroyWindow(window) };
            return LRESULT(0);
        }
        WM_TIMER => {
            // SAFETY: our window.
            let _ = unsafe { DestroyWindow(window) };
            return LRESULT(0);
        }
        WM_CLOSE => {
            if ui(|u| u.installing && !u.finished) {
                return LRESULT(0); // not halfway through
            }
            // SAFETY: our window.
            let _ = unsafe { DestroyWindow(window) };
            return LRESULT(0);
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: the default handling of a message of ours.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn control(class: PCWSTR, text: &str, style: u32, rect: (i32, i32, i32, i32), id: usize) -> HWND {
    let (x, y, w_, h) = rect;
    let (parent, font) = ui(|u| (u.controls.window, u.font));
    let text = wide(text);
    // SAFETY: a child of our window, its text NUL-ended.
    unsafe {
        let instance = GetModuleHandleW(None).ok().map(HINSTANCE::from);
        let made = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            scaled(x),
            scaled(y),
            scaled(w_),
            scaled(h),
            Some(parent),
            Some(HMENU(id as *mut _)),
            instance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(made, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        made
    }
}

fn set_checked(control: HWND, on: bool) {
    send(control, BM_SETCHECK, usize::from(on), 0);
}

/// The window, until it closes: 0 when installed (or handed over), else 1.
pub fn run(setup: Setup) -> i32 {
    let update_mode = setup.update_mode;
    let start_at_once = setup.start_at_once;
    let online = setup.online;
    let dir = setup.options.dir.to_string_lossy().into_owned();
    let (desktop, associate) = (setup.options.desktop, setup.options.associate);
    ui(|u| u.setup = Some(setup));
    // SAFETY: a window class and window of our own, then its message loop.
    unsafe {
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES };
        let _ = InitCommonControlsEx(&icc);
        let instance = GetModuleHandleW(None).ok().map(HINSTANCE::from).unwrap_or_default();
        let class = w!("WavyFloSetup");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(instance), PCWSTR(101 as *const u16)).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        ui(|u| u.dpi = GetDpiForSystem() as i32);
        let (width, height) = (scaled(560), if update_mode { scaled(230) } else { scaled(360) });
        let mut frame = RECT { left: 0, top: 0, right: width, bottom: height };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), ui(|u| u.dpi) as u32);
        let (fw, fh) = (frame.right - frame.left, frame.bottom - frame.top);
        let title = if update_mode {
            w!("Updating Wavy-Flo")
        } else if online {
            w!("Wavy-Flo Installer")
        } else {
            w!("Wavy-Flo Setup")
        };
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            title,
            style,
            (GetSystemMetrics(SM_CXSCREEN) - fw) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - fh) / 2,
            fw,
            fh,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap_or_default();
        let mut metrics = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, metrics.cbSize, Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()), 0, ui(|u| u.dpi) as u32);
        let font = CreateFontIndirectW(&metrics.lfMessageFont);
        let mut big = metrics.lfMessageFont;
        big.lfHeight = -scaled(28);
        big.lfWeight = FW_BOLD.0 as i32;
        let mut caption = metrics.lfMessageFont;
        caption.lfHeight = -scaled(14);
        ui(|u| {
            u.controls.window = window;
            u.font = font;
            u.title = CreateFontIndirectW(&big);
            u.subtitle = CreateFontIndirectW(&caption);
        });
        let smooth = PBS_SMOOTH;
        let path_style = WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
        let box_style = WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32;
        let push = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        let status_style = SS_LEFTNOWORDWRAP | SS_PATHELLIPSIS;
        let mut c = Controls { window, ..Controls::default() };
        if update_mode {
            c.progress = control(PROGRESS_CLASSW, "", smooth, (24, 112, 512, 14), ID_PROGRESS);
            c.status = control(w!("STATIC"), "", status_style, (24, 136, 512, 20), ID_STATUS);
            send(c.progress, PBM_SETRANGE32, 0, 1000);
            // Out of sight: the controls the install reads and the buttons it greys out.
            c.path = control(w!("EDIT"), &dir, 0, (0, 0, 0, 0), ID_PATH);
            let _ = ShowWindow(c.path, SW_HIDE);
            let hidden = || {
                let made = control(w!("BUTTON"), "", BS_AUTOCHECKBOX as u32, (0, 0, 0, 0), 0);
                let _ = ShowWindow(made, SW_HIDE);
                made
            };
            c.browse = hidden();
            c.desktop = hidden();
            c.associate = hidden();
            c.install = hidden();
            c.cancel = hidden();
            c.launch = hidden();
            set_checked(c.desktop, desktop);
            set_checked(c.associate, associate);
        } else {
            control(w!("STATIC"), "Install Wavy-Flo into:", 0, (24, 104, 512, 18), 0);
            c.path = control(w!("EDIT"), &dir, path_style, (24, 126, 410, 26), ID_PATH);
            c.browse = control(w!("BUTTON"), "Browse...", push, (444, 125, 92, 28), ID_BROWSE);
            c.desktop = control(w!("BUTTON"), "Put a shortcut on the desktop", box_style, (24, 168, 512, 22), ID_DESKTOP);
            c.associate = control(w!("BUTTON"), "Open .wavyflo projects with Wavy-Flo", box_style, (24, 194, 512, 22), ID_ASSOCIATE);
            set_checked(c.desktop, desktop);
            set_checked(c.associate, true);
            c.progress = control(PROGRESS_CLASSW, "", smooth, (24, 236, 512, 14), ID_PROGRESS);
            c.status = control(w!("STATIC"), "", status_style, (24, 258, 512, 20), ID_STATUS);
            c.launch = control(w!("BUTTON"), "Open Wavy-Flo now", box_style, (24, 288, 300, 22), ID_LAUNCH);
            set_checked(c.launch, true);
            let _ = ShowWindow(c.progress, SW_HIDE);
            let _ = ShowWindow(c.status, SW_HIDE);
            let _ = ShowWindow(c.launch, SW_HIDE);
            send(c.progress, PBM_SETRANGE32, 0, 1000);
            c.cancel = control(w!("BUTTON"), "Cancel", push, (436, 318, 100, 30), ID_CANCEL);
            c.install = control(w!("BUTTON"), "Install", WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32, (326, 318, 100, 30), ID_INSTALL);
        }
        ui(|u| u.controls = c);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
        if update_mode || start_at_once {
            start_install();
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let finished = ui(|u| u.finished);
    if told().error.is_empty() && finished {
        0
    } else {
        1
    }
}
