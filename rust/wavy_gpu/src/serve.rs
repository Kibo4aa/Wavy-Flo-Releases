//! The card's thread. It does what it is asked in turn, and never waits for the
//! card while there is anything left to ask of it: a chain or a frame is asked
//! for, a fence set behind it, and the next begun; what is to come back is
//! handed over once its fence is passed. So the processor makes one layer's
//! picture ready while the card runs another's effects, and frames being drawn
//! beside one another keep it busy between them.
//!
//! In turn, but in two lines: what somebody waits for goes before what is made
//! ahead of time, however much of that was asked for first -- after whatever of
//! it it is itself made of. And of the latter the card is never told more than it
//! draws in a moment: what it was told it cannot be told to leave.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::chain::{self, Chains, Into, Picture, Source, Step};
use crate::again::Mark;
use crate::down::{Pack, Packs};
use crate::load::Load;
use crate::sketches::{self, Drew, Flock, Sketches};
use crate::stage::{self, Spent};
use crate::still::{Pictures, Still};
use crate::worked::Worked;
use crate::{clear_errors, context, make_shaders, Able, Drawn, Gl, Programs, Seen, Shader, Sight, Staged, Told, Up};

/// Something to be made ready: the answer is none when it is, else why not.
pub(crate) enum Make {
    Shader { shader: Shader, reply: mpsc::Sender<Option<String>> },
    /// What drawings told as outlines are drawn by.
    Sketches { reply: mpsc::Sender<Option<String>> },
}

/// Who a chain is for: somebody waiting for it, or somebody to be told what it
/// took.
pub(crate) enum Answer {
    Reply(mpsc::Sender<Drawn>),
    Told(Option<Told>),
}

pub(crate) enum Job {
    Chain { source: Source, mark: Option<Mark>, width: i32, height: i32, steps: Vec<Step>, into: Into, answer: Answer },
    Make(Make),
    /// A frame that comes back in `out`.
    Stage { work: Worked, out: Pixmap, asked: Instant, reply: mpsc::Sender<Staged> },
    /// A frame that stays on the card.
    Hold { work: Worked, into: Arc<Still>, asked: Instant },
    /// Drawings told as outlines, side by side in a picture that stays there.
    Sketches { flock: Flock, into: Arc<Still>, told: sketches::Told },
    /// The pixels of a picture that is there, into `out`.
    Down { mark: u64, out: Pixmap, reply: mpsc::Sender<Option<Pixmap>> },
    /// What is kept let go of (`slims`).
    Slim,
}

/// A job, whether it is one of those nobody waits for yet, and what it brings.
pub(crate) struct Asked {
    pub(crate) job: Job,
    pub(crate) behind: bool,
    pub(crate) load: Load,
}

impl Job {
    /// Whether it reads a picture that is yet to be made: what makes it is behind.
    fn lacks(&self, held: &Pictures) -> bool {
        let to_come = |still: &Arc<Still>| !still.is_here() && !still.is_there() && !still.lost();
        match self {
            Job::Chain { source: Source::Still { still, .. }, .. } => to_come(still),
            Job::Stage { work, .. } | Job::Hold { work, .. } => work.pictures.iter().any(|(still, _)| to_come(still)),
            Job::Down { mark, .. } => held.found(*mark).is_none(),
            Job::Chain { .. } | Job::Sketches { .. } | Job::Make(_) | Job::Slim => false,
        }
    }

    /// The bytes of the pictures that are in memory for nothing but this.
    pub(crate) fn brings(&self) -> usize {
        let own = |still: &Arc<Still>| if still.is_here() && Arc::strong_count(still) == 1 { still.bytes() } else { 0 };
        match self {
            Job::Chain { source: Source::Given(Picture::Bytes(given)), .. } => given.len(),
            Job::Chain { source: Source::Given(Picture::Floats(given)), .. } => given.len() * 4,
            Job::Chain { source: Source::Still { still, .. }, .. } => own(still),
            Job::Stage { work, .. } | Job::Hold { work, .. } => work.pictures.iter().map(|(still, _)| own(still)).sum(),
            Job::Sketches { flock, .. } => flock.bytes(),
            Job::Down { .. } | Job::Make(_) | Job::Slim => 0,
        }
    }

    /// Whether nobody has the picture it is for any more.
    fn in_vain(&self) -> bool {
        match self {
            Job::Chain { into: Into::Still(still), .. } | Job::Hold { into: still, .. } | Job::Sketches { into: still, .. } => Arc::strong_count(still) == 1,
            _ => false,
        }
    }
}

/// What the card was asked for and is still drawing, since when.
struct Due {
    since: Instant,
    fence: glow::Fence,
    waits: Waits,
}

enum Waits {
    Chain { ran: chain::Ran, pack: Option<Pack>, given: Option<Picture>, bytes: bool, count: usize, answer: Answer },
    Stage { pack: Pack, out: Pixmap, spent: Spent, asked: Instant, reply: mpsc::Sender<Staged> },
    Down { pack: Pack, out: Pixmap, reply: mpsc::Sender<Option<Pixmap>> },
    Sketches { clock: Option<glow::Query>, told: sketches::Told },
}

/// How long the card's textures are kept with nothing asked of it.
const IDLE: Duration = Duration::from_secs(3);
/// How much may be asked of the card before the first of it is waited for.
const DEEP: usize = 24;
/// How long the card may take over what nobody waits for yet, about.
const A_WHILE: Duration = Duration::from_millis(8);
/// How long the oldest is waited for at a time while nothing else is asked, and
/// how often it is looked for while there is.
const A_MOMENT: Duration = Duration::from_micros(250);
/// Where the card has no clock of its own, so many flocks are timed to begin with, and
/// one in so many after that.
const TIMED_FIRST: u32 = 4;
const TIMED: u32 = 16;
/// So many pictures left on the card with nobody asking whether all went well.
const UNSURE: usize = 64;

/// What the frames that stayed on the card took, and how many they were.
static HELD: Mutex<Option<(Spent, usize)>> = Mutex::new(None);

pub(crate) fn held_spent() -> (Spent, usize) {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default()
}

struct Server {
    gl: Gl,
    programs: Programs,
    chains: Chains,
    /// Putting frames together, made the first time it is asked for.
    stage: Option<Result<stage::Stage, String>>,
    /// Drawing what is told as outlines, the same; and what its time is told by.
    sketches: Option<Result<Sketches, String>>,
    clocks: Vec<glow::Query>,
    flocks: u32,
    held: Pictures,
    packs: Packs,
    /// For reading a picture back through.
    through: glow::Framebuffer,
    /// The pictures it left on the card since it was last asked whether all went
    /// well. It is asked seldom: the driver does what it is told by a thread of
    /// its own, and answers nothing before it has done all of it.
    unsure: Vec<Weak<Still>>,
    looked: Instant,
    due: VecDeque<Due>,
    /// What is to be done yet, each with its number in the order all of it was
    /// asked for in: what somebody waits for, and what nobody does.
    first: VecDeque<(u64, (Job, Load))>,
    behind: VecDeque<(u64, (Job, Load))>,
    asked: u64,
    seen: Arc<Seen>,
    /// What is done with goes to a thread that has nothing to do but let go of
    /// it: a crowd's outlines take longer to give back than to draw.
    done: mpsc::Sender<Done>,
}

type Done = (Box<dyn Any + Send>, Load);

/// The card's thread: its context made, then every job in turn.
pub(crate) fn serve(jobs: mpsc::Receiver<Asked>, ready: mpsc::Sender<Result<Up, String>>, seen: Arc<Seen>) {
    // SAFETY: the context is made and used on this thread alone.
    let (gl, spare) = match unsafe { context::make() } {
        Ok(made) => made,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    // SAFETY: current on this thread, here and in all that follows.
    let description = unsafe { gl.get_parameter_string(glow::RENDERER) };
    if crate::pretended(&description) && std::env::var_os("WAVY_FLO_ANY_CARD").is_none() {
        let _ = ready.send(Err(format!("its OpenGL is worked out by the processor ({description})")));
        return;
    }
    let programs = Programs::default();
    // SAFETY: as above.
    let made = unsafe { Chains::new(&gl, programs.clone()).and_then(|chains| Ok((chains, gl.create_framebuffer()?, Pictures::new(&gl)))) };
    let (chains, through, held) = match made {
        Ok(made) => made,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let maker = spare.and_then(|spare| {
        let (send, receive) = mpsc::channel::<Make>();
        let (say, up) = mpsc::channel();
        let programs = programs.clone();
        std::thread::Builder::new().name("wavy-gpu-maker".into()).spawn(move || make_shaders(spare, programs, receive, say)).ok()?;
        up.recv().unwrap_or(false).then_some(send)
    });
    let limit = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) };
    let _ = ready.send(Ok((description, maker, chains.blurs(), limit, unsafe { Able::of(&gl) })));
    let (done, with) = mpsc::channel::<Done>();
    let _ = std::thread::Builder::new().name("wavy-gpu-done".into()).spawn(move || with.into_iter().for_each(drop));
    let mut server = Server { gl, programs, chains, seen, stage: None, sketches: None, clocks: Vec::new(), flocks: 0, held, packs: Packs::default(), through, unsure: Vec::new(), looked: Instant::now(), due: VecDeque::new(), first: VecDeque::new(), behind: VecDeque::new(), asked: 0, done };
    server.go_on(jobs);
}

/// Those behind among the first, in the order all of them were asked for in: some
/// are made of what the first were asked for before them, as some of the first are
/// of theirs -- put before what it is made of, a picture is lost.
fn in_one_line<T>(first: &mut VecDeque<(u64, T)>, behind: &mut VecDeque<(u64, T)>) {
    if !behind.is_empty() {
        first.append(behind);
        first.make_contiguous().sort_by_key(|(number, _)| *number);
    }
}

impl Server {
    fn go_on(&mut self, jobs: mpsc::Receiver<Asked>) {
        loop {
            // Whatever has come handed over, in the order it was asked for.
            while self.due.len() >= DEEP || self.looked.elapsed() >= A_MOMENT {
                if !self.came(if self.due.len() >= DEEP { Duration::from_millis(500) } else { Duration::ZERO }) {
                    break;
                }
            }
            let ended = self.line_up(&jobs);
            if let Some((job, load)) = self.turn() {
                let seen = self.seen.clone();
                let Some(_seen) = self.in_sight(&seen) else {
                    self.refuse(job);
                    continue;
                };
                if self.gl.failed().is_some() {
                    self.start_over();
                }
                self.take(job, load);
            } else if !self.due.is_empty() {
                self.came(if ended { Duration::from_secs(1) } else { A_MOMENT });
            } else {
                match self.next(&jobs) {
                    Some(asked) => self.stand(asked),
                    None => return,
                }
            }
        }
    }

    /// Once the card may be asked for something, None where it is not to be waited for.
    /// What is kept is let go of first, where that is asked for meanwhile.
    fn in_sight<'a>(&mut self, seen: &'a Seen) -> Option<MutexGuard<'a, Sight>> {
        loop {
            let mut now = seen.turn();
            if !std::mem::take(&mut now.slims) {
                return (!now.hidden).then_some(now);
            }
            drop(now);
            self.slim();
        }
    }

    /// What was asked for is to be done without the card.
    fn refuse(&mut self, job: Job) {
        const WHY: &str = crate::UNSEEN;
        match job {
            Job::Chain { source, into, answer, .. } => match (into, answer) {
                (_, Answer::Reply(reply)) => {
                    let given = if let Source::Given(picture) = source { picture } else { Picture::Bytes(Vec::new()) };
                    let _ = reply.send(Err((given, WHY.into())));
                }
                (Into::Still(still), Answer::Told(_)) => still.lose(),
                (_, Answer::Told(_)) => {}
            },
            Job::Stage { reply, .. } => {
                let _ = reply.send(Err(WHY.into()));
            }
            Job::Hold { into, .. } => into.lose(),
            Job::Sketches { into, told, .. } => {
                into.lose();
                told(Drew::Unasked);
            }
            Job::Down { reply, .. } => {
                let _ = reply.send(None);
            }
            // (Nothing is drawn for these.)
            Job::Make(_) | Job::Slim => self.take(job, Load::of(0, false)),
        }
    }

    fn stand(&mut self, Asked { job, behind, load }: Asked) {
        self.asked += 1;
        if behind { &mut self.behind } else { &mut self.first }.push_back((self.asked, (job, load)));
    }

    /// Whoever has come put in line; whether nobody ever will again.
    fn line_up(&mut self, jobs: &mpsc::Receiver<Asked>) -> bool {
        // (Waited for by now, what was asked for while nobody did: it would stand
        // there for as long as there is more to do.)
        if crate::are_waited_for() {
            in_one_line(&mut self.first, &mut self.behind);
        }
        let waiting = self.first.len();
        let ended = loop {
            match jobs.try_recv() {
                Ok(asked) => self.stand(asked),
                Err(why) => break why == mpsc::TryRecvError::Disconnected,
            }
        };
        if self.first.len() > waiting && !self.behind.is_empty() {
            // What nobody wants any more left: the last first, for what they were
            // to be made of goes with them.
            for at in (0..self.behind.len()).rev() {
                if self.behind[at].1 .0.in_vain() {
                    self.behind.remove(at);
                }
            }
        }
        ended
    }

    /// Whose turn it is: none's while the card has enough to do with what nobody
    /// waits for.
    fn turn(&mut self) -> Option<(Job, Load)> {
        let next = match self.first.front() {
            Some((_, (job, _))) if job.lacks(&self.held) && !self.behind.is_empty() => self.behind.pop_front(),
            Some(_) => self.first.pop_front(),
            None if self.due.front().is_some_and(|d| d.since.elapsed() >= A_WHILE) => None,
            None => self.behind.pop_front(),
        };
        next.map(|(_, next)| next)
    }

    /// The next job, with nothing under way: waited for.
    fn next(&mut self, jobs: &mpsc::Receiver<Asked>) -> Option<Asked> {
        if !self.unsure.is_empty() {
            let _ = self.went_well();
        }
        match jobs.recv_timeout(IDLE) {
            Ok(job) => Some(job),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.trim();
                jobs.recv().ok()
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }

    /// Whether all the card was told till now went well, asked of it.
    fn went_well(&mut self) -> Result<(), String> {
        let error = unsafe { clear_errors(&self.gl) };
        self.sure(error.is_none());
        self.held.fresh = false;
        error.map_or(Ok(()), |error| Err(format!("the card failed (OpenGL error 0x{error:x})")))
    }

    /// The card failed in something, and what it was asked for since may be made of that:
    /// nothing it has is counted on any more. Pictures that are in memory too go up again
    /// when they are next read, the others are lost; whoever waits for what is under way
    /// is told that it did not come back.
    fn start_over(&mut self) {
        self.sure(false);
        self.chains.forget();
        self.held.start_over(&self.gl);
    }

    /// The same where it is worth asking: something was made anew for the job
    /// just begun, or much was done since.
    fn made_anew(&mut self) -> Result<(), String> {
        if self.held.fresh || self.unsure.len() >= UNSURE { self.went_well() } else { Ok(()) }
    }

    /// Something came back, or did not: then the card is asked what went wrong.
    fn came_well(&mut self, well: bool) {
        if !well {
            let _ = self.went_well();
        }
    }

    /// It was asked: what it left there unseen is lost where not all went well.
    fn sure(&mut self, well: bool) {
        for still in self.unsure.drain(..).filter(|_| !well) {
            if let Some(still) = still.upgrade() {
                still.lose();
            }
        }
    }

    /// Whether the oldest of what was asked for is there, waited for as long as
    /// `most`: handed over then.
    fn came(&mut self, most: Duration) -> bool {
        self.looked = Instant::now();
        let Some(first) = self.due.front() else { return false };
        // SAFETY: as all that asks the card for something here: on its thread.
        let said = unsafe { self.gl.client_wait_sync(first.fence, glow::SYNC_FLUSH_COMMANDS_BIT, most.as_nanos() as i32) };
        // (What cannot be waited for is waited for as it is read.)
        if said == glow::TIMEOUT_EXPIRED {
            return false;
        }
        if let Some(due) = self.due.pop_front() {
            unsafe { self.gl.delete_sync(due.fence) };
            self.hand_over(due.waits);
        }
        true
    }

    /// A fence set behind what was asked last, for it to be handed over when it
    /// is passed; at once where the card makes none.
    fn wait_for(&mut self, waits: Waits) {
        let fence = unsafe {
            let fence = self.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0);
            self.gl.flush();
            fence
        };
        match fence {
            Ok(fence) => self.due.push_back(Due { since: Instant::now(), fence, waits }),
            Err(_) => self.hand_over(waits),
        }
    }

    /// `load`: gone with the pictures the job brings.
    fn take(&mut self, job: Job, load: Load) {
        match job {
            Job::Chain { source, mark, width, height, steps, into, answer } => {
                // Nobody has the picture any more: it need not be made.
                if matches!(&into, Into::Still(still) if Arc::strong_count(still) == 1) {
                    return;
                }
                let asked = unsafe { self.chains.begin(&self.gl, &mut self.held, &mut self.packs, (&source, mark), width, height, &steps, &into) };
                let asked = match asked {
                    Ok((ran, pack)) => match self.made_anew() {
                        Ok(()) => Ok((ran, pack)),
                        Err(why) => {
                            self.packs.extend(pack);
                            self.chains.forget();
                            Err(why)
                        }
                    },
                    Err(why) => {
                        let _ = self.went_well();
                        Err(why)
                    }
                };
                let (wide, high) = chain::made_of(&steps, (width, height)).last().map_or((width, height), |last| last.size);
                let count = wide as usize * high as usize * 4;
                let given = match source {
                    Source::Given(picture) => Some(picture),
                    Source::Still { .. } => None,
                };
                match (asked, into, answer) {
                    (Ok((ran, pack)), into, answer) => {
                        if let Into::Still(still) = &into {
                            self.unsure.push(Arc::downgrade(still));
                        }
                        self.wait_for(Waits::Chain { ran, pack, given: given.filter(|_| matches!(answer, Answer::Reply(_))), bytes: matches!(into, Into::Bytes), count, answer });
                        self.let_go();
                    }
                    (Err(why), _, Answer::Reply(reply)) => {
                        let _ = reply.send(Err((given.unwrap_or(Picture::Bytes(Vec::new())), why)));
                    }
                    (Err(_), Into::Still(still), Answer::Told(_)) => still.lose(),
                    (Err(_), ..) => {}
                }
            }
            Job::Make(make) => unsafe { self.programs.make(&self.gl, make) },
            Job::Stage { work, out, asked, reply } => {
                let waited = asked.elapsed().as_secs_f64() * 1000.0;
                match self.perform(&work, (out.width(), out.height()), None) {
                    Ok((Some(pack), spent)) => self.wait_for(Waits::Stage { pack, out, spent: Spent { waited, ..spent }, asked: Instant::now(), reply }),
                    Ok((None, _)) => {
                        let _ = reply.send(Err("no frame".into()));
                    }
                    Err(why) => {
                        let _ = reply.send(Err(why));
                    }
                }
                let _ = self.done.send((Box::new(work), load));
                self.let_go();
            }
            Job::Hold { work, into, asked } => {
                if Arc::strong_count(&into) == 1 {
                    return;
                }
                let waited = asked.elapsed().as_secs_f64() * 1000.0;
                match self.perform(&work, (into.width(), into.height()), Some(&into)) {
                    Ok((_, spent)) => {
                        self.unsure.push(Arc::downgrade(&into));
                        unsafe { self.gl.flush() };
                        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
                        let (all, many) = held.get_or_insert_with(Default::default);
                        all.add(&Spent { waited, ..spent });
                        *many += 1;
                    }
                    Err(_) => into.lose(),
                }
                let _ = self.done.send((Box::new(work), load));
                self.let_go();
            }
            Job::Sketches { flock, into, told } => {
                if Arc::strong_count(&into) == 1 {
                    return;
                }
                match self.sketched(&flock, &into) {
                    Ok(clock) => {
                        self.unsure.push(Arc::downgrade(&into));
                        self.wait_for(Waits::Sketches { clock, told });
                    }
                    Err(_) => {
                        into.lose();
                        told(Drew::Not);
                    }
                }
                let _ = self.done.send((Box::new(flock), load));
                self.let_go();
            }
            Job::Down { mark, out, reply } => {
                let answer = match self.held.found(mark) {
                    Some(Ok((texture, size))) => match unsafe { self.packs.ask_texture(&self.gl, self.through, texture, size) } {
                        Ok(pack) => return self.wait_for(Waits::Down { pack, out, reply }),
                        Err(_) => None,
                    },
                    Some(Err(down)) => Some(down),
                    None => None,
                };
                let _ = reply.send(answer);
            }
            // (Done on the way here.)
            Job::Slim => {}
        }
    }

    fn perform(&mut self, work: &Worked, (width, height): (u32, u32), into: Option<&Arc<Still>>) -> Result<(Option<Pack>, Spent), String> {
        let gl = &self.gl;
        let stage = self.stage.get_or_insert_with(|| unsafe { stage::Stage::new(gl) });
        let stage = stage.as_mut().map_err(|why| why.clone())?;
        let begun = unsafe { stage.begin(gl, &mut self.held, &mut self.packs, work, width as i32, height as i32, into) };
        match begun {
            Ok((pack, spent)) => match self.made_anew() {
                Ok(()) => Ok((pack, spent)),
                Err(why) => {
                    self.packs.extend(pack);
                    Err(why)
                }
            },
            Err(why) => {
                let _ = self.went_well();
                Err(why)
            }
        }
    }

    /// Drawings told as outlines drawn: what tells how long that takes the card, where it is
    /// timed.
    fn sketched(&mut self, flock: &Flock, into: &Arc<Still>) -> Result<Option<glow::Query>, String> {
        let gl = &self.gl;
        let programs = &self.programs;
        let sketches = self.sketches.get_or_insert_with(|| unsafe { programs.sketches(gl).and_then(|programs| Sketches::new(gl, programs)) });
        let sketches = sketches.as_mut().map_err(|why| why.clone())?;
        let timed = gl.has_a_clock() || self.flocks < TIMED_FIRST || self.flocks.is_multiple_of(TIMED);
        self.flocks = self.flocks.wrapping_add(1);
        let clock = match self.clocks.pop() {
            _ if !timed => None,
            Some(clock) => Some(clock),
            None => Some(unsafe { gl.create_query()? }),
        };
        let drawn = unsafe {
            if let Some(clock) = clock {
                gl.begin_query(glow::TIME_ELAPSED, clock);
            }
            let drawn = sketches.draw(gl, &mut self.held, flock, into);
            if timed {
                gl.end_query(glow::TIME_ELAPSED);
            }
            drawn
        };
        let well = match drawn {
            Ok(()) => self.made_anew(),
            Err(why) => {
                let _ = self.went_well();
                Err(why)
            }
        };
        match well {
            Ok(()) => Ok(clock),
            Err(why) => {
                self.clocks.extend(clock);
                Err(why)
            }
        }
    }

    /// What has come back handed over to whoever waits for it.
    fn hand_over(&mut self, waits: Waits) {
        let gl = &self.gl;
        match waits {
            Waits::Chain { ran, pack, given, bytes, count, answer } => {
                let mut took = unsafe { self.chains.took(gl, ran) };
                let reply = match answer {
                    Answer::Reply(reply) => reply,
                    Answer::Told(told) => {
                        if let Some(told) = told {
                            told(took);
                        }
                        return;
                    }
                };
                let began = Instant::now();
                let given = given.unwrap_or(Picture::Bytes(Vec::new()));
                let Some(pack) = pack else {
                    let _ = reply.send(Err((given, "nothing came back".into())));
                    return;
                };
                // Into the memory of the picture that went up, where that is of
                // its kind; it is as it was until then.
                let answer = match (given, bytes) {
                    (Picture::Bytes(mut out), true) if out.len() == count => match unsafe { self.packs.take(gl, pack, &mut out[..]) } {
                        Ok(()) => Ok(Picture::Bytes(out)),
                        Err(why) => Err((Picture::Bytes(out), why)),
                    },
                    (Picture::Floats(mut out), false) if out.len() == count => match unsafe { self.packs.take(gl, pack, bytes_of(&mut out)) } {
                        Ok(()) => Ok(Picture::Floats(out)),
                        Err(why) => Err((Picture::Floats(out), why)),
                    },
                    (given, true) => {
                        match unsafe { self.packs.take_new::<u8>(gl, pack, count) } {
                            Ok(out) => Ok(Picture::Bytes(out)),
                            Err(why) => Err((given, why)),
                        }
                    }
                    (given, false) => {
                        match unsafe { self.packs.take_new::<f32>(gl, pack, count) } {
                            Ok(out) => Ok(Picture::Floats(out)),
                            Err(why) => Err((given, why)),
                        }
                    }
                };
                took.whole += began.elapsed().as_secs_f64() * 1000.0;
                self.came_well(answer.is_ok());
                let _ = reply.send(answer.map(|made| (made, took)));
            }
            Waits::Stage { pack, mut out, spent, asked, reply } => {
                let came = unsafe { self.packs.take(gl, pack, out.data_mut()) };
                self.came_well(came.is_ok());
                let _ = reply.send(came.map(|()| (out, Spent { coming: asked.elapsed().as_secs_f64() * 1000.0, ..spent })));
            }
            Waits::Down { pack, mut out, reply } => {
                let came = unsafe { self.packs.take(gl, pack, out.data_mut()) };
                self.came_well(came.is_ok());
                let _ = reply.send(came.ok().map(|()| out));
            }
            Waits::Sketches { clock, told } => {
                let Some(clock) = clock else { return told(Drew::Untimed) };
                let took = unsafe { gl.get_query_parameter_u32(clock, glow::QUERY_RESULT) };
                self.clocks.push(clock);
                told(Drew::In(f64::from(took) / 1e6));
            }
        }
    }

    fn let_go(&mut self) {
        unsafe { self.held.let_go(&self.gl, &mut self.packs, self.through) }
    }

    /// Nothing has been asked for a while: what is held much of given back.
    fn trim(&mut self) {
        let seen = self.seen.clone();
        let Some(_seen) = self.in_sight(&seen) else { return };
        unsafe {
            self.held.trim(&self.gl, &mut self.packs, self.through);
            self.packs.trim(&self.gl);
            self.chains.trim(&self.gl, &mut self.held);
            if let Some(Ok(stage)) = &mut self.stage {
                stage.trim(&self.gl, &mut self.held, stage::KEPT);
            }
            if let Some(Ok(sketches)) = &mut self.sketches {
                sketches.trim(&self.gl, &mut self.held, 0);
            }
            self.gl.rest();
        }
    }

    /// All given back that can be made again or is in memory too. (The card is asked for
    /// nothing: it may be that it would do nothing.)
    fn slim(&mut self) {
        unsafe {
            self.held.slim(&self.gl);
            self.packs.trim(&self.gl);
            self.chains.slim(&self.gl, &mut self.held);
            if let Some(Ok(stage)) = &mut self.stage {
                stage.trim(&self.gl, &mut self.held, 0);
            }
            if let Some(Ok(sketches)) = &mut self.sketches {
                sketches.trim(&self.gl, &mut self.held, 0);
            }
            self.gl.rest();
        }
    }
}

fn bytes_of(floats: &mut [f32]) -> &mut [u8] {
    // SAFETY: floats seen as the bytes they are.
    unsafe { std::slice::from_raw_parts_mut(floats.as_mut_ptr().cast::<u8>(), std::mem::size_of_val(floats)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_behind_take_their_place_in_the_line() {
        let line = |numbers: &[u64]| numbers.iter().map(|&n| (n, n * 10)).collect::<VecDeque<_>>();
        let (mut first, mut behind) = (line(&[2, 5, 6]), line(&[1, 3, 4, 7]));
        in_one_line(&mut first, &mut behind);
        assert_eq!((first, behind), (line(&[1, 2, 3, 4, 5, 6, 7]), line(&[])));
        let (mut first, mut behind) = (line(&[]), line(&[8, 9]));
        in_one_line(&mut first, &mut behind);
        assert_eq!((first, behind), (line(&[8, 9]), line(&[])));
    }
}
