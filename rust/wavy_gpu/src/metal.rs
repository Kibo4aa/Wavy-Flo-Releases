//! Metal, spoken to in OpenGL's words (gl.rs): what an iPad's graphics chip is reached
//! through, and a Mac's.
//!
//! The words are few and used in one way, so this is no OpenGL, only what the engine asks:
//!  * its shaders told again in Metal's language (wavy_core's teller.rs), what they are told
//!    by name kept beside each program and handed over with every drawing;
//!  * a texture drawn into for as long as that is the one drawn into, however often
//!    anything else is said (`Pass`): each time a chip of this kind turns to another, it
//!    carries what it has drawn out to memory and the other's pixels in;
//!  * what is asked for gathered until it is sent (`flush`), each sending numbered, and a
//!    fence the number of one: it is passed once that one is done;
//!  * memory both the processor and the card see, from a store of it: whatever is filled
//!    anew is given other memory while the card still reads the old (`Store`).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::num::NonZeroU32;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send, sel, Encode, Encoding};
use wavy_core::shader::teller::{self, Stage, Told, Tongue, BLOCKS, ENTRY, NUMBERS, TABLES};

#[link(name = "Metal", kind = "framework")]
extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}
extern "C" {
    fn clock_gettime_nsec_np(clock: u32) -> u64;
}

/// One of Metal's objects. All kept here are any thread's to use.
#[derive(Clone)]
struct Object(Retained<AnyObject>);

// SAFETY: a device, a queue, and what a device makes (functions, pipelines, textures,
// buffers) may be used from any thread, as Metal says of them. Encoders and command
// buffers are used on the thread that made them alone.
unsafe impl Send for Object {}
unsafe impl Sync for Object {}

impl std::ops::Deref for Object {
    type Target = AnyObject;
    fn deref(&self) -> &AnyObject {
        &self.0
    }
}

impl Object {
    /// # Safety
    /// `raw` is an object to be let go of once by whoever has this, or none.
    unsafe fn owned(raw: *mut AnyObject) -> Option<Object> {
        unsafe { Retained::from_raw(raw) }.map(Object)
    }
}

fn pooled<T>(work: impl FnOnce() -> T) -> T {
    autoreleasepool(|_| work())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Viewport {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    near: f64,
    far: f64,
}

/// MTLScissorRect.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Box4 {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

/// MTLOrigin, and MTLSize.
#[repr(C)]
#[derive(Clone, Copy)]
struct Three {
    x: usize,
    y: usize,
    z: usize,
}

// SAFETY: as they are laid out in Metal's headers.
unsafe impl Encode for Viewport {
    const ENCODING: Encoding = Encoding::Struct("?", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Box4 {
    const ENCODING: Encoding = Encoding::Struct("?", &[usize::ENCODING, usize::ENCODING, usize::ENCODING, usize::ENCODING]);
}
unsafe impl Encode for Three {
    const ENCODING: Encoding = Encoding::Struct("?", &[usize::ENCODING, usize::ENCODING, usize::ENCODING]);
}

/// NSString of a text.
fn string(text: &str) -> Option<Object> {
    // SAFETY: a string made of so many bytes of UTF-8.
    unsafe {
        let raw: *mut AnyObject = msg_send![class!(NSString), alloc];
        let raw: *mut AnyObject = msg_send![raw, initWithBytes: text.as_ptr().cast::<c_void>(), length: text.len(), encoding: 4usize];
        Object::owned(raw)
    }
}

/// What an object says in words: a string itself, or an error.
///
/// # Safety
/// `object` is a string.
unsafe fn words(object: *const AnyObject) -> String {
    unsafe {
        let Some(object) = object.as_ref() else { return String::new() };
        let text: *const std::ffi::c_char = msg_send![object, UTF8String];
        if text.is_null() { String::new() } else { std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned() }
    }
}

unsafe fn why(error: *const AnyObject) -> String {
    unsafe {
        let Some(error) = error.as_ref() else { return "no reason given".into() };
        let text: *const AnyObject = msg_send![error, localizedDescription];
        words(text)
    }
}

/// Things known by a number, as OpenGL has them: 1 and up.
struct Numbered<T> {
    there: Vec<Option<T>>,
    free: Vec<u32>,
}

impl<T> Default for Numbered<T> {
    fn default() -> Self {
        Numbered { there: Vec::new(), free: Vec::new() }
    }
}

impl<T> Numbered<T> {
    fn add(&mut self, thing: T) -> NonZeroU32 {
        let at = match self.free.pop() {
            Some(at) => {
                self.there[at as usize] = Some(thing);
                at
            }
            None => {
                self.there.push(Some(thing));
                self.there.len() as u32 - 1
            }
        };
        NonZeroU32::new(at + 1).unwrap_or(NonZeroU32::MIN)
    }
    fn get(&self, number: u32) -> Option<&T> {
        self.there.get((number as usize).wrapping_sub(1))?.as_ref()
    }
    fn get_mut(&mut self, number: u32) -> Option<&mut T> {
        self.there.get_mut((number as usize).wrapping_sub(1))?.as_mut()
    }
    fn remove(&mut self, number: u32) -> Option<T> {
        let gone = self.there.get_mut((number as usize).wrapping_sub(1))?.take();
        if gone.is_some() {
            self.free.push(number - 1);
        }
        gone
    }
}

// ---- programs -------------------------------------------------------------------------

/// A shader: its text, and what that came to.
struct Made {
    stage: Stage,
    text: String,
    came: Option<Result<(Object, Arc<Told>), String>>,
}

/// Where something a program is told by name goes: in the numbers of its vertices' shader
/// and of its pixels', or the unit one of their textures or tables is read from.
#[derive(Clone, Copy, Debug)]
enum Goes {
    Numbers { at: [Option<usize>; 2], cells: usize, stride: usize, many: usize },
    Picture([Option<usize>; 2]),
    Table([Option<usize>; 2]),
}

/// How what is drawn is put on what is there: OpenGL's words for it.
type Blending = Option<(u32, [u32; 4])>;

#[derive(Default)]
struct Attached {
    shaders: [Option<(Object, Arc<Told>)>; 2],
}

struct Program {
    /// No other has it, nor ever will: another may come to lie where this one lay.
    serial: u64,
    functions: [Object; 2],
    told: [Arc<Told>; 2],
    places: Vec<(String, Goes)>,
    /// Pixels it draws over may keep what they were (it may leave some out).
    leaves: bool,
    said: Mutex<Said>,
    /// Itself, for each kind of texture it draws into and each way it is put there.
    lines: Mutex<HashMap<(u32, Blending), Option<Object>>>,
}

/// What a program was told, and how often: whoever has told the card the last knows it
/// has all.
struct Said {
    numbers: [Vec<u8>; 2],
    pictures: [Vec<u32>; 2],
    tables: [Vec<u32>; 2],
    blocks: [Vec<u32>; 2],
    times: u64,
}

enum Linking {
    Yet(Attached),
    Done(Arc<Program>),
    Failed(String),
}

/// What both of the card's threads have.
struct Shared {
    device: Object,
    name: String,
    shaders: Mutex<Numbered<Made>>,
    programs: Mutex<Numbered<Linking>>,
    error: AtomicU32,
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// OpenGL's word for a wrong kind of thing asked for, and for want of memory.
const INVALID: u32 = 0x0502;
const NO_MEMORY: u32 = 0x0505;

impl Shared {
    fn wrong(&self, what: u32) {
        let _ = self.error.compare_exchange(0, what, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// The function a shader in Metal's language comes to.
    fn function(&self, text: &str) -> Result<Object, String> {
        pooled(|| {
            // SAFETY: calls as Metal's headers have them; what is made is kept.
            unsafe {
                let options = Object::owned(msg_send![class!(MTLCompileOptions), new]).ok_or("no options")?;
                let _: () = msg_send![&*options, setLanguageVersion: LANGUAGE];
                let knows: Bool = msg_send![&*options, respondsToSelector: sel!(setMathMode:)];
                if knows.as_bool() {
                    let _: () = msg_send![&*options, setMathMode: MATH];
                } else {
                    let _: () = msg_send![&*options, setFastMathEnabled: Bool::NO];
                }
                let text = string(text).ok_or("no text")?;
                let mut error: *mut AnyObject = null_mut();
                let library: *mut AnyObject = msg_send![&*self.device, newLibraryWithSource: &*text, options: &*options, error: &mut error as *mut *mut AnyObject];
                let library = Object::owned(library).ok_or_else(|| why(error))?;
                let name = string(ENTRY).ok_or("no name")?;
                Object::owned(msg_send![&*library, newFunctionWithName: &*name]).ok_or_else(|| "no such function".to_string())
            }
        })
    }

    fn compiled(&self, stage: Stage, text: &str) -> Result<(Object, Arc<Told>), String> {
        // (An effect's is in the host's wrapper: any but ours.)
        let ours = !text.contains("wavyEffect");
        let told = teller::told(Tongue::Metal, text, stage, &crate::gl::rows, ours)?;
        let function = self.function(&told.text)?;
        Ok((function, Arc::new(told)))
    }

    fn linked(attached: Attached) -> Result<Program, String> {
        let [Some((vertex, before)), Some((fragment, after))] = attached.shaders else { return Err("a program of a vertex and a fragment shader is needed".into()) };
        let told = [before, after];
        let mut places: Vec<(String, Goes)> = Vec::new();
        for (stage, told) in told.iter().enumerate() {
            for p in &told.plain {
                match places.iter_mut().find(|(name, _)| *name == p.name) {
                    Some((_, Goes::Numbers { at, .. })) => at[stage] = Some(p.at),
                    _ => {
                        let mut at = [None; 2];
                        at[stage] = Some(p.at);
                        places.push((p.name.clone(), Goes::Numbers { at, cells: p.cells, stride: p.stride, many: p.many }));
                    }
                }
            }
            for (slot, name) in told.pictures.iter().enumerate() {
                match places.iter_mut().find(|(known, _)| known == name) {
                    Some((_, Goes::Picture(at))) => at[stage] = Some(slot),
                    _ => {
                        let mut at = [None; 2];
                        at[stage] = Some(slot);
                        places.push((name.clone(), Goes::Picture(at)));
                    }
                }
            }
            for (slot, (name, _)) in told.tables.iter().enumerate() {
                match places.iter_mut().find(|(known, _)| known == name) {
                    Some((_, Goes::Table(at))) => at[stage] = Some(slot),
                    _ => {
                        let mut at = [None; 2];
                        at[stage] = Some(slot);
                        places.push((name.clone(), Goes::Table(at)));
                    }
                }
            }
        }
        let said = Said {
            numbers: told.each_ref().map(|t| vec![0; t.size]),
            pictures: told.each_ref().map(|t| vec![0; t.pictures.len()]),
            tables: told.each_ref().map(|t| vec![0; t.tables.len()]),
            blocks: told.each_ref().map(|t| vec![0; t.blocks.len()]),
            times: 0,
        };
        let leaves = told[1].text.contains("discard_fragment()");
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        Ok(Program { serial, functions: [vertex, fragment], told, places, leaves, said: Mutex::new(said), lines: Mutex::new(HashMap::new()) })
    }

    fn program(&self, number: u32) -> Option<Arc<Program>> {
        match locked(&self.programs).get(number)? {
            Linking::Done(program) => Some(program.clone()),
            _ => None,
        }
    }

    /// A program as it draws into textures of a kind (OpenGL's word for it), put there
    /// so: made once.
    fn line(&self, program: &Program, kind: u32, blending: Blending) -> Result<Object, String> {
        if let Some(there) = locked(&program.lines).get(&(kind, blending)) {
            return there.clone().ok_or_else(|| "refused before".into());
        }
        let made = self.make_line(program, kind, blending);
        locked(&program.lines).insert((kind, blending), made.as_ref().ok().cloned());
        made
    }

    fn make_line(&self, program: &Program, kind: u32, blending: Blending) -> Result<Object, String> {
        let format = format_of(kind).ok_or("a kind of texture nothing is drawn into")?.0;
        pooled(|| {
            // SAFETY: calls as Metal's headers have them; what is made is kept.
            unsafe {
                let wanted = Object::owned(msg_send![class!(MTLRenderPipelineDescriptor), new]).ok_or("no pipeline")?;
                let _: () = msg_send![&*wanted, setVertexFunction: &*program.functions[0]];
                let _: () = msg_send![&*wanted, setFragmentFunction: &*program.functions[1]];
                let all: *mut AnyObject = msg_send![&*wanted, colorAttachments];
                let colour: *mut AnyObject = msg_send![all, objectAtIndexedSubscript: 0usize];
                let _: () = msg_send![colour, setPixelFormat: format];
                if let Some((how, by)) = blending {
                    let how = operation(how).ok_or("a way of putting pictures together that is not known")?;
                    let [ours, theirs, our_alpha, their_alpha] = by.map(factor);
                    let _: () = msg_send![colour, setBlendingEnabled: Bool::YES];
                    let _: () = msg_send![colour, setRgbBlendOperation: how];
                    let _: () = msg_send![colour, setAlphaBlendOperation: how];
                    let _: () = msg_send![colour, setSourceRGBBlendFactor: ours];
                    let _: () = msg_send![colour, setDestinationRGBBlendFactor: theirs];
                    let _: () = msg_send![colour, setSourceAlphaBlendFactor: our_alpha];
                    let _: () = msg_send![colour, setDestinationAlphaBlendFactor: their_alpha];
                }
                let mut error: *mut AnyObject = null_mut();
                let made: *mut AnyObject = msg_send![&*self.device, newRenderPipelineStateWithDescriptor: &*wanted, error: &mut error as *mut *mut AnyObject];
                Object::owned(made).ok_or_else(|| why(error))
            }
        })
    }
}

/// MTLLanguageVersion2_2: all that is said here is in it, and of what comes with each
/// later one there is more to read through -- an effect is taken in 9 ms, in 73 by the
/// language of today (macOS 15).
const LANGUAGE: usize = 2 << 16 | 2;

/// MTLMathModeRelaxed: sums put in another order where that is less work, what is not a
/// number still one. An effect's picture is by it what Apple's OpenGL makes of the same
/// shader, most of them to the bit (measured: `card_pictures_kept` in wavy_render's
/// shader_check.rs), at two thirds of the time.
const MATH: isize = 1;

/// A kind of texture in OpenGL's word and in Metal's, and the bytes of a pixel of it.
fn format_of(kind: u32) -> Option<(usize, usize)> {
    Some(match kind {
        glow::RGBA32F => (125, 16),
        glow::RGBA16F => (115, 8),
        glow::RGBA8 => (70, 4),
        glow::RGBA8UI => (73, 4),
        glow::R32F => (55, 4),
        glow::R8 => (10, 1),
        _ => return None,
    })
}

/// MTLBlendOperation.
fn operation(how: u32) -> Option<usize> {
    Some(match how {
        glow::FUNC_ADD => 0,
        glow::FUNC_SUBTRACT => 1,
        glow::FUNC_REVERSE_SUBTRACT => 2,
        glow::MIN => 3,
        glow::MAX => 4,
        _ => return None,
    })
}

/// MTLBlendFactor.
fn factor(by: u32) -> usize {
    match by {
        glow::ZERO => 0,
        glow::SRC_COLOR => 2,
        glow::ONE_MINUS_SRC_COLOR => 3,
        glow::SRC_ALPHA => 4,
        glow::ONE_MINUS_SRC_ALPHA => 5,
        glow::DST_COLOR => 6,
        glow::ONE_MINUS_DST_COLOR => 7,
        glow::DST_ALPHA => 8,
        glow::ONE_MINUS_DST_ALPHA => 9,
        glow::SRC1_COLOR => 15,
        glow::ONE_MINUS_SRC1_COLOR => 16,
        glow::SRC1_ALPHA => 17,
        glow::ONE_MINUS_SRC1_ALPHA => 18,
        _ => 1,
    }
}

// ---- what has been sent, and what has been done ----------------------------------------

/// What was sent last, by whichever thread.
static LAST: Mutex<Option<(Arc<Done>, u64)>> = Mutex::new(None);

/// All that was sent done, waited for as long as `most`.
pub(crate) fn settle(most: Duration) {
    let last = locked(&LAST).take();
    if let Some((done, number)) = last {
        done.wait(number, Some(most));
    }
}

/// The sendings the card is done with.
#[derive(Default)]
struct Done {
    at: Mutex<Passed>,
    came: Condvar,
}

#[derive(Default)]
struct Passed {
    number: u64,
    /// When the last of them were begun and ended, in seconds of the system's clock.
    times: VecDeque<(u64, f64, f64)>,
    wrong: Wrong,
}

/// From the first sending the card did not do as it was asked to the last that may be made
/// of what that one drew -- not known until whoever asks is told of it, and begins anew.
#[derive(Default)]
struct Wrong {
    from: u64,
    to: Option<u64>,
    why: Option<String>,
}

impl Wrong {
    fn went(&mut self, number: u64, why: String) {
        self.from = if self.from == 0 { number } else { self.from.min(number) };
        // (One of those told of already is one of them still.)
        if self.to.is_none_or(|to| number > to) {
            (self.to, self.why) = (None, Some(why));
        }
    }

    /// Whether what that sending wrote is not to be trusted.
    fn has(&self, number: u64) -> bool {
        self.from > 0 && number >= self.from && self.to.is_none_or(|to| number <= to)
    }
}

/// What a test's shader is told by that the card is to fail in.
#[cfg(test)]
pub(crate) const FAILS: &str = "wavyFails";

/// How many sendings' times are remembered: more than are ever asked for later.
const REMEMBERED: usize = 1024;

impl Done {
    fn passed(&self, number: u64) -> bool {
        locked(&self.at).number >= number
    }

    /// Whether that sending is done, waited for as long as `most`.
    fn wait(&self, number: u64, most: Option<Duration>) -> bool {
        let until = most.map(|most| Instant::now() + most);
        let mut at = locked(&self.at);
        while at.number < number {
            let left = match until {
                Some(until) => match until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
                    Some(left) => left,
                    None => return false,
                },
                None => Duration::from_secs(1),
            };
            at = self.came.wait_timeout(at, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }
}

/// Memory both the processor and the card see.
struct Store {
    object: Object,
    room: usize,
    at: *mut u8,
    /// The last sending the card reads it in or writes it, and the last it writes it in.
    used: u64,
    written: u64,
}

/// Memory done with, kept for the next. (A store's address is the thread's that has it.)
#[derive(Default)]
struct Stores {
    /// Up to a megabyte each, by the power of two they are of, in the order they were done
    /// with: the first of them is the first the card is done with too.
    small: [VecDeque<Store>; SMALL],
    large: Vec<Store>,
    bytes: usize,
}

/// A page, the least the system gives; and how many powers of two there are from it to a
/// megabyte.
const PAGE: usize = 1 << 14;
const SMALL: usize = 7;

/// No more bytes than that are kept.
const SPARE: usize = 64 << 20;

/// Which of the small ones as many bytes take, where they do.
fn small(bytes: usize) -> Option<usize> {
    let which = (bytes.max(PAGE).next_power_of_two() / PAGE).trailing_zeros() as usize;
    (which < SMALL).then_some(which)
}

impl Stores {
    fn take(&mut self, shared: &Shared, done: &Done, bytes: usize) -> Option<Store> {
        let passed = locked(&done.at).number;
        let there = match small(bytes) {
            Some(which) => {
                let first = self.small[which].front().is_some_and(|s| s.used <= passed);
                if first { self.small[which].pop_front() } else { None }
            }
            None => {
                let fits = |s: &Store| s.used <= passed && s.room >= bytes && s.room / 4 <= bytes;
                let best = self.large.iter().enumerate().filter(|(_, s)| fits(s)).min_by_key(|(_, s)| s.room).map(|(at, _)| at);
                best.map(|at| self.large.swap_remove(at))
            }
        };
        if let Some(store) = there {
            self.bytes -= store.room;
            return Some(store);
        }
        let room = small(bytes).map_or_else(|| bytes.next_multiple_of(1 << 20), |which| PAGE << which);
        // SAFETY: shared memory (options 0) of that size, its address asked of it.
        unsafe {
            let object = Object::owned(msg_send![&*shared.device, newBufferWithLength: room, options: 0usize])?;
            let at: *mut c_void = msg_send![&*object, contents];
            (!at.is_null()).then_some(Store { object, room, at: at.cast(), used: 0, written: 0 })
        }
    }

    fn give_back(&mut self, store: Store) {
        self.bytes += store.room;
        match small(store.room) {
            Some(which) => self.small[which].push_back(store),
            None => self.large.push(store),
        }
        // (The card holds on to what it still reads by itself.)
        while self.bytes > SPARE {
            let gone = if self.large.is_empty() { self.small.iter_mut().rev().find_map(VecDeque::pop_front) } else { Some(self.large.remove(0)) };
            let Some(gone) = gone else { break };
            self.bytes -= gone.room;
        }
    }
}

// ---- what the thread that draws has ----------------------------------------------------

struct Texture {
    object: Object,
    kind: u32,
    pixel: usize,
    size: (i32, i32),
}

/// A texture's number: nothing yet, pixels, or the rows of a buffer.
enum Surface {
    Nothing,
    Pixels(Texture),
    Rows(u32),
}

/// One texture drawn into, and what the card was last told while it is.
struct Pass {
    encoder: Object,
    target: u32,
    /// So much of that, from its first pixel on: what lies past it is not kept.
    part: (i32, i32),
    line: *const AnyObject,
    viewport: [i32; 4],
    scissor: Option<Box4>,
    told: (u64, u64),
    pictures: [Vec<u32>; 2],
    /// By their place: a buffer, where it was begun in it, and what it held then.
    buffers: [HashMap<usize, (u32, usize, *const AnyObject)>; 2],
}

enum Encoder {
    None,
    Pass(Pass),
    Copies(Object),
}

impl Drop for Encoder {
    /// Ended, whatever becomes of it: Metal ends the program for one that is not.
    fn drop(&mut self) {
        if let Encoder::Pass(Pass { encoder, .. }) | Encoder::Copies(encoder) = self {
            // SAFETY: begun on this thread, ended once.
            pooled(|| unsafe {
                let _: () = msg_send![&**encoder, endEncoding];
            });
        }
    }
}

/// A sending being gathered.
struct Gathering {
    encoder: Encoder,
    buffer: Object,
    /// Taken for one the card fails in: a test's own.
    fails: bool,
}

/// What a clock is to tell: how long sendings took, or when the last before it was done.
#[derive(Clone, Copy, Default)]
enum Clock {
    #[default]
    Unset,
    Took {
        from: u64,
        to: u64,
    },
    At {
        after: u64,
        asked: u64,
    },
}

#[derive(Default)]
struct State {
    textures: Numbered<Surface>,
    buffers: Numbered<Option<Store>>,
    frames: Numbered<u32>,
    clocks: Numbered<Clock>,
    stores: Stores,
    gathering: Option<Gathering>,
    /// The number of the last sending.
    sent: u64,
    program: Option<(u32, Arc<Program>)>,
    unit: usize,
    pictures: [u32; 16],
    tables: [u32; 16],
    pack: u32,
    unpack: u32,
    rows: u32,
    uniforms: u32,
    /// What the blocks of uniforms are read from: a buffer, and from where in it.
    blocks: [(u32, usize); 4],
    frame: u32,
    /// No more of it than so much is drawn into (Gl::only).
    only: Option<(i32, i32)>,
    viewport: [i32; 4],
    scissor: [i32; 4],
    scissors: bool,
    blends: bool,
    equation: u32,
    factors: [u32; 4],
    clear: [f32; 4],
    /// The clock that runs, and the sending it began with.
    timed: Option<(u32, u64)>,
    /// MTLRenderPassDescriptor, used again and again.
    wanted: Option<Object>,
}

pub(crate) struct Metal {
    shared: Arc<Shared>,
    queue: Object,
    done: Arc<Done>,
    /// The program that makes a part of a texture one colour.
    clearing: Option<(Arc<Program>, usize)>,
    version: glow::Version,
    state: RefCell<State>,
}

/// A second one for another thread: what the first makes is its too.
pub(crate) struct Spare(Arc<Shared>);

impl Spare {
    pub(crate) fn take_up(self) -> Result<Metal, String> {
        Metal::new(self.0)
    }
}

const PLAIN: &str = "#version 330 core\nuniform vec4 colour;\nout vec4 result;\nvoid main() { result = colour; }";

/// The card, where the system has one that Metal reaches.
pub(crate) fn make() -> Result<(Metal, Spare), String> {
    let shared = pooled(|| {
        // SAFETY: gives a device to be let go of, or none.
        let device = unsafe { Object::owned(MTLCreateSystemDefaultDevice()) }.ok_or("no card for Metal")?;
        let name = unsafe {
            let name: *const AnyObject = msg_send![&*device, name];
            words(name)
        };
        Ok::<_, String>(Shared { device, name, shaders: Mutex::default(), programs: Mutex::default(), error: AtomicU32::new(0) })
    })?;
    let shared = Arc::new(shared);
    let mut metal = Metal::new(shared.clone())?;
    let plain = Shared::linked(Attached { shaders: [Some(shared.compiled(Stage::Vertex, crate::VERTEX)?), Some(shared.compiled(Stage::Fragment, PLAIN)?)] })?;
    metal.clearing = Some((Arc::new(plain), 0));
    Ok((metal, Spare(shared)))
}

impl Metal {
    fn new(shared: Arc<Shared>) -> Result<Metal, String> {
        // SAFETY: a queue of the device's, to be let go of. (So many may be under way that
        // nobody is held up asking for another.)
        let queue = unsafe { Object::owned(msg_send![&*shared.device, newCommandQueueWithMaxCommandBufferCount: 256usize]) }.ok_or("no queue for the card")?;
        let version = glow::Version { major: 4, minor: 2, is_embedded: false, revision: None, vendor_info: String::new() };
        let state = State { equation: glow::FUNC_ADD, factors: [glow::ONE, glow::ZERO, glow::ONE, glow::ZERO], ..State::default() };
        Ok(Metal { shared, queue, done: Arc::default(), clearing: None, version, state: RefCell::new(state) })
    }

    pub(crate) fn version(&self) -> &glow::Version {
        &self.version
    }

    pub(crate) fn has_room(&self) -> Option<usize> {
        // SAFETY: numbers asked of the device.
        let (most, now): (u64, usize) = unsafe { (msg_send![&*self.shared.device, recommendedMaxWorkingSetSize], msg_send![&*self.shared.device, currentAllocatedSize]) };
        usize::try_from(most).ok().filter(|&most| most > 0).map(|most| most.saturating_sub(now))
    }

    pub(crate) fn ready(&self, program: glow::Program, kinds: &[u32]) -> Result<(), String> {
        let program = self.shared.program(program.0.get()).ok_or("no program")?;
        kinds.iter().try_for_each(|&kind| self.shared.line(&program, kind, None).map(drop))
    }

    pub(crate) fn rest(&self) {
        let mut state = self.state.borrow_mut();
        state.stores = Stores::default();
    }

    pub(crate) fn failed(&self) -> Option<String> {
        let state = self.state.borrow();
        let mut at = locked(&self.done.at);
        let why = at.wrong.why.take()?;
        at.wrong.to = Some(if state.gathering.is_some() { state.next() } else { state.sent });
        Some(why)
    }
}

impl State {
    /// The sending being gathered, begun where there is none.
    fn gathered(&mut self, metal: &Metal) -> Option<&mut Gathering> {
        if self.gathering.is_none() {
            let buffer: Option<Retained<AnyObject>> = pooled(|| unsafe { msg_send![&*metal.queue, commandBuffer] });
            self.gathering = Some(Gathering { buffer: Object(buffer?), encoder: Encoder::None, fails: false });
        }
        self.gathering.as_mut()
    }

    /// The number of the sending what is asked now goes with.
    fn next(&self) -> u64 {
        self.sent + 1
    }

    /// What is drawn or copied just now ended: something else follows.
    fn end(&mut self) {
        if let Some(gathering) = &mut self.gathering {
            gathering.encoder = Encoder::None;
        }
    }

    /// What was gathered sent off, if anything was.
    fn send(&mut self, metal: &Metal) {
        self.end();
        let Some(Gathering { buffer, fails, .. }) = self.gathering.take() else { return };
        self.sent += 1;
        let (number, done) = (self.sent, metal.done.clone());
        let ended = RcBlock::new(move |buffer: *mut AnyObject| {
            // SAFETY: the sending that is done, as it hands itself over.
            let (status, from, to): (usize, f64, f64) = unsafe { (msg_send![buffer, status], msg_send![buffer, GPUStartTime], msg_send![buffer, GPUEndTime]) };
            let mut at = locked(&done.at);
            if status == 5 || fails {
                // SAFETY: as above.
                let why = pooled(|| unsafe {
                    let error: *const AnyObject = msg_send![buffer, error];
                    why(error)
                });
                at.wrong.went(number, why);
            }
            at.number = at.number.max(number);
            at.times.push_back((number, from, to));
            if at.times.len() > REMEMBERED {
                at.times.pop_front();
            }
            drop(at);
            done.came.notify_all();
        });
        // SAFETY: the block is copied by whoever keeps it.
        pooled(|| unsafe {
            let _: () = msg_send![&*buffer, addCompletedHandler: &*ended];
            let _: () = msg_send![&*buffer, commit];
        });
        *locked(&LAST) = Some((metal.done.clone(), number));
    }

    /// What copies between textures and buffers.
    fn copies(&mut self, metal: &Metal) -> Option<Object> {
        if let Some(Gathering { encoder: Encoder::Copies(encoder), .. }) = &self.gathering {
            return Some(encoder.clone());
        }
        self.end();
        let gathering = self.gathered(metal)?;
        let encoder: Option<Retained<AnyObject>> = pooled(|| unsafe { msg_send![&*gathering.buffer, blitCommandEncoder] });
        let encoder = Object(encoder?);
        gathering.encoder = Encoder::Copies(encoder.clone());
        Some(encoder)
    }

    fn pixels(&self, texture: u32) -> Option<&Texture> {
        match self.textures.get(texture)? {
            Surface::Pixels(t) => Some(t),
            _ => None,
        }
    }

    /// What is drawn into now: the texture of the framebuffer that is bound.
    fn target(&self) -> Option<(u32, &Texture)> {
        let texture = *self.frames.get(self.frame)?;
        Some((texture, self.pixels(texture)?))
    }

    /// Whether that is drawn into already.
    fn within(&self, target: u32) -> bool {
        matches!(&self.gathering, Some(Gathering { encoder: Encoder::Pass(pass), .. }) if pass.target == target)
    }

    /// How much of the bound texture, so large, is drawn into.
    fn part(&self, (width, height): (i32, i32)) -> (i32, i32) {
        self.only.map_or((width, height), |(w, h)| (w.clamp(1, width), h.clamp(1, height)))
    }

    /// So much of the bound texture drawn into from now on, what is in it kept, made one
    /// colour, or not cared for as all of it is drawn over.
    fn begin(&mut self, metal: &Metal, load: Load, part: (i32, i32)) -> Option<()> {
        let (target, texture) = self.target()?;
        let object = texture.object.clone();
        self.end();
        if self.wanted.is_none() {
            // SAFETY: a description to be let go of.
            self.wanted = unsafe { Object::owned(msg_send![class!(MTLRenderPassDescriptor), new]) };
        }
        let wanted = self.wanted.clone()?;
        let clear = self.clear;
        let gathering = self.gathered(metal)?;
        // SAFETY: calls as Metal's headers have them.
        let encoder: Option<Retained<AnyObject>> = pooled(|| unsafe {
            let all: *mut AnyObject = msg_send![&*wanted, colorAttachments];
            let colour: *mut AnyObject = msg_send![all, objectAtIndexedSubscript: 0usize];
            let _: () = msg_send![colour, setTexture: &*object];
            let _: () = msg_send![colour, setLoadAction: load as usize];
            let _: () = msg_send![colour, setStoreAction: 1usize];
            let _: () = msg_send![&*wanted, setRenderTargetWidth: part.0 as usize];
            let _: () = msg_send![&*wanted, setRenderTargetHeight: part.1 as usize];
            if load == Load::Clear {
                let _: () = msg_send![colour, setClearColor: Colour(clear.map(f64::from))];
            }
            let encoder = msg_send![&*gathering.buffer, renderCommandEncoderWithDescriptor: &*wanted];
            // (Not held on to by what only describes it.)
            let _: () = msg_send![colour, setTexture: null_mut::<AnyObject>()];
            encoder
        });
        gathering.encoder = Encoder::Pass(Pass {
            encoder: Object(encoder?),
            target,
            part,
            line: std::ptr::null(),
            viewport: [-1; 4],
            scissor: None,
            told: (0, 0),
            pictures: Default::default(),
            buffers: Default::default(),
        });
        Some(())
    }

    /// The part of the target that may be drawn into, where any may.
    fn may(&self, size: (i32, i32)) -> Option<Box4> {
        let whole = [0, 0, size.0, size.1];
        let [x, y, w, h] = if self.scissors { self.scissor } else { whole };
        let (left, top) = (x.clamp(0, size.0), y.clamp(0, size.1));
        let (right, bottom) = (x.saturating_add(w).clamp(0, size.0), y.saturating_add(h).clamp(0, size.1));
        (right > left && bottom > top).then_some(Box4 { x: left as usize, y: top as usize, width: (right - left) as usize, height: (bottom - top) as usize })
    }

    fn draw(&mut self, metal: &Metal, program: &Arc<Program>, blending: Blending, (kind, first, count, many): (u32, i32, i32, i32)) -> Option<()> {
        if count <= 0 || many <= 0 {
            return None;
        }
        let (target, texture) = self.target()?;
        let (inner, size) = (texture.kind, self.part(texture.size));
        let may = self.may(size)?;
        let line = match metal.shared.line(program, inner, blending) {
            Ok(line) => line,
            Err(_) => {
                metal.shared.wrong(INVALID);
                return None;
            }
        };
        if !matches!(&self.gathering, Some(Gathering { encoder: Encoder::Pass(pass), .. }) if pass.target == target && pass.part == size) {
            let whole = may == (Box4 { x: 0, y: 0, width: size.0 as usize, height: size.1 as usize }) && self.viewport == [0, 0, size.0, size.1];
            let all_over = whole && blending.is_none() && !program.leaves && (kind, first, count) == (glow::TRIANGLES, 0, 3);
            self.begin(metal, if all_over { Load::Whatever } else { Load::Keep }, size)?;
        }
        #[cfg(test)]
        if let Some(gathering) = &mut self.gathering {
            gathering.fails |= program.places.iter().any(|(name, _)| name == FAILS);
        }
        let (viewport, number) = (self.viewport, self.next());
        let State { gathering, textures, buffers, pictures, tables, blocks, stores, .. } = self;
        let Some(Gathering { encoder: Encoder::Pass(pass), .. }) = gathering else { return None };
        let encoder = pass.encoder.clone();
        // SAFETY: calls as Metal's headers have them, with objects of its own that whoever
        // is told of them keeps.
        pooled(|| unsafe {
            if pass.line != &raw const *line {
                pass.line = &raw const *line;
                let _: () = msg_send![&*encoder, setRenderPipelineState: &*line];
            }
            if pass.viewport != viewport {
                pass.viewport = viewport;
                let [x, y, width, height] = viewport.map(f64::from);
                let _: () = msg_send![&*encoder, setViewport: Viewport { x, y, width, height, near: 0.0, far: 1.0 }];
            }
            if pass.scissor != Some(may) {
                pass.scissor = Some(may);
                let _: () = msg_send![&*encoder, setScissorRect: may];
            }
            let said = locked(&program.said);
            let new = pass.told != (program.serial, said.times);
            pass.told = (program.serial, said.times);
            for stage in 0..2 {
                let numbers = &said.numbers[stage];
                if new && !numbers.is_empty() {
                    if numbers.len() <= 4096 {
                        let at = numbers.as_ptr().cast::<c_void>();
                        if stage == 0 {
                            let _: () = msg_send![&*encoder, setVertexBytes: at, length: numbers.len(), atIndex: NUMBERS];
                        } else {
                            let _: () = msg_send![&*encoder, setFragmentBytes: at, length: numbers.len(), atIndex: NUMBERS];
                        }
                    } else if let Some(mut store) = stores.take(&metal.shared, &metal.done, numbers.len()) {
                        std::ptr::copy_nonoverlapping(numbers.as_ptr(), store.at, numbers.len());
                        store.used = number;
                        give(&encoder, stage, &store.object, 0, NUMBERS);
                        stores.give_back(store);
                    }
                    pass.buffers[stage].remove(&NUMBERS);
                }
                for (slot, &unit) in said.pictures[stage].iter().enumerate() {
                    let which = pictures.get(unit as usize).copied().unwrap_or(0);
                    let known = &mut pass.pictures[stage];
                    if known.get(slot) == Some(&which) {
                        continue;
                    }
                    known.resize(known.len().max(slot + 1), 0);
                    known[slot] = which;
                    let object = match textures.get(which) {
                        Some(Surface::Pixels(t)) => &raw const *t.object,
                        _ => std::ptr::null(),
                    };
                    if stage == 0 {
                        let _: () = msg_send![&*encoder, setVertexTexture: object, atIndex: slot];
                    } else {
                        let _: () = msg_send![&*encoder, setFragmentTexture: object, atIndex: slot];
                    }
                }
                let of_tables = said.tables[stage].iter().enumerate().map(|(slot, &unit)| {
                    let which = match textures.get(tables.get(unit as usize).copied().unwrap_or(0)) {
                        Some(Surface::Rows(buffer)) => *buffer,
                        _ => 0,
                    };
                    (TABLES + slot, which, 0)
                });
                let of_blocks = said.blocks[stage].iter().enumerate().map(|(slot, &binding)| {
                    let (which, from) = blocks.get(binding as usize).copied().unwrap_or_default();
                    (BLOCKS + slot, which, from)
                });
                for (place, which, from) in of_tables.chain(of_blocks) {
                    let Some(Some(store)) = buffers.get_mut(which) else { continue };
                    store.used = number;
                    let now = (which, from, &raw const *store.object);
                    if pass.buffers[stage].insert(place, now) != Some(now) {
                        give(&encoder, stage, &store.object, from, place);
                    }
                }
            }
            drop(said);
            let kind: usize = if kind == glow::TRIANGLE_STRIP { 4 } else { 3 };
            let _: () = msg_send![&*encoder, drawPrimitives: kind, vertexStart: first as usize, vertexCount: count as usize, instanceCount: many as usize];
        });
        Some(())
    }

    fn blending(&self) -> Blending {
        // (Of the least and the most no part is taken: they are what they are.)
        self.blends.then(|| if matches!(self.equation, glow::MIN | glow::MAX) { (self.equation, [glow::ONE; 4]) } else { (self.equation, self.factors) })
    }

    /// The buffer bound to be this.
    fn bound(&mut self, target: u32) -> Option<&mut u32> {
        Some(match target {
            glow::PIXEL_PACK_BUFFER => &mut self.pack,
            glow::PIXEL_UNPACK_BUFFER => &mut self.unpack,
            glow::TEXTURE_BUFFER => &mut self.rows,
            glow::UNIFORM_BUFFER => &mut self.uniforms,
            _ => return None,
        })
    }

    /// Other memory for the buffer that is bound: what the card still reads is left to it.
    fn anew(&mut self, metal: &Metal, target: u32, bytes: usize) -> Option<*mut u8> {
        let which = *self.bound(target)?;
        let made = self.stores.take(&metal.shared, &metal.done, bytes);
        if made.is_none() {
            metal.shared.wrong(NO_MEMORY);
        }
        let place = self.buffers.get_mut(which)?;
        let old = std::mem::replace(place, made);
        let at = place.as_ref().map(|store| store.at);
        if let Some(old) = old {
            self.stores.give_back(old);
        }
        at
    }
}

/// A buffer for the vertices' or the pixels' shader to read.
///
/// # Safety
/// `encoder` is one that draws, on its thread.
unsafe fn give(encoder: &AnyObject, stage: usize, object: &AnyObject, from: usize, place: usize) {
    unsafe {
        if stage == 0 {
            let _: () = msg_send![encoder, setVertexBuffer: object, offset: from, atIndex: place];
        } else {
            let _: () = msg_send![encoder, setFragmentBuffer: object, offset: from, atIndex: place];
        }
    }
}

/// MTLLoadAction.
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Whatever = 0,
    Keep = 1,
    Clear = 2,
}

/// MTLClearColor.
#[repr(C)]
#[derive(Clone, Copy)]
struct Colour([f64; 4]);

// SAFETY: four doubles, as Metal's header has it.
unsafe impl Encode for Colour {
    const ENCODING: Encoding = Encoding::Struct("?", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]);
}

// ---- OpenGL's words --------------------------------------------------------------------

#[allow(clippy::too_many_arguments, clippy::unused_self)]
impl Metal {
    pub(crate) unsafe fn create_shader(&self, kind: u32) -> Result<glow::Shader, String> {
        let stage = match kind {
            glow::VERTEX_SHADER => Stage::Vertex,
            glow::FRAGMENT_SHADER => Stage::Fragment,
            _ => return Err("a kind of shader that is not known".into()),
        };
        Ok(glow::NativeShader(locked(&self.shared.shaders).add(Made { stage, text: String::new(), came: None })))
    }

    pub(crate) unsafe fn shader_source(&self, shader: glow::Shader, text: &str) {
        if let Some(made) = locked(&self.shared.shaders).get_mut(shader.0.get()) {
            text.clone_into(&mut made.text);
        }
    }

    pub(crate) unsafe fn compile_shader(&self, shader: glow::Shader) {
        let given = locked(&self.shared.shaders).get(shader.0.get()).map(|made| (made.stage, made.text.clone()));
        let Some((stage, text)) = given else { return };
        // (Nobody is kept from theirs meanwhile: it takes long.)
        let came = self.shared.compiled(stage, &text);
        if let Some(made) = locked(&self.shared.shaders).get_mut(shader.0.get()) {
            made.came = Some(came);
        }
    }

    pub(crate) unsafe fn get_shader_compile_status(&self, shader: glow::Shader) -> bool {
        matches!(locked(&self.shared.shaders).get(shader.0.get()), Some(Made { came: Some(Ok(_)), .. }))
    }

    pub(crate) unsafe fn get_shader_info_log(&self, shader: glow::Shader) -> String {
        match locked(&self.shared.shaders).get(shader.0.get()) {
            Some(Made { came: Some(Err(why)), .. }) => why.clone(),
            _ => String::new(),
        }
    }

    pub(crate) unsafe fn delete_shader(&self, shader: glow::Shader) {
        locked(&self.shared.shaders).remove(shader.0.get());
    }

    pub(crate) unsafe fn create_program(&self) -> Result<glow::Program, String> {
        Ok(glow::NativeProgram(locked(&self.shared.programs).add(Linking::Yet(Attached::default()))))
    }

    pub(crate) unsafe fn attach_shader(&self, program: glow::Program, shader: glow::Shader) {
        let made = match locked(&self.shared.shaders).get(shader.0.get()) {
            Some(Made { stage, came: Some(Ok(made)), .. }) => (*stage, made.clone()),
            _ => return,
        };
        if let Some(Linking::Yet(attached)) = locked(&self.shared.programs).get_mut(program.0.get()) {
            attached.shaders[usize::from(made.0 == Stage::Fragment)] = Some(made.1);
        }
    }

    pub(crate) unsafe fn link_program(&self, program: glow::Program) {
        if let Some(linking) = locked(&self.shared.programs).get_mut(program.0.get()) {
            if let Linking::Yet(attached) = linking {
                *linking = match Shared::linked(std::mem::take(attached)) {
                    Ok(made) => Linking::Done(Arc::new(made)),
                    Err(why) => Linking::Failed(why),
                };
            }
        }
    }

    pub(crate) unsafe fn get_program_link_status(&self, program: glow::Program) -> bool {
        matches!(locked(&self.shared.programs).get(program.0.get()), Some(Linking::Done(_)))
    }

    pub(crate) unsafe fn get_program_info_log(&self, program: glow::Program) -> String {
        match locked(&self.shared.programs).get(program.0.get()) {
            Some(Linking::Failed(why)) => why.clone(),
            _ => String::new(),
        }
    }

    pub(crate) unsafe fn delete_program(&self, program: glow::Program) {
        locked(&self.shared.programs).remove(program.0.get());
    }

    pub(crate) unsafe fn use_program(&self, program: Option<glow::Program>) {
        let mut state = self.state.borrow_mut();
        let number = program.map_or(0, |p| p.0.get());
        if state.program.as_ref().map_or(0, |(using, _)| *using) != number {
            state.program = self.shared.program(number).map(|p| (number, p));
        }
    }

    pub(crate) unsafe fn get_uniform_location(&self, program: glow::Program, name: &str) -> Option<glow::UniformLocation> {
        let program = self.shared.program(program.0.get())?;
        let at = program.places.iter().position(|(known, _)| known == name)?;
        Some(glow::NativeUniformLocation(at as u32))
    }

    pub(crate) unsafe fn get_uniform_block_index(&self, program: glow::Program, name: &str) -> Option<u32> {
        let program = self.shared.program(program.0.get())?;
        program.told[1].blocks.iter().position(|known| known == name).map(|at| at as u32)
    }

    pub(crate) unsafe fn uniform_block_binding(&self, program: glow::Program, index: u32, binding: u32) {
        if let Some(program) = self.shared.program(program.0.get()) {
            let mut said = locked(&program.said);
            if let Some(block) = said.blocks[1].get_mut(index as usize) {
                *block = binding;
                said.times += 1;
            }
        }
    }

    /// The program in use told so many cells, four bytes each, of `many` in a row.
    fn tell(&self, at: Option<&glow::UniformLocation>, cells: &[[u8; 4]]) {
        let Some(at) = at else { return };
        let state = self.state.borrow();
        let Some((_, program)) = &state.program else { return };
        let Some(&(_, goes)) = program.places.get(at.0 as usize) else { return };
        let mut said = locked(&program.said);
        let Said { numbers, pictures, tables, times, .. } = &mut *said;
        match goes {
            Goes::Numbers { at, cells: each, stride, many } => {
                for (numbers, at) in numbers.iter_mut().zip(at) {
                    let Some(at) = at else { continue };
                    for (k, one) in cells.chunks_exact(each).take(many).enumerate() {
                        let to = &mut numbers[at + k * stride..][..each * 4];
                        to.copy_from_slice(one.as_flattened());
                    }
                }
            }
            Goes::Picture(slots) | Goes::Table(slots) => {
                let unit = cells.first().map_or(0, |c| u32::from_ne_bytes(*c));
                let of = if matches!(goes, Goes::Picture(_)) { pictures } else { tables };
                for (units, slot) in of.iter_mut().zip(slots) {
                    if let Some(place) = slot.and_then(|slot| units.get_mut(slot)) {
                        if *place == unit {
                            continue;
                        }
                        *place = unit;
                    }
                }
                // (What is read is looked at with every drawing.)
                return;
            }
        }
        *times += 1;
    }

    pub(crate) unsafe fn uniform_1_i32(&self, at: Option<&glow::UniformLocation>, x: i32) {
        self.tell(at, &[x.to_ne_bytes()]);
    }

    pub(crate) unsafe fn uniform_2_i32(&self, at: Option<&glow::UniformLocation>, x: i32, y: i32) {
        self.tell(at, &[x, y].map(i32::to_ne_bytes));
    }

    pub(crate) unsafe fn uniform_4_i32(&self, at: Option<&glow::UniformLocation>, x: i32, y: i32, z: i32, w: i32) {
        self.tell(at, &[x, y, z, w].map(i32::to_ne_bytes));
    }

    pub(crate) unsafe fn uniform_1_f32(&self, at: Option<&glow::UniformLocation>, x: f32) {
        self.tell(at, &[x.to_ne_bytes()]);
    }

    pub(crate) unsafe fn uniform_2_f32(&self, at: Option<&glow::UniformLocation>, x: f32, y: f32) {
        self.tell(at, &[x, y].map(f32::to_ne_bytes));
    }

    pub(crate) unsafe fn uniform_4_f32(&self, at: Option<&glow::UniformLocation>, x: f32, y: f32, z: f32, w: f32) {
        self.tell(at, &[x, y, z, w].map(f32::to_ne_bytes));
    }

    pub(crate) unsafe fn uniform_1_f32_slice(&self, at: Option<&glow::UniformLocation>, v: &[f32]) {
        // SAFETY: floats seen as the four bytes each of them is.
        self.tell(at, unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<[u8; 4]>(), v.len()) });
    }

    pub(crate) unsafe fn create_texture(&self) -> Result<glow::Texture, String> {
        Ok(glow::NativeTexture(self.state.borrow_mut().textures.add(Surface::Nothing)))
    }

    pub(crate) unsafe fn delete_texture(&self, texture: glow::Texture) {
        let mut state = self.state.borrow_mut();
        let number = texture.0.get();
        // (What is being drawn into it is no longer.)
        if state.within(number) {
            state.end();
        }
        state.textures.remove(number);
        let State { pictures, tables, .. } = &mut *state;
        pictures.iter_mut().chain(tables).filter(|t| **t == number).for_each(|t| *t = 0);
        state.forget_picture(number);
    }

    pub(crate) unsafe fn active_texture(&self, unit: u32) {
        self.state.borrow_mut().unit = (unit - glow::TEXTURE0) as usize & 15;
    }

    pub(crate) unsafe fn bind_texture(&self, target: u32, texture: Option<glow::Texture>) {
        let mut state = self.state.borrow_mut();
        let (unit, number) = (state.unit, texture.map_or(0, |t| t.0.get()));
        if target == glow::TEXTURE_BUFFER {
            state.tables[unit] = number;
        } else {
            state.pictures[unit] = number;
        }
    }

    /// (Every texture is read by its nearest pixel, held to its edges: the shaders have it
    /// so themselves.)
    pub(crate) unsafe fn tex_parameter_i32(&self, _target: u32, _what: u32, _how: i32) {}

    pub(crate) unsafe fn tex_storage_2d(&self, _target: u32, _levels: i32, inner: u32, width: i32, height: i32) {
        let mut state = self.state.borrow_mut();
        let number = state.pictures[state.unit];
        let Some((format, pixel)) = format_of(inner) else { return self.shared.wrong(INVALID) };
        if width <= 0 || height <= 0 || width.max(height) > self.limit() {
            return self.shared.wrong(INVALID);
        }
        // SAFETY: calls as Metal's headers have them; the texture is kept.
        let object = pooled(|| unsafe {
            let wanted: *mut AnyObject = msg_send![class!(MTLTextureDescriptor), texture2DDescriptorWithPixelFormat: format, width: width as usize, height: height as usize, mipmapped: Bool::NO];
            // To be read by shaders, and drawn into; the card's own.
            let _: () = msg_send![wanted, setUsage: if inner == glow::RGBA8UI { 1usize } else { 5usize }];
            let _: () = msg_send![wanted, setStorageMode: 2usize];
            Object::owned(msg_send![&*self.shared.device, newTextureWithDescriptor: wanted])
        });
        let Some(object) = object else { return self.shared.wrong(NO_MEMORY) };
        if state.within(number) {
            state.end();
        }
        state.forget_picture(number);
        if let Some(surface) = state.textures.get_mut(number) {
            *surface = Surface::Pixels(Texture { object, kind: inner, pixel, size: (width, height) });
        }
    }

    pub(crate) unsafe fn tex_image_2d(&self, target: u32, _level: i32, inner: i32, width: i32, height: i32, _border: i32, layout: u32, channel: u32, pixels: glow::PixelUnpackData<'_>) {
        unsafe {
            self.tex_storage_2d(target, 1, inner as u32, width, height);
            if !matches!(pixels, glow::PixelUnpackData::Slice(None)) {
                self.tex_sub_image_2d(target, 0, 0, 0, width, height, layout, channel, pixels);
            }
        }
    }

    pub(crate) unsafe fn tex_sub_image_2d(&self, _target: u32, _level: i32, x: i32, y: i32, width: i32, height: i32, layout: u32, _channel: u32, pixels: glow::PixelUnpackData<'_>) {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let number = state.pictures[state.unit];
        let Some((object, pixel, size)) = state.pixels(number).map(|t| (t.object.clone(), t.pixel, t.size)) else { return self.shared.wrong(INVALID) };
        // (Pixels as they lie in the texture; no other order is known here.)
        let bytes = width.max(0) as usize * height.max(0) as usize * pixel;
        let inside = x >= 0 && y >= 0 && width > 0 && height > 0 && x + width <= size.0 && y + height <= size.1;
        if !inside || layout == glow::BGRA {
            return self.shared.wrong(INVALID);
        }
        let next = state.next();
        let from = match pixels {
            glow::PixelUnpackData::BufferOffset(from) => match state.buffers.get_mut(state.unpack) {
                Some(Some(store)) if store.room >= from as usize + bytes => {
                    store.used = next;
                    Some((store.object.clone(), from as usize))
                }
                _ => None,
            },
            glow::PixelUnpackData::Slice(Some(data)) if data.len() >= bytes => state.stores.take(&self.shared, &self.done, bytes).map(|mut store| {
                // SAFETY: memory of its own, at least as large.
                unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), store.at, bytes) };
                store.used = next;
                let object = store.object.clone();
                state.stores.give_back(store);
                (object, 0)
            }),
            glow::PixelUnpackData::Slice(_) => None,
        };
        let (Some((from, at)), Some(copies)) = (from, state.copies(self)) else { return self.shared.wrong(NO_MEMORY) };
        let row = width as usize * pixel;
        // SAFETY: as much is there as is copied, on both sides.
        pooled(|| unsafe {
            let (all, to) = (Three { x: width as usize, y: height as usize, z: 1 }, Three { x: x as usize, y: y as usize, z: 0 });
            let _: () = msg_send![&*copies, copyFromBuffer: &*from, sourceOffset: at, sourceBytesPerRow: row, sourceBytesPerImage: bytes, sourceSize: all, toTexture: &*object, destinationSlice: 0usize, destinationLevel: 0usize, destinationOrigin: to];
        });
    }

    pub(crate) unsafe fn copy_tex_sub_image_2d(&self, _target: u32, _level: i32, to_x: i32, to_y: i32, x: i32, y: i32, width: i32, height: i32) {
        let mut state = self.state.borrow_mut();
        let into = state.pixels(state.pictures[state.unit]).map(|t| (t.object.clone(), t.kind, t.size));
        let from = state.target().map(|(_, t)| (t.object.clone(), t.kind, t.size));
        let (Some((into, kind, room)), Some((from, same, size))) = (into, from) else { return self.shared.wrong(INVALID) };
        let fits = |x: i32, y: i32, size: (i32, i32)| x >= 0 && y >= 0 && x + width <= size.0 && y + height <= size.1;
        if kind != same || width <= 0 || height <= 0 || !fits(x, y, size) || !fits(to_x, to_y, room) {
            return self.shared.wrong(INVALID);
        }
        let Some(copies) = state.copies(self) else { return self.shared.wrong(NO_MEMORY) };
        // SAFETY: as much is there as is copied, on both sides.
        pooled(|| unsafe {
            let (all, at, to) = (Three { x: width as usize, y: height as usize, z: 1 }, Three { x: x as usize, y: y as usize, z: 0 }, Three { x: to_x as usize, y: to_y as usize, z: 0 });
            let _: () = msg_send![&*copies, copyFromTexture: &*from, sourceSlice: 0usize, sourceLevel: 0usize, sourceOrigin: at, sourceSize: all, toTexture: &*into, destinationSlice: 0usize, destinationLevel: 0usize, destinationOrigin: to];
        });
    }

    pub(crate) unsafe fn tex_buffer(&self, _target: u32, _inner: u32, buffer: Option<glow::Buffer>) {
        let mut state = self.state.borrow_mut();
        let number = state.tables[state.unit];
        if let Some(surface) = state.textures.get_mut(number) {
            *surface = buffer.map_or(Surface::Nothing, |b| Surface::Rows(b.0.get()));
        }
    }

    pub(crate) unsafe fn pixel_store_i32(&self, _what: u32, _how: i32) {}

    pub(crate) unsafe fn create_buffer(&self) -> Result<glow::Buffer, String> {
        Ok(glow::NativeBuffer(self.state.borrow_mut().buffers.add(None)))
    }

    pub(crate) unsafe fn delete_buffer(&self, buffer: glow::Buffer) {
        let mut state = self.state.borrow_mut();
        if let Some(Some(store)) = state.buffers.remove(buffer.0.get()) {
            state.stores.give_back(store);
        }
        for target in [glow::PIXEL_PACK_BUFFER, glow::PIXEL_UNPACK_BUFFER, glow::TEXTURE_BUFFER, glow::UNIFORM_BUFFER] {
            if let Some(bound) = state.bound(target).filter(|bound| **bound == buffer.0.get()) {
                *bound = 0;
            }
        }
    }

    pub(crate) unsafe fn bind_buffer(&self, target: u32, buffer: Option<glow::Buffer>) {
        if let Some(bound) = self.state.borrow_mut().bound(target) {
            *bound = buffer.map_or(0, |b| b.0.get());
        }
    }

    pub(crate) unsafe fn bind_buffer_range(&self, _target: u32, index: u32, buffer: Option<glow::Buffer>, from: i32, _bytes: i32) {
        let mut state = self.state.borrow_mut();
        if let Some(block) = state.blocks.get_mut(index as usize) {
            *block = (buffer.map_or(0, |b| b.0.get()), from.max(0) as usize);
        }
    }

    pub(crate) unsafe fn buffer_data_size(&self, target: u32, bytes: i32, _usage: u32) {
        self.state.borrow_mut().anew(self, target, bytes.max(0) as usize);
    }

    pub(crate) unsafe fn buffer_data_u8_slice(&self, target: u32, data: &[u8], _usage: u32) {
        if let Some(to) = self.state.borrow_mut().anew(self, target, data.len()) {
            // SAFETY: memory of its own, at least as large, that nobody reads.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len()) };
        }
    }

    pub(crate) unsafe fn map_buffer_range(&self, target: u32, from: i32, bytes: i32, access: u32) -> *mut u8 {
        let mut state = self.state.borrow_mut();
        let Some(which) = state.bound(target).map(|bound| *bound) else { return null_mut() };
        let Some(Some(store)) = state.buffers.get(which) else { return null_mut() };
        let (used, written, room, at) = (store.used, store.written, store.room, store.at);
        if from < 0 || bytes < 0 || from as usize + bytes as usize > room {
            return null_mut();
        }
        // To be read once the card has written it, or written once it has read it.
        let after = if access & glow::MAP_WRITE_BIT == 0 { written } else if access & glow::MAP_UNSYNCHRONIZED_BIT == 0 { used } else { 0 };
        if after > state.sent {
            state.send(self);
        }
        drop(state);
        self.done.wait(after, None);
        // (What the card failed in, or what is made of that, is nothing to be read.)
        if access & glow::MAP_READ_BIT != 0 && locked(&self.done.at).wrong.has(after) {
            return null_mut();
        }
        // SAFETY: within its memory.
        unsafe { at.add(from as usize) }
    }

    pub(crate) unsafe fn unmap_buffer(&self, _target: u32) {}

    pub(crate) unsafe fn create_vertex_array(&self) -> Result<glow::VertexArray, String> {
        Ok(glow::NativeVertexArray(NonZeroU32::MIN))
    }

    pub(crate) unsafe fn bind_vertex_array(&self, _array: Option<glow::VertexArray>) {}

    pub(crate) unsafe fn create_framebuffer(&self) -> Result<glow::Framebuffer, String> {
        Ok(glow::NativeFramebuffer(self.state.borrow_mut().frames.add(0)))
    }

    #[cfg(test)]
    pub(crate) unsafe fn delete_framebuffer(&self, framebuffer: glow::Framebuffer) {
        self.state.borrow_mut().frames.remove(framebuffer.0.get());
    }

    pub(crate) unsafe fn bind_framebuffer(&self, _target: u32, framebuffer: Option<glow::Framebuffer>) {
        let mut state = self.state.borrow_mut();
        (state.frame, state.only) = (framebuffer.map_or(0, |f| f.0.get()), None);
    }

    pub(crate) unsafe fn framebuffer_texture_2d(&self, _target: u32, _attachment: u32, _texture_target: u32, texture: Option<glow::Texture>, _level: i32) {
        let mut state = self.state.borrow_mut();
        let frame = state.frame;
        state.only = None;
        if let Some(attached) = state.frames.get_mut(frame) {
            *attached = texture.map_or(0, |t| t.0.get());
        }
    }

    /// As `Gl::only` has it.
    pub(crate) unsafe fn only(&self, width: i32, height: i32) {
        self.state.borrow_mut().only = Some((width, height));
    }

    pub(crate) unsafe fn check_framebuffer_status(&self, _target: u32) -> u32 {
        // (Or: something of it is missing.)
        if self.state.borrow().target().is_some() { glow::FRAMEBUFFER_COMPLETE } else { 0x8CD7 }
    }

    pub(crate) unsafe fn read_pixels(&self, x: i32, y: i32, width: i32, height: i32, _layout: u32, channel: u32, pixels: glow::PixelPackData<'_>) {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let Some((object, pixel, size, kind)) = state.target().map(|(_, t)| (t.object.clone(), t.pixel, t.size, t.kind)) else { return self.shared.wrong(INVALID) };
        let inside = x >= 0 && y >= 0 && width > 0 && height > 0 && x + width <= size.0 && y + height <= size.1;
        // (As they lie in the texture: whole floats of whole floats, bytes of bytes.)
        let alike = (channel == glow::FLOAT) == (kind == glow::RGBA32F || kind == glow::R32F) && kind != glow::RGBA16F;
        if !inside || !alike {
            return self.shared.wrong(INVALID);
        }
        let bytes = width as usize * height as usize * pixel;
        let next = state.next();
        let into = match &pixels {
            glow::PixelPackData::BufferOffset(from) => match state.buffers.get_mut(state.pack) {
                Some(Some(store)) if store.room >= *from as usize + bytes => {
                    (store.used, store.written) = (next, next);
                    Some((store.object.clone(), *from as usize, None))
                }
                _ => None,
            },
            glow::PixelPackData::Slice(_) => state.stores.take(&self.shared, &self.done, bytes).map(|store| (store.object.clone(), 0, Some(store))),
        };
        let (Some((into, at, store)), Some(copies)) = (into, state.copies(self)) else { return self.shared.wrong(NO_MEMORY) };
        let row = width as usize * pixel;
        // SAFETY: as much is there as is copied, on both sides.
        pooled(|| unsafe {
            let (all, from) = (Three { x: width as usize, y: height as usize, z: 1 }, Three { x: x as usize, y: y as usize, z: 0 });
            let _: () = msg_send![&*copies, copyFromTexture: &*object, sourceSlice: 0usize, sourceLevel: 0usize, sourceOrigin: from, sourceSize: all, toBuffer: &*into, destinationOffset: at, destinationBytesPerRow: row, destinationBytesPerImage: bytes];
        });
        if let (Some(mut store), glow::PixelPackData::Slice(Some(out))) = (store, pixels) {
            state.send(self);
            self.done.wait(next, None);
            if locked(&self.done.at).wrong.has(next) {
                self.shared.wrong(INVALID);
            } else if out.len() >= bytes {
                // SAFETY: the card has written as much.
                unsafe { std::ptr::copy_nonoverlapping(store.at, out.as_mut_ptr(), bytes) };
            }
            store.used = next;
            state.stores.give_back(store);
        }
    }

    pub(crate) unsafe fn enable(&self, what: u32) {
        self.switch(what, true);
    }

    pub(crate) unsafe fn disable(&self, what: u32) {
        self.switch(what, false);
    }

    fn switch(&self, what: u32, on: bool) {
        let mut state = self.state.borrow_mut();
        match what {
            glow::BLEND => state.blends = on,
            glow::SCISSOR_TEST => state.scissors = on,
            _ => {}
        }
    }

    pub(crate) unsafe fn viewport(&self, x: i32, y: i32, width: i32, height: i32) {
        self.state.borrow_mut().viewport = [x, y, width, height];
    }

    pub(crate) unsafe fn scissor(&self, x: i32, y: i32, width: i32, height: i32) {
        self.state.borrow_mut().scissor = [x, y, width, height];
    }

    pub(crate) unsafe fn blend_equation(&self, how: u32) {
        self.state.borrow_mut().equation = how;
    }

    pub(crate) unsafe fn blend_func_separate(&self, ours: u32, theirs: u32, our_alpha: u32, their_alpha: u32) {
        self.state.borrow_mut().factors = [ours, theirs, our_alpha, their_alpha];
    }

    pub(crate) unsafe fn clear_color(&self, red: f32, green: f32, blue: f32, alpha: f32) {
        self.state.borrow_mut().clear = [red, green, blue, alpha];
    }

    pub(crate) unsafe fn clear(&self, _what: u32) {
        let mut state = self.state.borrow_mut();
        let Some((_, texture)) = state.target() else { return };
        let size = state.part(texture.size);
        let Some(may) = state.may(size) else { return };
        if (may.width, may.height) == (size.0 as usize, size.1 as usize) {
            // All of it: it comes to nothing what was there.
            state.begin(self, Load::Clear, size);
            return;
        }
        let Some((plain, at)) = &self.clearing else { return };
        {
            let mut said = locked(&plain.said);
            // SAFETY: floats seen as their bytes.
            let colour = state.clear.map(f32::to_ne_bytes);
            said.numbers[1][*at..at + 16].copy_from_slice(colour.as_flattened());
            said.times += 1;
        }
        let viewport = std::mem::replace(&mut state.viewport, [0, 0, size.0, size.1]);
        state.draw(self, plain, None, (glow::TRIANGLES, 0, 3, 1));
        state.viewport = viewport;
    }

    pub(crate) unsafe fn draw_arrays(&self, kind: u32, first: i32, count: i32) {
        unsafe { self.draw_arrays_instanced(kind, first, count, 1) }
    }

    pub(crate) unsafe fn draw_arrays_instanced(&self, kind: u32, first: i32, count: i32, many: i32) {
        let mut state = self.state.borrow_mut();
        let Some((_, program)) = state.program.clone() else { return };
        let blending = state.blending();
        state.draw(self, &program, blending, (kind, first, count, many));
    }

    /// (Nothing is computed here: the version told of has none of it.)
    pub(crate) unsafe fn dispatch_compute(&self, _x: u32, _y: u32, _z: u32) {
        self.shared.wrong(INVALID);
    }

    pub(crate) unsafe fn bind_image_texture(&self, _unit: u32, _texture: Option<glow::Texture>, _level: i32, _layered: bool, _layer: i32, _access: u32, _inner: u32) {}

    pub(crate) unsafe fn memory_barrier(&self, _what: u32) {}

    pub(crate) unsafe fn flush(&self) {
        self.state.borrow_mut().send(self);
    }

    pub(crate) unsafe fn finish(&self) {
        let mut state = self.state.borrow_mut();
        state.send(self);
        let sent = state.sent;
        drop(state);
        self.done.wait(sent, None);
    }

    pub(crate) unsafe fn fence_sync(&self, _what: u32, _flags: u32) -> Result<glow::Fence, String> {
        let state = self.state.borrow();
        let number = if state.gathering.is_some() { state.next() } else { state.sent };
        Ok(glow::NativeFence(number as usize as *mut _))
    }

    /// The sending a fence waits for, sent off if it is not yet.
    fn number(&self, fence: glow::Fence) -> u64 {
        let number = fence.0 as usize as u64;
        let mut state = self.state.borrow_mut();
        if number > state.sent {
            state.send(self);
        }
        number
    }

    pub(crate) unsafe fn client_wait_sync(&self, fence: glow::Fence, _flags: u32, nanoseconds: i32) -> u32 {
        let number = self.number(fence);
        let most = Duration::from_nanos(nanoseconds.max(0) as u64);
        if self.done.wait(number, Some(most)) { glow::CONDITION_SATISFIED } else { glow::TIMEOUT_EXPIRED }
    }

    pub(crate) unsafe fn get_sync_status(&self, fence: glow::Fence) -> u32 {
        // (Asked of one never sent it would never come.)
        if self.done.passed(self.number(fence)) { glow::SIGNALED } else { glow::UNSIGNALED }
    }

    pub(crate) unsafe fn delete_sync(&self, _fence: glow::Fence) {}

    pub(crate) unsafe fn create_query(&self) -> Result<glow::Query, String> {
        Ok(glow::NativeQuery(self.state.borrow_mut().clocks.add(Clock::Unset)))
    }

    /// What is asked from here on sent by itself, for it to be timed.
    pub(crate) unsafe fn begin_query(&self, _what: u32, query: glow::Query) {
        let mut state = self.state.borrow_mut();
        state.send(self);
        state.timed = Some((query.0.get(), state.next()));
    }

    pub(crate) unsafe fn end_query(&self, _what: u32) {
        let mut state = self.state.borrow_mut();
        state.send(self);
        let sent = state.sent;
        if let Some((query, from)) = state.timed.take() {
            if let Some(clock) = state.clocks.get_mut(query) {
                *clock = Clock::Took { from, to: sent };
            }
        }
    }

    pub(crate) unsafe fn query_counter(&self, query: glow::Query, _what: u32) {
        let mut state = self.state.borrow_mut();
        state.send(self);
        // SAFETY: a clock read: the one the card's times are told by (CLOCK_UPTIME_RAW).
        let asked = unsafe { clock_gettime_nsec_np(8) };
        let after = state.sent;
        if let Some(clock) = state.clocks.get_mut(query.0.get()) {
            *clock = Clock::At { after, asked };
        }
    }

    pub(crate) unsafe fn get_query_parameter_u32(&self, query: glow::Query, what: u32) -> u32 {
        u32::try_from(unsafe { self.get_query_parameter_u64(query, what) }).unwrap_or(u32::MAX)
    }

    pub(crate) unsafe fn get_query_parameter_u64(&self, query: glow::Query, _what: u32) -> u64 {
        let clock = self.state.borrow().clocks.get(query.0.get()).copied().unwrap_or_default();
        let last = match clock {
            Clock::Unset => return 0,
            Clock::Took { to, .. } => to,
            Clock::At { after, .. } => after,
        };
        self.done.wait(last, None);
        let at = locked(&self.done.at);
        let nanoseconds = |seconds: f64| (seconds.max(0.0) * 1e9) as u64;
        match clock {
            Clock::Took { from, to } => {
                // (One is begun before the last is done, the first of these before what was
                // sent ahead of them: what any of them all was at counted once.)
                let mut until = at.times.iter().filter(|t| t.0 < from).fold(0.0f64, |until, t| until.max(t.2));
                let mut took = 0.0;
                for &(_, began, ended) in at.times.iter().filter(|t| (from..=to).contains(&t.0)) {
                    took += (ended - began.max(until)).max(0.0);
                    until = until.max(ended);
                }
                nanoseconds(took)
            }
            Clock::At { after, asked } => at.times.iter().find(|t| t.0 == after).map_or(0, |t| nanoseconds(t.2)).max(asked),
            Clock::Unset => 0,
        }
    }

    pub(crate) unsafe fn get_error(&self) -> u32 {
        self.shared.error.swap(0, Ordering::Relaxed)
    }

    /// The most pixels a side.
    fn limit(&self) -> i32 {
        // MTLGPUFamilyApple3.
        let new: Bool = unsafe { msg_send![&*self.shared.device, supportsFamily: 1003isize] };
        if new.as_bool() { 16384 } else { 8192 }
    }

    pub(crate) unsafe fn get_parameter_i32(&self, what: u32) -> i32 {
        match what {
            glow::MAX_TEXTURE_SIZE => self.limit(),
            glow::MAX_TEXTURE_BUFFER_SIZE => {
                // SAFETY: a number asked of the device.
                let most: usize = unsafe { msg_send![&*self.shared.device, maxBufferLength] };
                i32::try_from(most / 16).unwrap_or(i32::MAX).min(1 << 26)
            }
            _ => 0,
        }
    }

    pub(crate) unsafe fn get_parameter_i32_slice(&self, _what: u32, _out: &mut [i32]) {
        self.shared.wrong(INVALID);
    }

    pub(crate) unsafe fn get_parameter_string(&self, _what: u32) -> String {
        self.shared.name.clone()
    }
}

impl State {
    /// A texture of that number is another from now on: whoever drew it is to be told.
    fn forget_picture(&mut self, number: u32) {
        if let Some(Gathering { encoder: Encoder::Pass(pass), .. }) = &mut self.gathering {
            for known in &mut pass.pictures {
                known.iter_mut().filter(|t| **t == number).for_each(|t| *t = u32::MAX);
            }
        }
    }
}
