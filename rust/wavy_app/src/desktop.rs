//! The window on a computer: eframe's, painted by the graphics card with OpenGL, or where
//! there is none the program's own, painted by the processor (ownwindow). (On an iPad:
//! wavy_window.)

use eframe::egui;

use crate::app::WavyApp;
use crate::{ownwindow, workspaces};

/// What is said where the window cannot be drawn: nearly always for want of the
/// graphics card's driver, without which Windows has only an old OpenGL of its
/// own.
fn no_window(why: &eframe::Error) -> String {
    let why = match why {
        // (Its own words are mostly what was asked for.)
        eframe::Error::NoGlutinConfigs(_, why) => format!("no OpenGL to draw with was found ({why})"),
        why => why.to_string(),
    };
    format!(
        "Wavy-Flo could not draw its window on this computer. Most often that means the driver of the graphics card is missing or out of date.\n\n\
         Install or update the driver, from the website of NVIDIA, AMD, Intel or the maker of the computer. Then restart the computer and open Wavy-Flo again.\n\n\
         What went wrong: {}",
        why.trim()
    )
}

/// The program `made` makes in a window of `size` points, until it is closed.
/// `photographed`: only a picture of it is wanted; `watched`: there is somebody to tell of
/// what went wrong.
pub fn open(size: [f32; 2], maximized: bool, photographed: bool, watched: bool, made: impl FnOnce(&eframe::CreationContext<'_>) -> WavyApp + 'static) -> eframe::Result<()> {
    // (With `--touch` as small as a phone, to see it as that has it.)
    let least = if crate::touch::folder().is_some() { [320.0, 320.0] } else { [960.0, 600.0] };
    let mut viewport = egui::ViewportBuilder::default().with_title("Wavy-Flo").with_inner_size(size).with_min_inner_size(least).with_maximized(maximized);
    // The logo, on the window and in the taskbar (main.cpp's setWindowIcon). A Mac application
    // has its own in the Dock, in the shape of the others there: with none named it stays.
    let icon = match wavy_core::place::sealed() {
        true => Ok(Default::default()),
        false => eframe::icon_data::from_png_bytes(include_bytes!("../../../resources/wavy-flo.png")),
    };
    if let Ok(icon) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    // A picture of the window is taken out of sight, not over the person's work.
    if photographed {
        viewport = viewport.with_position([-20000.0, -20000.0]).with_active(false).with_taskbar(false);
    }
    if ownwindow::asked() == Some(true) {
        let ended = ownwindow::run(viewport, move |ctx, _| Box::new(made(&eframe::CreationContext::_new_kittest(ctx.clone()))));
        return ended.map_err(|why| {
            if watched {
                rfd::MessageDialog::new().set_title("Wavy-Flo cannot show its window").set_description(&why).set_level(rfd::MessageLevel::Error).show();
            }
            eframe::Error::AppCreation(why.into())
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        window_builder: Some(Box::new(workspaces::on_the_screen)),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // Whether there ever was a window: what is lost with one is not to be begun again over.
    let there = std::rc::Rc::new(std::cell::Cell::new(false));
    let opened = there.clone();
    let made = move |cc: &eframe::CreationContext<'_>| -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(name) = ownwindow::pretended(cc).filter(|_| ownwindow::asked().is_none()) {
            return Err(format!("{name} is no graphics card").into());
        }
        opened.set(true);
        Ok(Box::new(made(cc)))
    };
    let ended = eframe::run_native("Wavy-Flo", options, Box::new(made));
    match ended {
        // No OpenGL to paint a window with, or none worth it: one the processor paints
        // (but where OpenGL's was asked for, that is said).
        Err(why) => {
            if ownwindow::asked().is_none() && !there.get() {
                log::warn!("{why}: the window is painted by the processor");
                if ownwindow::instead(!watched) {
                    return Ok(());
                }
            }
            if watched {
                rfd::MessageDialog::new().set_title("Wavy-Flo cannot show its window").set_description(no_window(&why)).set_level(rfd::MessageLevel::Error).show();
            }
            Err(why)
        }
        ended => ended,
    }
}

#[cfg(test)]
mod tests {
    /// Windows without the graphics card's driver: what to do about it, and what
    /// the window's own drawing said.
    #[test]
    fn a_window_that_cannot_be_drawn_says_what_to_do() {
        let refused = eframe::egui_glow::PainterError::from("egui_glow requires opengl 2.0+. ".to_string());
        let said = super::no_window(&eframe::Error::OpenGL(refused));
        assert!(said.contains("Install or update the driver"), "{said}");
        assert!(said.ends_with("egui_glow requires opengl 2.0+."), "{said}");
    }
}
