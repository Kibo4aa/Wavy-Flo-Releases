//! The graphics card's passes (gpu_pixels.cpp's runPassesHere and its
//! service): a layer's effects run on the card as a chain -- the very GLSL the
//! processor compiles, in the same wrapper -- by a thread of its own that
//! owns the way to it, so any thread may hand it a picture. The picture goes up
//! once, every round of every step runs between textures (the one before read
//! through `src`, the picture as it came to the step through
//! `wavyOriginalTexture`), and the result comes back once, or stays on the card
//! (chain.rs, still.rs); a frame is put together there of such pictures
//! (stage.rs).
//!
//! The way to it is an OpenGL context on a hidden window in Windows, Metal on a
//! Mac and an iPad, and OpenGL ES on Android. The engine is written once, in
//! OpenGL's words: gl.rs has them, metal.rs is what they mean in Metal and es.rs
//! what is otherwise in OpenGL ES, and a shader's text is told in the language of
//! either by wavy_core's shader/teller.rs. (WAVY_FLO_CARD=opengl is a Mac's way by
//! OpenGL, WAVY_FLO_CARD=es one by OpenGL ES.)
//!
//! The card's thread does what it is asked in turn and waits for none of it:
//! while the card draws one thing the next is asked of it, and what is to come
//! back is handed over once it has (down.rs). Nor may more wait for it than the
//! computer has room for (load.rs), and out of sight of whoever uses the program
//! nothing is drawn (`out_of_sight`): an iPad allows it to none that is.
//!
//! Shaders are made ready on another thread, so that no picture waits behind a
//! compiler.
//!
//! Nothing here decides whether the card should be used; it only answers
//! when asked, and says why not when it cannot (no card, a shader the card
//! refuses, a picture too large): the caller then runs the processor's.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock};

#[cfg(test)]
mod carry_check;
mod again;
#[cfg(test)]
mod blurs_check;
mod chain;
pub mod computer;
mod down;
#[cfg(any(target_os = "android", target_os = "macos"))]
mod es;
mod gl;
mod holds;
mod lit;
mod load;
#[cfg(target_vendor = "apple")]
mod metal;
mod plots;
mod up;
mod room;
mod serve;
pub mod sketches;
mod stage;
#[cfg(test)]
mod parts_check;
#[cfg(test)]
mod staying_check;
#[cfg(test)]
mod holds_check;
mod still;
mod worked;
pub use again::kept_between;
pub use chain::{Laid, Part, Picture, Rows, Soft, Source, Step, Took, Within, Work};
pub use lit::{Around, Caster, Environment, Lamp, Lamps, Lit, Shade, Shows, Softness};
pub use plots::{reach_in, Outline, Plots};
pub use stage::{Act, Blend, Cut, Fog, Paint, Ramp, Read, Spent, Stroked, Thing, What};
pub use still::{lost, Still};

use gl::Gl;
use load::Load;
use serve::{serve, Answer, Asked, Job, Make};
use worked::Worked;

/// What a shader reads besides its pixels (the uniforms packShaderSource
/// promises).
#[derive(Clone, Debug, Default)]
pub struct Uniforms {
    pub values: Vec<f32>,
    pub depth: i32,
    pub seconds: f32,
    pub frame: f32,
    pub scale: f32,
    pub box_: [f32; 4],
}

/// A shader's whole text, and the mark its program is kept by. Cheap to copy.
#[derive(Clone, Debug)]
pub struct Shader {
    text: Arc<str>,
    mark: u64,
}

impl Shader {
    pub fn new(text: impl Into<Arc<str>>) -> Shader {
        let text = text.into();
        let mut hasher = std::hash::DefaultHasher::new();
        text.hash(&mut hasher);
        Shader { mark: hasher.finish(), text }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// What became of a frame: it, and what it took; or why there is none.
type Staged = Result<(tiny_skia::Pixmap, Spent), String>;

/// What became of a chain: the picture it made and what it took; or the
/// picture as it was, and why.
type Drawn = Result<(Picture, Took), (Picture, String)>;

/// Whoever is to be told what a chain took that nobody waits for, once it has
/// been drawn.
pub type Told = Box<dyn FnOnce(Took) + Send>;

/// The card: its thread, and what it said of itself.
pub struct Card {
    jobs: Mutex<mpsc::Sender<Asked>>,
    /// The thread that makes shaders ready, where the driver gave it a context.
    maker: Option<Mutex<mpsc::Sender<Make>>>,
    description: String,
    blurs: bool,
    limit: i32,
    able: Able,
    /// What drawings told as outlines are drawn by, once that is asked for.
    sketching: Mutex<Sketching>,
}

/// What a card takes of a frame, and does by itself as it draws.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Able {
    /// The rows its tables hold, and the fours of numbers there may be to a light.
    pub(crate) table: usize,
    pub(crate) light: usize,
    /// It blends by two colours of a pixel.
    pub(crate) two: bool,
    /// It adds what it draws to whole floats.
    pub(crate) sums: bool,
    /// It is one of those tried by whoever makes this program, or of their kind.
    pub(crate) known: bool,
    /// Its blurs are computed.
    #[cfg(test)]
    pub(crate) computes: bool,
}

impl Able {
    /// # Safety
    /// `gl` is current on this thread.
    pub(crate) unsafe fn of(gl: &Gl) -> Able {
        let told = |what: u32, least: i32| unsafe { gl.get_parameter_i32(what) }.max(least) as usize;
        Able {
            table: told(glow::MAX_TEXTURE_BUFFER_SIZE, 65536),
            light: told(glow::MAX_UNIFORM_BLOCK_SIZE, 16384) / 16,
            two: gl.blends_by_two(),
            sums: gl.adds_floats(),
            known: !gl.version().is_embedded,
            #[cfg(test)]
            computes: chain::computes(gl),
        }
    }
}

/// How far what drawings told as outlines are drawn by is.
enum Sketching {
    Not,
    Coming(mpsc::Receiver<Option<String>>),
    Ready,
    Refused,
}

/// Why a frame is not put together on the card where its tables do not hold all
/// that is to be known of it: nothing is wrong with the card.
pub const TOO_MUCH: &str = "more in a frame than the card's tables hold";

/// What a float counts one by one.
const COUNTED: usize = 1 << 24;

thread_local! {
    static BEHIND: Cell<bool> = const { Cell::new(false) };
}

/// Whether what this thread asks the card for from now on is done behind what
/// the others ask for: frames drawn ahead, which nobody waits for.
pub fn ask_behind(on: bool) {
    BEHIND.set(on);
}

static WAITED: AtomicBool = AtomicBool::new(false);

/// Whether what is drawn ahead is waited for after all: from here on it is asked
/// for with the rest, also by threads that began while nobody waited yet.
pub fn waited_for(on: bool) {
    WAITED.store(on, Ordering::Relaxed);
}

pub(crate) fn are_waited_for() -> bool {
    WAITED.load(Ordering::Relaxed)
}

/// What a card's thread is told of the program, and waits by.
#[derive(Default)]
pub(crate) struct Seen(Mutex<Sight>, Condvar);

#[derive(Default)]
pub(crate) struct Sight {
    /// The program is out of sight: the card is asked for nothing.
    pub(crate) hidden: bool,
    /// And has been for a while: what is to be done is not to wait for it any longer.
    pub(crate) away: bool,
    /// What is kept is to be let go of.
    pub(crate) slims: bool,
}

impl Seen {
    fn now(&self) -> MutexGuard<'_, Sight> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hides(&self, hidden: bool) {
        let mut now = self.now();
        (now.hidden, now.away) = (hidden, false);
        self.1.notify_all();
    }

    fn slims(&self) {
        let mut now = self.now();
        (now.slims, now.away) = (true, now.hidden);
        self.1.notify_all();
    }

    /// Had by the card's thread while it asks the card for something: once the program is
    /// seen, or there is something else for the thread to do.
    pub(crate) fn turn(&self) -> MutexGuard<'_, Sight> {
        let mut now = self.now();
        while now.hidden && !now.slims && !now.away {
            now = self.1.wait(now).unwrap_or_else(|e| e.into_inner());
        }
        now
    }
}

static SEEN: LazyLock<Arc<Seen>> = LazyLock::new(Arc::default);

/// The program has left the screen, or is back: an iPad's card draws for none that is not
/// there, and calls off what it is asked for then. So what it was asked for is done when
/// this comes back, and all that is asked from then on waits until the program is seen
/// again -- as does whoever waits for it.
pub fn out_of_sight(hidden: bool) {
    SEEN.hides(hidden);
    #[cfg(target_vendor = "apple")]
    if hidden {
        metal::settle(std::time::Duration::from_secs(1));
    }
}

/// Memory is short, or the program has been out of sight for a while: what the card has
/// that can be made again, or is in the computer's memory as well, is let go of. And out
/// of sight nobody waits for the card any longer, holding what they have so far: it says
/// no to everything until the program is seen again.
pub fn slims() {
    let Some(Some(card)) = CARD.get() else { return };
    SEEN.slims();
    let _ = card.ask(Job::Slim);
}

static CARD: OnceLock<Option<Card>> = OnceLock::new();

/// The card, started the first time it is asked for; none when there is no
/// usable one (the reason is kept: `why_not`).
pub fn card() -> Option<&'static Card> {
    CARD.get_or_init(|| start(SEEN.clone())).as_ref()
}

/// What the card turned out to be, once it has been asked for: none until
/// then, so that nothing waits for it.
pub fn card_if_ready() -> Option<Option<&'static Card>> {
    CARD.get().map(Option::as_ref)
}

/// No card is asked for in this run, for this reason: said before anything has asked for it.
pub fn leave_out(why: String) {
    if CARD.get().is_none() {
        *WHY_NOT.lock().unwrap_or_else(|e| e.into_inner()) = why;
        let _ = CARD.set(None);
    }
}

/// Why something is not drawn that is no fault of the card's.
pub const UNSEEN: &str = "the program is out of sight";

static WHY_NOT: Mutex<String> = Mutex::new(String::new());

/// Why there is no card, when there is none.
pub fn why_not() -> String {
    WHY_NOT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether an OpenGL of this name (GL_RENDERER) is worked out by the processor: the look
/// of a graphics card with none behind it, slower at everything than the processor is at
/// its own way of drawing. (Used all the same with WAVY_FLO_ANY_CARD set: to try what is
/// for a card where there is none.)
pub fn pretended(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["llvmpipe", "softpipe", "swiftshader", "software", "basic render", "gdi generic"].iter().any(|s| name.contains(s))
}

/// What the card's thread says once it is up: its name, the thread that makes
/// its shaders, if there is one, whether it does the program's own blur, the most
/// pixels a side a picture may have, and what it takes of a frame.
type Up = (String, Option<mpsc::Sender<Make>>, bool, i32, Able);

fn start(seen: Arc<Seen>) -> Option<Card> {
    let (jobs, receive) = mpsc::channel::<Asked>();
    let (ready, answer) = mpsc::channel::<Result<Up, String>>();
    let spawned = std::thread::Builder::new().name("wavy-gpu".into()).spawn(move || serve(receive, ready, seen));
    let up = match spawned {
        Ok(_) => answer.recv().unwrap_or_else(|_| Err(ENDED.into())),
        Err(_) => Err("no thread for the card".into()),
    };
    match up {
        Ok((description, maker, blurs, limit, able)) => Some(Card { jobs: Mutex::new(jobs), maker: maker.map(Mutex::new), description, blurs, limit, able, sketching: Mutex::new(Sketching::Not) }),
        Err(why) => {
            *WHY_NOT.lock().unwrap_or_else(|e| e.into_inner()) = why;
            None
        }
    }
}

const ENDED: &str = "the card's thread ended";

impl Card {
    /// The card's own name (GL_RENDERER).
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Whether it is one of a kind of which nobody has tried more than a few: a phone's or a
    /// tablet's, reached through OpenGL ES. Whoever leaves something to it had better see
    /// first that it draws what it is told.
    pub fn is_unknown(&self) -> bool {
        !self.able.known
    }

    /// Whether it does the program's own blur (`Work::Soft`).
    pub fn blurs(&self) -> bool {
        self.blurs
    }

    /// The most pixels a side a picture on it may have.
    pub fn limit(&self) -> i32 {
        self.limit
    }

    fn ask(&self, job: Job) -> Result<(), Job> {
        let behind = BEHIND.get() && !are_waited_for();
        let load = Load::of(job.brings(), behind);
        let asked = Asked { job, behind, load };
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(asked).map_err(|mpsc::SendError(asked)| asked.job)
    }

    /// The steps run one after another over a picture `width` by `height`
    /// (rows top down), and what came out: 8-bit premultiplied when `bytes`,
    /// straight float otherwise, with what each step took; or the picture as
    /// it was, and why the card did not draw it. (Where no more than a part is
    /// looked at -- `Step::seen` -- it is given the part that the first step is, and
    /// what comes out is the part that the last makes.)
    pub fn chain(&self, picture: Picture, width: i32, height: i32, steps: &[Step], bytes: bool) -> Drawn {
        if picture.len() < given_count(steps, width, height) || width.min(height) <= 0 || !chain::can_be_run(steps, (width, height)) {
            return Err((picture, "nothing to draw".into()));
        }
        self.chain_down(Source::Given(picture), width, height, steps, bytes)
    }

    /// The same over a picture that is kept, read where the card has it.
    pub fn chain_over(&self, still: Arc<Still>, steps: &[Step], bytes: bool) -> Result<(Picture, Took), String> {
        let (width, height) = (still.width() as i32, still.height() as i32);
        if width.max(height) > self.limit || !chain::can_be_run(steps, (width, height)) {
            return Err("nothing to draw".into());
        }
        self.chain_down(Source::Still { still, at: (0, 0), less: 1 }, width, height, steps, bytes).map_err(|(_, why)| why)
    }

    fn chain_down(&self, source: Source, width: i32, height: i32, steps: &[Step], bytes: bool) -> Drawn {
        let (reply, answer) = mpsc::channel();
        let into = if bytes { chain::Into::Bytes } else { chain::Into::Floats };
        let mark = chain::mark(&source, width, height, steps);
        let job = Job::Chain { source, mark, width, height, steps: steps.to_vec(), into, answer: Answer::Reply(reply) };
        if let Err(Job::Chain { source, .. }) = self.ask(job) {
            let picture = if let Source::Given(picture) = source { picture } else { Picture::Bytes(Vec::new()) };
            return Err((picture, ENDED.into()));
        }
        // (With its thread, a picture under way is gone.)
        answer.recv().unwrap_or_else(|_| Err((Picture::Bytes(Vec::new()), ENDED.into())))
    }

    /// The same with what comes out staying on the card, in 8 bits
    /// premultiplied: it is had at once, the card at work on it (still.rs);
    /// `told`, on the card's thread, what it took. The picture is given back
    /// where the card cannot take it.
    pub fn chain_staying(&self, source: Source, width: i32, height: i32, steps: Vec<Step>, told: Option<Told>) -> Result<Arc<Still>, Source> {
        let short = matches!(&source, Source::Given(picture) if picture.len() < given_count(&steps, width, height));
        if short || width.min(height) <= 0 || width.max(height) > self.limit || !chain::can_be_run(&steps, (width, height)) {
            return Err(source);
        }
        let (wide, high) = chain::made_of(&steps, (width, height)).last().map_or((width, height), |last| last.size);
        let still = Still::to_come(wide as u32, high as u32);
        let mark = chain::mark(&source, width, height, &steps);
        let job = Job::Chain { source, mark, width, height, steps, into: chain::Into::Still(still.clone()), answer: Answer::Told(told) };
        match self.ask(job) {
            Err(Job::Chain { source, .. }) => Err(source),
            _ => Ok(still),
        }
    }

    /// The pixels of a picture that is on the card alone, once they come: none
    /// where it has them no more.
    fn ask_down(&self, still: &Still) -> Option<still::Coming> {
        let (reply, answer) = mpsc::channel();
        let out = tiny_skia::Pixmap::new(still.width(), still.height())?;
        self.ask(Job::Down { mark: still.mark(), out, reply }).ok()?;
        Some(answer)
    }

    /// One shader's rounds over straight float pixels: the last round's.
    pub fn run(&self, shader: &str, pixels: &[f32], width: i32, height: i32, uniforms: &Uniforms, rounds: i32) -> Result<Vec<f32>, String> {
        let step = Step { work: Work::Shader { shader: Shader::new(shader), uniforms: uniforms.clone(), rounds, part: None }, through: 1.0, expected: None, halves: false, exact: false, seen: None };
        match self.chain(Picture::Floats(pixels.to_vec()), width, height, &[step], false) {
            Ok((Picture::Floats(out), _)) => Ok(out),
            Ok(_) => Err("bytes for floats".into()),
            Err((_, why)) => Err(why),
        }
    }

    /// The acts done in turn on a clear frame, `out` the picture it comes back
    /// in (its size the frame's, whatever it holds).
    pub fn stage(&self, acts: Vec<Act>, out: tiny_skia::Pixmap) -> Staged {
        let (reply, answer) = mpsc::channel();
        let work = Worked::of(&acts, out.width(), out.height(), self.able);
        if !work.fits(self.able) {
            return Err(TOO_MUCH.into());
        }
        drop(acts);
        self.ask(Job::Stage { work, out, asked: std::time::Instant::now(), reply }).map_err(|_| ENDED)?;
        answer.recv().unwrap_or_else(|_| Err(ENDED.into()))
    }

    /// The same with the frame, `width` by `height`, staying on the card: had at
    /// once, the card at work on it. None where it cannot hold one that large, or
    /// all that is to be known of it.
    pub fn stage_staying(&self, acts: Vec<Act>, width: u32, height: u32) -> Option<Arc<Still>> {
        if width == 0 || height == 0 || width.max(height) > self.limit as u32 {
            return None;
        }
        let still = Still::to_come(width, height);
        let work = Worked::of(&acts, width, height, self.able);
        if !work.fits(self.able) {
            return None;
        }
        drop(acts);
        self.ask(Job::Hold { work, into: still.clone(), asked: std::time::Instant::now() }).ok()?;
        Some(still)
    }

    /// Whether drawings told as outlines can be drawn there by now (`sketched`). What
    /// that takes is made ready beside the card's other work once this is asked;
    /// `waits`: and waited for.
    pub fn sketches(&self, waits: bool) -> bool {
        let mut now = self.sketching.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*now, Sketching::Not) {
            let (reply, answer) = mpsc::channel();
            self.make(Make::Sketches { reply });
            *now = Sketching::Coming(answer);
        }
        if let Sketching::Coming(answer) = &*now {
            let said = if waits { answer.recv().map_err(|_| mpsc::TryRecvError::Disconnected) } else { answer.try_recv() };
            *now = match said {
                Ok(None) => Sketching::Ready,
                Ok(Some(_)) | Err(mpsc::TryRecvError::Disconnected) => Sketching::Refused,
                Err(mpsc::TryRecvError::Empty) => return false,
            };
        }
        matches!(*now, Sketching::Ready)
    }

    /// Drawings told as outlines, each at all of its moments, drawn on the card side by side
    /// in a picture that stays there: it, and from where on in it each of them lies. Had at
    /// once, the card at work on it; `told`, on the card's thread, how long it was at that.
    /// None where the card does not take so many (`sketches::parted`).
    pub fn sketched(&self, drawings: &[sketches::Drawing], told: sketches::Told) -> Option<(Arc<Still>, Vec<(u32, u32)>)> {
        let (flock, places) = sketches::Flock::of(drawings, self.limit);
        if !flock.fits(self.able.table.min(COUNTED), self.limit) {
            return None;
        }
        let still = Still::to_come(flock.picture.0 as u32, flock.picture.1 as u32);
        self.ask(Job::Sketches { flock, into: still.clone(), told }).ok()?;
        Some((still, places))
    }

    /// What the frames that stayed on the card have taken since this was asked
    /// last, and how many they were.
    pub fn held_spent(&self) -> (Spent, usize) {
        serve::held_spent()
    }

    /// gpuShaderProblem: why the card refuses a shader, none when it
    /// compiles. Asked once a shader; the answer is kept.
    pub fn problem(&self, shader: &Shader) -> Option<String> {
        self.prepare(shader).recv().unwrap_or_else(|_| Some(ENDED.into()))
    }

    /// The same without waiting: the shader is made ready while pictures go on
    /// being drawn, and the answer comes when it is (none ever, from a thread
    /// that ended).
    pub fn prepare(&self, shader: &Shader) -> mpsc::Receiver<Option<String>> {
        let (reply, answer) = mpsc::channel();
        self.make(Make::Shader { shader: shader.clone(), reply });
        answer
    }

    fn make(&self, make: Make) {
        match &self.maker {
            Some(maker) => {
                let _ = maker.lock().unwrap_or_else(|e| e.into_inner()).send(make);
            }
            None => {
                let _ = self.ask(Job::Make(make));
            }
        }
    }
}

/// The full-screen triangle every pass draws (effectVertexShader).
const VERTEX: &str = "#version 330 core\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(p*2.-1.,0.,1.);}";

/// A shader's program, and where its uniforms are.
#[derive(Clone, Copy)]
struct Program {
    program: glow::Program,
    src: Option<glow::UniformLocation>,
    original: Option<glow::UniformLocation>,
    source_size: Option<glow::UniformLocation>,
    values: Option<glow::UniformLocation>,
    depth: Option<glow::UniformLocation>,
    seconds: Option<glow::UniformLocation>,
    frame: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    pass: Option<glow::UniformLocation>,
    passes: Option<glow::UniformLocation>,
    box_: Option<glow::UniformLocation>,
    /// Of the picture a part may be there, and another be drawn: the corner of what is
    /// there and how large that is, and the corner of what is drawn.
    from: Option<glow::UniformLocation>,
    has: Option<glow::UniformLocation>,
    at: Option<glow::UniformLocation>,
    /// Whether it draws half floats: none where it cannot (`rounded`).
    halves: Option<glow::UniformLocation>,
}

/// What a fragment shader is told by that it draws half floats.
const TO_HALVES: &str = "wavyHalves";

/// A fragment shader that draws the nearest half floats where it is told that it
/// draws such (`TO_HALVES`): what it draws, half a step of them further from
/// nothing. A card may leave off what does not fit in one -- Apple's do --, and
/// a picture drawn over and over would darken by it, a step of 8 bits in no
/// time. (Told 2, the nearest by its digits, an even one where two are as near:
/// a few half floats added up lie between two others time and again, and would
/// brighten by going up each time.) None where it is not written as ours and
/// the packs' are.
fn rounded(text: &str) -> Option<String> {
    const MAIN: &str = "void main(";
    let (before, _) = text.split_once("out vec4 ").filter(|_| text.matches(MAIN).count() == 1)?;
    let name = text[before.len() + "out vec4 ".len()..].split_once(';')?.0;
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    plain.then(|| {
        let drawn = text.replace(MAIN, "void wavyDrawn(");
        format!("{drawn}\nuniform int {TO_HALVES};\nvoid main() {{\n  wavyDrawn();\n  if ({TO_HALVES} == 1) {name} += uintBitsToFloat(floatBitsToUint({name}) & 0xFF800000u) * (1.0 / 2048.0);\n  if ({TO_HALVES} == 2) {{ uvec4 wavyBits = floatBitsToUint({name}); {name} = uintBitsToFloat((wavyBits + 0xFFFu + ((wavyBits >> 13) & 1u)) & 0xFFFFE000u); }}\n}}\n")
    })
}

/// The programs made, by their shaders' marks -- or the card's words for why
/// not, kept too, so that none is tried on every frame. The card's thread and
/// the one that makes them share the programs themselves.
#[derive(Clone, Default)]
struct Programs(Arc<Mutex<HashMap<u64, Result<Program, String>>>>, Arc<OnceLock<Result<Arc<sketches::Programs>, String>>>);

impl Programs {
    /// programFor: a shader made into a program once.
    ///
    /// # Safety
    /// `gl` is current on this thread.
    unsafe fn program(&self, gl: &Gl, shader: &Shader) -> Result<Program, String> {
        let kept = |programs: &Programs| programs.0.lock().unwrap_or_else(|e| e.into_inner()).get(&shader.mark).cloned();
        if let Some(made) = kept(self) {
            return made;
        }
        // Not while the others are kept from theirs: a compiler takes long.
        let made = unsafe { make_program(gl, shader.text()) };
        if made.is_ok() {
            // Done, not only asked for, before the other thread draws with it.
            unsafe { gl.finish() };
        }
        self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(shader.mark).or_insert(made).clone()
    }

    /// Those that drawings told as outlines are drawn by, made once.
    ///
    /// # Safety
    /// `gl` is current on this thread.
    unsafe fn sketches(&self, gl: &Gl) -> Result<Arc<sketches::Programs>, String> {
        if let Some(made) = self.1.get() {
            return made.clone();
        }
        let made = unsafe { sketches::Programs::new(gl) }.map(Arc::new);
        if made.is_ok() {
            unsafe { gl.finish() };
        }
        self.1.get_or_init(|| made).clone()
    }

    /// Whatever is asked for made, and said that it is.
    ///
    /// # Safety
    /// `gl` is current on this thread.
    unsafe fn make(&self, gl: &Gl, make: Make) {
        let (why, reply) = unsafe {
            match make {
                Make::Shader { shader, reply } => (self.program(gl, &shader).err(), reply),
                Make::Sketches { reply } => (self.sketches(gl).err(), reply),
            }
        };
        let _ = reply.send(why);
    }
}

/// How many numbers a picture that steps are run over is given as: all of it, or as much
/// as the first of them makes something of.
fn given_count(steps: &[Step], width: i32, height: i32) -> usize {
    let (wide, high) = chain::made_of(steps, (width, height))[0].size;
    wide.max(0) as usize * high.max(0) as usize * 4
}

/// Shaders of the kinds given made into a program.
///
/// # Safety
/// `gl` is current on this thread.
unsafe fn program_of(gl: &Gl, parts: &[(u32, &str)]) -> Result<glow::Program, String> {
    let said = |log: String, else_: &str| if log.trim().is_empty() { else_.to_string() } else { log.trim().to_string() };
    unsafe {
        let program = gl.create_program()?;
        let mut made = Vec::new();
        let mut wrong = None;
        for &(kind, text) in parts {
            let s = match gl.create_shader(kind) {
                Ok(s) => s,
                Err(why) => {
                    wrong = Some(why);
                    break;
                }
            };
            gl.shader_source(s, text);
            gl.compile_shader(s);
            made.push(s);
            if !gl.get_shader_compile_status(s) {
                wrong = Some(said(gl.get_shader_info_log(s), "shader did not compile"));
                break;
            }
            gl.attach_shader(program, s);
        }
        if wrong.is_none() {
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                wrong = Some(said(gl.get_program_info_log(program), "shader did not link"));
            }
        }
        for s in made {
            gl.delete_shader(s);
        }
        match wrong {
            None => Ok(program),
            Some(why) => {
                gl.delete_program(program);
                Err(why)
            }
        }
    }
}

/// A program of the card's own work, and where the numbers it is told go:
/// asked for once, for the driver answers no question before it has done all it
/// was told till then.
struct Named {
    program: glow::Program,
    at: HashMap<&'static str, glow::UniformLocation>,
}

impl Named {
    unsafe fn new(gl: &Gl, parts: &[(u32, &str)], names: &[&'static str]) -> Result<Named, String> {
        unsafe {
            let program = program_of(gl, parts)?;
            let at = names.iter().filter_map(|&n| Some((n, gl.get_uniform_location(program, n)?))).collect();
            Ok(Named { program, at })
        }
    }

    /// Where `name` is, if it has it, looked up too.
    unsafe fn also(&mut self, gl: &Gl, name: &'static str) {
        if let Some(at) = unsafe { gl.get_uniform_location(self.program, name) } {
            self.at.insert(name, at);
        }
    }

    unsafe fn int(&self, gl: &Gl, name: &str, v: i32) {
        unsafe { gl.uniform_1_i32(self.at.get(name), v) }
    }

    unsafe fn two(&self, gl: &Gl, name: &str, v: (i32, i32)) {
        unsafe { gl.uniform_2_f32(self.at.get(name), v.0 as f32, v.1 as f32) }
    }

    unsafe fn two_ints(&self, gl: &Gl, name: &str, v: (i32, i32)) {
        unsafe { gl.uniform_2_i32(self.at.get(name), v.0, v.1) }
    }
}

unsafe fn make_program(gl: &Gl, shader: &str) -> Result<Program, String> {
    unsafe {
        let made = |text: &str| program_of(gl, &[(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, text)]);
        let program = match rounded(shader).map(|text| made(&text)) {
            Some(Ok(program)) => program,
            // (As it is; and what is wrong with it told of its own lines.)
            _ => made(shader)?,
        };
        let at = |name: &str| gl.get_uniform_location(program, name);
        let halves = at(TO_HALVES);
        if let Err(why) = gl.ready(program, if halves.is_some() { &[glow::RGBA32F, glow::RGBA16F] } else { &[glow::RGBA32F] }) {
            gl.delete_program(program);
            return Err(why);
        }
        Ok(Program {
            src: at("src"),
            original: at("wavyOriginalTexture"),
            source_size: at("sourceSize"),
            values: at("values"),
            depth: at("processingDepth"),
            seconds: at("wavySeconds"),
            frame: at("wavyFrame"),
            scale: at("wavyScale"),
            pass: at("wavyPass"),
            passes: at("wavyPasses"),
            box_: at("wavyBox"),
            from: at("wavyFrom"),
            has: at("wavyHas"),
            at: at("wavyAt"),
            halves,
            program,
        })
    }
}

/// An empty texture of a kind, read pixel by pixel.
unsafe fn plain_texture(gl: &Gl, inner: u32, (w, h): (i32, i32)) -> Result<glow::Texture, String> {
    unsafe {
        let texture = gl.create_texture()?;
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (what, how) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
        }
        if gl.settles() {
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, inner, w, h);
        } else {
            let (layout, channel) = match inner {
                glow::R32F => (glow::RED, glow::FLOAT),
                glow::R8 => (glow::RED, glow::UNSIGNED_BYTE),
                glow::RGBA16F | glow::RGBA32F => (glow::RGBA, glow::FLOAT),
                _ => (glow::RGBA, glow::UNSIGNED_BYTE),
            };
            gl.tex_image_2d(glow::TEXTURE_2D, 0, inner as i32, w, h, 0, layout, channel, glow::PixelUnpackData::Slice(None));
        }
        Ok(texture)
    }
}

/// Errors left by what ran before are not the next one's; whether there was one.
unsafe fn clear_errors(gl: &Gl) -> Option<u32> {
    let mut first = None;
    for _ in 0..16 {
        let error = unsafe { gl.get_error() };
        if error == glow::NO_ERROR {
            break;
        }
        first.get_or_insert(error);
    }
    first
}

/// The thread that makes shaders ready, on a context sharing the card's.
fn make_shaders(spare: context::Spare, programs: Programs, jobs: mpsc::Receiver<Make>, ready: mpsc::Sender<bool>) {
    // SAFETY: the context is taken up and used on this thread alone.
    let gl = unsafe { spare.take_up() };
    let _ = ready.send(gl.is_ok());
    let Ok(gl) = gl else { return };
    while let Ok(make) = jobs.recv() {
        // SAFETY: current here.
        unsafe { programs.make(&gl, make) };
    }
}

#[cfg(windows)]
mod context {
    //! An OpenGL context on a window never shown: WGL, as Windows gives it.
    use std::ffi::{c_void, CStr};

    use crate::Gl;

    type Handle = isize;

    #[repr(C)]
    struct WindowClass {
        style: u32,
        procedure: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
        class_extra: i32,
        window_extra: i32,
        instance: Handle,
        icon: Handle,
        cursor: Handle,
        background: Handle,
        menu: *const u16,
        name: *const u16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct PixelFormat {
        size: u16,
        version: u16,
        flags: u32,
        pixel_type: u8,
        colour_bits: u8,
        red_bits: u8,
        red_shift: u8,
        green_bits: u8,
        green_shift: u8,
        blue_bits: u8,
        blue_shift: u8,
        alpha_bits: u8,
        alpha_shift: u8,
        accum_bits: u8,
        accum_red: u8,
        accum_green: u8,
        accum_blue: u8,
        accum_alpha: u8,
        depth_bits: u8,
        stencil_bits: u8,
        aux_buffers: u8,
        layer_type: u8,
        reserved: u8,
        layer_mask: u32,
        visible_mask: u32,
        damage_mask: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WindowClass) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: Handle, menu: Handle, instance: Handle, param: *const c_void) -> Handle;
        fn DefWindowProcW(window: Handle, message: u32, w: usize, l: isize) -> isize;
        fn GetDC(window: Handle) -> Handle;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn ChoosePixelFormat(dc: Handle, format: *const PixelFormat) -> i32;
        fn SetPixelFormat(dc: Handle, format: i32, described: *const PixelFormat) -> i32;
    }
    #[link(name = "opengl32")]
    extern "system" {
        fn wglCreateContext(dc: Handle) -> Handle;
        fn wglMakeCurrent(dc: Handle, context: Handle) -> i32;
        fn wglDeleteContext(context: Handle) -> i32;
        fn wglGetProcAddress(name: *const u8) -> *const c_void;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn LoadLibraryW(name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// glow's functions, from the context current on this thread.
    unsafe fn functions() -> glow::Context {
        unsafe {
            let library = LoadLibraryW(wide("opengl32.dll").as_ptr());
            glow::Context::from_loader_function_cstr(|name: &CStr| {
                let p = wglGetProcAddress(name.as_ptr().cast());
                match p as isize {
                    0 | 1 | 2 | 3 | -1 => GetProcAddress(library, name.as_ptr().cast()),
                    _ => p,
                }
            })
        }
    }

    /// A second context sharing the first one's textures and programs, on a
    /// window of its own, for another thread to take up.
    pub struct Spare {
        dc: Handle,
        context: Handle,
    }

    impl Spare {
        /// # Safety
        /// Called on the thread that will use the context.
        pub unsafe fn take_up(self) -> Result<Gl, String> {
            unsafe {
                if wglMakeCurrent(self.dc, self.context) == 0 {
                    return Err("the second context would not be taken up".into());
                }
                Ok(Gl::OpenGl(functions()))
            }
        }
    }

    type Create = unsafe extern "system" fn(Handle, Handle, *const i32) -> Handle;

    /// A window never shown, and its device context in the pixel format wanted.
    unsafe fn hidden(name: &[u16], instance: Handle) -> Result<Handle, String> {
        unsafe {
            let title = wide("Wavy-Flo card");
            // WS_OVERLAPPEDWINDOW, never shown.
            let window = CreateWindowExW(0, name.as_ptr(), title.as_ptr(), 0x00CF_0000, 0, 0, 16, 16, 0, 0, instance, std::ptr::null());
            if window == 0 {
                return Err("no window for the card".into());
            }
            let dc = GetDC(window);
            let wanted = PixelFormat {
                size: std::mem::size_of::<PixelFormat>() as u16,
                version: 1,
                flags: 0x4 | 0x20 | 0x1, // draw to window, OpenGL, double buffered
                colour_bits: 32,
                alpha_bits: 8,
                ..Default::default()
            };
            let format = ChoosePixelFormat(dc, &wanted);
            if format == 0 || SetPixelFormat(dc, format, &wanted) == 0 {
                return Err("no pixel format for OpenGL".into());
            }
            Ok(dc)
        }
    }

    /// The context, current on this thread, and glow's functions loaded
    /// from it: OpenGL 4.3 core where the driver gives one, for the program's
    /// own blur, or 3.3, as the shaders are written for, else what its first
    /// context gives, if that is no older. With it one that shares its programs,
    /// where the driver gives that.
    ///
    /// # Safety
    /// Called on the thread that will use the context, once.
    pub unsafe fn make() -> Result<(Gl, Option<Spare>), String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let name = wide("WavyFloCard");
            let class = WindowClass {
                style: 0x0020, // CS_OWNDC
                procedure: DefWindowProcW,
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: 0,
                menu: std::ptr::null(),
                name: name.as_ptr(),
            };
            RegisterClassW(&class);
            let dc = hidden(&name, instance)?;
            let first = wglCreateContext(dc);
            if first == 0 || wglMakeCurrent(dc, first) == 0 {
                return Err("no OpenGL context".into());
            }
            let create = wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr().cast());
            let mut spare = None;
            if !create.is_null() {
                let create: Create = std::mem::transmute(create);
                for version in [(4, 3), (3, 3)] {
                    let attributes = [0x2091, version.0, 0x2092, version.1, 0x9126, 0x1, 0];
                    let modern = create(dc, 0, attributes.as_ptr());
                    if modern == 0 || wglMakeCurrent(dc, modern) == 0 {
                        wglMakeCurrent(dc, first);
                        continue;
                    }
                    wglDeleteContext(first);
                    if let Ok(beside) = hidden(&name, instance) {
                        let context = create(beside, modern, attributes.as_ptr());
                        spare = (context != 0).then_some(Spare { dc: beside, context });
                    }
                    break;
                }
            }
            let gl = functions();
            // Windows without a card's driver draws with an OpenGL 1.1 of its
            // own, where next to nothing asked for here is to be had.
            let version = glow::HasContext::version(&gl);
            if (version.major, version.minor) < (3, 3) {
                return Err(format!("its OpenGL is {}.{}, and 3.3 is needed", version.major, version.minor));
            }
            Ok((Gl::OpenGl(gl), spare))
        }
    }
}

#[cfg(target_vendor = "apple")]
mod context {
    //! The card as Apple's systems give it: a Mac by OpenGL or by Metal, an iPad by
    //! Metal alone. (And a Mac by an OpenGL ES made of it: what Android has, to be tried.)
    use crate::{metal, Gl};

    /// A second one that shares what the first has made, for another thread to take up.
    pub enum Spare {
        #[cfg(target_os = "macos")]
        OpenGl(crate::opengl::Spare),
        #[cfg(target_os = "macos")]
        Es(crate::es::Spare),
        Metal(metal::Spare),
    }

    impl Spare {
        /// # Safety
        /// Called on the thread that will use it.
        pub unsafe fn take_up(self) -> Result<Gl, String> {
            match self {
                #[cfg(target_os = "macos")]
                Spare::OpenGl(spare) => unsafe { spare.take_up() }.map(Gl::OpenGl),
                #[cfg(target_os = "macos")]
                Spare::Es(spare) => unsafe { spare.take_up() }.map(Gl::Es),
                Spare::Metal(spare) => spare.take_up().map(Gl::Metal),
            }
        }
    }

    /// Whether the card is reached through Metal: a Mac's is, unless WAVY_FLO_CARD is
    /// `opengl` or `es`. (The pictures are the same by all, and by Metal sooner there.)
    pub fn by_metal() -> bool {
        cfg!(target_os = "ios") || std::env::var_os("WAVY_FLO_CARD").is_none_or(|how| how != "opengl" && how != "es")
    }

    /// The card, to be used on this thread, and one that shares its programs.
    ///
    /// # Safety
    /// Called on the thread that will use it, once.
    pub unsafe fn make() -> Result<(Gl, Option<Spare>), String> {
        #[cfg(target_os = "macos")]
        if !by_metal() {
            if std::env::var_os("WAVY_FLO_CARD").is_some_and(|how| how == "es") {
                let (es, spare) = unsafe { crate::es::make() }?;
                return Ok((Gl::Es(es), spare.map(Spare::Es)));
            }
            let (gl, spare) = unsafe { crate::opengl::make() }?;
            return Ok((Gl::OpenGl(gl), spare.map(Spare::OpenGl)));
        }
        metal::make().map(|(metal, spare)| (Gl::Metal(metal), Some(Spare::Metal(spare))))
    }
}

#[cfg(target_os = "macos")]
mod opengl {
    //! An OpenGL context without a window: CGL, as macOS gives it. Its OpenGL
    //! ends at 4.1, so what needs 4.3 (compute) is not there.
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr::null_mut;

    #[link(name = "OpenGL", kind = "framework")]
    extern "C" {
        fn CGLChoosePixelFormat(wanted: *const i32, format: *mut *mut c_void, count: *mut i32) -> i32;
        fn CGLDestroyPixelFormat(format: *mut c_void) -> i32;
        fn CGLCreateContext(format: *mut c_void, share: *mut c_void, context: *mut *mut c_void) -> i32;
        fn CGLSetCurrentContext(context: *mut c_void) -> i32;
    }
    extern "C" {
        fn dlopen(name: *const c_char, how: i32) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// glow's functions, from the context current on this thread.
    unsafe fn functions() -> glow::Context {
        unsafe {
            let library = dlopen(c"/System/Library/Frameworks/OpenGL.framework/OpenGL".as_ptr(), 1); // RTLD_LAZY
            glow::Context::from_loader_function_cstr(|name: &CStr| {
                // glow reads a clock by the name it had as an extension
                // wherever OpenGL 4.5 is not there; here it has only its own.
                let name = match name.to_bytes() {
                    b"glGetQueryObjectuivEXT" => c"glGetQueryObjectuiv",
                    b"glGetQueryObjectui64vEXT" => c"glGetQueryObjectui64v",
                    _ => name,
                };
                dlsym(library, name.as_ptr()).cast_const()
            })
        }
    }

    /// A second context sharing the first one's textures and programs, for
    /// another thread to take up.
    pub struct Spare(*mut c_void);

    // SAFETY: a context is any thread's, one at a time; this is its only holder.
    unsafe impl Send for Spare {}

    impl Spare {
        /// # Safety
        /// Called on the thread that will use the context.
        pub unsafe fn take_up(self) -> Result<glow::Context, String> {
            unsafe {
                match CGLSetCurrentContext(self.0) {
                    0 => Ok(functions()),
                    e => Err(format!("the second context would not be taken up ({e})")),
                }
            }
        }
    }

    /// The context, current on this thread, and glow's functions loaded from
    /// it: OpenGL 4.1 core, else 3.3 (which macOS calls 3.2). With it one that
    /// shares its programs, where the system gives that.
    ///
    /// # Safety
    /// Called on the thread that will use the context, once.
    pub unsafe fn make() -> Result<(glow::Context, Option<Spare>), String> {
        const ACCELERATED: i32 = 73;
        const PROFILE: i32 = 99;
        const COLOUR_SIZE: i32 = 8;
        const ALPHA_SIZE: i32 = 11;
        unsafe {
            for core in [0x4100, 0x3200] {
                let wanted = [ACCELERATED, PROFILE, core, COLOUR_SIZE, 24, ALPHA_SIZE, 8, 0];
                let (mut format, mut count) = (null_mut(), 0);
                if CGLChoosePixelFormat(wanted.as_ptr(), &mut format, &mut count) != 0 || format.is_null() {
                    continue;
                }
                let (mut context, mut beside) = (null_mut(), null_mut());
                let made = CGLCreateContext(format, null_mut(), &mut context) == 0 && CGLSetCurrentContext(context) == 0;
                let spare = (made && CGLCreateContext(format, context, &mut beside) == 0).then_some(Spare(beside));
                CGLDestroyPixelFormat(format);
                if made {
                    return Ok((functions(), spare));
                }
            }
            Err("no OpenGL context".into())
        }
    }
}

#[cfg(target_os = "android")]
mod context {
    //! The card as Android gives it.
    use crate::{es, Gl};

    pub struct Spare(es::Spare);

    impl Spare {
        /// # Safety
        /// Called on the thread that will use it.
        pub unsafe fn take_up(self) -> Result<Gl, String> {
            unsafe { self.0.take_up() }.map(Gl::Es)
        }
    }

    /// The card, to be used on this thread, and one that shares its programs.
    ///
    /// # Safety
    /// Called on the thread that will use it, once.
    pub unsafe fn make() -> Result<(Gl, Option<Spare>), String> {
        let (es, spare) = unsafe { es::make() }?;
        Ok((Gl::Es(es), spare.map(Spare)))
    }
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
mod context {
    use crate::Gl;

    pub struct Spare;
    impl Spare {
        pub unsafe fn take_up(self) -> Result<Gl, String> {
            Err("no way to a card is known here".into())
        }
    }
    pub unsafe fn make() -> Result<(Gl, Option<Spare>), String> {
        Err("no way to a card is known here".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is drawn in half floats is the nearest there are to it, not the next
    /// below; and a picture that goes through them a dozen times comes out as it
    /// went in.
    /// An OpenGL without a card behind it is known by its name.
    #[test]
    fn a_card_that_is_none_is_known() {
        for name in ["llvmpipe (LLVM 19.1.7, 256 bits)", "D3D12 (Microsoft Basic Render Driver)", "GDI Generic", "Google SwiftShader", "Apple Software Renderer", "softpipe"] {
            assert!(pretended(name), "{name}");
        }
        for name in ["Apple M4", "NVIDIA GeForce RTX 3060/PCIe/SSE2", "AMD Radeon(TM) Graphics", "Intel(R) UHD Graphics 630", "D3D12 (Intel(R) UHD Graphics 620)", "Mesa Intel(R) HD Graphics 4000 (IVB GT2)", "SVGA3D; build: RELEASE;  LLVM;"] {
            assert!(!pretended(name), "{name}");
        }
    }

    #[test]
    fn halves_are_rounded_and_nothing_darkens() {
        let Some(card) = card() else { return };
        let shader = |line: &str| {
            Shader::new(format!("#version 330 core\nuniform sampler2D src;\nuniform float values[256];\nout vec4 result;\nvoid main() {{\n  vec4 p = texelFetch(src, ivec2(gl_FragCoord.xy), 0);\n  {line}\n}}\n"))
        };
        let step = |shader: &Shader, v: Vec<f32>, rounds: i32| Step {
            work: Work::Shader { shader: shader.clone(), uniforms: Uniforms { values: v, ..Default::default() }, rounds, part: None },
            through: 1.0,
            expected: None,
            halves: true,
            exact: false,
            seen: None,
        };
        let run = |given: Vec<u8>, steps: &[Step]| match card.chain(Picture::Bytes(given), 16, 16, steps, true).expect("drawn").0 {
            Picture::Bytes(b) => b,
            Picture::Floats(_) => panic!("bytes"),
        };
        // Two half floats next to one another, and numbers between them.
        let (low, high) = (0.199_951_17f32, 0.200_073_24f32);
        let (write, above) = (shader("result = vec4(vec3(values[0]), 1.0);"), shader("result = vec4(vec3(p.r > values[0] ? 1.0 : 0.0), 1.0);"));
        for (part, upper) in [(0.1f32, false), (0.45, false), (0.55, true), (0.9, true)] {
            let came = run(vec![255; 1024], &[step(&write, vec![low + (high - low) * part], 1), step(&above, vec![(low + high) / 2.0], 1)]);
            assert_eq!(came[0] > 127, upper, "{part} of the way");
        }
        let given: Vec<u8> = (0..256u32).flat_map(|k| [k as u8, k as u8 / 2, 0, 255]).collect();
        assert_eq!(run(given.clone(), &[step(&shader("result = p * 0.9999999;"), Vec::new(), 12)]), given);
    }

    /// A shader run on the card, round by round: the first round's output
    /// read by the second, the picture as it came still there to read.
    /// (Skipped where there is no card.)
    #[test]
    fn rounds_on_the_card() {
        let Some(card) = card() else {
            eprintln!("no card: {}", why_not());
            return;
        };
        let shader = "#version 330 core\nuniform sampler2D src;uniform sampler2D wavyOriginalTexture;uniform float values[256];uniform int wavyPass;\nout vec4 result;\nvoid main(){ivec2 p=ivec2(gl_FragCoord.xy);vec4 c=texelFetch(src,p,0);vec4 o=texelFetch(wavyOriginalTexture,p,0);\nresult=wavyPass==0?c+vec4(values[0]):c+o;}\n";
        let pixels = vec![0.25f32, 0.5, 0.0, 1.0, 1.0, 0.0, 0.5, 0.5];
        let u = Uniforms { values: vec![0.125], depth: 32, scale: 1.0, ..Default::default() };
        let out = card.run(shader, &pixels, 2, 1, &u, 2).expect("drawn");
        // Round 0: pixel + 0.125; round 1: that + the original.
        let expect: Vec<f32> = pixels.iter().map(|v| v + 0.125 + v).collect();
        assert_eq!(out, expect);
        assert!(card.problem(&Shader::new("#version 330 core\nout vec4 result;\nvoid main(){result=vec4(nonsense);}")).is_some());
        assert!(card.problem(&Shader::new(shader)).is_none());
        assert!(!card.description().is_empty());
    }

    /// Two steps in one go, 8 bits up and down: what each reads as the picture
    /// it was given is its own, one let through in part is laid over it, and
    /// the bytes come out as the processor rounds them. The next picture is
    /// smaller, in textures made for this one.
    #[test]
    fn a_chain_on_the_card() {
        let Some(card) = card() else {
            eprintln!("no card: {}", why_not());
            return;
        };
        const HEAD: &str = "#version 330 core\nuniform sampler2D src;uniform sampler2D wavyOriginalTexture;uniform float values[256];uniform vec2 sourceSize;uniform int wavyPass;\nout vec4 result;\n";
        // Half as bright, twice over; then as bright as it was given plus what is there.
        let halved = Shader::new(format!("{HEAD}void main(){{ivec2 p=ivec2(gl_FragCoord.xy);vec4 c=texelFetch(src,p,0);result=vec4(c.rgb*values[0],c.a);}}\n"));
        let doubled = Shader::new(format!("{HEAD}void main(){{ivec2 p=ivec2(gl_FragCoord.xy);vec4 c=texelFetch(src,p,0),o=texelFetch(wavyOriginalTexture,p,0);result=vec4(wavyPass==0?c.rgb:c.rgb+o.rgb,c.a);}}\n"));
        let step = |shader: &Shader, rounds: i32, through: f32| Step { work: Work::Shader { shader: shader.clone(), uniforms: Uniforms { values: vec![0.5], ..Default::default() }, rounds, part: None }, through, expected: None, halves: false, exact: false, seen: None };
        for (w, h) in [(40i32, 30i32), (7, 3), (70, 9)] {
            let bytes: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let a = (i * 13 % 256) as u8;
                    [((i * 5) % (i32::from(a) + 1)) as u8, ((i * 3) % (i32::from(a) + 1)) as u8, a, a]
                })
                .collect();
            // Halved twice, doubled once: half of it. Then a third step let
            // through by half: three quarters of that.
            let steps = [step(&halved, 2, 1.0), step(&doubled, 2, 1.0), step(&halved, 1, 0.5)];
            let (made, took) = card.chain(Picture::Bytes(bytes.clone()), w, h, &steps, true).expect("drawn");
            let Picture::Bytes(out) = made else { panic!("bytes asked for") };
            assert_eq!((out.len(), took.steps.len()), (bytes.len(), 3));
            for (n, (o, b)) in out.chunks_exact(4).zip(bytes.chunks_exact(4)).enumerate() {
                assert_eq!(o[3], b[3], "pixel {n}");
                for c in 0..3 {
                    let expect = f32::from(b[c]) * 0.375;
                    assert!((f32::from(o[c]) - expect).abs() <= 0.501, "pixel {n}: {} from {}", o[c], b[c]);
                }
            }
            // The same handed over and back as floats.
            let floats: Vec<f32> = bytes.iter().map(|&b| f32::from(b) / 255.0).collect();
            let (made, _) = card.chain(Picture::Floats(floats.clone()), w, h, &[step(&halved, 1, 1.0)], false).expect("drawn");
            let Picture::Floats(out) = made else { panic!("floats asked for") };
            assert!(out.chunks_exact(4).zip(floats.chunks_exact(4)).all(|(o, f)| o[0] == f[0] * 0.5 && o[3] == f[3]));
        }
        // Nothing done, the picture is given back.
        assert!(matches!(card.chain(Picture::Bytes(vec![7; 16]), 2, 2, &[], true), Err((Picture::Bytes(b), _)) if b == [7; 16]));
    }

    /// A step over a part of the picture makes of it, to the last bit, what it
    /// makes of that part cut out by itself, put back in its place, and leaves
    /// the rest as it was: among others, whether what comes before was drawn
    /// again or not, and in half floats too.
    #[test]
    fn a_step_over_a_part_is_that_part_by_itself() {
        let Some(card) = card() else { return };
        const HEAD: &str = "#version 330 core\nuniform sampler2D src;uniform sampler2D wavyOriginalTexture;uniform float values[256];uniform vec2 sourceSize;uniform vec4 wavyBox;uniform int wavyPass;\nout vec4 result;\n";
        // What lies on the other side of all it is given, by where it is of that;
        // and one that goes by the pixel alone.
        let turned = Shader::new(format!("{HEAD}void main(){{ivec2 p=ivec2(gl_FragCoord.xy);vec4 c=texelFetch(src,ivec2(sourceSize)-1-p,0),o=texelFetch(wavyOriginalTexture,p,0);\nresult=mix(c,o,0.25)*vec4(gl_FragCoord.xy/sourceSize,wavyBox.z*0.01+float(wavyPass)*values[0],1.0);}}\n"));
        let plain = Shader::new(format!("{HEAD}void main(){{vec4 c=texelFetch(src,ivec2(gl_FragCoord.xy),0);result=vec4(c.rgb*0.83+values[0]*0.07,c.a);}}\n"));
        let step = |shader: &Shader, v: f32, halves: bool, part: Option<Part>| Step {
            work: Work::Shader { shader: shader.clone(), uniforms: Uniforms { values: vec![v], box_: [4.0, 4.0, 40.0, 20.0], ..Default::default() }, rounds: 2, part },
            through: 0.7,
            expected: None,
            halves,
            exact: false,
            seen: None,
        };
        let (w, h) = (97i32, 61i32);
        let floats = |picture: Vec<f32>, (w, h): (i32, i32), steps: &[Step]| match card.chain(Picture::Floats(picture), w, h, steps, false).expect("drawn").0 {
            Picture::Floats(f) => f,
            Picture::Bytes(_) => panic!("floats"),
        };
        let bytes = |picture: Vec<u8>, steps: &[Step]| match card.chain(Picture::Bytes(picture), w, h, steps, true).expect("drawn").0 {
            Picture::Bytes(b) => b,
            Picture::Floats(_) => panic!("bytes"),
        };
        let given: Vec<u8> = (0..w * h).flat_map(|k| [(k * 5 % 200) as u8, (k * 3 % 199) as u8, (k * 7 % 190) as u8, 200 + (k % 56) as u8]).collect();
        let straight: Vec<f32> = given.chunks_exact(4).flat_map(|p| [0, 1, 2, 3].map(|c| f32::from(p[c]) / if c < 3 { f32::from(p[3]) } else { 255.0 })).collect();
        let parts = [Part { at: (13, 7), size: (50, 33) }, Part { at: (0, 0), size: (96, 61) }, Part { at: (90, 58), size: (7, 3) }, Part { at: (0, 0), size: (w, h) }];
        for part in parts {
            // (Thrice: the second time what the first step made is kept, and the
            // third time it is run on from there. The next part begins there.)
            for k in 0..3 {
                let steps = |halves: bool| [step(&plain, 1.0, halves, None), step(&turned, k as f32 * 0.1, halves, Some(part)), step(&plain, k as f32, halves, None)];
                let [first, middle, last] = steps(false);
                let mut by_hand = floats(straight.clone(), (w, h), &[first]);
                let rows = |from: i32| {
                    let at = ((part.at.1 + from) * w + part.at.0) as usize * 4;
                    at..at + part.size.0 as usize * 4
                };
                let cut: Vec<f32> = (0..part.size.1).flat_map(|y| by_hand[rows(y)].iter().copied()).collect();
                let Work::Shader { shader, uniforms, rounds, .. } = middle.work else { panic!("a shader") };
                let alone = Step { work: Work::Shader { shader, uniforms, rounds, part: None }, ..step(&turned, 0.0, false, None) };
                let made = floats(cut, part.size, &[alone]);
                for y in 0..part.size.1 {
                    let row = part.size.0 as usize * 4;
                    by_hand[rows(y)].copy_from_slice(&made[y as usize * row..][..row]);
                }
                let by_hand = floats(by_hand, (w, h), &[last]);
                let whole = floats(straight.clone(), (w, h), &steps(false));
                assert!(whole.iter().zip(&by_hand).all(|(a, b)| a.to_bits() == b.to_bits()), "{part:?}, time {k}");
                // To bytes, in whole floats or halves: the same but for the rounding.
                for halves in [false, true] {
                    let made = bytes(given.clone(), &steps(halves));
                    for (at, (made, p)) in made.chunks_exact(4).zip(by_hand.chunks_exact(4)).enumerate() {
                        for c in 0..4 {
                            let expect = (p[c].clamp(0.0, 1.0) * if c < 3 { p[3].clamp(0.0, 1.0) } else { 1.0 }) * 255.0;
                            assert!((f32::from(made[c]) - expect).abs() <= 0.75, "{part:?}, time {k}, halves {halves}, pixel {at}: {} for {expect}", made[c]);
                        }
                    }
                }
            }
        }
        // One that does not lie within the picture is not drawn.
        for part in [Part { at: (-1, 0), size: (5, 5) }, Part { at: (93, 0), size: (5, 5) }, Part { at: (0, 57), size: (5, 5) }, Part { at: (3, 3), size: (0, 5) }, Part { at: (i32::MAX, 0), size: (i32::MAX, 5) }] {
            assert!(card.chain(Picture::Bytes(given.clone()), w, h, &[step(&plain, 1.0, false, Some(part))], true).is_err(), "{part:?}");
        }
    }
}
