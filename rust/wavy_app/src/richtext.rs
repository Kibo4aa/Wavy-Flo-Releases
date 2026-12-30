//! Text styled letter by letter, as the Qt program keeps it -- a layer's
//! richHtml, which the Qt program takes the letters from whenever there is
//! one -- kept in step with every change made here: words typed keep the
//! styles of the letters about them, a setting changed for the whole layer
//! (its colour, face, size, weight or slant) becomes every letter's, as Qt
//! merges it into the whole text, and letters chosen while typing are
//! given a style of their own.

use wavy_core::project::{Layer, Wtf8};
use wavy_render::rich::{self, Setting, Style};

/// The layer's letters and their styles, where its rich text is its text's
/// (a line break between paragraphs).
pub fn letters_of(l: &Layer) -> Option<Vec<(char, Style)>> {
    if l.rich_html.is_empty() {
        return None;
    }
    let paragraphs = rich::paragraphs(&l.rich_html.to_str())?;
    (rich::plain(&paragraphs) == l.text.to_str()).then(|| rich::letters(&paragraphs))
}

/// The layer's text written as `letters` say, its rich text with it.
fn write(l: &mut Layer, letters: &[(char, Style)]) {
    let paragraphs = rich::from_letters(letters);
    l.text = Wtf8::from(rich::plain(&paragraphs).as_str());
    l.rich_html = Wtf8::from(rich::html(&paragraphs, &rich::layer_style(l)).as_str());
}

/// Words typed: a styled text's letters keep their styles, those typed
/// styled as the letter before them; a plain text stays plain (a rich text
/// that was not this text's let go of, as the Qt program's would be).
pub fn retype(l: &mut Layer, text: &str) {
    match letters_of(l) {
        Some(before) => write(l, &rich::retyped(&before, text)),
        None => {
            l.text = Wtf8::from(text);
            l.rich_html = Wtf8::new();
        }
    }
}

/// Every letter of the text given `look` (Paste Text Style: letters formatted
/// apart take the copied look all alike).
pub fn all_alike(l: &mut Layer, look: &Style) {
    let letters: Vec<(char, Style)> = l.text.to_str().chars().map(|c| (c, look.clone())).collect();
    write(l, &letters);
}

/// All its words replaced: a styled text's take the look of the first letter
/// they replace (an instance's words pushed to its template).
pub fn replace_all(l: &mut Layer, text: &str) {
    rich::replace_words(l, text);
}

/// Each run of letters `runs` says (as the text counts them, left to right, not
/// overlapping) made `with`, which takes the look of the first letter it
/// replaces (Find and Replace).
pub fn replace_runs(l: &mut Layer, runs: &[(usize, usize)], with: &str) {
    fn put<T: Clone>(before: &[T], runs: &[(usize, usize)], new: impl Fn(&T) -> Vec<T>) -> Vec<T> {
        let mut after = Vec::with_capacity(before.len());
        let mut from = 0;
        for &(a, b) in runs {
            after.extend_from_slice(&before[from..a]);
            after.extend(new(&before[a]));
            from = b;
        }
        after.extend_from_slice(&before[from..]);
        after
    }
    match letters_of(l) {
        Some(before) => write(l, &put(&before, runs, |(_, look)| with.chars().map(|c| (c, look.clone())).collect())),
        None => {
            let before: Vec<char> = l.text.to_str().chars().collect();
            let after: String = put(&before, runs, |_| with.chars().collect()).into_iter().collect();
            l.text = Wtf8::from(after.as_str());
            l.rich_html = Wtf8::new();
        }
    }
}

/// The layer's own `settings` changed: every letter takes them, as the Qt
/// program merges a setting made for the layer into the whole text.
pub fn whole_changed(l: &mut Layer, settings: &[Setting]) {
    rich::whole_changed(l, settings);
}

/// Its words in another case, each letter keeping its look (Change Case).
pub fn recased(l: &mut Layer, text: &str) {
    match letters_of(l) {
        Some(before) => {
            let now: Vec<char> = text.chars().collect();
            let letters: Vec<(char, Style)> = if now.len() == before.len() { now.into_iter().zip(before).map(|(c, (_, s))| (c, s)).collect() } else { rich::retyped(&before, text) };
            write(l, &letters);
        }
        None => {
            l.text = Wtf8::from(text);
            l.rich_html = Wtf8::new();
        }
    }
}

/// The letters from `from` to `to` (as the text counts them) changed by
/// `change`: a plain text made a styled one.
pub fn restyle(l: &mut Layer, from: usize, to: usize, change: &dyn Fn(&mut Style)) {
    let mut letters = letters_of(l).unwrap_or_else(|| l.text.to_str().chars().map(|c| (c, Style::default())).collect());
    rich::restyle(&mut letters, from, to, change);
    write(l, &letters);
}

/// How the letter at `at` looks, all said (the layer's where it says nothing).
pub fn style_at(l: &Layer, at: usize) -> Style {
    let own = letters_of(l).and_then(|letters| letters.into_iter().skip(at).find(|(c, _)| *c != '\n').map(|(_, s)| s)).unwrap_or_default();
    let base = rich::layer_style(l);
    Style {
        family: own.family.or(base.family),
        size: own.size.or(base.size),
        weight: own.weight.or(base.weight),
        italic: own.italic.or(base.italic),
        color: own.color.or(base.color),
        capitals: own.capitals.or(Some(l.capitals.clamp(0, 3) as u8)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Color;

    /// A plain text styled in part, typed into, its colour changed for the
    /// whole of it, and the words typed anew in Effect Controls.
    #[test]
    fn styles_kept_in_step() {
        let mut l = Layer::new();
        l.kind = Wtf8::from("text");
        l.font = Wtf8::from("Arial");
        l.font_size = 80.0;
        l.color = Color::from_str("#ffffff");
        l.text = Wtf8::from("Wavy\nFlo");
        // Typed into while plain: plain still.
        retype(&mut l, "Wavy\nFlow");
        assert!(l.rich_html.is_empty() && l.text.to_str() == "Wavy\nFlow");
        // W made red: rich now, its text the same.
        restyle(&mut l, 0, 1, &|s| s.color = Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(l.text.to_str(), "Wavy\nFlow");
        assert_eq!(style_at(&l, 0).color, Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(style_at(&l, 1).color, Some([1.0, 1.0, 1.0, 1.0]));
        // "WWavy": the letter typed after W red as W is.
        retype(&mut l, "WWavy\nFlow");
        assert_eq!((style_at(&l, 1).color, style_at(&l, 2).color), (Some([1.0, 0.0, 0.0, 1.0]), Some([1.0, 1.0, 1.0, 1.0])));
        // The layer made green: every letter green, the red one too.
        l.color = Color::from_str("#00ff00");
        whole_changed(&mut l, &[Setting::Color]);
        assert_eq!((style_at(&l, 0).color, style_at(&l, 7).color), (Some([0.0, 1.0, 0.0, 1.0]), Some([0.0, 1.0, 0.0, 1.0])));
        // Two letters made smaller; then the layer's size changed: every
        // letter that size.
        restyle(&mut l, 0, 2, &|s| s.size = Some(40.0));
        assert_eq!((style_at(&l, 0).size, style_at(&l, 3).size), (Some(40.0), Some(80.0)));
        l.font_size = 60.0;
        whole_changed(&mut l, &[Setting::Size]);
        assert_eq!((style_at(&l, 0).size, style_at(&l, 3).size), (Some(60.0), Some(60.0)));
        // A rich text that is not the text's (written elsewhere) let go of.
        l.text = Wtf8::from("other");
        retype(&mut l, "others");
        assert!(l.rich_html.is_empty());
    }

    #[test]
    fn replaced_words_take_the_first_letters_look() {
        let mut l = Layer::new();
        l.kind = Wtf8::from("text");
        l.font = Wtf8::from("Arial");
        l.font_size = 80.0;
        l.color = Color::from_str("#ffffff");
        l.text = Wtf8::from("go go");
        restyle(&mut l, 3, 4, &|s| s.color = Some([1.0, 0.0, 0.0, 1.0]));
        replace_runs(&mut l, &[(0, 2), (3, 5)], "stop");
        assert_eq!(l.text.to_str(), "stop stop");
        assert_eq!(style_at(&l, 0).color, Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(style_at(&l, 8).color, Some([1.0, 0.0, 0.0, 1.0]));
    }

    /// demo.wavyflo's text styled letter by letter, as the Qt program wrote
    /// it, written again here: drawn pixel for pixel as before. `cargo test
    /// -p wavy_app the_qt_programs_rich_text -- --ignored`.
    #[test]
    #[ignore]
    fn the_qt_programs_rich_text_written_again() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../demo.wavyflo");
        let mut scene = wavy_core::project::read_project(&std::fs::read(&path).expect("demo.wavyflo")).expect("a project");
        let li = scene.layers.iter().position(|l| !l.rich_html.is_empty()).expect("a rich text");
        assert!(letters_of(&scene.layers[li]).is_some(), "its rich text is its text's");
        let mut renderer = wavy_render::Renderer::new();
        let (w, h) = (scene.width as u32, scene.height as u32);
        let before = renderer.render(&scene, 30.0, w, h);
        let l = std::sync::Arc::make_mut(&mut scene.layers[li]);
        let qt = l.rich_html.clone();
        whole_changed(l, &[]);
        assert_ne!(l.rich_html, qt, "written here");
        renderer.forget_pictures();
        let after = renderer.render(&scene, 30.0, w, h);
        assert!(before.data() == after.data(), "drawn differently once written again");
        // WAVY_RICH_OUT: where the project is written with it, for the Qt
        // program to draw as well.
        if let Ok(out) = std::env::var("WAVY_RICH_OUT") {
            std::fs::write(std::path::PathBuf::from(out).join("demo-rich-again.wavyflo"), wavy_core::project::write_project(&scene, false)).expect("written");
        }
    }
}
