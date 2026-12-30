//! The pixels the window is painted into, and how they get onto the glass.
//!
//! The system lays the window's picture there itself, from memory the program and the
//! graphics chip share (IOSurface): nothing is copied, by the one or the other. One that
//! is up must not be painted into, so there are up to three, by turns; each remembers
//! what its tiles held, and has only those painted that are others by now
//! (`Painter::paint_one`).

use std::ffi::c_void;

use egui::epaint::ClippedPrimitive;
use egui::Color32;
use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use super::objc::{text, Point, Rect, Size};
use crate::paint::Painter;

/// IOSurface, which the system takes as an object too.
#[repr(C)]
struct Surface {
    _own: [u8; 0],
}

// SAFETY: a pointer to one is what the system calls IOSurfaceRef.
unsafe impl RefEncode for Surface {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__IOSurface", &[]));
}

#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    fn IOSurfaceCreate(how: *const c_void) -> *mut Surface;
    fn IOSurfaceLock(surface: *mut Surface, how: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(surface: *mut Surface, how: u32, seed: *mut u32) -> i32;
    fn IOSurfaceGetBaseAddress(surface: *mut Surface) -> *mut c_void;
    fn IOSurfaceGetBytesPerRow(surface: *mut Surface) -> usize;
    fn IOSurfaceIsInUse(surface: *mut Surface) -> u8;
    fn IOSurfaceSetValue(surface: *mut Surface, key: *const c_void, value: *const c_void);
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(what: *const c_void);
}

/// So many pictures of the window at the most: the one that is up, the one that goes up
/// next, and the one that is painted.
const MOST: usize = 3;

/// One picture of the window.
struct One {
    surface: *mut Surface,
    /// What each tile held when it was painted last.
    held: Vec<u64>,
    /// When: the higher, the later.
    turn: u64,
}

impl One {
    fn new([w, h]: [usize; 2]) -> Option<One> {
        /// A pixel: blue, green, red, alpha, a byte each.
        const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
        // SAFETY: documented calls: a dictionary of texts and numbers, and what is made
        // from it.
        unsafe {
            let how: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
            for (key, value) in [("IOSurfaceWidth", w as u64), ("IOSurfaceHeight", h as u64), ("IOSurfaceBytesPerElement", 4), ("IOSurfaceBytesPerRow", w as u64 * 4), ("IOSurfacePixelFormat", BGRA.into())] {
                let number: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithUnsignedLongLong: value];
                let () = msg_send![&*how, setObject: &*number, forKey: &*text(key)];
            }
            let surface = IOSurfaceCreate(Retained::as_ptr(&how).cast());
            if surface.is_null() {
                return None;
            }
            let one = One { surface, held: Vec::new(), turn: 0 };
            // The colours are sRGB's, as everywhere in the program: said, or a screen that
            // has more of them shows them stronger.
            let (key, value) = (text("IOSurfaceColorSpace"), text("kCGColorSpaceSRGB"));
            IOSurfaceSetValue(surface, Retained::as_ptr(&key).cast(), Retained::as_ptr(&value).cast());
            (IOSurfaceGetBytesPerRow(surface) == w * 4).then_some(one)
        }
    }

    fn in_use(&self) -> bool {
        // SAFETY: a surface of ours.
        unsafe { IOSurfaceIsInUse(self.surface) != 0 }
    }
}

impl Drop for One {
    fn drop(&mut self) {
        // SAFETY: made here; what is up is kept by its layer.
        unsafe { CFRelease(self.surface.cast_const().cast()) }
    }
}

pub struct Screen {
    /// The view's layer.
    layer: Retained<AnyObject>,
    /// What the view shows, in pixels, and how wide its pictures are for that.
    size: [usize; 2],
    wide: usize,
    all: Vec<One>,
    /// The one that is up.
    up: Option<usize>,
    turn: u64,
}

impl Screen {
    pub fn new(layer: Retained<AnyObject>) -> Screen {
        Screen { layer, size: [0, 0], wide: 0, all: Vec::new(), up: None, turn: 0 }
    }

    /// The window's picture as it is now, `size` across and down: painted where it is
    /// another than the one that is up, and put up. Whether it was.
    pub fn show(&mut self, painter: &mut Painter, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32) -> bool {
        if size.contains(&0) {
            return false;
        }
        if self.size != size {
            // The graphics chip reads rows of 64 bytes and their like.
            (self.size, self.wide) = (size, size[0].next_multiple_of(16));
            self.all.clear();
            self.up = None;
        }
        let whole = [self.wide, size[1]];
        let (all, up, turn) = (&mut self.all, self.up, &mut self.turn);
        let mut painted = None;
        painter.paint_one(whole, per_point, shapes, ground, |now| {
            if up.is_some_and(|up| all[up].held == now) {
                return None;
            }
            // The one painted last of those that are free: most of its tiles are still
            // those of now.
            let mut free: Vec<usize> = (0..all.len()).filter(|&k| Some(k) != up && !all[k].in_use()).collect();
            free.sort_by_key(|&k| std::cmp::Reverse(all[k].turn));
            let mine = match free.first() {
                Some(&k) => k,
                None if all.len() < MOST => {
                    all.push(One::new(whole)?);
                    all.len() - 1
                }
                // All of them in use, of which there should be none: the oldest.
                None => (0..all.len()).filter(|&k| Some(k) != up).min_by_key(|&k| all[k].turn)?,
            };
            painted = Some(mine);
            *turn += 1;
            let one = &mut all[mine];
            one.turn = *turn;
            // SAFETY: a surface of ours of this size, which nobody else has now.
            let pixels = unsafe {
                IOSurfaceLock(one.surface, 0, std::ptr::null_mut());
                std::slice::from_raw_parts_mut(IOSurfaceGetBaseAddress(one.surface).cast::<u32>(), whole[0] * whole[1])
            };
            Some((pixels, &mut one.held))
        });
        let Some(k) = painted else { return false };
        // SAFETY: locked above; the layer keeps what it is given.
        unsafe {
            let surface = self.all[k].surface;
            IOSurfaceUnlock(surface, 0, std::ptr::null_mut());
            let () = msg_send![class!(CATransaction), begin];
            let () = msg_send![class!(CATransaction), setDisableActions: true];
            let seen = Rect { origin: Point::default(), size: Size { width: size[0] as f64 / self.wide as f64, height: 1.0 } };
            let () = msg_send![&*self.layer, setContentsRect: seen];
            let () = msg_send![&*self.layer, setContents: surface.cast::<AnyObject>()];
            let () = msg_send![class!(CATransaction), commit];
        }
        self.up = Some(k);
        true
    }

    /// The pixels that are up, without what is only there for the chip's sake.
    pub fn picture(&self) -> Option<egui::ColorImage> {
        let one = &self.all[self.up?];
        let [w, h] = self.size;
        // SAFETY: read, while it is locked for that.
        unsafe {
            IOSurfaceLock(one.surface, 1, std::ptr::null_mut());
            let pixels = std::slice::from_raw_parts(IOSurfaceGetBaseAddress(one.surface).cast::<u32>(), self.wide * h);
            let colours = pixels.chunks_exact(self.wide).flat_map(|row| &row[..w]).map(|p| Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, *p as u8)).collect();
            IOSurfaceUnlock(one.surface, 1, std::ptr::null_mut());
            Some(egui::ColorImage::new([w, h], colours))
        }
    }
}
