//! The system's clipboard, both ways: what other programs copied is read from
//! it, and what is copied in Wavy-Flo goes onto it.
//!
//! eframe's own way there is a library this program does not carry. Without
//! one egui keeps what is copied to itself and pastes only that, and a picture
//! goes nowhere. [`Link`] stands between the two: a paste is given the
//! system's text in place of egui's, and a text or a picture copied goes to
//! the system.

use std::path::PathBuf;

use eframe::egui::{self, Event, OutputCommand};

pub use system::{read, serial};

/// What the clipboard holds that can be pasted.
#[derive(Default)]
pub struct Copied {
    /// Files and folders copied in Explorer or Finder.
    pub files: Vec<PathBuf>,
    /// A picture, as the bytes of a PNG.
    pub picture: Option<Vec<u8>>,
    pub text: Option<String>,
}

/// egui joined to the system's clipboard.
pub struct Link;

impl egui::Plugin for Link {
    fn debug_name(&self) -> &'static str {
        "the system's clipboard"
    }

    fn input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        for event in input.events.iter_mut().filter(|e| matches!(e, Event::Paste(_))) {
            *event = match system::text() {
                Some(text) => Event::Paste(text.replace("\r\n", "\n")),
                // No text there: a paste all the same, of a picture, of files or
                // of what was copied here. Fields let it pass.
                None => Event::PasteImage(Default::default()),
            };
        }
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        let commands = &mut output.platform_output.commands;
        commands.retain(|command| match command {
            OutputCommand::CopyText(text) if !text.is_empty() => {
                system::set_text(text);
                true
            }
            OutputCommand::CopyImage(image) => {
                let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                system::set_picture(image.size[0] as u32, image.size[1] as u32, &rgba);
                false
            }
            OutputCommand::CopyText(_) => false,
            _ => true,
        });
        // egui tells of a paste only while it holds a text of its own.
        if !commands.iter().any(|c| matches!(c, OutputCommand::CopyText(_))) {
            commands.push(OutputCommand::CopyText(" ".into()));
        }
    }
}

/// Straight RGBA as the bytes of a PNG, made quickly rather than small.
fn png_of(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(rgba.len() / 2);
    let mut encoder = ::png::Encoder::new(&mut out, width, height);
    encoder.set_color(::png::ColorType::Rgba);
    encoder.set_depth(::png::BitDepth::Eight);
    encoder.set_compression(::png::Compression::Fast);
    encoder.write_header().and_then(|mut w| w.write_image_data(rgba).and_then(|()| w.finish())).ok()?;
    Some(out)
}

/// The same as CF_DIBV5 holds it, which says where the alpha is: a header of
/// 124 bytes, then blue, green, red and alpha from the bottom row up.
#[cfg(any(windows, test))]
fn dib_of(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut dib = Vec::with_capacity(124 + rgba.len());
    // Size, width, height; one plane of 32 bits; BI_BITFIELDS.
    for n in [124, width, height, 1 | 32 << 16, 3, rgba.len() as u32, 0, 0, 0, 0] {
        dib.extend_from_slice(&n.to_le_bytes());
    }
    // Where each colour is, sRGB, its end points and gammas unsaid, pictures.
    for n in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000, u32::from_be_bytes(*b"sRGB")] {
        dib.extend_from_slice(&n.to_le_bytes());
    }
    dib.extend_from_slice(&[0; 48]);
    dib.extend_from_slice(&4u32.to_le_bytes());
    dib.extend_from_slice(&[0; 12]);
    for row in rgba.chunks_exact(width.max(1) as usize * 4).rev() {
        dib.extend(row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    dib
}

/// A device independent bitmap (CF_DIB) as PNG bytes.
#[cfg(any(windows, test))]
fn png_of_dib(dib: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize, len: usize| dib.get(at..at + len).map(|b| b.iter().rev().fold(0u32, |n, &x| (n << 8) | u32::from(x)));
    let header = number(0, 4)? as usize;
    let bits = number(14, 2)?;
    let packing = number(16, 4)?;
    let mut used = number(32, 4)?;
    if used == 0 && bits <= 8 {
        used = 1 << bits;
    }
    // Where the pixels start: after the header, the masks a plain header of
    // bit fields has after it, and the palette.
    let masks = if header == 40 && packing == 3 { 12 } else { 0 };
    let offset = 14 + header + masks + used as usize * 4;
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&(offset as u32).to_le_bytes());
    file.extend_from_slice(dib);
    let mut picture = image::load_from_memory_with_format(&file, image::ImageFormat::Bmp).ok()?.to_rgba8();
    // A bitmap with no alpha at all leaves it zero: that is opaque.
    if picture.pixels().all(|p| p.0[3] == 0) {
        picture.pixels_mut().for_each(|p| p.0[3] = 255);
    }
    png_of(picture.width(), picture.height(), &picture)
}

#[cfg(windows)]
mod system {
    use std::path::PathBuf;

    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    use super::{dib_of, png_of, png_of_dib, Copied};

    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;

    /// The clipboard held open, and closed again when it is let go.
    struct Held;

    impl Held {
        fn open() -> Option<Held> {
            // Another program may hold it a moment. (Windows asks for a window
            // to go with what is put there.)
            (0..10).find_map(|_| {
                // SAFETY: closed by the drop.
                if unsafe { OpenClipboard(Some(wavy_script::dialogs::owner())) }.is_ok() {
                    return Some(Held);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            })
        }

        /// The bytes it holds of one kind.
        fn bytes(&self, format: u32) -> Option<Vec<u8>> {
            // SAFETY: the clipboard is open; the block is locked for as long as
            // it is read, and only within its size.
            unsafe {
                let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
                let size = GlobalSize(handle);
                let start = GlobalLock(handle).cast::<u8>();
                if start.is_null() {
                    return None;
                }
                let out = std::slice::from_raw_parts(start, size).to_vec();
                let _ = GlobalUnlock(handle);
                Some(out)
            }
        }

        fn text(&self) -> Option<String> {
            let units: Vec<u16> = self.bytes(CF_UNICODETEXT)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            Some(String::from_utf16_lossy(&units))
        }

        /// Given `bytes` of one kind, which are Windows' once it has taken them.
        fn give(&self, format: u32, bytes: &[u8]) -> bool {
            // SAFETY: a block of the bytes' length, locked while they are copied
            // into it; freed here if Windows does not take it.
            unsafe {
                let Ok(block) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
                let to = GlobalLock(block).cast::<u8>();
                if !to.is_null() {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                    let _ = GlobalUnlock(block);
                    if SetClipboardData(format, Some(HANDLE(block.0))).is_ok() {
                        return true;
                    }
                }
                let _ = GlobalFree(Some(block));
                false
            }
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: opened by this thread.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// The PNG that browsers and painting programs give, and take.
    fn png_kind() -> u32 {
        // SAFETY: a name that lives on.
        unsafe { RegisterClipboardFormatW(w!("PNG")) }
    }

    /// How many times the clipboard has changed (the system counts it).
    pub fn serial() -> u32 {
        // SAFETY: no arguments; only reads a counter.
        unsafe { GetClipboardSequenceNumber() }
    }

    pub fn text() -> Option<String> {
        Held::open()?.text().filter(|t| !t.is_empty())
    }

    pub fn read() -> Copied {
        let mut copied = Copied::default();
        let Some(held) = Held::open() else { return copied };
        // SAFETY: the clipboard is open, and each name is asked for its length first.
        unsafe {
            if let Ok(handle) = GetClipboardData(CF_HDROP) {
                let drop = HDROP(handle.0);
                for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                    let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                    let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                    copied.files.push(PathBuf::from(String::from_utf16_lossy(&name[..n])));
                }
            }
        }
        // The PNG keeps what is see-through; else the plain picture Windows
        // keeps.
        copied.picture = held.bytes(png_kind()).filter(|b| image::load_from_memory_with_format(b, image::ImageFormat::Png).is_ok()).or_else(|| held.bytes(CF_DIB).and_then(|d| png_of_dib(&d)));
        copied.text = held.text();
        copied
    }

    /// The clipboard given these and nothing else.
    fn put(kinds: &[(u32, Vec<u8>)]) -> bool {
        let Some(held) = Held::open() else { return false };
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard() }.is_ok() && kinds.iter().fold(false, |any, (format, bytes)| held.give(*format, bytes) || any)
    }

    pub fn set_text(text: &str) -> bool {
        // Windows' own lines end in both.
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        put(&[(CF_UNICODETEXT, text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect())])
    }

    pub fn set_picture(width: u32, height: u32, rgba: &[u8]) -> bool {
        let png = png_of(width, height, rgba).map(|b| (png_kind(), b));
        let kinds: Vec<_> = png.into_iter().chain(Some((CF_DIBV5, dib_of(width, height, rgba)))).collect();
        put(&kinds)
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::path::PathBuf;

    use objc2::rc::{autoreleasepool, Retained};
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF};
    use objc2_foundation::{NSData, NSDictionary, NSString, NSURL};

    use super::{png_of, Copied};

    /// The person's own; one apart where the program is only tried, by the
    /// tests or with `WAVY_FLO_HOME` (wavy_script's places.rs).
    fn board() -> Retained<NSPasteboard> {
        let apart = std::env::var_os("WAVY_FLO_HOME").map(|h| h.to_string_lossy().into_owned());
        match if cfg!(test) { Some(format!("test {}", std::process::id())) } else { apart } {
            Some(name) => NSPasteboard::pasteboardWithName(&NSString::from_str(&format!("Wavy-Flo {name}"))),
            None => NSPasteboard::generalPasteboard(),
        }
    }

    /// How many times the clipboard has changed (the system counts it).
    pub fn serial() -> u32 {
        autoreleasepool(|_| board().changeCount() as u32)
    }

    pub fn text() -> Option<String> {
        // SAFETY: the kinds are constants of AppKit's, here and below.
        autoreleasepool(|_| board().stringForType(unsafe { NSPasteboardTypeString }).map(|t| t.to_string())).filter(|t| !t.is_empty())
    }

    pub fn read() -> Copied {
        autoreleasepool(|_| {
            let board = board();
            let path_of = |address: Retained<NSString>| Some(PathBuf::from(NSURL::URLWithString(&address)?.filePathURL()?.path()?.to_string()));
            let items = board.pasteboardItems();
            // SAFETY: as above.
            let files: Vec<PathBuf> = items.iter().flatten().filter_map(|item| path_of(item.stringForType(unsafe { NSPasteboardTypeFileURL })?)).collect();
            // (With a file comes a picture of its icon.)
            let picture = if files.is_empty() { picture(&board) } else { None };
            Copied { files, picture, text: text() }
        })
    }

    /// The PNG that browsers and painting programs give, as it is; else the
    /// TIFF that every program on a Mac gives, made one.
    fn picture(board: &NSPasteboard) -> Option<Vec<u8>> {
        // SAFETY: as above; no property is given with the picture.
        unsafe {
            let png = board.dataForType(NSPasteboardTypePNG).map(|d| d.to_vec());
            png.filter(|b| image::load_from_memory_with_format(b, image::ImageFormat::Png).is_ok()).or_else(|| {
                let picture = NSBitmapImageRep::imageRepWithData(&*board.dataForType(NSPasteboardTypeTIFF)?)?;
                Some(picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?.to_vec())
            })
        }
    }

    pub fn set_text(text: &str) -> bool {
        autoreleasepool(|_| {
            let board = board();
            board.clearContents();
            // SAFETY: as above.
            board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
        })
    }

    pub fn set_picture(width: u32, height: u32, rgba: &[u8]) -> bool {
        let Some(png) = png_of(width, height, rgba) else { return false };
        autoreleasepool(|_| {
            let png = NSData::with_bytes(&png);
            let tiff = NSBitmapImageRep::imageRepWithData(&png).and_then(|p| p.TIFFRepresentation());
            let board = board();
            board.clearContents();
            // SAFETY: as above.
            unsafe { board.setData_forType(Some(&png), NSPasteboardTypePNG) | (tiff.is_some() && board.setData_forType(tiff.as_deref(), NSPasteboardTypeTIFF)) }
        })
    }

    /// Text and files put there as other programs put them.
    #[cfg(test)]
    pub fn give(files: &[&std::path::Path], tiff: Option<&[u8]>) {
        use objc2::runtime::ProtocolObject;
        use objc2_app_kit::NSPasteboardWriting;
        let board = board();
        board.clearContents();
        let urls: Vec<_> = files.iter().map(|f| ProtocolObject::<dyn NSPasteboardWriting>::from_retained(NSURL::fileURLWithPath(&NSString::from_str(&f.to_string_lossy())))).collect();
        board.writeObjects(&objc2_foundation::NSArray::from_retained_slice(&urls));
        if let Some(tiff) = tiff {
            // SAFETY: as above.
            board.setData_forType(Some(&NSData::with_bytes(tiff)), unsafe { NSPasteboardTypeTIFF });
        }
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
mod system {
    use wavy_window::board;

    pub use board::{serial, text};

    pub fn read() -> super::Copied {
        super::Copied { files: Vec::new(), picture: board::picture(), text: text() }
    }

    pub fn set_text(text: &str) -> bool {
        board::set_text(text);
        true
    }

    pub fn set_picture(width: u32, height: u32, rgba: &[u8]) -> bool {
        let png = super::png_of(width, height, rgba);
        png.inspect(|png| board::set_picture(png)).is_some()
    }
}

/// A system with no clipboard known here: egui's own.
#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
mod system {
    use std::sync::Mutex;

    static KEPT: Mutex<String> = Mutex::new(String::new());

    pub fn serial() -> u32 {
        0
    }

    pub fn text() -> Option<String> {
        KEPT.lock().ok().map(|t| t.clone()).filter(|t| !t.is_empty())
    }

    pub fn read() -> super::Copied {
        super::Copied::default()
    }

    pub fn set_text(text: &str) -> bool {
        KEPT.lock().map(|mut t| *t = text.to_string()).is_ok()
    }

    pub fn set_picture(_: u32, _: u32, _: &[u8]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let picture = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap().to_rgba8();
        (picture.width(), picture.height(), picture.into_raw())
    }

    #[test]
    fn a_bitmap_read_as_a_picture() {
        // 2x1, 32 bits, no alpha: blue then red, as CF_DIB holds them.
        let mut dib = Vec::new();
        for v in [40u32, 2, 1] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&[1, 0, 32, 0]);
        for v in [0u32, 8, 0, 0, 0, 0] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&[255, 0, 0, 0, 0, 0, 255, 0]);
        assert_eq!(pixels(&png_of_dib(&dib).unwrap()), (2, 1, vec![0, 0, 255, 255, 255, 0, 0, 255]));
        // And one of ours, what is see-through kept, the right way up.
        let rgba: Vec<u8> = (0..3 * 2 * 4).map(|i| (i * 11) as u8).collect();
        let ours = dib_of(3, 2, &rgba);
        assert_eq!((ours.len(), &ours[..4]), (124 + rgba.len(), 124u32.to_le_bytes().as_slice()));
        assert_eq!(pixels(&png_of_dib(&ours).unwrap()), (3, 2, rgba));
    }

    /// Copied here and pasted there, and the other way about. (On Windows it
    /// would be the person's own clipboard: `cargo test clipboard -- --ignored`.)
    #[test]
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    #[cfg_attr(windows, ignore = "changes the clipboard")]
    fn both_ways() {
        // A field with the keyboard, its words picked, given one event.
        let ctx = egui::Context::default();
        ctx.add_plugin(Link);
        let field = |words: &mut String, events: Vec<Event>| {
            let id = egui::Id::unique("a field");
            let input = egui::RawInput { events, focused: true, ..Default::default() };
            let mut kept = String::new();
            let mut out = ctx.run_ui(input, |ui| {
                ui.memory_mut(|m| m.request_focus(id));
                let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(words.chars().count()));
                let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), id);
                ui.add(egui::TextEdit::multiline(words).id(id));
            });
            out.textures_delta.clear();
            for command in &out.platform_output.commands {
                match command {
                    OutputCommand::CopyText(text) => kept = text.clone(),
                    OutputCommand::CopyImage(_) => panic!("left for egui"),
                    _ => {}
                }
            }
            kept
        };
        let mut words = "Tulisan \u{1F98B}\nbaris dua".to_string();
        assert_eq!(field(&mut words, vec![]), " ", "a text for egui to tell of a paste by");
        let before = serial();
        assert_eq!(field(&mut words, vec![Event::Copy]), words);
        assert_ne!(serial(), before);
        assert_eq!(system::text().map(|t| t.replace("\r\n", "\n")), Some(words.clone()));
        assert_eq!(read().text.map(|t| t.replace("\r\n", "\n")), Some(words.clone()));
        // Another program's text comes in place of egui's.
        assert!(system::set_text("dari luar\r\nsini"));
        field(&mut words, vec![Event::Paste("what egui has".into())]);
        assert_eq!(words, "dari luar\nsini");

        // A picture: no text, so a field lets the paste pass.
        let rgba: Vec<u8> = (0..5 * 4 * 4).map(|i| if i % 4 == 3 { 255 - i as u8 } else { (i * 3) as u8 }).collect();
        ctx.run_ui(Default::default(), |ui| ui.ctx().copy_image(egui::ColorImage::from_rgba_premultiplied([5, 4], &rgba))).textures_delta.clear();
        assert_eq!(system::text(), None);
        field(&mut words, vec![Event::Paste("what egui has".into())]);
        assert_eq!(words, "dari luar\nsini");
        let copied = read();
        assert!(copied.files.is_empty() && copied.text.is_none());
        assert_eq!(pixels(&copied.picture.unwrap()), (5, 4, rgba));
        #[cfg(target_os = "macos")]
        {
            // Only a TIFF, as many a Mac program gives; then files with a
            // picture beside them, as Finder does.
            let mut tiff = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 100, 50, 255])).write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
            system::give(&[], Some(tiff.get_ref()));
            let (w, h, colour) = pixels(&read().picture.unwrap());
            assert!((w, h) == (3, 2) && colour.chunks_exact(4).all(|p| p == [200, 100, 50, 255]), "{colour:?}");
            let files = ["/System/Library/Fonts/Helvetica.ttc", "/System/Library/Core Services"].map(std::path::Path::new);
            system::give(&files, Some(tiff.get_ref()));
            let copied = read();
            assert_eq!(copied.files, files);
            assert!(copied.picture.is_none());
        }
        assert!(system::set_text("selesai"));
    }
}
