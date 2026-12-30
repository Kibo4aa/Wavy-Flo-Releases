//! Edit > Paste from Other Programs (pasteFromOtherPrograms): files copied in
//! Explorer or Finder are imported and placed from the playhead; a picture or an SVG
//! drawing is kept as a file beside the project and placed; any other text
//! becomes a text layer.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wavy_core::edit::follow_text_name;
use wavy_core::project::{slot, Layer, Wtf8, MAX_LAYERS_PER_COMPOSITION};

use crate::app::State;
use crate::clipboard::Copied;

/// The longest text a layer is made of.
const LONGEST: usize = 20000;

/// SVG markup, as icon sites copy it.
fn svg_markup(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    let opens = t.starts_with("<svg") || ((t.starts_with("<?xml") || t.starts_with("<!--")) && t.contains("<svg"));
    opens && t.contains("</svg>")
}

/// Where pasted pictures are kept: beside the project, or in Documents while
/// it has no file yet.
fn pictures_folder(project: Option<&Path>) -> PathBuf {
    let beside = project.and_then(Path::parent).map(Path::to_path_buf).unwrap_or_else(|| wavy_script::places::home().join("Documents").join("Wavy-Flo"));
    beside.join("Pasted Pictures")
}

/// A name in `folder` no file has yet: the stem, then " 2", " 3"... after it.
fn free_path(folder: &Path, stem: &str, suffix: &str) -> PathBuf {
    let mut path = folder.join(format!("{stem}.{suffix}"));
    let mut n = 2;
    while path.exists() && n < 100_000 {
        path = folder.join(format!("{stem} {n}.{suffix}"));
        n += 1;
    }
    path
}

/// "yyyy-MM-dd HH.mm.ss", the time here.
fn stamp() -> String {
    #[cfg(windows)]
    {
        // SAFETY: reads the clock.
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
    #[cfg(not(windows))]
    crate::autosave::clock::written(c"%Y-%m-%d %H.%M.%S")
}

fn native(path: &Path) -> String {
    path.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// Files imported and placed from `from` (dropMediaOnTimeline): one undo step,
/// the first file on top. Whether anything came in.
fn drop_on_timeline(s: &mut State, files: &[PathBuf], from: f64) -> bool {
    let was = s.scene.assets.len();
    if crate::import::import_paths(s, files) == 0 {
        return false;
    }
    let held = s.history.hold();
    for i in (was..s.scene.assets.len()).rev() {
        crate::import::add_asset(s, i, from);
    }
    s.history.release(held);
    true
}

/// A new text layer saying `words`, from `from` on.
fn text_layer(s: &mut State, words: &str, from: f64) {
    if s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
        return;
    }
    // Cut at the most characters a layer takes, never through one.
    let words: String = words.chars().scan(0, |n, c| {
        *n += c.len_utf16();
        (*n <= LONGEST).then_some(c)
    }).collect();
    let group = s.group.clone();
    let mut said = Layer { group_id: group.clone(), kind: "text".into(), text: Wtf8::from(words.as_str()), ..Layer::default() };
    said.name = Wtf8::from(format!("Text {}", s.scene.layers.len() + 1).as_str());
    follow_text_name(&mut said);
    said.p[slot::POSITION_X].base = f64::from(s.scene.width) / 2.0;
    said.p[slot::POSITION_Y].base = f64::from(s.scene.height) / 2.0;
    said.start = from;
    said.duration = (f64::from(s.scene.frames) - from).max(1.0);
    // On top of the Main being edited, as a new layer goes in.
    let at = if group.is_empty() {
        0
    } else {
        let layers = &s.scene.layers;
        layers.iter().position(|l| l.group_id == group).or_else(|| layers.iter().position(|l| l.id == group).map(|g| g + 1)).unwrap_or(0)
    };
    s.change(|scene| {
        scene.layers.insert(at, Arc::new(said));
        scene.selected = at as i32;
    });
    s.chosen = Some(at);
    s.picked = [at].into_iter().collect();
    s.keys.clear();
    let lines = words.matches('\n').count() + 1;
    s.status = if lines > 1 {
        format!("Pasted {lines} lines as a text layer: Layer > Text > Split Text into Lines makes a layer of each.")
    } else {
        "Pasted the text as a text layer.".into()
    };
}

/// `copied` put into the Main; false when there is nothing in it to paste.
/// `folder` takes the pictures kept (none: beside the project).
pub fn paste(s: &mut State, copied: &Copied, folder: Option<&Path>) -> bool {
    let from = s.scene.frame.round();
    let files: Vec<PathBuf> = copied.files.iter().filter(|f| f.exists()).cloned().collect();
    if !files.is_empty() {
        drop_on_timeline(s, &files, from);
        return true;
    }
    let kept_in = folder.map_or_else(|| pictures_folder(s.path.as_deref()), Path::to_path_buf);
    // A picture -- a screenshot, a picture copied in a browser -- is footage
    // of its own, kept as a PNG file the project points at.
    if let Some(picture) = &copied.picture {
        let kept = free_path(&kept_in, &format!("Pasted Picture {}", stamp()), "png");
        if std::fs::create_dir_all(&kept_in).and_then(|()| std::fs::write(&kept, picture)).is_err() {
            s.status = format!("The pasted picture could not be kept in {}.", native(&kept_in));
            return true;
        }
        if drop_on_timeline(s, std::slice::from_ref(&kept), from) {
            s.status = format!("Pasted the picture, kept as {}.", native(&kept));
        }
        return true;
    }
    let Some(text) = &copied.text else { return false };
    let mut words = text.replace("\r\n", "\n").replace('\r', "\n");
    // Blank lines before and after let go; the lines themselves kept.
    words.truncate(words.trim_end().len());
    let words = words.trim_start_matches('\n');
    if words.trim().is_empty() {
        return false;
    }
    // SVG markup: a drawing, kept as an .svg file and placed as a picture is.
    if svg_markup(words) {
        let kept = free_path(&kept_in, &format!("Pasted Drawing {}", stamp()), "svg");
        if std::fs::create_dir_all(&kept_in).and_then(|()| std::fs::write(&kept, words.as_bytes())).is_err() {
            s.status = format!("The pasted drawing could not be kept in {}.", native(&kept_in));
            return true;
        }
        s.status = if drop_on_timeline(s, std::slice::from_ref(&kept), from) {
            format!("Pasted the drawing, kept as {}: Layer > Shape > Shapes from SVG Layer makes shapes of it.", native(&kept))
        } else {
            format!("The drawing is kept as {}, but it could not be read as a picture.", native(&kept))
        };
        return true;
    }
    text_layer(s, words, from);
    true
}

/// The menu command.
pub fn command(s: &mut State) {
    let copied = crate::clipboard::read();
    if !paste(s, &copied, None) {
        s.status = "Nothing another program copied can be pasted: copy files, a picture or text first.".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(words: &str) -> Copied {
        Copied { text: Some(words.to_string()), ..Copied::default() }
    }

    #[test]
    fn text_becomes_a_layer_and_svg_a_drawing() {
        let folder = std::env::temp_dir().join(format!("wavy-paste-{}", std::process::id()));
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.frames = 120;
            scene.frame = 30.0;
            scene.width = 640;
            scene.height = 360;
        });
        let (layers, steps) = (s.scene.layers.len(), s.history.steps().0);
        assert!(!paste(&mut s, &text("  \n\n  "), Some(&folder)));
        assert!(paste(&mut s, &text("\r\nHello\r\nthere\r\n\r\n"), Some(&folder)));
        assert_eq!((s.scene.layers.len(), s.history.steps().0), (layers + 1, steps + 1));
        let l = s.scene.layers[0].clone();
        assert_eq!((l.kind.to_string(), l.text.to_string(), l.start, l.duration), ("text".into(), "Hello\nthere".into(), 30.0, 90.0));
        assert_eq!(l.p[slot::POSITION_X].base, 320.0);
        assert_eq!(s.status, "Pasted 2 lines as a text layer: Layer > Text > Split Text into Lines makes a layer of each.");
        s.undo();
        assert_eq!(s.scene.layers.len(), layers);
        // A drawing is kept as a file and placed as a picture.
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><rect width=\"20\" height=\"10\" fill=\"#f00\"/></svg>";
        let steps = s.history.steps().0;
        assert!(paste(&mut s, &text(svg), Some(&folder)));
        assert_eq!((s.scene.layers.len(), s.history.steps().0), (layers + 1, steps + 1));
        assert!(s.status.starts_with("Pasted the drawing, kept as"), "{}", s.status);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        s.undo();
        // Files copied in Explorer (and a picture, kept and placed): imported
        // and placed at the playhead, one step to undo.
        let picture = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(8, 4, image::Rgba([10, 200, 30, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let steps = s.history.steps().0;
        let assets = s.scene.assets.len();
        assert!(paste(&mut s, &Copied { picture: Some(picture), ..Copied::default() }, Some(&folder)));
        assert_eq!((s.scene.layers.len(), s.scene.assets.len(), s.history.steps().0), (layers + 1, assets + 1, steps + 1));
        let placed = s.scene.layers[0].clone();
        assert_eq!((placed.kind.to_string(), placed.start), ("image".into(), 30.0));
        assert!(s.status.starts_with("Pasted the picture, kept as"), "{}", s.status);
        let kept = PathBuf::from(placed.path.to_string());
        s.undo();
        assert_eq!((s.scene.layers.len(), s.scene.assets.len()), (layers, assets));
        assert!(paste(&mut s, &Copied { files: vec![kept.clone(), kept], ..Copied::default() }, Some(&folder)));
        assert_eq!((s.scene.layers.len(), s.history.steps().0), (layers + 2, steps + 1));
        s.undo();
        assert_eq!(s.scene.layers.len(), layers);
        let _ = std::fs::remove_dir_all(folder);
    }
}
