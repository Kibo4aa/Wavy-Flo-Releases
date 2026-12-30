//! The plug-in host process (ofx_worker.cpp). OpenFX plug-ins are other
//! people's native code; in Wavy-Flo's own process one that ends the
//! process, corrupts memory or never returns takes the editor -- and the
//! person's work -- with it. So they run in a process of their own: this
//! same program started with `--ofx-worker`. Wavy-Flo talks to it over a
//! named pipe only it may connect to, one connection per thread that
//! renders; pictures go through shared memory. When the worker stops or a
//! render does not come back in time, the plug-in that did it is switched
//! off, the person is told, and the worker is started again with everything
//! it had loaded.
//!
//! Both ends are here: Wavy-Flo's (the public functions' work, each in this
//! process or in the worker) and the worker's own (`worker_main`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{c_int, c_uint, c_void};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SetUnhandledExceptionFilter, EXCEPTION_EXECUTE_HANDLER, EXCEPTION_POINTERS, SEM_FAILCRITICALERRORS,
    SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING, WER_FAULT_REPORTING_NO_UI};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateProcessW, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, OpenProcess, ResetEvent, TerminateProcess,
    WaitForSingleObject, CREATE_NO_WINDOW, INFINITE, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE, STARTUPINFOW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, ASFW_ANY, SW_RESTORE,
};

use crate::local;
use crate::pixels::{Depth, Picture, Raster};
use crate::props;
use crate::wire::{read_entry, write_entry, Reader, Writer};
use crate::{lock, EffectEntry, OtherTimes, PluginHandle, Rect, RenderOptions, WORKER_FLAG};

// What goes down the pipe. Ask: the worker, in the middle of a render, asks
// for the layer at another time -- its picture (ASK_PICTURE) or the effect's
// controls (ASK_VALUES) -- or, answering a button, says how far it has gone
// (ASK_PROGRESS); ANSWER is Wavy-Flo's, on the same connection. Reach: how
// far an effect draws beyond the layer. Press: a button of it pressed.
const LOAD: u32 = 1;
const RENDER: u32 = 2;
const DROP: u32 = 3;
const COUNT: u32 = 4;
const UNLOAD: u32 = 5;
const REACH: u32 = 6;
const PRESS: u32 = 7;
const REPLY: u32 = 100;
const PROGRESS: u32 = 101;
const ASK: u32 = 102;
const ANSWER: u32 = 103;
const ASK_PICTURE: i32 = 0;
const ASK_VALUES: i32 = 1;
const ASK_PROGRESS: i32 = 2;
const LARGEST_MESSAGE: u32 = 1 << 28;

fn message(kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(8 + payload.len());
    m.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    m.extend_from_slice(&kind.to_le_bytes());
    m.extend_from_slice(payload);
    m
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn handle(raw: usize) -> HANDLE {
    HANDLE(raw as *mut c_void)
}

static WANTED: AtomicBool = AtomicBool::new(false);
static RENDER_TIMEOUT: AtomicI32 = AtomicI32::new(30000);
static LOAD_TIMEOUT: AtomicI32 = AtomicI32::new(60000);
static PROGRAM: Mutex<Option<PathBuf>> = Mutex::new(None);

pub(crate) fn use_worker(on: bool, program: Option<&Path>) {
    if let Some(program) = program {
        *lock(&PROGRAM) = Some(program.to_path_buf());
    }
    WANTED.store(on, Ordering::Release);
}

pub(crate) fn worker_in_use() -> bool {
    WANTED.load(Ordering::Acquire)
}

pub(crate) fn set_worker_timeouts(render_ms: u32, load_ms: u32) {
    RENDER_TIMEOUT.store(render_ms.clamp(100, i32::MAX as u32) as i32, Ordering::Release);
    LOAD_TIMEOUT.store(load_ms.clamp(100, i32::MAX as u32) as i32, Ordering::Release);
}

// --- Pipes ---------------------------------------------------------------------------
// Wavy-Flo's end: every read and write may give up after a time, so a worker
// that hangs is found out.

#[derive(Default)]
struct Pipe {
    handle: usize,
    event: usize,
}

impl Pipe {
    fn is_open(&self) -> bool {
        self.handle != 0
    }
    fn close(&mut self) {
        if self.handle != 0 {
            // SAFETY: a handle this pipe opened.
            unsafe {
                let _ = CancelIoEx(handle(self.handle), None);
                let _ = CloseHandle(handle(self.handle));
            }
        }
        self.handle = 0;
    }
    /// `left` bytes at `at` written or read; false when the other end is
    /// gone, or -- `timed_out` -- did not keep up.
    fn transfer(&mut self, writing: bool, mut at: *mut u8, mut left: usize, timeout_ms: i32, timed_out: &mut bool) -> bool {
        if self.handle == 0 {
            return false;
        }
        if self.event == 0 {
            // SAFETY: a new unnamed event.
            match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
                Ok(event) => self.event = event.0 as usize,
                Err(_) => return false,
            }
        }
        let (h, event) = (handle(self.handle), handle(self.event));
        while left > 0 {
            let chunk = left.min(1 << 30);
            let mut o = OVERLAPPED { hEvent: event, ..Default::default() };
            let overlapped = &mut o as *mut OVERLAPPED;
            let mut done = 0u32;
            // SAFETY: the buffer is there until the transfer is over: it is
            // waited for, or cancelled and waited for, before returning.
            unsafe {
                let _ = ResetEvent(event);
                let started = if writing {
                    WriteFile(h, Some(std::slice::from_raw_parts(at, chunk)), None, Some(overlapped))
                } else {
                    ReadFile(h, Some(std::slice::from_raw_parts_mut(at, chunk)), None, Some(overlapped))
                };
                if let Err(e) = started {
                    if e.code() != ERROR_IO_PENDING.to_hresult() {
                        return false;
                    }
                }
                let wait = if timeout_ms < 0 { INFINITE } else { timeout_ms as u32 };
                if WaitForSingleObject(event, wait) != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(h, Some(overlapped as *const OVERLAPPED));
                    let _ = GetOverlappedResult(h, overlapped, &mut done, true);
                    *timed_out = true;
                    return false;
                }
                if GetOverlappedResult(h, overlapped, &mut done, false).is_err() || done == 0 {
                    return false;
                }
                at = at.add(done as usize);
            }
            left -= done as usize;
        }
        true
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.close();
        if self.event != 0 {
            // SAFETY: the event this pipe made.
            unsafe {
                let _ = CloseHandle(handle(self.event));
            }
        }
    }
}

// --- Shared memory for pictures -----------------------------------------------------

struct Shared {
    map: usize,
    view: *mut u8,
    size: usize,
    name: String,
}

impl Default for Shared {
    fn default() -> Shared {
        Shared { map: 0, view: std::ptr::null_mut(), size: 0, name: String::new() }
    }
}

static SHARED_SERIAL: AtomicU32 = AtomicU32::new(0);

impl Shared {
    fn release(&mut self) {
        // SAFETY: the view and the mapping this made.
        unsafe {
            if !self.view.is_null() {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as *mut c_void });
            }
            if self.map != 0 {
                let _ = CloseHandle(handle(self.map));
            }
        }
        self.view = std::ptr::null_mut();
        self.map = 0;
        self.size = 0;
    }
    /// At least `need` bytes, made anew (in steps of 8 MB) when there are
    /// fewer.
    fn ensure(&mut self, need: usize) -> bool {
        if !self.view.is_null() && self.size >= need {
            return true;
        }
        self.release();
        const STEP: usize = 8 << 20;
        let rounded = need.max(1).div_ceil(STEP) * STEP;
        // SAFETY: plain calls.
        let pid = unsafe { GetCurrentProcessId() };
        self.name = format!("Local\\WavyFloOfxPicture-{pid}-{}", SHARED_SERIAL.fetch_add(1, Ordering::Relaxed));
        let name = wide(&self.name);
        // SAFETY: a named mapping backed by the paging file.
        unsafe {
            let Ok(map) = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                (rounded as u64 >> 32) as u32,
                (rounded as u64 & 0xffff_ffff) as u32,
                PCWSTR(name.as_ptr()),
            ) else {
                return false;
            };
            self.map = map.0 as usize;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, rounded);
            if view.Value.is_null() {
                self.release();
                return false;
            }
            self.view = view.Value as *mut u8;
        }
        self.size = rounded;
        true
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.release();
    }
}

// --- Wavy-Flo's side -------------------------------------------------------------------

#[derive(Default)]
struct Channel {
    pipe: Pipe,
    shared: Shared,
    /// A picture at another time, asked for in the middle of a render.
    other: Shared,
    generation: u64,
}

/// The running worker, and all that is needed to start it again.
struct Life {
    process: usize,
    pipe: String,
    generation: u64,
    note_map: usize,
    /// The worker's last words: the plug-in it was in, and what happened.
    note: *mut u8,
    /// Loading and stopping, under this lock.
    control: Channel,
    failed_starts: i32,
    given_up: bool,
    stopped: bool,
    folders: Vec<String>,
    skipped: Vec<String>,
    refusals: Option<PathBuf>,
    ask_again: bool,
    /// By key, for the life of the program.
    handles: HashMap<String, Arc<PluginHandle>>,
    /// By the running worker's numbers.
    numbered: Vec<Option<Arc<PluginHandle>>>,
    gaps: Vec<String>,
    log: Vec<String>,
}

// SAFETY: the note's memory is the mapping's, used under the lock.
unsafe impl Send for Life {}

static LIFE: LazyLock<Mutex<Life>> = LazyLock::new(|| {
    Mutex::new(Life {
        process: 0,
        pipe: String::new(),
        generation: 0,
        note_map: 0,
        note: std::ptr::null_mut(),
        control: Channel::default(),
        failed_starts: 0,
        given_up: false,
        stopped: false,
        folders: Vec::new(),
        skipped: Vec::new(),
        refusals: None,
        ask_again: false,
        handles: HashMap::new(),
        numbered: Vec::new(),
        gaps: Vec::new(),
        log: Vec::new(),
    })
});

/// The running worker's process id, read without the lock
/// (raise_plugin_window).
static PID: AtomicU32 = AtomicU32::new(0);

/// The plug-ins rendering in the worker now, and how many times each.
static FLIGHT: LazyLock<Mutex<HashMap<usize, (Arc<PluginHandle>, i32)>>> = LazyLock::new(Default::default);

struct InFlight(Arc<PluginHandle>);

impl InFlight {
    fn new(h: &Arc<PluginHandle>) -> InFlight {
        lock(&FLIGHT).entry(Arc::as_ptr(h) as usize).or_insert_with(|| (h.clone(), 0)).1 += 1;
        InFlight(h.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut flight = lock(&FLIGHT);
        let key = Arc::as_ptr(&self.0) as usize;
        if let Some(entry) = flight.get_mut(&key) {
            entry.1 -= 1;
            if entry.1 <= 0 {
                flight.remove(&key);
            }
        }
    }
}

thread_local! {
    // One connection per thread that renders, and one more for each render
    // asked for while this thread's channel waits on one already: making the
    // picture at another time can draw an earlier plug-in on the same layer.
    static CHANNELS: RefCell<Vec<Box<Channel>>> = const { RefCell::new(Vec::new()) };
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// This thread's channel at the depth it is at, for as long as it is held.
struct Deeper {
    channel: *mut Channel,
}

impl Deeper {
    fn new() -> Deeper {
        let depth = DEPTH.with(|d| {
            let at = d.get();
            d.set(at + 1);
            at
        });
        let channel = CHANNELS.with(|c| {
            let mut channels = c.borrow_mut();
            while channels.len() <= depth {
                channels.push(Box::default());
            }
            &mut *channels[depth] as *mut Channel
        });
        Deeper { channel }
    }
    fn channel(&mut self) -> &mut Channel {
        // SAFETY: each depth has a channel of its own, in a box that stays
        // until the thread ends; only this holder uses it.
        unsafe { &mut *self.channel }
    }
}

impl Drop for Deeper {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn alive(life: &Life) -> bool {
    // SAFETY: the process handle this host holds.
    life.process != 0 && unsafe { WaitForSingleObject(handle(life.process), 0) } == WAIT_TIMEOUT
}

fn forget_process(life: &mut Life) {
    if life.process != 0 {
        // SAFETY: the process handle this host holds.
        unsafe {
            let _ = CloseHandle(handle(life.process));
        }
    }
    life.process = 0;
    PID.store(0, Ordering::Release);
    life.control.pipe.close();
    for h in life.handles.values() {
        h.remote.store(-1, Ordering::Release);
    }
    life.numbered.clear();
}

fn terminate(process: usize, code: u32) {
    if process != 0 {
        // SAFETY: the process handle this host holds.
        unsafe {
            let _ = TerminateProcess(handle(process), code);
        }
    }
}

fn wait_for(process: usize, ms: u32) -> bool {
    // SAFETY: the process handle this host holds.
    process != 0 && unsafe { WaitForSingleObject(handle(process), ms) } == WAIT_OBJECT_0
}

/// The worker's last words, when it had time for them.
fn last_words(life: &Life) -> (i32, String) {
    if life.note.is_null() {
        return (-1, String::new());
    }
    // SAFETY: the 1024 bytes of the note's mapping.
    unsafe {
        let index = (life.note as *const i32).read_unaligned();
        let text = std::slice::from_raw_parts(life.note.add(4), 1000);
        let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        (index, String::from_utf8_lossy(&text[..end]).into_owned())
    }
}

fn random_tag() -> u32 {
    std::collections::hash_map::RandomState::new().build_hasher().finish() as u32
}

/// A worker started (startLocked).
fn start(life: &mut Life) -> Result<(), String> {
    if life.stopped || life.given_up {
        return Err("the plug-in host is not running".into());
    }
    if life.process != 0 {
        terminate(life.process, 9);
        wait_for(life.process, 3000);
    }
    forget_process(life);
    let generation = life.generation + 1;
    // SAFETY: plain calls.
    let pid = unsafe { GetCurrentProcessId() };
    let tag = format!("{pid}-{generation}-{:08x}", random_tag());
    life.pipe = format!("\\\\.\\pipe\\WavyFloOfx-{tag}");
    let note_name = format!("Local\\WavyFloOfxNote-{tag}");
    // SAFETY: the old note's view and mapping, then a new one of 1024 bytes.
    unsafe {
        if !life.note.is_null() {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: life.note as *mut c_void });
        }
        if life.note_map != 0 {
            let _ = CloseHandle(handle(life.note_map));
        }
        life.note = std::ptr::null_mut();
        life.note_map = 0;
        let name = wide(&note_name);
        if let Ok(map) = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 1024, PCWSTR(name.as_ptr())) {
            life.note_map = map.0 as usize;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 1024);
            life.note = view.Value as *mut u8;
        }
        if !life.note.is_null() {
            std::ptr::write_bytes(life.note, 0, 1024);
            (life.note as *mut i32).write_unaligned(-1);
        }
    }
    let program = match lock(&PROGRAM).clone() {
        Some(p) => p,
        None => std::env::current_exe().unwrap_or_default(),
    };
    let command = format!("\"{}\" {WORKER_FLAG} {} {pid} {note_name}", program.display(), life.pipe);
    let mut command = wide(&command);
    let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: a writable command line and structs of the right size.
    let started = unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &startup,
            &mut info,
        )
    };
    if started.is_err() {
        life.failed_starts += 1;
        life.log.push(format!("could not start {}", program.display()));
        if life.failed_starts >= 3 {
            life.given_up = true;
        }
        return Err("the plug-in host could not be started".into());
    }
    // SAFETY: the thread handle the start gave, not needed.
    unsafe {
        let _ = CloseHandle(info.hThread);
    }
    life.process = info.hProcess.0 as usize;
    PID.store(info.dwProcessId, Ordering::Release);
    // Listening once its pipe is there.
    let pipe_name = wide(&life.pipe);
    let clock = Instant::now();
    // SAFETY: a NUL-terminated name.
    while !unsafe { WaitNamedPipeW(PCWSTR(pipe_name.as_ptr()), 100) }.as_bool() {
        if !alive(life) || clock.elapsed() > Duration::from_secs(20) {
            life.failed_starts += 1;
            life.log.push("the plug-in host did not come up".into());
            if life.failed_starts >= 3 {
                life.given_up = true;
            }
            terminate(life.process, 9);
            forget_process(life);
            return Err("the plug-in host did not start".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    life.generation = generation;
    life.log.push(format!("started the plug-in host (process {})", info.dwProcessId));
    Ok(())
}

/// Where a channel connects to: the running worker.
struct Target {
    pipe: String,
    generation: u64,
    process: usize,
}

fn target(life: &Life) -> Target {
    Target { pipe: life.pipe.clone(), generation: life.generation, process: life.process }
}

/// A channel connected to the running worker (connectLocked).
fn connect(t: &Target, c: &mut Channel) -> bool {
    if c.pipe.is_open() && c.generation == t.generation {
        return true;
    }
    c.pipe.close();
    let name = wide(&t.pipe);
    for _ in 0..100 {
        // SAFETY: a NUL-terminated name.
        let opened = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        match opened {
            Ok(h) => {
                c.pipe.handle = h.0 as usize;
                c.generation = t.generation;
                return true;
            }
            Err(e) => {
                if e.code() == ERROR_PIPE_BUSY.to_hresult() {
                    // SAFETY: a NUL-terminated name.
                    let _ = unsafe { WaitNamedPipeW(PCWSTR(name.as_ptr()), 200) };
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        // SAFETY: the process handle this host holds.
        if t.process == 0 || unsafe { WaitForSingleObject(handle(t.process), 0) } != WAIT_TIMEOUT {
            return false;
        }
    }
    false
}

/// A message and its answer. Progress on the way is handed to `progress`,
/// and a question the worker asks on the way (ASK) to `asked`, whose answer
/// goes back as ANSWER (exchange).
fn exchange(
    pipe: &mut Pipe,
    kind: u32,
    payload: &[u8],
    timeout_ms: i32,
    timed_out: &mut bool,
    mut progress: Option<&mut dyn FnMut(&[u8])>,
    mut asked: Option<&mut dyn FnMut(&[u8]) -> Vec<u8>>,
) -> Option<Vec<u8>> {
    *timed_out = false;
    let out = message(kind, payload);
    if !pipe.transfer(true, out.as_ptr() as *mut u8, out.len(), timeout_ms, timed_out) {
        return None;
    }
    loop {
        let mut head = [0u8; 8];
        if !pipe.transfer(false, head.as_mut_ptr(), 8, timeout_ms, timed_out) {
            return None;
        }
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let answer = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if size > LARGEST_MESSAGE {
            return None;
        }
        let mut body = vec![0u8; size as usize];
        if size > 0 && !pipe.transfer(false, body.as_mut_ptr(), body.len(), timeout_ms, timed_out) {
            return None;
        }
        match answer {
            PROGRESS => {
                if let Some(progress) = progress.as_mut() {
                    progress(&body);
                }
            }
            ASK => {
                let given = asked.as_mut().map(|a| a(&body)).unwrap_or_default();
                let back = message(ANSWER, &given);
                if !pipe.transfer(true, back.as_ptr() as *mut u8, back.len(), timeout_ms, timed_out) {
                    return None;
                }
            }
            REPLY => return Some(body),
            _ => return None,
        }
    }
}

/// Every folder loaded so far and these, loaded in the running worker (it
/// loads each folder once); the entries of `folders` come back. A bundle
/// that stops or hangs the worker as it loads is left out from then on --
/// and remembered as such when refusals are -- and the worker started again
/// (loadLocked).
fn load_in(life: &mut Life, folders: &[String], problems: &mut Vec<String>) -> Option<Vec<EffectEntry>> {
    let mut all = life.folders.clone();
    for f in folders {
        if !all.contains(f) {
            all.push(f.clone());
        }
    }
    // Bundles that stopped the worker this time, and how often.
    let mut stops: HashMap<String, i32> = HashMap::new();
    for _round in 0..64 {
        if !alive(life) && start(life).is_err() {
            return None;
        }
        let t = target(life);
        if !connect(&t, &mut life.control) {
            terminate(life.process, 9);
            forget_process(life);
            life.log.push("could not reach the plug-in host".into());
            life.failed_starts += 1;
            if life.failed_starts >= 3 {
                life.given_up = true;
                return None;
            }
            continue;
        }
        let mut request = Writer::new();
        request.strs(&all);
        request.str(&life.refusals.as_ref().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
        request.bool(life.ask_again);
        request.strs(&life.skipped);
        let mut current = String::new();
        let mut timed_out = false;
        let mut heard = |p: &[u8]| current = String::from_utf8_lossy(p).into_owned();
        let reply = exchange(
            &mut life.control.pipe,
            LOAD,
            &request.bytes,
            LOAD_TIMEOUT.load(Ordering::Acquire),
            &mut timed_out,
            Some(&mut heard as &mut dyn FnMut(&[u8])),
            None,
        );
        let Some(reply) = reply else {
            // It stopped (or hung) while loading `current`. How it ended, for
            // the log: its exit code, or that it was still running when the
            // pipe broke.
            let mut how = String::new();
            if life.process != 0 {
                // A process ending closes its pipe before Windows counts it
                // as ended: given a moment, one on its way out is seen to
                // have gone.
                if !timed_out {
                    wait_for(life.process, 2000);
                }
                let running = alive(life);
                let mut code = 0u32;
                // SAFETY: the process handle this host holds.
                if !running && unsafe { GetExitCodeProcess(handle(life.process), &mut code) }.is_ok() {
                    how = format!(" (exit code 0x{code:08x})");
                } else if running && !timed_out {
                    how = " (still running when it stopped answering)".into();
                }
                // Its last words, when it had time for them: a crash,
                // std::terminate or abort.
                let (_, what) = last_words(life);
                if !what.is_empty() {
                    how.push_str(&format!(" ({what})"));
                }
                if timed_out || running {
                    terminate(life.process, 9);
                }
                wait_for(life.process, 3000);
            }
            forget_process(life);
            if current.is_empty() {
                life.failed_starts += 1;
                if life.failed_starts >= 3 {
                    life.given_up = true;
                }
                life.log.push("the plug-in host stopped before loading anything".into());
                if life.given_up {
                    return None;
                }
                continue;
            }
            let why = if timed_out { "hung the plug-in host while loading" } else { "stopped the plug-in host while loading" };
            // Stopped, once: asked again in a new worker before it is left
            // out (and remembered as left out for two weeks). One commercial
            // suite's bundles now and then end the process from inside their
            // own Load and load cleanly the next time; leaving the bundle out
            // for that took effects that work with it.
            let times = stops.entry(current.clone()).or_insert(0);
            *times += 1;
            if !timed_out && *times < 2 {
                life.log.push(format!("{current}: {why}{how}; trying it once more"));
                continue;
            }
            life.skipped.push(current.clone());
            life.log.push(format!("{current}: {why}{how}"));
            if let Some(file) = &life.refusals {
                local::remember_bundle_refused(file, &current, why);
            }
            continue;
        };
        life.ask_again = false;
        life.failed_starts = 0;
        let mut r = Reader::new(&reply);
        let folder_count = r.u32();
        let mut wanted = Vec::new();
        for _ in 0..folder_count {
            let folder = r.str();
            let count = r.u32();
            for _ in 0..count {
                let index = r.i32_or(-1);
                let mut entry = read_entry(&mut r);
                let key = format!("{}|{}", entry.identifier, entry.binary);
                let h = life.handles.entry(key.clone()).or_insert_with(|| Arc::new(PluginHandle::remote(key))).clone();
                h.remote.store(index, Ordering::Release);
                if index >= 0 {
                    let at = index as usize;
                    if at >= life.numbered.len() {
                        life.numbered.resize(at + 1, None);
                    }
                    life.numbered[at] = Some(h.clone());
                }
                entry.plugin = Some(h);
                if folders.contains(&folder) {
                    wanted.push(entry);
                }
            }
        }
        let said = r.strs();
        let gaps = r.strs();
        problems.extend(said);
        for g in gaps {
            if !life.gaps.contains(&g) {
                life.gaps.push(g);
            }
        }
        life.folders = all;
        return Some(wanted);
    }
    None
}

/// A worker running, started again with everything it had loaded when it
/// is not (ensureLocked).
fn ensure(life: &mut Life) -> Result<(), String> {
    if alive(life) {
        return Ok(());
    }
    start(life)?;
    if life.folders.is_empty() {
        return Ok(());
    }
    let mut ignored = Vec::new();
    match load_in(life, &[], &mut ignored) {
        Some(_) => Ok(()),
        None => Err("the plug-in host could not load the plug-ins again".into()),
    }
}

/// The worker went away under this channel, or did not answer in time. Who
/// did it is switched off: the one that timed out; the one the worker's
/// last words name; or, failing those, the only one that was rendering
/// (lost).
fn lost(c: &mut Channel, suspect: Option<&Arc<PluginHandle>>, timed_out: bool) {
    let mut life = lock(&LIFE);
    c.pipe.close();
    if c.generation != life.generation || life.process == 0 {
        return; // seen to already
    }
    if timed_out || alive(&life) {
        terminate(life.process, 9);
    }
    wait_for(life.process, 3000);
    let mut culprit = if timed_out { suspect.cloned() } else { None };
    let (index, what) = last_words(&life);
    if culprit.is_none() && index >= 0 {
        culprit = life.numbered.get(index as usize).cloned().flatten();
    }
    if culprit.is_none() {
        let flight = lock(&FLIGHT);
        if flight.len() == 1 {
            culprit = flight.values().next().map(|(h, _)| h.clone());
        }
    }
    if let Some(c) = &culprit {
        c.broken.store(true, Ordering::Release);
    }
    let said = if what.is_empty() { String::new() } else { format!(" ({what})") };
    let off = culprit.map(|c| format!("; switched off {}", c.key)).unwrap_or_default();
    let how = if timed_out { "did not answer and was ended" } else { "stopped" };
    life.log.push(format!("the plug-in host {how}{said}{off}"));
    forget_process(&mut life);
}

fn connect_channel(c: &mut Channel) -> Result<(), String> {
    let mut life = lock(&LIFE);
    ensure(&mut life)?;
    if connect(&target(&life), c) {
        Ok(())
    } else {
        Err("could not reach the plug-in host".into())
    }
}

/// What the worker said went wrong, without the effect's name it put first.
fn without_name(said: &str) -> &str {
    match said.split_once(": ") {
        Some((_, rest)) if !rest.is_empty() => rest,
        _ => said,
    }
}

pub(crate) fn remote_render(
    entry: &EffectEntry,
    key: &str,
    image: &mut Picture,
    time: f64,
    fps: f64,
    values: &[f32],
    render_scale: f64,
    options: &RenderOptions,
) -> Result<(), String> {
    let fail = |why: &str| Err(format!("{}: {why}", entry.name));
    let Some(h) = entry.plugin.as_ref() else { return fail("not loaded") };
    if h.broken.load(Ordering::Acquire) {
        return fail("switched off: it stopped, hung or crashed in the plug-in host");
    }
    if image.is_empty() {
        return Ok(());
    }
    lock(&h.instances).insert(key.to_string());
    let mut deeper = Deeper::new();
    let c = deeper.channel();
    let frames = options.times;
    let pictures = frames.is_some_and(|f| f.at.is_some());
    let controls = frames.is_some_and(|f| f.values.is_some());
    let (width, height, depth) = (image.width, image.height, image.depth());
    let bytes = image.as_bytes().len();
    let timeout = RENDER_TIMEOUT.load(Ordering::Acquire);
    for _attempt in 0..2 {
        if let Err(why) = connect_channel(c) {
            return fail(&why);
        }
        let index = h.remote.load(Ordering::Acquire);
        if index < 0 {
            return fail("not available in the plug-in host");
        }
        if !c.shared.ensure(bytes) {
            return fail("out of memory");
        }
        // SAFETY: the shared memory holds at least `bytes`.
        unsafe { std::ptr::copy_nonoverlapping(image.as_bytes().as_ptr(), c.shared.view, bytes) };
        let mut w = Writer::new();
        w.i32(index);
        w.str(key);
        w.f64(time);
        w.f64(fps);
        w.f32s(values);
        w.f64(render_scale);
        w.u64(width as u64);
        w.u64(height as u64);
        w.u8(depth.code());
        w.u64(image.row_bytes() as u64);
        w.str(&c.shared.name);
        w.u64(c.shared.size as u64);
        w.bool(pictures);
        w.bool(controls);
        w.f64(frames.map_or(0.0, |f| f.first));
        w.f64(frames.map_or(0.0, |f| f.last));
        let keys = frames.map_or(&[][..], |f| &f.keys[..]);
        w.u32(keys.len() as u32);
        for k in keys {
            w.f64s(k);
        }
        w.bool(options.draft);
        w.bool(options.content.is_some());
        let content = options.content.unwrap_or_default();
        w.i32(content.x);
        w.i32(content.y);
        w.i32(content.width);
        w.i32(content.height);
        w.map(&options.texts);
        w.u32(options.inputs.len() as u32);
        for (name, picture) in &options.inputs {
            w.str(name);
            w.picture(picture);
        }
        // The layer at another time, asked for by the plug-in: the controls,
        // or the picture -- made here, handed over through shared memory of
        // its own, at the depth of this one.
        let other = &mut c.other;
        let mut asked = |question: &[u8]| -> Vec<u8> {
            let mut r = Reader::new(question);
            let what = r.i32_or(ASK_PICTURE);
            let mut out = Writer::new();
            if what == ASK_VALUES {
                let when = r.f64s();
                let given = frames.and_then(|f| f.values).map(|v| v(&when)).unwrap_or_default();
                out.u32(given.len() as u32);
                for v in &given {
                    out.f32s(v);
                }
                return out.bytes;
            }
            let when = r.f64_or(time);
            let made = frames.and_then(|f| f.at).and_then(|at| at(when)).map(|p| p.to_depth(depth));
            let fits = made.as_ref().filter(|p| p.width == width && p.height == height && p.fits());
            let given = match fits {
                Some(p) if other.ensure(bytes) => {
                    // SAFETY: the shared memory holds at least `bytes`.
                    unsafe { std::ptr::copy_nonoverlapping(p.as_bytes().as_ptr(), other.view, bytes) };
                    true
                }
                _ => false,
            };
            out.bool(given);
            out.str(&other.name);
            out.u64(other.size as u64);
            out.bytes
        };
        if w.bytes.len() > LARGEST_MESSAGE as usize {
            return fail("its other pictures are too large to hand to the plug-in host");
        }
        let flight = InFlight::new(h);
        let mut timed_out = false;
        let reply = exchange(&mut c.pipe, RENDER, &w.bytes, timeout, &mut timed_out, None, Some(&mut asked));
        drop(flight);
        if let Some(reply) = reply {
            let mut r = Reader::new(&reply);
            let drawn = r.bool();
            let changed = r.bool();
            let broken = r.bool();
            let varies = r.i32_or(1);
            let said = r.str();
            let kept = r.str();
            let notices = r.strs();
            h.varies.store(varies, Ordering::Release);
            lock(&h.messages).insert(key.to_string(), kept);
            local::add_notices(notices);
            if broken {
                h.broken.store(true, Ordering::Release);
            }
            if !drawn {
                return fail(without_name(&said));
            }
            if changed {
                // SAFETY: the shared memory holds the picture drawn.
                unsafe { std::ptr::copy_nonoverlapping(c.shared.view, image.as_bytes_mut().as_mut_ptr(), bytes) };
            }
            return Ok(());
        }
        lost(c, Some(h), timed_out);
        if h.broken.load(Ordering::Acquire) {
            return fail(&if timed_out {
                format!("did not finish within {} s and is switched off", timeout / 1000)
            } else {
                "stopped the plug-in host and is switched off".to_string()
            });
        }
        // Another plug-in's doing: once more, in the new worker.
    }
    fail("the plug-in host stopped")
}

/// How far the effect draws beyond the layer, asked of the plug-in host. 0
/// when that cannot be had: the effect then keeps to the layer's own picture.
pub(crate) fn remote_reach(entry: &EffectEntry, key: &str, content: (f64, f64), time: f64, fps: f64, values: &[f32]) -> f64 {
    let Some(h) = entry.plugin.as_ref() else { return 0.0 };
    if h.broken.load(Ordering::Acquire) {
        return 0.0;
    }
    lock(&h.instances).insert(key.to_string());
    let mut deeper = Deeper::new();
    let c = deeper.channel();
    // Its number in the worker as it is now: one started again numbers anew.
    if connect_channel(c).is_err() {
        return 0.0;
    }
    let index = h.remote.load(Ordering::Acquire);
    if index < 0 {
        return 0.0;
    }
    let mut w = Writer::new();
    w.i32(index);
    w.str(key);
    w.f64(time);
    w.f64(fps);
    w.f32s(values);
    w.f64(content.0);
    w.f64(content.1);
    let flight = InFlight::new(h);
    let mut timed_out = false;
    let reply = exchange(&mut c.pipe, REACH, &w.bytes, RENDER_TIMEOUT.load(Ordering::Acquire), &mut timed_out, None, None);
    drop(flight);
    let Some(reply) = reply else {
        lost(c, Some(h), timed_out);
        return 0.0;
    };
    let mut r = Reader::new(&reply);
    let reach = r.f64();
    if r.bool() {
        h.broken.store(true, Ordering::Release);
    }
    reach
}

/// A button pressed, in the plug-in host. The picture goes as bytes in the
/// message: pressed by hand, once, it is not worth shared memory of its own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn remote_press(
    entry: &EffectEntry,
    key: &str,
    button: &str,
    time: f64,
    fps: f64,
    values: &mut Vec<f32>,
    texts: &mut BTreeMap<String, String>,
    picture: Option<&Picture>,
    progress: Option<&(dyn Fn(&str, f64) -> bool + Sync)>,
) -> Result<(), String> {
    let fail = |why: &str| Err(format!("{}: {why}", entry.name));
    let Some(h) = entry.plugin.as_ref() else { return fail("not loaded") };
    if h.broken.load(Ordering::Acquire) {
        return fail("switched off: it stopped, hung or crashed in the plug-in host");
    }
    lock(&h.instances).insert(key.to_string());
    let mut deeper = Deeper::new();
    let c = deeper.channel();
    if let Err(why) = connect_channel(c) {
        return fail(&why);
    }
    let index = h.remote.load(Ordering::Acquire);
    if index < 0 {
        return fail("not available in the plug-in host");
    }
    let mut w = Writer::new();
    w.i32(index);
    w.str(key);
    w.str(button);
    w.f64(time);
    w.f64(fps);
    w.f32s(values);
    w.map(texts);
    let picture = picture.filter(|p| !p.is_empty() && p.fits());
    w.bool(picture.is_some());
    if let Some(p) = picture {
        w.picture(p);
    }
    // A button may open a window of the plug-in's own (an "Edit Look") and
    // not come back until it is closed: it has half an hour, not a render's
    // time.
    const PRESS_TIMEOUT: i32 = 30 * 60 * 1000;
    // How far it has gone, asked across while it works: whoever is waiting
    // hears it, and says whether it is to go on.
    let mut asked = |question: &[u8]| -> Vec<u8> {
        let mut r = Reader::new(question);
        let what = r.i32_or(-1);
        let label = r.str();
        let fraction = r.f64();
        let go = what != ASK_PROGRESS || progress.is_none_or(|p| p(&label, fraction));
        let mut out = Writer::new();
        out.bool(go);
        out.bytes
    };
    if w.bytes.len() > LARGEST_MESSAGE as usize {
        return fail("the picture is too large to hand to the plug-in host");
    }
    let flight = InFlight::new(h);
    let mut timed_out = false;
    let reply = exchange(&mut c.pipe, PRESS, &w.bytes, PRESS_TIMEOUT, &mut timed_out, None, Some(&mut asked));
    drop(flight);
    let Some(reply) = reply else {
        lost(c, Some(h), timed_out);
        return fail(if timed_out {
            "did not answer within 30 minutes and is switched off"
        } else {
            "stopped the plug-in host"
        });
    };
    let mut r = Reader::new(&reply);
    let taken = r.bool();
    let broken = r.bool();
    let said = r.str();
    let after = r.f32s();
    let texts_after = r.map();
    let kept = r.str();
    let notices = r.strs();
    if broken {
        h.broken.store(true, Ordering::Release);
    }
    lock(&h.messages).insert(key.to_string(), kept);
    local::add_notices(notices);
    if !taken {
        return fail(without_name(&said));
    }
    if after.len() == values.len() {
        *values = after;
    }
    *texts = texts_after;
    Ok(())
}

// --- The public functions' work: each in this process, or in the worker -----------

fn remote(entry: &EffectEntry) -> bool {
    entry.plugin.as_ref().is_some_and(|h| h.local.is_none())
}

pub(crate) fn load_effects(folders: &[PathBuf], problems: &mut Vec<String>) -> Vec<EffectEntry> {
    if WANTED.load(Ordering::Acquire) {
        let names: Vec<String> = folders.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        let mut life = lock(&LIFE);
        return match load_in(&mut life, &names, problems) {
            Some(entries) => entries,
            None => {
                problems.push("the plug-in host could not be started; OpenFX plug-ins are off".into());
                Vec::new()
            }
        };
    }
    local::load_effects(folders, problems, None, &[], None)
}

pub(crate) fn remember_refusals(file: Option<&Path>, ask_again: bool) {
    local::remember_refusals(file, ask_again);
    let mut life = lock(&LIFE);
    life.refusals = file.map(Path::to_path_buf);
    life.ask_again = ask_again;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    entry: &EffectEntry,
    key: &str,
    image: &mut Picture,
    time: f64,
    fps: f64,
    values: &[f32],
    render_scale: f64,
    options: &RenderOptions,
) -> Result<(), String> {
    if !image.fits() {
        return Err(format!("{}: the picture's pixels are not as many as its size says", entry.name));
    }
    if remote(entry) {
        return remote_render(entry, key, image, time, fps, values, render_scale, options);
    }
    let raster = Raster::of(image);
    local::render(entry, key, &raster, time, fps, values, render_scale, options)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn press_button(
    entry: &EffectEntry,
    key: &str,
    button: &str,
    time: f64,
    fps: f64,
    values: &mut Vec<f32>,
    texts: &mut BTreeMap<String, String>,
    picture: Option<&Picture>,
    progress: Option<&(dyn Fn(&str, f64) -> bool + Sync)>,
) -> Result<(), String> {
    if remote(entry) {
        return remote_press(entry, key, button, time, fps, values, texts, picture, progress);
    }
    local::press_button(entry, key, button, time, fps, values, texts, picture, progress)
}

pub(crate) fn region_reach(entry: &EffectEntry, key: &str, content: (f64, f64), time: f64, fps: f64, values: &[f32]) -> f64 {
    if remote(entry) {
        return remote_reach(entry, key, content, time, fps, values);
    }
    local::region_reach(entry, key, content, time, fps, values)
}

pub(crate) fn effect_message(entry: &EffectEntry, key: &str) -> String {
    match entry.plugin.as_ref() {
        Some(h) if h.local.is_none() => lock(&h.messages).get(key).cloned().unwrap_or_default(),
        _ => local::effect_message(entry, key),
    }
}

pub(crate) fn varies_with_time(entry: &EffectEntry) -> bool {
    match entry.plugin.as_ref() {
        Some(h) if h.local.is_none() => h.varies.load(Ordering::Acquire) != 0,
        _ => local::varies_with_time(entry),
    }
}

pub(crate) fn take_notices() -> Vec<String> {
    local::take_notices()
}

pub(crate) fn drop_instances(keep: &dyn Fn(&str) -> bool) {
    local::drop_instances(keep);
    // The names first, and `keep` asked with nothing held.
    let handles: Vec<Arc<PluginHandle>> = lock(&LIFE).handles.values().cloned().collect();
    let mut going: Vec<String> = Vec::new();
    for h in &handles {
        let names: Vec<String> = lock(&h.instances).iter().cloned().collect();
        let leaving: Vec<String> = names.into_iter().filter(|n| !keep(n)).collect();
        let mut instances = lock(&h.instances);
        for name in leaving {
            instances.remove(&name);
            going.push(name);
        }
    }
    if going.is_empty() || !alive(&lock(&LIFE)) {
        return;
    }
    let mut deeper = Deeper::new();
    let c = deeper.channel();
    if connect_channel(c).is_err() {
        return;
    }
    let mut w = Writer::new();
    w.strs(&going);
    let mut timed_out = false;
    if exchange(&mut c.pipe, DROP, &w.bytes, RENDER_TIMEOUT.load(Ordering::Acquire), &mut timed_out, None, None).is_none() {
        lost(c, None, timed_out);
    }
}

pub(crate) fn instance_count() -> usize {
    let mut count = local::instance_count();
    if !alive(&lock(&LIFE)) {
        return count;
    }
    let mut deeper = Deeper::new();
    let c = deeper.channel();
    if connect_channel(c).is_err() {
        return count;
    }
    let mut timed_out = false;
    match exchange(&mut c.pipe, COUNT, &[], RENDER_TIMEOUT.load(Ordering::Acquire), &mut timed_out, None, None) {
        Some(reply) => count += Reader::new(&reply).i32().max(0) as usize,
        None => lost(c, None, timed_out),
    }
    count
}

pub(crate) fn unload_all() {
    {
        let mut life = lock(&LIFE);
        let t = target(&life);
        if alive(&life) && connect(&t, &mut life.control) {
            let mut timed_out = false;
            exchange(&mut life.control.pipe, UNLOAD, &[], 5000, &mut timed_out, None, None);
            if !wait_for(life.process, 3000) {
                terminate(life.process, 0);
            }
        } else if life.process != 0 {
            terminate(life.process, 0);
        }
        forget_process(&mut life);
        life.stopped = true;
    }
    local::unload_all();
}

pub(crate) fn host_gaps() -> Vec<String> {
    let mut gaps = props::host_gaps();
    for g in &lock(&LIFE).gaps {
        if !gaps.contains(g) {
            gaps.push(g.clone());
        }
    }
    gaps
}

pub(crate) fn worker_log() -> Vec<String> {
    lock(&LIFE).log.clone()
}

/// Windows lets only the program in front put a window in front. A
/// plug-in's window -- a look suite's Edit Look -- belongs to the plug-in
/// host, a process in the background, and opened behind Wavy-Flo.
pub(crate) fn let_plugin_windows_forward() {
    // SAFETY: a plain call.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

pub(crate) fn raise_plugin_window() -> bool {
    let host = PID.load(Ordering::Acquire);
    if host == 0 {
        return false;
    }
    // The host and every program it started (a plug-in may open its editor
    // as a program of its own), and theirs.
    let mut family: HashSet<u32> = HashSet::from([host]);
    // SAFETY: a snapshot of the processes, walked and closed.
    unsafe {
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut parents: Vec<(u32, u32)> = Vec::new();
            let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
            let mut grew = true;
            while grew {
                grew = false;
                for &(process, parent) in &parents {
                    if family.contains(&parent) && family.insert(process) {
                        grew = true;
                    }
                }
            }
        }
    }
    struct Search {
        family: HashSet<u32>,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: the search handed in below.
        let s = unsafe { &mut *(data.0 as *mut Search) };
        let mut process = 0u32;
        let mut bounds = RECT::default();
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            if !s.family.contains(&process)
                || !IsWindowVisible(window).as_bool()
                || GetWindowRect(window, &mut bounds).is_err()
                || bounds.right - bounds.left < 50
                || bounds.bottom - bounds.top < 50
            {
                return true.into();
            }
        }
        s.found = Some(window);
        false.into()
    }
    let mut search = Search { family, found: None };
    // SAFETY: the callback reads the search only while EnumWindows runs.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize));
    }
    let Some(found) = search.found else { return false };
    // SAFETY: a window that was there a moment ago.
    unsafe {
        if IsIconic(found).as_bool() {
            let _ = ShowWindow(found, SW_RESTORE);
        }
        let _ = SetForegroundWindow(found);
    }
    true
}

// --- The worker's side ----------------------------------------------------------------

extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
    fn _set_abort_behavior(flags: c_uint, mask: c_uint) -> c_uint;
    fn set_terminate(handler: Option<unsafe extern "C" fn()>) -> Option<unsafe extern "C" fn()>;
}
const SIGABRT: c_int = 22;
const WRITE_ABORT_MSG: c_uint = 1;
const CALL_REPORTFAULT: c_uint = 2;

static WORKER_NOTE: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    /// The plug-in this thread is in, by its number, for the last words.
    static RENDERING_NOW: Cell<i32> = const { Cell::new(-1) };
}

/// What the worker says as it goes: the plug-in it was in, and what
/// happened. Written in place, with nothing made: the process may be in no
/// state to make anything.
fn say_last_words(what: &[u8]) {
    let note = WORKER_NOTE.load(Ordering::Acquire);
    if note.is_null() {
        return;
    }
    let index = RENDERING_NOW.try_with(Cell::get).unwrap_or(-1);
    let n = what.len().min(999);
    // SAFETY: the 1024 bytes of the note's mapping.
    unsafe {
        (note as *mut i32).write_unaligned(index);
        std::ptr::copy_nonoverlapping(what.as_ptr(), note.add(4), n);
        *note.add(4 + n) = 0;
    }
}

fn end_now(code: u32) -> ! {
    // SAFETY: this process ending itself.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::abort()
}

unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: what Windows hands an exception filter.
    let code = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()).map_or(0, |r| r.ExceptionCode.0 as u32) };
    let mut text = *b"a crash (0x00000000)";
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for k in 0..8 {
        text[11 + k] = HEX[((code >> (28 - 4 * k)) & 0xf) as usize];
    }
    say_last_words(&text);
    // Ended here: the handler's answer (EXCEPTION_EXECUTE_HANDLER) is never
    // given.
    let _ = EXCEPTION_EXECUTE_HANDLER;
    end_now(3)
}

extern "C" fn on_abort(_: c_int) {
    say_last_words(b"it ended the process (abort)");
    end_now(3);
}

unsafe extern "C" fn on_terminate() {
    say_last_words(b"it ended the process (std::terminate)");
    end_now(3);
}

/// Plain blocking writes and reads: Wavy-Flo keeps the time.
fn write_all(h: usize, bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        let mut done = 0u32;
        // SAFETY: a pipe handle this worker serves.
        if unsafe { WriteFile(handle(h), Some(&bytes[at..]), Some(&mut done as *mut u32), None) }.is_err() || done == 0 {
            return false;
        }
        at += done as usize;
    }
    true
}

fn read_exact(h: usize, buffer: &mut [u8]) -> bool {
    let mut at = 0;
    while at < buffer.len() {
        let mut done = 0u32;
        // SAFETY: a pipe handle this worker serves.
        if unsafe { ReadFile(handle(h), Some(&mut buffer[at..]), Some(&mut done as *mut u32), None) }.is_err() || done == 0 {
            return false;
        }
        at += done as usize;
    }
    true
}

fn read_message(h: usize) -> Option<(u32, Vec<u8>)> {
    let mut head = [0u8; 8];
    if !read_exact(h, &mut head) {
        return None;
    }
    let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let kind = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if size > LARGEST_MESSAGE {
        return None;
    }
    let mut body = vec![0u8; size as usize];
    if size > 0 && !read_exact(h, &mut body) {
        return None;
    }
    Some((kind, body))
}

/// The plug-ins served, numbered as Wavy-Flo knows them.
static SERVED: Mutex<Vec<EffectEntry>> = Mutex::new(Vec::new());
static LOAD_GUARD: Mutex<()> = Mutex::new(());

fn number_of(e: &EffectEntry) -> i32 {
    let mut served = lock(&SERVED);
    let key = format!("{}|{}", e.identifier, e.binary);
    if let Some(at) = served.iter().position(|s| format!("{}|{}", s.identifier, s.binary) == key) {
        return at as i32;
    }
    served.push(e.clone());
    served.len() as i32 - 1
}

fn served(index: i32) -> Option<EffectEntry> {
    usize::try_from(index).ok().and_then(|i| lock(&SERVED).get(i).cloned())
}

/// A picture's memory Wavy-Flo shares, mapped here.
#[derive(Clone, Copy)]
struct View {
    map: usize,
    at: usize,
    size: u64,
}

fn view_of(views: &Mutex<HashMap<String, View>>, name: &str, size: u64) -> Option<View> {
    let mut views = lock(views);
    if let Some(v) = views.get(name) {
        return (v.at != 0).then_some(*v);
    }
    let mut view = View { map: 0, at: 0, size };
    let wide_name = wide(name);
    // SAFETY: a mapping Wavy-Flo made, opened by its name.
    unsafe {
        if let Ok(map) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide_name.as_ptr())) {
            view.map = map.0 as usize;
            view.at = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size as usize).Value as usize;
        }
    }
    views.insert(name.to_string(), view);
    (view.at != 0).then_some(view)
}

/// One connection, served until it closes.
fn serve(h: usize) {
    // SAFETY: this thread's terminate handler.
    unsafe {
        set_terminate(Some(on_terminate));
    }
    let views: Mutex<HashMap<String, View>> = Mutex::new(HashMap::new());
    while let Some((kind, body)) = read_message(h) {
        let mut r = Reader::new(&body);
        let answer = match kind {
            LOAD => serve_load(h, &mut r),
            RENDER => serve_render(h, &mut r, &views),
            PRESS => serve_press(h, &mut r),
            REACH => {
                let index = r.i32_or(-1);
                let key = r.str();
                let time = r.f64();
                let fps = r.f64_or(30.0);
                let values = r.f32s();
                let width = r.f64();
                let height = r.f64();
                let entry = served(index);
                RENDERING_NOW.with(|n| n.set(index));
                let reach = entry.as_ref().map_or(0.0, |e| local::region_reach(e, &key, (width, height), time, fps, &values));
                RENDERING_NOW.with(|n| n.set(-1));
                let mut w = Writer::new();
                w.f64(reach);
                w.bool(entry.as_ref().is_some_and(local::is_broken));
                w.bytes
            }
            DROP => {
                let going: HashSet<String> = r.strs().into_iter().collect();
                local::drop_instances(&|instance| !going.contains(instance));
                Vec::new()
            }
            COUNT => {
                let mut w = Writer::new();
                w.i32(local::instance_count() as i32);
                w.bytes
            }
            UNLOAD => {
                local::unload_all();
                Vec::new()
            }
            _ => Vec::new(),
        };
        if !write_all(h, &message(REPLY, &answer)) {
            break;
        }
        if kind == UNLOAD {
            // SAFETY: the pipe this worker serves.
            unsafe {
                let _ = FlushFileBuffers(handle(h));
            }
            end_now(0);
        }
    }
    for view in lock(&views).values() {
        // SAFETY: the views this connection mapped.
        unsafe {
            if view.at != 0 {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.at as *mut c_void });
            }
            if view.map != 0 {
                let _ = CloseHandle(handle(view.map));
            }
        }
    }
    // SAFETY: the pipe this worker serves, closed as the connection ends.
    unsafe {
        let _ = DisconnectNamedPipe(handle(h));
        let _ = CloseHandle(handle(h));
    }
}

fn serve_load(h: usize, r: &mut Reader) -> Vec<u8> {
    let folders = r.strs();
    let refusals = r.str();
    let ask_again = r.bool();
    let skipped = r.strs();
    let _loading = lock(&LOAD_GUARD);
    local::remember_refusals(if refusals.is_empty() { None } else { Some(Path::new(&refusals)) }, ask_again);
    let mut problems = Vec::new();
    // One set of bundles taken for all of them, as in a load in this
    // process: a plug-in in two of the folders is loaded from the first.
    let mut taken = HashSet::new();
    // Each bundle named as it is about to be loaded, so one that stops this
    // process is known.
    let hook = |binary: &str| {
        write_all(h, &message(PROGRESS, binary.as_bytes()));
    };
    let mut per_folder = Vec::new();
    for folder in &folders {
        let entries = local::load_effects(&[PathBuf::from(folder)], &mut problems, Some(&mut taken), &skipped, Some(&hook));
        per_folder.push((folder.clone(), entries));
    }
    let mut w = Writer::new();
    w.u32(per_folder.len() as u32);
    for (folder, entries) in &per_folder {
        w.str(folder);
        w.u32(entries.len() as u32);
        for e in entries {
            w.i32(number_of(e));
            write_entry(&mut w, e);
        }
    }
    w.strs(&problems);
    w.strs(&props::host_gaps());
    w.bytes
}

/// A question to Wavy-Flo on this connection, in the middle of a render or
/// a press. A plug-in may ask from several threads; one question at a time
/// goes down the pipe.
fn ask(h: usize, asking: &Mutex<()>, question: &[u8]) -> Option<Vec<u8>> {
    let _one = lock(asking);
    if !write_all(h, &message(ASK, question)) {
        return None;
    }
    let (kind, given) = read_message(h)?;
    (kind == ANSWER).then_some(given)
}

fn serve_render(h: usize, r: &mut Reader, views: &Mutex<HashMap<String, View>>) -> Vec<u8> {
    let index = r.i32_or(-1);
    let key = r.str();
    let time = r.f64();
    let fps = r.f64_or(30.0);
    let values = r.f32s();
    let render_scale = r.f64_or(1.0);
    let width = r.u64() as usize;
    let height = r.u64() as usize;
    let depth = Depth::from_code(r.u8());
    let row_bytes = r.u64() as usize;
    let map_name = r.str();
    let map_size = r.u64();
    let pictures = r.bool();
    let controls = r.bool();
    let first = r.f64();
    let last = r.f64();
    let key_count = r.u32();
    let keys: Vec<Vec<f64>> = (0..key_count.min(1 << 16)).map(|_| r.f64s()).collect();
    let draft = r.bool();
    let has_content = r.bool();
    let content = Rect { x: r.i32(), y: r.i32(), width: r.i32(), height: r.i32() };
    let texts = r.map();
    let input_count = r.u32();
    let mut inputs_owned: Vec<(String, Picture)> = Vec::new();
    for _ in 0..input_count.min(1024) {
        let name = r.str();
        if let Some(p) = r.picture() {
            inputs_owned.push((name, p));
        }
    }
    let entry = served(index);
    let mut error = String::new();
    let mut drawn = false;
    let view = view_of(views, &map_name, map_size);
    match (&entry, view, depth) {
        (None, _, _) => error = "not known to the plug-in host".into(),
        (Some(entry), Some(view), Some(depth))
            if width > 0
                && height > 0
                && row_bytes >= width * depth.pixel_bytes()
                && (row_bytes as u64).saturating_mul(height as u64) <= view.size =>
        {
            let image = Raster { width, height, depth, row_bytes, data: view.at as *mut u8 };
            let asking = Mutex::new(());
            // Another time: asked of Wavy-Flo on this connection, which
            // answers before it goes on waiting for the render.
            let values_at = |when: &[f64]| -> Vec<Vec<f32>> {
                let mut w = Writer::new();
                w.i32(ASK_VALUES);
                w.f64s(when);
                let Some(given) = ask(h, &asking, &w.bytes) else { return Vec::new() };
                let mut back = Reader::new(&given);
                let n = back.u32();
                (0..n.min(1 << 20)).map(|_| back.f32s()).collect()
            };
            let picture_at = |when: f64| -> Option<Picture> {
                let mut w = Writer::new();
                w.i32(ASK_PICTURE);
                w.f64(when);
                let given = ask(h, &asking, &w.bytes)?;
                let mut back = Reader::new(&given);
                if !back.bool() {
                    return None;
                }
                let name = back.str();
                let size = back.u64();
                let other = view_of(views, &name, size)?;
                if (row_bytes as u64).saturating_mul(height as u64) > other.size {
                    return None;
                }
                // Copied out: the next frame asked for comes through the same
                // memory.
                // SAFETY: the mapping holds the picture.
                let bytes = unsafe { std::slice::from_raw_parts(other.at as *const u8, row_bytes * height) };
                Picture::from_bytes(width, height, depth, row_bytes, bytes)
            };
            let at: &(dyn Fn(f64) -> Option<Picture> + Sync) = &picture_at;
            let values_of: &(dyn Fn(&[f64]) -> Vec<Vec<f32>> + Sync) = &values_at;
            let frames = OtherTimes {
                at: if pictures { Some(at) } else { None },
                values: if controls { Some(values_of) } else { None },
                keys,
                first,
                last,
            };
            let options = RenderOptions {
                times: if pictures || controls { Some(&frames) } else { None },
                draft,
                content: has_content.then_some(content),
                texts,
                inputs: inputs_owned.iter().map(|(n, p)| (n.clone(), p)).collect(),
            };
            RENDERING_NOW.with(|n| n.set(index));
            let result = local::render(entry, &key, &image, time, fps, &values, render_scale, &options);
            RENDERING_NOW.with(|n| n.set(-1));
            // Drawn into the shared memory itself, as a render is.
            match result {
                Ok(()) => drawn = true,
                Err(e) => error = e,
            }
        }
        _ => error = "the picture did not arrive".into(),
    }
    let mut w = Writer::new();
    w.bool(drawn);
    w.bool(drawn);
    w.bool(entry.as_ref().is_some_and(local::is_broken));
    w.i32(i32::from(entry.as_ref().is_some_and(local::varies_with_time)));
    w.str(&error);
    w.str(&entry.as_ref().map(|e| local::effect_message(e, &key)).unwrap_or_default());
    w.strs(&local::take_notices());
    w.bytes
}

fn serve_press(h: usize, r: &mut Reader) -> Vec<u8> {
    let index = r.i32_or(-1);
    let key = r.str();
    let button = r.str();
    let time = r.f64();
    let fps = r.f64_or(30.0);
    let mut values = r.f32s();
    let mut texts = r.map();
    let picture = if r.bool() { r.picture() } else { None };
    let entry = served(index);
    // Progress, asked of Wavy-Flo on this connection; from any of the
    // plug-in's threads, one question at a time.
    let asking = Mutex::new(());
    let progress = |label: &str, fraction: f64| -> bool {
        let mut w = Writer::new();
        w.i32(ASK_PROGRESS);
        w.str(label);
        w.f64(fraction);
        match ask(h, &asking, &w.bytes) {
            Some(given) => Reader::new(&given).bool(),
            None => true,
        }
    };
    let progress: &(dyn Fn(&str, f64) -> bool + Sync) = &progress;
    RENDERING_NOW.with(|n| n.set(index));
    let result = match &entry {
        Some(e) => local::press_button(e, &key, &button, time, fps, &mut values, &mut texts, picture.as_ref(), Some(progress)),
        None => Err("not known to the plug-in host".into()),
    };
    RENDERING_NOW.with(|n| n.set(-1));
    let mut w = Writer::new();
    w.bool(result.is_ok());
    w.bool(entry.as_ref().is_some_and(local::is_broken));
    w.str(result.as_ref().err().map_or("", String::as_str));
    w.f32s(&values);
    w.map(&texts);
    w.str(&entry.as_ref().map(|e| local::effect_message(e, &key)).unwrap_or_default());
    w.strs(&local::take_notices());
    w.bytes
}

/// The worker process's own main: called first thing by a program started
/// with --ofx-worker (ofxWorkerMain).
pub(crate) fn worker_main(args: &[String]) -> i32 {
    let Some(at) = args.iter().position(|a| a == WORKER_FLAG) else { return 2 };
    let (Some(pipe), Some(parent), Some(note_name)) =
        (args.get(at + 1), args.get(at + 2).and_then(|p| p.parse::<u32>().ok()), args.get(at + 3))
    else {
        return 2;
    };
    // No dialogs from this process, whatever a plug-in does: it has no
    // window for anyone to answer, and Wavy-Flo is waiting on it.
    // SAFETY: plain calls setting up this process.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        let _ = WerSetFlags(WER_FAULT_REPORTING(WER_FAULT_REPORTING_NO_UI));
        _set_abort_behavior(0, WRITE_ABORT_MSG | CALL_REPORTFAULT);
        let name = wide(note_name);
        if let Ok(map) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(name.as_ptr())) {
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 1024);
            WORKER_NOTE.store(view.Value as *mut u8, Ordering::Release);
        }
        SetUnhandledExceptionFilter(Some(on_crash));
        signal(SIGABRT, on_abort as extern "C" fn(c_int) as usize);
        set_terminate(Some(on_terminate));
    }
    // Gone with Wavy-Flo, however Wavy-Flo goes.
    let watching = std::thread::Builder::new().spawn(move || {
        // SAFETY: waiting on the parent process, then ending this one.
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent) {
                WaitForSingleObject(p, INFINITE);
            }
        }
        end_now(0);
    });
    if watching.is_err() {
        return 2;
    }
    let name = wide(pipe);
    loop {
        // SAFETY: a NUL-terminated name.
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                1 << 16,
                1 << 16,
                0,
                None,
            )
        };
        if h.is_invalid() {
            return 2;
        }
        // SAFETY: the pipe just made.
        unsafe {
            if let Err(e) = ConnectNamedPipe(h, None) {
                if e.code() != ERROR_PIPE_CONNECTED.to_hresult() {
                    let _ = CloseHandle(h);
                    continue;
                }
            }
            // Only Wavy-Flo itself.
            let mut client = 0u32;
            if GetNamedPipeClientProcessId(h, &mut client).is_err() || client != parent {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
                continue;
            }
        }
        let raw = h.0 as usize;
        // Plug-ins run on this thread: a stack as large as a program's main
        // thread might give them.
        let spawned = std::thread::Builder::new().stack_size(16 << 20).spawn(move || serve(raw));
        if spawned.is_err() {
            // SAFETY: the pipe just connected, given up.
            unsafe {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
        }
    }
}
