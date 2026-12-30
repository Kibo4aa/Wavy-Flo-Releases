//! Layer Strukturs put in order (engine.cpp's tidyStructures): a member
//! whose structure is gone, is no structure, sits in another Main or holds it
//! is let go of; every structure's members follow it, in their own order; and
//! each structure's span fits what it holds.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::model::Scene;
use super::text::Wtf8;

/// Whether anything changed; `new_index_of`, when given, says where each
/// old place went (filled only when the order changed).
pub fn tidy_structures_with(s: &mut Scene, mut new_index_of: Option<&mut Vec<i32>>) -> bool {
    if let Some(v) = new_index_of.as_deref_mut() {
        v.clear();
    }
    let count = s.layers.len();
    if !s.layers.iter().any(|l| l.is_structure() || !l.structure_id.is_empty()) {
        return false;
    }
    let mut changed = false;
    // QHash::insert: the last of a repeated id wins. `value` of an id not
    // there is 0, as QHash::value gives.
    let mut structure_at: HashMap<Wtf8, usize> = HashMap::new();
    for (i, l) in s.layers.iter().enumerate() {
        if l.is_structure() && !l.id.is_empty() {
            structure_at.insert(l.id.clone(), i);
        }
    }
    let value = |map: &HashMap<Wtf8, usize>, id: &Wtf8| map.get(id).copied().unwrap_or(0);
    // Memberships that cannot stand.
    for i in 0..count {
        let l = &s.layers[i];
        if l.structure_id.is_empty() {
            continue;
        }
        let stands = match structure_at.get(&l.structure_id) {
            Some(&owner) => owner != i && s.layers[owner].group_id == l.group_id,
            None => false,
        };
        if !stands {
            Arc::make_mut(&mut s.layers[i]).structure_id = Wtf8::new();
            changed = true;
        }
    }
    // A structure inside itself, however far down, comes out at the top.
    for i in 0..count {
        if !s.layers[i].is_structure() {
            continue;
        }
        let mut seen: HashSet<Wtf8> = HashSet::new();
        seen.insert(s.layers[i].id.clone());
        let mut up = s.layers[i].structure_id.clone();
        while !up.is_empty() {
            if seen.contains(&up) {
                Arc::make_mut(&mut s.layers[i]).structure_id = Wtf8::new();
                changed = true;
                break;
            }
            seen.insert(up.clone());
            up = s.layers[value(&structure_at, &up)].structure_id.clone();
        }
    }
    // Each structure's members straight after it, depth first; everything
    // else keeps its order.
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut roots = Vec::new();
    for (i, l) in s.layers.iter().enumerate() {
        if l.structure_id.is_empty() {
            roots.push(i);
        } else {
            members[value(&structure_at, &l.structure_id)].push(i);
        }
    }
    let mut order = Vec::with_capacity(count);
    // Depth first, as the C++'s recursive visit: a stack of (layer, next
    // member to visit).
    for &root in &roots {
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        order.push(root);
        while let Some(top) = stack.last_mut() {
            let (at, next) = *top;
            if next < members[at].len() {
                top.1 += 1;
                let member = members[at][next];
                order.push(member);
                stack.push((member, 0));
            } else {
                stack.pop();
            }
        }
    }
    let moved = order.iter().enumerate().any(|(i, &o)| o != i);
    if moved {
        // The layers themselves move; none is written.
        let old = std::mem::take(&mut s.layers);
        s.layers = order.iter().map(|&o| old[o].clone()).collect();
        let mut placed_at = vec![-1i32; count];
        for (at, &o) in order.iter().enumerate() {
            placed_at[o] = at as i32;
        }
        for v in structure_at.values_mut() {
            *v = placed_at[*v] as usize;
        }
        if s.selected >= 0 && (s.selected as usize) < count {
            s.selected = placed_at[s.selected as usize];
        }
        if let Some(v) = new_index_of {
            *v = placed_at;
        }
        changed = true;
    }
    // Spans, innermost first: walking the list backwards meets a structure
    // after everything inside it.
    for i in (0..count).rev() {
        if !s.layers[i].is_structure() {
            continue;
        }
        let id = s.layers[i].id.clone();
        let mut first = f64::MAX;
        let mut last = f64::MIN;
        let mut j = i + 1;
        while j < count && !s.layers[j].structure_id.is_empty() {
            let member = &s.layers[j];
            if member.structure_id != id {
                // Deeper down, or past the end of this one.
                let mut inside = false;
                let mut up = member.structure_id.clone();
                while !up.is_empty() {
                    if up == id {
                        inside = true;
                        break;
                    }
                    up = s.layers[value(&structure_at, &up)].structure_id.clone();
                }
                if !inside {
                    break;
                }
            }
            // std::min / std::max: `b < a ? b : a`, `a < b ? b : a`.
            if member.start < first {
                first = member.start;
            }
            let end = member.start + member.duration;
            if last < end {
                last = end;
            }
            j += 1;
        }
        if first > last {
            continue; // nothing inside: it keeps the span it has
        }
        let structure = &s.layers[i];
        if structure.start != first || structure.duration != last - first {
            let spanned = Arc::make_mut(&mut s.layers[i]);
            spanned.start = first;
            spanned.duration = last - first;
            changed = true;
        }
    }
    changed
}

pub fn tidy_structures(s: &mut Scene) -> bool {
    tidy_structures_with(s, None)
}
