//! What Android installs, made of the program's library: `sh rust/android.sh` calls it.
//!
//! An APK is a zip of a handful of things in Android's own formats, signed. Google's tools
//! for them come with a build system, a Java machine and some gigabytes; what this program
//! needs of the formats is little, so it writes them itself: four classes without a line
//! of Java in them (dex.rs), the manifest, the icon and their table (table.rs, icon.rs),
//! the zip and its signature (zip.rs). It does so on a Mac, on Windows and on Linux.
//!
//!   wavy_pack <the library> <the program's shipped files> <the logo> <the key's folder>
//!             <the apk> [given]
//!
//! With `given` it is made the way it is given to others; else to be tried out: a computer
//! it is joined to may look into it, and start it with words (`adb shell am start ...
//! --es words "--play"`).

mod dex;
mod icon;
mod table;
mod zip;

use std::path::{Path, PathBuf};

use table::{Resources, Tag, Value};

/// The names the program has there. (The one that is tried out is another program to the
/// system than one that is given to others may be some day: both can be there at once.)
const PROGRAM: &str = "com.wavyflo.trial";
/// The oldest system it runs on, Android 8 (2017), and the one it is made for.
const LEAST: u32 = 26;
const MADE_FOR: u32 = 35;

fn main() {
    let words: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [library, shipped, logo, key, apk, rest @ ..] = words.as_slice() else {
        eprintln!("wavy_pack <library> <shipped files> <logo> <key folder> <apk> [given]");
        std::process::exit(2);
    };
    let given = rest.iter().any(|w| w.as_os_str() == "given");
    if let Err(why) = pack(library, shipped, logo, key, apk, given) {
        eprintln!("wavy_pack: {why}");
        std::process::exit(1);
    }
}

fn read(file: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))
}

fn pack(library: &Path, shipped: &Path, logo: &Path, key: &Path, apk: &Path, given: bool) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let mut resources = Resources::default();
    let (picture, ground) = icon::front(&read(logo)?)?;
    let ground = resources.color("ground", ground);
    let front = resources.file("drawable", "front", "res/front.png", 640);
    let icon = resources.file("mipmap", "icon", "res/icon.xml", 0);
    let icon_xml = Tag::new("adaptive-icon", &[], vec![Tag::new("background", &[("drawable", Value::Of(ground))], vec![]), Tag::new("foreground", &[("drawable", Value::Of(front))], vec![])]);

    let mut all = zip::Zip::default();
    all.add("AndroidManifest.xml", &table::xml(&manifest(version, icon, given)), zip::How::Packed);
    all.add("classes.dex", &dex::classes(), zip::How::Packed);
    // (The system maps these as they lie in the file: plain, on the borders it wants. The
    // library on ones of 16 KB, as wide as newer devices have their pages.)
    all.add("resources.arsc", &resources.table(PROGRAM), zip::How::Plain(4));
    all.add("res/icon.xml", &table::xml(&icon_xml), zip::How::Packed);
    all.add("res/front.png", &picture, zip::How::Plain(4));
    all.add("assets/shipped", &beside(shipped)?, zip::How::Packed);
    all.add("lib/arm64-v8a/libwavy_flo.so", &read(library)?, zip::How::Plain(16384));
    let whole = all.signed(&zip::Key::in_folder(key)?)?;
    if let Some(folder) = apk.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    // (Beside the old one until it is whole.)
    let new = apk.with_extension("new");
    std::fs::write(&new, &whole).and_then(|()| std::fs::rename(&new, apk)).map_err(|e| format!("{}: {e}", apk.display()))
}

/// The version as a number that only grows: 0.56.0 is 5600.
fn number(version: &str) -> u32 {
    version.split('.').map(|part| part.parse::<u32>().unwrap_or(0)).fold(0, |all, part| all * 100 + part)
}

/// What the system is told of the program before it runs.
fn manifest(version: &str, icon: u32, given: bool) -> Tag {
    use Value::{Flags, Number, Of, Text, Yes};
    /// As dark as the program itself, without a title.
    const THEME: u32 = 0x0103_0129; // Theme.DeviceDefault.NoActionBar
    /// All the program takes note of itself, without being made anew (every flag there is
    /// of ActivityInfo.CONFIG_*): the system's language, a keyboard, how it is held, its
    /// size, the scale of its letters.
    const HEARS: u32 = 0x5000_ffff;
    const ONE_AT_A_TIME: u32 = 2; // singleTask
    const KEYBOARD_COVERS: u32 = 0x30; // adjustNothing
    let action = |name: &str| Tag::new("action", &[("name", Text(format!("android.intent.action.{name}")))], vec![]);
    let category = |name: &str| Tag::new("category", &[("name", Text(format!("android.intent.category.{name}")))], vec![]);
    let kind = |mime: &str| Tag::new("data", &[("mimeType", Text(mime.into()))], vec![]);
    // Movies, pictures and sounds are opened with it from the system's Files.
    let footage = vec![action("VIEW"), action("SEND"), category("DEFAULT"), kind("video/*"), kind("image/*"), kind("audio/*")];
    let activity = Tag::new(
        "activity",
        &[
            ("name", Text("com.wavyflo.Window".into())),
            ("exported", Yes(true)),
            ("launchMode", Number(ONE_AT_A_TIME)),
            ("configChanges", Flags(HEARS)),
            ("windowSoftInputMode", Flags(KEYBOARD_COVERS)),
            ("resizeableActivity", Yes(true)),
        ],
        vec![
            Tag::new("meta-data", &[("name", Text("android.app.lib_name".into())), ("value", Text("wavy_flo".into()))], vec![]),
            Tag::new("intent-filter", &[], vec![action("MAIN"), category("LAUNCHER")]),
            Tag::new("intent-filter", &[], footage),
        ],
    );
    let application = Tag::new(
        "application",
        &[
            ("theme", Of(THEME)),
            ("label", Text("Wavy-Flo".into())),
            ("icon", Of(icon)),
            ("hasCode", Yes(true)),
            ("debuggable", Yes(!given)),
            ("allowBackup", Yes(false)),
            ("extractNativeLibs", Yes(false)),
            // A script asks a computer of one's own at home for things too, as on a computer.
            ("usesCleartextTraffic", Yes(true)),
            ("supportsRtl", Yes(false)),
        ],
        vec![activity],
    );
    let mut manifest = Tag::new(
        "manifest",
        &[("versionCode", Number(number(version))), ("versionName", Text(version.into())), ("compileSdkVersion", Number(MADE_FOR)), ("compileSdkVersionCodename", Text("15".into()))],
        vec![
            Tag::new("uses-sdk", &[("minSdkVersion", Number(LEAST)), ("targetSdkVersion", Number(MADE_FOR))], vec![]),
            // Scripts and the Help menu ask for pages, as on a computer.
            Tag::new("uses-permission", &[("name", Text("android.permission.INTERNET".into()))], vec![]),
            // With a mouse alone it goes as well.
            Tag::new("uses-feature", &[("name", Text("android.hardware.touchscreen".into())), ("required", Yes(false))], vec![]),
            application,
        ],
    );
    manifest.plain = vec![("package", PROGRAM.into())];
    manifest
}

/// All files of a folder in one: a line with a mark that is another whenever any of them
/// is, then each with a line of its name and size before it (wavy_window's `unpack`).
fn beside(folder: &Path) -> Result<Vec<u8>, String> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(&next).map_err(|e| format!("{}: {e}", next.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|n| n != ".DS_Store") {
                let name: Vec<String> = path.strip_prefix(folder).map_err(|e| e.to_string())?.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                files.push((name.join("/"), read(&path)?));
            }
        }
    }
    files.sort();
    let mut rest = Vec::new();
    for (name, bytes) in &files {
        rest.extend_from_slice(format!("{name} {}\n", bytes.len()).as_bytes());
        rest.extend_from_slice(bytes);
    }
    let mark: String = zip::sha256(&rest).iter().map(|b| format!("{b:02x}")).collect();
    let mut all = format!("{mark} 0\n").into_bytes();
    all.extend(rest);
    Ok(all)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_later_version_has_a_higher_number() {
        assert_eq!(super::number("0.56.0"), 5600);
        assert!(super::number("1.0.0") > super::number("0.99.99"));
    }
}
