//! Take Snapshot (the camera under the viewer, Shift+F5): the frame as the
//! viewer shows it, at the Main's own size, on the system's clipboard. Once
//! the project has a file, it is kept as a PNG too, in a folder of its own
//! beside that file; until then the program holds it. The last one is also what
//! F5 holds up over the frame and what Compare with Snapshot shows; all of them
//! are in the Snapshot Gallery (gallery.rs).

use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui;

use crate::app::State;

/// The folder beside the project's file.
const FOLDER: &str = "Snapshots";

/// The most held of a project without a file, in bytes: the oldest go first.
const HELD: usize = 64 << 20;

/// Where a snapshot's PNG is.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    /// Taken before the project had a file: held until the program closes or another project
    /// is opened.
    Held(Arc<Vec<u8>>),
}

impl Source {
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Source::File(path) => std::fs::read(path).ok(),
            Source::Held(bytes) => Some(bytes.to_vec()),
        }
    }
}

/// A snapshot kept: its file's name without the ending -- the project's and the time --, its
/// picture, and when it was taken.
#[derive(Clone)]
pub struct Kept {
    pub name: String,
    pub source: Source,
    pub taken: SystemTime,
}

/// A snapshot being written, and what became of it.
pub struct Saving(Receiver<Result<Kept, String>>);

pub fn take(ctx: &egui::Context, s: &mut State) {
    let scene = wavy_core::edit::composition_scene(&s.scene, &s.group);
    let (w, h, frame) = (s.scene.width.max(1) as u32, s.scene.height.max(1) as u32, s.scene.frame);
    let picture = s.renderer_ready().render(&scene, frame, w, h);
    // Without the checkerboard the viewer has the Main's background behind it.
    let behind = (!s.viewer.shows.transparency).then(|| s.scene.background.rgba_f());
    let rgba = behind.map_or_else(|| straight(picture.data()), |[r, g, b, _]| over(picture.data(), [r, g, b].map(|c| c as f32)));
    // Its bytes as they are: the clipboard holds straight colour.
    ctx.copy_image(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba));

    // What F5 and Compare show, no larger than a texture may be.
    let most = ctx.input(|i| i.max_texture_side).min(4096) as f64;
    let shrink = most / f64::from(w.max(h));
    let held = if shrink >= 1.0 { picture } else { s.renderer_ready().render(&scene, frame, ((f64::from(w) * shrink) as u32).max(1), ((f64::from(h) * shrink) as u32).max(1)) };
    let image = egui::ColorImage::from_rgba_premultiplied([held.width() as usize, held.height() as usize], held.data());
    s.viewer.shows.snapshot = Some(ctx.load_texture("snapshot", image, egui::TextureOptions::LINEAR));

    let project = s.path.clone();
    s.status = match &project {
        Some(_) => "Snapshot on the clipboard; saving it beside the project\u{2026}".into(),
        None => format!("Snapshot on the clipboard ({w} \u{00d7} {h}). Once the project is saved, snapshots are kept in a folder beside it too."),
    };
    let time = crate::preview::viewer_time(s);
    let (tell, told) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let time = time.split(" /").next().unwrap_or(&time).replace(':', "-");
        let _ = tell.send(match project {
            Some(project) => save(&project, &time, w, h, &rgba),
            None => hold(&time, w, h, &rgba),
        });
        ctx.request_repaint();
    });
    s.snapshots_saving.push(Saving(told));
}

/// The snapshots there are, the oldest first: the pictures in the folder beside the project's
/// file, and those held.
pub fn all(s: &State) -> Vec<Kept> {
    let mut all = s.snapshots_held.clone();
    let folder = s.path.as_deref().and_then(Path::parent).map(|f| f.join(FOLDER));
    for file in folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten() {
        let path = file.path();
        // (Not the ones macOS puts beside a file on other systems' drives, "._name.png".)
        let hidden = file.file_name().to_string_lossy().starts_with('.');
        if hidden || !path.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|p| e.eq_ignore_ascii_case(p))) {
            continue;
        }
        let taken = file.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        all.push(Kept { name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), source: Source::File(path), taken });
    }
    all.sort_by(|a, b| a.taken.cmp(&b.taken).then_with(|| a.name.cmp(&b.name)));
    all
}

/// Says what became of those being written.
pub fn poll(s: &mut State) {
    for saving in std::mem::take(&mut s.snapshots_saving) {
        match saving.0.try_recv() {
            Ok(Ok(Kept { source: Source::File(file), .. })) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                s.status = format!("Snapshot on the clipboard and in the project's {FOLDER} folder: {name}");
            }
            Ok(Ok(mut kept)) => {
                let (held, name) = (&mut s.snapshots_held, kept.name.clone());
                let free = |name: &str, held: &[Kept]| !held.iter().any(|h| h.name == name);
                kept.name = (1..).map(|n| if n > 1 { format!("{name} ({n})") } else { name.clone() }).find(|n| free(n, held)).unwrap_or(name);
                held.push(kept);
                let size = |k: &Kept| if let Source::Held(png) = &k.source { png.len() } else { 0 };
                while held.len() > 1 && held.iter().map(size).sum::<usize>() > HELD {
                    held.remove(0);
                }
            }
            Ok(Err(why)) => s.status = format!("Snapshot on the clipboard, but it could not be saved beside the project: {why}"),
            Err(TryRecvError::Empty) => s.snapshots_saving.push(saving),
            Err(TryRecvError::Disconnected) => {}
        }
    }
}

/// The picture as a PNG held by the program: the project has no file to put it beside.
fn hold(time: &str, w: u32, h: u32, rgba: &[u8]) -> Result<Kept, String> {
    let mut png = Vec::new();
    encode(&mut png, w, h, rgba).map_err(|e| e.to_string())?;
    Ok(Kept { name: format!("Untitled {time}"), source: Source::Held(Arc::new(png)), taken: SystemTime::now() })
}

/// The picture as a PNG in the folder beside `project`, named by the project
/// and the time; one already there is left as it is.
fn save(project: &Path, time: &str, w: u32, h: u32, rgba: &[u8]) -> Result<Kept, String> {
    let folder = project.parent().ok_or("the project has no folder")?.join(FOLDER);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let project = project.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1.. {
        let again = if n > 1 { format!(" ({n})") } else { String::new() };
        let name = format!("{project} {time}{again}");
        let file = folder.join(format!("{name}.png"));
        let out = match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(out) => out,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        return match encode(BufWriter::new(out), w, h, rgba) {
            Ok(()) => Ok(Kept { name, source: Source::File(file), taken: SystemTime::now() }),
            Err(e) => {
                // Not half a picture.
                let _ = std::fs::remove_file(&file);
                Err(e.to_string())
            }
        };
    }
    unreachable!("a number is free")
}

fn encode(out: impl Write, w: u32, h: u32, rgba: &[u8]) -> Result<(), ::png::EncodingError> {
    let mut encoder = ::png::Encoder::new(out, w, h);
    encoder.set_color(::png::ColorType::Rgba);
    encoder.set_depth(::png::BitDepth::Eight);
    encoder.set_compression(::png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()
}

/// Straight colour, as a picture file holds it, of pixels already multiplied
/// by their alpha.
pub(crate) fn straight(pixels: &[u8]) -> Vec<u8> {
    let mut rgba = pixels.to_vec();
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3];
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            }
        }
    }
    rgba
}

/// The pixels laid over one colour (0 to 1).
fn over(pixels: &[u8], colour: [f32; 3]) -> Vec<u8> {
    let mut rgba = pixels.to_vec();
    for p in rgba.chunks_exact_mut(4).filter(|p| p[3] < 255) {
        let clear = f32::from(255 - p[3]);
        for (c, under) in p[..3].iter_mut().zip(colour) {
            *c = (f32::from(*c) + under * clear).round().min(255.0) as u8;
        }
        p[3] = 255;
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's rule: a snapshot goes to the clipboard; with the project
    /// saved, into a folder of its own beside the project as well.
    #[test]
    fn a_snapshot_goes_to_the_clipboard_and_beside_a_saved_project() {
        let mut s = State::for_tests();
        s.change(|scene| (scene.width, scene.height, scene.fps) = (64, 36, 30));
        s.scene.frame = 45.0;
        let folder = std::env::temp_dir().join(format!("wavy-snapshots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let ctx = egui::Context::default();
        let copied = |s: &mut State| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| take(ui.ctx(), s));
            out.textures_delta.clear();
            out.platform_output.commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyImage(image) => Some(image.size),
                _ => None,
            })
        };
        let written = |s: &mut State| {
            let began = std::time::Instant::now();
            while !s.snapshots_saving.is_empty() && began.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                poll(s);
            }
        };
        let names = |s: &State| all(s).into_iter().map(|k| k.name).collect::<Vec<_>>();
        for _ in 0..2 {
            assert_eq!(copied(&mut s), Some([64, 36]));
            written(&mut s);
        }
        assert!(!folder.join(FOLDER).exists() && s.viewer.shows.snapshot.is_some(), "no file, no folder");
        assert_eq!(names(&s), ["Untitled 00-00-01-15", "Untitled 00-00-01-15 (2)"], "but both are held");
        let held = all(&s)[1].source.bytes().and_then(|b| image::load_from_memory(&b).ok()).expect("a picture");
        assert_eq!((held.width(), held.height()), (64, 36));

        s.path = Some(folder.join("My MV.wavyflo"));
        for _ in 0..2 {
            assert_eq!(copied(&mut s), Some([64, 36]));
            written(&mut s);
            assert!(s.status.contains("Snapshots folder: My MV 00-00-01-15"), "{}", s.status);
        }
        let mut there: Vec<_> = std::fs::read_dir(folder.join(FOLDER)).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().to_string()).collect();
        there.sort();
        assert_eq!(there, ["My MV 00-00-01-15 (2).png", "My MV 00-00-01-15.png"]);
        let picture = image::open(folder.join(FOLDER).join(&there[1])).expect("a picture");
        assert_eq!((picture.width(), picture.height()), (64, 36));
        // The gallery's: these after those held, and no other files of the folder.
        std::fs::write(folder.join(FOLDER).join("._My MV 00-00-01-15.png"), "macOS's own").unwrap();
        std::fs::write(folder.join(FOLDER).join("notes.txt"), "of the person's").unwrap();
        assert_eq!(names(&s), ["Untitled 00-00-01-15", "Untitled 00-00-01-15 (2)", "My MV 00-00-01-15", "My MV 00-00-01-15 (2)"]);
        // Another project has its own.
        s.adopt(Default::default(), Some(folder.join("other").join("Second.wavyflo")));
        assert!(names(&s).is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_snapshots_pixels_are_what_the_viewer_shows() {
        // Half red, clear, and whole green.
        let pixels = [128, 0, 0, 128, 0, 0, 0, 0, 0, 200, 0, 255];
        assert_eq!(straight(&pixels), [255, 0, 0, 128, 0, 0, 0, 0, 0, 200, 0, 255]);
        assert_eq!(over(&pixels, [0.0, 0.0, 1.0]), [128, 0, 127, 255, 0, 0, 255, 255, 0, 200, 0, 255]);
    }
}
