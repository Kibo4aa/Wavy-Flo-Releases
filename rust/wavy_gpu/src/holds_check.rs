//! A picture drawn only where it holds something held against the same drawn whole: bit
//! for bit the same, whatever it is laid through, and little of its box gone over.
//! (Skipped where there is no card.)

use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::down::Packs;
use crate::stage::Stage;
use crate::still::Pictures;
use crate::worked::Worked;
use crate::*;

struct Bench {
    gl: Gl,
    _beside: Option<context::Spare>,
    held: Pictures,
    packs: Packs,
    stage: Stage,
}

impl Bench {
    fn new() -> Option<Bench> {
        let (gl, _beside) = unsafe { context::make() }.ok()?;
        let (held, stage) = unsafe { (Pictures::new(&gl), Stage::new(&gl).expect("a stage")) };
        Some(Bench { gl, _beside, held, packs: Packs::default(), stage })
    }

    /// The acts drawn, every picture whole or not; and the milliseconds it took.
    fn drawn(&mut self, acts: &[Act], (w, h): (u32, u32), whole: bool) -> (Pixmap, f64) {
        self.held.whole = whole;
        let work = Worked::of(acts, w, h, unsafe { Able::of(&self.gl) });
        let began = std::time::Instant::now();
        unsafe {
            let (pack, _) = self.stage.begin(&self.gl, &mut self.held, &mut self.packs, &work, w as i32, h as i32, None).expect("drawn");
            self.gl.finish();
            let took = began.elapsed().as_secs_f64() * 1000.0;
            let mut out = Pixmap::new(w, h).unwrap();
            self.packs.take(&self.gl, pack.expect("brought down"), out.data_mut()).unwrap();
            assert_eq!(self.gl.get_error(), glow::NO_ERROR);
            (out, took)
        }
    }

    /// The picture's pixels on the card changed for others, all of them, with nobody told.
    fn paint_over(&mut self, still: &Arc<Still>, pixel: [u8; 4]) {
        let (w, h) = (still.width() as i32, still.height() as i32);
        unsafe {
            let texture = self.held.keep(&self.gl, still, &mut 0).unwrap();
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&pixel.repeat((w * h) as usize))));
        }
    }
}

/// `at` painted by what is said of every pixel: how much of it is there.
fn painted(w: u32, h: u32, there: impl Fn(f32, f32) -> f32) -> Arc<Still> {
    let mut p = Pixmap::new(w, h).unwrap();
    for (k, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (k as u32 % w, k as u32 / w);
        let a = (there(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0) * 255.0) as u32;
        c.copy_from_slice(&[(a * (x % 97) / 97) as u8, (a * (y % 61) / 61) as u8, (a * ((x + y) % 31) / 31) as u8, a as u8]);
    }
    Arc::new(Still::from(p))
}

fn ring(side: u32, thin: f32) -> Arc<Still> {
    let middle = side as f32 / 2.0;
    painted(side, side, move |x, y| thin - ((x - middle).hypot(y - middle) - middle * 0.94).abs())
}

/// Ways a picture so large may lie on a frame: what takes a pixel of it to the picture's.
fn ways(w: f32, h: f32) -> Vec<([f32; 9], Read)> {
    let mut all = vec![
        ([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], Read::Nearest),
        ([1.0, 0.0, 37.0, 0.0, 1.0, -21.0, 0.0, 0.0, 1.0], Read::Nearest),
        ([w / 700.0, 0.0, 0.0, 0.0, h / 500.0, 0.0, 0.0, 0.0, 1.0], Read::Held),
        // Turned, much larger, and much smaller.
        ([0.8, 0.6, -90.0, -0.6, 0.8, h * 0.55, 0.0, 0.0, 1.0], Read::Held),
        ([0.11, 0.013, w * 0.021, -0.013, 0.11, h * 0.41, 0.0, 0.0, 1.0], Read::Held),
        ([9.3, 0.0, -900.0, 0.4, 8.7, -1400.0, 0.0, 0.0, 1.0], Read::Faded),
        ([-1.1, 0.0, w * 1.02, 0.0, 1.3, -31.7, 0.0, 0.0, 1.0], Read::Faded),
    ];
    // Leaning away: a little, till its horizon is seen, and till most lies behind the eye.
    for (across, down) in [(0.0004, 0.0003), (0.0, -0.0019), (-0.0021, 0.0011), (0.0, -0.0101)] {
        all.push(([0.9, 0.04, 10.0, -0.02, 0.7, 60.0, across, down, 1.0].map(|v: f32| v), Read::Faded));
    }
    all
}

fn thing(picture: &Arc<Still>, (back, read): ([f32; 9], Read), covers: [u32; 4]) -> Thing {
    Thing { what: What::Picture { picture: picture.clone(), back, read }, covers, opacity: 0.83, fog: None, lit: None }
}

/// Every picture, laid in every way, by itself, dressed, at several moments, blended, cut.
#[test]
fn drawn_where_it_holds_something_it_is_what_it_is_drawn_whole() {
    let Some(mut bench) = Bench::new() else { return };
    let size = (700u32, 500u32);
    let pictures = [
        ("a ring", ring(620, 2.5)),
        ("next to nothing", painted(300, 900, |x, y| if (x as u32, y as u32) == (299, 0) || (x as u32, y as u32) == (150, 899) { 0.004 } else { 0.0 })),
        ("lines at its edges", painted(1300, 260, |x, y| if x < 1.0 || y > 259.0 { 1.0 } else { 0.0 })),
        ("nothing", painted(200, 200, |_, _| 0.0)),
        ("a full one", painted(256, 256, |x, _| 0.4 + x / 900.0)),
        ("more blocks than there is room for", painted(4400, 400, |x, y| 3.0 - (y - 200.0 - (x * 0.01).sin() * 150.0).abs())),
        // Light alone: colours with nothing there.
        ("light", {
            let mut p = Pixmap::new(400, 300).unwrap();
            p.data_mut()[(77 * 400 + 303) * 4 + 1] = 90;
            Arc::new(Still::from(p))
        }),
    ];
    let matte = painted(700, 500, |x, y| (x - 350.0).hypot(y - 250.0) / 300.0);
    let whole = [0, 0, size.0, size.1];
    let plain = |t: Thing| Act { samples: 1, moments: vec![vec![t]], blend: Blend::Over, cut: None };
    let (mut held, mut shown) = (0, 0);
    for (name, picture) in &pictures {
        for (n, way) in ways(picture.width() as f32, picture.height() as f32).into_iter().enumerate() {
            let fog = Fog { ahead: [0.1, 0.2, 300.0], under: [0.0, 0.0, 1.0], start: 200.0, end: 600.0, amount: 0.7, colour: [0.4, 0.5, 0.6] };
            let moved = |k: usize| {
                let mut way = way;
                (way.0[2], way.0[5]) = (way.0[2] + k as f32 * 7.3, way.0[5] - k as f32 * 3.1);
                way
            };
            let part = [33, 47, 611, 419];
            let acts = vec![
                plain(thing(picture, way, whole)),
                Act { samples: 7, moments: (0..7).map(|k| vec![thing(&matte, ways(700.0, 500.0)[0], whole), thing(picture, moved(k), whole)]).collect(), blend: Blend::Over, cut: None },
                Act { samples: 5, moments: (0..5).map(|k| vec![thing(picture, moved(k), part)]).collect(), blend: Blend::Screen, cut: None },
                plain(Thing { fog: Some(fog), ..thing(picture, way, part) }),
                Act { blend: Blend::Multiply, ..plain(thing(picture, moved(3), whole)) },
                Act { blend: Blend::Overlay, ..plain(thing(picture, moved(2), whole)) },
                Act { blend: Blend::Atop, cut: Some(Cut { by: vec![vec![thing(&matte, ways(700.0, 500.0)[0], whole)]], samples: 1, inverted: n % 2 == 1 }), ..plain(thing(picture, way, whole)) },
                Act { blend: Blend::KeepIn, ..plain(thing(&matte, ways(700.0, 500.0)[0], whole)) },
            ];
            let (expected, _) = bench.drawn(&acts, size, true);
            let (made, _) = bench.drawn(&acts, size, false);
            let off = made.data().chunks_exact(4).zip(expected.data().chunks_exact(4)).filter(|(a, b)| a != b).count();
            assert_eq!(off, 0, "{name}, laid in way {n}");
            held += 1;
            shown += usize::from(bench.drawn(&acts[..1], size, false).0.data().iter().any(|v| *v != 0));
        }
    }
    assert!(shown * 3 > held, "{shown} of {held} show anything");
}

/// Its pixels all painted white behind the back of whoever took the notes, what is drawn of
/// a ring is a band along it: all it holds, and little besides.
#[test]
fn little_more_is_drawn_than_what_shows() {
    let Some(mut bench) = Bench::new() else { return };
    let size = (1920u32, 1080u32);
    let ring = ring(1400, 3.0);
    let ways = [
        ("as it is", [1.0, 0.0, 0.0, 0.0, 1.0, 100.0, 0.0, 0.0, 1.0], Read::Nearest, 0.16),
        ("larger", [0.7, 0.0, 28.0, 0.0, 0.7, 322.0, 0.0, 0.0, 1.0], Read::Held, 0.16),
        ("leaning", [0.9, 0.0, -160.0, 0.0, 1.2, 100.0, 0.0, -0.0004, 1.0], Read::Faded, 0.2),
    ];
    for (name, back, read, most) in ways {
        let act = vec![Act { samples: 3, moments: (0..3).map(|_| vec![Thing { opacity: 1.0, ..thing(&ring, (back, read), [0, 0, size.0, size.1]) }]).collect(), blend: Blend::Over, cut: None }];
        let (holds, _) = bench.drawn(&act, size, false);
        bench.paint_over(&ring, [255; 4]);
        let (gone_over, _) = bench.drawn(&act, size, false);
        let (all, _) = bench.drawn(&act, size, true);
        let count = |p: &Pixmap| p.data().chunks_exact(4).filter(|c| c[3] != 0).count();
        let missed = holds.data().chunks_exact(4).zip(gone_over.data().chunks_exact(4)).filter(|(a, b)| a[3] != 0 && b[3] == 0).count();
        let part = count(&gone_over) as f64 / count(&all) as f64;
        println!("{name}: {} pixels hold something, {} of {} are gone over ({:.1} %)", count(&holds), count(&gone_over), count(&all), part * 100.0);
        assert_eq!(missed, 0, "{name}");
        assert!(count(&holds) > 1000 && part < most, "{name}: {part}");
        // (Its own again.)
        let own = ring.pixels().data().to_vec();
        unsafe {
            let texture = bench.held.keep(&bench.gl, &ring, &mut 0).unwrap();
            bench.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            bench.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 1400, 1400, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&own)));
        }
    }
}

/// cargo test --release -p wavy_gpu the_time_a_ring_takes -- --ignored --nocapture
#[test]
#[ignore = "measures the speed"]
fn the_time_a_ring_takes() {
    let Some(mut bench) = Bench::new() else { return };
    let size = (1920u32, 1080u32);
    let floor = painted(1920, 1080, |_, _| 1.0);
    let rings: Vec<Arc<Still>> = (0..7).map(|k| ring(1700 - k * 90, 3.0)).collect();
    let floors = |k: usize| thing(&floor, ([1.0, 0.0, k as f32 * 0.3, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], Read::Faded), [0, 0, size.0, size.1]);
    let laid = |k: usize, ring: &Arc<Still>| thing(ring, ([0.9, 0.0, -80.0 - k as f32, 0.0, 1.2, 30.0, 0.0, -0.0003, 1.0], Read::Faded), [0, 0, size.0, size.1]);
    let act = |rings: &[Arc<Still>]| vec![Act { samples: 9, moments: (0..9).map(|k| std::iter::once(floors(k)).chain(rings.iter().map(|r| laid(k, r))).collect()).collect(), blend: Blend::Over, cut: None }];
    for (name, acts) in [("the floor alone", act(&[])), ("with one ring", act(&rings[..1])), ("with seven rings", act(&rings))] {
        for whole in [true, false] {
            let mut took: Vec<f64> = (0..30).map(|_| bench.drawn(&acts, size, whole).1).collect();
            took.sort_by(f64::total_cmp);
            println!("{name}, {}: {:.2} ms", if whole { "whole" } else { "where they hold something" }, took[took.len() / 2]);
        }
        let mut took: Vec<f64> = (0..60)
            .map(|_| {
                bench.held.forget_notes(&bench.gl);
                bench.drawn(&acts, size, false).1
            })
            .collect();
        took.sort_by(f64::total_cmp);
        println!("{name}, looked for each time: {:.2} ms", took[took.len() / 2]);
    }
}

/// A picture `across` pixels a side as a frame of this size has it at place `k`, `wide` there.
fn copy(picture: &Arc<Still>, k: usize, wide: u32, (w, h): (u32, u32)) -> Thing {
    let (x, y, times) = ((k * 37) as u32 % w.saturating_sub(wide).max(1), (k * 59) as u32 % h.saturating_sub(wide).max(1), picture.width() as f32 / wide as f32);
    thing(picture, ([times, 0.0, -times * x as f32, 0.0, times, -times * y as f32, 0.0, 0.0, 1.0], Read::Held), [x, y, (x + wide).min(w), (y + wide).min(h)])
}

/// One picture laid many times over, large and small in any order: as each drawn whole, and
/// little is gone over for nothing though many are drawn together.
#[test]
fn small_ones_are_not_cut_into_as_many_cells_as_the_large_ones_beside_them() {
    let Some(mut bench) = Bench::new() else { return };
    let size = (900u32, 600u32);
    let picture = ring(500, 3.0);
    let wide: [(&str, fn(usize) -> u32); 5] = [
        ("all small", |_| 24),
        ("one large among them", |k| if k == 7 { 600 } else { 24 }),
        ("larger and larger", |k| 8 + k as u32),
        ("now and then a large one", |k| if k % 50 == 0 { 580 } else { 30 }),
        ("of any size", |k| 16 + (k * 7919 % 400) as u32),
    ];
    for (name, wide) in wide {
        let moment = |m: usize| (0..600).map(|k| copy(&picture, k + m, wide(k), size)).collect::<Vec<_>>();
        for acts in [
            vec![Act { samples: 1, moments: vec![moment(0)], blend: Blend::Over, cut: None }],
            vec![Act { samples: 3, moments: (0..3).map(moment).collect(), blend: Blend::Over, cut: None }],
        ] {
            let work = Worked::of(&acts, size.0, size.1, unsafe { Able::of(&bench.gl) });
            let own = |draw: &crate::worked::Draw| draw.spots.len() as u64 * u64::from(draw.cells) - draw.idle;
            let (needed, idle, draws) = work.draws.iter().filter(|d| d.picture == Some(0)).fold((0, 0, 0), |(n, i, d), draw| (n + own(draw), i + draw.idle, d + 1));
            println!("{name}: {needed} cells and {idle} for nothing in {draws} draws");
            assert!(idle <= draws * 2048 && draws <= 2 + needed / 512, "{name}");
            let expected = bench.drawn(&acts, size, true).0;
            // (Looked through at the first of these, if it had not been.)
            for _ in 0..2 {
                assert!(bench.drawn(&acts, size, false).0.data() == expected.data(), "{name}");
            }
        }
    }
}

/// One picture laid many times over, small, with some as large as the frame among them.
///
/// cargo test --release -p wavy_gpu the_time_many_small_ones_take -- --ignored --nocapture
#[test]
#[ignore = "measures the speed"]
fn the_time_many_small_ones_take() {
    let Some(mut bench) = Bench::new() else { return };
    let size = (1920u32, 1080u32);
    let ring = ring(700, 3.0);
    let wide: [(&str, fn(usize) -> u32); 7] = [
        ("small ones alone", |_| 25),
        ("one large among them", |k| if k == 7 { 1080 } else { 25 }),
        ("ten large among them", |k| if k % 400 == 7 { 1080 } else { 25 }),
        ("one in a hundred large", |k| if k % 100 == 7 { 1080 } else { 25 }),
        ("every other a little larger", |k| if k % 2 == 0 { 90 } else { 25 }),
        ("larger and larger", |k| 4 + k as u32 / 16),
        ("of any size to 120", |k| 8 + (k * 7919 % 113) as u32),
    ];
    for (name, wide) in wide {
        let moment = |m: usize| (0..4000usize).map(|k| copy(&ring, k + m, wide(k), size)).collect::<Vec<_>>();
        let acts = vec![Act { samples: 4, moments: (0..4).map(moment).collect(), blend: Blend::Over, cut: None }];
        for whole in [true, false] {
            let mut took: Vec<f64> = (0..20).map(|_| bench.drawn(&acts, size, whole).1).collect();
            took.sort_by(f64::total_cmp);
            println!("{name}, {}: {:.2} ms", if whole { "whole" } else { "where they hold something" }, took[took.len() / 2]);
        }
    }
}
