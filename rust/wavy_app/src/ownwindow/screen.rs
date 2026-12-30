//! The pixels the window is painted into, and how they get onto it: the system's own
//! way of putting up a picture, which every computer has.

use egui_winit::winit::window::Window;

pub use system::Screen;

/// GDI: pixels the system shares with the program, copied into the window. What puts
/// the desktop together shows them at its next refresh, never half of one and half of
/// another.
#[cfg(windows)]
mod system {
    use super::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
    };

    pub struct Screen {
        window: HWND,
        /// What is copied from, with the bitmap it had to begin with.
        dc: HDC,
        first: Option<HGDIOBJ>,
        bitmap: Option<HBITMAP>,
        pixels: *mut u32,
        size: [usize; 2],
    }

    impl Screen {
        pub fn new(window: &Window) -> Result<Screen, String> {
            let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
                return Err("the window has no handle".into());
            };
            // SAFETY: a memory of no window's.
            let dc = unsafe { CreateCompatibleDC(None) };
            if dc.is_invalid() {
                return Err("no device context".into());
            }
            Ok(Screen { window: HWND(handle.hwnd.get() as *mut _), dc, first: None, bitmap: None, pixels: std::ptr::null_mut(), size: [0, 0] })
        }

        /// The pixels to paint into, `size` across and down, and whether they are new
        /// ones: else they are as they were left.
        pub fn pixels(&mut self, size: [usize; 2]) -> Option<(&mut [u32], bool)> {
            let fresh = self.size != size || self.pixels.is_null();
            if fresh {
                self.let_go();
                let header = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size[0] as i32,
                    // (From the top down.)
                    biHeight: -(size[1] as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                // SAFETY: `bits` is where its pixels are, for as long as the bitmap is.
                unsafe {
                    let made = CreateDIBSection(Some(self.dc), &BITMAPINFO { bmiHeader: header, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
                    if bits.is_null() {
                        let _ = DeleteObject(made.into());
                        return None;
                    }
                    let before = SelectObject(self.dc, made.into());
                    self.first.get_or_insert(before);
                    self.bitmap = Some(made);
                }
                (self.pixels, self.size) = (bits.cast(), size);
            }
            // SAFETY: the system is done with them, and there are so many.
            Some(unsafe {
                let _ = GdiFlush();
                (std::slice::from_raw_parts_mut(self.pixels, size[0] * size[1]), fresh)
            })
        }

        /// Those areas of them onto the window.
        pub fn show(&mut self, areas: &[[usize; 4]]) {
            if self.pixels.is_null() || areas.is_empty() {
                return;
            }
            // SAFETY: the window is there for as long as its screen; both are of the
            // same size, or what lies beyond is left out.
            unsafe {
                let to = GetDC(Some(self.window));
                if to.is_invalid() {
                    return;
                }
                for a in areas {
                    let [x, y, right, bottom] = a.map(|v| v as i32);
                    let _ = BitBlt(to, x, y, right - x, bottom - y, Some(self.dc), x, y, SRCCOPY);
                }
                ReleaseDC(Some(self.window), to);
            }
        }

        fn let_go(&mut self) {
            (self.pixels, self.size) = (std::ptr::null_mut(), [0, 0]);
            if let Some(bitmap) = self.bitmap.take() {
                // SAFETY: made above, and no longer chosen.
                unsafe {
                    if let Some(first) = self.first {
                        SelectObject(self.dc, first);
                    }
                    let _ = DeleteObject(bitmap.into());
                }
            }
        }
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            self.let_go();
            // SAFETY: made in `new`.
            unsafe {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

/// A picture made of them, given to the layer of the window's view.
#[cfg(target_os = "macos")]
mod system {
    use super::Window;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, Encode, Encoding};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGDataProviderCreateWithCFData(data: *const c_void) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGImageRelease(image: *mut c_void);
        fn CGImageCreate(width: usize, height: usize, bits: usize, bits_a_pixel: usize, bytes_a_row: usize, space: *mut c_void, how: u32, provider: *mut c_void, decode: *const f64, smooth: bool, intent: i32) -> *mut c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
        fn CFRelease(what: *const c_void);
    }
    #[link(name = "QuartzCore", kind = "framework")]
    extern "C" {}

    /// CGImageRef, as a layer takes it.
    #[repr(transparent)]
    struct Image(*mut c_void);
    // SAFETY: a pointer to it is all it is.
    unsafe impl Encode for Image {
        const ENCODING: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
    }

    pub struct Screen {
        layer: Retained<AnyObject>,
        pixels: Vec<u32>,
        size: [usize; 2],
    }

    impl Screen {
        pub fn new(window: &Window) -> Result<Screen, String> {
            let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else {
                return Err("the window has no view".into());
            };
            // SAFETY: the view lives as long as its window, and a view asked for a layer
            // has one.
            let layer: Option<Retained<AnyObject>> = unsafe {
                let view: &AnyObject = handle.ns_view.cast().as_ref();
                let () = msg_send![view, setWantsLayer: true];
                msg_send![view, layer]
            };
            Ok(Screen { layer: layer.ok_or("the window's view has no layer")?, pixels: Vec::new(), size: [0, 0] })
        }

        /// The pixels to paint into, `size` across and down, and whether they are new
        /// ones: else they are as they were left.
        pub fn pixels(&mut self, size: [usize; 2]) -> Option<(&mut [u32], bool)> {
            let fresh = self.size != size;
            if fresh {
                self.pixels.clear();
                self.pixels.resize(size[0] * size[1], 0xFF00_0000);
                self.size = size;
            }
            Some((&mut self.pixels, fresh))
        }

        /// All of them onto the window, where any changed: a layer takes a whole picture.
        pub fn show(&mut self, areas: &[[usize; 4]]) {
            let [w, h] = self.size;
            if areas.is_empty() || w * h == 0 {
                return;
            }
            // SAFETY: each made here is let go of here; the picture has a copy of the
            // pixels, and the layer keeps the picture.
            unsafe {
                let data = CFDataCreate(std::ptr::null(), self.pixels.as_ptr().cast(), (w * h * 4) as isize);
                if data.is_null() {
                    return;
                }
                let (space, provider) = (CGColorSpaceCreateDeviceRGB(), CGDataProviderCreateWithCFData(data));
                // No alpha, first of four, the lowest byte first; with no change of colours.
                const HOW: u32 = 6 | 2 << 12;
                let image = CGImageCreate(w, h, 8, 32, w * 4, space, HOW, provider, std::ptr::null(), false, 0);
                if let Some(transaction) = AnyClass::get(c"CATransaction") {
                    let () = msg_send![transaction, begin];
                    let () = msg_send![transaction, setDisableActions: true];
                    let () = msg_send![&*self.layer, setContents: Image(image)];
                    let () = msg_send![transaction, commit];
                }
                CGImageRelease(image);
                CGDataProviderRelease(provider);
                CGColorSpaceRelease(space);
                CFRelease(data);
            }
        }
    }
}
