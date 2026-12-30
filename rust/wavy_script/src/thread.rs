//! A script on a thread of its own, with the bridge on the editor's: the
//! editor keeps drawing while a script runs, waits on a dialog or renders a
//! movie. The script's engine lives on its thread for as long as the script
//! does (a palette left open, a timer, a menu item keep it); every call it
//! makes of the bridge goes to the editor, which answers it between frames
//! (Script::service), and what the person does with the script's windows goes
//! back to it (dispatch, close_request), as do its timers and events.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::bridge::Bridge;
use crate::host::Host;
use crate::session::{Incoming, Link, Runner};
use crate::value::V;

/// What the editor sends a script.
pub enum ToScript {
    /// The answer to the call it is waiting on.
    Reply(Result<V, String>),
    Event(Incoming),
}

/// What a script sends the editor.
pub enum FromScript {
    /// A call of the bridge, waiting for its Reply.
    Call(String, Vec<V>),
    /// A run (or a panel's script) ended: Err says where it failed.
    Finished(Result<(), String>),
    /// An event handled; nothing more is coming until the next one.
    Idle,
}

/// What a script is started with.
pub enum Start {
    File(String),
    Text { code: String, file_name: String },
    /// A docked panel's script, with `this` its Panel (title the panel's).
    Panel { file: String, title: String },
    /// The Script Console's engine, kept for the whole session.
    Console,
}

/// The script's end of the line.
struct Remote {
    to_editor: Sender<FromScript>,
    from_editor: Receiver<ToScript>,
    waiting: VecDeque<Incoming>,
    ended: bool,
}

impl Remote {
    fn next_event(&mut self) -> Option<Incoming> {
        if self.ended {
            return Some(Incoming::End);
        }
        if let Some(e) = self.waiting.pop_front() {
            if matches!(e, Incoming::End) {
                self.ended = true;
            }
            return Some(e);
        }
        loop {
            match self.from_editor.recv() {
                Ok(ToScript::Event(e)) => {
                    if matches!(e, Incoming::End) {
                        self.ended = true;
                    }
                    return Some(e);
                }
                Ok(ToScript::Reply(_)) => continue,
                Err(_) => {
                    self.ended = true;
                    return Some(Incoming::End);
                }
            }
        }
    }
}

impl Link for Remote {
    fn call(&mut self, name: &str, args: &[V]) -> Result<V, String> {
        if self.to_editor.send(FromScript::Call(name.to_string(), args.to_vec())).is_err() {
            return Err("Wavy-Flo is closing".into());
        }
        loop {
            match self.from_editor.recv() {
                Ok(ToScript::Reply(r)) => return r,
                // Something the person did meanwhile: heard once this call is done.
                Ok(ToScript::Event(e)) => self.waiting.push_back(e),
                Err(_) => return Err("Wavy-Flo is closing".into()),
            }
        }
    }

    fn wait(&mut self) -> Option<Incoming> {
        self.next_event()
    }

    fn attended(&self) -> bool {
        true
    }
}

fn script_main(start: Start, to_editor: Sender<FromScript>, from_editor: Receiver<ToScript>) {
    let remote = Rc::new(RefCell::new(Remote { to_editor: to_editor.clone(), from_editor, waiting: VecDeque::new(), ended: false }));
    let mut runner = Runner::new(remote.clone());
    let result = match start {
        Start::File(path) => runner.run_file(&path),
        Start::Text { code, file_name } => runner.run_text(&code, &file_name),
        Start::Panel { file, title } => runner.run_panel(&file, &title),
        Start::Console => {
            runner.console_setup();
            Ok(())
        }
    };
    let _ = to_editor.send(FromScript::Finished(result));
    loop {
        let next = remote.borrow_mut().next_event();
        match next {
            None | Some(Incoming::End) => break,
            Some(e) => runner.handle(e),
        }
        if to_editor.send(FromScript::Idle).is_err() {
            break;
        }
    }
    runner.end();
}

/// The editor's hold on a script running on its own thread.
pub struct Script {
    /// What the editor calls it: its file's name.
    pub name: String,
    pub bridge: Bridge,
    to_script: Sender<ToScript>,
    from_script: Receiver<FromScript>,
    thread: Option<JoinHandle<()>>,
    /// Sent something it has not finished with.
    busy: bool,
    /// How its run went, once it has ended.
    pub finished: Option<Result<(), String>>,
    /// The thread is gone.
    pub gone: bool,
}

impl Script {
    pub fn start(name: &str, start: Start) -> Script {
        let (to_script, from_editor) = channel();
        let (to_editor, from_script) = channel();
        let thread = std::thread::Builder::new()
            .name(format!("script {name}"))
            .stack_size(16 << 20)
            .spawn(move || script_main(start, to_editor, from_editor))
            .ok();
        let gone = thread.is_none();
        Script { name: name.to_string(), bridge: Bridge::new(), to_script, from_script, thread, busy: true, finished: None, gone }
    }

    fn send(&mut self, e: Incoming) {
        if self.to_script.send(ToScript::Event(e)).is_ok() {
            self.busy = true;
        }
    }

    /// The script's calls answered, for up to `budget` (sooner when it has
    /// nothing more to ask). True when it asked anything.
    pub fn service(&mut self, host: &mut dyn Host, budget: Duration) -> bool {
        if self.gone {
            return false;
        }
        let deadline = Instant::now() + budget;
        let mut any = false;
        loop {
            let message = if self.busy {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.from_script.recv_timeout(left.min(Duration::from_millis(2))) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => {
                        self.gone = true;
                        None
                    }
                }
            } else {
                self.from_script.try_recv().ok()
            };
            let Some(message) = message else {
                if !self.busy || self.gone || Instant::now() >= deadline {
                    break;
                }
                continue;
            };
            any = true;
            match message {
                FromScript::Call(name, args) => {
                    let answer = self.bridge.call(host, &name, &args);
                    let _ = self.to_script.send(ToScript::Reply(answer));
                }
                FromScript::Finished(result) => {
                    self.finished = Some(result);
                    self.busy = false;
                }
                FromScript::Idle => self.busy = false,
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        any
    }

    /// Its timers that are due, and what changed in the editor that it
    /// listens for, sent to it (a few times a second).
    pub fn tick(&mut self, host: &mut dyn Host) {
        if self.busy || self.gone {
            return;
        }
        for id in self.bridge.due_timers() {
            let repeats = self.bridge.timer_repeats(id);
            self.send(Incoming::Timer(id));
            if !repeats {
                let _ = self.bridge.call(host, "cancelTimer", &[V::Int(id)]);
            }
        }
        for (event, data) in self.bridge.poll(host) {
            self.send(Incoming::Notify(event, data));
        }
    }

    /// A control's event (a click, a change), with what it carries.
    pub fn dispatch(&mut self, id: i32, event: &str, argument: V) {
        self.send(Incoming::Dispatch { id, event: event.to_string(), argument });
    }

    /// An event of the editor's it may listen for ("save", "open", "new").
    pub fn notify(&mut self, event: &str, data: V) {
        if self.bridge.listens(event) {
            self.send(Incoming::Notify(event.to_string(), data));
        }
    }

    /// The Script Console: code typed in and entered (its result comes to
    /// the bridge's console), or the names that could finish what is typed.
    pub fn console(&mut self, code: &str) {
        self.send(Incoming::Console(code.to_string()));
    }

    pub fn complete(&mut self, text: &str) {
        self.bridge.completions = None;
        self.send(Incoming::Complete(text.to_string()));
    }

    /// One of its menu items clicked.
    pub fn command(&mut self, id: i32) {
        self.send(Incoming::Command(id));
    }

    /// A window of its closed by the person (the close box): the script is
    /// asked first (onClose may say no).
    pub fn close_request(&mut self, id: i32) {
        self.send(Incoming::CloseRequest(id));
    }

    /// Whether it is running something now.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Whether it should be kept: running, or a window, timer, menu item or
    /// listener of its still there.
    pub fn alive(&self) -> bool {
        !self.gone && (self.busy || self.bridge.alive())
    }

    /// Ended: its timers, menu items and windows go, and its thread with them.
    pub fn end(&mut self, host: &mut dyn Host) {
        self.bridge.end_all(host);
        let _ = self.to_script.send(ToScript::Event(Incoming::End));
        // Whatever it still asks is answered until it has gone.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match self.from_script.recv_timeout(Duration::from_millis(20)) {
                Ok(FromScript::Call(name, args)) => {
                    let answer = self.bridge.call(host, &name, &args);
                    let _ = self.to_script.send(ToScript::Reply(answer));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if let Some(t) = self.thread.take() {
            if t.is_finished() {
                let _ = t.join();
            }
        }
        self.gone = true;
    }
}
