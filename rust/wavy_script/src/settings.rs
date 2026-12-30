//! What scripts keep between runs (app.settings, wavy.settings), and the
//! program itself: in the registry where Qt's QSettings("Wavy-Flo", "Wavy-Flo")
//! kept it, a script's under Scripts/<section>/<key>, so what was kept before
//! is found again. Where there is no registry, in a file (kept.rs), asked in
//! the same way.

#[cfg(not(windows))]
use crate::kept as reg;
use crate::value::{number_text, V};

#[cfg(windows)]
mod reg {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE,
        REG_DWORD, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE, REG_QWORD, REG_SZ, REG_VALUE_TYPE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub enum Raw {
        Text(String),
        Texts(Vec<String>),
        Dword(u32),
        Qword(u64),
        Other,
    }

    fn open(root: HKEY, path: &str, write: bool) -> Option<HKEY> {
        let path = wide(path);
        let mut key = HKEY::default();
        // SAFETY: the registry's own calls, with buffers that outlive them.
        let status = unsafe {
            if write {
                RegCreateKeyExW(root, PCWSTR(path.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE | KEY_READ, None, &mut key, None)
            } else {
                RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key)
            }
        };
        (status == ERROR_SUCCESS).then_some(key)
    }

    fn read_from(root: HKEY, path: &str, name: &str) -> Option<Raw> {
        let key = open(root, path, false)?;
        let name = wide(name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut size = 0u32;
        // SAFETY: as above; the first call asks the size, the second reads.
        let raw = unsafe {
            let first = RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, Some(&mut kind), None, Some(&mut size));
            if first != ERROR_SUCCESS {
                let _ = RegCloseKey(key);
                return None;
            }
            let mut data = vec![0u8; size as usize + 2];
            let second = RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut size));
            let _ = RegCloseKey(key);
            if second != ERROR_SUCCESS {
                return None;
            }
            data.truncate(size as usize);
            data
        };
        let units: Vec<u16> = raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        Some(match kind {
            REG_SZ => Raw::Text(String::from_utf16_lossy(units.split(|&u| u == 0).next().unwrap_or(&[]))),
            REG_MULTI_SZ => Raw::Texts(units.split(|&u| u == 0).filter(|p| !p.is_empty()).map(String::from_utf16_lossy).collect()),
            REG_DWORD if raw.len() >= 4 => Raw::Dword(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
            REG_QWORD if raw.len() >= 8 => Raw::Qword(u64::from_le_bytes(raw[..8].try_into().unwrap_or([0; 8]))),
            _ => Raw::Other,
        })
    }

    pub fn read(path: &str, name: &str) -> Option<Raw> {
        read_from(HKEY_CURRENT_USER, path, name)
    }

    pub fn read_machine(path: &str, name: &str) -> Option<Raw> {
        read_from(HKEY_LOCAL_MACHINE, path, name)
    }

    /// A key and all under it, gone.
    pub fn remove_tree(path: &str) {
        let path = wide(path);
        // SAFETY: the registry's own call, with text that outlives it.
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()));
        }
    }

    pub fn write(path: &str, name: &str, value: &Raw) -> bool {
        let Some(key) = open(HKEY_CURRENT_USER, path, true) else { return false };
        let name = wide(name);
        let (kind, data): (REG_VALUE_TYPE, Vec<u8>) = match value {
            Raw::Text(t) => (REG_SZ, wide(t).iter().flat_map(|u| u.to_le_bytes()).collect()),
            Raw::Texts(list) => {
                let mut units: Vec<u16> = Vec::new();
                for t in list {
                    units.extend(t.encode_utf16());
                    units.push(0);
                }
                units.push(0);
                (REG_MULTI_SZ, units.iter().flat_map(|u| u.to_le_bytes()).collect())
            }
            Raw::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
            Raw::Qword(q) => (REG_QWORD, q.to_le_bytes().to_vec()),
            Raw::Other => return false,
        };
        // SAFETY: as above.
        unsafe {
            let status = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, kind, Some(&data));
            let _ = RegCloseKey(key);
            status == ERROR_SUCCESS
        }
    }
}

const APP: &str = r"Software\Wavy-Flo\Wavy-Flo";
const BASE: &str = r"Software\Wavy-Flo\Wavy-Flo\Scripts";

fn place(base: &str, section: &str, key: &str) -> (String, String) {
    let full = format!("{section}/{key}");
    let mut parts: Vec<&str> = full.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let name = parts.pop().unwrap_or("").to_string();
    let mut path = base.to_string();
    for p in parts {
        path.push('\\');
        path.push_str(p);
    }
    (path, name)
}

/// settingGet: undefined when it was never set.
pub fn get(section: &str, key: &str) -> V {
    value_in(BASE, section, key)
}

/// One of the program's own settings, where the C++ kept it with QSettings
/// ("section/key" under the program's key; "" for one with no section).
pub fn app_get(section: &str, key: &str) -> V {
    value_in(APP, section, key)
}

fn value_in(base: &str, section: &str, key: &str) -> V {
    let (path, name) = place(base, section, key);
    match reg::read(&path, &name) {
        Some(reg::Raw::Text(t)) => {
            if let Some(json) = t.strip_prefix("@Json(").and_then(|r| r.strip_suffix(')')) {
                let doc = wavy_core::json::parse(json.as_bytes());
                return V::from_json(&wavy_core::project::Json::read(&doc, doc.root()));
            }
            V::from(t.strip_prefix('@').filter(|r| r.starts_with('@')).map_or(t.clone(), str::to_string))
        }
        Some(reg::Raw::Texts(list)) => V::List(list.into_iter().map(V::from).collect()),
        Some(reg::Raw::Dword(d)) => V::Int(d as i32),
        Some(reg::Raw::Qword(q)) => V::Num(q as i64 as f64),
        Some(reg::Raw::Other) | None => V::Undef,
    }
}

pub fn have(section: &str, key: &str) -> bool {
    kept_in(BASE, section, key)
}

/// Whether the program has that setting of its own.
pub fn app_have(section: &str, key: &str) -> bool {
    kept_in(APP, section, key)
}

fn kept_in(base: &str, section: &str, key: &str) -> bool {
    let (path, name) = place(base, section, key);
    reg::read(&path, &name).is_some()
}

/// settingSet: text as text, whole numbers as numbers, the rest as Qt
/// writes them (true, 0.5); arrays and objects as JSON.
pub fn set(section: &str, key: &str, value: &V) {
    write_in(BASE, section, key, value);
}

/// One of the program's own settings, kept as QSettings kept it.
pub fn app_set(section: &str, key: &str, value: &V) {
    write_in(APP, section, key, value);
}

fn write_in(base: &str, section: &str, key: &str, value: &V) {
    let (path, name) = place(base, section, key);
    let raw = match value {
        V::Str(s) => {
            let t = s.to_string();
            reg::Raw::Text(if t.starts_with('@') { format!("@{t}") } else { t })
        }
        V::Int(n) => reg::Raw::Dword(*n as u32),
        V::Num(d) => reg::Raw::Text(number_text(*d)),
        V::Bool(b) => reg::Raw::Text(b.to_string()),
        V::Undef | V::Null => reg::Raw::Text(String::new()),
        V::List(items) if items.iter().all(|v| matches!(v, V::Str(_))) && !items.is_empty() => {
            reg::Raw::Texts(items.iter().map(V::string).collect())
        }
        other => {
            let mut out = Vec::new();
            match other.to_json() {
                wavy_core::project::Json::Object(o) => wavy_core::project::value::write_object_text(&o, true, &mut out),
                wavy_core::project::Json::Array(a) => wavy_core::project::value::write_array_text(&a, true, &mut out),
                _ => {}
            }
            reg::Raw::Text(format!("@Json({})", String::from_utf8_lossy(&out)))
        }
    };
    reg::write(&path, &name, &raw);
}

/// What Android says of itself by such a name ("ro.build.version.release"); nothing where
/// it knows none.
#[cfg(target_os = "android")]
pub fn property(name: &std::ffi::CStr) -> String {
    extern "C" {
        fn __system_property_get(name: *const std::ffi::c_char, into: *mut u8) -> i32;
    }
    let mut value = [0u8; 92];
    // SAFETY: a name that ends, and as much room as any property has (PROP_VALUE_MAX).
    let length = unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) };
    String::from_utf8_lossy(&value[..length.clamp(0, 91) as usize]).into_owned()
}

/// QSysInfo::prettyProductName and the processor: "Windows 11 Version 24H2 (x86_64)",
/// "macOS 15.8 (arm64)".
pub fn os_name() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    };
    #[cfg(windows)]
    {
        let path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let text = |name: &str| match reg::read_machine(path, name) {
            Some(reg::Raw::Text(t)) => t,
            _ => String::new(),
        };
        let build: u32 = text("CurrentBuildNumber").parse().unwrap_or(0);
        let version = if build >= 22000 { "11" } else { "10" };
        let display = text("DisplayVersion");
        let name = if display.is_empty() { format!("Windows {version}") } else { format!("Windows {version} Version {display}") };
        format!("{name} ({arch})")
    }
    #[cfg(target_os = "android")]
    {
        format!("Android {} ({arch})", property(c"ro.build.version.release"))
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        // A Mac says it in a file of its own: <key>ProductVersion</key> <string>15.8</string>.
        let said = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
        let version = said.split_once("<key>ProductVersion</key>").and_then(|(_, rest)| rest.split_once("<string>")).and_then(|(_, rest)| rest.split_once("</string>"));
        match version {
            Some((version, _)) if cfg!(target_os = "macos") => format!("macOS {version} ({arch})"),
            Some((version, _)) if cfg!(target_os = "ios") => format!("iPadOS {version} ({arch})"),
            _ => format!("{} ({arch})", std::env::consts::OS),
        }
    }
}

/// A section of the scripts' settings taken away whole (the self-tests clean up after themselves).
pub fn remove(section: &str) {
    let (path, _) = place(BASE, section, "x");
    reg::remove_tree(&path);
}

/// A whole number the program keeps among its own settings, as "group/name"
/// (QSettings writes an int as a DWORD; text holding a number reads too).
pub fn app_int(group: &str, name: &str) -> Option<i64> {
    match reg::read(&format!("{APP}\\{group}"), name)? {
        reg::Raw::Dword(d) => Some(i64::from(d as i32)),
        reg::Raw::Qword(q) => Some(q as i64),
        reg::Raw::Text(t) => t.trim().parse().ok(),
        _ => None,
    }
}

/// A yes or no the program keeps among its own settings (QSettings writes a
/// bool as the text "true" or "false"), as "group/name".
pub fn app_bool(group: &str, name: &str) -> Option<bool> {
    match reg::read(&format!("{APP}\\{group}"), name)? {
        reg::Raw::Dword(d) => Some(d != 0),
        reg::Raw::Qword(q) => Some(q != 0),
        reg::Raw::Text(t) => match t.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// A long number the program keeps (a qint64 of QSettings): a QWORD, or text
/// holding one.
pub fn app_long(group: &str, name: &str) -> Option<i64> {
    app_int(group, name)
}

pub fn set_app_long(group: &str, name: &str, value: i64) -> bool {
    reg::write(&format!("{APP}\\{group}"), name, &reg::Raw::Qword(value as u64))
}

pub fn set_app_int(group: &str, name: &str, value: i64) -> bool {
    reg::write(&format!("{APP}\\{group}"), name, &reg::Raw::Dword(value as i32 as u32))
}

/// A QByteArray the program keeps among its own settings (QSettings writes
/// it as "@ByteArray(...)", a byte to a character).
pub fn app_bytes(name: &str) -> Option<Vec<u8>> {
    match reg::read(APP, name) {
        Some(reg::Raw::Text(t)) => {
            let inner = t.strip_prefix("@ByteArray(").and_then(|r| r.strip_suffix(')')).unwrap_or(&t);
            Some(inner.chars().map(|c| c as u32 as u8).collect())
        }
        _ => None,
    }
}

pub fn set_app_bytes(name: &str, bytes: &[u8]) -> bool {
    let text: String = bytes.iter().map(|&b| char::from(b)).collect();
    reg::write(APP, name, &reg::Raw::Text(format!("@ByteArray({text})")))
}

/// A list of the program's own settings (QSettings' QStringList), as "group/name".
pub fn list(group: &str, name: &str) -> Vec<String> {
    match reg::read(&format!("{APP}\\{group}"), name) {
        Some(reg::Raw::Texts(list)) => list,
        Some(reg::Raw::Text(t)) if !t.is_empty() => vec![t],
        _ => Vec::new(),
    }
}

pub fn set_list(group: &str, name: &str, values: &[String]) {
    reg::write(&format!("{APP}\\{group}"), name, &reg::Raw::Texts(values.to_vec()));
}
