//! Paths as scripts write them, and a script's text as it runs: its
//! ExtendScript directives worked out before it does (script_host.cpp's
//! nativePath and preprocess).
//!
//!   #include "file"  //@include "file"   the file's text, there
//!   #includepath "a;b"                   where else #include looks
//!   #target, #targetengine, #script, #strict, #engine   read and passed over
//!
//! Every line of the text that runs remembers the file and line it came
//! from, so an error is reported where it was written. A compiled script
//! (.jsxbin, or eval("@JSXBIN@...") in a plain one) is read back into the
//! script it was made from and runs as that.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use wavy_core::jsxbin;

/// Where a line of the text that runs was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub file: String,
    pub line: i32,
}

/// QDir::homePath.
pub fn home() -> String {
    clean_path(&crate::places::home().to_string_lossy())
}

/// QDir::cleanPath: one kind of slash, no "." or "..", no slash at the end.
pub fn clean_path(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let p = path.replace('\\', "/");
    // What stays in front: a drive ("C:"), a share's double slash, or a root.
    let (prefix, rest) = if p.len() >= 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic() {
        let rooted = p[2..].starts_with('/');
        (if rooted { format!("{}/", &p[..2]) } else { p[..2].to_string() }, p[2..].trim_start_matches('/').to_string())
    } else if p.starts_with("//") {
        ("//".to_string(), p[2..].to_string())
    } else if p.starts_with('/') {
        ("/".to_string(), p[1..].to_string())
    } else {
        (String::new(), p.clone())
    };
    let absolute = !prefix.is_empty() && prefix.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|&last| last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    let out = format!("{prefix}{joined}");
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

fn percent_decoded(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// nativePath: a path as ExtendScript writes one -- "/c/Users/...",
/// "~/Documents", a file:// address, or Windows' own -- as this machine
/// names it (with forward slashes, as Qt keeps them).
pub fn native_path(path: &str) -> String {
    let mut p = path.trim().to_string();
    if p.starts_with("~/") || p == "~" {
        p = format!("{}{}", home(), &p[1..]);
    }
    let b = p.as_bytes();
    if b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
        let rest = if p.len() > 3 { &p[3..] } else { "" };
        p = format!("{}:/{}", (b[1] as char).to_ascii_uppercase(), rest);
    }
    if let Some(rest) = p.strip_prefix("file:///") {
        p = rest.to_string();
    }
    clean_path(&percent_decoded(&p))
}

/// QFileInfo::absoluteFilePath, with forward slashes.
pub fn absolute(path: &str) -> String {
    let p = Path::new(path);
    let full = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    clean_path(&full.to_string_lossy())
}

/// QFileInfo::fileName.
pub fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// QFileInfo::absolutePath: the folder it is in.
pub fn folder_of(path: &str) -> String {
    let full = absolute(path);
    match full.rfind('/') {
        Some(0) => "/".into(),
        Some(at) if at == 2 && full.as_bytes()[1] == b':' => full[..3].to_string(),
        Some(at) => full[..at].to_string(),
        None => ".".into(),
    }
}

/// The folder Wavy-Flo.exe is in.
pub fn program_folder() -> String {
    wavy_core::place::folder().map_or_else(|| ".".into(), |p| clean_path(&p.to_string_lossy()))
}

/// The person's Documents folder.
pub fn documents() -> String {
    known_folder(Known::Documents).unwrap_or_else(|| format!("{}/Documents", home()))
}

pub fn desktop() -> String {
    known_folder(Known::Desktop).unwrap_or_else(|| format!("{}/Desktop", home()))
}

/// Where movies go (QStandardPaths::MoviesLocation).
pub fn videos() -> String {
    known_folder(Known::Videos).unwrap_or_else(|| format!("{}/{}", home(), if cfg!(target_os = "macos") { "Movies" } else { "Videos" }))
}

enum Known {
    Documents,
    Desktop,
    Videos,
}

#[cfg(windows)]
fn known_folder(which: Known) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Videos, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    let id = match which {
        Known::Documents => &FOLDERID_Documents,
        Known::Desktop => &FOLDERID_Desktop,
        Known::Videos => &FOLDERID_Videos,
    };
    // SAFETY: the shell's own call; the text it gives is freed after it is read.
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let text = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        text.map(|t| clean_path(&t))
    }
}

/// (An Android program has one folder for all of them, and is told which.)
#[cfg(not(windows))]
fn known_folder(which: Known) -> Option<String> {
    let documents = &wavy_core::place::told()?.documents;
    let folder = if matches!(which, Known::Videos) { documents.join("Movies") } else { documents.clone() };
    Some(clean_path(&folder.to_string_lossy()))
}

/// scriptFolders: "Scripts" beside Wavy-Flo.exe, and the person's own
/// (Documents/Wavy-Flo/Scripts), each with "ScriptUI Panels" inside.
pub fn script_folders() -> Vec<String> {
    vec![format!("{}/Scripts", program_folder()), format!("{}/Wavy-Flo/Scripts", documents())]
}

fn unquote(s: &str) -> String {
    let mut s = s.trim();
    if let Some(stripped) = s.strip_suffix(';') {
        s = stripped.trim();
    }
    let b = s.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
        s = &s[1..s.len() - 1];
    }
    s.to_string()
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// inlineJsxbinEvals: eval("@JSXBIN@...") in a plain script, the compiled
/// part read back into its code (the line count kept).
pub fn inline_jsxbin_evals(text: &str) -> String {
    if !text.contains("@JSXBIN@") {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}');
    let mut out = String::new();
    let mut from = 0;
    let mut i = 0;
    while i + 4 <= chars.len() {
        let starts = chars[i..i + 4] == ['e', 'v', 'a', 'l'] && (i == 0 || !is_word(chars[i - 1]));
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i + 4;
        while j < chars.len() && space(chars[j]) {
            j += 1;
        }
        if j >= chars.len() || chars[j] != '(' {
            i += 1;
            continue;
        }
        j += 1;
        while j < chars.len() && space(chars[j]) {
            j += 1;
        }
        if j >= chars.len() || (chars[j] != '"' && chars[j] != '\'') {
            i += 1;
            continue;
        }
        let quote = chars[j];
        let marker: Vec<char> = "@JSXBIN@".chars().collect();
        if chars.len() < j + 1 + marker.len() || chars[j + 1..j + 1 + marker.len()] != marker[..] {
            i += 1;
            continue;
        }
        // The string: to its closing quote, escapes and line continuations read.
        let mut value = String::new();
        let mut k = j + 1;
        let mut newlines = 0;
        let mut closed = false;
        while k < chars.len() {
            let c = chars[k];
            if c == quote {
                closed = true;
                k += 1;
                break;
            }
            if c == '\n' {
                newlines += 1;
            }
            if c == '\\' && k + 1 < chars.len() {
                let e = chars[k + 1];
                if e == '\n' {
                    newlines += 1;
                }
                match e {
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    '\r' | '\n' => {}
                    other => value.push(other),
                }
                k += 2;
                continue;
            }
            value.push(c);
            k += 1;
        }
        if !closed {
            break;
        }
        let mut m = k;
        while m < chars.len() && chars[m].is_whitespace() {
            if chars[m] == '\n' {
                newlines += 1;
            }
            m += 1;
        }
        if m >= chars.len() || chars[m] != ')' {
            i += 1;
            continue;
        }
        let inner = jsxbin::decode(&utf16(&value));
        if !inner.error.is_empty() {
            i += 1;
            continue;
        }
        out.extend(&chars[from..i]);
        out.push_str("eval(");
        out.push_str(&String::from_utf16_lossy(&jsxbin::string_literal(&inner.code)));
        out.push_str(&"\n".repeat(newlines));
        out.push(')');
        from = m + 1;
        i = from;
    }
    out.extend(&chars[from.min(chars.len())..]);
    out
}

/// A file's text as a script reads it: UTF-8, its byte-order mark dropped.
pub fn read_text(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Some(text.strip_prefix('\u{FEFF}').map(str::to_string).unwrap_or(text))
}

/// preprocess: the text that runs, and where each of its lines came from.
pub fn preprocess(
    file: &str,
    text: &str,
    mut include_path: Vec<String>,
    seen: &mut HashSet<String>,
    out: &mut String,
    origins: &mut Vec<Origin>,
    depth: i32,
) -> Result<(), String> {
    if depth > 32 {
        return Err(format!("#include nested too deeply at {file}"));
    }
    let units = utf16(text);
    if jsxbin::is_jsxbin(&units) {
        let compiled = jsxbin::decode(&units);
        if !compiled.error.is_empty() {
            return Err(format!("{} could not be read as a compiled script: {}", file_name(file), String::from_utf16_lossy(&compiled.error)));
        }
        let code = String::from_utf16_lossy(&compiled.code);
        for (i, line) in code.split('\n').enumerate() {
            out.push_str(line);
            out.push('\n');
            origins.push(Origin { file: file.to_string(), line: compiled.lines.get(i).copied().unwrap_or(0) });
        }
        return Ok(());
    }
    let folder = folder_of(file);
    let inlined = inline_jsxbin_evals(text);
    for (i, raw) in inlined.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        let mut directive = String::new();
        let mut argument = String::new();
        for prefix in ["#", "//@"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                match rest.find(char::is_whitespace) {
                    Some(at) => {
                        directive = rest[..at].to_lowercase();
                        argument = rest[at..].chars().skip(1).collect();
                    }
                    None => directive = rest.to_lowercase(),
                }
                break;
            }
        }
        let known = ["include", "includepath", "target", "targetengine", "script", "strict", "engine"];
        if !known.contains(&directive.as_str()) {
            out.push_str(line);
            out.push('\n');
            origins.push(Origin { file: file.to_string(), line: i as i32 + 1 });
            continue;
        }
        if directive == "includepath" {
            for part in unquote(&argument).split(';').filter(|p| !p.is_empty()) {
                let p = native_path(part);
                let at = if Path::new(&p).is_absolute() { p } else { clean_path(&format!("{folder}/{p}")) };
                include_path.insert(0, at);
            }
        } else if directive == "include" {
            let wanted = native_path(&unquote(&argument));
            let mut found = None;
            if Path::new(&wanted).is_absolute() {
                if Path::new(&wanted).exists() {
                    found = Some(wanted.clone());
                }
            } else {
                let mut places = vec![folder.clone()];
                places.extend(include_path.iter().cloned());
                found = places.iter().map(|base| clean_path(&format!("{base}/{wanted}"))).find(|p| Path::new(p).exists());
            }
            let Some(found) = found else {
                return Err(format!("{}, line {}: #include \"{}\" was not found", file_name(file), i + 1, wanted));
            };
            let canonical = std::fs::canonicalize(&found).map_or(found.clone(), |p: PathBuf| {
                let s = p.to_string_lossy().into_owned();
                clean_path(s.strip_prefix(r"\\?\").unwrap_or(&s))
            });
            if seen.insert(canonical.to_lowercase()) {
                let Some(inner) = std::fs::read(&canonical).ok().map(|b| String::from_utf8_lossy(&b).into_owned()) else {
                    return Err(format!("cannot read {canonical}"));
                };
                preprocess(&canonical, &inner, include_path.clone(), seen, out, origins, depth + 1)?;
            }
        }
        // The directive's own line stays, empty, so the lines after it keep their numbers.
        out.push('\n');
        origins.push(Origin { file: file.to_string(), line: i as i32 + 1 });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_scripts_write_them() {
        assert_eq!(native_path("/c/Users/x/../y/"), "C:/Users/y");
        assert_eq!(native_path("C:\\a\\.\\b"), "C:/a/b");
        assert_eq!(native_path("file:///D:/My%20Files/a.jsx"), "D:/My Files/a.jsx");
        assert_eq!(clean_path("a/../../b"), "../b");
        assert!(native_path("~/x").ends_with("/x"));
    }
}
