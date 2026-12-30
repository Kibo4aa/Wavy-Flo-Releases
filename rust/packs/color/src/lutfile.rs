//! The file side of LUT Look (Wavy-Color): asking the person for a .cube file
//! and reading it (plugins/lut_file.cpp). Kept apart from the colour maths so
//! the system's declarations stay out of it.

use std::io::Read;

/// Asks the person for a .cube file; its path in UTF-8. None when they chose
/// none. With WAVY_LUT_FILE set (the self-tests, scripts) takes that one.
pub fn choose() -> Option<String> {
    // Set for the self-tests and for scripts: the file to take without asking.
    // Read from the process's own block, which every runtime in it shares.
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if let Some(given) = std::env::var_os("WAVY_LUT_FILE") {
            let length = given.encode_wide().count();
            if length > 0 && length < 4096 {
                let path = given.to_string_lossy().into_owned();
                return if path.is_empty() { None } else { Some(path) };
            }
        }
        dialog::ask()
    }
    #[cfg(not(windows))]
    {
        match std::env::var("WAVY_LUT_FILE") {
            Ok(given) if !given.is_empty() => Some(given),
            _ => None,
        }
    }
}

/// The whole file at `path` (UTF-8), or None when it cannot be read or is
/// bigger than `most` bytes.
pub fn read(path: &str, most: usize) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; 65536];
    loop {
        match file.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(got) => {
                bytes.extend_from_slice(&buffer[..got]);
                if bytes.len() > most {
                    return None;
                }
            }
        }
    }
    Some(bytes)
}

#[cfg(windows)]
mod dialog {
    use std::ffi::c_void;

    #[repr(C)]
    struct OpenFileName {
        struct_size: u32,
        owner: isize,
        instance: isize,
        filter: *const u16,
        custom_filter: *mut u16,
        custom_filter_count: u32,
        filter_index: u32,
        file: *mut u16,
        file_capacity: u32,
        file_title: *mut u16,
        file_title_capacity: u32,
        initial_directory: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        default_extension: *const u16,
        custom_data: isize,
        hook: *const c_void,
        template_name: *const u16,
        reserved: *mut c_void,
        reserved_dword: u32,
        flags_ex: u32,
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(open: *mut OpenFileName) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *const c_void, co_init: u32) -> i32;
        fn CoUninitialize();
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn Sleep(milliseconds: u32);
    }

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
    const OFN_HIDEREADONLY: u32 = 0x4;
    const OFN_NOCHANGEDIR: u32 = 0x8;
    const OFN_PATHMUSTEXIST: u32 = 0x800;
    const OFN_FILEMUSTEXIST: u32 = 0x1000;
    const OFN_EXPLORER: u32 = 0x80000;

    /// The dialog on a thread of its own, set up for the shell's windows: the
    /// host calls from a worker whose COM may already be set otherwise.
    pub fn ask() -> Option<String> {
        std::thread::spawn(|| {
            // SAFETY: plain calls into the system, each given what it asks for.
            unsafe {
                let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                // The host puts up a note that it is waiting as this starts. The dialog
                // sits on whichever of the program's windows is in front once that note
                // is up (its thread keeps its messages flowing meanwhile), so the
                // question is never hidden behind the note.
                let ours = |window: isize| {
                    let mut process = 0u32;
                    if window != 0 {
                        GetWindowThreadProcessId(window, &mut process);
                    }
                    window != 0 && process == GetCurrentProcessId()
                };
                let first = GetForegroundWindow();
                let mut owner = if ours(first) { first } else { 0 };
                for _ in 0..30 {
                    let now = GetForegroundWindow();
                    if now != first && ours(now) {
                        owner = now;
                        break;
                    }
                    Sleep(20);
                }
                let mut file = [0u16; 4096];
                let filter: Vec<u16> = "Cube LUT (*.cube)\0*.cube;*.CUBE\0All files (*.*)\0*.*\0\0".encode_utf16().collect();
                let title: Vec<u16> = "Load a .cube LUT\0".encode_utf16().collect();
                let mut open: OpenFileName = std::mem::zeroed();
                open.struct_size = std::mem::size_of::<OpenFileName>() as u32;
                open.owner = owner;
                open.filter = filter.as_ptr();
                open.file = file.as_mut_ptr();
                open.file_capacity = file.len() as u32;
                open.title = title.as_ptr();
                open.flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_EXPLORER;
                let mut chosen = None;
                if GetOpenFileNameW(&mut open) != 0 {
                    let length = file.iter().position(|&c| c == 0).unwrap_or(file.len());
                    let path = String::from_utf16_lossy(&file[..length]);
                    if !path.is_empty() {
                        chosen = Some(path);
                    }
                }
                if com >= 0 {
                    CoUninitialize();
                }
                chosen
            }
        })
        .join()
        .ok()
        .flatten()
    }
}
