//! The window's picture on the glass: painted by the processor into memory of its own,
//! where only what changed is painted (`Painter::paint`), and of that the area that
//! changed copied into the picture the system puts up next. (Into the system's directly
//! it would all have to be painted: it gives another of its few each time, and says only
//! of an area that the rest is as it was.)

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use egui::epaint::ClippedPrimitive;
use egui::Color32;

use super::system::{self, Area, Pixels};
use crate::paint::Painter;

/// What the system lets the program show itself in; it takes it back when it likes, and
/// waits for that until nobody paints into it (`mod.rs`, `window_gone`).
pub struct Surface(*mut c_void);

// SAFETY: a window may be used from any thread, by one at a time.
unsafe impl Send for Surface {}

static SURFACE: Mutex<Option<Surface>> = Mutex::new(None);

pub fn surface() -> MutexGuard<'static, Option<Surface>> {
    SURFACE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Surface {
    /// # Safety
    /// `window` is an ANativeWindow the system just gave.
    pub unsafe fn new(window: *mut c_void) -> Surface {
        system::ANativeWindow_acquire(window);
        system::ANativeWindow_setBuffersGeometry(window, 0, 0, system::RGBX);
        Surface(window)
    }

    pub fn size(&self) -> [usize; 2] {
        // SAFETY: a window held since `new`.
        unsafe { [system::ANativeWindow_getWidth(self.0), system::ANativeWindow_getHeight(self.0)].map(|v| v.max(0) as usize) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: held since `new`.
        unsafe { system::ANativeWindow_release(self.0) };
    }
}

#[derive(Default)]
pub struct Screen {
    size: [usize; 2],
    pixels: Vec<u32>,
    /// What of it is not on the glass yet.
    owed: Option<[usize; 4]>,
}

fn both(a: Option<[usize; 4]>, b: [usize; 4]) -> [usize; 4] {
    a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

impl Screen {
    /// All of it is to be put up again: the system took the last one.
    pub fn forget(&mut self) {
        self.owed = Some([0, 0, self.size[0], self.size[1]]);
    }

    /// The window's picture as it is now, `size` across and down. Whether it was put up.
    pub fn show(&mut self, painter: &mut Painter, size: [usize; 2], per_point: f32, shapes: &[ClippedPrimitive], ground: Color32) -> bool {
        if size.contains(&0) {
            return false;
        }
        if self.size != size {
            self.size = size;
            self.pixels.clear();
            self.pixels.resize(size[0] * size[1], 0);
            painter.forget();
            self.forget();
        }
        for area in painter.paint(&mut self.pixels, size, per_point, shapes, ground) {
            self.owed = Some(both(self.owed, area));
        }
        let Some(owed) = self.owed else { return false };
        let surface = surface();
        let Some(window) = surface.as_ref().filter(|s| s.size() == size) else { return false };
        let mut dirty = Area { left: owed[0] as i32, top: owed[1] as i32, right: owed[2] as i32, bottom: owed[3] as i32 };
        let mut into = Pixels::default();
        // SAFETY: a window held for as long as its lock is; the picture it gives is
        // `stride` by `height` pixels until it is posted, and written within `dirty`.
        unsafe {
            if system::ANativeWindow_lock(window.0, &mut into, &mut dirty) != 0 {
                return false;
            }
            let (across, down) = ((into.width.max(0) as usize).min(size[0]), (into.height.max(0) as usize).min(size[1]));
            let (left, right) = ((dirty.left.max(0) as usize).min(across), (dirty.right.max(0) as usize).min(across));
            for y in dirty.top.max(0) as usize..(dirty.bottom.max(0) as usize).min(down) {
                let from = &self.pixels[y * size[0] + left..y * size[0] + right.max(left)];
                let to = into.bits.cast::<u32>().add(y * into.stride as usize + left);
                std::ptr::copy_nonoverlapping(from.as_ptr(), to, from.len());
            }
            system::ANativeWindow_unlockAndPost(window.0);
        }
        self.owed = None;
        true
    }

    /// The pixels as they were painted last.
    pub fn picture(&self) -> Option<egui::ColorImage> {
        let colours: Vec<Color32> = self.pixels.iter().map(|p| p.to_le_bytes()).map(|[r, g, b, _]| Color32::from_rgb(r, g, b)).collect();
        (!colours.is_empty()).then(|| egui::ColorImage::new(self.size, colours))
    }
}
