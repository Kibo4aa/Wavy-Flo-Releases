//! The settings where there is no registry: settings.json in the program's own
//! folder (places.rs), each by its name, "preview/resolutionDivisor".
//!
//! All windows of the program have the file in common, as on Windows they have
//! the registry: one that finds it changed since it read it reads it again, and
//! a change is made to what the file says at that moment, held meanwhile
//! against the others, and put in its place whole. One that will not read is
//! set aside, not written over.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use wavy_core::project::value::write_object_text;
use wavy_core::project::{Json, Object};

/// The registry's kinds of value, as the settings use them.
#[derive(Clone, Debug, PartialEq)]
pub enum Raw {
    Text(String),
    Texts(Vec<String>),
    Dword(u32),
    Qword(u64),
    #[allow(dead_code)] // the registry's own
    Other,
}

/// Which file it was, how long, and when it was written.
type Stamp = (u64, u64, i64, i64);

fn stamp(file: &Path) -> Option<Stamp> {
    let of = std::fs::metadata(file).ok()?;
    Some((of.ino(), of.size(), of.mtime(), of.mtime_nsec()))
}

struct Kept {
    /// None: kept in memory alone (the tests).
    file: Option<PathBuf>,
    /// By name in small letters, as the registry does not tell them apart: the
    /// name as it was written, and what it is.
    all: BTreeMap<String, (String, Raw)>,
    seen: Option<Stamp>,
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(|| Mutex::new(Kept::at(crate::places::begun().then(|| crate::places::kept().join("settings.json")))));

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn read(path: &str, name: &str) -> Option<Raw> {
    kept().read(&named(path, name))
}

pub fn write(path: &str, name: &str, value: &Raw) -> bool {
    kept().write(&named(path, name), value)
}

/// A key and all under it, gone.
pub fn remove_tree(path: &str) {
    kept().remove(&named(path, ""));
}

/// The registry's place of a setting, without what all have in common.
fn named(path: &str, name: &str) -> String {
    let path = path.replace('\\', "/");
    let inner = path.strip_prefix("Software/Wavy-Flo/Wavy-Flo").unwrap_or(&path);
    format!("{inner}/{name}").trim_start_matches('/').to_string()
}

impl Kept {
    fn at(file: Option<PathBuf>) -> Kept {
        Kept { file, all: BTreeMap::new(), seen: None }
    }

    fn read(&mut self, name: &str) -> Option<Raw> {
        self.look();
        self.all.get(&name.to_lowercase()).map(|(_, value)| value.clone())
    }

    fn write(&mut self, name: &str, value: &Raw) -> bool {
        self.look();
        // Chosen again as it was: nothing is written for that.
        if self.all.get(&name.to_lowercase()).is_some_and(|(_, had)| had == value) {
            return true;
        }
        self.change(|all| {
            all.insert(name.to_lowercase(), (name.to_string(), value.clone()));
        })
    }

    fn remove(&mut self, under: &str) {
        self.look();
        let under = under.to_lowercase();
        if self.all.keys().any(|k| k.starts_with(&under)) {
            self.change(|all| all.retain(|k, _| !k.starts_with(&under)));
        }
    }

    /// Read again where another window has written since.
    fn look(&mut self) {
        let Some(file) = &self.file else { return };
        let now = stamp(file);
        if now == self.seen {
            return;
        }
        self.seen = now;
        let text = std::fs::read(file).unwrap_or_default();
        match settings_of(&text) {
            Some(all) => self.all = all,
            None => {
                let _ = std::fs::rename(file, file.with_extension("damaged.json"));
                self.seen = None;
            }
        }
    }

    fn change(&mut self, with: impl FnOnce(&mut BTreeMap<String, (String, Raw)>)) -> bool {
        let Some(file) = self.file.clone() else {
            with(&mut self.all);
            return true;
        };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let held = held(&file.with_extension("lock"));
        self.look(); // another window may have been first
        with(&mut self.all);
        let part = file.with_extension(format!("{}.saving", std::process::id()));
        let done = std::fs::write(&part, text_of(&self.all)).and_then(|()| std::fs::rename(&part, &file)).is_ok();
        self.seen = stamp(&file);
        drop(held);
        done
    }
}

/// Held against the other windows until it is dropped; not at all where one of
/// them does not let go of it for half a second.
fn held(lock: &Path) -> Option<File> {
    let file = File::create(lock).ok()?;
    for _ in 0..250 {
        if file.try_lock().is_ok() {
            return Some(file);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

/// What the file says; none where it is not one of ours, or was cut short.
fn settings_of(text: &[u8]) -> Option<BTreeMap<String, (String, Raw)>> {
    if text.is_empty() {
        return Some(BTreeMap::new());
    }
    let doc = wavy_core::json::parse(text);
    let Json::Object(all) = Json::read(&doc, doc.root()) else { return None };
    let value = |v: &Json| {
        Some(match v {
            Json::String(t) => Raw::Text(crate::places::found_again(t.to_string())),
            Json::Bool(b) => Raw::Text(b.to_string()),
            Json::Array(list) => Raw::Texts(list.iter().map(|t| crate::places::found_again(t.to_text().to_string())).collect()),
            Json::Object(o) => Raw::Qword(o.text("long").to_string().parse::<i64>().ok()? as u64),
            Json::Null => return None,
            number => Raw::Dword(number.to_double(0.0) as i32 as u32),
        })
    };
    let each = |m: &wavy_core::project::value::Member| Some((m.key.to_string().to_lowercase(), (m.key.to_string(), value(&m.value)?)));
    Some(all.members().iter().filter_map(each).collect())
}

fn text_of(all: &BTreeMap<String, (String, Raw)>) -> Vec<u8> {
    let mut o = Object::new();
    for (name, value) in all.values() {
        let value = match value {
            Raw::Text(t) => Json::String(t.as_str().into()),
            Raw::Texts(list) => Json::Array(list.iter().map(|t| Json::String(t.as_str().into())).collect()),
            Raw::Dword(d) => Json::Integer(i64::from(*d as i32)),
            // (As text: a number of JSON's need not hold all of one so long.)
            Raw::Qword(q) => {
                let mut long = Object::new();
                long.insert("long", Json::String((*q as i64).to_string().as_str().into()));
                Json::Object(long)
            }
            Raw::Other => continue,
        };
        o.insert(name.as_str(), value);
    }
    let mut text = Vec::new();
    write_object_text(&o, false, &mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(what: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("wavy-kept-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    /// Every kind comes back as it was, to a window that starts later too.
    #[test]
    fn what_is_kept_is_found_again() {
        let folder = folder("found");
        let file = folder.join("settings.json");
        let mut kept = Kept::at(Some(file.clone()));
        assert_eq!(kept.read("preview/once"), None);
        assert!(!folder.exists(), "nothing is made by asking");
        let all = [
            ("theme", Raw::Text("dark \u{2728} \"quoted\" \\ and\nmore".into())),
            ("recent/projects", Raw::Texts(vec!["/a/b.wavyflo".into(), String::new(), "C:/x y".into()])),
            ("preview/divisor", Raw::Dword(-3i32 as u32)),
            ("render/bytes", Raw::Qword(0x7fff_ffff_ffff_fff1)),
            ("render/less", Raw::Qword(-9i64 as u64)),
        ];
        for (name, value) in &all {
            assert!(kept.write(name, value));
        }
        let mut later = Kept::at(Some(file));
        for (name, value) in &all {
            assert_eq!(later.read(name).as_ref(), Some(value), "{name}");
        }
        assert_eq!(later.read("Preview/DIVISOR"), Some(Raw::Dword(-3i32 as u32)), "the registry does not tell letters apart");
        later.remove("render/");
        assert_eq!((kept.read("render/bytes"), kept.read("render/less")), (None, None));
        assert_eq!(kept.read("theme").as_ref(), Some(&all[0].1));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Two windows, each with choices of its own: neither writes over the other's.
    #[test]
    fn windows_have_it_in_common() {
        let folder = folder("common");
        let file = folder.join("settings.json");
        let windows: Vec<_> = (0..4)
            .map(|w| {
                let mut kept = Kept::at(Some(file.clone()));
                std::thread::spawn(move || {
                    for n in 0..40u32 {
                        assert!(kept.write(&format!("window{w}/n{n}"), &Raw::Dword(n)));
                        assert!(kept.write("shared/last", &Raw::Dword(n)));
                    }
                })
            })
            .collect();
        for window in windows {
            window.join().unwrap();
        }
        let mut after = Kept::at(Some(file));
        for w in 0..4 {
            for n in 0..40 {
                assert_eq!(after.read(&format!("window{w}/n{n}")), Some(Raw::Dword(n)), "window {w}, {n}");
            }
        }
        assert_eq!(after.read("shared/last"), Some(Raw::Dword(39)));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// What was chosen again as it was is not written; a file cut short is set aside.
    #[test]
    fn written_only_when_changed_and_never_over_a_damaged_one() {
        let folder = folder("damaged");
        let file = folder.join("settings.json");
        let mut kept = Kept::at(Some(file.clone()));
        kept.write("a/b", &Raw::Dword(1));
        let was = stamp(&file);
        assert!(kept.write("a/b", &Raw::Dword(1)));
        assert_eq!(stamp(&file), was);
        let text = std::fs::read(&file).unwrap();
        std::fs::write(&file, &text[..text.len() - 4]).unwrap();
        let mut other = Kept::at(Some(file.clone()));
        assert_eq!(other.read("a/b"), None);
        assert!(other.write("c/d", &Raw::Dword(2)));
        assert_eq!(std::fs::read(file.with_extension("damaged.json")).unwrap(), text[..text.len() - 4]);
        assert_eq!(kept.read("c/d"), Some(Raw::Dword(2)));
        let _ = std::fs::remove_dir_all(folder);
    }
}
