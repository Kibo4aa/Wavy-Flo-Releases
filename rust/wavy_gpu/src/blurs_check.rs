//! A blur drawn in whichever way is quickest (chain.rs's `Drawn`), held against what its
//! boxes come to in double precision. (What a card draws is skipped where there is none.)

use crate::chain::{drawn_as, three_boxes, Drawn};
use crate::{card, Laid, Picture, Soft, Step, Work};

/// Hard edges, clear pixels, some half there, and dust: premultiplied, in 8 bits.
fn picture(w: usize, h: usize) -> Vec<u8> {
    let mut dice = 12345u32;
    let mut pixel = |k: usize| {
        let (x, y) = (k % w, k / w);
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let of = |n: u32| (dice >> n) & 255;
        if (x / 23 + y / 17) % 3 == 0 {
            return [0; 4];
        }
        let a = if y % 50 < 30 { 255 } else { of(16) };
        [of(0) * a / 255, (77 + of(8) * 178 / 255) * a / 255, (x % 40) as u32 * a / 40, a].map(|v| v as u8)
    };
    (0..w * h).flat_map(&mut pixel).collect()
}

/// Three boxes, each over what the one before it made, the picture ending in nothing.
fn blurred(of: &[u8], (w, h): (usize, usize), half: i32, across: bool, down: bool) -> Vec<f64> {
    let mut made: Vec<f64> = of.iter().map(|b| f64::from(*b)).collect();
    for (many, lines, step, line, _) in [(w, h, 4, w * 4, across), (h, w, w * 4, 4, down)].into_iter().filter(|way| way.4) {
        for at in (0..lines).flat_map(|l| (0..4).map(move |c| l * line + c)) {
            let mut row: Vec<f64> = (0..many).map(|k| made[at + k * step]).collect();
            for _ in 0..3 {
                let of = |k: i32| ((k - half).max(0)..=(k + half).min(many as i32 - 1)).map(|m| row[m as usize]).sum::<f64>() / f64::from(2 * half + 1);
                row = (0..many as i32).map(of).collect();
            }
            row.iter().enumerate().for_each(|(k, v)| made[at + k * step] = *v);
        }
    }
    made
}

/// In half floats and in whole ones, both ways and one: no farther from the right one of
/// 256 than what it is rounded from, or by next to nothing.
#[test]
fn it_is_what_its_boxes_come_to() {
    let Some(card) = card() else { return };
    let size = (420usize, 260usize);
    let given = picture(size.0, size.1);
    let pixels = (size.0 * size.1) as i64;
    let mut seen = [false; 3];
    for half in [2, 7, 8, 10, 13, 17, 18, 22, 24, 31, 60] {
        for (across, down) in [(true, true), (true, false), (false, true)] {
            let right = blurred(&given, size, half, across, down);
            for halves in [true, false] {
                let soft = Soft { half, smaller: 1, across, down, laid: Laid::Instead };
                let step = Step { work: Work::Soft(soft), through: 1.0, expected: None, halves, exact: !halves, seen: None };
                let Ok((Picture::Bytes(made), _)) = card.chain(Picture::Bytes(given.clone()), size.0 as i32, size.1 as i32, &[step], true) else { panic!("not drawn") };
                let way = drawn_as(half, size.0 as i32, pixels);
                let (mut off, mut far) = (0, 0f64);
                for (made, right) in made.iter().zip(&right) {
                    let made = f64::from(*made);
                    off += usize::from(made != (right + 0.5).floor());
                    far = far.max((made - right).abs() - 0.5);
                }
                let share = off as f64 / made.len() as f64;
                println!("{half} {} {}: {way:?}, {:.3} % rounded elsewhere, by {far:.4} at the most", if across && down { "both ways" } else if across { "across" } else { "down" }, if halves { "in halves" } else { "in floats" }, share * 100.0);
                assert!(if halves { share < 0.015 && far < 0.12 } else { share < 0.002 && far < 0.01 }, "{half}, across {across}, down {down}, halves {halves}: {share}, {far}");
                seen[match way { Drawn::AtOnce => 0, Drawn::Apart(_) => 1, Drawn::Boxes(_) => 2 }] = true;
            }
        }
    }
    assert_eq!(seen, [true; 3], "every way is one of them");
}

/// Narrow boxes, and what they make so far apart, reach a pixel from another in as many
/// ways as the wide ones do.
#[test]
fn boxes_side_by_side_are_a_wide_one() {
    let all = |half: i32| {
        let ways = three_boxes(half);
        ways.iter().rev().chain(&ways[1..]).map(|w| f64::from(*w)).collect::<Vec<f64>>()
    };
    for half in 1..=40 {
        let wide = 2 * half + 1;
        for apart in (3..=wide / 3).step_by(2).filter(|apart| wide % apart == 0) {
            let (narrow, beside, whole) = (all((apart - 1) / 2), all((wide / apart - 1) / 2), all(half));
            let mut made = vec![0f64; whole.len()];
            for (k, many) in beside.iter().enumerate() {
                narrow.iter().enumerate().for_each(|(n, w)| made[k * apart as usize + n] += many * w);
            }
            assert_eq!(made, whole, "{wide} as {apart} times {}", wide / apart);
        }
    }
}

#[test]
fn few_pixels_are_read_at_once_and_many_in_more_rounds() {
    let way = |half: i32| drawn_as(half, 2400, 2400 * 2200);
    assert_eq!((way(2), way(8)), (Drawn::AtOnce, Drawn::AtOnce));
    // 35 is 5 times 7, and 45 is 9 times 5; nothing makes 37.
    assert!(matches!(way(17), Drawn::Apart(5 | 7)) && matches!(way(22), Drawn::Apart(5 | 9)), "{:?}, {:?}", way(17), way(22));
    assert!(matches!(way(18), Drawn::Boxes(2..)) && matches!(way(60), Drawn::Boxes(2..)));
    // Hardly longer than what is read from: no more than the boxes themselves can be told.
    assert!(matches!(drawn_as(17, 16, 16 * 2000), Drawn::Boxes(_)));
}
