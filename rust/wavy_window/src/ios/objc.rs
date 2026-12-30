//! The few things of Objective-C's that are spoken with here: its texts, its rects, and
//! classes of our own.

use std::ffi::{c_char, CStr};

use objc2::encode::{Encode, Encoding};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, ClassBuilder};
use objc2::{class, msg_send};

pub type Id = *mut AnyObject;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub fn of(r: egui::Rect) -> Rect {
        Rect { origin: Point { x: r.min.x.into(), y: r.min.y.into() }, size: Size { width: r.width().into(), height: r.height().into() } }
    }
}

/// UIEdgeInsets.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

// SAFETY: as the system declares them, in names, numbers and order.
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}
unsafe impl Encode for Insets {
    const ENCODING: Encoding = Encoding::Struct("UIEdgeInsets", &[f64::ENCODING; 4]);
}

/// NSString of `t`.
pub fn text(t: &str) -> Retained<AnyObject> {
    const UTF8: usize = 4;
    // SAFETY: so many bytes, copied; every &str is UTF-8.
    unsafe {
        let new: Id = msg_send![class!(NSString), alloc];
        let new: Id = msg_send![new, initWithBytes: t.as_ptr().cast::<std::ffi::c_void>(), length: t.len(), encoding: UTF8];
        Retained::from_raw(new).expect("a text")
    }
}

/// What an NSString says; empty for none.
///
/// # Safety
/// `t` is an NSString, or null.
pub unsafe fn said(t: Id) -> String {
    if t.is_null() {
        return String::new();
    }
    let bytes: *const c_char = msg_send![t, UTF8String];
    if bytes.is_null() { String::new() } else { CStr::from_ptr(bytes).to_string_lossy().into_owned() }
}

/// NSURL of a file.
pub fn file_url(path: &std::path::Path) -> Retained<AnyObject> {
    let path = text(&path.to_string_lossy());
    // SAFETY: a documented call, with a text.
    unsafe { msg_send![class!(NSURL), fileURLWithPath: &*path] }
}

/// The file an NSURL names.
///
/// # Safety
/// `url` is an NSURL, or null.
pub unsafe fn path_of(url: Id) -> Option<std::path::PathBuf> {
    if url.is_null() {
        return None;
    }
    let path: Id = msg_send![url, path];
    Some(said(path)).filter(|p| !p.is_empty()).map(Into::into)
}

/// NSArray of what is there.
pub fn array(of: &[Retained<AnyObject>]) -> Retained<AnyObject> {
    // SAFETY: documented calls; the array keeps what is put into it.
    unsafe {
        let all: Retained<AnyObject> = msg_send![class!(NSMutableArray), array];
        for one in of {
            let () = msg_send![&*all, addObject: &**one];
        }
        all
    }
}

/// A class of our own over one of the system's, with what `more` adds to it. Made once in
/// the life of a program.
pub fn class_of(name: &CStr, over: &AnyClass, speaks: &[&CStr], more: impl FnOnce(&mut ClassBuilder)) -> &'static AnyClass {
    if let Some(there) = AnyClass::get(name) {
        return there;
    }
    let mut class = ClassBuilder::new(name, over).expect("a name no other class has");
    for protocol in speaks.iter().filter_map(|p| AnyProtocol::get(p)) {
        class.add_protocol(protocol);
    }
    more(&mut class);
    class.register()
}

/// One of `class`, new.
pub fn new(class: &AnyClass) -> Retained<AnyObject> {
    // SAFETY: every class of the system's and ours that is asked for here has it.
    unsafe { msg_send![class, new] }
}
