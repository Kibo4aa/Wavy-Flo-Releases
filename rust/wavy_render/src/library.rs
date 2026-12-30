//! A plugin's file opened and its functions found by name, as the system does
//! it. What is opened stays open: its functions are held for good.

use std::ffi::{c_char, c_void, CStr};
use std::path::Path;

#[derive(Clone, Copy)]
pub(crate) struct Library(*mut c_void);

#[cfg(windows)]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

#[cfg(unix)]
extern "C" {
    fn dlopen(name: *const c_char, how: i32) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

impl Library {
    #[cfg(windows)]
    pub(crate) fn open(path: &Path) -> Option<Library> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: a path, NUL-ended.
        let library = unsafe { LoadLibraryW(wide.as_ptr()) };
        (!library.is_null()).then_some(Library(library))
    }

    #[cfg(unix)]
    pub(crate) fn open(path: &Path) -> Option<Library> {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        const NOW: i32 = 2; // RTLD_NOW; its names stay its own (RTLD_LOCAL)
        const LOCAL: i32 = if cfg!(target_vendor = "apple") { 4 } else { 0 };
        // SAFETY: a path, NUL-ended.
        let library = unsafe { dlopen(name.as_ptr(), NOW | LOCAL) };
        (!library.is_null()).then_some(Library(library))
    }

    /// The function of that name, or null.
    pub(crate) fn find(self, name: &CStr) -> *mut c_void {
        #[cfg(windows)]
        // SAFETY: looked up by name in a library that stays open.
        unsafe {
            GetProcAddress(self.0, name.as_ptr())
        }
        #[cfg(unix)]
        // SAFETY: as above.
        unsafe {
            dlsym(self.0, name.as_ptr())
        }
    }
}
