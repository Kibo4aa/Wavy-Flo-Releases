use super::*;
use cover::{ByRows, Cover, Sums, HIGH};
use outline::{corner, round, Stand};

fn context(area: [f64; 4], scale: f64, seconds: f64) -> Context {
    // SAFETY: numbers and pointers, all of which may be nothing.
    let mut c: Context = unsafe { std::mem::zeroed() };
    c.struct_size = std::mem::size_of::<Context>() as u32;
    (c.depth, c.scale, c.seconds) = (32, scale, seconds);
    [c.box_x, c.box_y, c.box_width, c.box_height] = area;
    c
}

/// Every one of the cast in a few of its poses, by the names of its settings.
fn cast() -> Vec<(&'static Effect, String, Vec<f32>)> {
    let mut all = Vec::new();
    let mut add = |which: usize, more: &[(&str, &[f32])]| {
        let e = &EFFECTS.0[which];
        // SAFETY: the pack's own table.
        let parameters = unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) };
        let mut values = Vec::new();
        let mut name = String::new();
        for p in parameters {
            let floats = match p.kind {
                wavy_sdk::WFX_GROUP | wavy_sdk::WFX_GROUP_END => continue,
                wavy_sdk::WFX_COLOR => 4,
                wavy_sdk::WFX_POINT => 2,
                _ => 1,
            };
            // SAFETY: as above.
            let id = unsafe { CStr::from_ptr(p.id) }.to_str().unwrap();
            let own = more.iter().find(|(k, _)| *k == id);
            for k in 0..floats {
                values.push(own.map_or(if floats > 1 { p.initial_color[k] } else { p.initial }, |(_, v)| v[k]));
            }
            if let Some((k, v)) = own {
                name += &format!("{k} {v:?} ");
            }
        }
        assert!(more.iter().all(|(k, _)| name.contains(k)), "no such setting among {more:?}");
        all.push((e, name, values));
    };
    for view in 0..3 {
        add(0, &[("view", &[view as f32]), ("size", &[150.0]), ("beat", &[1.0]), ("halo", &[50.0])]);
        add(0, &[("view", &[view as f32]), ("size", &[190.0]), ("lift", &[48.0]), ("turn", &[20.0]), ("farSoft", &[24.0]), ("far", &[80.0, 10.0])]);
    }
    // As sharp as they are cut, and as strong all over or not.
    add(0, &[("size", &[210.0]), ("beat", &[1.0]), ("nearSoft", &[0.0]), ("farSoft", &[0.0]), ("halo", &[0.0])]);
    add(0, &[("view", &[2.0]), ("size", &[170.0]), ("nearSoft", &[0.0]), ("farSoft", &[0.0]), ("halo", &[0.0]), ("farColor", &[0.1, 0.5, 0.3, 0.4])]);
    add(1, &[("kind", &[1.0]), ("size", &[300.0]), ("nearSoft", &[0.0]), ("farSoft", &[0.0]), ("halo", &[0.0])]);
    for kind in 0..8 {
        add(1, &[("kind", &[kind as f32]), ("size", &[260.0]), ("sway", &[14.0]), ("grown", &[72.0]), ("farSoft", &[18.0])]);
    }
    add(2, &[("length", &[260.0]), ("width", &[70.0]), ("bend", &[24.0]), ("edgeWidth", &[4.0])]);
    for kind in 0..6 {
        add(3, &[("kind", &[kind as f32]), ("size", &[190.0]), ("above", &[25.0]), ("spin", &[33.0])]);
    }
    all
}

/// The picture `size` large an effect draws, the layer's box in it `area`.
fn drawn(e: &Effect, values: &[f32], size: (i32, i32), area: [f64; 4], scale: f64, seconds: f64) -> Vec<f32> {
    let mut picture = vec![0.25f32; (size.0 * size.1 * 4) as usize];
    let c = context(area, scale, seconds);
    // SAFETY: a picture of that size, the effect's own values.
    let said = unsafe { e.process.unwrap()(picture.as_mut_ptr().cast(), size.0, size.1, size.0 * 16, values.as_ptr(), values.len() as i32, &c) };
    assert_eq!(said, 0);
    assert!(picture.iter().all(|v| v.is_finite()));
    picture
}

#[test]
fn a_part_is_drawn_as_the_whole_is() {
    let area = [60.0, 50.0, 400.0, 300.0];
    for (e, name, values) in cast() {
        let whole = drawn(e, &values, (520, 400), area, 1.0, 1.3);
        for [x, y, w, h] in [[150, 110, 130, 90], [0, 0, 90, 400], [230, 60, 60, 300], [100, 300, 380, 40]] {
            let part = drawn(e, &values, (w, h), [area[0] - f64::from(x), area[1] - f64::from(y), area[2], area[3]], 1.0, 1.3);
            for row in 0..h {
                for k in 0..w * 4 {
                    let (a, b) = (whole[((row + y) * 520 * 4 + x * 4 + k) as usize], part[(row * w * 4 + k) as usize]);
                    assert!((a - b).abs() < 1e-3, "{name}: {a} of the whole, {b} of the part at ({}, {})", x + k / 4, row + y);
                }
            }
        }
    }
}

/// What one of them says it covers, all of a picture `size` large: asked for `rows` of it
/// at a time. None where it goes by the picture it is given.
fn told(e: &Effect, values: &[f32], size: (i32, i32), area: [f64; 4], scale: f64, seconds: f64, rows: i32) -> Option<Vec<f32>> {
    let mut c = context(area, scale, seconds);
    (c.raster_width, c.raster_height) = size;
    // SAFETY: the effect's own values.
    let ready = unsafe { e.prepare.unwrap()(values.as_ptr(), values.len() as i32, &c) };
    if ready.is_null() {
        return None;
    }
    let mut amount = vec![0.25f32; (size.0 * size.1) as usize];
    for (k, part) in amount.chunks_mut((size.0 * rows) as usize).enumerate() {
        c.origin_y = k as i32 * rows;
        // SAFETY: so many rows, and what it made ready.
        assert_eq!(unsafe { e.covers.unwrap()(part.as_mut_ptr(), size.0, part.len() as i32 / size.0, size.0 * 4, ready, &c) }, 0);
    }
    // SAFETY: made above, and asked for nothing more.
    unsafe { e.release.unwrap()(ready) };
    Some(amount)
}

/// Its shape alone is the alpha of what it draws, whichever rows are asked for; and where
/// it is laid over the layer, or cuts that, there is none without the layer.
#[test]
fn it_covers_what_it_draws() {
    let (size, area) = ((520, 400), [60.0, 50.0, 400.0, 300.0]);
    let mut tell = 0;
    for (n, (e, name, mut values)) in cast().into_iter().enumerate().filter(|(_, (e, ..))| e.covers.is_some()) {
        tell += 1;
        for (scale, rows) in [(1.0, [400, 32, 7][n % 3]), (0.4, 32), (1.9, 1)] {
            let picture = drawn(e, &values, size, area, scale, 1.3);
            let alone = told(e, &values, size, area, scale, 1.3, rows).expect("it draws by itself");
            let most = picture.iter().skip(3).step_by(4).zip(&alone).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            assert!(most < 1e-3, "{name}: {most} apart, {rows} rows at a time, at {scale}");
            assert!(alone.iter().any(|a| *a > 0.5), "{name}: nothing there");
        }
        let show = values.len() - 1;
        for over in [1.0, 2.0] {
            values[show] = over;
            assert!(told(e, &values, size, area, 1.0, 1.3, 32).is_none(), "{name}, shown {over}");
        }
    }
    assert_eq!(tell, 17);
}

/// All it leaves lies in the box it tells of, close round it; and drawn on a picture no
/// larger than that it is what it is of the whole. Laid over the layer it tells of none.
#[test]
fn it_lies_where_it_says() {
    let ((wide, high), area) = ((520i32, 400i32), [60.0, 50.0, 400.0, 300.0]);
    let where_it_lies = |e: &Effect, values: &[f32], scale: f64, seconds: f64| {
        let mut c = context(area, scale, seconds);
        (c.raster_width, c.raster_height) = (wide, high);
        let mut out = [f64::NAN; 4];
        // SAFETY: the effect's own values, and room for four numbers.
        let how = unsafe { e.lies.unwrap()(values.as_ptr(), values.len() as i32, &c, out.as_mut_ptr()) };
        (how, out)
    };
    for (e, name, mut values) in cast() {
        for (scale, seconds) in [(1.0, 1.3), (0.4, 0.0), (1.9, 2.6)] {
            let (how, b) = where_it_lies(e, &values, scale, seconds);
            assert_eq!(how, LIES_BY_ITSELF, "{name}");
            let whole = drawn(e, &values, (wide, high), area, scale, seconds);
            let [x0, y0] = [b[0].floor().max(0.0) as i32, b[1].floor().max(0.0) as i32];
            let [x1, y1] = [(b[2].ceil() as i32).min(wide), (b[3].ceil() as i32).min(high)];
            let part = drawn(e, &values, (x1 - x0, y1 - y0), [area[0] - f64::from(x0), area[1] - f64::from(y0), area[2], area[3]], scale, seconds);
            let mut seen = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
            for (k, a) in whole.iter().enumerate() {
                let (x, y) = (k as i32 / 4 % wide, k as i32 / 4 / wide);
                let within = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                let b = if within { part[(((y - y0) * (x1 - x0) + x - x0) * 4) as usize + k % 4] } else { 0.0 };
                assert!((a - b).abs() < 1e-3, "{name}: {a}, not {b} at ({x}, {y}), at {scale}");
                if k % 4 == 3 && *a > 0.02 {
                    seen = [seen[0].min(x), seen[1].min(y), seen[2].max(x + 1), seen[3].max(y + 1)];
                }
            }
            // (The softest shade of a halo goes on for longer than it is seen.)
            let loose = [seen[0] - x0, seen[1] - y0, x1 - seen[2], y1 - seen[3]].into_iter().max().unwrap();
            assert!(loose <= 130, "{name}: {loose} pixels of nothing, at {scale}");
        }
        let show = values.len() - 1;
        values[show] = 1.0;
        assert_eq!(where_it_lies(e, &values, 1.0, 1.3).0, LIES_ANYWHERE, "{name}, over the layer");
        // (The shapes that throw soft shadows may cut the layer; the others do not.)
        if e.covers.is_some() {
            values[show] = 2.0;
            assert_eq!(where_it_lies(e, &values, 1.0, 1.3).0, LIES_AS_CUT, "{name}, the layer cut to it");
        }
    }
}

#[test]
fn it_draws_no_further_than_it_says() {
    let (room, wide, high) = (420i32, 120i32, 90i32);
    for (e, name, values) in cast() {
        let c = context([0.0, 0.0, f64::from(wide), f64::from(high)], 1.0, 0.0);
        // SAFETY: the effect's own values.
        let reach = unsafe { e.reach_with_data.unwrap()(values.as_ptr(), values.len() as i32, 1.0, &c) };
        assert!(reach < f64::from(room), "{name}: {reach}");
        let size = (wide + 2 * room, high + 2 * room);
        for seconds in [0.0, 0.37, 1.9] {
            let picture = drawn(e, &values, size, [f64::from(room), f64::from(room), f64::from(wide), f64::from(high)], 1.0, seconds);
            let past = |v: i32, most: i32| f64::from((room - v).max(v + 1 - room - most).max(0));
            for y in 0..size.1 {
                for x in 0..size.0 {
                    if past(x, wide).max(past(y, high)) > reach {
                        let alpha = picture[((y * size.0 + x) * 4 + 3) as usize];
                        assert!(alpha < 0.004, "{name}: {alpha} at ({x}, {y}), further than {reach}");
                    }
                }
            }
        }
    }
}

/// How much of each pixel of `window` a shape covers, found as one would: every edge asked
/// of every row, and each row added up from its left, pixel by pixel.
fn plainly(shape: &Shape, [left, top, right, bottom]: [i32; 4]) -> Vec<f32> {
    let (wide, high) = ((right - left) as usize, (bottom - top) as usize);
    let mut sums = vec![0.0f32; (wide + 2) * high];
    let limit = wide as f32;
    for e in &shape.edges {
        let slope = (e.x1 - e.x0) / (e.y1 - e.y0);
        for (row, cells) in sums.chunks_exact_mut(wide + 2).enumerate() {
            let (y, next) = (e.y0.max((top + row as i32) as f32), e.y1.min((top + row as i32 + 1) as f32));
            if y >= next {
                continue;
            }
            let x = |at: f32| e.x0 + (at - e.y0) * slope - left as f32;
            let (mut a, mut b, mut over) = (x(y).min(x(next)), x(y).max(x(next)), (next - y) * e.way);
            if a >= limit {
                continue;
            }
            if b <= 0.0 {
                cells[0] += over;
                continue;
            }
            if a < 0.0 {
                let past = -a / (b - a);
                cells[0] += over * past;
                over *= 1.0 - past;
                a = 0.0;
            }
            if b > limit {
                over *= (limit - a) / (b - a);
                b = limit;
            }
            let (first, last) = (a as usize, b.ceil() as usize);
            if last <= first + 1 {
                let mean = 0.5 * (a - first as f32 + (b - first as f32));
                cells[first] += over * (1.0 - mean);
                cells[first + 1] += over * mean;
                continue;
            }
            let slope = 1.0 / (b - a);
            let area = |x: f32| 0.5 * ((x - a).max(0.0) * (x - a).max(0.0) - (x - b).max(0.0) * (x - b).max(0.0)) * slope;
            let mut before = 0.0;
            for k in first..=last {
                let so_far = area((k + 1) as f32) - area(k as f32);
                cells[k] += over * (so_far - before);
                before = so_far;
            }
        }
    }
    let mut amount = Vec::with_capacity(wide * high);
    for cells in sums.chunks_exact(wide + 2) {
        let mut sum = 0.0f32;
        amount.extend(cells[..wide].iter().map(|add| {
            sum += add;
            if sum > 0.0008 { sum.min(1.0) } else { 0.0 }
        }));
    }
    amount
}

/// Only the blocks its edges go through are worked out pixel by pixel, a few rows at a
/// time: to the last bit it is what it is without any of that. Shapes far larger than what
/// is looked at, edges that lie all but flat, outlines over one another and past all sides.
#[test]
fn a_cover_worked_out_by_blocks_is_the_same() {
    let c = context([0.0; 4], 1.0, 0.0);
    let mut dice = 20_261_226u64;
    let mut roll = |from: f64, to: f64| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        from + (to - from) * ((dice >> 33) as f64 / f64::from(1u32 << 31))
    };
    for turn in 0..60 {
        let (wide, high) = (roll(1.0, 700.0) as i32, roll(1.0, 90.0) as i32);
        let window = [roll(-300.0, 300.0) as i32, roll(-60.0, 60.0) as i32].map(|v| if turn % 3 == 0 { 0 } else { v });
        let window = [window[0], window[1], window[0] + wide, window[1] + high];
        let mut shape = Shape::default();
        for _ in 0..1 + turn % 7 {
            let (x, y) = (roll(-200.0, 900.0), roll(-40.0, 130.0));
            let (across, down) = (roll(1.0, [30.0, 400.0, 3000.0][turn % 3]), roll(0.2, [4.0, 40.0, 900.0][turn % 3]));
            let points: Vec<[f64; 2]> = (0..3 + turn % 40).map(|_| [x + roll(-across, across), y + roll(-down, down)]).collect();
            shape.add_points(&points);
        }
        let Some(cover) = Cover::of(&shape, window, 3, &c) else { continue };
        let plain = plainly(&shape, [cover.x, cover.y, cover.x + cover.width, cover.y + cover.height]);
        for (k, (a, b)) in cover.amount.as_slice().iter().zip(&plain).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "{a}, not {b}, at ({}, {}) of {wide} x {high}, turn {turn}", k as i32 % cover.width, k as i32 / cover.width);
        }
        for (row, span) in plain.chunks_exact(cover.width as usize).zip(&cover.spans) {
            assert!(row.iter().enumerate().all(|(x, a)| *a == 0.0 || (span[0]..span[1]).contains(&(x as i32))), "something past {span:?}");
        }
    }
}

/// What is asked for a few rows at a time is to the last bit what it is all at once.
#[test]
fn any_rows_of_it_are_the_same() {
    let (size, area) = ((640, 410), [60.0, -30.0, 500.0, 420.0]);
    for (e, name, values) in cast().into_iter().filter(|(e, ..)| e.covers.is_some()) {
        let all = told(e, &values, size, area, 1.0, 1.3, size.1).unwrap();
        for rows in [32, 8, 5, 1] {
            let parts = told(e, &values, size, area, 1.0, 1.3, rows).unwrap();
            // (Blurred, a sum goes along the rows and down them from where it begins.)
            let sharp = name.contains("halo [0.0]");
            let apart = all.iter().zip(&parts).filter(|(a, b)| if sharp { a.to_bits() != b.to_bits() } else { (*a - *b).abs() > 1e-3 }).count();
            assert_eq!(apart, 0, "{name}: {rows} rows at a time");
        }
    }
}

#[test]
fn a_cover_is_as_large_as_what_it_covers() {
    let c = context([0.0; 4], 1.0, 0.0);
    let stand = Stand { x: 50.3, y: 40.6, size: 1.0, turn: 0.0, mirrored: false };
    let mut ball = Shape::default();
    ball.add(&round(0.0, 0.0, 30.0, 30.0), &stand, |u, v| [u, v]);
    let window = [0, 0, 100, 80];
    let covered = |s: &Shape| Cover::of(s, window, 4, &c).unwrap().amount.as_slice().iter().map(|&v| f64::from(v)).sum::<f64>();
    let area = PI * 900.0;
    assert!((covered(&ball) - area).abs() < 3.0, "{} of {area}", covered(&ball));
    // One over the other is one, and one drawn the other way round as well.
    ball.add(&round(0.0, 0.0, 20.0, 20.0).into_iter().rev().map(|n| outline::Node { p: n.p, come: n.leave, leave: n.come }).collect::<Vec<_>>(), &stand, |u, v| [u, v]);
    assert!((covered(&ball) - area).abs() < 3.0);
    // Corners between pixels, exactly.
    let mut square = Shape::default();
    square.add(&[corner(0.0, 0.0), corner(10.5, 0.0), corner(10.5, 8.25), corner(0.0, 8.25)], &stand, |u, v| [u, v]);
    assert!((covered(&square) - 10.5 * 8.25).abs() < 1e-3);
    // Less a hole.
    let mut hole = Shape::default();
    hole.add(&[corner(2.0, 2.0), corner(5.0, 2.0), corner(5.0, 4.0), corner(2.0, 4.0)], &stand, |u, v| [u, v]);
    let mut cut = Cover::of(&square, window, 4, &c).unwrap();
    cut.without(&hole, &c);
    let left: f64 = cut.amount.as_slice().iter().map(|&v| f64::from(v)).sum();
    assert!((left - (10.5 * 8.25 - 6.0)).abs() < 1e-3, "{left}");
    // Blurred, there is as much of it.
    let soft: f64 = Cover::of(&ball, [-200, -200, 300, 300], 60, &c).unwrap().blurred(7.3, &c).amount.as_slice().iter().map(|&v| f64::from(v)).sum();
    assert!((soft - area).abs() < 4.0, "{soft}");
}

/// Its settings a little further on, it is a little different: nothing jumps on the way.
#[test]
fn it_moves_without_a_jump() {
    let at = |e: &Effect, id: &str| {
        // SAFETY: the pack's own table.
        let parameters = unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) };
        let mut at = 0;
        for p in parameters {
            // SAFETY: as above.
            if unsafe { !p.id.is_null() && CStr::from_ptr(p.id).to_str() == Ok(id) } {
                return at;
            }
            at += match p.kind {
                wavy_sdk::WFX_GROUP | wavy_sdk::WFX_GROUP_END => 0,
                wavy_sdk::WFX_COLOR => 4,
                wavy_sdk::WFX_POINT => 2,
                _ => 1,
            };
        }
        panic!("no {id}");
    };
    // Each over the span it is keyed in, in as many steps as a second has frames.
    let ways: [(&str, f32, f32); 9] = [("grown", 0.0, 100.0), ("lift", -5.0, 88.0), ("open", 20.0, 120.0), ("blink", 0.0, 100.0), ("headTurn", 0.0, 60.0), ("tilt", -20.0, 20.0), ("lightFrom", 0.0, 120.0), ("above", 0.0, 90.0), ("bend", -40.0, 40.0)];
    for (e, name, values) in cast() {
        // SAFETY: as above.
        let has = |id: &str| unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) }.iter().any(|p| unsafe { !p.id.is_null() && CStr::from_ptr(p.id).to_str() == Ok(id) });
        for (id, from, to) in ways {
            if !has(id) {
                continue;
            }
            let slot = at(e, id);
            let mut last: Option<Vec<f32>> = None;
            let mut steps = Vec::new();
            for k in 0..=60 {
                let mut v = values.clone();
                v[slot] = from + (to - from) * k as f32 / 60.0;
                let now = drawn(e, &v, (240, 200), [20.0, 20.0, 200.0, 160.0], 0.5, 0.4);
                if let Some(last) = &last {
                    steps.push(now.iter().zip(last).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>());
                }
                last = Some(now);
            }
            let most = steps.iter().copied().fold(0.0, f64::max);
            let mean = steps.iter().sum::<f64>() / steps.len() as f64;
            assert!(most < 11.0 * mean + 60.0, "{name}: {id} jumps by {most}, {mean} at a time");
        }
    }
}

/// Where a line meets a solid is where one who walks along it in tiny steps first finds
/// himself inside; and one who never does is told so.
#[test]
fn lines_meet_solids_where_they_come_in() {
    let inside = |kind: i32, wide: f64, p: [f64; 3]| {
        let round = p[0].hypot(p[2]);
        match kind {
            0 => (round / (0.757 * wide)).powi(2) * (1.0 + 0.24 * p[1]) + p[1] * p[1] < 1.0 && p[1].abs() < 1.5,
            1 => (round / wide).hypot(p[1]) < 1.0,
            2 => p[1] > -1.0 && p[1] < 1.0 && round < 0.375 * wide * (1.0 - p[1]),
            3 => p[1].abs() < 1.0 && round < 0.72 * wide,
            4 => p[0].abs() < wide && p[1].abs() < 1.0 && p[2].abs() < wide,
            _ => (round - 0.70 * wide).hypot(p[1]) < 0.30 * wide,
        }
    };
    let mut seed = 77u64;
    let mut dice = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    for kind in 0..6 {
        let (mut met, mut missed) = (0, 0);
        for n in 0..2500 {
            let wide: f64 = [1.0, 0.6, 1.7][n % 3];
            // From a disc in front of it, straight on, from any height round to right above.
            let (above, turn) = ((dice() * 90.0).to_radians(), dice() * 2.0 * PI);
            let (x, y) = (dice() * 3.0 - 1.5, dice() * 3.0 - 1.5);
            let (sa, ca, st, ct) = (above.sin(), above.cos(), turn.sin(), turn.cos());
            let to = |p: [f64; 3]| {
                let (u, v, w) = (p[0], p[1] * ca + p[2] * sa, -p[1] * sa + p[2] * ca);
                [u * ct + w * st, v, -u * st + w * ct]
            };
            let (o, d) = (to([x * wide.max(1.0), y * wide.max(1.0), 4.0]), to([0.0, 0.0, -1.0]));
            let at = |t: f64| [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
            let step = 0.002;
            let walked = (0..4000).map(|k| f64::from(k) * step);
            let first = walked.clone().find(|&t| inside(kind, wide, at(t)));
            let long = walked.filter(|&t| inside(kind, wide, at(t))).count() as f64 * step;
            let told = solid::meets(kind, wide as f32, o.map(|v| v as f32), d.map(|v| v as f32));
            match (first, told) {
                (Some(t), Some((f, n))) => {
                    met += 1;
                    assert!((t - f64::from(f)).abs() < 0.0035 || long < 0.06, "{kind}, {wide}: {f} where it is {t}");
                    let toward: f64 = (0..3).map(|k| f64::from(n[k]) * d[k]).sum();
                    assert!(toward < 1e-4, "{kind}: a side that faces away");
                }
                (None, None) => missed += 1,
                // (One that only just touches it may go either way.)
                (Some(_), None) => assert!(long < 0.06, "{kind}, {wide}: missed what is {long} thick there"),
                (None, Some((f, _))) => {
                    let near = [[0.02, 0.0, 0.0], [-0.02, 0.0, 0.0], [0.0, 0.02, 0.0], [0.0, -0.02, 0.0], [0.0, 0.0, 0.02], [0.0, 0.0, -0.02]];
                    let p = at(f64::from(f));
                    assert!(near.iter().any(|m| inside(kind, wide, [p[0] + m[0], p[1] + m[1], p[2] + m[2]])), "{kind}, {wide}: met where there is nothing, at {p:?}");
                }
            }
        }
        assert!(met > 300 && missed > 300, "{kind}: {met} met, {missed} missed");
    }
}

/// How long each takes at the size of a frame, on one worker: `--ignored speed --nocapture`.
#[test]
#[ignore]
fn speed() {
    let mut last = String::new();
    for (e, name, values) in cast() {
        let kind = name.split(' ').take(2).collect::<Vec<_>>().join(" ");
        if kind == last {
            continue;
        }
        last = kind;
        // SAFETY: the pack's own strings.
        let id = unsafe { CStr::from_ptr(e.id) }.to_str().unwrap();
        // Four times as large as in the other tests: a frame's height.
        let size = (1500, 1200);
        let mut best = f64::MAX;
        for _ in 0..5 {
            let began = std::time::Instant::now();
            drawn(e, &values, size, [100.0, 0.0, 1300.0, 1200.0], 4.0, 0.7);
            best = best.min(began.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{id:8} {best:7.1} ms  {name}");
    }
}

/// Where a shadow's time goes, on one worker.
#[test]
#[ignore]
fn stages() {
    let (_, _, values) = cast().swap_remove(4);
    let area = Rect { x: 100.0, y: 0.0, w: 1300.0, h: 1200.0 };
    let c = context([area.x, area.y, area.w, area.h], 4.0, 0.7);
    let time = |what: &str, f: &mut dyn FnMut()| {
        let best = (0..7).map(|_| { let began = std::time::Instant::now(); f(); began.elapsed().as_secs_f64() * 1000.0 }).fold(f64::MAX, f64::min);
        println!("{best:7.2} ms  {what}");
    };
    time("the outlines", &mut || drop(bird::drawn(&values, &area, 4.0, 0.7, 0.7)));
    let (shape, _) = bird::drawn(&values, &area, 4.0, 0.7, 0.7);
    println!("{} edges, bounds {:?}", shape.edges.len(), shape.bounds);
    let window = [-260, -260, 1760, 1460];
    time("the cover", &mut || drop(Cover::of(&shape, window, 250, &c)));
    let cover = Cover::of(&shape, window, 250, &c).unwrap();
    println!("{} x {}", cover.width, cover.height);
    for sigma in [0.7, 2.0, 12.0, 80.0] {
        time(&format!("a blur of {sigma}"), &mut || drop(cover.blurred(sigma, &c)));
    }
}
/// How long a large silhouette takes, and each part of the work: of a bird that beats, another
/// shape every time, so that nothing about it can be guessed from the last one.
#[test]
#[ignore = "run by hand"]
fn the_time_of_a_large_silhouette() {
    let (e, _, mut values) = cast().into_iter().find(|(_, name, _)| name.contains("nearSoft [0.0]")).unwrap();
    // SAFETY: the pack's own table.
    let parameters = unsafe { std::slice::from_raw_parts(e.parameters, e.parameter_count as usize) };
    let mut at = 0;
    for p in parameters {
        let floats = match p.kind {
            // (These have no value, and the last no name either.)
            wavy_sdk::WFX_GROUP | wavy_sdk::WFX_GROUP_END => continue,
            wavy_sdk::WFX_COLOR => 4,
            wavy_sdk::WFX_POINT => 2,
            _ => 1,
        };
        // SAFETY: as above.
        if unsafe { CStr::from_ptr(p.id) }.to_str().unwrap() == "size" {
            values[at] = 1100.0;
        }
        at += floats;
    }
    let (wide, high) = (1508usize, 917i32);
    let area = Rect { x: 0.0, y: 0.0, w: wide as f64, h: f64::from(high) };
    let shapes: Vec<Shape> = (0..40).map(|k| bird::drawn(&values, &area, 1.0, 1.3 + f64::from(k) * 0.013, 1.3).0).collect();
    let time = |what: &str, f: &mut dyn FnMut(&Shape)| {
        shapes.iter().for_each(&mut *f);
        let began = std::time::Instant::now();
        shapes.iter().for_each(&mut *f);
        println!("{what}: {:.3} ms", began.elapsed().as_secs_f64() * 1e3 / shapes.len() as f64);
    };
    let lots = (high + HIGH as i32 - 1) / HIGH as i32;
    let (mut sums, mut lot) = (Sums::new(wide), vec![0.0f32; wide * HIGH]);
    println!("{} edges", shapes[0].edges.len());
    time("by rows", &mut |s| drop(ByRows::of(s, 0, high)));
    time("by rows, added up and told", &mut |s| {
        let edges = ByRows::of(s, 0, high);
        for k in 0..lots {
            sums.add(edges.lot(k), 0, (k * HIGH as i32, HIGH));
            sums.told(HIGH, &mut lot, wide);
        }
    });
}
