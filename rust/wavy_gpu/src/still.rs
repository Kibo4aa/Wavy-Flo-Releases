//! A picture that may stay on the card. What a layer is shown through is made
//! by the processor or by the card, and read by either: a `Still` is in memory,
//! on the card, or both, and nothing is carried between the two but what is
//! asked for. Effects run over one that is on the card read it there, the
//! frame is put together from it there, and its pixels come down only when
//! something that only the processor does -- an effect written for it, a
//! plug-in of any kind, a file to be written -- reads them (`Still::pixels`).
//!
//! Whoever asks the card for a picture has it at once, before it is drawn: the
//! card does what it is asked in turn, so whatever is asked of it with that
//! picture afterwards finds it made. One it could not make after all is `lost`:
//! how many were is counted, for a frame made of them to be made again without
//! the card.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};

use tiny_skia::Pixmap;

use crate::down::Packs;
use crate::holds::{self, Holds, Noted};
use crate::room::Room;
use crate::up::Ups;
use crate::{plain_texture, Gl};

/// A picture, 8 bits a channel, premultiplied, its rows top down.
pub struct Still {
    width: u32,
    height: u32,
    /// What the card's thread knows it by.
    mark: u64,
    here: OnceLock<Pixmap>,
    /// Whether none of its pixels lets anything through, once it was asked.
    opaque: OnceLock<bool>,
    /// Its pixels on their way down, asked for ahead (`fetch`).
    coming: Mutex<Option<Coming>>,
    /// The card had it at some time.
    there: AtomicBool,
    lost: AtomicBool,
}

/// Where the pixels of a picture brought down arrive.
pub(crate) type Coming = mpsc::Receiver<Option<Pixmap>>;

/// The marks of those the card had that nobody holds any more, for it to let go
/// of them.
static GONE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

impl Drop for Still {
    fn drop(&mut self) {
        if *self.there.get_mut() {
            GONE.lock().unwrap_or_else(|e| e.into_inner()).push(self.mark);
        }
    }
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static LOST: AtomicU64 = AtomicU64::new(0);

/// How many pictures the card was to make and did not, since the program began.
pub fn lost() -> u64 {
    LOST.load(Ordering::Acquire)
}

impl From<Pixmap> for Still {
    fn from(picture: Pixmap) -> Still {
        let mut still = Still::of_size(picture.width(), picture.height());
        still.here = OnceLock::from(picture);
        still
    }
}

impl Still {
    fn of_size(width: u32, height: u32) -> Still {
        Still { width, height, mark: NEXT.fetch_add(1, Ordering::Relaxed), here: OnceLock::new(), opaque: OnceLock::new(), coming: Mutex::new(None), there: AtomicBool::new(false), lost: AtomicBool::new(false) }
    }

    /// One the card is to make.
    pub(crate) fn to_come(width: u32, height: u32) -> Arc<Still> {
        Arc::new(Still::of_size(width, height))
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// How much it holds, wherever it is.
    pub fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    /// Whether its pixels are in memory.
    pub fn is_here(&self) -> bool {
        self.here.get().is_some()
    }

    /// Whether every pixel of it is opaque: looked at once, and only in memory.
    pub fn opaque(&self) -> bool {
        let Some(picture) = self.here.get() else { return false };
        *self.opaque.get_or_init(|| {
            const PART: usize = 4096;
            let all = |part: &[u8]| part.chunks_exact(4).fold(255, |least, p| least & p[3]) == 255;
            picture.data().chunks(PART).all(all)
        })
    }

    /// The same, told by whoever made it and knows.
    pub fn known_opaque(mut self, opaque: bool) -> Still {
        self.opaque = OnceLock::from(opaque);
        self
    }

    /// Whether the card has it, or had: it need not be carried there.
    pub fn is_there(&self) -> bool {
        self.there.load(Ordering::Acquire)
    }

    /// Whether the card was to make it and could not: there is nothing in it.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    pub(crate) fn lose(&self) {
        if !self.lost.swap(true, Ordering::AcqRel) {
            LOST.fetch_add(1, Ordering::AcqRel);
        }
    }

    pub(crate) fn mark(&self) -> u64 {
        self.mark
    }

    /// Its pixels asked of the card now, to be read in a while (`pixels`): what
    /// is asked for one after another so comes while the rest is asked for, and
    /// is waited for once.
    pub fn fetch(&self) {
        if self.is_here() || self.lost() {
            return;
        }
        let mut coming = self.coming.lock().unwrap_or_else(|e| e.into_inner());
        if coming.is_none() {
            *coming = crate::card().and_then(|card| card.ask_down(self));
        }
    }

    /// Its pixels, brought down from the card the first time they are asked for.
    /// (Not to be asked on the card's own thread, which would wait for itself.)
    pub fn pixels(&self) -> &Pixmap {
        self.here.get_or_init(|| {
            let coming = self.coming.lock().unwrap_or_else(|e| e.into_inner()).take();
            let coming = coming.or_else(|| if self.lost() { None } else { crate::card()?.ask_down(self) });
            let came = coming.and_then(|coming| coming.recv().ok().flatten());
            came.unwrap_or_else(|| {
                self.lose();
                Pixmap::new(self.width.max(1), self.height.max(1)).expect("the size of a picture there was")
            })
        })
    }

    /// The picture itself.
    pub fn into_pixels(mut self) -> Pixmap {
        self.pixels();
        self.here.take().expect("just brought down")
    }
}

/// Read as a picture in memory where that is what is wanted of it.
impl std::ops::Deref for Still {
    type Target = Pixmap;

    fn deref(&self) -> &Pixmap {
        self.pixels()
    }
}

impl std::fmt::Debug for Still {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Still {} ({} x {}{})", self.mark, self.width, self.height, if self.is_here() { "" } else { ", on the card" })
    }
}

/// A picture the card holds.
struct Kept {
    of: Weak<Still>,
    texture: Option<glow::Texture>,
    size: (i32, i32),
    /// The size of its texture.
    room: (i32, i32),
    used: u64,
    /// Its pixels, brought down for the card to have room, where they are
    /// nowhere else.
    down: Option<Pixmap>,
    /// How many pixels it has been laid for, in all; and where it holds anything, once
    /// that has been looked for.
    laid: u64,
    noted: Option<Noted>,
}

fn bytes_of(size: (i32, i32)) -> usize {
    size.0 as usize * size.1 as usize * 4
}

/// The size of the texture a picture of that size is put in: up to an eighth
/// more a side, for the next of about its size to go in it too -- making one
/// takes the card longer than filling it.
fn roomy(size: (i32, i32), limit: i32) -> (i32, i32) {
    let up = |v: i32| {
        let step = ((1i32 << v.max(1).ilog2()) / 8).max(16);
        (v.saturating_add(step - 1) / step * step).min(limit)
    };
    (up(size.0), up(size.1))
}

/// The pictures on the card, by their marks, and the textures of those let go,
/// kept for the next.
pub(crate) struct Pictures {
    kept: HashMap<u64, Kept>,
    bytes: usize,
    spare: Vec<((i32, i32), glow::Texture)>,
    spare_bytes: usize,
    clock: u64,
    /// The most pixels a side a picture may have, and the most bytes all may
    /// hold.
    limit: i32,
    most: usize,
    /// What the card has left; and whether that is so little that nothing is
    /// kept there for the next.
    room: Room,
    tight: bool,
    /// What pictures go up in.
    pub(crate) ups: Ups,
    /// Something was made anew on the card, for which it may have had no room,
    /// since it was last asked whether all went well.
    pub(crate) fresh: bool,
    /// Where those that are laid again and again hold anything.
    holds: Holds,
    /// Every picture is drawn as it is.
    #[cfg(test)]
    pub(crate) whole: bool,
}

/// Textures kept for the next, in bytes: while the card is busy, and after.
const SPARE: usize = 256 << 20;
const SPARE_IDLE: usize = 32 << 20;
/// Pictures kept on the card with nothing asked of it, in bytes.
const IDLE: usize = 512 << 20;

/// All the pictures are looked through for some nobody holds after so many jobs.
const LOOKED_THROUGH: u64 = 256;
/// Pictures brought down at a time for the card to have room.
const AT_ONCE: usize = 16;

impl Pictures {
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn new(gl: &Gl) -> Pictures {
        let room = unsafe { Room::new(gl) };
        let most = room.all.map_or(1 << 30, |all| (all / 4).clamp(256 << 20, 2 << 30));
        let limit = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) };
        Pictures { kept: HashMap::new(), bytes: 0, spare: Vec::new(), spare_bytes: 0, clock: 0, limit, most, room, tight: false, ups: Ups::default(), fresh: true, holds: Holds::default(), #[cfg(test)] whole: false }
    }

    /// Room on the card for a texture of so many bytes, about to be made there,
    /// or why it is not to be made: what is kept only for the next goes for it,
    /// then the pictures that are in memory as well, those least lately used
    /// first.
    pub(crate) unsafe fn room_for(&mut self, gl: &Gl, bytes: usize) -> Result<(), String> {
        unsafe {
            if !self.room.takes(gl, bytes) {
                self.tight = true;
                self.spares_to(gl, 0);
                let mut here: Vec<(u64, u64)> = self.kept.iter().filter(|(_, k)| k.used < self.clock && k.texture.is_some() && k.of.upgrade().is_none_or(|s| s.is_here())).map(|(&mark, k)| (k.used, mark)).collect();
                here.sort_unstable_by(|a, b| b.cmp(a));
                while !self.room.takes(gl, bytes) {
                    let Some((_, mark)) = here.pop() else { return Err("the card has no room for it".into()) };
                    self.forget(gl, mark);
                }
            }
        }
        self.room.made(bytes);
        self.fresh = true;
        Ok(())
    }

    /// A texture of so many bytes is there no more.
    pub(crate) fn given_back(&mut self, bytes: usize) {
        self.room.given_back(bytes);
    }

    /// Whether the card has so little left that nothing is to be kept there for
    /// the next.
    pub(crate) fn tight(&self) -> bool {
        self.tight
    }

    /// Of the textures kept for the next no more than so many bytes.
    unsafe fn spares_to(&mut self, gl: &Gl, most: usize) {
        while self.spare_bytes > most && !self.spare.is_empty() {
            let (size, texture) = self.spare.remove(0);
            self.spare_bytes -= bytes_of(size);
            self.room.given_back(bytes_of(size));
            unsafe { gl.delete_texture(texture) };
        }
    }

    /// Something else is asked of the card: what it uses is not let go meanwhile.
    pub(crate) fn next(&mut self) {
        self.clock += 1;
    }

    /// A texture for a picture of that size, whatever it holds.
    pub(crate) unsafe fn texture(&mut self, gl: &Gl, size: (i32, i32)) -> Result<glow::Texture, String> {
        if size.0 < 1 || size.1 < 1 || size.0 > self.limit || size.1 > self.limit {
            return Err(format!("a picture larger than the card takes ({} pixels a side)", self.limit));
        }
        let room = roomy(size, self.limit);
        if let Some(at) = self.spare.iter().rposition(|s| s.0 == room) {
            self.spare_bytes -= bytes_of(room);
            return Ok(self.spare.remove(at).1);
        }
        unsafe {
            self.room_for(gl, bytes_of(room))?;
            plain_texture(gl, glow::RGBA8, room)
        }
    }

    /// A texture for a picture of that size nothing was drawn in after all.
    pub(crate) unsafe fn unused(&mut self, gl: &Gl, texture: glow::Texture, size: (i32, i32)) {
        unsafe { self.give_back(gl, texture, roomy(size, self.limit)) }
    }

    unsafe fn give_back(&mut self, gl: &Gl, texture: glow::Texture, room: (i32, i32)) {
        self.spare_bytes += bytes_of(room);
        self.spare.push((room, texture));
        // (The oldest go for it: what is drawn now is of other sizes.)
        unsafe { self.spares_to(gl, if self.tight { 0 } else { SPARE }) };
    }

    /// The texture a picture is in on the card, sent up now where it is not
    /// there yet: `sent` told of its bytes.
    pub(crate) unsafe fn keep(&mut self, gl: &Gl, still: &Arc<Still>, sent: &mut usize) -> Result<glow::Texture, String> {
        let size = (still.width as i32, still.height as i32);
        let clock = self.clock;
        if let Some(kept) = self.kept.get_mut(&still.mark) {
            kept.used = clock;
            if let Some(texture) = kept.texture {
                return Ok(texture);
            }
        }
        unsafe {
            let texture = self.texture(gl, size)?;
            let down = self.kept.get(&still.mark).and_then(|k| k.down.as_ref());
            let Some(pixels) = still.here.get().or(down) else {
                self.give_back(gl, texture, roomy(size, self.limit));
                still.lose();
                return Err("a picture the card has no more".into());
            };
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.ups.send(gl, size, (glow::RGBA, glow::UNSIGNED_BYTE), pixels.data());
            *sent += bytes_of(size);
            self.made(still, texture);
            Ok(texture)
        }
    }

    /// Where each of these pictures, all kept, holds anything, for no more of them to be drawn;
    /// and how many of the frame's pixels it is laid for each. None for one that is not worth
    /// being looked through, or not yet: once it has been laid for `OFTEN` times as many
    /// pixels as it has.
    ///
    /// # Safety
    /// As `Holds::look`.
    pub(crate) unsafe fn look(&mut self, gl: &Gl, pictures: &[(Arc<Still>, u64)]) -> Vec<Option<Noted>> {
        const OFTEN: u64 = 2;
        #[cfg(test)]
        if self.whole {
            return vec![None; pictures.len()];
        }
        let look = |(still, laid): &(Arc<Still>, u64)| {
            let own = u64::from(still.width) * u64::from(still.height);
            let kept = self.kept.get_mut(&still.mark).filter(|_| own >= holds::WORTH)?;
            kept.laid = kept.laid.saturating_add(*laid);
            if kept.noted.is_some() || kept.laid < own * OFTEN {
                return kept.noted;
            }
            let (texture, size) = (kept.texture?, kept.size);
            let mut holds = std::mem::take(&mut self.holds);
            let noted = unsafe { holds.look(gl, self, texture, size) };
            self.holds = holds;
            self.kept.get_mut(&still.mark)?.noted = noted;
            noted
        };
        pictures.iter().map(look).collect()
    }

    #[cfg(test)]
    pub(crate) fn forget_notes(&mut self, gl: &Gl) {
        for noted in self.kept.values_mut().filter_map(|kept| kept.noted.take()) {
            unsafe { self.holds.give_back(gl, noted) };
        }
    }

    /// A picture's texture, there from now on.
    pub(crate) fn made(&mut self, still: &Arc<Still>, texture: glow::Texture) {
        let size = (still.width as i32, still.height as i32);
        let room = roomy(size, self.limit);
        still.there.store(true, Ordering::Release);
        self.bytes += bytes_of(room);
        self.kept.insert(still.mark, Kept { of: Arc::downgrade(still), texture: Some(texture), size, room, used: self.clock, down: None, laid: 0, noted: None });
    }

    /// Where a picture is to be read back from: its texture, or its pixels where
    /// they were brought down already. None for one the card never had.
    pub(crate) fn found(&self, mark: u64) -> Option<Result<(glow::Texture, (i32, i32)), Pixmap>> {
        let kept = self.kept.get(&mark)?;
        match (kept.texture, &kept.down) {
            (Some(texture), _) => Some(Ok((texture, kept.size))),
            (None, Some(down)) => Some(Err(down.clone())),
            (None, None) => None,
        }
    }

    /// Pictures nobody holds any more let go, and, where they hold more than
    /// they may or the card has too little left, those least lately used:
    /// brought down first where the card alone has them (`fbo` one to read
    /// through), and that makes room.
    pub(crate) unsafe fn let_go(&mut self, gl: &Gl, packs: &mut Packs, fbo: glow::Framebuffer) {
        unsafe {
            let short = self.room.short(gl);
            // (Until there is half as much again, not to go back and forth.)
            self.tight = short > 0 || self.tight && !self.room.ample();
            let mut most = self.most;
            if short > 0 {
                let spare = self.spare_bytes;
                self.spares_to(gl, 0);
                most = most.min(self.bytes.saturating_sub(short.saturating_sub(spare)));
            }
            self.let_go_to(gl, packs, fbo, most);
        }
    }

    unsafe fn let_go_to(&mut self, gl: &Gl, packs: &mut Packs, fbo: glow::Framebuffer, most: usize) {
        // (All of them looked through now and then: a test's own pictures and
        // the program's are told of in one list.)
        let gone = std::mem::take(&mut *GONE.lock().unwrap_or_else(|e| e.into_inner()));
        let all = self.bytes > most || self.clock.is_multiple_of(LOOKED_THROUGH);
        let more = if all { self.kept.iter().filter(|(_, k)| k.of.strong_count() == 0).map(|(&mark, _)| mark).collect() } else { Vec::new() };
        for mark in gone.into_iter().chain(more) {
            self.forget(gl, mark);
        }
        if self.bytes <= most {
            return;
        }
        let mut rest: Vec<(u64, u64)> = self.kept.iter().filter(|(_, k)| k.used < self.clock && k.texture.is_some()).map(|(&mark, k)| (k.used, mark)).collect();
        rest.sort_unstable_by(|a, b| b.cmp(a));
        while self.bytes > most / 4 * 3 && !rest.is_empty() {
            // Several asked for at a time, and waited for together.
            let mut coming = Vec::new();
            let mut left = self.bytes;
            while left > most / 4 * 3 && coming.len() < AT_ONCE {
                let Some((_, mark)) = rest.pop() else { break };
                let Some((still, texture, size, room)) = self.kept.get(&mark).and_then(|k| Some((k.of.upgrade()?, k.texture?, k.size, k.room))) else { continue };
                left -= bytes_of(room);
                if still.is_here() {
                    self.forget(gl, mark);
                } else if !self.room.gains() {
                    left += bytes_of(room);
                } else if let Ok(pack) = unsafe { packs.ask_texture(gl, fbo, texture, size) } {
                    coming.push((mark, texture, size, room, pack));
                }
            }
            // SAFETY: current on this thread, as the caller says.
            unsafe {
                if !coming.is_empty() {
                    gl.finish();
                }
                for (mark, texture, size, room, pack) in coming {
                    let pixels = Pixmap::new(size.0 as u32, size.1 as u32).and_then(|mut out| packs.take(gl, pack, out.data_mut()).ok().map(|()| out));
                    let (Some(pixels), Some(kept)) = (pixels, self.kept.get_mut(&mark)) else { continue };
                    (kept.down, kept.texture) = (Some(pixels), None);
                    self.bytes -= bytes_of(room);
                    gl.delete_texture(texture);
                    self.room.given_back(bytes_of(room));
                }
            }
        }
    }

    fn forget(&mut self, gl: &Gl, mark: u64) {
        let Some(kept) = self.kept.remove(&mark) else { return };
        if let Some(noted) = kept.noted {
            // SAFETY: current on this thread, as every caller says.
            unsafe { self.holds.give_back(gl, noted) };
        }
        if let Some(texture) = kept.texture {
            self.bytes -= bytes_of(kept.room);
            // SAFETY: current on this thread, as every caller says.
            unsafe { self.give_back(gl, texture, kept.room) };
        }
    }

    /// Those in memory as well, and all that is kept for the next, let go.
    ///
    /// # Safety
    /// As the rest.
    pub(crate) unsafe fn slim(&mut self, gl: &Gl) {
        let twice: Vec<u64> = self.kept.iter().filter(|(_, k)| k.texture.is_some() && k.of.upgrade().is_none_or(|s| s.is_here())).map(|(&mark, _)| mark).collect();
        twice.into_iter().for_each(|mark| self.forget(gl, mark));
        unsafe {
            self.spares_to(gl, 0);
            self.ups.trim(gl);
        }
    }

    /// Nothing that is on the card is what it should be: what is nowhere else is lost.
    pub(crate) fn start_over(&mut self, gl: &Gl) {
        let there: Vec<u64> = self.kept.iter().filter(|(_, k)| k.texture.is_some()).map(|(&mark, _)| mark).collect();
        for mark in there {
            if let Some(still) = self.kept.get(&mark).and_then(|k| k.of.upgrade()).filter(|s| !s.is_here()) {
                still.lose();
            }
            self.forget(gl, mark);
        }
    }

    /// Nothing has been asked for a while: what is held much of given back.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, packs: &mut Packs, fbo: glow::Framebuffer) {
        self.clock += 1;
        unsafe {
            self.let_go_to(gl, packs, fbo, self.most.min(IDLE));
            self.spares_to(gl, SPARE_IDLE);
            self.ups.trim(gl);
        }
    }
}

/// A picture's pixels, waited for.
#[cfg(test)]
unsafe fn read_back(gl: &Gl, packs: &mut Packs, fbo: glow::Framebuffer, texture: glow::Texture, size: (i32, i32)) -> Option<Pixmap> {
    unsafe {
        let pack = packs.ask_texture(gl, fbo, texture, size).ok()?;
        gl.finish();
        let mut out = Pixmap::new(size.0 as u32, size.1 as u32)?;
        packs.take(gl, pack, out.data_mut()).ok()?;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More than there is room for on the card: what is there alone is brought
    /// down to make some, and is itself again when it is asked for.
    #[test]
    fn what_there_is_no_room_for_is_kept_here() {
        const SIDE: i32 = 64;
        let Ok((gl, _beside)) = (unsafe { crate::context::make() }) else { return };
        let own = |k: usize| {
            let mut p = Pixmap::new(SIDE as u32, SIDE as u32).unwrap();
            p.data_mut().chunks_exact_mut(4).enumerate().for_each(|(at, c)| c.copy_from_slice(&[(at % 101) as u8, k as u8, (at / 64) as u8, 200]));
            p
        };
        unsafe {
            let mut held = Pictures::new(&gl);
            held.most = 4 * bytes_of((SIDE, SIDE));
            held.room.pretend(1 << 30, 0);
            let mut packs = Packs::default();
            let through = gl.create_framebuffer().unwrap();
            // Each on the card alone, as one it has made.
            let make = |held: &mut Pictures, k: usize| {
                held.next();
                let still = Still::to_come(SIDE as u32, SIDE as u32);
                let texture = held.texture(&gl, (SIDE, SIDE)).unwrap();
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, SIDE, SIDE, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(own(k).data())));
                held.made(&still, texture);
                still
            };
            let mut stills = Vec::new();
            for k in 0..12 {
                stills.push(make(&mut held, k));
                held.let_go(&gl, &mut packs, through);
            }
            let there = stills.iter().filter(|s| matches!(held.found(s.mark()), Some(Ok(_)))).count();
            assert!((1..=5).contains(&there), "{there} of them there");
            // Sent up again where the card is to read it, and the same as it was.
            let mut sent = 0;
            held.next();
            let texture = held.keep(&gl, &stills[0], &mut sent).unwrap();
            assert_eq!(sent, bytes_of((SIDE, SIDE)));
            assert!(read_back(&gl, &mut packs, through, texture, (SIDE, SIDE)).unwrap().data() == own(0).data());
            for (k, still) in stills.iter().enumerate() {
                let came = match held.found(still.mark()) {
                    Some(Err(down)) => down,
                    Some(Ok((texture, size))) => read_back(&gl, &mut packs, through, texture, size).unwrap(),
                    None => panic!("picture {k} is gone"),
                };
                assert!(came.data() == own(k).data(), "picture {k}");
            }
            // Nobody holding them, nothing is kept.
            stills.clear();
            held.let_go(&gl, &mut packs, through);
            assert_eq!((held.bytes, held.kept.len()), (0, 0));
            // Something else takes the card's memory: what is kept there goes as
            // far as it must, nothing of it is lost, and one there is no room for
            // is refused with nothing asked of the card.
            let one = bytes_of((SIDE, SIDE));
            held.most = 1 << 30;
            held.spares_to(&gl, 0);
            held.room.pretend(40 * one, 8 * one);
            let mut tight = 0;
            for k in 0..48 {
                stills.push(make(&mut held, k));
                held.let_go(&gl, &mut packs, through);
                tight += i32::from(held.tight());
                assert!(held.room.free() >= 7 * one, "{} left of {} after picture {k}", held.room.free() / one, 40);
            }
            assert!((1..24).contains(&tight), "too little left {tight} times");
            for (k, still) in stills.iter().enumerate() {
                let came = match held.found(still.mark()) {
                    Some(Err(down)) => down,
                    Some(Ok((texture, size))) => read_back(&gl, &mut packs, through, texture, size).unwrap(),
                    None => panic!("picture {k} is gone"),
                };
                assert!(came.data() == own(k).data(), "picture {k}, the card full");
            }
            assert!(held.texture(&gl, (SIDE * 8, SIDE)).is_err());
            assert_eq!(gl.get_error(), glow::NO_ERROR);
            held.room.pretend(4000 * one, 8 * one);
            held.let_go(&gl, &mut packs, through);
            assert!(!held.tight() && held.texture(&gl, (SIDE * 8, SIDE)).is_ok());
            // Of the computer's own memory there is no more for a picture brought down:
            // it stays, and only what is in memory as well is let go of.
            stills.clear();
            stills.extend((0..6).map(|k| make(&mut held, k)));
            let both = Arc::new(Still::from(own(6)));
            held.next();
            held.keep(&gl, &both, &mut sent).unwrap();
            held.next();
            held.room.pretend_the_computers();
            held.let_go_to(&gl, &mut packs, through, 4 * one);
            assert!(stills.iter().all(|s| matches!(held.found(s.mark()), Some(Ok(_)))) && held.found(both.mark()).is_none());
        }
    }
}
