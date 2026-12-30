//! The window without a graphics card.
//!
//! eframe has a window painted by OpenGL, and none where there is no OpenGL: a
//! computer without the driver for its graphics, a virtual one, one looked at from
//! afar. Those are the computers this program is to run on as well, so there the
//! window is its own: the same program and the same egui, painted by the processor
//! (wavy_window's paint.rs) and put up as any picture is (screen.rs).
//!
//! Taken when OpenGL gave none, or one the processor works out (`pretended`): that one
//! paints all of the window for every change of it. `--window processor` asks for this
//! one, `--window opengl` for OpenGL's whoever paints it.

mod screen;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportCommand, ViewportId, ViewportInfo};
use egui_winit::winit::application::ApplicationHandler;
use egui_winit::winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use egui_winit::winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use egui_winit::winit::window::{Window, WindowId};
use egui_winit::ActionRequested;

use screen::Screen;
use wavy_window::{paint::Painter, WHICH};

/// What [`WHICH`] says to ask for this one.
const THIS: &str = "processor";

/// The widest and highest picture egui's letters may be on. (No power of two: the rows
/// of a letter would push each other out of the processor's nearest memory.)
const LETTERS: usize = 4000;

/// Out of sight, the program goes on no oftener than this.
const UNSEEN: Duration = Duration::from_millis(100);

/// How long the last pass took, in seconds.
static TOOK: AtomicU32 = AtomicU32::new(0);

/// How many seconds the last pass of this window took, where the window is this one.
pub fn cost() -> Option<f32> {
    let took = f32::from_bits(TOOK.load(Ordering::Relaxed));
    (took > 0.0).then_some(took)
}

/// Whether this run was told to have it, or not to.
pub fn asked() -> Option<bool> {
    told(std::env::args_os())
}

/// What `words` say of it last: [`instead`] adds its own to those there are.
fn told(words: impl Iterator<Item = std::ffi::OsString>) -> Option<bool> {
    let words: Vec<_> = words.collect();
    words.windows(2).rev().find(|w| w[0] == WHICH).map(|w| w[1] == THIS)
}

/// The name of the OpenGL a window was given, where that is the processor's work.
pub fn pretended(cc: &eframe::CreationContext<'_>) -> Option<String> {
    use eframe::glow::HasContext;
    // SAFETY: the window's own, current while the program is made.
    let name = unsafe { cc.gl.as_ref()?.get_parameter_string(eframe::glow::RENDERER) };
    wavy_gpu::pretended(&name).then_some(name)
}

/// The program begun again with a window of its own, after OpenGL gave none: windows can
/// be begun but once in the life of a program. `wait`: for as long as that one runs (a
/// run others wait for). Whether it could be begun, and ended well.
pub fn instead(wait: bool) -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    let mut again = std::process::Command::new(program);
    again.args(std::env::args_os().skip(1)).args([WHICH, THIS]);
    if wait { again.status().is_ok_and(|s| s.success()) } else { again.spawn().is_ok() }
}

/// The window paints again.
struct Again {
    /// Then, or as soon as it can.
    at: Option<Instant>,
    /// Asked for in this pass.
    pass: u64,
}

/// Runs the program `make` makes, in a window of its own, until it is closed.
pub fn run<F>(viewport: egui::ViewportBuilder, make: F) -> Result<(), String>
where
    F: FnOnce(&egui::Context, &Window) -> Box<dyn eframe::App>,
{
    let events = EventLoop::<Again>::with_user_event().build().map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    // As eframe sets it up.
    ctx.set_embed_viewports(false);
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(2).unwrap());
    let mut own = Own { viewport, make: Some(make), ctx, proxy: events.create_proxy(), open: None, next: None, failed: None };
    let ended = events.run_app(&mut own).map_err(|e| e.to_string());
    own.leave();
    own.failed.map_or(ended, Err)
}

struct Own<F> {
    viewport: egui::ViewportBuilder,
    make: Option<F>,
    ctx: egui::Context,
    proxy: EventLoopProxy<Again>,
    open: Option<Open>,
    /// When it is painted next.
    next: Option<Instant>,
    failed: Option<String>,
}

struct Open {
    window: Arc<Window>,
    input: egui_winit::State,
    info: ViewportInfo,
    actions: Vec<ActionRequested>,
    app: Box<dyn eframe::App>,
    frame: eframe::Frame,
    painter: Painter,
    screen: Screen,
    began: Instant,
    /// When it was painted last, and how long a refresh of its screen is.
    painted: Instant,
    refresh: Duration,
    /// Seen at all; asked to paint itself; to be put up whole.
    shown: bool,
    asked: bool,
    whole: bool,
}

impl<F: FnOnce(&egui::Context, &Window) -> Box<dyn eframe::App>> Own<F> {
    fn begin(&mut self, events: &ActiveEventLoop) -> Result<Open, String> {
        // Hidden until there is something to be seen. (Said here, as eframe does: one as big as
        // the screen is made so after its size is given. The other way round it keeps the size.)
        let viewport = crate::workspaces::on_the_screen(self.viewport.clone()).with_visible(false);
        let attributes = egui_winit::apply_monitor_to_window_attributes(egui_winit::create_winit_window_attributes(&self.ctx, viewport.clone()), &viewport, events);
        // Its picture on the taskbar as well.
        #[cfg(windows)]
        let attributes = {
            use egui_winit::winit::{platform::windows::WindowAttributesExtWindows, window::Icon};
            attributes.with_taskbar_icon(viewport.icon.as_ref().and_then(|i| Icon::from_rgba(i.rgba.clone(), i.width, i.height).ok()))
        };
        let window = Arc::new(events.create_window(attributes).map_err(|e| e.to_string())?);
        egui_winit::apply_viewport_builder_to_window(&self.ctx, &window, &viewport);
        let screen = Screen::new(&window)?;
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        let input = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &window, Some(window.scale_factor() as f32), window.theme(), Some(LETTERS));
        let proxy = self.proxy.clone();
        self.ctx.set_request_repaint_callback(move |ask| {
            let at = (!ask.delay.is_zero()).then(|| Instant::now().checked_add(ask.delay)).flatten();
            // (Never, or not for years: not at all.)
            if ask.delay.is_zero() || at.is_some() {
                let _ = proxy.send_event(Again { at, pass: ask.current_cumulative_pass_nr });
            }
        });
        // The system's own boxes over it.
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) {
                crate::boxes::over(handle.hwnd.get());
            }
        }
        let app = self.make.take().ok_or("the window was closed")?(&self.ctx, &window);
        let refresh = refresh(&window);
        let now = Instant::now();
        Ok(Open { window, input, info, actions: Vec::new(), app, frame: eframe::Frame::_new_kittest(), painter: Painter::default(), screen, began: now, painted: now, refresh, shown: false, asked: false, whole: true })
    }

    /// Painted at `at`, or sooner where that is asked for already.
    fn ask(&mut self, at: Instant) {
        self.next = Some(self.next.map_or(at, |next| next.min(at)));
    }

    /// As soon as it can: once in a refresh of the screen, and not twice.
    fn soon(&mut self) {
        let Some(open) = &self.open else { return };
        let at = match (open.shown, open.unseen()) {
            (false, _) => Instant::now(),
            (_, true) => open.painted + UNSEEN,
            _ => crate::pulse::refresh_after(open.painted).unwrap_or(open.painted + open.refresh),
        };
        self.ask(at);
    }

    /// What is due done, and the events waited for until the next is.
    fn see(&mut self, events: &ActiveEventLoop) {
        if self.next.is_some_and(|at| at <= Instant::now()) {
            self.next = None;
            match &mut self.open {
                // (Not told to paint itself then, and the program goes on all the same.)
                Some(open) if open.unseen() => self.paint(events),
                Some(open) => {
                    open.asked = true;
                    open.window.request_redraw();
                }
                None => {}
            }
        }
        events.set_control_flow(self.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn paint(&mut self, events: &ActiveEventLoop) {
        let Some(open) = &mut self.open else { return };
        match open.paint(&self.ctx, events) {
            Ok(true) => {}
            Ok(false) => {
                self.leave();
                events.exit();
            }
            Err(e) => {
                self.failed = Some(e);
                self.leave();
                events.exit();
            }
        }
    }

    /// The program told that it closes, once.
    fn leave(&mut self) {
        if let Some(mut open) = self.open.take() {
            open.window.set_visible(false);
            open.app.on_exit(None);
        }
    }
}

/// How long a refresh of the window's screen is.
fn refresh(window: &Window) -> Duration {
    let thousandths = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).filter(|hz| (20_000..=1_000_000).contains(hz));
    Duration::from_secs_f64(1000.0 / f64::from(thousandths.unwrap_or(60_000)))
}

impl Open {
    /// Not there to be seen: not shown yet, hidden, or minimized.
    fn unseen(&self) -> bool {
        !self.shown || self.window.is_visible() == Some(false) || self.window.is_minimized() == Some(true)
    }

    /// A pass of the program, and what came of it onto the screen. False once it is to
    /// close.
    fn paint(&mut self, ctx: &egui::Context, events: &ActiveEventLoop) -> Result<bool, String> {
        let begun = Instant::now();
        self.painted = begun;
        egui_winit::update_viewport_info(&mut self.info, ctx, &self.window, false);
        let mut raw = self.input.take_egui_input(&self.window);
        raw.time = Some(self.began.elapsed().as_secs_f64());
        raw.viewports = std::iter::once((ViewportId::ROOT, self.info.clone())).collect();
        self.app.raw_input_hook(ctx, &mut raw);
        let closing = raw.viewport().close_requested();
        let (app, frame) = (&mut self.app, &mut self.frame);
        // (Out of sight too: `App::logic`, all that eframe asks then, has nothing to add.)
        let out = ctx.run_ui(raw, |ui| app.ui(ui, frame));
        #[cfg(windows)]
        {
            self.whole |= crate::boxes::unpainted();
        }
        let egui::FullOutput { platform_output, textures_delta, shapes, pixels_per_point, viewport_output } = out;
        self.info.events.clear();
        self.input.handle_platform_output_with_event_loop(&self.window, events, platform_output);
        let ground = self.app.clear_color(&ctx.global_style().visuals).map(|v| (v * 255.0).round() as u8);
        let ground = egui::Color32::from_rgb(ground[0], ground[1], ground[2]);
        self.painter.take(textures_delta);
        let size = [self.window.inner_size().width as usize, self.window.inner_size().height as usize];
        // Nothing is painted that nobody sees, but for a picture asked for.
        let seen = !self.shown || self.info.visible() != Some(false) || self.actions.iter().any(ActionRequested::wants_paint);
        self.whole |= !seen;
        if size[0] > 0 && size[1] > 0 && seen {
            let shapes = ctx.tessellate(shapes, pixels_per_point);
            let (pixels, fresh) = self.screen.pixels(size).ok_or("no memory for the window's picture")?;
            if fresh {
                self.painter.forget();
            }
            let changed = self.painter.paint(pixels, size, pixels_per_point, &shapes, ground);
            let all = [[0, 0, size[0], size[1]]];
            self.screen.show(if std::mem::take(&mut self.whole) || fresh { &all } else { &changed });
            if !std::mem::replace(&mut self.shown, true) {
                self.window.set_visible(true);
                // (On Windows a hidden window takes none.)
                self.screen.show(&all);
            }
        }
        self.act(size);
        TOOK.store(begun.elapsed().as_secs_f32().max(1e-6).to_bits(), Ordering::Relaxed);
        let mut stay = false;
        for (id, output) in viewport_output {
            if id == ViewportId::ROOT {
                stay |= output.commands.contains(&ViewportCommand::CancelClose);
                egui_winit::process_viewport_commands(ctx, &mut self.info, output.commands, &self.window, &mut self.actions);
            }
        }
        Ok(!closing || stay)
    }

    /// What was asked for besides: a picture of the window, something cut or pasted.
    fn act(&mut self, size: [usize; 2]) {
        let mut pictures = Vec::new();
        for action in self.actions.drain(..) {
            match action {
                ActionRequested::Screenshot(ask) => pictures.push(ask),
                ActionRequested::Cut => self.input.egui_input_mut().events.push(egui::Event::Cut),
                ActionRequested::Copy => self.input.egui_input_mut().events.push(egui::Event::Copy),
                ActionRequested::Paste => {
                    let text = self.input.clipboard_text().map(|t| t.replace("\r\n", "\n")).filter(|t| !t.is_empty());
                    self.input.egui_input_mut().events.extend(text.map(egui::Event::Paste));
                }
                ActionRequested::PaintWhileHidden => {}
            }
        }
        if pictures.is_empty() || size.contains(&0) {
            return;
        }
        if let Some((pixels, _)) = self.screen.pixels(size) {
            let colours = pixels.iter().map(|p| egui::Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, *p as u8)).collect();
            let picture = Arc::new(egui::ColorImage::new(size, colours));
            pictures.into_iter().for_each(|ask| ask.complete(picture.clone()));
        }
    }
}

impl<F: FnOnce(&egui::Context, &Window) -> Box<dyn eframe::App>> ApplicationHandler<Again> for Own<F> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_none() && self.make.is_some() {
            match self.begin(events) {
                Ok(open) => {
                    self.open = Some(open);
                    self.ask(Instant::now());
                }
                Err(e) => {
                    self.failed = Some(e);
                    events.exit();
                }
            }
        }
        self.see(events);
    }

    fn new_events(&mut self, events: &ActiveEventLoop, _: StartCause) {
        self.see(events);
    }

    fn user_event(&mut self, events: &ActiveEventLoop, again: Again) {
        // (Asked for in a pass that another has followed: done.)
        if self.ctx.cumulative_pass_nr() <= again.pass + 1 {
            match again.at {
                Some(at) => {
                    let unseen = self.open.as_ref().filter(|o| o.shown && o.unseen()).map(|o| o.painted + UNSEEN);
                    self.ask(unseen.map_or(at, |first| at.max(first)));
                }
                None => self.soon(),
            }
        }
        self.see(events);
    }

    fn device_event(&mut self, events: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (DeviceEvent::MouseMotion { delta }, Some(open)) = (event, &mut self.open) {
            if open.input.on_mouse_motion(delta) {
                self.soon();
                self.see(events);
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(open) = &mut self.open else { return };
        match &event {
            WindowEvent::RedrawRequested => {
                // (Not asked for by us: the system wants all of it.)
                if !std::mem::take(&mut open.asked) {
                    open.whole = true;
                }
                self.paint(events);
                return self.see(events);
            }
            WindowEvent::Resized(size) => {
                open.refresh = refresh(&open.window);
                open.whole = true;
                let _ = open.input.on_window_event(&open.window, &event);
                // At once: else what the window had is seen stretched for a while.
                if size.width > 0 && size.height > 0 && open.shown {
                    self.paint(events);
                }
                return self.see(events);
            }
            WindowEvent::Moved(_) => open.refresh = refresh(&open.window),
            WindowEvent::Occluded(hidden) => {
                open.info.occluded = Some(*hidden);
                open.whole = true;
            }
            WindowEvent::CloseRequested => {
                open.info.events.push(egui::ViewportEvent::Close);
                self.soon();
                return self.see(events);
            }
            _ => {}
        }
        if open.input.on_window_event(&open.window, &event).repaint {
            self.soon();
        }
        self.see(events);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        // (On a Mac the program may end here.)
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_asked_for_last_is_the_one() {
        let told = |line: &str| super::told(line.split(' ').map(Into::into));
        assert_eq!(told("wavy-flo a.wavyflo"), None);
        assert_eq!(told("wavy-flo --window"), None);
        assert_eq!(told("wavy-flo --window opengl a.wavyflo"), Some(false));
        // Begun again by itself: never a third time.
        assert_eq!(told("wavy-flo --window opengl a.wavyflo --window processor"), Some(true));
    }
}
