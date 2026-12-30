//! Where the faces are read from. A desktop's own places the text crate knows; an
//! iPad's, an iPhone's and Android's it does not, nor which of their faces have the
//! letters a chosen one lacks. Folders a person keeps faces of their own in come with
//! `also_from` (nobody installs a face into an iPad as into a computer).
//!
//! `WAVY_FLO_FONTS=<folder>[:<folder>]`: the faces of these folders and no others, for
//! two computers to set a text in the same ones and be held to each other.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use cosmic_text::{fontdb, FontSystem};

static ALSO: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Faces are read from these folders too. Before any is read: they are read once.
pub fn also_from(folders: &[PathBuf]) {
    ALSO.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(folders);
}

/// The person's language and all the faces there are, read once for the program.
fn read() -> &'static (String, fontdb::Database) {
    static READ: OnceLock<(String, fontdb::Database)> = OnceLock::new();
    READ.get_or_init(|| {
        let (locale, mut faces) = FontSystem::new().into_locale_and_db();
        if let Some(alone) = std::env::var_os("WAVY_FLO_FONTS") {
            let all: Vec<fontdb::ID> = faces.faces().map(|f| f.id).collect();
            all.into_iter().for_each(|face| faces.remove_face(face));
            std::env::split_paths(&alone).for_each(|folder| faces.load_fonts_dir(folder));
        } else {
            #[cfg(target_os = "ios")]
            faces.load_fonts_dir(ipad::folder());
            #[cfg(target_os = "android")]
            faces.load_fonts_dir("/system/fonts");
        }
        ALSO.lock().unwrap_or_else(PoisonError::into_inner).iter().for_each(|folder| faces.load_fonts_dir(folder));
        (locale, faces)
    })
}

/// A font system of all those faces: a copy, which takes a millisecond where reading
/// them takes a quarter of a second.
pub(crate) fn system() -> FontSystem {
    let (locale, faces) = read();
    #[cfg(target_os = "ios")]
    return FontSystem::new_with_locale_and_db_and_fallback(locale.clone(), faces.clone(), ipad::Stand);
    #[cfg(target_os = "android")]
    return FontSystem::new_with_locale_and_db_and_fallback(locale.clone(), faces.clone(), android::Stand);
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    FontSystem::new_with_locale_and_db(locale.clone(), faces.clone())
}

/// The family a text is set in whose own is not installed: Tahoma, where Qt's Windows
/// font matching lands; where there is none either, the nearest to it that a system
/// brings.
pub(crate) fn for_one_missing(faces: &fontdb::Database) -> &'static str {
    let there = |name: &&str| faces.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
    ["Tahoma", "Verdana", "Helvetica Neue", "Roboto"].into_iter().find(there).unwrap_or("Tahoma")
}

#[cfg(any(target_os = "ios", test))]
mod ipad {
    use cosmic_text::Fallback;
    use unicode_script::Script;

    /// An iPad's faces lie in folders of this one, for any program to read. (In the
    /// simulator under a root of its own: there a path is the Mac's.)
    #[cfg(target_os = "ios")]
    pub fn folder() -> std::path::PathBuf {
        let root = std::env::var_os("IPHONE_SIMULATOR_ROOT").map(std::path::PathBuf::from).unwrap_or_else(|| "/".into());
        root.join("System/Library/Fonts")
    }

    /// The faces that stand in for a letter the chosen one lacks: those the text crate
    /// has a Mac take, by the names an iPad has them under.
    pub struct Stand;

    impl Fallback for Stand {
        fn common_fallback(&self) -> &[&'static str] {
            &[".SF UI", ".SF NS", "Helvetica Neue", "Menlo", "Apple Color Emoji", "Apple Symbols", "Arial"]
        }

        fn forbidden_fallback(&self) -> &[&'static str] {
            &[".LastResort", "LastResort"]
        }

        fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
            let han: &[&'static str] = match locale {
                l if l.starts_with("ja") => &["Hiragino Sans", "PingFang SC"],
                l if l.starts_with("ko") => &["Apple SD Gothic Neo", "PingFang SC"],
                l if l.starts_with("zh-HK") => &["PingFang HK"],
                l if l.starts_with("zh-TW") || l.starts_with("zh-Hant") => &["PingFang TC"],
                _ => &["PingFang SC"],
            };
            match script {
                Script::Han | Script::Bopomofo => han,
                Script::Hiragana | Script::Katakana => &["Hiragino Sans", "PingFang SC"],
                Script::Hangul => &["Apple SD Gothic Neo"],
                Script::Thai => &["Thonburi"],
                Script::Arabic => &["Geeza Pro"],
                Script::Hebrew => &["Arial Hebrew", "Arial"],
                Script::Devanagari => &["Kohinoor Devanagari", "Devanagari Sangam MN"],
                Script::Bengali => &["Kohinoor Bangla", "Bangla Sangam MN"],
                Script::Gujarati => &["Kohinoor Gujarati", "Gujarati Sangam MN"],
                Script::Telugu => &["Kohinoor Telugu", "Telugu Sangam MN"],
                Script::Gurmukhi => &["Mukta Mahee", "Gurmukhi Sangam MN"],
                Script::Kannada => &["Noto Sans Kannada", "Kannada Sangam MN"],
                Script::Oriya => &["Noto Sans Oriya", "Oriya Sangam MN"],
                Script::Tamil => &["Tamil Sangam MN"],
                Script::Malayalam => &["Malayalam Sangam MN"],
                Script::Sinhala => &["Sinhala Sangam MN"],
                Script::Khmer => &["Khmer Sangam MN"],
                Script::Lao => &["Lao Sangam MN"],
                Script::Myanmar => &["Noto Sans Myanmar", "Myanmar Sangam MN"],
                Script::Tibetan => &["Kailasa"],
                Script::Armenian => &["Noto Sans Armenian"],
                Script::Ethiopic => &["Kefa"],
                Script::Canadian_Aboriginal => &["Euphemia UCAS"],
                _ => &[],
            }
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use cosmic_text::Fallback;
    use unicode_script::Script;

    /// Android's stand-ins, nearly all of them Google's Noto: every device brings the ones
    /// of its own writing at least, and most bring all.
    pub struct Stand;

    impl Fallback for Stand {
        fn common_fallback(&self) -> &[&'static str] {
            &["Roboto", "Noto Sans", "Noto Sans Symbols", "Noto Sans Symbols2", "Droid Sans Mono", "Noto Color Emoji"]
        }

        fn forbidden_fallback(&self) -> &[&'static str] {
            &[]
        }

        fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
            let han: &[&'static str] = match locale {
                l if l.starts_with("ja") => &["Noto Sans CJK JP"],
                l if l.starts_with("ko") => &["Noto Sans CJK KR"],
                l if l.starts_with("zh-HK") => &["Noto Sans CJK HK"],
                l if l.starts_with("zh-TW") || l.starts_with("zh-Hant") => &["Noto Sans CJK TC"],
                _ => &["Noto Sans CJK SC"],
            };
            match script {
                Script::Han | Script::Bopomofo => han,
                Script::Hiragana | Script::Katakana => &["Noto Sans CJK JP"],
                Script::Hangul => &["Noto Sans CJK KR"],
                Script::Thai => &["Noto Sans Thai", "Noto Sans Thai UI"],
                Script::Arabic => &["Noto Naskh Arabic", "Noto Naskh Arabic UI"],
                Script::Hebrew => &["Noto Sans Hebrew"],
                Script::Devanagari => &["Noto Sans Devanagari"],
                Script::Bengali => &["Noto Sans Bengali"],
                Script::Gujarati => &["Noto Sans Gujarati"],
                Script::Telugu => &["Noto Sans Telugu"],
                Script::Gurmukhi => &["Noto Sans Gurmukhi"],
                Script::Kannada => &["Noto Sans Kannada"],
                Script::Oriya => &["Noto Sans Oriya"],
                Script::Tamil => &["Noto Sans Tamil"],
                Script::Malayalam => &["Noto Sans Malayalam"],
                Script::Sinhala => &["Noto Sans Sinhala"],
                Script::Khmer => &["Noto Sans Khmer"],
                Script::Lao => &["Noto Sans Lao"],
                Script::Myanmar => &["Noto Sans Myanmar"],
                Script::Tibetan => &["Noto Serif Tibetan"],
                Script::Armenian => &["Noto Sans Armenian"],
                Script::Georgian => &["Noto Sans Georgian"],
                Script::Ethiopic => &["Noto Sans Ethiopic"],
                Script::Javanese => &["Noto Sans Javanese"],
                Script::Balinese => &["Noto Sans Balinese"],
                Script::Sundanese => &["Noto Sans Sundanese"],
                Script::Batak => &["Noto Sans Batak"],
                Script::Buginese => &["Noto Sans Buginese"],
                Script::Mongolian => &["Noto Sans Mongolian"],
                Script::Cherokee => &["Noto Sans Cherokee"],
                Script::Canadian_Aboriginal => &["Noto Sans CanAborig", "Noto Sans Canadian Aboriginal"],
                Script::Thaana => &["Noto Sans Thaana"],
                Script::Yi => &["Noto Sans Yi"],
                _ => &[],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An iPad's faces for the letters another lacks are ones a Mac has too, so far as a
    /// Mac has them: a text looks alike on both.
    #[test]
    fn the_faces_that_stand_in_have_the_letters() {
        use cosmic_text::Fallback;
        use unicode_script::Script as S;
        let faces = &read().1;
        let mut held = 0;
        for (script, letter) in [(S::Han, '\u{6c34}'), (S::Hiragana, '\u{3042}'), (S::Hangul, '\u{ac00}'), (S::Thai, '\u{e01}'), (S::Arabic, '\u{627}'), (S::Hebrew, '\u{5d0}'), (S::Devanagari, '\u{905}'), (S::Tibetan, '\u{f40}')] {
            for locale in ["en-US", "ja-JP"] {
                for name in ipad::Stand.script_fallback(script, locale) {
                    let Some(face) = faces.faces().find(|f| f.families.iter().any(|(n, _)| n == name)) else { continue };
                    let has = faces.with_face_data(face.id, |data, index| swash::FontRef::from_index(data, index as usize).is_some_and(|f| f.charmap().map(letter) != 0));
                    assert_eq!(has, Some(true), "{name} for {script:?}");
                    held += 1;
                }
            }
        }
        #[cfg(target_os = "macos")]
        assert!(held >= 10, "{held}");
        let _ = held;
    }

    #[test]
    fn a_family_that_is_missing_is_set_in_one_that_is_there() {
        let name = for_one_missing(&read().1);
        assert!(!cfg!(any(windows, target_os = "macos")) || name == "Tahoma", "{name}");
        assert_eq!(for_one_missing(&fontdb::Database::new()), "Tahoma");
    }
}
