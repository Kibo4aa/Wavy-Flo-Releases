//! A property's keys (`Property::keys` in engine.h): a list the core owns,
//! counted, and shared between copies of the project until one of them is
//! written to (PROJECT-STATE.md, stage 1).
//!
//! The C++ editor holds a `Keys`, a handle to a block made here: a count of
//! the handles that share it, how many keys it holds, how many it has room
//! for, and the keys themselves, each the plain `Key` C++ reads and writes in
//! place. Copying a handle counts one more; writing through one that shares
//! its block first makes the block its own (`unique`). A step of the history,
//! a render's snapshot or a copied layer no longer copies a single key.
//!
//! What the editor asks of a property's keys -- its value at a frame, a key
//! set at a frame, a segment split, a range played backwards, a segment's
//! handles -- is worked out here, moved from engine.cpp term for term in the
//! same order of operations (`--precision-self-test` holds it to the C++ it
//! replaced, kept in src/rust_reference_keys.inl). Where the C++ sorted, the
//! sort is MSVC's own `std::sort`, step for step: keys on the same frame come
//! out of it in its order, and the value read from them with it.

use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::collections::HashMap;
use std::sync::atomic::{fence, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::keyframes::{self, Point, WavyKey, EASE_IN_OUT};

// ---- How a key leaves for the next one -------------------------------------

/// "linear": straight on.
pub const KIND_LINEAR: u32 = 0;
/// "hold": the value stays until the next key.
pub const KIND_HOLD: u32 = 1;
/// "easeIn".
pub const KIND_EASE_IN: u32 = 2;
/// "easeOut".
pub const KIND_EASE_OUT: u32 = 3;
/// "easeInOut".
pub const KIND_EASE_IN_OUT: u32 = 4;
/// "custom": handles drawn by hand (setSegment names a key so).
pub const KIND_CUSTOM: u32 = 5;
/// A name Wavy-Flo does not know, kept as it came (`name` says which).
pub const KIND_NAMED: u32 = 6;

/// A key's ease: what was `QString ease`. The names Wavy-Flo knows as a
/// number; any other by the number it was given in the table of names below,
/// so that it is written out again as it was read.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Ease {
    pub kind: u32,
    pub name: u32,
}

impl Ease {
    pub const LINEAR: Ease = Ease { kind: KIND_LINEAR, name: 0 };
    pub const CUSTOM: Ease = Ease { kind: KIND_CUSTOM, name: 0 };

    /// How the keyframe maths take it: the four eases they know by name, and
    /// in and out for anything else -- as `coreEase` read the name.
    pub fn motion(self) -> u32 {
        if self.kind <= KIND_EASE_IN_OUT {
            self.kind
        } else {
            EASE_IN_OUT
        }
    }
}

/// The names of eases Wavy-Flo does not know, in UTF-16 as QString holds
/// them, each given a number the first time it is seen. A name stays for as
/// long as the program runs: there are few, and a key may name one any time.
struct Names {
    list: Vec<Box<[u16]>>,
    numbers: HashMap<Box<[u16]>, u32>,
}

static NAMES: Mutex<Option<Names>> = Mutex::new(None);

fn with_names<R>(f: impl FnOnce(&mut Names) -> R) -> R {
    let mut guard = NAMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(guard.get_or_insert_with(|| Names { list: Vec::new(), numbers: HashMap::new() }))
}

/// The number of a name (given it, if it has none yet).
pub fn intern(name: &[u16]) -> u32 {
    with_names(|names| {
        if let Some(&number) = names.numbers.get(name) {
            return number;
        }
        let number = names.list.len() as u32;
        names.list.push(name.into());
        names.numbers.insert(name.into(), number);
        number
    })
}

/// The number of a name already given one.
pub fn number_of(name: &[u16]) -> Option<u32> {
    with_names(|names| names.numbers.get(name).copied())
}

/// The name a number was given: where its UTF-16 is and how long it is. The
/// place stays valid for as long as the program runs.
pub fn name_of(number: u32) -> (*const u16, usize) {
    with_names(|names| match names.list.get(number as usize) {
        Some(name) => (name.as_ptr(), name.len()),
        None => (std::ptr::null(), 0),
    })
}

/// A key's ease from its name, as `Ease(QString)` takes it.
pub fn ease_by_name(name: &str) -> Ease {
    let kind = match name {
        "hold" => KIND_HOLD,
        "linear" => KIND_LINEAR,
        "easeIn" => KIND_EASE_IN,
        "custom" => KIND_CUSTOM,
        "easeOut" => KIND_EASE_OUT,
        "easeInOut" => KIND_EASE_IN_OUT,
        other => {
            let units: Vec<u16> = other.encode_utf16().collect();
            return Ease { kind: KIND_NAMED, name: intern(&units) };
        }
    };
    Ease { kind, name: 0 }
}

/// The name of a key's ease, as `QString ease` held it.
pub fn ease_name(e: Ease) -> String {
    match e.kind {
        KIND_LINEAR => "linear".into(),
        KIND_HOLD => "hold".into(),
        KIND_EASE_IN => "easeIn".into(),
        KIND_EASE_OUT => "easeOut".into(),
        KIND_EASE_IN_OUT => "easeInOut".into(),
        KIND_CUSTOM => "custom".into(),
        _ => {
            let (name, length) = name_of(e.name);
            if name.is_null() {
                String::new()
            } else {
                // SAFETY: a name's place stays valid while the program runs.
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, length) })
            }
        }
    }
}

// ---- A key --------------------------------------------------------------------

/// One key, laid out as engine.h's `Key` (its 13 members, in order; sizes and
/// offsets are checked on both sides).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub frame: f64,
    pub value: f64,
    pub ease: Ease,
    /// The segment's handles: x out, y out, x in, y in (keyframes.rs).
    pub curve: [f64; 4],
    pub custom: bool,
    pub absolute: bool,
    pub continuous: bool,
    pub has_spatial: bool,
    pub spatial_out: [f64; 2],
    pub spatial_in: [f64; 2],
    pub has_norm_curve: bool,
    pub norm_curve: [f64; 2],
    pub timing: bool,
    /// Its label colour, 1..16 (0: none). Fits the padding after `timing`.
    pub label: u8,
}

impl Default for Key {
    /// As C++ default-makes one.
    fn default() -> Self {
        Key {
            frame: 0.0,
            value: 0.0,
            ease: Ease::LINEAR,
            curve: [0.42, 0.0, 0.58, 1.0],
            custom: false,
            absolute: false,
            continuous: true,
            has_spatial: false,
            spatial_out: [0.0, 0.0],
            spatial_in: [0.0, 0.0],
            has_norm_curve: false,
            norm_curve: [0.0, 0.0],
            timing: false,
            label: 0,
        }
    }
}

const _: () = {
    assert!(std::mem::size_of::<Key>() == 128);
    assert!(std::mem::align_of::<Key>() == 8);
    assert!(std::mem::offset_of!(Key, ease) == 16);
    assert!(std::mem::offset_of!(Key, curve) == 24);
    assert!(std::mem::offset_of!(Key, custom) == 56);
    assert!(std::mem::offset_of!(Key, has_spatial) == 59);
    assert!(std::mem::offset_of!(Key, spatial_out) == 64);
    assert!(std::mem::offset_of!(Key, spatial_in) == 80);
    assert!(std::mem::offset_of!(Key, has_norm_curve) == 96);
    assert!(std::mem::offset_of!(Key, norm_curve) == 104);
    assert!(std::mem::offset_of!(Key, timing) == 120);
};

/// The key as the keyframe maths take it (`coreKey` in engine.cpp).
fn motion_key(k: &Key) -> WavyKey {
    WavyKey {
        frame: k.frame,
        value: k.value,
        curve: k.curve,
        ease: k.ease.motion(),
        custom: k.custom as u32,
        absolute: k.absolute as u32,
    }
}

/// The key a segment ends on: only where it is is asked of it (`coreEnd`).
fn end_key(k: &Key) -> WavyKey {
    WavyKey { frame: k.frame, value: k.value, ..WavyKey::default() }
}

/// `std::clamp` as MSVC has it: the upper bound looked at first.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

// ---- The block -----------------------------------------------------------------

/// A block of keys: the header, then `cap` keys' room, `len` of them used.
#[repr(C)]
pub struct Block {
    refs: AtomicUsize,
    len: usize,
    cap: usize,
}

const HEADER: usize = std::mem::size_of::<Block>();
const _: () = assert!(HEADER == 24 && HEADER % std::mem::align_of::<Key>() == 0);

/// How many times a block shared with another handle was copied to be
/// written to: what the self-test counts an edit's copies by.
static COPIES: AtomicU64 = AtomicU64::new(0);

pub fn copies() -> u64 {
    COPIES.load(Ordering::Relaxed)
}

fn layout(cap: usize) -> Layout {
    let size = cap.checked_mul(std::mem::size_of::<Key>()).and_then(|bytes| bytes.checked_add(HEADER));
    match size.and_then(|size| Layout::from_size_align(size, 8).ok()) {
        Some(layout) => layout,
        // More keys than there are bytes: as when the memory runs out.
        None => handle_alloc_error(Layout::new::<Block>()),
    }
}

/// The keys of a block.
///
/// # Safety
/// `b` is a live block.
unsafe fn keys_of(b: *mut Block) -> *mut Key {
    (b as *mut u8).add(HEADER) as *mut Key
}

/// A block of its own, room for `cap` keys, none used.
pub fn new_block(cap: usize) -> *mut Block {
    let layout = layout(cap);
    // SAFETY: the layout has a size of at least the header.
    let b = unsafe { alloc(layout) } as *mut Block;
    if b.is_null() {
        handle_alloc_error(layout);
    }
    // SAFETY: b is fresh memory, laid out for the header.
    unsafe { b.write(Block { refs: AtomicUsize::new(1), len: 0, cap }) };
    b
}

/// One more handle shares `b`.
///
/// # Safety
/// `b` is a live block.
pub unsafe fn retain(b: *mut Block) {
    (*b).refs.fetch_add(1, Ordering::Relaxed);
}

/// A handle lets `b` go; the last to do so frees it.
///
/// # Safety
/// `b` is a live block the caller's handle held.
pub unsafe fn release(b: *mut Block) {
    if (*b).refs.fetch_sub(1, Ordering::Release) == 1 {
        fence(Ordering::Acquire);
        let cap = (*b).cap;
        dealloc(b as *mut u8, layout(cap));
    }
}

/// The room a block grows to when it must hold `room` keys and has `cap`:
/// half as much again, as std::vector grows on MSVC, or `room` if that is more.
fn grown(cap: usize, room: usize) -> usize {
    let half_again = cap.saturating_add(cap / 2);
    half_again.max(room).max(4)
}

/// `b` made the handle's own, with room for `room` keys: `b` itself when no
/// other handle shares it and it has the room, a copy (the handle's share of
/// `b` let go) otherwise. A missing block is made.
///
/// # Safety
/// `b` is null or a live block the caller's handle holds.
pub unsafe fn unique(b: *mut Block, room: usize) -> *mut Block {
    if b.is_null() {
        return new_block(room.max(4));
    }
    let shared = (*b).refs.load(Ordering::Acquire) != 1;
    if !shared && (*b).cap >= room {
        return b;
    }
    let len = (*b).len;
    let cap = if shared { room.max(len) } else { grown((*b).cap, room) };
    let made = new_block(cap);
    std::ptr::copy_nonoverlapping(keys_of(b), keys_of(made), len);
    (*made).len = len;
    if shared {
        COPIES.fetch_add(1, Ordering::Relaxed);
        release(b);
    } else {
        let old = (*b).cap;
        dealloc(b as *mut u8, layout(old));
    }
    made
}

/// The keys of a block as a slice (none for a missing block).
///
/// # Safety
/// `b` is null or a live block, not written to while the slice is held.
pub unsafe fn slice<'a>(b: *const Block) -> &'a [Key] {
    if b.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(keys_of(b as *mut Block), (*b).len)
    }
}

/// A handle's keys, to be written: the C++ handle's block, made its own first
/// (`unique`), and the handle pointed at whatever block it ends up with.
pub struct List {
    slot: *mut *mut Block,
}

impl List {
    /// # Safety
    /// `slot` is the address of a C++ handle's block (null for none), the only
    /// access to that handle while the List is used.
    pub unsafe fn new(slot: *mut *mut Block) -> List {
        List { slot }
    }

    pub fn len(&self) -> usize {
        // SAFETY: the slot holds null or a live block (new's contract).
        unsafe { self.slot.read().as_ref().map_or(0, |b| b.len) }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The keys, read.
    pub fn keys(&self) -> &[Key] {
        // SAFETY: as len.
        unsafe { slice(self.slot.read()) }
    }

    /// The keys, to be written: the block made the handle's own first. A
    /// handle with no block has no keys to write and gets none made.
    pub fn keys_mut(&mut self) -> &mut [Key] {
        // SAFETY: as len; unique leaves the slot's block the handle's alone.
        unsafe {
            let b = self.slot.read();
            if b.is_null() {
                return &mut [];
            }
            let mine = unique(b, (*b).len);
            self.slot.write(mine);
            std::slice::from_raw_parts_mut(keys_of(mine), (*mine).len)
        }
    }

    /// `key` put in at `at` (0..=len), the keys after it moved up one.
    pub fn insert(&mut self, at: usize, key: Key) {
        // SAFETY: as len; the block is the handle's own with room for one more.
        unsafe {
            let b = self.slot.read();
            let len = if b.is_null() { 0 } else { (*b).len };
            let at = at.min(len);
            let mine = unique(b, len + 1);
            self.slot.write(mine);
            let keys = keys_of(mine);
            std::ptr::copy(keys.add(at), keys.add(at + 1), len - at);
            keys.add(at).write(key);
            (*mine).len = len + 1;
        }
    }

    pub fn push(&mut self, key: Key) {
        let len = self.len();
        self.insert(len, key);
    }

    /// The keys from `first` up to `last` (not included) taken out.
    pub fn erase(&mut self, first: usize, last: usize) {
        let len = self.len();
        let last = last.min(len);
        let first = first.min(last);
        if first == last {
            return;
        }
        // SAFETY: as insert.
        unsafe {
            let mine = unique(self.slot.read(), len);
            self.slot.write(mine);
            let keys = keys_of(mine);
            std::ptr::copy(keys.add(last), keys.add(first), len - last);
            (*mine).len = len - (last - first);
        }
    }

    /// No keys: the block kept when it is the handle's own, let go otherwise.
    pub fn clear(&mut self) {
        // SAFETY: as len.
        unsafe {
            let b = self.slot.read();
            if b.is_null() {
                return;
            }
            if (*b).refs.load(Ordering::Acquire) == 1 {
                (*b).len = 0;
            } else {
                release(b);
                self.slot.write(std::ptr::null_mut());
            }
        }
    }
}

// ---- MSVC's std::sort, step for step ---------------------------------------------

/// MSVC's `std::sort` (VC/Tools/MSVC/14.44.35207/include/algorithm,
/// `_Sort_unchecked` and what it calls), so that elements its order calls
/// equal come out where the C++ left them: insertion sort up to 32, Tukey's
/// ninther, the three-way partition, heap sort once 1.5 log2(N) divisions are
/// spent.
pub fn msvc_sort<T: Copy>(v: &mut [T], less: &impl Fn(&T, &T) -> bool) {
    let n = v.len();
    sort_unchecked(v, 0, n, n as isize, less);
}

const ISORT_MAX: usize = 32;

fn sort_unchecked<T: Copy>(v: &mut [T], mut first: usize, mut last: usize, mut ideal: isize, less: &impl Fn(&T, &T) -> bool) {
    loop {
        if last - first <= ISORT_MAX {
            insertion_sort(v, first, last, less);
            return;
        }
        if ideal <= 0 {
            make_heap(v, first, last, less);
            sort_heap(v, first, last, less);
            return;
        }
        let (mid_first, mid_second) = partition_by_median_guess(v, first, last, less);
        ideal = (ideal >> 1) + (ideal >> 2);
        if mid_first - first < last - mid_second {
            sort_unchecked(v, first, mid_first, ideal, less);
            first = mid_second;
        } else {
            sort_unchecked(v, mid_second, last, ideal, less);
            last = mid_first;
        }
    }
}

fn insertion_sort<T: Copy>(v: &mut [T], first: usize, last: usize, less: &impl Fn(&T, &T) -> bool) {
    if first == last {
        return;
    }
    let mut mid = first;
    loop {
        mid += 1;
        if mid == last {
            return;
        }
        let mut hole = mid;
        let val = v[mid];
        if less(&val, &v[first]) {
            // A new earliest element: all before it move up one.
            v.copy_within(first..mid, first + 1);
            v[first] = val;
        } else {
            let mut prev = hole;
            loop {
                prev -= 1;
                if !less(&val, &v[prev]) {
                    break;
                }
                v[hole] = v[prev];
                hole = prev;
            }
            v[hole] = val;
        }
    }
}

fn med3<T: Copy>(v: &mut [T], first: usize, mid: usize, last: usize, less: &impl Fn(&T, &T) -> bool) {
    if less(&v[mid], &v[first]) {
        v.swap(mid, first);
    }
    if less(&v[last], &v[mid]) {
        v.swap(last, mid);
        if less(&v[mid], &v[first]) {
            v.swap(mid, first);
        }
    }
}

/// `last` included.
fn guess_median<T: Copy>(v: &mut [T], first: usize, mid: usize, last: usize, less: &impl Fn(&T, &T) -> bool) {
    let count = last - first;
    if 40 < count {
        let step = (count + 1) >> 3;
        let two_step = step << 1;
        med3(v, first, first + step, first + two_step, less);
        med3(v, mid - step, mid, mid + step, less);
        med3(v, last - two_step, last - step, last, less);
        med3(v, first + step, mid, last - step, less);
    } else {
        med3(v, first, mid, last, less);
    }
}

fn partition_by_median_guess<T: Copy>(v: &mut [T], first: usize, last: usize, less: &impl Fn(&T, &T) -> bool) -> (usize, usize) {
    let mid = first + ((last - first) >> 1);
    guess_median(v, first, mid, last - 1, less);
    let mut pfirst = mid;
    let mut plast = pfirst + 1;
    while first < pfirst && !less(&v[pfirst - 1], &v[pfirst]) && !less(&v[pfirst], &v[pfirst - 1]) {
        pfirst -= 1;
    }
    while plast < last && !less(&v[plast], &v[pfirst]) && !less(&v[pfirst], &v[plast]) {
        plast += 1;
    }
    let mut gfirst = plast;
    let mut glast = pfirst;
    loop {
        while gfirst < last {
            if less(&v[pfirst], &v[gfirst]) {
            } else if less(&v[gfirst], &v[pfirst]) {
                break;
            } else if plast != gfirst {
                v.swap(plast, gfirst);
                plast += 1;
            } else {
                plast += 1;
            }
            gfirst += 1;
        }
        while first < glast {
            let glast_prev = glast - 1;
            if less(&v[glast_prev], &v[pfirst]) {
            } else if less(&v[pfirst], &v[glast_prev]) {
                break;
            } else {
                pfirst -= 1;
                if pfirst != glast_prev {
                    v.swap(pfirst, glast_prev);
                }
            }
            glast -= 1;
        }
        if glast == first && gfirst == last {
            return (pfirst, plast);
        }
        if glast == first {
            // No room at the bottom: the pivot rotated upward.
            if plast != gfirst {
                v.swap(pfirst, plast);
            }
            plast += 1;
            v.swap(pfirst, gfirst);
            pfirst += 1;
            gfirst += 1;
        } else if gfirst == last {
            // No room at the top: the pivot rotated downward.
            glast -= 1;
            pfirst -= 1;
            if glast != pfirst {
                v.swap(glast, pfirst);
            }
            plast -= 1;
            v.swap(pfirst, plast);
        } else {
            glast -= 1;
            v.swap(gfirst, glast);
            gfirst += 1;
        }
    }
}

fn push_heap_by_index<T: Copy>(v: &mut [T], first: usize, mut hole: isize, top: isize, val: T, less: &impl Fn(&T, &T) -> bool) {
    let mut idx = (hole - 1) >> 1;
    while top < hole && less(&v[first + idx as usize], &val) {
        v[first + hole as usize] = v[first + idx as usize];
        hole = idx;
        idx = (hole - 1) >> 1;
    }
    v[first + hole as usize] = val;
}

fn pop_heap_hole_by_index<T: Copy>(v: &mut [T], first: usize, mut hole: isize, bottom: isize, val: T, less: &impl Fn(&T, &T) -> bool) {
    let top = hole;
    let mut idx = hole;
    let max_non_leaf = (bottom - 1) >> 1;
    while idx < max_non_leaf {
        idx = 2 * idx + 2;
        if less(&v[first + idx as usize], &v[first + idx as usize - 1]) {
            idx -= 1;
        }
        v[first + hole as usize] = v[first + idx as usize];
        hole = idx;
    }
    if idx == max_non_leaf && bottom % 2 == 0 {
        v[first + hole as usize] = v[first + bottom as usize - 1];
        hole = bottom - 1;
    }
    push_heap_by_index(v, first, hole, top, val, less);
}

fn make_heap<T: Copy>(v: &mut [T], first: usize, last: usize, less: &impl Fn(&T, &T) -> bool) {
    let bottom = (last - first) as isize;
    let mut hole = bottom >> 1;
    while hole > 0 {
        hole -= 1;
        let val = v[first + hole as usize];
        pop_heap_hole_by_index(v, first, hole, bottom, val, less);
    }
}

fn sort_heap<T: Copy>(v: &mut [T], first: usize, mut last: usize, less: &impl Fn(&T, &T) -> bool) {
    while last - first >= 2 {
        // _Pop_heap_unchecked: the top to the end, the end's element into the hole.
        let end = last - 1;
        let val = v[end];
        v[end] = v[first];
        pop_heap_hole_by_index(v, first, 0, (end - first) as isize, val, less);
        last -= 1;
    }
}

/// `std::is_sorted` with this order: no element before the one ahead of it.
pub fn is_sorted<T>(v: &[T], less: impl Fn(&T, &T) -> bool) -> bool {
    v.windows(2).all(|pair| !less(&pair[1], &pair[0]))
}

fn by_frame(a: &Key, b: &Key) -> bool {
    a.frame < b.frame
}

// ---- What the editor asks of the keys ------------------------------------------------

/// The value the keys (or `base`, with none) give at `frame`: `Property::keyedAt`.
pub fn value(keys: &[Key], base: f64, frame: f64) -> f64 {
    // One pass: whether the keys are in order, and the first key at or after
    // `frame` past the first -- the segment the C++ found in a second pass.
    let Some(first) = keys.first() else {
        return base;
    };
    let mut ahead = 0;
    let mut previous = first.frame;
    let mut in_order = true;
    for (i, k) in keys.iter().enumerate().skip(1) {
        if k.frame < previous {
            in_order = false;
            break;
        }
        if ahead == 0 && frame <= k.frame {
            ahead = i;
        }
        previous = k.frame;
    }
    if in_order {
        if frame <= first.frame {
            return first.value;
        }
        return match ahead {
            0 => keys[keys.len() - 1].value,
            i => keyframes::segment_value(&motion_key(&keys[i - 1]), &end_key(&keys[i]), frame),
        };
    }
    // A drag leaves its keys out of order until the pointer lets go: the C++
    // sorted a copy and asked it again, and again while it still read as out
    // of order (frames that are not numbers can make it so), which only ends
    // if a sort puts them in order. The same rounds here, but a bounded
    // number of them: where the C++ would ask without end -- until the stack
    // ran out -- the copy is read as it is.
    let mut ordered = keys.to_vec();
    for _ in 0..64 {
        msvc_sort(&mut ordered, &by_frame);
        if is_sorted(&ordered, by_frame) {
            break;
        }
    }
    sorted_value(&ordered, base, frame)
}

fn sorted_value(keys: &[Key], base: f64, frame: f64) -> f64 {
    let Some(first) = keys.first() else {
        return base;
    };
    if frame <= first.frame {
        return first.value;
    }
    for pair in keys.windows(2) {
        if frame <= pair[1].frame {
            // The segment's value, eased or along the curve drawn by hand.
            return keyframes::segment_value(&motion_key(&pair[0]), &end_key(&pair[1]), frame);
        }
    }
    keys[keys.len() - 1].value
}

/// The share of the way from `k` to the next key at `t`: `eased`.
pub fn eased(t: f64, k: &Key) -> f64 {
    keyframes::eased(t, &motion_key(k))
}

/// The four points of the segment from `a` to `b`, its handles where they
/// are drawn: `segmentPoints`.
pub fn segment_points(a: &Key, b: &Key) -> [Point; 4] {
    let mut c = a.curve;
    if !a.custom {
        c = match a.ease.kind {
            KIND_LINEAR => [0.0, 0.0, 1.0, 1.0],
            KIND_EASE_IN => [0.42, 0.0, 1.0, 1.0],
            KIND_EASE_OUT => [0.0, 0.0, 0.58, 1.0],
            _ => [0.42, 0.0, 0.58, 1.0],
        };
    }
    let dt = b.frame - a.frame;
    let dv = b.value - a.value;
    let drawn = a.custom && a.absolute;
    [
        Point { x: a.frame, y: a.value },
        Point { x: a.frame + dt * c[0], y: if drawn { a.value + c[1] } else { a.value + dv * c[1] } },
        Point { x: a.frame + dt * c[2], y: if drawn { b.value + c[3] } else { a.value + dv * c[3] } },
        Point { x: b.frame, y: b.value },
    ]
}

/// The segment from `a` to the key at `b_frame`, `b_value` drawn with its
/// handles at `out` and `inn`: `setSegment`.
pub fn set_segment(a: &mut Key, b_frame: f64, b_value: f64, out: Point, inn: Point) {
    let dt = b_frame - a.frame;
    if dt <= 0.0 {
        return;
    }
    a.curve = [clamp((out.x - a.frame) / dt, 0.0, 1.0), out.y - a.value, clamp((inn.x - a.frame) / dt, 0.0, 1.0), inn.y - b_value];
    // The motion path's timing, normalised (Key::normCurve): Position's alone,
    // started by its paired-curve sync in the editor and kept in step here.
    if a.has_norm_curve {
        let dv = b_value - a.value;
        if dv.abs() > 1e-3 {
            a.norm_curve = [clamp(a.curve[1] / dv, -3.0, 3.0), clamp(a.curve[3] / dv, -3.0, 3.0)];
        } else {
            a.has_norm_curve = false;
        }
    }
    a.custom = true;
    a.absolute = true;
    a.ease = Ease::CUSTOM;
}

/// The segment starting at key `index` split at `frame` by a key on its
/// curve, both halves drawn to keep its shape: `splitSegment`. The new key's
/// index, or -1 where nothing was split.
pub fn split_segment(list: &mut List, index: i32, frame: f64) -> i32 {
    if index < 0 || index + 1 >= list.len() as i32 {
        return -1;
    }
    let keys = list.keys();
    let (mut a, b) = (keys[index as usize], keys[index as usize + 1]);
    if frame <= a.frame + 1e-6 || frame >= b.frame - 1e-6 || a.ease.kind == KIND_HOLD {
        return -1;
    }
    let c = segment_points(&a, &b);
    let t = keyframes::halve(48, |t| keyframes::on_curve(&c, t).x < frame, |lo, hi| (lo + hi) * 0.5);
    let l0 = keyframes::lerp(c[0], c[1], t);
    let l1 = keyframes::lerp(c[1], c[2], t);
    let l2 = keyframes::lerp(c[2], c[3], t);
    let h0 = keyframes::lerp(l0, l1, t);
    let h1 = keyframes::lerp(l1, l2, t);
    let point = keyframes::lerp(h0, h1, t);
    let mut key = Key { frame, value: point.y, has_norm_curve: a.has_norm_curve, ..Key::default() };
    set_segment(&mut a, key.frame, key.value, l0, h0);
    set_segment(&mut key, b.frame, b.value, h1, l2);
    list.keys_mut()[index as usize] = a;
    list.insert(index as usize + 1, key);
    index + 1
}

/// A key's value set at `frame`, or a key made there: `Property::set`.
pub fn set(list: &mut List, frame: f64, value: f64) {
    // The key at `i` takes the value; the handles that keep the motion path's
    // timing (normCurve) are worked out again on both sides of it.
    fn apply_value_at(keys: &mut [Key], i: usize, value: f64) {
        if i > 0 {
            let prev = &mut keys[i - 1];
            if prev.custom && prev.absolute && prev.has_norm_curve {
                prev.norm_curve[0] = clamp(prev.norm_curve[0], -3.0, 3.0);
                prev.norm_curve[1] = clamp(prev.norm_curve[1], -3.0, 3.0);
                let dv_new = value - prev.value;
                if dv_new.abs() > 1e-6 {
                    prev.curve[1] = prev.norm_curve[0] * dv_new;
                    prev.curve[3] = prev.norm_curve[1] * dv_new;
                }
            }
        }
        if i + 1 < keys.len() {
            let next_value = keys[i + 1].value;
            let cur = &mut keys[i];
            if cur.custom && cur.absolute && cur.has_norm_curve {
                cur.norm_curve[0] = clamp(cur.norm_curve[0], -3.0, 3.0);
                cur.norm_curve[1] = clamp(cur.norm_curve[1], -3.0, 3.0);
                let dv_new = next_value - value;
                if dv_new.abs() > 1e-6 {
                    cur.curve[1] = cur.norm_curve[0] * dv_new;
                    cur.curve[3] = cur.norm_curve[1] * dv_new;
                }
            }
        }
        keys[i].value = value;
    }
    if let Some(i) = list.keys().iter().position(|k| (k.frame - frame).abs() < 0.001) {
        apply_value_at(list.keys_mut(), i, value);
        return;
    }
    if !is_sorted(list.keys(), by_frame) {
        msvc_sort(list.keys_mut(), &by_frame);
    }
    let len = list.len();
    for i in 0..len.saturating_sub(1) {
        let (here, next) = (list.keys()[i], list.keys()[i + 1]);
        if frame > here.frame + 0.001 && frame < next.frame - 0.001 {
            if here.custom && here.absolute && here.ease.kind != KIND_HOLD {
                let split = split_segment(list, i as i32, frame);
                if split >= 0 && (split as usize) < list.len() {
                    apply_value_at(list.keys_mut(), split as usize, value);
                    return;
                }
            }
            let key = Key { frame, value, ease: here.ease, ..Key::default() };
            list.insert(i + 1, key);
            return;
        }
    }
    list.push(Key { frame, value, ..Key::default() });
    msvc_sort(list.keys_mut(), &by_frame);
}

/// Keys `first` to `last` played backwards in their span: `reverseKeys`.
pub fn reverse(list: &mut List, first: i32, last: i32) -> bool {
    if first < 0 || last >= list.len() as i32 || last - first < 1 {
        return false;
    }
    let was: Vec<Key> = list.keys()[first as usize..=last as usize].to_vec();
    let m = (last - first) as usize;
    let span = was[0].frame + was[m].frame;
    let mut turned = vec![Key::default(); m + 1];
    for j in 0..=m {
        let from = &was[m - j];
        let key = &mut turned[j];
        key.frame = span - from.frame;
        key.value = from.value;
        key.continuous = from.continuous;
        key.has_spatial = from.has_spatial;
        // The same path run the other way: the handle it came in by is the
        // one it now leaves by, where it was.
        key.spatial_out = from.spatial_in;
        key.spatial_in = from.spatial_out;
        key.timing = from.timing;
        key.label = from.label;
    }
    for j in 0..m {
        // The move from turned[j] to turned[j+1] is the old move from
        // was[m-j-1] to was[m-j], run backwards.
        let (a, b) = (&was[m - j - 1], &was[m - j]);
        let (next_frame, next_value) = (turned[j + 1].frame, turned[j + 1].value);
        let key = &mut turned[j];
        if a.ease.kind == KIND_HOLD || !a.custom {
            key.ease = match a.ease.kind {
                KIND_EASE_IN => Ease { kind: KIND_EASE_OUT, name: 0 },
                KIND_EASE_OUT => Ease { kind: KIND_EASE_IN, name: 0 },
                _ => a.ease,
            };
            key.custom = false;
            key.absolute = a.absolute;
            key.curve = a.curve;
        } else {
            // A shaped move: its handles mirrored in time, in and out swapped.
            let c = segment_points(a, b);
            set_segment(key, next_frame, next_value, Point { x: span - c[2].x, y: c[2].y }, Point { x: span - c[1].x, y: c[1].y });
        }
    }
    // The last key's own move, onward past the range, stays the move that was there.
    let onward = &was[m];
    turned[m].ease = onward.ease;
    turned[m].custom = onward.custom;
    turned[m].absolute = onward.absolute;
    turned[m].curve = onward.curve;
    list.keys_mut()[first as usize..=last as usize].copy_from_slice(&turned);
    true
}

// ---- For C++ (wavy_core.h) ------------------------------------------------------------

pub mod ffi {
    use super::*;

    /// A block of its own with room for `cap` keys, none used.
    #[no_mangle]
    pub extern "C" fn wavy_keys_new(cap: usize) -> *mut Block {
        new_block(cap)
    }

    /// A block made from `count` keys.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_from(keys: *const Key, count: usize) -> *mut Block {
        let b = new_block(count.max(1));
        if count > 0 {
            std::ptr::copy_nonoverlapping(keys, keys_of(b), count);
        }
        (*b).len = count;
        b
    }

    /// One more handle shares `keys`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_retain(keys: *mut Block) {
        if !keys.is_null() {
            retain(keys);
        }
    }

    /// A handle lets `keys` go.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_release(keys: *mut Block) {
        if !keys.is_null() {
            release(keys);
        }
    }

    /// `keys` made the caller's own, with room for `room` keys (see `unique`).
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_unique(keys: *mut Block, room: usize) -> *mut Block {
        unique(keys, room)
    }

    /// `key` put in at `at`; where it went.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_insert(keys: *mut *mut Block, at: usize, key: *const Key) -> *mut Key {
        let key = key.read();
        let mut list = List::new(keys);
        let at = at.min(list.len());
        list.insert(at, key);
        keys_of(keys.read()).add(at)
    }

    /// Keys `first` up to `last` (not included) taken out.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_erase(keys: *mut *mut Block, first: usize, last: usize) {
        List::new(keys).erase(first, last);
    }

    /// No keys.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_clear(keys: *mut *mut Block) {
        List::new(keys).clear();
    }

    /// How many shared blocks were copied to be written to, since the program began.
    #[no_mangle]
    pub extern "C" fn wavy_keys_copies() -> u64 {
        copies()
    }

    /// How many handles hold a block (0 for none): what the history counts a
    /// property's keys by, a block one handle alone holds being its own.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_holders(keys: *const Block) -> usize {
        match keys.as_ref() {
            Some(b) => b.refs.load(Ordering::Acquire),
            None => 0,
        }
    }

    /// The value at `frame` (`Property::keyedAt`); `base` with no keys.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_value(keys: *const Block, base: f64, frame: f64) -> f64 {
        value(slice(keys), base, frame)
    }

    /// `Property::set`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_set(keys: *mut *mut Block, frame: f64, value: f64) {
        set(&mut List::new(keys), frame, value);
    }

    /// `splitSegment`: the new key's index, or -1.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_split(keys: *mut *mut Block, index: i32, frame: f64) -> i32 {
        split_segment(&mut List::new(keys), index, frame)
    }

    /// `reverseKeys`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_keys_reverse(keys: *mut *mut Block, first: i32, last: i32) -> i32 {
        reverse(&mut List::new(keys), first, last) as i32
    }

    /// `eased`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_key_eased(t: f64, key: *const Key) -> f64 {
        eased(t, &*key)
    }

    /// `segmentPoints`: x, y of each of the four points.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_key_segment_points(a: *const Key, b: *const Key, points: *mut f64) {
        let c = segment_points(&*a, &*b);
        for (i, p) in c.iter().enumerate() {
            points.add(2 * i).write(p.x);
            points.add(2 * i + 1).write(p.y);
        }
    }

    /// `setSegment`: `a`'s handles toward `b`, drawn at out and in.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_key_set_segment(a: *mut Key, b: *const Key, out_x: f64, out_y: f64, in_x: f64, in_y: f64) {
        // b is read before a is written: the same key twice has no segment.
        let (b_frame, b_value) = ((*b).frame, (*b).value);
        set_segment(&mut *a, b_frame, b_value, Point { x: out_x, y: out_y }, Point { x: in_x, y: in_y });
    }

    /// The number of an ease's name, given it if it has none.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_ease_intern(name: *const u16, length: usize) -> u32 {
        intern(if length == 0 { &[] } else { std::slice::from_raw_parts(name, length) })
    }

    /// The number of a name already given one, or u32::MAX.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_ease_number(name: *const u16, length: usize) -> u32 {
        number_of(if length == 0 { &[] } else { std::slice::from_raw_parts(name, length) }).unwrap_or(u32::MAX)
    }

    /// The name a number was given (UTF-16, `*length` of it); null for none.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_ease_name(number: u32, length: *mut usize) -> *const u16 {
        let (at, len) = name_of(number);
        if !length.is_null() {
            length.write(len);
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(frame: f64, value: f64) -> Key {
        Key { frame, value, ..Key::default() }
    }

    struct Handle(*mut Block);
    impl Handle {
        fn list(&mut self) -> List {
            unsafe { List::new(&mut self.0) }
        }
        fn frames(&self) -> Vec<f64> {
            unsafe { slice(self.0) }.iter().map(|k| k.frame).collect()
        }
    }
    impl Clone for Handle {
        fn clone(&self) -> Self {
            if !self.0.is_null() {
                unsafe { retain(self.0) };
            }
            Handle(self.0)
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { release(self.0) };
            }
        }
    }

    #[test]
    fn a_copy_shares_until_written() {
        let mut a = Handle(std::ptr::null_mut());
        for f in [0.0, 10.0, 20.0] {
            a.list().push(key(f, f));
        }
        let b = a.clone();
        assert_eq!(a.0, b.0);
        let before = copies();
        a.list().keys_mut()[1].value = 99.0;
        assert_ne!(a.0, b.0);
        assert!(copies() > before);
        assert_eq!(unsafe { slice(b.0) }[1].value, 10.0);
        assert_eq!(unsafe { slice(a.0) }[1].value, 99.0);
    }

    #[test]
    fn insert_erase_clear() {
        let mut h = Handle(std::ptr::null_mut());
        for f in 0..10 {
            h.list().push(key(f as f64, 0.0));
        }
        h.list().insert(0, key(-1.0, 0.0));
        h.list().erase(3, 5);
        assert_eq!(h.frames(), vec![-1.0, 0.0, 1.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
        let shared = h.clone();
        h.list().clear();
        assert!(h.0.is_null());
        assert_eq!(shared.frames().len(), 9);
    }

    #[test]
    fn sorting_as_msvc_keeps_order_of_equals_when_small() {
        // Insertion sort up to 32: equal frames keep their order.
        let mut keys: Vec<Key> = (0..20).map(|i| key(((i * 7) % 5) as f64, i as f64)).collect();
        msvc_sort(&mut keys, &by_frame);
        assert!(is_sorted(&keys, by_frame));
        for pair in keys.windows(2) {
            if pair[0].frame == pair[1].frame {
                assert!(pair[0].value < pair[1].value);
            }
        }
    }

    #[test]
    fn sorting_large_and_adversarial() {
        for n in [33usize, 41, 100, 1000, 5000] {
            let mut v: Vec<u64> = (0..n as u64).map(|i| (i * 2654435761) % 97).collect();
            msvc_sort(&mut v, &|a: &u64, b: &u64| a < b);
            assert!(v.windows(2).all(|p| p[0] <= p[1]), "n {n}");
            // All equal, and already sorted, and reversed.
            let mut same = vec![3u64; n];
            msvc_sort(&mut same, &|a: &u64, b: &u64| a < b);
            let mut down: Vec<u64> = (0..n as u64).rev().collect();
            msvc_sort(&mut down, &|a: &u64, b: &u64| a < b);
            assert!(down.windows(2).all(|p| p[0] <= p[1]));
        }
    }

    #[test]
    fn heap_sort_when_divisions_run_out() {
        let mut v: Vec<u64> = (0..500u64).map(|i| (i * 7919) % 211).collect();
        let n = v.len();
        sort_unchecked(&mut v, 0, n, 0, &|a: &u64, b: &u64| a < b);
        assert!(v.windows(2).all(|p| p[0] <= p[1]));
    }

    #[test]
    fn values_and_set() {
        let mut h = Handle(std::ptr::null_mut());
        h.list().push(key(0.0, 0.0));
        h.list().push(key(10.0, 100.0));
        let v = value(unsafe { slice(h.0) }, 5.0, 5.0);
        assert_eq!(v, 50.0);
        set(&mut h.list(), 5.0, 7.0);
        assert_eq!(h.frames(), vec![0.0, 5.0, 10.0]);
        set(&mut h.list(), 5.0005, 8.0);
        assert_eq!(unsafe { slice(h.0) }[1].value, 8.0);
        assert_eq!(value(&[], 3.0, 1.0), 3.0);
    }

    #[test]
    fn names_round_trip() {
        let name: Vec<u16> = "wobble".encode_utf16().collect();
        let n = intern(&name);
        assert_eq!(intern(&name), n);
        assert_eq!(number_of(&name), Some(n));
        let (at, len) = name_of(n);
        assert_eq!(unsafe { std::slice::from_raw_parts(at, len) }, &name[..]);
        assert_eq!(number_of(&[0xD800]), None);
    }

    #[test]
    fn reversing_keeps_the_path_where_it_is_and_the_labels_on_their_keys() {
        let mut h = Handle(std::ptr::null_mut());
        for (f, v) in [(0.0, 1.0), (10.0, 5.0)] {
            h.list().push(key(f, v));
        }
        {
            let mut list = h.list();
            let first = &mut list.keys_mut()[0];
            first.has_spatial = true;
            first.spatial_out = [3.0, 4.0];
            first.label = 2;
        }
        assert!(reverse(&mut h.list(), 0, 1));
        let list = h.list();
        let last = list.keys()[1];
        assert_eq!((last.has_spatial, last.spatial_in, last.label), (true, [3.0, 4.0], 2));
    }

    #[test]
    fn reversed_twice_is_where_it_was() {
        let mut h = Handle(std::ptr::null_mut());
        for (f, v) in [(0.0, 1.0), (4.0, 3.0), (10.0, -2.0)] {
            h.list().push(key(f, v));
        }
        assert!(reverse(&mut h.list(), 0, 2));
        assert_eq!(h.frames(), vec![0.0, 6.0, 10.0]);
        assert!(reverse(&mut h.list(), 0, 2));
        assert_eq!(h.frames(), vec![0.0, 4.0, 10.0]);
        assert!(!reverse(&mut h.list(), 1, 1));
    }
}
