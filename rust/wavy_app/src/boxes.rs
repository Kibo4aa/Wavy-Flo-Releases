//! Boxes of the system's own over the window, on Windows: a question, a file asked for.
//!
//! Opened in the middle of a pass, a box has a loop of its own until it is answered, and
//! in it the window goes on being told to paint itself. winit, which cannot then, asks to
//! be told again, every time: a processor kept busy for as long as the box is open. And
//! Windows shows a box once nothing else is left to do: one that opens while the window
//! has something to paint (just up from the taskbar, say) was never seen, and the program
//! waited for an answer to it. So in the middle of a pass the window paints nothing, and
//! all of it afterwards.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, SetWindowLongPtrW, GWLP_WNDPROC, WM_PAINT, WNDPROC};

/// What the window answered with until [`over`]: winit's.
static BEFORE: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static IN_A_PASS: Cell<bool> = const { Cell::new(false) };
    static UNPAINTED: Cell<bool> = const { Cell::new(false) };
}

/// The program's window, asked for once, on its own thread: boxes open over it.
pub fn over(window: isize) {
    wavy_script::dialogs::set_owner(window);
    // SAFETY: a window of this thread; what it answered with is there for as long as it is.
    let before = unsafe { SetWindowLongPtrW(HWND(window as *mut _), GWLP_WNDPROC, answer as *const () as isize) };
    if before != answer as *const () as isize {
        BEFORE.store(before, Ordering::Relaxed);
    }
}

unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: as Windows gave them, to what was there before, an address kept as a number.
    unsafe {
        if message == WM_PAINT && IN_A_PASS.get() {
            let _ = ValidateRect(Some(window), None);
            UNPAINTED.set(true);
            return LRESULT(0);
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(BEFORE.load(Ordering::Relaxed)), window, message, w, l)
    }
}

/// For as long as it is kept, the program is in the middle of a pass.
pub struct Pass;

impl Pass {
    pub fn begins() -> Pass {
        IN_A_PASS.set(true);
        Pass
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        IN_A_PASS.set(false);
    }
}

/// Whether the window was to paint itself during the last pass, and has not.
pub fn unpainted() -> bool {
    UNPAINTED.take()
}
