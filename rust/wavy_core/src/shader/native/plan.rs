//! In what order a straight piece is worked out, and what of it only when it
//! changes.
//!
//! Most of what a noise works out for a pixel -- which cell it lies in, and
//! everything hashed out of that -- is what its neighbour just had. A number
//! cut to a whole one, or one compared with another, is the same over many
//! pixels in a row; so is all that is made of nothing else. Those numbers are
//! gathered into groups. Before a group is worked out for the next four
//! pixels, what goes into it is held against what went in last time: the same
//! to the bit, and what came out last time stands. Nothing has to be known of
//! the shader, and nothing is guessed: it is a comparison.

use super::maker::{Pace, Paces, Place};
use super::values::{Def, Piece, NONE, P, V};

pub enum Item {
    Do(V),
    /// A group begins: skipped where its inputs are what they were.
    Group(usize),
    Done,
    /// This value to this place.
    Out(Place, V),
}

pub struct Group {
    /// What has to be the same as last time; none: the same all along the run.
    pub inputs: Vec<V>,
}

pub struct Plan {
    pub items: Vec<Item>,
    pub groups: Vec<Group>,
    /// By value: whether it is of a group and read outside it, and so kept.
    pub kept: Vec<bool>,
}

fn fetched(op: P) -> bool {
    matches!(op, P::Pool | P::Home | P::Mask | P::Near | P::Flat | P::Plane)
}
/// Whether what comes out stays the same while what goes in moves a little.
pub fn steps(op: P) -> bool {
    use P::*;
    matches!(op, Floor | Ceil | Trunc | Round | RoundEven | FEq | FGe | FGt | IEq | IGe | IGt | UGe | UGt | FloatToInt | FloatToUint | Cut | Edge | Sign)
}
/// Roughly what one takes beside an addition.
pub fn weight(op: P) -> usize {
    match op {
        P::FDiv | P::FSqrt | P::Pixel | P::Pixels => 3,
        P::Mend => 4,
        P::Value | P::DivS | P::DivU => 10,
        P::Library => 100,
        P::Texture => 25,
        _ => 1,
    }
}

/// Which values move from pixel to pixel; `moving` says it of the homes.
fn moves(defs: &[Def], moving: &[bool]) -> Vec<bool> {
    let mut out = vec![false; defs.len()];
    for (v, d) in defs.iter().enumerate() {
        out[v] = match d.op {
            P::Pool => false,
            P::Home => moving.get(d.imm as usize).copied().unwrap_or(true),
            P::Mask | P::Near | P::Flat | P::Plane | P::Texel => true,
            op if steps(op) => false,
            _ => d.inputs().any(|i| out[i as usize]),
        };
    }
    out
}

/// Which homes hold what moves from pixel to pixel: those the pieces leave it
/// in, one through another, until nothing is added.
pub fn moving_homes(pieces: &[&Piece], homes: usize, across: Option<u32>) -> Vec<bool> {
    let mut moving = vec![false; homes];
    if let Some(h) = across {
        moving[h as usize] = true;
    }
    loop {
        let mut more = false;
        for piece in pieces {
            let m = moves(&piece.defs, &moving);
            for &(h, v) in &piece.outs {
                let Place::Home(h) = h else { continue };
                if m[v as usize] && !moving[h as usize] {
                    moving[h as usize] = true;
                    more = true;
                }
            }
        }
        if !more {
            return moving;
        }
    }
}

/// How often each value of a piece is another than in the row before. (Of homes
/// nobody told of: now and then.)
pub fn paces(defs: &[Def], of: &Paces) -> Vec<Pace> {
    let mut pace: Vec<Pace> = Vec::with_capacity(defs.len());
    for d in defs {
        let most = d.inputs().map(|i| pace[i as usize]).max().unwrap_or(Pace::Still);
        pace.push(match d.op {
            P::Pool => of.numbers.get(d.imm as usize).copied().unwrap_or(Pace::Slow),
            P::Home => of.homes.get(d.imm as usize).copied().unwrap_or(Pace::Slow),
            P::Mask => Pace::Slow,
            P::Near | P::Flat | P::Plane | P::Texel => Pace::Fast,
            op if steps(op) => most.min(Pace::Slow),
            _ => most,
        });
    }
    pace
}

/// And what the homes hold: as `moving_homes`.
pub fn paces_of_homes(pieces: &[&Piece], homes: usize, numbers: Vec<Pace>) -> Paces {
    let mut of = Paces { numbers, homes: vec![Pace::Still; homes] };
    loop {
        let mut more = false;
        for piece in pieces {
            let pace = paces(&piece.defs, &of);
            for &(to, v) in &piece.outs {
                let Place::Home(h) = to else { continue };
                if pace[v as usize] > of.homes[h as usize] {
                    of.homes[h as usize] = pace[v as usize];
                    more = true;
                }
            }
        }
        if !more {
            return of;
        }
    }
}

fn find(of: &mut [u32], mut v: u32) -> u32 {
    while of[v as usize] != v {
        of[v as usize] = of[of[v as usize] as usize];
        v = of[v as usize];
    }
    v
}

pub fn plan(piece: &Piece, moving: &[bool]) -> Plan {
    let defs = &piece.defs;
    let n = defs.len();
    // What is read at all.
    let mut used = vec![false; n];
    for &(_, v) in &piece.outs {
        used[v as usize] = true;
    }
    for v in (0..n).rev() {
        if used[v] {
            for i in defs[v].inputs() {
                used[i as usize] = true;
            }
        }
    }
    let moves = moves(defs, moving);
    // A step of something that moves is worked out for every four pixels, and
    // is what a group's sameness is told by.
    let root = |v: usize| steps(defs[v].op) && defs[v].inputs().any(|i| moves[i as usize]);
    let same: Vec<bool> = (0..n).map(|v| used[v] && !moves[v] && !fetched(defs[v].op) && !root(v)).collect();
    // How many steps deep: a group hangs on those of the level before alone.
    let mut level = vec![0u32; n];
    for v in 0..n {
        let deepest = |over: &dyn Fn(usize) -> u32| defs[v].inputs().map(|i| over(i as usize)).max().unwrap_or(0);
        level[v] = if same[v] {
            deepest(&|i| {
                if same[i] || defs[i].op == P::Pool {
                    level[i]
                } else if defs[i].op == P::Home {
                    1
                } else {
                    level[i] + 1
                }
            })
        } else {
            deepest(&|i| level[i])
        };
    }
    // Values that share what they hang on go together.
    let mut of: Vec<u32> = (0..n as u32).collect();
    let mut first_reader = vec![NONE; n];
    for v in 0..n {
        if !same[v] || level[v] == 0 {
            continue;
        }
        for i in defs[v].inputs() {
            let i = i as usize;
            if same[i] {
                if level[i] == level[v] {
                    let (a, b) = (find(&mut of, v as u32), find(&mut of, i as u32));
                    of[a.max(b) as usize] = a.min(b);
                }
                continue;
            }
            if defs[i].op == P::Pool {
                continue;
            }
            // (By level: one root may feed groups of two.)
            if first_reader[i] == NONE || level[first_reader[i] as usize] != level[v] {
                first_reader[i] = v as u32;
            } else {
                let (a, b) = (find(&mut of, v as u32), find(&mut of, first_reader[i]));
                of[a.max(b) as usize] = a.min(b);
            }
        }
    }
    // The groups worth it: more to work out than to compare.
    struct Made {
        members: Vec<V>,
        inputs: Vec<V>,
        weight: usize,
        level: u32,
    }
    let mut group = vec![usize::MAX; n];
    let mut by_root: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    let mut made: Vec<Made> = Vec::new();
    for v in 0..n {
        if !same[v] {
            continue;
        }
        let key = if level[v] == 0 { NONE } else { find(&mut of, v as u32) };
        let g = *by_root.entry(key).or_insert_with(|| {
            made.push(Made { members: Vec::new(), inputs: Vec::new(), weight: 0, level: level[v] });
            made.len() - 1
        });
        group[v] = g;
        made[g].members.push(v as V);
        made[g].weight += weight(defs[v].op);
        for i in defs[v].inputs() {
            // What an earlier group made may have changed too -- but not what
            // is the same all along.
            let from_same_run = same[i as usize] && level[i as usize] == 0;
            if defs[i as usize].op != P::Pool && !from_same_run && group[i as usize] != g && !made[g].inputs.contains(&i) {
                made[g].inputs.push(i);
            }
        }
    }
    let mut read_outside = vec![0usize; made.len()];
    let mut kept = vec![false; n];
    let mut outside = |v: usize, by: usize, kept: &mut Vec<bool>| {
        if group[v] != usize::MAX && group[v] != by && !kept[v] {
            kept[v] = true;
            read_outside[group[v]] += 1;
        }
    };
    for v in 0..n {
        if used[v] {
            for i in defs[v].inputs() {
                outside(i as usize, group[v], &mut kept);
            }
        }
    }
    for &(_, v) in &piece.outs {
        outside(v as usize, usize::MAX, &mut kept);
    }
    let worth: Vec<bool> = made
        .iter()
        .zip(&read_outside)
        .map(|(g, &out)| if g.inputs.is_empty() { g.weight > out + 2 } else { g.weight >= 5 * g.inputs.len() + 8 + out && g.inputs.len() <= 24 })
        .collect();
    for v in 0..n {
        if group[v] != usize::MAX && !worth[group[v]] {
            group[v] = usize::MAX;
            kept[v] = false;
        }
    }
    // The order: before each group what it hangs on, then all the rest as written.
    let mut order: Vec<usize> = (0..made.len()).filter(|&g| worth[g]).collect();
    order.sort_by_key(|&g| (made[g].level, made[g].members[0]));
    let mut items = Vec::with_capacity(n + 8);
    let mut done = vec![false; n];
    let mut groups = Vec::new();
    for g in order {
        let mut need = vec![false; n];
        let mut most = 0;
        for &v in &made[g].members {
            for i in defs[v as usize].inputs() {
                if group[i as usize] != g {
                    need[i as usize] = true;
                    most = most.max(i as usize + 1);
                }
            }
        }
        for v in (0..most).rev() {
            if need[v] && group[v] == usize::MAX && !done[v] {
                for i in defs[v].inputs() {
                    need[i as usize] = true;
                }
            }
        }
        for v in 0..most {
            if need[v] && group[v] == usize::MAX && !done[v] {
                done[v] = true;
                if !fetched(defs[v].op) {
                    items.push(Item::Do(v as V));
                }
            }
        }
        let k = groups.len();
        items.push(Item::Group(k));
        items.extend(made[g].members.iter().map(|&v| Item::Do(v)));
        items.push(Item::Done);
        for &v in &made[g].members {
            done[v as usize] = true;
        }
        groups.push(Group { inputs: std::mem::take(&mut made[g].inputs) });
    }
    for v in 0..n {
        if used[v] && !done[v] && !fetched(defs[v].op) {
            items.push(Item::Do(v as V));
        }
    }
    items.extend(piece.outs.iter().map(|&(h, v)| Item::Out(h, v)));
    Plan { items, groups, kept }
}
