//! Large pieces of memory, kept for a moment and handed out again.
//!
//! A frame asks for hundreds of them -- a picture in floats for an effect to
//! work in is 6 MB in the preview, 32 MB at full HD -- and gives each back a
//! moment later. Asked of the system every time, all of their pages are looked
//! for, cleared and put in place anew and then taken away again, with every
//! other thread that draws waiting for its turn; what comes is never in the
//! processor's cache. Here the piece given back last is the one handed out
//! next, still in the cache.
//!
//! What nobody needed for a while goes back to the system (`sweep`), so that no
//! more is held than was in use a moment ago.
//!
//! It is the program's allocator, and by `export_effects!` every pack's: as it
//! loads a pack, the program lends it its own (`wfxMemory`), and one place then
//! serves them all, a pack of anyone's too.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::OnceLock;
use std::time::Instant;

/// The allocator: `#[global_allocator] static MEMORY: Kept = Kept;`
pub struct Kept;

/// A smaller piece is the system's own allocator's, which keeps such itself. (An iPad's
/// does that up to 15 KB, and asks for its pages anew for every one above: what a few rows
/// of a wing are worked out in was 6000 pages a frame, a tenth of its time.)
const LEAST: usize = 16 << 10;
/// What was least before a lender could say: a pack made for this program may be read by
/// an older one, and one made for that by this.
const LEAST_ONCE: usize = 64 << 10;
const MOST: usize = 1 << 30;
/// Every piece begins on a line of the processor's cache, whatever was asked.
const ALIGNED: usize = 64;

/// Sizes to a doubling: so a piece is an eighth larger than asked at the most.
const EIGHTHS: usize = 8;
/// The doubling the least of them is in, and how many there are.
const FIRST: usize = (LEAST - 1).ilog2() as usize;
const SIZES: usize = (30 - FIRST) * EIGHTHS;
/// How many of one size are kept.
const DEEP: usize = 64;

/// How long a piece may lie here with nobody needing it.
const WHILE: u64 = 1000;

fn ours(l: Layout) -> bool {
    // (In a build that watches memory, tools/uji-memori, every piece is the system's and
    // as large as asked: it is seen where one ends.)
    !cfg!(watched) && l.size() >= LEAST && l.size() <= MOST && l.align() <= ALIGNED && (l.size() >= LEAST_ONCE || l.size() >= lent_from())
}

/// The least piece whoever serves this pack hands out.
fn lent_from() -> usize {
    // SAFETY: null, or a lender that stays (`borrow`); it has what its size says.
    unsafe {
        match LENDER.load(Acquire) {
            lender if lender.is_null() => LEAST,
            lender if (*lender).size as usize >= std::mem::size_of::<Lender>() => (*lender).least,
            _ => LEAST_ONCE,
        }
    }
}

/// Which of the sizes a piece of `size` bytes is, and how many bytes that has.
fn sized(size: usize) -> (usize, usize) {
    let doubling = (size - 1).ilog2() as usize;
    let eighth = (size - 1) >> (doubling - 3);
    ((doubling - FIRST) * EIGHTHS + eighth - EIGHTHS, (eighth + 1) << (doubling - 3))
}

fn whole(full: usize) -> Layout {
    // SAFETY: a power of two, and a size far from the largest there is.
    unsafe { Layout::from_size_align_unchecked(full, ALIGNED) }
}

/// A piece of one of the sizes, from the system; null where it has none.
unsafe fn fetch(full: usize, cleared: bool) -> *mut u8 {
    #[cfg(target_os = "android")]
    if full >= wide::LEAST {
        return wide::fetch(full);
    }
    if cleared {
        System.alloc_zeroed(whole(full))
    } else {
        System.alloc(whole(full))
    }
}

/// One of `fetch`'s, for the system to have again.
unsafe fn give_back(piece: *mut u8, full: usize) {
    #[cfg(target_os = "android")]
    if full >= wide::LEAST {
        return wide::give_back(piece, full);
    }
    System.dealloc(piece, whole(full));
}

/// Android has its memory in pages of 4 KB, each looked for, cleared and put in place where
/// it is first touched: eight thousand for one picture at full HD, and the processor looks
/// up where they lie all the while. Of pages of 2 MB it is sixteen. A piece that has room for
/// some is asked for with them, past the system's allocator, and begins where one may.
/// (Where there are none it comes in small ones, as before.)
#[cfg(target_os = "android")]
mod wide {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// The bytes of them the program has, which the allocator does not know of.
    pub static THERE: AtomicUsize = AtomicUsize::new(0);

    const PAGE: usize = 2 << 20;
    pub const LEAST: usize = PAGE;

    extern "C" {
        fn mmap(at: *mut c_void, length: usize, may: i32, how: i32, file: i32, offset: i64) -> *mut c_void;
        fn munmap(at: *mut c_void, length: usize) -> i32;
        fn madvise(at: *mut c_void, length: usize, what: i32) -> i32;
    }

    /// Cleared, as all the system hands out.
    pub unsafe fn fetch(full: usize) -> *mut u8 {
        const READ_AND_WRITE: i32 = 3;
        const PRIVATE_OF_NO_FILE: i32 = 0x22;
        const IN_WIDE_PAGES: i32 = 14;
        let there = mmap(std::ptr::null_mut(), full + PAGE, READ_AND_WRITE, PRIVATE_OF_NO_FILE, -1, 0);
        if there as isize == -1 {
            return std::ptr::null_mut();
        }
        // As much too much as the first of them may be off; what lies round it goes back.
        let before = there as usize;
        let at = before.next_multiple_of(PAGE) - before;
        if at > 0 {
            munmap(there, at);
        }
        munmap(there.byte_add(at + full), PAGE - at);
        madvise(there.byte_add(at), full, IN_WIDE_PAGES);
        THERE.fetch_add(full, Relaxed);
        there.byte_add(at).cast()
    }

    pub unsafe fn give_back(piece: *mut u8, full: usize) {
        munmap(piece.cast(), full);
        THERE.fetch_sub(full, Relaxed);
    }
}

/// The bytes of large pieces the program has past the system's allocator.
pub fn beside_it() -> usize {
    #[cfg(target_os = "android")]
    return wide::THERE.load(Relaxed);
    #[cfg(not(target_os = "android"))]
    0
}

/// The pieces of one size lying here, the last given back on top.
struct Pile {
    pieces: [*mut u8; DEEP],
    count: usize,
    /// The fewest there were since the last sweep: so many nobody needed.
    idle: usize,
}

struct Shelf {
    /// Held for as long as it takes to move a pointer.
    taken: AtomicBool,
    pile: UnsafeCell<Pile>,
}

// SAFETY: the pile is only gone to by the one who has `taken` it.
unsafe impl Sync for Shelf {}

impl Shelf {
    const fn new() -> Shelf {
        Shelf { taken: AtomicBool::new(false), pile: UnsafeCell::new(Pile { pieces: [std::ptr::null_mut(); DEEP], count: 0, idle: 0 }) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Pile) -> R) -> R {
        // (No lock of the standard library's: some of those ask for memory.)
        let mut turns = 0u32;
        while self.taken.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
            turns += 1;
            if turns % 128 == 0 {
                std::thread::yield_now();
            } else {
                std::hint::spin_loop();
            }
        }
        // SAFETY: taken by this thread alone.
        let r = f(unsafe { &mut *self.pile.get() });
        self.taken.store(false, Release);
        r
    }

    fn pop(&self) -> Option<*mut u8> {
        self.with(|pile| {
            pile.count = pile.count.checked_sub(1)?;
            pile.idle = pile.idle.min(pile.count);
            Some(pile.pieces[pile.count])
        })
    }

    fn push(&self, piece: *mut u8) -> bool {
        self.with(|pile| {
            let room = pile.count < DEEP;
            if room {
                pile.pieces[pile.count] = piece;
                pile.count += 1;
            }
            room
        })
    }
}

static SHELVES: [Shelf; SIZES] = [const { Shelf::new() }; SIZES];
/// The bytes lying here, and how many may.
static HELD: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(256 << 20);
/// What a piece is full of as it is handed out, and that it is to be: `spoil`.
static SPOILT: AtomicU32 = AtomicU32::new(0);
const TO_BE: u32 = 1 << 8;
/// Whose memory this pack uses in place of its own.
static LENDER: AtomicPtr<Lender> = AtomicPtr::new(std::ptr::null_mut());
/// Its own that it has handed out.
static OUT: AtomicUsize = AtomicUsize::new(0);

/// How many pieces were asked for, and of how many bytes; and those of them the
/// system had to give.
static ASKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static FETCHED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// How many bytes may lie here at the most; none: every piece is the system's.
pub fn keep_at_most(bytes: usize) {
    LIMIT.store(bytes, Relaxed);
    if bytes == 0 {
        sweep();
        sweep();
    }
}

/// From now on a piece not asked for cleared comes full of this byte: what reads a part
/// it did not write is seen by its picture. Of 0xff there is no number in any format of
/// one.
pub fn spoil(with: Option<u8>) {
    SPOILT.store(with.map_or(0, |byte| TO_BE | u32::from(byte)), Relaxed);
}

/// The bytes lying here now.
pub fn lying() -> usize {
    HELD.load(Relaxed)
}

/// Since the program began: how many large pieces were asked for and their
/// bytes, and how many of them, and bytes, came from the system.
pub fn asked() -> [u64; 4] {
    [ASKED[0].load(Relaxed), ASKED[1].load(Relaxed), FETCHED[0].load(Relaxed), FETCHED[1].load(Relaxed)]
}

fn count(what: &[AtomicU64; 2], bytes: usize) {
    what[0].fetch_add(1, Relaxed);
    what[1].fetch_add(bytes as u64, Relaxed);
}

/// Those that nobody needed since the last sweep given back to the system. It is
/// done as pieces come and go.
pub fn sweep() {
    for (n, shelf) in SHELVES.iter().enumerate() {
        let full = (EIGHTHS + n % EIGHTHS + 1) << (n / EIGHTHS + FIRST - 3);
        loop {
            // Those at the bottom are the ones that lay there: a few at a time, and
            // given back with the shelf free again.
            let mut idle = [std::ptr::null_mut(); 8];
            let some = shelf.with(|pile| {
                let some = pile.idle.min(idle.len());
                if some == 0 {
                    pile.idle = pile.count;
                    return 0;
                }
                idle[..some].copy_from_slice(&pile.pieces[..some]);
                pile.pieces.copy_within(some..pile.count, 0);
                pile.count -= some;
                pile.idle -= some;
                some
            });
            if some == 0 {
                break;
            }
            HELD.fetch_sub(some * full, Relaxed);
            for piece in &idle[..some] {
                // SAFETY: a piece of this size of the system's, on no shelf any more.
                unsafe { give_back(*piece, full) };
            }
        }
    }
}

/// `sweep`, once in a WHILE: for a program that may be drawing nothing, to call as
/// long as something is `lying` here.
pub fn sweep_in_time() {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    static SWEPT: AtomicU64 = AtomicU64::new(0);
    let now = BEGAN.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let last = SWEPT.load(Relaxed);
    if now >= last + WHILE && SWEPT.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        sweep();
    }
}

/// A piece of `size` bytes, cleared if it is to be; null where there is none.
///
/// # Safety
/// `size` is one of `ours`.
unsafe fn take(size: usize, cleared: bool) -> *mut u8 {
    let (which, full) = sized(size);
    count(&ASKED, full);
    let spoilt = SPOILT.load(Relaxed);
    if spoilt != 0 && !cleared {
        let piece = fetch(full, false);
        if !piece.is_null() {
            piece.write_bytes(spoilt as u8, full);
        }
        return piece;
    }
    if let Some(piece) = SHELVES[which].pop() {
        HELD.fetch_sub(full, Relaxed);
        if cleared {
            std::ptr::write_bytes(piece, 0, size);
        }
        return piece;
    }
    count(&FETCHED, full);
    fetch(full, cleared)
}

/// A piece of `take`'s given back.
///
/// # Safety
/// It is one, of the size said, and nobody uses it.
unsafe fn give(piece: *mut u8, size: usize) {
    let (which, full) = sized(size);
    let room = HELD.fetch_add(full, Relaxed) + full <= LIMIT.load(Relaxed);
    if !(room && SHELVES[which].push(piece)) {
        HELD.fetch_sub(full, Relaxed);
        give_back(piece, full);
    }
    sweep_in_time();
}

/// Memory lent by the program to a pack.
#[repr(C)]
pub struct Lender {
    /// Of this, for one that has more to say.
    pub size: u32,
    /// A piece of so many bytes (`least` to 1 GB), at a multiple of 64; cleared where
    /// the second is not nought. Null where there is none.
    pub take: unsafe extern "C" fn(usize, i32) -> *mut u8,
    /// One given back, of the size it was asked for with.
    pub give: unsafe extern "C" fn(*mut u8, usize),
    /// The smallest piece it hands out. (Where `size` ends before this: 64 KB.)
    pub least: usize,
}

/// What the program lends: this place.
pub static LENT: Lender = Lender { size: std::mem::size_of::<Lender>() as u32, take: lent, give: returned, least: LEAST };

unsafe extern "C" fn lent(size: usize, cleared: i32) -> *mut u8 {
    if !(LEAST..=MOST).contains(&size) {
        return std::ptr::null_mut();
    }
    take(size, cleared != 0)
}

unsafe extern "C" fn returned(piece: *mut u8, size: usize) {
    if !piece.is_null() && (LEAST..=MOST).contains(&size) {
        give(piece, size);
    }
}

/// From now on this pack's large pieces are `lender`'s (`wfxMemory`), unless some
/// of its own are out: those could not be told apart when they come back.
///
/// # Safety
/// `lender` is null or stays there for as long as the pack does; the pack is not
/// at work.
pub unsafe fn borrow(lender: *const Lender) {
    // (As far as the first of them had it.)
    let whole = !lender.is_null() && (*lender).size as usize >= std::mem::offset_of!(Lender, least);
    if whole && OUT.load(Relaxed) == 0 {
        LENDER.store(lender.cast_mut(), Release);
    }
}

unsafe fn ask(size: usize, cleared: bool) -> *mut u8 {
    match LENDER.load(Acquire).as_ref() {
        Some(lender) => (lender.take)(size, i32::from(cleared)),
        None => {
            OUT.fetch_add(1, Relaxed);
            take(size, cleared)
        }
    }
}

// SAFETY: each piece is the system's, of the size and alignment asked or more, and
// is with one owner or on a shelf. Whose it is goes by its layout alone, and by
// the lender, which is there before the first piece or not at all.
unsafe impl GlobalAlloc for Kept {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if ours(l) { ask(l.size(), false) } else { System.alloc(l) }
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if ours(l) { ask(l.size(), true) } else { System.alloc_zeroed(l) }
    }

    unsafe fn dealloc(&self, at: *mut u8, l: Layout) {
        if !ours(l) {
            return System.dealloc(at, l);
        }
        match LENDER.load(Acquire).as_ref() {
            Some(lender) => (lender.give)(at, l.size()),
            None => {
                OUT.fetch_sub(1, Relaxed);
                give(at, l.size());
            }
        }
    }

    unsafe fn realloc(&self, at: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let after = Layout::from_size_align_unchecked(size, l.align());
        match (ours(l), ours(after)) {
            (false, false) => System.realloc(at, l, size),
            (true, true) if sized(l.size()).0 == sized(size).0 => at,
            _ => {
                let new = self.alloc(after);
                if !new.is_null() {
                    std::ptr::copy_nonoverlapping(at, new, l.size().min(size));
                    self.dealloc(at, l);
                }
                new
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every size has a place, large enough and by an eighth too large at most.
    #[test]
    fn sizes() {
        let mut last = (0, 0);
        for size in (LEAST..4 << 20).step_by(977).chain([MOST - 1, MOST, LEAST, LEAST + 1]) {
            let (which, full) = sized(size);
            assert!(which < SIZES && full >= size && full - size <= size / EIGHTHS + 1, "{size}: {which} {full}");
            assert_eq!(sized(full), (which, full));
            assert_eq!(full, (EIGHTHS + which % EIGHTHS + 1) << (which / EIGHTHS + FIRST - 3));
            if size > last.0 {
                assert!(full >= last.1);
                last = (size, full);
            }
        }
    }

    /// Many threads asking, writing, growing and giving back at once: each piece is
    /// its owner's alone, cleared where it was asked for cleared.
    #[test]
    fn many_at_once() {
        let seen = |p: *const u8, n: usize, what: u8| (0..n).step_by(509).chain([n - 1]).all(|k| unsafe { p.add(k).read() } == what);
        std::thread::scope(|all| {
            for t in 0..8u8 {
                all.spawn(move || {
                    let mut mine: Vec<(*mut u8, Layout, u8)> = Vec::new();
                    let mut n = u64::from(t) + 1;
                    for round in 0..4000u32 {
                        n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        let size = LEAST / 2 + (n >> 33) as usize % (LEAST * 6);
                        let l = Layout::from_size_align(size, 1 << (n >> 20 & 6)).unwrap();
                        let mark = (n >> 50) as u8 | 1;
                        // SAFETY: each is written and read within its size by this thread only, and given back once.
                        unsafe {
                            let p = if round % 3 == 0 { Kept.alloc_zeroed(l) } else { Kept.alloc(l) };
                            assert!(!p.is_null() && p as usize % l.align() == 0);
                            assert!(round % 3 != 0 || seen(p, size, 0), "not cleared");
                            p.write_bytes(mark, size);
                            mine.push((p, l, mark));
                            if mine.len() > 12 {
                                let (p, l, mark) = mine.swap_remove((n >> 40) as usize % mine.len());
                                assert!(seen(p, l.size(), mark), "written by another");
                                let size = LEAST / 2 + (n >> 21) as usize % (LEAST * 6);
                                let q = Kept.realloc(p, l, size);
                                assert!(seen(q, size.min(l.size()), mark), "not carried over");
                                Kept.dealloc(q, Layout::from_size_align(size, l.align()).unwrap());
                            }
                        }
                    }
                    for (p, l, mark) in mine {
                        assert!(seen(p, l.size(), mark));
                        // SAFETY: as above.
                        unsafe { Kept.dealloc(p, l) };
                    }
                });
            }
        });
        assert_eq!(OUT.load(Relaxed), 0);
        let [asked, _, fetched, _] = asked();
        assert!(fetched * 10 < asked, "{fetched} of {asked} from the system");
        sweep();
        sweep();
        assert_eq!(lying(), 0, "what nobody needs goes back");
    }
}
