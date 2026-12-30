//! What was copied, in this program or another (UIPasteboard). The system asks the person
//! before a program sees what another put there: it is looked into only for a paste.

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

use super::objc::{said, text as words, Id};

#[link(name = "UIKit", kind = "framework")]
extern "C" {
    fn UIImagePNGRepresentation(image: *const AnyObject) -> Id;
}

/// The person's own; one apart where the program is only tried (`WAVY_FLO_HOME`).
fn board() -> Retained<AnyObject> {
    // SAFETY: documented calls.
    unsafe {
        match std::env::var_os("WAVY_FLO_HOME") {
            Some(_) => msg_send![class!(UIPasteboard), pasteboardWithName: &*words("Wavy-Flo tried"), create: true],
            None => msg_send![class!(UIPasteboard), generalPasteboard],
        }
    }
}

/// How many times what is there has changed.
pub fn serial() -> u32 {
    // SAFETY: as above, here and below.
    autoreleasepool(|_| unsafe {
        let count: isize = msg_send![&*board(), changeCount];
        count as u32
    })
}

pub fn text() -> Option<String> {
    autoreleasepool(|_| unsafe {
        let board = board();
        let there: Bool = msg_send![&*board, hasStrings];
        if !there.as_bool() {
            return None;
        }
        let text: Id = msg_send![&*board, string];
        (!text.is_null()).then(|| said(text)).filter(|t| !t.is_empty())
    })
}

/// A picture, as the bytes of a PNG.
pub fn picture() -> Option<Vec<u8>> {
    autoreleasepool(|_| unsafe {
        let board = board();
        let there: Bool = msg_send![&*board, hasImages];
        if !there.as_bool() {
            return None;
        }
        let png: Id = msg_send![&*board, dataForPasteboardType: &*words("public.png")];
        if !png.is_null() {
            return Some(bytes(png));
        }
        let picture: Id = msg_send![&*board, image];
        if picture.is_null() {
            return None;
        }
        let png = UIImagePNGRepresentation(picture);
        (!png.is_null()).then(|| bytes(png))
    })
}

/// # Safety
/// `data` is an NSData.
unsafe fn bytes(data: Id) -> Vec<u8> {
    let (at, length): (*const u8, usize) = (msg_send![data, bytes], msg_send![data, length]);
    if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at, length).to_vec() }
}

pub fn set_text(text: &str) {
    autoreleasepool(|_| unsafe {
        let () = msg_send![&*board(), setString: &*words(text)];
    });
}

pub fn set_picture(png: &[u8]) {
    autoreleasepool(|_| unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: png.as_ptr().cast::<std::ffi::c_void>(), length: png.len()];
        let () = msg_send![&*board(), setData: &*data, forPasteboardType: &*words("public.png")];
    });
}
