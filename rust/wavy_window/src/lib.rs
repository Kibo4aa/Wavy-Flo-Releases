//! Wavy-Flo's own window.
//!
//! [`paint`]: the window's picture laid by the processor, on every system (wavy_app's
//! `ownwindow` puts it up where a computer has no graphics card's driver).
//!
//! On an iPad and an iPhone all of the window is here (`ios`): the view that is touched,
//! the screen's refreshes, the keyboard, the system's dialogs, files opened and handed on.
//! On Android the same (`android`), with what that system has for it. What the program
//! takes from eframe and rfd on a computer it finds here by the same names ([`App`],
//! [`Frame`], [`FileDialog`], ...), so that it is written once: wavy_app has this crate as
//! `eframe` and as `rfd` there.

pub mod paint;

/// What asks on the command line for a window painted by the graphics card (`--window
/// opengl`) or by the processor (`--window processor`), where there are both.
pub const WHICH: &str = "--window";

/// By this name a pass leaves word in egui's memory of what is typed ([`Writing`]), for the keys
/// of a keyboard on the screen.
pub const TYPED: &str = "what is typed";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Writing {
    /// Several lines: Enter begins a new one, and shows it on its key.
    Lines,
    /// A number, or how one is reckoned: digits, and what stands between them.
    Number,
}

#[cfg(any(target_os = "ios", target_os = "android", test))]
#[cfg_attr(not(any(target_os = "ios", target_os = "android")), allow(dead_code))]
mod frame;
#[cfg(any(target_os = "ios", target_os = "android", test))]
#[cfg_attr(not(any(target_os = "ios", target_os = "android")), allow(dead_code))]
mod fingers;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "android")]
mod android;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub use egui;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub use frame::{glow, App, CreationContext, Frame, IntegrationInfo, Result};
#[cfg(target_os = "ios")]
use ios as system;
#[cfg(target_os = "android")]
use android as system;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub use system::{
    ask::{line, share, FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel},
    awake, board, cost, documents, immersed, opened, refresh, run, when_hidden,
};
#[cfg(any(target_os = "ios", target_os = "android"))]
pub use fingers::{aside, held, holds, ASIDE};
#[cfg(target_os = "android")]
pub use android::{begin, end, exchange, japanese, leave, opens, shipped, words};
