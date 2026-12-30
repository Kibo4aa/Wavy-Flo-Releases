//! How much more the card may be asked to hold. Other programs draw with it
//! too, and the driver ends the one that asks for more than there is left. So
//! what is free is looked at as textures are made; a part of the card is always
//! left alone; and what is kept there only to save time is given back before
//! that part is touched.

use std::time::{Duration, Instant};

use crate::{clear_errors, computer, Gl};

pub(crate) struct Room {
    /// The driver's own figure for what is free on the card, where it has one.
    told_by: Option<u32>,
    budget: Option<Budget>,
    /// How much of the computer's memory it may have, where it has none of its
    /// own to speak of, or nobody can say.
    shared: Option<usize>,
    /// All the memory it has, where that is known.
    pub(crate) all: Option<usize>,
    /// The part of it left alone, in bytes.
    alone: usize,
    /// What was free when that was last looked at, with what has been made and
    /// given back since; and whether it was the computer's memory there was so little of.
    free: usize,
    computers: bool,
    made: usize,
    looked: Instant,
    /// What a test says is free, with nothing made.
    #[cfg(test)]
    pretended: Option<usize>,
}

/// What is free is looked at again after so long, or once so many bytes have
/// been made: the driver is waited for each time.
const A_WHILE: Duration = Duration::from_millis(200);
const MUCH: usize = 128 << 20;

/// What is taken to be free where nothing tells.
const UNKNOWN: usize = usize::MAX / 4;

impl Room {
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn new(gl: &Gl) -> Room {
        /// Kilobytes: what is free of all there is, as NVIDIA's driver has it
        /// and as AMD's.
        const NVIDIA: u32 = 0x9049;
        const AMD: u32 = 0x87FC;
        let told = |name: u32| unsafe {
            clear_errors(gl);
            told(gl, name).filter(|_| clear_errors(gl).is_none())
        };
        let told_by = [NVIDIA, AMD].into_iter().find(|&name| told(name).is_some_and(|v| v > 0));
        let budget = Budget::of(&unsafe { gl.get_parameter_string(glow::RENDERER) });
        // (A card that draws in the computer's own memory has next to none.)
        let own = budget.as_ref().map(Budget::all).filter(|&all| all >= 512 << 20).or_else(|| told_by.and_then(told));
        let shared = if own.is_none() { of_the_computers() } else { None };
        let all = own.or(shared);
        let mut room = Room {
            told_by,
            budget,
            shared,
            all,
            alone: all.map_or(256 << 20, |all| (all / 8).clamp(192 << 20, 1 << 30)),
            free: 0,
            computers: false,
            made: 0,
            looked: Instant::now(),
            #[cfg(test)]
            pretended: None,
        };
        unsafe { room.look(gl) };
        room
    }

    unsafe fn look(&mut self, gl: &Gl) {
        #[cfg(test)]
        if let Some(free) = self.pretended {
            (self.free, self.computers) = (free, false);
            return;
        }
        let there = self.told_by.and_then(|name| unsafe { told(gl, name) });
        let ours = self.budget.as_ref().and_then(Budget::left);
        // (Nor is more of the computer's free than it has left.)
        let computers = self.shared.and_then(|most| Some(usize::try_from(computer::unused()?).unwrap_or(UNKNOWN).min(most)));
        let cards = there.into_iter().chain(ours).chain(gl.has_room()).min().unwrap_or(UNKNOWN);
        self.free = computers.unwrap_or(UNKNOWN).min(cards);
        self.computers = computers.is_some_and(|computers| computers <= cards);
        (self.made, self.looked) = (0, Instant::now());
    }

    fn old(&self) -> bool {
        self.made >= MUCH || self.looked.elapsed() >= A_WHILE
    }

    /// How many bytes are to be given back for the part left alone to be free.
    pub(crate) unsafe fn short(&mut self, gl: &Gl) -> usize {
        if self.old() {
            unsafe { self.look(gl) };
        }
        self.alone.saturating_sub(self.free)
    }

    /// Whether there is more room for a picture that is brought down: not where the card
    /// draws in the computer's memory and it is of that there is too little. It takes as
    /// much of it here as there, and on its way both.
    pub(crate) fn gains(&self) -> bool {
        !self.computers
    }

    /// Whether half as much again as is left alone is free.
    pub(crate) fn ample(&self) -> bool {
        self.free >= self.alone / 2 * 3
    }

    /// Whether the card takes so many bytes more: some of the part left alone
    /// may go for what is under way, but not more than half.
    pub(crate) unsafe fn takes(&mut self, gl: &Gl, bytes: usize) -> bool {
        let enough = |room: &Room| room.free >= bytes.saturating_add(room.alone / 2);
        if self.old() || !enough(self) {
            unsafe { self.look(gl) };
        }
        enough(self)
    }

    pub(crate) fn made(&mut self, bytes: usize) {
        self.free = self.free.saturating_sub(bytes);
        self.made += bytes;
        #[cfg(test)]
        if let Some(free) = &mut self.pretended {
            *free = free.saturating_sub(bytes);
        }
    }

    pub(crate) fn given_back(&mut self, bytes: usize) {
        self.free = self.free.saturating_add(bytes);
        #[cfg(test)]
        if let Some(free) = &mut self.pretended {
            *free += bytes;
        }
    }

    /// So much taken to be free from here on, and so much to be left alone,
    /// whatever the card has.
    #[cfg(test)]
    pub(crate) fn pretend(&mut self, free: usize, alone: usize) {
        (self.pretended, self.free, self.computers, self.alone) = (Some(free), free, false, alone);
    }

    /// As it is again, but for the computer's memory being what there is too little of.
    #[cfg(test)]
    pub(crate) fn pretend_the_computers(&mut self) {
        (self.pretended, self.computers, self.looked) = (None, true, Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn free(&self) -> usize {
        self.free
    }
}

/// How much of the computer's memory a card may have that has none of its own:
/// two thirds of it on a Mac, half of it on Windows -- of which more than four
/// gigabytes were never tried -- and of what an iPad lets one program have.
fn of_the_computers() -> Option<usize> {
    let all = usize::try_from(computer::memory()).ok().filter(|&all| all > 0)?;
    Some(if cfg!(target_os = "macos") { all / 3 * 2 } else { (all / 2).min(4 << 30) })
}

/// One of the driver's figures, kilobytes as bytes.
unsafe fn told(gl: &Gl, name: u32) -> Option<usize> {
    let mut four = [0i32; 4];
    unsafe { gl.get_parameter_i32_slice(name, &mut four) };
    usize::try_from(four[0]).ok().map(|v| v * 1024)
}

/// What Windows lets the program have of a card, whoever made it.
#[cfg(windows)]
struct Budget {
    card: windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
    all: usize,
}

#[cfg(windows)]
impl Budget {
    /// Of the card the driver calls by that name.
    fn of(name: &str) -> Option<Budget> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
        // SAFETY: objects of the system's, asked as it says they are to be.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            (0..).map_while(|k| factory.EnumAdapters1(k).ok()).find_map(|card| {
                let told = card.GetDesc1().ok()?;
                let called = String::from_utf16_lossy(&told.Description);
                let called = called.trim_end_matches('\0').trim();
                let this = !called.is_empty() && name.contains(called);
                this.then(|| card.cast().ok()).flatten().map(|card| Budget { card, all: told.DedicatedVideoMemory })
            })
        }
    }

    fn all(&self) -> usize {
        self.all
    }

    fn left(&self) -> Option<usize> {
        use windows::Win32::Graphics::Dxgi::{DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO};
        let mut told = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a place for what is told.
        unsafe { self.card.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut told) }.ok()?;
        (told.Budget > 0).then(|| usize::try_from(told.Budget.saturating_sub(told.CurrentUsage)).unwrap_or(UNKNOWN))
    }
}

#[cfg(not(windows))]
struct Budget;

#[cfg(not(windows))]
impl Budget {
    fn of(_: &str) -> Option<Budget> {
        None
    }

    fn all(&self) -> usize {
        0
    }

    fn left(&self) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is made is taken off what was free, and what the card says is
    /// believed again after: a texture of 64 MB there and gone.
    #[test]
    fn what_is_free_is_known() {
        let Ok((gl, _beside)) = (unsafe { crate::context::make() }) else { return };
        unsafe {
            let mut room = Room::new(&gl);
            if room.all.is_none() {
                return;
            }
            let before = room.free();
            println!("{} MB free of {:?}, {} left alone, {:?} of the computer's", before >> 20, room.all.map(|all| all >> 20), room.alone >> 20, room.shared.map(|all| all >> 20));
            assert!(before > 0 && room.all.is_none_or(|all| before <= all), "{before} free of {:?}", room.all);
            if !room.takes(&gl, 256 << 20) {
                return;
            }
            let texture = crate::plain_texture(&gl, glow::RGBA8, (4096, 4096)).unwrap();
            gl.finish();
            room.made(64 << 20);
            assert!(room.free() <= before, "{} free after, {before} before", room.free());
            gl.delete_texture(texture);
            room.given_back(64 << 20);
            // More than there is of it is refused, whatever there is.
            assert!(!room.takes(&gl, UNKNOWN));
            room.pretend(100, 40);
            assert!(room.takes(&gl, 80) && !room.takes(&gl, 81));
            room.made(80);
            assert_eq!((room.short(&gl), room.free()), (20, 20));
            room.given_back(30);
            assert_eq!(room.short(&gl), 0);
        }
    }
}
