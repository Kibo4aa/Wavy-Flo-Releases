//! The registry values Setup reads and writes, all under HKEY_CURRENT_USER.

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

use crate::wide;

fn name_pointer(name: &Option<Vec<u16>>) -> PCWSTR {
    name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()))
}

/// A text value (`name` None: the key's own value).
pub fn string(key: &str, name: Option<&str>) -> Option<String> {
    let (key, name) = (wide(key), name.map(wide));
    let mut buffer = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: the buffer and its size in bytes.
    let got = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), name_pointer(&name), RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)) };
    (got == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(0)]))
}

pub fn dword(key: &str, name: &str) -> Option<u32> {
    let (key, name) = (wide(key), wide(name));
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: four bytes and their size.
    let got = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size))
    };
    (got == ERROR_SUCCESS).then_some(value)
}

fn write(key: &str, name: Option<&str>, kind: REG_VALUE_TYPE, data: &[u8]) {
    let (key, name) = (wide(key), name.map(wide));
    let mut handle = HKEY::default();
    // SAFETY: the key's name, a handle to fill, then the value's bytes.
    unsafe {
        if RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut handle, None) != ERROR_SUCCESS {
            return;
        }
        let _ = RegSetValueExW(handle, name_pointer(&name), None, kind, Some(data));
        let _ = RegCloseKey(handle);
    }
}

pub fn set(key: &str, name: Option<&str>, value: &str) {
    let bytes: Vec<u8> = wide(value).iter().flat_map(|c| c.to_le_bytes()).collect();
    write(key, name, REG_SZ, &bytes);
}

pub fn set_dword(key: &str, name: &str, value: u32) {
    write(key, Some(name), REG_DWORD, &value.to_le_bytes());
}

pub fn delete_tree(key: &str) {
    let key = wide(key);
    // SAFETY: the key's name.
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
}
