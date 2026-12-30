//! A plan as instructions: which value lies in which register, and when one
//! has to make room. The value read furthest ahead makes room first; one that
//! can be fetched again is not put away before.

use super::maker::{From, Instructs, Place};
use super::plan::{Item, Plan};
use super::values::{Def, Piece, NONE, P, V};

/// A number read again within so many items is worth a register that is free.
const SOON: u32 = 10;

struct Emit<'a, M: Instructs> {
    m: &'a mut M,
    defs: &'a [Def],
    /// By value: the items that read it, in order, and how many are past.
    reads: Vec<Vec<u32>>,
    past: Vec<usize>,
    now: u32,
    register: Vec<Option<u8>>,
    holds: Vec<V>,
    slot: Vec<Option<u32>>,
    slots: u32,
    /// Registers that keep what they hold.
    standing: u32,
    staying: u32,
}

/// Puts a piece's instructions after those `m` has: where they begin, and how
/// many slots it takes; or none where something lies further than an
/// instruction reaches.
pub fn emit<M: Instructs>(m: &mut M, piece: &Piece, plan: &Plan, homes: u32, wide: u32) -> Option<(usize, u32)> {
    let start = m.begin(homes, wide);
    let n = piece.defs.len();
    let mut reads = vec![Vec::new(); n];
    let mut read = |v: V, at: usize| {
        let r: &mut Vec<u32> = &mut reads[v as usize];
        if r.last() != Some(&(at as u32)) {
            r.push(at as u32);
        }
    };
    let mut inside = false;
    let mut pool_reads: Vec<(usize, V)> = Vec::new();
    let mut counts = vec![0usize; n];
    // An item's place is its number and one: what is read there is ahead while
    // `now` is the place before.
    for (at, item) in plan.items.iter().enumerate().map(|(k, i)| (k + 1, i)) {
        match item {
            Item::Do(v) => {
                for i in piece.defs[*v as usize].inputs() {
                    read(i, at);
                    counts[i as usize] += if inside { 1 } else { 6 };
                }
            }
            Item::Group(g) => {
                inside = true;
                // Compared, and once inside put by for the next time.
                for &i in &plan.groups[*g].inputs {
                    read(i, at);
                    read(i, at + 1);
                }
            }
            Item::Done => inside = false,
            Item::Out(_, v) => read(*v, at),
        }
    }
    for (v, d) in piece.defs.iter().enumerate() {
        if d.op == P::Pool && counts[v] >= 12 {
            pool_reads.push((counts[v], v as V));
        }
    }
    pool_reads.sort_by_key(|&(c, v)| (std::cmp::Reverse(c), v));
    pool_reads.truncate(M::STANDING);
    let mut e = Emit {
        m,
        defs: &piece.defs,
        reads,
        past: vec![0; n],
        now: 0,
        register: vec![None; n],
        holds: vec![NONE; M::REGISTERS],
        slot: vec![None; n],
        slots: 0,
        standing: 0,
        staying: 0,
    };
    for (k, &(_, v)) in pool_reads.iter().enumerate() {
        let r = (M::REGISTERS - 1 - k) as u8;
        e.fetch(r, v)?;
        e.standing |= 1 << r;
    }
    e.m.turn();
    e.body(piece, plan)?;
    (e.m.end() && M::reaches(e.slots)).then_some((start, e.slots))
}

impl<M: Instructs> Emit<'_, M> {
    /// The next item that reads a value after the one at hand, or none.
    fn next(&mut self, v: V) -> Option<u32> {
        let v = v as usize;
        while self.reads[v].get(self.past[v]).is_some_and(|&at| at <= self.now) {
            self.past[v] += 1;
        }
        self.reads[v].get(self.past[v]).copied()
    }
    /// Where a value lies in memory, if it does.
    fn lies(&self, v: V) -> Option<Place> {
        let d = self.defs[v as usize];
        let (place, k) = match (self.slot[v as usize], d.op) {
            (Some(k), _) => (Place::Slot(k), k),
            (_, P::Pool) => (Place::Pool(d.imm), d.imm),
            (_, P::Home) => (Place::Home(d.imm), d.imm),
            (_, P::Mask) => (Place::Mask, 0),
            (_, P::Near) => (Place::Near(d.imm), d.imm >> 3),
            (_, P::Flat) => (Place::Flat(d.imm), d.imm >> 3),
            (_, P::Plane) => (Place::Plane(d.imm), d.imm >> 1),
            _ => return None,
        };
        M::reaches(k).then_some(place)
    }
    fn fetch(&mut self, r: u8, v: V) -> Option<()> {
        let place = self.lies(v)?;
        self.m.load(r, place);
        self.hold(r, v);
        Some(())
    }
    fn hold(&mut self, r: u8, v: V) {
        self.holds[r as usize] = v;
        self.register[v as usize] = Some(r);
    }
    fn let_go(&mut self, r: u8) {
        let v = std::mem::replace(&mut self.holds[r as usize], NONE);
        if v != NONE && self.register[v as usize] == Some(r) {
            self.register[v as usize] = None;
        }
    }
    fn new_slot(&mut self, v: V) -> Option<u32> {
        let k = self.slots;
        self.slots += 1;
        self.slot[v as usize] = Some(k);
        M::reaches(k).then_some(k)
    }
    /// Makes room of a register: what it holds is put away if it will be read
    /// and cannot be fetched from where it came.
    fn clear(&mut self, r: u8) -> Option<()> {
        let v = self.holds[r as usize];
        if v == NONE {
            return Some(());
        }
        let again = matches!(self.defs[v as usize].op, P::Pool | P::Home | P::Mask | P::Near | P::Flat | P::Plane);
        if !again && self.slot[v as usize].is_none() && self.next(v).is_some() {
            let k = self.new_slot(v)?;
            self.m.store(r, Place::Slot(k));
        }
        self.let_go(r);
        Some(())
    }
    /// A register to use, none of `busy`.
    fn take(&mut self, busy: u32) -> Option<u8> {
        let closed = busy | self.standing | self.staying;
        let mut best: Option<(u32, u8)> = None;
        for r in 0..M::REGISTERS as u8 {
            if closed & 1 << r != 0 {
                continue;
            }
            let v = self.holds[r as usize];
            let ahead = if v == NONE { u32::MAX } else { self.next(v).map_or(u32::MAX - 1, |at| at.min(u32::MAX - 2)) };
            if best.map_or(true, |(most, _)| ahead > most) {
                best = Some((ahead, r));
            }
            if v == NONE {
                break;
            }
        }
        let (_, r) = best?;
        self.clear(r)?;
        Some(r)
    }
    /// The register a value lies in, fetched if it lies in none.
    fn ensure(&mut self, v: V, busy: u32) -> Option<u8> {
        if let Some(r) = self.register[v as usize] {
            return Some(r);
        }
        let r = self.take(busy)?;
        self.fetch(r, v)?;
        Some(r)
    }

    fn body(&mut self, piece: &Piece, plan: &Plan) -> Option<()> {
        for (k, item) in plan.items.iter().enumerate() {
            // Reads by this very item are still ahead until it is done.
            let at = k as u32 + 1;
            self.now = at - 1;
            match item {
                Item::Do(v) => self.value(*v, at, plan.kept[*v as usize])?,
                Item::Group(g) => {
                    let inputs = &plan.groups[*g].inputs;
                    let slots: Vec<u32> = inputs
                        .iter()
                        .map(|_| {
                            self.slots += 1;
                            self.slots - 1
                        })
                        .collect();
                    if !M::reaches(self.slots) {
                        return None;
                    }
                    for (k, &i) in inputs.iter().enumerate() {
                        let r = self.ensure(i, 0)?;
                        self.m.compare(k == 0, r, slots[k]);
                    }
                    self.now = at;
                    let end = plan.items[k..].iter().position(|i| matches!(i, Item::Done))? as u32 + at;
                    // Room for the group, made before the way parts: whether it
                    // is gone through or not, the same registers hold the same after.
                    loop {
                        let mut free = 0;
                        let mut furthest: Option<(u32, u8)> = None;
                        for r in 0..M::REGISTERS as u8 {
                            if self.standing & 1 << r != 0 {
                                continue;
                            }
                            let v = self.holds[r as usize];
                            let next = if v == NONE { None } else { self.last_or_after(v, end) };
                            match next {
                                None => free += 1,
                                Some(ahead) => {
                                    if furthest.map_or(true, |(f, _)| ahead > f) {
                                        furthest = Some((ahead, r));
                                    }
                                }
                            }
                        }
                        if free >= M::ROOM {
                            break;
                        }
                        self.clear(furthest?.1)?;
                    }
                    for r in 0..M::REGISTERS as u8 {
                        let v = self.holds[r as usize];
                        if v != NONE && self.standing & 1 << r == 0 && self.last_or_after(v, end).is_some() {
                            self.staying |= 1 << r;
                        }
                    }
                    // One read in the group and after it, and in no register: put
                    // away already, or fetched from where it came.
                    self.m.group(!inputs.is_empty());
                    for (k, &i) in inputs.iter().enumerate() {
                        let r = self.ensure(i, 0)?;
                        self.m.store(r, Place::Slot(slots[k]));
                    }
                }
                Item::Done => {
                    for r in 0..M::REGISTERS as u8 {
                        if (self.standing | self.staying) & 1 << r == 0 {
                            self.let_go(r);
                        }
                    }
                    self.staying = 0;
                    self.m.done();
                }
                Item::Out(..) => return self.outs(piece, plan, k),
            }
        }
        Some(())
    }
    /// The first read of a value after the item `end`, if there is one.
    fn last_or_after(&self, v: V, end: u32) -> Option<u32> {
        let r = &self.reads[v as usize];
        let k = r.partition_point(|&at| at <= end);
        r.get(k).copied()
    }

    /// Which of an operation's numbers is taken straight out of memory: one
    /// that lies in no register and is not worth one.
    fn stays(&mut self, d: &Def, at: u32) -> Option<(usize, Place)> {
        let may = M::may_lie(d.op);
        if may == 0 {
            return None;
        }
        let mut best: Option<(u32, usize, Place)> = None;
        for (k, i) in d.inputs().enumerate() {
            let twice = d.inputs().filter(|&j| j == i).count() > 1;
            if may >> k & 1 == 0 || twice || self.register[i as usize].is_some() {
                continue;
            }
            let Some(place) = self.lies(i).filter(|p| !matches!(p, Place::Near(_))) else { continue };
            let r = &self.reads[i as usize];
            let ahead = r.get(r.partition_point(|&a| a <= at)).copied().unwrap_or(u32::MAX);
            if best.map_or(true, |(most, ..)| ahead > most) {
                best = Some((ahead, k, place));
            }
        }
        let (ahead, k, place) = best?;
        if ahead <= at + SOON {
            let closed = self.standing | self.staying;
            for r in 0..M::REGISTERS as u8 {
                let v = self.holds[r as usize];
                if closed & 1 << r == 0 && (v == NONE || self.next(v).is_none()) {
                    return None;
                }
            }
        }
        Some((k, place))
    }

    fn value(&mut self, v: V, at: u32, kept: bool) -> Option<()> {
        let d = self.defs[v as usize];
        let stays = self.stays(&d, at);
        let mut from = [From::Nothing; 4];
        let mut regs = [99u8; 4];
        let mut busy = 0u32;
        for (k, i) in d.inputs().enumerate() {
            if let Some((_, place)) = stays.filter(|s| s.0 == k) {
                from[k] = From::At(place);
                continue;
            }
            regs[k] = self.ensure(i, busy)?;
            from[k] = From::Register(regs[k]);
            busy |= 1 << regs[k];
        }
        self.now = at;
        // Registers whose value is read here for the last time.
        let mut over = 0u32;
        for &r in &regs {
            if r < 32 && (self.standing | self.staying) & 1 << r == 0 && self.next(self.holds[r as usize]).is_none() {
                over |= 1 << r;
            }
        }
        let apart = M::apart(d.op);
        let target = if apart {
            // Only the first of a mend may be written over, and only alone.
            let first = regs[0];
            if d.op == P::Mend && over & 1 << first != 0 && !regs[1..].contains(&first) {
                first
            } else {
                self.take(busy)?
            }
        } else if over != 0 {
            // For a choice any of the three; else any at all.
            over.trailing_zeros() as u8
        } else {
            self.take(busy)?
        };
        for r in 0..M::REGISTERS as u8 {
            if over & 1 << r != 0 {
                self.let_go(r);
            }
        }
        self.m.put(d.op, target, from, d.imm);
        self.hold(target, v);
        if kept {
            let k = self.new_slot(v)?;
            self.m.store(target, Place::Slot(k));
        }
        Some(())
    }

    /// What the piece leaves in its homes, last of all: a home that is read
    /// here for another is read before it is written.
    fn outs(&mut self, piece: &Piece, plan: &Plan, first: usize) -> Option<()> {
        let written: Vec<Place> = piece.outs.iter().map(|&(h, _)| h).collect();
        for &(_, v) in &piece.outs {
            let d = self.defs[v as usize];
            if d.op == P::Home && written.contains(&Place::Home(d.imm)) && self.slot[v as usize].is_none() {
                let r = self.ensure(v, 0)?;
                let k = self.new_slot(v)?;
                self.m.store(r, Place::Slot(k));
            }
        }
        for (k, item) in plan.items.iter().enumerate().skip(first) {
            let Item::Out(h, v) = item else { return None };
            self.now = k as u32;
            let r = self.ensure(*v, 0)?;
            let row = h.along().map(|a| a.0);
            if !M::reaches(if let Place::Home(k) = *h { k } else { row? }) {
                return None;
            }
            self.m.store(r, *h);
            self.now = k as u32 + 1;
            if self.standing & 1 << r == 0 && self.next(*v).is_none() {
                self.let_go(r);
            }
        }
        Some(())
    }
}
