//! Extensions (extensions.cpp): what someone made for Wavy-Flo, put in and
//! taken out as one piece -- panels (scripts that build a panel docked in
//! the editor), commands (scripts run from a menu, with a shortcut if they
//! like), scripts run as Wavy-Flo starts, and effects (.wfx packs). One
//! folder each, described by its extension.json:
//!
//!   {
//!     "id": "studio.quick-tools",      letters, digits, '.', '-' and '_'
//!     "name": "Quick Tools",
//!     "version": "1.0.0",
//!     "author": "Someone",
//!     "description": "What it does, in a line or two.",
//!     "wavyFlo": "0.43",               the oldest Wavy-Flo it works with (optional)
//!     "panels":   [{ "title": "Quick Tools", "script": "panel.js" }],
//!     "commands": [{ "title": "Center Layers", "script": "center.js", "shortcut": "Ctrl+Alt+E" }],
//!     "startup":  ["startup.js"],
//!     "effects":  ["effects"]          folders inside it holding .wfx files
//!   }
//!
//! Extensions live in "extensions" beside the program (the ones that come
//! with it) and in Documents/Wavy-Flo/Extensions (the ones put in); one of the
//! person's own replaces one beside the program with the same id. To pass one
//! on, the folder is zipped as a package, *.wfext. A script dropped straight
//! into an extensions folder is taken as a panel of its own.

use std::collections::HashMap;
use std::path::Path;

use wavy_core::project::{Json, Object};

use crate::paths::{clean_path, documents, file_name, program_folder};
use crate::zip;

const MANIFEST: &str = "extension.json";

/// The program's own version, which an extension's "wavyFlo" is held to.
pub const WAVY_FLO_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// In the menu, and the panel's title.
    pub title: String,
    /// Absolute, inside the extension's folder.
    pub script: String,
    /// A command's, may be empty.
    pub shortcut: String,
}

#[derive(Clone, Debug, Default)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub minimum_version: String,
    /// Absolute.
    pub folder: String,
    /// Beside the program: put away by replacing the program's files, not from inside it.
    pub built_in: bool,
    /// A lone script in an extensions folder, used as a panel.
    pub loose: bool,
    /// Not turned off in the manager.
    pub enabled: bool,
    /// Why it is not used, when it is not.
    pub problem: String,
    pub panels: Vec<Part>,
    pub commands: Vec<Part>,
    pub startup: Vec<String>,
    pub effect_folders: Vec<String>,
}

impl Extension {
    pub fn usable(&self) -> bool {
        self.enabled && self.problem.is_empty()
    }
}

/// Where extensions are looked for: beside the program first, then the
/// person's own folder.
pub fn extension_folders() -> Vec<String> {
    vec![format!("{}/extensions", program_folder()), user_extensions_folder()]
}

pub fn user_extensions_folder() -> String {
    format!("{}/Wavy-Flo/Extensions", documents())
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        && !id.contains("..")
}

/// `relative` inside `folder`, or None when it would lead out of it.
fn inside(folder: &str, relative: &str) -> Option<String> {
    if relative.is_empty() || Path::new(relative).is_absolute() || relative.contains(':') || relative.starts_with('/') || relative.starts_with('\\') {
        return None;
    }
    let root = clean_path(folder);
    let path = clean_path(&format!("{root}/{relative}"));
    path.to_lowercase().starts_with(&format!("{}/", root.to_lowercase())).then_some(path)
}

/// A name from a package's entry, safe to write under a folder.
fn safe_entry(name: &str) -> bool {
    !(name.is_empty() || name.starts_with('/') || name.starts_with('\\') || name.contains(':')) && !name.replace('\\', "/").split('/').any(|p| p == "..")
}

fn strings(v: Option<&Json>) -> Vec<String> {
    match v {
        Some(Json::String(s)) => vec![s.to_string()],
        Some(Json::Array(items)) => items.iter().filter_map(|i| match i {
            Json::String(s) => Some(s.to_string()),
            _ => None,
        }).collect(),
        _ => Vec::new(),
    }
}

fn text_or(o: &Object, key: &str, default: &str) -> String {
    match o.get(key) {
        Some(Json::String(s)) => s.to_string(),
        _ => default.to_string(),
    }
}

/// compareVersions: dotted numbers, the missing ones 0.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p.cmp(&q);
        }
    }
    std::cmp::Ordering::Equal
}

fn complete_base_name(path: &str) -> String {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name.clone(), |(b, _)| b.to_string())
}

fn from_manifest(manifest: &Object, folder: &str) -> Result<Extension, String> {
    let folder = crate::paths::absolute(folder);
    let mut out = Extension { folder: folder.clone(), ..Extension::default() };
    out.id = text_or(manifest, "id", &file_name(&folder)).trim().to_string();
    if !valid_id(&out.id) {
        return Err(format!("\"{}\" is not an id Wavy-Flo can use (letters, digits, '.', '-', '_')", out.id));
    }
    out.name = text_or(manifest, "name", &out.id).trim().to_string();
    out.version = text_or(manifest, "version", "").trim().to_string();
    out.author = text_or(manifest, "author", "").trim().to_string();
    out.description = text_or(manifest, "description", "").trim().to_string();
    out.minimum_version = text_or(manifest, "wavyFlo", "").trim().to_string();
    let mut missing = Vec::new();
    let parts = |key: &str, missing: &mut Vec<String>| -> Vec<Part> {
        let mut list = Vec::new();
        for v in manifest.get(key).and_then(Json::as_array).unwrap_or(&[]) {
            let o = v.as_object().cloned().unwrap_or_default();
            let script = text_or(&o, "script", "");
            let mut part = Part { title: text_or(&o, "title", "").trim().to_string(), shortcut: text_or(&o, "shortcut", "").trim().to_string(), script: String::new() };
            if part.title.is_empty() {
                part.title = complete_base_name(&script);
            }
            match inside(&folder, &script).filter(|p| Path::new(p).is_file()) {
                Some(p) => {
                    part.script = p;
                    list.push(part);
                }
                None => missing.push(script),
            }
        }
        list
    };
    out.panels = parts("panels", &mut missing);
    out.commands = parts("commands", &mut missing);
    for script in strings(manifest.get("startup")) {
        match inside(&folder, &script).filter(|p| Path::new(p).is_file()) {
            Some(p) => out.startup.push(p),
            None => missing.push(script),
        }
    }
    for effects in strings(manifest.get("effects")) {
        match inside(&folder, &effects).filter(|p| Path::new(p).is_dir()) {
            Some(p) => out.effect_folders.push(p),
            None => missing.push(effects),
        }
    }
    if !missing.is_empty() {
        out.problem = format!("missing: {}", missing.join(", "));
    } else if !out.minimum_version.is_empty() && compare_versions(WAVY_FLO_VERSION, &out.minimum_version).is_lt() {
        out.problem = format!("needs Wavy-Flo {} or newer", out.minimum_version);
    } else if out.panels.is_empty() && out.commands.is_empty() && out.startup.is_empty() && out.effect_folders.is_empty() {
        out.problem = "it has no panel, command, start-up script or effect".into();
    }
    out.enabled = enabled(&out.id);
    Ok(out)
}

fn read_manifest(bytes: &[u8]) -> Result<Object, String> {
    let doc = wavy_core::json::parse(bytes);
    if doc.error().0 != 0 {
        return Err(format!("{MANIFEST} cannot be read"));
    }
    match Json::read(&doc, doc.root()) {
        Json::Object(o) => Ok(o),
        _ => Err(format!("{MANIFEST} cannot be read: it is not an object")),
    }
}

/// readExtension: one extension's folder read.
pub fn read_extension(folder: &str) -> Result<Extension, String> {
    let manifest = Path::new(folder).join(MANIFEST);
    let bytes = std::fs::read(&manifest).map_err(|_| format!("{folder} has no {MANIFEST}"))?;
    from_manifest(&read_manifest(&bytes)?, folder)
}

fn names_in(folder: &str, dirs: bool) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|d| d.flatten().filter(|e| e.path().is_dir() == dirs).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// findExtensions: every extension in `folders` (extension_folders() when
/// empty); one of a later folder replaces an earlier one with the same id.
pub fn find_extensions(given: &[String]) -> Vec<Extension> {
    let folders = if given.is_empty() { extension_folders() } else { given.to_vec() };
    let program = clean_path(&format!("{}/extensions", program_folder())).to_lowercase();
    let mut found: Vec<Extension> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for folder in folders {
        if !Path::new(&folder).is_dir() {
            continue;
        }
        let built_in = clean_path(&crate::paths::absolute(&folder)).to_lowercase() == program;
        let mut here = Vec::new();
        for name in names_in(&folder, true) {
            let path = format!("{}/{name}", clean_path(&folder));
            if !Path::new(&path).join(MANIFEST).exists() {
                continue;
            }
            let mut e = read_extension(&path).unwrap_or_else(|problem| Extension { id: name.clone(), name: name.clone(), folder: path.clone(), problem, ..Default::default() });
            e.built_in = built_in;
            here.push(e);
        }
        // A lone script: a panel of its own.
        for name in names_in(&folder, false) {
            let lower = name.to_lowercase();
            if !(lower.ends_with(".js") || lower.ends_with(".jsx") || lower.ends_with(".jsxbin")) {
                continue;
            }
            let path = format!("{}/{name}", crate::paths::absolute(&folder));
            let base = complete_base_name(&name);
            let id = format!("script.{base}");
            here.push(Extension {
                enabled: enabled(&id),
                id,
                name: base.clone(),
                folder: crate::paths::absolute(&folder),
                loose: true,
                built_in,
                panels: vec![Part { title: base, script: path, shortcut: String::new() }],
                ..Default::default()
            });
        }
        for e in here {
            let key = e.id.to_lowercase();
            match by_id.get(&key) {
                Some(&at) => found[at] = e,
                None => {
                    by_id.insert(key, found.len());
                    found.push(e);
                }
            }
        }
    }
    found
}

/// Turned off in the manager: kept by id. Everything is on until then.
pub fn enabled(id: &str) -> bool {
    !crate::settings::list("extensions", "off").iter().any(|x| x == id)
}

pub fn set_enabled(id: &str, on: bool) {
    let mut off: Vec<String> = crate::settings::list("extensions", "off").into_iter().filter(|x| x != id).collect();
    if !on {
        off.push(id.to_string());
    }
    crate::settings::set_list("extensions", "off", &off);
}

/// Where a package keeps its extension.json: at its top, or in its one folder.
fn package_prefix(z: &zip::Reader) -> Option<String> {
    let mut found = None;
    for e in z.entries.iter().filter(|e| !e.is_dir) {
        if e.name == MANIFEST {
            return Some(String::new());
        }
        if e.name.ends_with(&format!("/{MANIFEST}")) && e.name.matches('/').count() == 1 && found.is_none() {
            found = Some(e.name[..e.name.len() - MANIFEST.len()].to_string());
        }
    }
    found
}

/// The package's files under `prefix` written into `folder`.
fn unpack(z: &zip::Reader, prefix: &str, folder: &str) -> Result<(), String> {
    for e in &z.entries {
        if !e.name.starts_with(prefix) || e.name.len() == prefix.len() {
            continue;
        }
        let relative = &e.name[prefix.len()..];
        if !safe_entry(relative) {
            return Err(format!("it tries to write outside its own folder ({relative})"));
        }
        let path = Path::new(folder).join(relative);
        if e.is_dir {
            let _ = std::fs::create_dir_all(&path);
        } else {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let data = z.data(e).ok_or_else(|| format!("{relative} cannot be read from the package"))?;
            std::fs::write(&path, data).map_err(|_| format!("a file cannot be written: {}", path.display()))?;
        }
    }
    Ok(())
}

fn open_package(package: &str) -> Result<(zip::Reader, String, Object), String> {
    let z = zip::Reader::open(package).ok_or("it is not a package Wavy-Flo can open (a .wfext is a zip)")?;
    let prefix = package_prefix(&z).ok_or(format!("it holds no {MANIFEST}"))?;
    let bytes = z.file(&format!("{prefix}{MANIFEST}")).ok_or(format!("it holds no {MANIFEST}"))?;
    let manifest = read_manifest(&bytes)?;
    Ok((z, prefix, manifest))
}

/// peekExtension: what a package holds, without putting it in.
pub fn peek_extension(package: &str) -> Result<Extension, String> {
    let (z, prefix, manifest) = open_package(package)?;
    let scratch = std::env::temp_dir().join(format!("wavy-peek-{}-{}", std::process::id(), crate::zip::crc32(package.as_bytes())));
    let scratch = scratch.to_string_lossy().into_owned();
    let _ = std::fs::remove_dir_all(&scratch);
    let read = unpack(&z, &prefix, &scratch).and_then(|()| from_manifest(&manifest, &scratch));
    let _ = std::fs::remove_dir_all(&scratch);
    read
}

/// installExtension: a package put in `into` (the person's own folder when
/// empty), as a folder named after its id; one already there replaced only
/// with `replace`. Its id.
pub fn install_extension(package: &str, replace: bool, into: &str) -> Result<String, String> {
    let (z, prefix, manifest) = open_package(package)?;
    let id = text_or(&manifest, "id", &complete_base_name(package)).trim().to_string();
    if !valid_id(&id) {
        return Err(format!("\"{id}\" is not an id Wavy-Flo can use"));
    }
    let root = if into.is_empty() { user_extensions_folder() } else { into.to_string() };
    let target = format!("{}/{id}", clean_path(&root));
    if Path::new(&target).exists() && !replace {
        return Err(format!("\"{id}\" is put in already"));
    }
    // Unpacked beside its place first, so a package that fails half way
    // leaves what was there as it was.
    let fresh = format!("{target}.installing");
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh).map_err(|_| format!("its folder cannot be made: {fresh}"))?;
    if let Err(why) = unpack(&z, &prefix, &fresh) {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(why);
    }
    if Path::new(&target).exists() && std::fs::remove_dir_all(&target).is_err() {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err("the one put in before cannot be taken out (is a file of it open?)".into());
    }
    if std::fs::rename(&fresh, &target).is_err() {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err("its folder cannot be put in place".into());
    }
    Ok(id)
}

/// QFile::moveToTrash: to the Recycle Bin.
fn to_trash(path: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
        let mut from: Vec<u16> = path.replace('/', "\\").encode_utf16().collect();
        from.extend([0, 0]);
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: windows::core::PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
            ..Default::default()
        };
        // SAFETY: the shell's own call; `from` ends with two NULs and outlives it.
        unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// removeExtension: the extension's folder put away (to the Recycle Bin).
/// Only the person's own: one beside the program stays.
pub fn remove_extension(e: &Extension) -> Result<(), String> {
    if e.built_in {
        return Err("it comes with Wavy-Flo; turn it off instead".into());
    }
    if e.loose {
        for panel in &e.panels {
            if !to_trash(&panel.script) && std::fs::remove_file(&panel.script).is_err() {
                return Err("its file cannot be taken out".into());
            }
        }
        return Ok(());
    }
    let folder = clean_path(&e.folder);
    if !folder.to_lowercase().starts_with(&format!("{}/", clean_path(&user_extensions_folder()).to_lowercase())) {
        return Err("it is not in your extensions folder".into());
    }
    if to_trash(&folder) || std::fs::remove_dir_all(&folder).is_ok() {
        Ok(())
    } else {
        Err("its folder cannot be taken out (is a file of it open?)".into())
    }
}

fn files_under(folder: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// packExtension: the extension's folder as a package to pass on.
pub fn pack_extension(folder: &str, package: &str) -> Result<(), String> {
    let e = read_extension(folder)?;
    let mut files = Vec::new();
    files_under(Path::new(folder), &mut files);
    files.sort();
    let mut w = zip::Writer::default();
    for path in files {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let relative = path.strip_prefix(folder).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        w.add(&format!("{}/{relative}", e.id), &bytes);
    }
    let partial = format!("{package}.saving");
    std::fs::write(&partial, w.finish()).and_then(|()| std::fs::rename(&partial, package)).map_err(|why| {
        let _ = std::fs::remove_file(&partial);
        format!("the package cannot be written: {why}")
    })
}

/// createExtensionTemplate: a new extension to start from -- a panel, a
/// command and a start-up script -- in `into` (the person's own folder when
/// empty). Its folder.
pub fn create_extension_template(name: &str, into: &str) -> Result<String, String> {
    let mut slug = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    let slug = if slug.is_empty() { "my-extension".to_string() } else { slug };
    let id = format!("my.{}", &slug[..slug.len().min(48)]);
    let root = if into.is_empty() { user_extensions_folder() } else { into.to_string() };
    let mut folder = format!("{}/{id}", clean_path(&root));
    let mut n = 2;
    while Path::new(&folder).exists() {
        folder = format!("{}/{id}-{n}", clean_path(&root));
        n += 1;
    }
    std::fs::create_dir_all(&folder).map_err(|_| format!("its folder cannot be made: {folder}"))?;
    let title = if name.trim().is_empty() { "My Extension".to_string() } else { name.trim().to_string() };
    let quoted = |s: &str| String::from_utf16_lossy(&wavy_core::jsxbin::string_literal(&s.encode_utf16().collect::<Vec<_>>()));
    let manifest = format!(
        "{{\n    \"author\": \"\",\n    \"commands\": [\n        {{\n            \"script\": \"center.js\",\n            \"title\": \"Center Selected Layers\"\n        }}\n    ],\n    \"description\": \"Made from Wavy-Flo's starter: a panel, a command and a start-up script.\",\n    \"id\": {},\n    \"name\": {},\n    \"panels\": [\n        {{\n            \"script\": \"panel.js\",\n            \"title\": {}\n        }}\n    ],\n    \"startup\": [\n        \"startup.js\"\n    ],\n    \"version\": \"1.0.0\",\n    \"wavyFlo\": \"{WAVY_FLO_VERSION}\"\n}}\n",
        quoted(&file_name(&folder)),
        quoted(&title),
        quoted(&title)
    );
    let panel = "// The extension's panel (Window > Extensions). `this` is the Panel it is\n\
// docked in; each button press is one Undo step. See SCRIPTING.md for the\n\
// wavy API and EXTENSIONS.md for what an extension can hold.\n\
(function (panel) {\n\
  panel.orientation = 'column';\n\
  panel.alignChildren = ['fill', 'top'];\n\
  panel.spacing = 6;\n\
  var info = panel.add('statictext', undefined, 'Selected layers:');\n\
  var fade = panel.add('button', undefined, 'Fade In (10 frames)');\n\
  var title = panel.add('button', undefined, 'Add a Title');\n\
  fade.onClick = function () {\n\
    var at = Math.round(wavy.project.frame);\n\
    wavy.project.selection.forEach(function (layer) {\n\
      layer.opacity.setAt(at, 0);\n\
      layer.opacity.setAt(at + 10, 1);\n\
    });\n\
  };\n\
  title.onClick = function () {\n\
    var main = wavy.project.active;\n\
    var text = main.addText('Title', { name: 'Title', fontSize: 120 });\n\
    text.position = [main.width / 2, main.height / 2];\n\
    text.select();\n\
  };\n\
  wavy.on('selection', function () {\n\
    info.text = 'Selected layers: ' + wavy.project.selection.length;\n\
  });\n\
  panel.layout.layout(true);\n\
})(this);\n";
    let center = "// A command (Window > Extensions): puts the selected layers in the middle of the Main.\n\
var main = wavy.project.active;\n\
wavy.project.selection.forEach(function (layer) {\n\
  layer.position = [main.width / 2, main.height / 2];\n\
});\n";
    let startup = format!(
        "// Runs once as Wavy-Flo starts, while the extension is on: a place for\n// wavy.app.addCommand, wavy.on and settings. Left quiet here.\nwavy.log('{} is ready');\n",
        title.replace('\\', "\\\\").replace('\'', "\\'")
    );
    for (file, bytes) in [(MANIFEST, manifest.as_bytes()), ("panel.js", panel.as_bytes()), ("center.js", center.as_bytes()), ("startup.js", startup.as_bytes())] {
        std::fs::write(Path::new(&folder).join(file), bytes).map_err(|_| format!("a file cannot be written: {file}"))?;
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("wavy-extension-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).unwrap();
        clean_path(&p.to_string_lossy())
    }

    /// The Qt program's --extensions-self-test, in Rust.
    #[test]
    fn extensions_made_packed_put_in_and_found() {
        let root = scratch();
        let mine = format!("{root}/mine");
        std::fs::create_dir_all(&mine).unwrap();
        // A starter, read back.
        let folder = create_extension_template("Quick Tools", &mine).expect("a starter");
        let e = read_extension(&folder).expect("it reads back");
        assert!(e.problem.is_empty(), "{}", e.problem);
        assert_eq!((e.id.as_str(), e.name.as_str(), e.panels.len(), e.commands.len(), e.startup.len()), ("my.quick-tools", "Quick Tools", 1, 1, 1));
        assert_eq!(e.commands[0].title, "Center Selected Layers");
        // Packed and put in again elsewhere.
        let package = format!("{root}/quick-tools.wfext");
        pack_extension(&folder, &package).expect("packed");
        let peeked = peek_extension(&package).expect("peeked");
        assert_eq!((peeked.id.as_str(), peeked.panels.len()), (e.id.as_str(), 1));
        let other = format!("{root}/other");
        let id = install_extension(&package, false, &other).expect("put in");
        assert_eq!(id, e.id);
        let installed = read_extension(&format!("{other}/{id}")).expect("read back whole");
        assert!(installed.problem.is_empty());
        assert_eq!(file_name(&installed.panels[0].script), "panel.js");
        assert!(install_extension(&package, false, &other).is_err(), "the same id again asks to replace it");
        install_extension(&package, true, &other).expect("replaced when told to");
        assert!(!Path::new(&format!("{other}/{id}.installing")).exists());
        // A package that reaches outside its folder is refused, and writes nothing.
        let mut w = zip::Writer::default();
        w.add(MANIFEST, br#"{"id":"bad.one","name":"Bad","commands":[{"title":"x","script":"x.js"}]}"#);
        w.add("x.js", b"1;");
        w.add("inner/../../escaped.txt", b"out");
        let bad = format!("{root}/bad.wfext");
        std::fs::write(&bad, w.finish()).unwrap();
        assert!(install_extension(&bad, false, &other).is_err());
        assert!(!Path::new(&format!("{root}/escaped.txt")).exists() && !Path::new(&format!("{other}/bad.one")).exists());
        // A manifest pointing outside its own folder, or at nothing.
        let odd = format!("{mine}/odd");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(format!("{odd}/{MANIFEST}"), r#"{"id":"odd","panels":[{"title":"P","script":"../my.quick-tools/panel.js"}],"commands":[{"script":"none.js"}]}"#).unwrap();
        let o = read_extension(&odd).unwrap();
        assert!(o.panels.is_empty() && o.commands.is_empty() && o.problem.contains("missing"), "{}", o.problem);
        std::fs::write(format!("{odd}/{MANIFEST}"), r#"{"id":"odd","wavyFlo":"99.0","startup":["s.js"]}"#).unwrap();
        std::fs::write(format!("{odd}/s.js"), "1;").unwrap();
        assert!(read_extension(&odd).unwrap().problem.contains("99.0"));
        // Found in folders, a later one replacing an earlier one with the same
        // id, and a lone script taken as a panel.
        std::fs::write(format!("{other}/Loose Panel.jsx"), "// a panel\n").unwrap();
        let all = find_extensions(&[other.clone(), mine.clone()]);
        let quick: Vec<&Extension> = all.iter().filter(|x| x.id == "my.quick-tools").collect();
        assert_eq!(quick.len(), 1);
        assert!(quick[0].folder.starts_with(&mine), "{}", quick[0].folder);
        assert_eq!(all.iter().filter(|x| x.loose && x.name == "Loose Panel").count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
