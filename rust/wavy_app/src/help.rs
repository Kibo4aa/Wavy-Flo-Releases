//! The Help menu (main.cpp's, updater.cpp, report_dialog.cpp): Check for
//! Updates and Update Address, the FFmpeg licences, Report a Problem and
//! About Wavy-Flo.
//!
//! Updates: Wavy-Flo asks one address whether a newer version is out -- a
//! GitHub release, a small JSON file of one's own, or a list of versions --
//! quietly as it opens, out loud from the menu. Found quietly for a copy the
//! .msi installed, the newer one is downloaded unseen and checked, then a
//! small window says it is ready: Restart & Update, or it goes in as
//! Wavy-Flo closes -- Windows Installer working out of sight (no wizard, no
//! progress window of its own), a small window of Wavy-Flo's saying so, and
//! Wavy-Flo opened again after a Restart & Update. The first time a newer
//! version opens it says so, once. From the menu (or for other copies) the
//! Update panel shows what is new, downloads it and puts it in place the same
//! way (its Setup run, or a zip unpacked over this folder by a small script).
//!
//! A report goes to the team's report channel, a webhook given when the
//! program is built (the WAVY_REPORT_WEBHOOK environment variable, which the
//! Qt build read from report-webhook.txt); a copy built without one says so.

use crate::modal::ShowModal as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, RichText};
use wavy_core::project::Json;
use wavy_script::V;

use crate::app::State;
use crate::theme;

/// The version this build is.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where updates are asked for when no other address is set: Wavy-Flo's own
/// releases, the C++ program's and since 0.57.0 this one's too
/// (installer/publish_release.py). While the latest there is still the C++
/// program's, it is older than any of these, and nothing is offered. (Versions
/// up to 0.57.0 ask Wavy-Flo-RS-Releases.)
pub const DEFAULT_SOURCE: &str = "https://api.github.com/repos/Kibo4aa/Wavy-Flo-Releases/releases/latest";

/// What to download there, for About's Downloads: not the latest release, which
/// may be the C++ program's.
pub const DOWNLOADS: &str = "https://github.com/Kibo4aa/Wavy-Flo-Releases#download-and-install";

/// A version's own page there, with what is new in it: this and the version.
const WHAT_IS_NEW: &str = "https://github.com/Kibo4aa/Wavy-Flo-Releases/releases/tag/v";

/// The installer's UpgradeCode (installer/make_msi.py, which never changes
/// it): how a copy knows it was installed from Wavy-Flo RS's .msi.
#[cfg_attr(not(windows), allow(dead_code))]
pub const MSI_UPGRADE_CODE: &str = "{0ACF0F04-C1D1-4BFD-A498-510E3B6FC7C4}";

/// How this copy came to be here, which says what updates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// By Wavy-Flo Setup: its Setup, run to update this folder.
    Setup,
    /// From Wavy-Flo RS's .msi: the newer .msi, installed over it.
    Msi,
    /// Unpacked, or run where it was built: a zip unpacked over it.
    Loose,
    /// On a Mac: what is made for one, shown in its folder once it is here.
    /// (Never a .zip: the copies on Windows take the first a release has.)
    Mac,
}

impl Installed {
    /// A release's downloads in the order they update such a copy.
    fn order(self) -> [&'static str; 3] {
        match self {
            Installed::Msi => [".msi", ".zip", ".exe"],
            Installed::Setup => [".exe", ".zip", ".msi"],
            Installed::Loose => [".zip", ".exe", ".msi"],
            Installed::Mac => [".dmg", ".pkg", ".tar.gz"],
        }
    }

    /// Whether a download of this name, or at this address, is of any use to
    /// such a copy.
    fn takes(self, name: &str) -> bool {
        let name = name.split(['?', '#']).next().unwrap_or("").to_lowercase();
        self != Installed::Mac || self.order().iter().any(|ending| name.ends_with(ending))
    }
}

/// How this copy came to be here: the .msi's install of it first, then
/// Setup's, else neither.
fn installed() -> Installed {
    if cfg!(target_os = "macos") {
        return Installed::Mac;
    }
    if installed_with_msi() {
        Installed::Msi
    } else if installed_with_setup() {
        Installed::Setup
    } else {
        Installed::Loose
    }
}

const CREDITS: &str = include_str!("../../../CREDITS.md");
const FFMPEG: &str = include_str!("../../../third_party/FFMPEG.md");
const ICON: &[u8] = include_bytes!("../../../resources/wavy-flo.png");

/// The Help menu's windows.
#[derive(Default)]
pub struct Help {
    about: bool,
    licences: bool,
    icon: Option<egui::TextureHandle>,
    /// Update Address: the text being typed.
    address: Option<String>,
    /// A check under way: quietly or out loud.
    check: Option<(mpsc::Receiver<Result<(i32, Vec<u8>, String), String>>, bool)>,
    started: bool,
    /// A word to show: title and text.
    message: Option<(String, String)>,
    panel: Option<Panel>,
    report: Option<Report>,
    /// The version Wavy-Flo was just updated to, said once as it opens.
    updated: Option<String>,
}

// ---- Versions and what an address says -----------------------------------------------

/// compareVersions: "0.9" before "0.10", "v1.2" the same as "1.2.0", a
/// piece read for the digits it starts with ("0.25-beta" is 0.25).
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| -> Vec<u64> {
        let v = v.trim();
        let v = v.strip_prefix(['v', 'V']).unwrap_or(v);
        v.split('.').map(|piece| piece.chars().take_while(char::is_ascii_digit).fold(0u64, |n, c| n.saturating_mul(10).saturating_add(u64::from(c as u8 - b'0')))).collect()
    };
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p.cmp(&q);
        }
    }
    std::cmp::Ordering::Equal
}

/// A version to download, as an address told of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub file_name: String,
    /// Empty when the address gives none.
    pub sha256: String,
    pub size: u64,
}

fn text_of(o: &wavy_core::project::Object, key: &str) -> String {
    o.get(key).map(|v| v.to_text().to_string()).unwrap_or_default()
}

/// A run of 64 hexadecimal digits after "sha256" or "sha-256" in the
/// notes, with at most 40 other characters between (the checksum written in
/// a release's notes).
fn written_checksum(notes: &str) -> Option<String> {
    let lower = notes.to_lowercase();
    let b = lower.as_bytes();
    let mut from = 0;
    while let Some(at) = lower[from..].find("sha").map(|i| i + from) {
        from = at + 3;
        let mut i = at + 3;
        if b.get(i) == Some(&b'-') {
            i += 1;
        }
        if !lower[i..].starts_with("256") {
            continue;
        }
        i += 3;
        let mut skipped = 0;
        while i < b.len() && !b[i].is_ascii_hexdigit() && skipped < 40 {
            i += 1;
            skipped += 1;
        }
        if i + 64 <= b.len() && b[i..i + 64].iter().all(u8::is_ascii_hexdigit) {
            return Some(lower[i..i + 64].to_string());
        }
    }
    None
}

/// An address made whole against the one it was read from.
fn resolved(url: &str, from: &str) -> String {
    if url.contains("://") || from.is_empty() {
        return url.to_string();
    }
    if let Some(scheme_end) = from.find("://") {
        let host_end = from[scheme_end + 3..].find('/').map_or(from.len(), |i| i + scheme_end + 3);
        if url.starts_with('/') {
            return format!("{}{url}", &from[..host_end]);
        }
        let folder = from[..from.rfind('/').filter(|&i| i >= host_end).map_or(from.len(), |i| i + 1)].to_string();
        let folder = if folder.ends_with('/') { folder } else { format!("{folder}/") };
        return format!("{folder}{url}");
    }
    // A file here: beside it.
    Path::new(from).parent().map_or_else(|| url.to_string(), |p| p.join(url).to_string_lossy().into_owned())
}

/// parseUpdateManifest: what an address said, in any of its forms; none when
/// it says nothing usable.
pub fn parse_manifest(json: &[u8], from: &str, installed: Installed) -> Option<UpdateInfo> {
    let doc = wavy_core::json::parse(json);
    let Json::Object(mut o) = Json::read(&doc, doc.root()) else { return None };
    if o.is_empty() {
        return None;
    }
    // A list of every version: the newest of them that is not a preview.
    if let Some(list) = o.get("versions").and_then(Json::as_array) {
        let mut newest: Option<wavy_core::project::Object> = None;
        for entry in list.iter().filter_map(Json::as_object) {
            if entry.bool_or("preview", false) || text_of(entry, "url").is_empty() || !installed.takes(&text_of(entry, "url")) {
                continue;
            }
            if newest.as_ref().is_none_or(|n| compare_versions(&text_of(entry, "version"), &text_of(n, "version")).is_gt()) {
                newest = Some(entry.clone());
            }
        }
        o = newest?;
    }
    let mut info = UpdateInfo::default();
    if o.contains("tag_name") {
        // A GitHub release: what updates this copy best (Installed::order),
        // else whatever it carries first. A copy the .msi installed is
        // updated by the newer .msi; one Setup installed, by Setup; one
        // unpacked from a zip, from the zip.
        info.version = text_of(&o, "tag_name");
        info.notes = text_of(&o, "body");
        let assets: Vec<wavy_core::project::Object> = o.get("assets").and_then(Json::as_array).unwrap_or(&[]).iter().filter_map(|a| a.as_object().cloned()).collect();
        let chosen = installed
            .order()
            .iter()
            .find_map(|ending| assets.iter().find(|a| text_of(a, "name").to_lowercase().ends_with(ending)))
            .or_else(|| assets.first().filter(|a| installed.takes(&text_of(a, "name"))))
            .cloned()
            .unwrap_or_default();
        info.url = text_of(&chosen, "browser_download_url");
        info.file_name = text_of(&chosen, "name");
        info.size = chosen.get("size").map_or(0.0, |v| v.to_double(0.0)).max(0.0) as u64;
        // Its checksum: GitHub's own, or one written in the notes.
        let digest = text_of(&chosen, "digest");
        info.sha256 = match digest.strip_prefix("sha256:") {
            Some(d) => d.to_string(),
            None => written_checksum(&info.notes).unwrap_or_default(),
        };
    } else {
        info.version = text_of(&o, "version");
        info.notes = text_of(&o, "notes");
        info.url = text_of(&o, "url");
        info.sha256 = text_of(&o, "sha256");
        info.size = o.get("size").map_or(0.0, |v| v.to_double(0.0)).max(0.0) as u64;
        info.file_name = info.url.split(['?', '#']).next().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").to_string();
    }
    if let Some(v) = info.version.strip_prefix(['v', 'V']) {
        info.version = v.to_string();
    }
    if !installed.takes(&info.file_name) {
        info.url.clear();
    }
    if !info.url.is_empty() {
        info.url = resolved(&info.url, from);
    }
    if info.sha256.len() != 64 || !info.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        info.sha256.clear();
    }
    info.sha256 = info.sha256.to_lowercase();
    if info.file_name.is_empty() {
        info.file_name = format!("Wavy-Flo-{}.exe", info.version);
    }
    // Nothing in it that could reach outside the downloads folder.
    info.file_name = info.file_name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    // (On a Mac a version may be out that has nothing for it yet: its address
    // is then empty.)
    (!info.version.is_empty() && (!info.url.is_empty() || installed == Installed::Mac)).then_some(info)
}

/// Whether this copy is one Wavy-Flo RS's .msi installed: a product of its
/// UpgradeCode is installed here (its InstallLocation, which the .msi sets,
/// is this folder).
fn installed_with_msi() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "msi")]
        extern "system" {
            fn MsiEnumRelatedProductsW(upgrade: *const u16, reserved: u32, index: u32, product: *mut u16) -> u32;
            fn MsiGetProductInfoW(product: *const u16, property: *const u16, value: *mut u16, length: *mut u32) -> u32;
        }
        let Some(here) = wavy_core::place::folder() else { return false };
        let clean = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let (code, property) = (wide(MSI_UPGRADE_CODE), wide("InstallLocation"));
        for index in 0..16 {
            let mut product = [0u16; 39];
            // SAFETY: Windows Installer's own calls, each given a buffer of the
            // size it asks for (a product code is 38 characters and a NUL).
            if unsafe { MsiEnumRelatedProductsW(code.as_ptr(), 0, index, product.as_mut_ptr()) } != 0 {
                break;
            }
            let mut value = [0u16; 1024];
            let mut length = value.len() as u32;
            // SAFETY: as above; `length` is the buffer's size in characters.
            if unsafe { MsiGetProductInfoW(product.as_ptr(), property.as_ptr(), value.as_mut_ptr(), &mut length) } == 0 {
                let location = String::from_utf16_lossy(&value[..(length as usize).min(value.len())]);
                if !location.is_empty() && clean(&location) == clean(&here.to_string_lossy()) {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// installedWithSetup: whether this copy is the one Wavy-Flo Setup installed
/// (where Setup recorded it in Settings > Apps).
fn installed_with_setup() -> bool {
    let recorded = registry_text(false, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WavyFlo", "InstallLocation");
    let here = wavy_core::place::folder();
    match (recorded, here) {
        (Some(r), Some(h)) if !r.is_empty() => {
            let clean = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
            clean(&r) == clean(&h.to_string_lossy())
        }
        _ => false,
    }
}

/// A text value from the registry: the person's (HKEY_CURRENT_USER) or the
/// machine's.
fn registry_text(machine: bool, path: &str, name: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "advapi32")]
        extern "system" {
            fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
        }
        const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
        const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
        const RRF_RT_REG_SZ: u32 = 0x2;
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let (sub, value) = (wide(path), wide(name));
        let root = if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        let mut size = 0u32;
        // SAFETY: the registry's own call, asked the size first, then read
        // into a buffer that size.
        unsafe {
            if RegGetValueW(root, sub.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 || size == 0 {
                return None;
            }
            let mut buffer = vec![0u16; size as usize / 2 + 1];
            if RegGetValueW(root, sub.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size) != 0 {
                return None;
            }
            Some(String::from_utf16_lossy(buffer.split(|&u| u == 0).next().unwrap_or(&[])))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (machine, path, name);
        None
    }
}

/// updateSource: the address set in Help > Update Address, the
/// environment's WAVY_FLO_UPDATE_SOURCE (for testing), or the built-in one.
pub fn update_source() -> String {
    if let Some(env) = std::env::var("WAVY_FLO_UPDATE_SOURCE").ok().filter(|v| !v.is_empty()) {
        return env;
    }
    match wavy_script::settings::app_get("update", "source") {
        V::Str(t) if !t.to_string().trim().is_empty() => t.to_string().trim().to_string(),
        _ => DEFAULT_SOURCE.to_string(),
    }
}

fn kept_bool(section: &str, key: &str, default: bool) -> bool {
    match wavy_script::settings::app_get(section, key) {
        V::Bool(b) => b,
        V::Str(t) => t.to_string() == "true",
        V::Int(i) => i != 0,
        _ => default,
    }
}

/// Whether Wavy-Flo looks for updates as it opens. (An iPad's programs are renewed by the
/// system, Android's by whoever gave them.)
fn check_on_start() -> bool {
    !cfg!(any(target_os = "ios", target_os = "android")) && kept_bool("update", "onStart", true)
}

/// Asks an address -- on the web, or a file or folder here (a folder holds
/// versions.json): the status, what it said and where that was.
fn ask(source: &str) -> Result<(i32, Vec<u8>, String), String> {
    if source.contains("://") && !source.starts_with("file://") {
        let headers = vec![("Accept".to_string(), "application/vnd.github+json, application/json, */*".to_string())];
        return wavy_script::net::send("GET", source, &headers, &[], 30000).map(|(status, body)| (status, body, source.to_string()));
    }
    let path = PathBuf::from(source.trim_start_matches("file:///").trim_start_matches("file://"));
    let path = if path.is_dir() { path.join("versions.json") } else { path };
    std::fs::read(&path).map(|bytes| (200, bytes, path.to_string_lossy().into_owned())).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

// ---- The menu ---------------------------------------------------------------------------

/// Update Address...: where Wavy-Flo asks, to be typed.
pub fn ask_address(s: &mut State) {
    let now = update_source();
    s.help.address = Some(if now == DEFAULT_SOURCE { String::new() } else { now });
}

/// FFmpeg licenses...
pub fn show_licences(s: &mut State) {
    s.help.licences = true;
}

/// About Wavy-Flo.
pub fn show_about(s: &mut State) {
    s.help.about = true;
}

/// checkForUpdates: the address asked, beside the interface. Quietly (as
/// Wavy-Flo opens) nothing is said unless there is something newer, and a
/// version skipped stays skipped; from the menu it always says.
pub fn check_for_updates(s: &mut State, quiet: bool) {
    if s.help.check.is_some() {
        return;
    }
    let source = update_source();
    if source.trim().is_empty() {
        if !quiet {
            s.help.message = Some(("Wavy-Flo Update".into(), "No update address is set (Help > Update Address).".into()));
        }
        return;
    }
    let (send, receive) = mpsc::channel();
    s.help.check = Some((receive, quiet));
    std::thread::spawn(move || {
        let _ = send.send(ask(&source));
    });
}

// ---- Each frame -------------------------------------------------------------------------

/// The Help menu's windows, each frame; the quiet check as Wavy-Flo opens.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if !s.help.started {
        s.help.started = true;
        // Not for a picture taken or a check run: only a person's Wavy-Flo asks.
        let unattended = wavy_core::place::texts().iter().any(|a| a == "--screenshot" || a.contains("self-test") || a == "--run-script");
        if !unattended {
            note_updates(s);
        }
        if check_on_start() && !unattended {
            check_for_updates(s, true);
        }
    }
    if let Some((job, quiet)) = &s.help.check {
        let quiet = *quiet;
        if let Ok(answer) = job.try_recv() {
            s.help.check = None;
            answered(s, answer, quiet);
        } else {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
    about(ctx, s);
    licences(ctx, s);
    address(ctx, s);
    message(ctx, s);
    panel(ctx, s);
    updated_window(ctx, s);
    report_window(ctx, s);
}

fn answered(s: &mut State, answer: Result<(i32, Vec<u8>, String), String>, quiet: bool) {
    let say = |s: &mut State, text: String| {
        if !quiet {
            s.help.message = Some(("Wavy-Flo Update".into(), text));
        }
    };
    let source = update_source();
    let (status, body, from) = match answer {
        Err(why) => return say(s, format!("Could not ask for updates:\n{why}\n\n{source}")),
        Ok(got) => got,
    };
    if status == 404 {
        // Reached, but nothing published there yet: a new releases page.
        return say(s, format!("No version has been published yet. Wavy-Flo {VERSION} is what there is.\n\n{source}"));
    }
    if !(200..300).contains(&status) {
        return say(s, format!("Could not ask for updates:\nHTTP {status}\n\n{source}"));
    }
    let Some(info) = parse_manifest(&body, &from, installed()) else {
        return say(s, "The update address did not answer with a version to download.".into());
    };
    if compare_versions(&info.version, VERSION).is_le() {
        return say(s, format!("Wavy-Flo {VERSION} is the newest version."));
    }
    if info.url.is_empty() {
        return say(s, format!("Wavy-Flo {} is out, but there is no download of it for a Mac yet. You have {VERSION}.", info.version));
    }
    let skipped = matches!(wavy_script::settings::app_get("update", "skip"), V::Str(t) if t.to_string() == info.version);
    if quiet && skipped {
        return;
    }
    let mut panel = Panel::new(info);
    if quiet && installed() == Installed::Msi && panel.info.file_name.to_lowercase().ends_with(".msi") {
        // Downloaded unseen (or found already here and whole), then said
        // ready in a small window of its own.
        panel.background = true;
        panel.start();
    }
    s.help.panel = Some(panel);
}

/// What the last update did, as its newer version first opens: updated
/// (whoever put it in -- Restart & Update, Wavy-Flo closing, the updater of
/// 0.52.0 and before, an installer run by hand), said once; one that did not
/// go in, said too. Each version remembers it has opened.
fn note_updates(s: &mut State) {
    if cfg!(test) {
        return;
    }
    let last = match wavy_script::settings::app_get("update", "lastVersion") {
        V::Str(t) => t.to_string(),
        _ => String::new(),
    };
    let result_file = std::env::temp_dir().join(UPDATE_RESULT);
    if let Ok(result) = std::fs::read_to_string(&result_file) {
        let _ = std::fs::remove_file(&result_file);
        if let Some((version, code)) = failed_update(&result) {
            let (said, account) = match installed() {
                Installed::Msi => (format!(" (Windows Installer said {code})"), "wavy-flo-update-msi.log"),
                _ => (String::new(), "wavy-flo-update.log"),
            };
            s.help.message = Some((
                "Wavy-Flo Update".into(),
                format!("The update to {version} did not go in{said}, so Wavy-Flo {VERSION} is still here. It is offered again at the next check.\n\nWhat happened: {}", std::env::temp_dir().join(account).display()),
            ));
        }
    }
    if updated_since(&last, old_updater_just_ran()) {
        s.help.updated = Some(VERSION.to_string());
    }
    if last != VERSION {
        wavy_script::settings::app_set("update", "lastVersion", &V::from(VERSION));
    }
}

/// Whether this version is newer than the one last opened -- or, where none
/// was remembered (0.52.0 and before remember none), whether the updater of
/// those put it in a moment ago.
fn updated_since(last: &str, old_updater_just_ran: bool) -> bool {
    if last.trim().is_empty() {
        old_updater_just_ran
    } else {
        compare_versions(last, VERSION).is_lt()
    }
}

/// The updater of 0.52.0 and before leaves its log in %TEMP% as it installs
/// a newer .msi: written in the last quarter of an hour, it is what put this
/// version in.
fn old_updater_just_ran() -> bool {
    let log = std::env::temp_dir().join("wavy-flo-update.log");
    let fresh = std::fs::metadata(&log).ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|d| d < Duration::from_secs(15 * 60));
    fresh && std::fs::read_to_string(&log).is_ok_and(|t| t.contains("updating from") && t.to_lowercase().contains(".msi"))
}

/// An update's result as the install script writes it ("<version> <exit
/// code>"): the version and code when it did not go in.
fn failed_update(result: &str) -> Option<(String, i64)> {
    let mut words = result.split_whitespace();
    let (version, code) = (words.next()?.to_string(), words.next()?.parse::<i64>().ok()?);
    // 0 done, 3010 done (a restart wanted), 1641 done (restarting).
    (![0, 3010, 1641].contains(&code)).then_some((version, code))
}

/// Said once as a newer version first opens.
fn updated_window(ctx: &egui::Context, s: &mut State) {
    let Some(version) = s.help.updated.clone() else { return };
    let blue = crate::theme::accent();
    let mut close = false;
    egui::Window::new("Wavy-Flo updated")
        .id(egui::Id::unique("wavy-flo updated"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::RIGHT_BOTTOM, [-14.0, -36.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("Wavy-Flo is updated to {version}")).size(14.0).strong().color(blue));
            ui.horizontal(|ui| {
                ui.hyperlink_to("What's new", format!("{WHAT_IS_NEW}{version}"));
                ui.add_space(12.0);
                close = ui.button("OK").clicked();
            });
        });
    if close {
        s.help.updated = None;
    }
}

/// A small window with one thing to say.
fn message(ctx: &egui::Context, s: &mut State) {
    let Some((title, text)) = s.help.message.clone() else { return };
    let mut open = true;
    let mut close = false;
    egui::Window::new(&title).id(egui::Id::unique(("help message", &title))).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        ui.label(&text);
        close = crate::modal::lone(ui, "OK", true);
    });
    if !open || close {
        s.help.message = None;
    }
}

// ---- Markdown, as far as the notes and lists here use it ------------------------------------

/// A line's words: **strong**, *leaning*, `code` and [links](address).
fn inline(ui: &mut egui::Ui, line: &str, size: f32, strong: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut rest = line;
        let mut plain = String::new();
        let flush = |ui: &mut egui::Ui, plain: &mut String| {
            if !plain.is_empty() {
                let mut t = RichText::new(std::mem::take(plain)).size(size);
                if strong {
                    t = t.strong();
                }
                ui.label(t);
            }
        };
        while let Some(c) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix("**") {
                if let Some(end) = after.find("**") {
                    flush(ui, &mut plain);
                    ui.label(RichText::new(&after[..end]).size(size).strong());
                    rest = &after[end + 2..];
                    continue;
                }
            }
            if c == '*' || c == '_' {
                if let Some(end) = rest[1..].find(c).filter(|&e| e > 0) {
                    flush(ui, &mut plain);
                    ui.label(RichText::new(&rest[1..1 + end]).size(size).italics());
                    rest = &rest[2 + end..];
                    continue;
                }
            }
            if c == '`' {
                if let Some(end) = rest[1..].find('`') {
                    flush(ui, &mut plain);
                    ui.label(RichText::new(&rest[1..1 + end]).size(size).monospace());
                    rest = &rest[2 + end..];
                    continue;
                }
            }
            if c == '[' {
                if let Some(close) = rest.find("](") {
                    if let Some(end) = rest[close + 2..].find(')') {
                        flush(ui, &mut plain);
                        let (shown, address) = (&rest[1..close], &rest[close + 2..close + 2 + end]);
                        ui.hyperlink_to(RichText::new(shown).size(size), address);
                        rest = &rest[close + 3 + end..];
                        continue;
                    }
                }
            }
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
        flush(ui, &mut plain);
    });
}

/// Markdown as these texts write it: headings, lists, paragraphs.
pub fn markdown(ui: &mut egui::Ui, text: &str) {
    let mut paragraph = String::new();
    let end_paragraph = |ui: &mut egui::Ui, paragraph: &mut String| {
        if !paragraph.is_empty() {
            inline(ui, paragraph.trim(), 13.0, false);
            paragraph.clear();
        }
    };
    for line in text.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() {
            end_paragraph(ui, &mut paragraph);
            ui.add_space(4.0);
        } else if let Some(h) = t.strip_prefix("# ") {
            end_paragraph(ui, &mut paragraph);
            inline(ui, h, 19.0, true);
        } else if let Some(h) = t.strip_prefix("## ") {
            end_paragraph(ui, &mut paragraph);
            ui.add_space(4.0);
            inline(ui, h, 16.0, true);
        } else if let Some(h) = t.strip_prefix("### ") {
            end_paragraph(ui, &mut paragraph);
            inline(ui, h, 14.0, true);
        } else if let Some(item) = t.trim_start().strip_prefix("- ").or_else(|| t.trim_start().strip_prefix("* ")) {
            end_paragraph(ui, &mut paragraph);
            paragraph = format!("\u{2022}  {item}");
        } else if !paragraph.is_empty() && (line.starts_with("  ") || !paragraph.starts_with('\u{2022}')) {
            paragraph.push(' ');
            paragraph.push_str(t.trim());
        } else {
            end_paragraph(ui, &mut paragraph);
            paragraph = t.trim().to_string();
        }
    }
    end_paragraph(ui, &mut paragraph);
}

// ---- About, the licences, the address ------------------------------------------------------

/// About Wavy-Flo: what it is, where its downloads are, and everyone who has
/// made it (CREDITS.md, built in, so every release carries its list).
fn about(ctx: &egui::Context, s: &mut State) {
    if !s.help.about {
        return;
    }
    if s.help.icon.is_none() {
        if let Some((pixels, w, h)) = decode_png(ICON) {
            s.help.icon = Some(ctx.load_texture("wavy-flo icon", egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels), egui::TextureOptions::LINEAR));
        }
    }
    let mut open = true;
    let mut licences = false;
    let mut close = false;
    egui::Window::new("About Wavy-Flo").collapsible(false).default_size([560.0, 560.0]).open(&mut open).show_modal(ctx, |ui| {
        ui.horizontal_top(|ui| {
            if let Some(icon) = &s.help.icon {
                ui.image((icon.id(), egui::vec2(64.0, 64.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("Wavy-Flo {VERSION}")).size(20.0).strong());
                ui.label("A Windows editor for motion graphics and music videos.");
                ui.label("What you make with Wavy-Flo is yours.");
                ui.hyperlink_to("Downloads", DOWNLOADS);
            });
        });
        ui.separator();
        egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| markdown(ui, CREDITS));
        ui.separator();
        // A button box on Windows: Close, then FFmpeg licenses (Help).
        crate::modal::right_aligned(ui, |ui| {
            if crate::modal::button(ui, "FFmpeg licenses...").clicked() {
                licences = true;
            }
            if crate::modal::button(ui, "Close").clicked() {
                close = true;
            }
        });
    });
    if licences {
        s.help.licences = true;
    }
    if !open || close {
        s.help.about = false;
    }
}

/// A PNG's pixels and size.
fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(info.buffer_size());
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buffer.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buffer.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, w, h))
}

/// FFmpeg -- licences and distribution.
fn licences(ctx: &egui::Context, s: &mut State) {
    if !s.help.licences {
        return;
    }
    let mut open = true;
    let mut close = false;
    egui::Window::new("FFmpeg \u{2014} licenses and distribution").collapsible(false).default_size([640.0, 480.0]).open(&mut open).show_modal(ctx, |ui| {
        egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| markdown(ui, FFMPEG));
        ui.separator();
        close = crate::modal::lone(ui, "Close", true);
    });
    if !open || close {
        s.help.licences = false;
    }
}

/// Update Address: where Wavy-Flo asks for new versions.
fn address(ctx: &egui::Context, s: &mut State) {
    let Some(mut text) = s.help.address.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Update Address").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label("Where Wavy-Flo asks for new versions: a GitHub release\n(https://api.github.com/repos/<owner>/<repo>/releases/latest)\nor a JSON file of your own. Empty goes back to the built-in one.");
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(460.0));
        crate::modal::first_text(ui, &field, &text);
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => wavy_script::settings::app_set("update", "source", &V::from(text.trim())),
        Some(false) => {}
        None if open => s.help.address = Some(text),
        None => {}
    }
}

// ---- The Update panel --------------------------------------------------------------------

enum Progress {
    Got(u64, Option<u64>, f64),
    Done(Result<PathBuf, String>),
}

struct Panel {
    info: UpdateInfo,
    status: String,
    progress: Option<f32>,
    job: Option<(mpsc::Receiver<Progress>, Arc<AtomicBool>)>,
    /// The download, once it has arrived whole.
    done: Option<PathBuf>,
    retry: bool,
    /// When the download arrived: Wavy-Flo closes and updates a moment later.
    arrived: Option<Instant>,
    finishing: bool,
    /// Found by the quiet check as Wavy-Flo opened: downloaded unseen, then
    /// said ready in a small window -- put in by Restart & Update, or as
    /// Wavy-Flo closes.
    background: bool,
    /// That small window put away (Later): it goes in as Wavy-Flo closes.
    hidden: bool,
}

fn readable_size(bytes: f64) -> String {
    if bytes < 1024.0 * 1024.0 {
        format!("{:.0} KB", bytes / 1024.0)
    } else {
        format!("{:.1} MB", bytes / 1024.0 / 1024.0)
    }
}

/// Where downloads of updates go: Downloads/Wavy-Flo Updates.
fn downloads() -> PathBuf {
    let base = wavy_script::places::home().join("Downloads");
    if base.is_dir() { base } else { std::env::temp_dir() }.join("Wavy-Flo Updates")
}

impl Panel {
    fn new(info: UpdateInfo) -> Panel {
        Panel { info, status: String::new(), progress: None, job: None, done: None, retry: false, arrived: None, finishing: false, background: false, hidden: false }
    }

    /// The download is Wavy-Flo RS's .msi.
    fn msi(&self) -> bool {
        self.done.as_ref().is_some_and(|d| d.extension().is_some_and(|x| x.eq_ignore_ascii_case("msi")))
    }

    fn installer(&self) -> bool {
        self.done.as_ref().is_some_and(|d| d.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe") || x.eq_ignore_ascii_case("msi")))
    }

    fn zipped(&self) -> bool {
        self.done.as_ref().is_some_and(|d| d.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
    }

    /// Update: the download started -- or, already here from an earlier
    /// time and whole, not downloaded again.
    fn start(&mut self) {
        let folder = downloads();
        let target = folder.join(&self.info.file_name);
        if target.exists() && !self.info.sha256.is_empty() && wavy_core::sha256::file_sha256(&target).as_deref() == Some(self.info.sha256.as_str()) {
            self.arrive(target);
            return;
        }
        if std::fs::create_dir_all(&folder).is_err() {
            self.status = format!("Cannot write to {}.", folder.display());
            return;
        }
        let (send, receive) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some((receive, stop.clone()));
        self.progress = Some(0.0);
        self.status = "Downloading...".into();
        let (url, sha, size) = (self.info.url.clone(), self.info.sha256.clone(), self.info.size);
        std::thread::spawn(move || {
            let part = target.with_file_name(format!("{}.part", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            let clock = Instant::now();
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut progress = |got: u64, total: Option<u64>| {
                if last.elapsed() >= Duration::from_millis(100) {
                    last = Instant::now();
                    let _ = send.send(Progress::Got(got, total.or((size > 0).then_some(size)), got as f64 / clock.elapsed().as_secs_f64().max(0.001)));
                }
                !stop.load(Ordering::Relaxed)
            };
            let answer = if url.starts_with("http://") || url.starts_with("https://") {
                wavy_script::net::download(&url, &part, &mut progress)
            } else {
                // A file here (an address that is a folder of versions).
                copy_file(Path::new(url.trim_start_matches("file:///").trim_start_matches("file://")), &part, &mut progress)
            };
            let result = match answer {
                Err(why) if why == "Cancelled" => Err("Download cancelled.".to_string()),
                Err(why) => Err(format!("The download failed: {why}")),
                Ok(status) if !(200..300).contains(&status) => Err(format!("The download failed: HTTP {status}")),
                Ok(_) => {
                    // Arrived whole and as published, or not used at all.
                    if !sha.is_empty() && wavy_core::sha256::file_sha256(&part).as_deref() != Some(sha.as_str()) {
                        let _ = std::fs::remove_file(&part);
                        Err("The download did not arrive whole (its checksum does not match), so it was thrown away.".to_string())
                    } else {
                        let _ = std::fs::remove_file(&target);
                        std::fs::rename(&part, &target).map(|_| target.clone()).map_err(|_| format!("Could not keep the download in {}.", target.parent().map(|p| p.display().to_string()).unwrap_or_default()))
                    }
                }
            };
            let _ = send.send(Progress::Done(result));
        });
    }

    fn arrive(&mut self, path: PathBuf) {
        self.progress = Some(1.0);
        self.status = format!("Downloaded{}: {}", if self.info.sha256.is_empty() { "" } else { " and checked" }, path.display());
        self.done = Some(path);
        // Downloaded unseen: ready, put in when asked or as Wavy-Flo closes.
        if self.background {
            return;
        }
        // Update means update: once it is here, Wavy-Flo closes (asking about
        // unsaved work first), puts it in place and opens again.
        if self.installer() || self.zipped() {
            self.status = "Downloaded. Wavy-Flo closes, updates and opens again...".into();
            self.arrived = Some(Instant::now());
        }
    }
}

/// A file here copied as a download is: a piece at a time, told as it goes
/// (false stops it), not left half-written.
fn copy_file(from: &Path, to: &Path, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<i32, String> {
    use std::io::{Read, Write};
    let mut source = std::fs::File::open(from).map_err(|e| format!("Cannot read {}: {e}", from.display()))?;
    let total = source.metadata().ok().map(|m| m.len());
    let mut target = std::fs::File::create(to).map_err(|e| format!("Cannot write {}: {e}", to.display()))?;
    let mut chunk = vec![0u8; 1 << 20];
    let mut got = 0u64;
    let result = loop {
        let n = match source.read(&mut chunk) {
            Ok(0) => break Ok(200),
            Ok(n) => n,
            Err(e) => break Err(e.to_string()),
        };
        if let Err(e) = target.write_all(&chunk[..n]) {
            break Err(e.to_string());
        }
        got += n as u64;
        if !progress(got, total) {
            break Err("Cancelled".to_string());
        }
    };
    drop(target);
    if result.is_err() {
        let _ = std::fs::remove_file(to);
    }
    result
}

/// zipInstallScript: waits for Wavy-Flo to have closed, unpacks the zip,
/// copies it over the program's folder and opens Wavy-Flo again; what
/// happened written to %TEMP%\wavy-flo-update.log, and whether it went in to
/// UPDATE_RESULT.
const ZIP_INSTALL: &str = r#"param([string]$Zip, [string]$Target, [string]$Exe = "", [int]$WaitPid = 0, [string]$Version = "")
$log = Join-Path $env:TEMP 'wavy-flo-update.log'
"$(Get-Date) updating $Target from $Zip" | Out-File $log
$code = -1
try {
  if ($WaitPid -gt 0) { try { Wait-Process -Id $WaitPid -Timeout 120 -ErrorAction SilentlyContinue } catch {} }
  Start-Sleep -Milliseconds 700
  $stage = Join-Path $env:TEMP ('wavy-flo-update-' + [guid]::NewGuid().ToString('N'))
  # Not Expand-Archive: a Wavy-Flo opened from PowerShell 7 hands that one's modules down to this
  # Windows PowerShell, where they fail.
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  [System.IO.Compression.ZipFile]::ExtractToDirectory($Zip, $stage)
  # The program's files at the zip's root, or inside one folder.
  $root = $stage
  $items = @(Get-ChildItem -LiteralPath $stage)
  if ($items.Count -eq 1 -and $items[0].PSIsContainer) { $root = $items[0].FullName }
  robocopy $root $Target /E /R:10 /W:1 /NFL /NDL /NJH /NJS /NP | Out-File $log -Append
  $code = $LASTEXITCODE
  "robocopy exit $code" | Out-File $log -Append
  # Below 8 all of it was copied: the number then says what there was to copy.
  if ($code -lt 8) { $code = 0 }
  Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
} catch {
  "failed: $_" | Out-File $log -Append
}
("$Version $code") | Out-File (Join-Path $env:TEMP 'wavy-flo-update-result.txt') -Encoding ascii
if ($Exe -ne "") { Start-Process -FilePath $Exe }
"#;

/// Where an install script leaves what came of it ("<version> <exit code>":
/// Windows Installer's, or that of copying the zip's files), read by the next
/// Wavy-Flo to open.
const UPDATE_RESULT: &str = "wavy-flo-update-result.txt";

/// The .msi's update: waits for Wavy-Flo to have closed, installs the newer
/// .msi over it out of sight (no wizard and no window of Windows Installer's
/// own; the older one taken away by the .msi itself) while a small window of
/// its own says so, then opens Wavy-Flo again (unless `-Exe` is empty: as
/// Wavy-Flo was being closed). What happened is written to
/// %TEMP%\wavy-flo-update.log, Windows Installer's own account to
/// wavy-flo-update-msi.log beside it, its exit code to UPDATE_RESULT.
const MSI_INSTALL: &str = r#"param([string]$Msi, [string]$Exe = "", [int]$WaitPid = 0, [string]$Version = "")
$log = Join-Path $env:TEMP 'wavy-flo-update.log'
"$(Get-Date) updating from $Msi" | Out-File $log
$splash = $null
try {
  Add-Type -AssemblyName System.Windows.Forms
  Add-Type -AssemblyName System.Drawing
  $splash = New-Object System.Windows.Forms.Form
  $splash.FormBorderStyle = 'None'
  $splash.StartPosition = 'CenterScreen'
  $splash.Size = New-Object System.Drawing.Size(380, 92)
  $splash.BackColor = [System.Drawing.Color]::FromArgb(30, 30, 34)
  $splash.TopMost = $true
  $splash.Text = 'Wavy-Flo'
  $words = New-Object System.Windows.Forms.Label
  $words.Text = ("Updating Wavy-Flo " + $Version + "...").Replace("  ", " ")
  $words.ForeColor = [System.Drawing.Color]::FromArgb(230, 233, 240)
  $words.Font = New-Object System.Drawing.Font('Segoe UI', 11)
  $words.Size = New-Object System.Drawing.Size(340, 28)
  $words.Location = New-Object System.Drawing.Point(20, 18)
  $bar = New-Object System.Windows.Forms.ProgressBar
  $bar.Style = 'Marquee'
  $bar.MarqueeAnimationSpeed = 25
  $bar.Size = New-Object System.Drawing.Size(340, 8)
  $bar.Location = New-Object System.Drawing.Point(20, 60)
  $splash.Controls.Add($words)
  $splash.Controls.Add($bar)
  $splash.Show()
  [System.Windows.Forms.Application]::DoEvents()
} catch {
  $splash = $null
}
$code = -1
try {
  if ($WaitPid -gt 0) { try { Wait-Process -Id $WaitPid -Timeout 120 -ErrorAction SilentlyContinue } catch {} }
  Start-Sleep -Milliseconds 500
  $account = Join-Path $env:TEMP 'wavy-flo-update-msi.log'
  $run = Start-Process -FilePath 'msiexec.exe' -ArgumentList @('/i', ('"' + $Msi + '"'), '/qn', '/norestart', 'LAUNCHAPP=0', 'MSIFASTINSTALL=7', '/l*v', ('"' + $account + '"')) -PassThru
  # Its handle taken now, or PowerShell forgets its exit code.
  $null = $run.Handle
  while (-not $run.HasExited) {
    if ($splash) { [System.Windows.Forms.Application]::DoEvents() }
    Start-Sleep -Milliseconds 40
  }
  $code = $run.ExitCode
  "msiexec exit $code" | Out-File $log -Append
} catch {
  "failed: $_" | Out-File $log -Append
}
("$Version $code") | Out-File (Join-Path $env:TEMP 'wavy-flo-update-result.txt') -Encoding ascii
if ($splash) { $splash.Close() }
if ($Exe -ne "" -and (Test-Path -LiteralPath $Exe)) { Start-Process -FilePath $Exe }
"#;

/// The command line that runs MSI_INSTALL (written to `script`) for `msi`,
/// waiting for process `pid` and opening `exe` after (none: as Wavy-Flo was
/// being closed), saying it is updating to `version`: PowerShell's arguments.
fn msi_update_args(script: &Path, msi: &Path, exe: Option<&Path>, pid: u32, version: &str) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"].iter().map(Into::into).collect();
    args.push(script.into());
    args.extend(["-Msi".into(), msi.into()]);
    // None opened after: no -Exe at all (an empty one is not always passed on).
    if let Some(exe) = exe {
        args.extend(["-Exe".into(), exe.into()]);
    }
    args.extend(["-WaitPid".into(), pid.to_string().into(), "-Version".into(), version.into()]);
    args
}

/// The newer .msi put in once this Wavy-Flo has gone (a small script waits
/// for it), opening `reopen` after: whether the script started.
fn start_msi(msi: &Path, reopen: Option<&Path>, version: &str) -> bool {
    let script = std::env::temp_dir().join("wavy-flo-update-msi.ps1");
    std::fs::write(&script, MSI_INSTALL).is_ok() && std::process::Command::new("powershell.exe").args(msi_update_args(&script, msi, reopen, std::process::id(), version)).spawn().is_ok()
}

/// Wavy-Flo closing with an update downloaded and ready (found as it
/// opened): put in now, out of sight, a small window saying so; not opened
/// again after.
pub fn install_on_exit(s: &mut State) {
    let Some(p) = s.help.panel.as_mut() else { return };
    if !p.background || p.finishing || !p.msi() {
        return;
    }
    let Some(path) = p.done.clone() else { return };
    p.finishing = true;
    let _ = start_msi(&path, None, &p.info.version);
}

/// The running program cannot be replaced: Wavy-Flo closes (asking about
/// unsaved work first), then the installer -- or, for a zip, the script
/// that unpacks it over this folder -- starts.
fn finish(ctx: &egui::Context, s: &mut State) {
    let Some(p) = s.help.panel.as_mut() else { return };
    let Some(path) = p.done.clone() else { return };
    if !p.installer() && !p.zipped() {
        crate::effecteditor::reveal(&path);
        s.help.panel = None;
        return;
    }
    if p.finishing {
        return;
    }
    if !crate::effecteditor::settled(s) || !s.let_go() {
        if let Some(p) = s.help.panel.as_mut() {
            let button = if p.background { "Restart & Update" } else { "Close & Install" };
            p.status = format!("Wavy-Flo is still open, so the update has not started. Press {button} when ready.");
            p.arrived = None;
        }
        return;
    }
    let Some(p) = s.help.panel.as_mut() else { return };
    p.finishing = true;
    let exe = std::env::current_exe().unwrap_or_default();
    let folder = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let pid = std::process::id().to_string();
    let started = if p.msi() {
        // The newer .msi, installed over this one out of sight once this
        // Wavy-Flo has gone, Wavy-Flo opened again after.
        start_msi(&path, Some(&exe), &p.info.version)
    } else if p.installer() {
        // Wavy-Flo's own Setup, told to update this very folder once this
        // Wavy-Flo has gone, and to open it again after.
        std::process::Command::new(&path).args(["--update", "--dir", &folder.to_string_lossy(), "--wait-pid", &pid]).spawn().is_ok()
    } else {
        let script = std::env::temp_dir().join("wavy-flo-update.ps1");
        std::fs::write(&script, ZIP_INSTALL).is_ok()
            && std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
                .arg(&script)
                .arg("-Zip")
                .arg(&path)
                .arg("-Target")
                .arg(&folder)
                .arg("-WaitPid")
                .arg(&pid)
                .arg("-Exe")
                .arg(&exe)
                .arg("-Version")
                .arg(&p.info.version)
                .spawn()
                .is_ok()
    };
    if started {
        s.leaving = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else if let Some(p) = s.help.panel.as_mut() {
        p.finishing = false;
        p.status = "The update could not be started.".into();
    }
}

/// An update downloaded unseen and ready: a small window in a corner, out of
/// the way -- Restart & Update, Later (it goes in as Wavy-Flo closes), or
/// Skip This Version; what is new folded under it.
fn ready_window(ctx: &egui::Context, s: &mut State) {
    let Some(p) = s.help.panel.as_mut() else { return };
    let blue = crate::theme::accent();
    let mut action = None;
    egui::Window::new("Wavy-Flo update ready")
        .id(egui::Id::unique("wavy-flo update ready"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::RIGHT_BOTTOM, [-14.0, -36.0])
        .show(ctx, |ui| {
            ui.set_max_width(340.0);
            ui.label(RichText::new(format!("Wavy-Flo {} is ready", p.info.version)).size(14.0).strong().color(blue));
            let said = if p.status.starts_with("Wavy-Flo is still open") {
                p.status.clone()
            } else {
                "Downloaded and checked. Restart to update now, or it updates when you close Wavy-Flo.".to_string()
            };
            ui.label(RichText::new(said).color(theme::QUIET()));
            if !p.info.notes.trim().is_empty() {
                egui::CollapsingHeader::new("What's new").id_salt("update ready notes").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| markdown(ui, &p.info.notes));
                });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(crate::theme::chief(egui::Button::new(RichText::new("Restart & Update").strong()), blue)).clicked() {
                    action = Some("now");
                }
                if ui.button("Later").on_hover_text("It updates when you close Wavy-Flo").clicked() {
                    action = Some("later");
                }
                if ui.button("Skip This Version").clicked() {
                    action = Some("skip");
                }
            });
        });
    match action {
        Some("now") => finish(ctx, s),
        Some("later") => p.hidden = true,
        Some("skip") => {
            wavy_script::settings::app_set("update", "skip", &V::from(p.info.version.as_str()));
            s.help.panel = None;
        }
        _ => {}
    }
}

fn panel(ctx: &egui::Context, s: &mut State) {
    // (What is said already is read first: that the last update did not go in would
    // else lie under the offer of the next.)
    let waits = s.help.message.is_some();
    let Some(p) = s.help.panel.as_mut() else { return };
    // What the download says.
    if let Some((job, _)) = &p.job {
        let mut finished = None;
        while let Ok(news) = job.try_recv() {
            match news {
                Progress::Got(got, total, rate) => {
                    if let Some(total) = total.filter(|&t| t > 0) {
                        p.progress = Some(got as f32 / total as f32);
                    }
                    p.status = format!(
                        "Downloading... {} of {}  ({}/s)",
                        readable_size(got as f64),
                        total.map_or("?".to_string(), |t| readable_size(t as f64)),
                        readable_size(rate)
                    );
                }
                Progress::Done(result) => finished = Some(result),
            }
        }
        match finished {
            Some(Ok(path)) => {
                p.job = None;
                p.arrive(path);
            }
            Some(Err(why)) => {
                p.job = None;
                p.retry = true;
                p.progress = None;
                p.status = why;
                // Unseen, it stays unseen: offered again at the next check.
                if p.background {
                    s.help.panel = None;
                    return;
                }
            }
            None => ctx.request_repaint_after(Duration::from_millis(100)),
        }
    }
    if p.background {
        if p.done.is_some() && !p.hidden && !p.finishing && !waits {
            ready_window(ctx, s);
        }
        return;
    }
    if waits {
        return;
    }
    let go_on = p.arrived.is_some_and(|t| t.elapsed() >= Duration::from_millis(700));
    if p.arrived.is_some() && !go_on {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    let mut open = true;
    let mut action = None;
    let blue = crate::theme::accent();
    // Shown, not exec()'d: the editor stays usable beside it.
    egui::Window::new("Wavy-Flo Update").collapsible(false).default_width(460.0).open(&mut open).show_centered(ctx, |ui| {
        ui.label(RichText::new(format!("Wavy-Flo {} is available", p.info.version)).size(16.0).strong().color(blue));
        ui.label(
            RichText::new(format!("You have {VERSION}.{}", if p.info.size > 0 { format!("  Download: {}.", readable_size(p.info.size as f64)) } else { String::new() }))
                .color(theme::QUIET()),
        );
        egui::Frame::new().fill(theme::hex(0x181818)).inner_margin(egui::Margin::same(6)).corner_radius(egui::CornerRadius::same(4)).show(ui, |ui| {
            egui::ScrollArea::vertical().min_scrolled_height(170.0).max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                if p.info.notes.trim().is_empty() {
                    ui.label(RichText::new("No notes for this version.").italics());
                } else {
                    markdown(ui, &p.info.notes);
                }
            });
        });
        if let Some(progress) = p.progress {
            ui.add(egui::ProgressBar::new(progress.clamp(0.0, 1.0)).desired_height(8.0));
        }
        if !p.status.is_empty() {
            ui.label(RichText::new(&p.status).color(theme::QUIET()));
        }
        let mut on_start = check_on_start();
        if ui.checkbox(&mut on_start, "Check for updates when Wavy-Flo starts").changed() {
            wavy_script::settings::app_set("update", "onStart", &V::from(on_start));
        }
        ui.horizontal(|ui| {
            let busy = p.job.is_some();
            if ui.add_enabled(!busy, egui::Button::new("Skip This Version")).clicked() {
                action = Some("skip");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let primary = if p.done.is_some() {
                    if p.installer() || p.zipped() {
                        "Close & Install"
                    } else {
                        crate::effecteditor::SHOW
                    }
                } else if p.retry {
                    "Try Again"
                } else {
                    "Update"
                };
                if ui.add_enabled(!busy, crate::theme::chief(egui::Button::new(RichText::new(primary).strong()), blue)).clicked() {
                    action = Some("primary");
                }
                if ui.button(if busy { "Cancel" } else { "Later" }).clicked() {
                    action = Some("later");
                }
            });
        });
    });
    match action {
        Some("skip") => {
            wavy_script::settings::app_set("update", "skip", &V::from(p.info.version.as_str()));
            s.help.panel = None;
        }
        Some("later") => {
            if let Some((_, stop)) = &p.job {
                stop.store(true, Ordering::Relaxed);
                p.status = "Cancelling...".into();
            } else {
                s.help.panel = None;
            }
        }
        Some("primary") => {
            if p.done.is_some() {
                finish(ctx, s);
            } else {
                p.retry = false;
                p.start();
            }
        }
        _ => {
            if !open {
                if let Some((_, stop)) = &p.job {
                    stop.store(true, Ordering::Relaxed);
                }
                s.help.panel = None;
            } else if go_on {
                p.arrived = None;
                finish(ctx, s);
            }
        }
    }
}

// ---- Report a Problem ------------------------------------------------------------------

const MAX_PICTURE_BYTES: usize = 3 * 1024 * 1024;
const MAX_REPORT_BYTES: usize = 9 * 1024 * 1024;
const MAX_PICTURES: usize = 4;
const MIN_SECONDS_BETWEEN: i64 = 60;

/// The channel's webhook, given when Wavy-Flo is built.
fn webhook() -> String {
    option_env!("WAVY_REPORT_WEBHOOK").unwrap_or("").trim().to_string()
}

fn reports_configured() -> bool {
    webhook().starts_with("https://")
}

struct Report {
    words: String,
    pictures: Vec<PathBuf>,
    /// The picture chosen in the list, for Remove.
    current: Option<usize>,
    with_viewer: bool,
    with_logs: bool,
    contact: String,
    status: String,
    /// What draws the pictures (`graphics`), as it was when the window opened.
    graphics: String,
    id: String,
    crash: String,
    log: String,
    /// The viewer's picture as it was when the window opened: RGBA, size.
    viewer: Option<(Vec<u8>, u32, u32)>,
    shown: Option<String>,
    sending: Option<mpsc::Receiver<Result<i32, String>>>,
}

/// Who the person is, taken out of what is sent: the name they have on this
/// computer is in every path of a log and a crash report.
fn without_user_name(text: &str) -> String {
    let mut out = text.to_string();
    let named = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if let Some(home) = std::env::var_os(named).map(|h| h.to_string_lossy().into_owned()) {
        for form in [home.clone(), home.replace('\\', "/")] {
            out = replace_ignoring_case(&out, &form, if cfg!(windows) { "%USERPROFILE%" } else { "~" });
        }
        let user = Path::new(&home).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if user.chars().count() >= 3 {
            out = replace_ignoring_case(&out, &user, "<user>");
        }
    }
    out
}

fn replace_ignoring_case(text: &str, what: &str, with: &str) -> String {
    if what.is_empty() {
        return text.to_string();
    }
    let lower = text.to_lowercase();
    let wanted = what.to_lowercase();
    if lower.len() != text.len() {
        return text.replace(what, with);
    }
    let mut out = String::new();
    let mut at = 0;
    while let Some(found) = lower[at..].find(&wanted).map(|i| i + at) {
        out.push_str(&text[at..found]);
        out.push_str(with);
        at = found + wanted.len();
    }
    out.push_str(&text[at..]);
    out
}

/// The last `lines` lines of a text file beside the program, or nothing.
fn beside_program(name: &str, lines: usize) -> String {
    let Ok(text) = std::fs::read_to_string(crate::crash::program_dir().join(name)) else { return String::new() };
    let all: Vec<&str> = text.split('\n').collect();
    without_user_name(&all[all.len().saturating_sub(lines)..].join("\n"))
}

/// The newest crash report beside the program.
fn newest_crash_report() -> String {
    let Ok(entries) = std::fs::read_dir(crate::crash::program_dir()) else { return String::new() };
    let newest = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("crash-report") && n.ends_with(".txt")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    newest.and_then(|e| std::fs::read_to_string(e.path()).ok()).map(|t| without_user_name(&t.chars().take(60000).collect::<String>())).unwrap_or_default()
}

/// The system, as Qt's QSysInfo names it: "Windows 11 Version 24H2 (x86_64)".
fn system_name() -> String {
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build: u32 = registry_text(true, key, "CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0);
    let product = if build >= 22000 { "Windows 11".to_string() } else if build > 0 { "Windows 10".to_string() } else { "Windows".to_string() };
    let display = registry_text(true, key, "DisplayVersion").or_else(|| registry_text(true, key, "ReleaseId")).unwrap_or_default();
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    };
    if display.is_empty() {
        format!("{product} ({arch})")
    } else {
        format!("{product} Version {display} ({arch})")
    }
}

/// What draws the pictures: the graphics card by its own name and whether it is
/// used, as chosen at the left of the status bar -- or that there is none, and
/// why.
fn graphics() -> String {
    let card = wavy_render::card::standing();
    let why = card.as_ref().and_then(|card| card.as_ref().err().cloned()).unwrap_or_default();
    // (And how it did where it had to be tried first.)
    let name = |card: &wavy_gpu::Card| wavy_render::proof::said().unwrap_or_else(|| card.description().to_string());
    let named = card.map(|card| card.ok().map(name));
    let said = graphics_said(named.as_ref().map(Option::as_deref), &why, wavy_render::card::enabled());
    if crate::ownwindow::cost().is_some() { format!("{said}, the window painted by the CPU") } else { said }
}

/// The same of a card as `wavy_gpu::card_if_ready` tells of it: by its name,
/// none where there is none to use, or nothing yet.
fn graphics_said(card: Option<Option<&str>>, why_not: &str, chosen: bool) -> String {
    let used = chosen && card != Some(None);
    let named = match card {
        Some(Some(name)) if used => name.to_string(),
        Some(Some(name)) => format!("{name} (not used)"),
        Some(None) => format!("No usable graphics card ({why_not})"),
        None => "The graphics card has not answered yet".to_string(),
    };
    // On one line: a driver's words may take several.
    let named = named.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{named}, {}", if used { "CPU + GPU rendering" } else { "CPU rendering" })
}

/// The type a video is sent as, by its ending; none for a picture.
fn video_type(path: &Path) -> Option<&'static str> {
    match path.extension().map(|x| x.to_string_lossy().to_lowercase()).as_deref() {
        Some("mp4" | "m4v") => Some("video/mp4"),
        Some("mov") => Some("video/quicktime"),
        Some("webm") => Some("video/webm"),
        Some("mkv") => Some("video/x-matroska"),
        _ => None,
    }
}

/// A picture made small enough to send: no side over 1920, PNG while that is
/// small enough, JPEG when it is not. The bytes and their ending.
fn picture_bytes(rgba: Vec<u8>, w: u32, h: u32) -> Option<(Vec<u8>, &'static str)> {
    let mut image = image::RgbaImage::from_raw(w, h, rgba)?;
    if w > 1920 || h > 1920 {
        let scale = 1920.0 / f64::from(w.max(h));
        let (nw, nh) = (((f64::from(w) * scale).round() as u32).max(1), ((f64::from(h) * scale).round() as u32).max(1));
        image = image::imageops::resize(&image, nw, nh, image::imageops::FilterType::Triangle);
    }
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok()?;
    if bytes.len() <= MAX_PICTURE_BYTES {
        return Some((bytes, "png"));
    }
    let rgb = image::DynamicImage::ImageRgba8(image).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&rgb).ok()?;
    Some((jpeg, "jpg"))
}

/// Report a Problem: the window, with the viewer's picture as it is now.
pub fn open_report(s: &mut State) {
    let (w, h) = (s.scene.width.max(1) as u32, s.scene.height.max(1) as u32);
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let picture = s.renderer_ready().render(&scene, frame, w, h);
    // Straight colour, as a picture file has it.
    let mut rgba = picture.data().to_vec();
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3];
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            }
        }
    }
    let crash = newest_crash_report();
    let log = beside_program("wavy-flo-log.txt", 400);
    let with_logs = !crash.is_empty() || !log.is_empty();
    s.help.report = Some(Report {
        words: String::new(),
        pictures: Vec::new(),
        current: None,
        with_viewer: false,
        with_logs,
        contact: String::new(),
        status: if reports_configured() { String::new() } else { "This copy of Wavy-Flo was built without a report channel: reports cannot be sent from it.".into() },
        graphics: graphics(),
        id: format!("{:08x}", rand_u32()),
        crash,
        log,
        viewer: Some((rgba, w, h)),
        shown: None,
        sending: None,
    });
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.finish() as u32
}

impl Report {
    /// The words sent, as the channel will show them.
    fn summary(&self) -> String {
        let mut text = format!("Version: {VERSION}\nSystem: {}\nGraphics: {}\nReport: {}\n", system_name(), self.graphics, self.id);
        if !self.contact.trim().is_empty() {
            text += &format!("Contact: {}\n", self.contact.trim());
        }
        text += &format!("\n{}\n", self.words.trim());
        text
    }

    fn what_is_sent(&self) -> String {
        let mut text = self.summary();
        text += &format!("\nPictures and videos: {}{}\n", self.pictures.len(), if self.with_viewer { " + the viewer" } else { "" });
        if self.with_logs {
            if !self.crash.is_empty() {
                text += &format!("\n--- crash report ---\n{}\n", self.crash);
            }
            if !self.log.is_empty() {
                text += &format!("\n--- log (last 400 lines) ---\n{}\n", self.log);
            }
        }
        text
    }

    /// The message: the words in an embed, the files with it, as one
    /// multipart body. Why not, when it cannot go.
    fn message(&self) -> Result<(Vec<u8>, String), String> {
        let mut files: Vec<(String, Vec<u8>, String)> = Vec::new();
        let mut n = 0;
        if self.with_viewer {
            if let Some((rgba, w, h)) = &self.viewer {
                if let Some((bytes, ending)) = picture_bytes(rgba.clone(), *w, *h) {
                    n += 1;
                    files.push((format!("viewer-{n}.{ending}"), bytes, if ending == "png" { "image/png".into() } else { "image/jpeg".into() }));
                }
            }
        }
        for path in &self.pictures {
            match video_type(path) {
                Some(kind) => {
                    if let Ok(bytes) = std::fs::read(path) {
                        n += 1;
                        let ending = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                        files.push((format!("video-{n}.{ending}"), bytes, kind.to_string()));
                    }
                }
                None => {
                    if let Ok(img) = image::open(path) {
                        let rgba = img.to_rgba8();
                        let (w, h) = rgba.dimensions();
                        if let Some((bytes, ending)) = picture_bytes(rgba.into_raw(), w, h) {
                            n += 1;
                            files.push((format!("picture-{n}.{ending}"), bytes, if ending == "png" { "image/png".into() } else { "image/jpeg".into() }));
                        }
                    }
                }
            }
        }
        if self.with_logs {
            if !self.crash.is_empty() {
                files.push(("crash-report.txt".into(), self.crash.as_bytes().to_vec(), "text/plain".into()));
            }
            if !self.log.is_empty() {
                files.push(("wavy-flo-log.txt".into(), self.log.as_bytes().to_vec(), "text/plain".into()));
            }
        }
        let total: usize = files.iter().map(|f| f.1.len()).sum();
        // Said, not dropped: the channel refuses a message over its limit whole.
        if total > MAX_REPORT_BYTES {
            return Err(format!(
                "The pictures and videos come to {:.1} MB, more than the {} MB a report can carry. Remove one, or put a Google Drive or YouTube link in the words instead.",
                total as f64 / (1024.0 * 1024.0),
                MAX_REPORT_BYTES / (1024 * 1024)
            ));
        }
        let words = self.words.trim();
        let title: String = words.split('\n').next().unwrap_or("").chars().take(240).collect();
        let description: String = words.chars().take(3900).collect();
        let system = system_name();
        let string = |t: &str| {
            let mut out = Vec::new();
            wavy_core::project::value::write_array_text(&[Json::String(wavy_core::project::Wtf8::from(t))], true, &mut out);
            let t = String::from_utf8_lossy(&out).into_owned();
            t[1..t.len() - 1].to_string()
        };
        let mut fields = format!(
            "[{{\"name\":\"Version\",\"value\":{},\"inline\":true}},{{\"name\":\"System\",\"value\":{},\"inline\":true}},{{\"name\":\"Graphics\",\"value\":{}}}",
            string(VERSION),
            string(&system.chars().take(1000).collect::<String>()),
            string(&self.graphics.chars().take(1000).collect::<String>())
        );
        if !self.contact.trim().is_empty() {
            fields += &format!(",{{\"name\":\"Contact\",\"value\":{}}}", string(&self.contact.trim().chars().take(200).collect::<String>()));
        }
        fields.push(']');
        let attachments: Vec<String> = files.iter().enumerate().map(|(i, f)| format!("{{\"id\":{i},\"filename\":{}}}", string(&f.0))).collect();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let payload = format!(
            "{{\"username\":\"Wavy-Flo report\",\"embeds\":[{{\"title\":{},\"description\":{},\"color\":{},\"timestamp\":{},\"footer\":{{\"text\":{}}},\"fields\":{fields}}}],\"attachments\":[{}],\"allowed_mentions\":{{\"parse\":[]}}}}",
            string(&title),
            string(&description),
            0x00D4A0,
            string(&iso_time(now)),
            string(&format!("Report {}", self.id)),
            attachments.join(",")
        );
        let boundary = format!("wavyflo{:08x}{:08x}", rand_u32(), rand_u32());
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n").as_bytes());
        body.extend_from_slice(payload.as_bytes());
        body.extend_from_slice(b"\r\n");
        for (i, (name, bytes, kind)) in files.iter().enumerate() {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files[{i}]\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n").as_bytes());
            body.extend_from_slice(bytes);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        Ok((body, format!("multipart/form-data; boundary={boundary}")))
    }
}

/// A time as ISO 8601, in UTC.
fn iso_time(seconds: u64) -> String {
    let days = (seconds / 86400) as i64;
    let rest = seconds % 86400;
    let (y, m, d) = crate::autosave::clock::date(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

fn report_window(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.help.report.as_mut() else { return };
    if let Some(job) = &r.sending {
        match job.try_recv() {
            Ok(Ok(code)) if (200..300).contains(&code) => {
                wavy_script::settings::app_set("reports", "lastSent", &V::Num(now_seconds() as f64));
                let id = r.id.clone();
                s.help.report = None;
                s.help.message = Some(("Report a Problem".into(), format!("Thank you. Your report has been sent (report {id}).")));
                return;
            }
            Ok(Ok(code)) => {
                r.sending = None;
                r.status = format!("It could not be sent (HTTP {code}). Check the internet connection and try again.");
            }
            Ok(Err(why)) => {
                r.sending = None;
                r.status = format!("It could not be sent ({why}). Check the internet connection and try again.");
            }
            Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
        }
    }
    let mut open = true;
    let mut send = false;
    let mut cancel = false;
    egui::Window::new("Report a Problem").collapsible(false).default_size([560.0, 560.0]).open(&mut open).show_modal(ctx, |ui| {
        ui.label("Tell us what went wrong. It goes to the Wavy-Flo team's report channel, where it is read and fixed.");
        ui.label("What went wrong?");
        let words = ui.add(
            egui::TextEdit::multiline(&mut r.words)
                .desired_rows(10)
                .desired_width(f32::INFINITY)
                .hint_text("What happened, and what you were doing when it did. The more exactly you say it, the quicker it is found."),
        );
        crate::touch::several_lines(&words);
        if crate::modal::first_field(ui) {
            words.request_focus();
        }
        ui.label(format!(
            "Pictures and videos (optional), up to {} MB in all. For a bigger video, put a Google Drive or YouTube link to it in the words above.",
            MAX_REPORT_BYTES / (1024 * 1024)
        ));
        // The pictures chosen, in their box.
        egui::Frame::group(ui.style()).fill(ui.visuals().extreme_bg_color).inner_margin(2.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("report pictures").max_height(78.0).auto_shrink([false, false]).show(ui, |ui| {
                for (i, path) in r.pictures.iter().enumerate() {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let size = std::fs::metadata(path).map_or(0, |m| m.len()) as f64 / (1024.0 * 1024.0);
                    let line = if video_type(path).is_some() { format!("{name}  (video, {size:.1} MB)") } else { name };
                    if ui.selectable_label(r.current == Some(i), line).clicked() {
                        r.current = Some(i);
                    }
                }
            });
        });
        let (add, remove) = ui.horizontal(|ui| (ui.button("Add picture or video\u{2026}").clicked(), ui.button("Remove").clicked())).inner;
        if let Some(i) = r.current.filter(|&i| remove && i < r.pictures.len()) {
            r.pictures.remove(i);
            r.current = None;
        }
        if add {
            let chosen = rfd::FileDialog::new()
                .set_title("Add pictures or videos")
                .add_filter("Pictures and videos", &["png", "jpg", "jpeg", "bmp", "webp", "gif", "mp4", "m4v", "mov", "webm", "mkv"])
                .pick_files()
                .unwrap_or_default();
            for path in chosen {
                if r.pictures.len() >= MAX_PICTURES {
                    r.status = format!("Up to {MAX_PICTURES} pictures and videos.");
                    break;
                }
                if r.pictures.contains(&path) {
                    continue;
                }
                let bytes = std::fs::metadata(&path).map_or(0, |m| m.len()) as usize;
                if video_type(&path).is_some() && bytes > MAX_REPORT_BYTES {
                    r.status = format!(
                        "{} is {:.1} MB, too big to send. Put a Google Drive or YouTube link to it in the words instead.",
                        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        bytes as f64 / (1024.0 * 1024.0)
                    );
                    continue;
                }
                if video_type(&path).is_none() && image::image_dimensions(&path).is_err() {
                    continue;
                }
                r.pictures.push(path);
            }
        }
        ui.add_enabled(r.viewer.is_some(), egui::Checkbox::new(&mut r.with_viewer, "Add the picture in the viewer now"));
        let has_logs = !r.crash.is_empty() || !r.log.is_empty();
        ui.add_enabled(has_logs, egui::Checkbox::new(&mut r.with_logs, "Add the crash report and log (your Windows user name is left out)"));
        ui.label("Your Discord name or e-mail, if you would like an answer (optional)");
        let contact = ui.add(egui::TextEdit::singleline(&mut r.contact).desired_width(f32::INFINITY));
        // Enter there presses Send, the box's default button.
        send |= r.sending.is_none() && contact.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if !r.status.is_empty() {
            ui.label(RichText::new(&r.status).color(theme::QUIET()));
        }
        // A button box on Windows: Send, Cancel, then Show what is sent (Help).
        crate::modal::right_aligned(ui, |ui| {
            if crate::modal::button(ui, "Show what is sent").clicked() {
                r.shown = Some(r.what_is_sent());
            }
            if crate::modal::button(ui, "Cancel").clicked() {
                cancel = true;
            }
            if ui.add_enabled(r.sending.is_none(), egui::Button::new("Send").min_size(crate::modal::BUTTON)).clicked() {
                send = true;
            }
        });
    });
    if let Some(text) = r.shown.clone() {
        let (mut shown, mut close) = (true, false);
        egui::Window::new("What is sent").default_size([640.0, 520.0]).collapsible(false).open(&mut shown).show_modal(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(460.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&text).monospace()).wrap());
            });
            close = crate::modal::lone(ui, "Close", false);
        });
        if !shown || close {
            r.shown = None;
        }
    }
    if send {
        if r.words.trim().chars().count() < 10 {
            r.status = "Please say a little more about what went wrong.".into();
        } else if !reports_configured() {
            r.status = "This copy of Wavy-Flo was built without a report channel to send to.".into();
        } else {
            let last = match wavy_script::settings::app_get("reports", "lastSent") {
                V::Num(n) => n as i64,
                V::Int(i) => i64::from(i),
                V::Str(t) => t.to_string().parse().unwrap_or(0),
                _ => 0,
            };
            let now = now_seconds();
            if now - last < MIN_SECONDS_BETWEEN {
                r.status = format!("A report was just sent. Please wait {} seconds.", MIN_SECONDS_BETWEEN - (now - last));
            } else {
                match r.message() {
                    Err(why) => r.status = why,
                    Ok((body, kind)) => {
                        let hook = webhook();
                        let url = format!("{hook}{}wait=true", if hook.contains('?') { "&" } else { "?" });
                        let (sent, receive) = mpsc::channel();
                        r.sending = Some(receive);
                        r.status = "Sending\u{2026}".into();
                        std::thread::spawn(move || {
                            let headers = vec![("Content-Type".to_string(), kind)];
                            let _ = sent.send(wavy_script::net::send("POST", &url, &headers, &body, 60000).map(|(status, _)| status));
                        });
                    }
                }
            }
        }
    }
    if !open || cancel {
        s.help.report = None;
    }
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Versions compared, and what an address says read in each of its forms.
    #[test]
    fn versions_and_manifests() {
        use std::cmp::Ordering::*;
        assert_eq!(compare_versions("0.9", "0.10"), Less);
        assert_eq!(compare_versions("v1.2", "1.2.0"), Equal);
        assert_eq!(compare_versions("0.25-beta", "0.25"), Equal);
        assert_eq!(compare_versions("0.50.1", "0.50.0"), Greater);
        let sum = "ab".repeat(32);
        let github = format!(
            r#"{{"tag_name": "v0.51.0", "body": "New.\n\nSHA-256: {sum}", "assets": [
                {{"name": "Wavy-Flo-0.51.0.zip", "browser_download_url": "https://x/a.zip", "size": 1000}},
                {{"name": "Wavy-Flo-0.51.0-Setup.exe", "browser_download_url": "https://x/a.exe", "size": 2000, "digest": "sha256:{}"}}]}}"#,
            "CD".repeat(32)
        );
        let setup = parse_manifest(github.as_bytes(), DEFAULT_SOURCE, Installed::Setup).expect("read");
        assert_eq!((setup.version.as_str(), setup.url.as_str(), setup.size), ("0.51.0", "https://x/a.exe", 2000));
        assert_eq!(setup.sha256, "cd".repeat(32));
        let zip = parse_manifest(github.as_bytes(), DEFAULT_SOURCE, Installed::Loose).expect("read");
        assert_eq!((zip.url.as_str(), zip.file_name.as_str(), zip.sha256.as_str()), ("https://x/a.zip", "Wavy-Flo-0.51.0.zip", sum.as_str()));
        let own = br#"{"versions": [
            {"version": "0.60", "url": "builds/0.60.exe", "preview": true},
            {"version": "0.52", "url": "builds/0.52.exe", "sha256": "short"},
            {"version": "0.53", "url": "/all/0.53.exe", "notes": "Fixes."}]}"#;
        let newest = parse_manifest(own, "https://example.org/wavy/versions.json", Installed::Loose).expect("read");
        assert_eq!((newest.version.as_str(), newest.url.as_str(), newest.file_name.as_str()), ("0.53", "https://example.org/all/0.53.exe", "0.53.exe"));
        let relative = parse_manifest(br#"{"version": "0.52", "url": "builds/0.52.exe"}"#, "https://example.org/wavy/versions.json", Installed::Loose).expect("read");
        assert_eq!(relative.url, "https://example.org/wavy/builds/0.52.exe");
        assert!(parse_manifest(b"[1, 2]", "", Installed::Loose).is_none());
        assert!(parse_manifest(br#"{"version": "1.0"}"#, "", Installed::Loose).is_none());
        // A copy the .msi installed takes the .msi, whatever else is there.
        let three = r#"{"tag_name": "v0.52.0", "body": "", "assets": [
            {"name": "Wavy-Flo-RS-0.52.0.zip", "browser_download_url": "https://x/rs.zip", "size": 10},
            {"name": "Wavy-Flo-RS-0.52.0-x64.msi", "browser_download_url": "https://x/rs.msi", "size": 30},
            {"name": "Wavy-Flo-Setup.exe", "browser_download_url": "https://x/rs.exe", "size": 20}]}"#;
        let msi = parse_manifest(three.as_bytes(), DEFAULT_SOURCE, Installed::Msi).expect("read");
        assert_eq!((msi.url.as_str(), msi.file_name.as_str(), msi.size), ("https://x/rs.msi", "Wavy-Flo-RS-0.52.0-x64.msi", 30));
        assert_eq!(parse_manifest(three.as_bytes(), DEFAULT_SOURCE, Installed::Setup).expect("read").url, "https://x/rs.exe");
        // A Mac takes what is made for one, and nothing else.
        let none = parse_manifest(three.as_bytes(), DEFAULT_SOURCE, Installed::Mac).expect("a version");
        assert_eq!((none.version.as_str(), none.url.as_str()), ("0.52.0", ""));
        let four = three.replace("\"assets\": [", "\"assets\": [{\"name\": \"Wavy-Flo-RS-0.52.0-mac.dmg\", \"browser_download_url\": \"https://x/rs.dmg\", \"size\": 40},");
        assert_eq!(parse_manifest(four.as_bytes(), DEFAULT_SOURCE, Installed::Mac).expect("read").url, "https://x/rs.dmg");
        assert_eq!(parse_manifest(four.as_bytes(), DEFAULT_SOURCE, Installed::Loose).expect("read").url, "https://x/rs.zip");
        assert!(parse_manifest(own, "https://example.org/wavy/versions.json", Installed::Mac).is_none());
        assert_eq!(parse_manifest(br#"{"version": "0.52", "url": "builds/0.52.exe"}"#, "", Installed::Mac).expect("a version").url, "");
        let image = parse_manifest(br#"{"version": "0.52", "url": "https://x/0.52.dmg?key=1"}"#, "", Installed::Mac).expect("read");
        assert_eq!((image.url.as_str(), image.file_name.as_str()), ("https://x/0.52.dmg?key=1", "0.52.dmg"));
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(replace_ignoring_case("C:\\Users\\Bob\\x and bob", "bob", "<user>"), "C:\\Users\\<user>\\x and <user>");
    }

    /// The latest release where updates are asked for is the C++ program's
    /// until this one's is made that: older than any of these, so nothing is
    /// offered, and no complaint made of it either, however this copy came here.
    #[test]
    fn the_cpp_programs_release_is_no_update() {
        let latest = r#"{"tag_name": "v0.43.1", "body": "", "assets": [{"name": "Wavy-Flo-0.43.1-win64.zip", "browser_download_url": "https://x/a.zip", "size": 1000}]}"#;
        for installed in [Installed::Msi, Installed::Setup, Installed::Loose, Installed::Mac] {
            let told = parse_manifest(latest.as_bytes(), DEFAULT_SOURCE, installed).expect("a version");
            assert!(compare_versions(&told.version, VERSION).is_lt(), "{}", told.version);
        }
    }

    /// The address itself asked, as Help > Check for Updates asks it: it
    /// answers, and with a version that is read. (By hand, before a release:
    /// it needs the network.)
    #[test]
    #[ignore]
    fn the_update_address_answers() {
        let (status, body, from) = ask(DEFAULT_SOURCE).expect("an answer");
        assert_eq!(status, 200);
        let told = parse_manifest(&body, &from, installed()).expect("a version");
        println!("{DEFAULT_SOURCE}: {} ({}), against {VERSION}: {:?}", told.version, told.file_name, compare_versions(&told.version, VERSION));
    }

    /// A folder of one's own as the update address (what
    /// installer/publish_release.py --folder writes): its versions.json read,
    /// the newest .msi found beside it, copied as a download is and checked.
    #[test]
    fn an_update_from_a_folder_of_ones_own() {
        let folder = std::env::temp_dir().join(format!("wavy-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let msi = b"not really an installer, but bytes to check";
        std::fs::write(folder.join("Wavy-Flo-RS-9.1.0-x64.msi"), msi).unwrap();
        let sum = wavy_core::sha256::file_sha256(&folder.join("Wavy-Flo-RS-9.1.0-x64.msi")).expect("summed");
        let listed = format!(
            r#"{{"versions": [
                {{"version": "9.0.0", "url": "Wavy-Flo-RS-9.0.0-x64.msi"}},
                {{"version": "9.1.0", "url": "Wavy-Flo-RS-9.1.0-x64.msi", "sha256": "{sum}", "size": {}, "notes": "What is new."}}]}}"#,
            msi.len()
        );
        std::fs::write(folder.join("versions.json"), listed).unwrap();
        let (status, body, from) = ask(&folder.to_string_lossy()).expect("read");
        assert_eq!(status, 200);
        let info = parse_manifest(&body, &from, Installed::Msi).expect("a version");
        assert_eq!((info.version.as_str(), info.notes.as_str(), info.sha256.as_str()), ("9.1.0", "What is new.", sum.as_str()));
        assert_eq!(Path::new(&info.url), folder.join("Wavy-Flo-RS-9.1.0-x64.msi"));
        assert!(compare_versions(&info.version, VERSION).is_gt());
        // Fetched as Update fetches a file here, and whole.
        let part = folder.join("fetched.part");
        assert_eq!(copy_file(Path::new(&info.url), &part, &mut |_, _| true), Ok(200));
        assert_eq!(wavy_core::sha256::file_sha256(&part).as_deref(), Some(sum.as_str()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The .msi's update: Wavy-Flo gone first, then Windows Installer with its
    /// small window and no questions, then Wavy-Flo opened again.
    #[test]
    fn an_msi_update_waits_installs_and_opens_again() {
        let args = msi_update_args(Path::new("C:/t/u.ps1"), Path::new("C:/d/Wavy-Flo-RS-0.53.0-x64.msi"), Some(Path::new("C:/p/Wavy-Flo-RS.exe")), 4242, "0.53.0");
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[..7], ["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", "C:/t/u.ps1"]);
        assert_eq!(&args[7..], ["-Msi", "C:/d/Wavy-Flo-RS-0.53.0-x64.msi", "-Exe", "C:/p/Wavy-Flo-RS.exe", "-WaitPid", "4242", "-Version", "0.53.0"]);
        // As Wavy-Flo closes: nothing opened after.
        let closing: Vec<String> = msi_update_args(Path::new("C:/t/u.ps1"), Path::new("C:/d/u.msi"), None, 7, "0.53.0").iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&closing[7..], ["-Msi", "C:/d/u.msi", "-WaitPid", "7", "-Version", "0.53.0"]);
        let wait = MSI_INSTALL.find("Wait-Process").expect("waits");
        let install = MSI_INSTALL.find("msiexec.exe").expect("installs");
        let open = MSI_INSTALL.rfind("Start-Process -FilePath $Exe").expect("opens again");
        assert!(wait < install && install < open);
        // Out of sight, no window of Windows Installer's own: a small one of its own instead.
        assert!(MSI_INSTALL.contains("'/qn'") && MSI_INSTALL.contains("'/norestart'") && !MSI_INSTALL.contains("'/passive'"));
        assert!(MSI_INSTALL.find("$splash.Show()").expect("says so") < install && MSI_INSTALL.contains(UPDATE_RESULT));
        // All of them on Wavy-Flo's own page.
        let page = "/Kibo4aa/Wavy-Flo-Releases";
        assert!(DEFAULT_SOURCE.ends_with(&format!("{page}/releases/latest")) && DOWNLOADS.contains(page) && WHAT_IS_NEW.contains(page));
    }

    /// The zip's update: Wavy-Flo gone first, then unpacked (not by a module of
    /// PowerShell's, which may be another one's), copied over the folder, what came
    /// of it left for the next Wavy-Flo, and that one opened.
    #[test]
    fn a_zip_update_unpacks_copies_and_tells() {
        let steps = ["Wait-Process", "::ExtractToDirectory($Zip, $stage)", "robocopy $root $Target", UPDATE_RESULT, "Start-Process -FilePath $Exe"];
        let at = steps.map(|what| ZIP_INSTALL.rfind(what).unwrap_or_else(|| panic!("no {what}")));
        assert!(at.is_sorted(), "{at:?}");
        assert!(!ZIP_INSTALL.contains("Expand-Archive -"));
    }

    /// Updated: newer than the version last opened, or -- none remembered
    /// (0.52.0 and before) -- put in a moment ago by the older updater; an
    /// update that did not go in, read from what the script wrote.
    #[test]
    fn an_update_is_said_once_and_a_failed_one_too() {
        assert!(updated_since("0.0.1", false));
        assert!(!updated_since(VERSION, true));
        assert!(!updated_since("999.0.0", false));
        assert!(updated_since("", true) && !updated_since("", false));
        assert_eq!(failed_update("0.53.0 0"), None);
        assert_eq!(failed_update("0.53.0 3010"), None);
        assert_eq!(failed_update("0.53.0 1603\r\n"), Some(("0.53.0".to_string(), 1603)));
        assert_eq!(failed_update("0.53.0 -1"), Some(("0.53.0".to_string(), -1)));
        assert_eq!(failed_update(""), None);
    }

    /// The offer of an update comes up once what was said before it is read: one that
    /// asks, and one that is downloaded and ready.
    #[test]
    fn an_offer_waits_for_what_is_said() {
        for ready in [false, true] {
            let mut s = State::for_tests();
            (s.help.started, s.help.message) = (true, Some(("Wavy-Flo Update".into(), "It did not go in.".into())));
            let mut offer = Panel::new(UpdateInfo { version: "999.0.0".into(), ..UpdateInfo::default() });
            (offer.background, offer.done) = (ready, ready.then(|| "u.msi".into()));
            s.help.panel = Some(offer);
            let ctx = egui::Context::default();
            // Whether what was said is on the screen, and the offer.
            let mut up = |s: &mut State| {
                let mut words = String::new();
                for _ in 0..4 {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| frame(ui.ctx(), s));
                    out.textures_delta.clear();
                    words = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text()) } else { None }).collect();
                }
                (words.contains("It did not go in."), words.contains("999.0.0"))
            };
            assert_eq!(up(&mut s), (true, false), "ready: {ready}");
            s.help.message = None;
            assert_eq!(up(&mut s), (false, true), "ready: {ready}");
        }
    }

    /// A report of a black preview, its pictures drawn by `graphics`.
    fn a_report(graphics: String) -> Report {
        Report {
            words: "The preview is black.\nIt was not yesterday.".into(),
            pictures: Vec::new(),
            current: None,
            with_viewer: false,
            with_logs: false,
            contact: String::new(),
            status: String::new(),
            graphics,
            id: "0a1b2c3d".into(),
            crash: String::new(),
            log: String::new(),
            viewer: None,
            shown: None,
            sending: None,
        }
    }

    /// The names and values the channel shows under a report's words, as it reads
    /// them from the message.
    fn fields_sent(report: &Report) -> Vec<(String, String)> {
        let (body, _) = report.message().expect("a message");
        let body = String::from_utf8(body).expect("text");
        let (_, rest) = body.split_once("\r\n\r\n").expect("the words' part");
        let doc = wavy_core::json::parse(rest.split_once("\r\n--").expect("its end").0.as_bytes());
        let Json::Object(sent) = Json::read(&doc, doc.root()) else { panic!("no JSON: {rest}") };
        let embeds = sent.get("embeds").and_then(Json::as_array).expect("an embed");
        let fields = embeds[0].as_object().and_then(|e| e.get("fields")).and_then(Json::as_array).expect("fields");
        fields.iter().filter_map(Json::as_object).map(|f| (text_of(f, "name"), text_of(f, "value"))).collect()
    }

    /// The card by its own name and whether it is used; that there is none, and
    /// why, where there is none -- whatever is chosen.
    #[test]
    fn a_report_says_which_card_draws() {
        let card = "NVIDIA GeForce RTX 5050 Laptop GPU/PCIe/SSE2";
        assert_eq!(graphics_said(Some(Some(card)), "", true), format!("{card}, CPU + GPU rendering"));
        assert_eq!(graphics_said(Some(Some(card)), "", false), format!("{card} (not used), CPU rendering"));
        for chosen in [true, false] {
            assert_eq!(graphics_said(Some(None), "its OpenGL is 1.1,\n and 3.3 is needed", chosen), "No usable graphics card (its OpenGL is 1.1, and 3.3 is needed), CPU rendering");
        }
        assert_eq!(graphics_said(None, "", true), "The graphics card has not answered yet, CPU + GPU rendering");
        assert_eq!(graphics_said(None, "", false), "The graphics card has not answered yet, CPU rendering");
    }

    /// The card goes to the channel as "Show what is sent" shows it, whatever is
    /// in its name, and with it no more about the computer than before.
    #[test]
    fn a_report_sends_the_card_it_shows() {
        let drawn = r#"Someone's "Card" \ 5é {1}, CPU + GPU rendering"#;
        let mut report = a_report(drawn.into());
        assert!(report.what_is_sent().lines().any(|l| l == format!("Graphics: {drawn}")), "{}", report.what_is_sent());
        let of = |name: &str, value: &str| (name.to_string(), value.to_string());
        let told = vec![of("Version", VERSION), of("System", &system_name()), of("Graphics", drawn)];
        assert_eq!(fields_sent(&report), told);
        report.contact = " wavy#1 ".into();
        assert_eq!(fields_sent(&report), [told, vec![of("Contact", "wavy#1")]].concat());
        // More than the channel takes in one value, and it would refuse them all.
        report.graphics = "é".repeat(5000);
        assert_eq!(fields_sent(&report)[2].1.chars().count(), 1000);
    }

    /// Report a Problem opened here: this computer's own card, or why it has none.
    #[test]
    fn a_report_opens_with_this_computers_card() {
        let card = Some(wavy_gpu::card().map(wavy_gpu::Card::description));
        let mut s = State::for_tests();
        open_report(&mut s);
        let report = s.help.report.expect("the window");
        // (Whether it is used is for the whole program to choose, not for a test.)
        let said = [true, false].map(|chosen| graphics_said(card, &wavy_gpu::why_not(), chosen));
        assert!(said.contains(&report.graphics), "{} is none of {said:?}", report.graphics);
        assert!(report.what_is_sent().contains(&report.graphics));
    }
}
