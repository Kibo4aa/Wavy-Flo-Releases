//! What stays on the card held against what is brought back from it, and the
//! cover of an outline against one counted out point by point. (Skipped where
//! there is no card.)

use std::sync::{mpsc, Arc};

use tiny_skia::Pixmap;

use crate::*;

/// Colours that change from pixel to pixel, some clear and some half clear.
fn picture(w: u32, h: u32, seed: u32) -> Pixmap {
    let mut p = Pixmap::new(w, h).unwrap();
    for (k, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        let k = k as u32 + seed * 977;
        let a = [0, 255, 130, 255, 61][(k / 7 % 5) as usize];
        c.copy_from_slice(&[(k * 5 % 256 * a / 255) as u8, (k * 11 % 256 * a / 255) as u8, (k * 3 % 256 * a / 255) as u8, a as u8]);
    }
    p
}

/// Each pixel made of itself and the one three to its right, and half as bright.
fn smeared() -> Vec<Step> {
    const TEXT: &str = "#version 330 core\nuniform sampler2D src;uniform float values[256];uniform vec2 sourceSize;\nout vec4 result;\nvoid main(){ivec2 p=ivec2(gl_FragCoord.xy);vec4 c=texelFetch(src,p,0),d=texelFetch(src,ivec2(min(p.x+3,int(sourceSize.x)-1),p.y),0);result=vec4(mix(c.rgb,d.rgb,values[0])*0.5,(c.a+d.a)*0.5);}\n";
    let uniforms = Uniforms { values: vec![0.4], ..Default::default() };
    vec![Step { work: Work::Shader { shader: Shader::new(TEXT), uniforms, rounds: 2, part: None }, through: 1.0, expected: None, halves: false, exact: false, seen: None }]
}

fn bytes(made: Drawn) -> Vec<u8> {
    match made {
        Ok((Picture::Bytes(out), _)) => out,
        Ok(_) => panic!("bytes asked for"),
        Err((_, why)) => panic!("{why}"),
    }
}

fn laid(picture: &Arc<Still>, at: (u32, u32), opacity: f32) -> Thing {
    let covers = [at.0, at.1, at.0 + picture.width(), at.1 + picture.height()];
    Thing { what: What::Picture { picture: picture.clone(), back: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], read: Read::Nearest }, covers, opacity, fog: None, lit: None }
}

fn act(things: Vec<Thing>) -> Act {
    Act { samples: 1, moments: vec![things], blend: Blend::Over, cut: None }
}

#[test]
fn what_stays_is_what_would_come_back() {
    let Some(card) = card() else { return };
    let steps = smeared();
    let own = picture(90, 60, 3);
    let back = bytes(card.chain(Picture::Bytes(own.data().to_vec()), 90, 60, &steps, true));
    let (say, told) = mpsc::channel();
    let stays = card.chain_staying(Source::Given(Picture::Bytes(own.data().to_vec())), 90, 60, steps.clone(), Some(Box::new(move |took| say.send(took.steps.len()).unwrap()))).ok().expect("taken");
    assert!(!stays.is_here(), "had before it is drawn");

    // The same steps over what stays, laid past the edges of a larger picture.
    let further = card.chain_staying(Source::Still { still: stays.clone(), at: (5, -3), less: 1 }, 100, 64, steps.clone(), None).ok().expect("taken");
    let mut under = Pixmap::new(100, 64).unwrap();
    for (y, row) in back.chunks_exact(90 * 4).enumerate().skip(3) {
        under.data_mut()[((y - 3) * 100 + 5) * 4..][..90 * 4].copy_from_slice(row);
    }
    assert_eq!(further.pixels().data(), bytes(card.chain(Picture::Bytes(under.data().to_vec()), 100, 64, &steps, true)));
    assert_eq!(stays.pixels().data(), back);
    assert_eq!(told.recv(), Ok(1), "told what it took");

    // A frame put together of them, and one of that frame.
    let acts = || vec![act(vec![laid(&further, (10, 7), 1.0), laid(&stays, (0, 0), 0.6)]), act(vec![laid(&Arc::new(Still::from(own.clone())), (20, 30), 0.8)])];
    let frame = card.stage(acts(), Pixmap::new(120, 100).unwrap()).expect("drawn").0;
    let held = card.stage_staying(acts(), 120, 100).expect("taken");
    let again = card.stage(vec![act(vec![laid(&held, (0, 0), 1.0)])], Pixmap::new(120, 100).unwrap()).expect("drawn").0;
    assert!(frame.data().iter().any(|v| *v != 0));
    assert_eq!(held.pixels().data(), frame.data());
    assert_eq!(again.data(), frame.data());
}

/// Blurs asked for one after another, nobody waiting for any of them: each is of
/// its own picture, though all go through the same few textures and the card is
/// still drawing for those before it. (Pictures that are there already: one sent
/// up is waited for, and all before it with it.)
#[test]
fn blurs_in_a_row_are_each_of_their_own_picture() {
    let Some(card) = card().filter(|card| card.blurs()) else { return };
    let (w, h) = (640usize, 360usize);
    let (width, height) = (w as i32, h as i32);
    let colour = |k: usize| [(k * 67 % 200) as u8 + 30, (k * 31 % 200) as u8 + 30, (k * 103 % 200) as u8 + 30, 255];
    let step = |work: Work| Step { work, through: 1.0, expected: None, halves: false, exact: false, seen: None };
    let as_it_came = Shader::new("#version 330 core\nuniform sampler2D src;\nout vec4 result;\nvoid main(){result=texelFetch(src,ivec2(gl_FragCoord.xy),0);}\n");
    let there = |k: usize| {
        let steps = vec![step(Work::Shader { shader: as_it_came.clone(), uniforms: Uniforms::default(), rounds: 1, part: None })];
        let still = card.chain_staying(Source::Given(Picture::Bytes(colour(k).repeat(w * h))), width, height, steps, None).ok().expect("taken");
        still.pixels();
        still
    };
    let given: Vec<Arc<Still>> = (0..24).map(there).collect();
    let blurred = |(k, still): (usize, &Arc<Still>)| {
        let laid = if k % 4 == 3 { Laid::Behind } else { Laid::Instead };
        let soft = |half: i32| step(Work::Soft(Soft { half, smaller: 1, across: true, down: true, laid }));
        let steps = if k % 3 == 2 { vec![soft(6), soft(14)] } else { vec![soft(6 + k as i32 % 3 * 8)] };
        card.chain_staying(Source::Still { still: still.clone(), at: (0, 0), less: 1 }, width, height, steps, None).ok().expect("taken")
    };
    let made: Vec<Arc<Still>> = given.iter().enumerate().map(blurred).collect();
    // (Further from the edges than any of them reaches, one colour is what it was.)
    let middle = || (h * 3 / 8..h * 5 / 8).flat_map(|y| (w / 4..w * 3 / 4).map(move |x| (y * w + x) * 4));
    let of_its_own = |k: usize, still: &Still| {
        let pixels = still.pixels();
        middle().all(|at| pixels.data()[at..at + 4].iter().zip(colour(k)).all(|(a, b)| a.abs_diff(b) <= 1))
    };
    let wrong: Vec<usize> = made.iter().enumerate().filter(|(k, still)| !of_its_own(*k, still)).map(|(k, _)| k).collect();
    assert!(wrong.is_empty(), "these are not of their own picture: {wrong:?}");
}

/// An iPad's card draws for nobody who is not on its screen: what is asked for then waits,
/// though not for long; what the card had is there afterwards, and what was kept besides
/// goes meanwhile.
#[test]
fn nothing_is_drawn_out_of_sight() {
    // One of its own: the others' pictures are not to wait, or be refused.
    let seen = Arc::new(Seen::default());
    let Some(card) = start(seen.clone()) else { return };
    let (steps, own) = (smeared(), picture(90, 60, 5));
    let given = || Picture::Bytes(own.data().to_vec());
    let stays = |source: Source| card.chain_staying(source, 90, 60, steps.clone(), None).ok().expect("taken");
    let over = |still: &Arc<Still>| stays(Source::Still { still: still.clone(), at: (0, 0), less: 1 });
    // (Not asked through `Still::pixels`, which is for the program's own card.)
    let down = |still: &Still| card.ask_down(still).and_then(|coming| coming.recv().ok().flatten()).expect("there");
    let right = bytes(card.chain(given(), 90, 60, &steps, true));
    let twice = bytes(card.chain(Picture::Bytes(right.clone()), 90, 60, &steps, true));
    let (there, both) = (stays(Source::Given(given())), Arc::new(Still::from(own.clone())));
    assert_eq!(down(&over(&both)).data(), right);

    seen.hides(true);
    let asked = [stays(Source::Given(given())), over(&both), over(&there)];
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert!(asked.iter().all(|still| !still.is_there() && !still.lost()), "drawn, or refused, out of sight");
    seen.hides(false);
    assert_eq!((down(&asked[0]).data(), down(&asked[1]).data()), (&right[..], &right[..]));
    assert_eq!(down(&asked[2]).data(), twice);

    // For long: what is asked for is refused, and what is under way with it.
    seen.hides(true);
    let asked = [over(&both), over(&there)];
    seen.slims();
    let Err((back, _)) = card.chain(given(), 90, 60, &steps, true) else { panic!("drawn out of sight") };
    assert!(matches!(back, Picture::Bytes(back) if back == own.data()), "not given back as it was");
    assert!(card.stage(vec![act(vec![laid(&both, (0, 0), 1.0)])], Pixmap::new(90, 60).unwrap()).is_err());
    assert!(asked.iter().all(|still| still.lost()) && !both.lost() && !there.lost());
    seen.hides(false);
    assert_eq!(down(&there).data(), right);
    assert_eq!((down(&over(&both)).data(), down(&over(&there)).data()), (&right[..], &twice[..]));

    // And let go of while it is seen: nothing is lost by it.
    seen.slims();
    assert_eq!((down(&over(&both)).data(), down(&over(&there)).data()), (&right[..], &twice[..]));
}

/// What the card fails in is said not to have come back, what it alone had is lost, and
/// what it is asked for afterwards is as it should be. (Metal says so of a sending when it
/// is done with it; by OpenGL nothing is heard of it.)
#[test]
#[cfg(target_vendor = "apple")]
fn nothing_the_card_failed_in_is_read() {
    if !context::by_metal() {
        return;
    }
    // One of its own: what the other tests have on theirs is not to be lost.
    let Some(card) = start(Arc::default()) else { return };
    let (steps, own) = (smeared(), picture(90, 60, 7));
    let given = || Picture::Bytes(own.data().to_vec());
    let fails: Vec<Step> = {
        let text = format!("#version 330 core\nuniform sampler2D src;uniform int {};\nout vec4 result;\nvoid main(){{result=texelFetch(src,ivec2(gl_FragCoord.xy),0)+vec4({0});}}\n", metal::FAILS);
        vec![Step { work: Work::Shader { shader: Shader::new(text), uniforms: Uniforms::default(), rounds: 1, part: None }, through: 1.0, expected: None, halves: false, exact: false, seen: None }]
    };
    let right = bytes(card.chain(given(), 90, 60, &steps, true));
    // (Not asked through `Still::pixels`, which is for the program's own card.)
    let down = |still: &Still| card.ask_down(still).and_then(|coming| coming.recv().ok().flatten());
    let stays = |source: Source, steps: &[Step]| card.chain_staying(source, 90, 60, steps.to_vec(), None).ok().expect("taken");
    let both = Arc::new(Still::from(own.clone()));
    for _ in 0..3 {
        let there = stays(Source::Given(given()), &steps);
        assert_eq!(down(&there).expect("there").data(), right);
        let over = Source::Still { still: both.clone(), at: (0, 0), less: 1 };
        assert_eq!(down(&stays(over, &steps)).expect("there").data(), right);

        let Err((back, _)) = card.chain(given(), 90, 60, &fails, true) else { panic!("read though it failed") };
        assert!(matches!(back, Picture::Bytes(back) if back == own.data()), "not given back as it was");
        assert!(down(&there).is_none() && there.lost(), "counted on though the card failed after it was made");

        let failed = stays(Source::Given(given()), &fails);
        let made_of_it = stays(Source::Still { still: failed.clone(), at: (0, 0), less: 1 }, &steps);
        assert!(down(&made_of_it).is_none() && down(&failed).is_none());
        assert!(failed.lost() && made_of_it.lost() && !both.lost());

        assert_eq!(bytes(card.chain(given(), 90, 60, &steps, true)), right);
        let over = Source::Still { still: both.clone(), at: (0, 0), less: 1 };
        assert_eq!(down(&stays(over, &steps)).expect("there").data(), right);
    }
}

#[test]
fn a_picture_that_was_never_made_is_said_to_be_lost() {
    let Some(card) = card() else { return };
    let before = lost();
    let nowhere = Still::to_come(20, 20);
    let over = card.chain_staying(Source::Still { still: nowhere, at: (0, 0), less: 1 }, 20, 20, smeared(), None).ok().expect("taken");
    assert!(over.pixels().data().iter().all(|v| *v == 0));
    assert!(over.lost() && lost() > before);
}

/// What the lamps' maps come to in a frame, each once, is no more than the card's
/// tables hold: else it is said so, before the card is asked for anything.
#[test]
fn more_shadows_than_the_card_holds_are_not_sent_there() {
    let Some(card) = card() else { return };
    // (Seventeen of them are more than the table's 128 MiB.)
    let map = |v: u8| Arc::new(vec![v; 8 << 20]);
    let lit = |map: &Arc<Vec<u8>>| {
        let shade = Shade::Flat { map: map.clone(), size: [2048, 4096], corner: [0.0; 2], resolution: 1.0, to_local: [[0.0; 4]; 3], normal: [0.0, 0.0, 1.0], point: [0.0; 3] };
        let casters = vec![Caster { layer: 7, opacity: 1.0, shade }];
        let lamp = Lamp { kind: 0, falloff: 0, colour: [1.0; 3], position: [0.0, 0.0, -50.0], direction: [0.0, 0.0, 1.0], cone: [0.0; 2], radius: 0.0, reach: 0.0, darkness: 1.0, shadow: [0.0; 3], softness: 0.0, diffusion: 0.0, casters, around: None };
        let (back, across, down) = ([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        Arc::new(Lit { lamps: Arc::new(Lamps { eye: [0.0, 0.0, -100.0], lamps: vec![lamp] }), back, corner: [0.0; 3], across, down, normal: [0.0, 0.0, -1.0], shine: 0.0, gloss: 0.0, own: 1, shows: crate::Shows::Lit })
    };
    let under = Arc::new(Still::from(picture(20, 20, 1)));
    let frame = |maps: &[Arc<Vec<u8>>]| {
        let moments = maps.iter().map(|map| vec![Thing { lit: Some(lit(map)), ..laid(&under, (0, 0), 1.0) }]).collect();
        vec![Act { samples: maps.len() as u32, moments, blend: Blend::Over, cut: None }]
    };
    let out = || Pixmap::new(20, 20).unwrap();
    let own: Vec<_> = (0..17).map(map).collect();
    assert_eq!(card.stage(frame(&own), out()).err().as_deref(), Some(TOO_MUCH));
    assert!(card.stage_staying(frame(&own), 20, 20).is_none());
    // One map that is the same at every moment is there once.
    let made = card.stage(frame(&vec![map(9); 17]), out()).expect("drawn").0;
    assert!(made.data().iter().any(|v| *v != 0));
    if let Err(why) = card.stage(frame(&own[..3]), out()) {
        panic!("three: {why}");
    }
}

/// How much of each pixel lies within an outline, counted at 32 x 32 points.
fn counted(lines: &[[f32; 4]], w: usize, h: usize) -> Vec<f32> {
    const N: usize = 32;
    let mut cover = vec![0u32; w * h];
    for row in 0..h * N {
        let y = (row as f32 + 0.5) / N as f32;
        let mut turns = vec![0i32; w * N + 1];
        for [x0, y0, x1, y1] in lines {
            if (y0 <= &y) != (y1 <= &y) {
                let x = x0 + (y - y0) / (y1 - y0) * (x1 - x0);
                let at = ((x * N as f32 - 0.5).ceil().max(0.0) as usize).min(w * N);
                turns[at] += if y1 > y0 { 1 } else { -1 };
            }
        }
        let mut within = 0;
        for (k, t) in turns[..w * N].iter().enumerate() {
            within += t;
            cover[row / N * w + k / N] += u32::from(within != 0);
        }
    }
    cover.into_iter().map(|c| c as f32 / (N * N) as f32).collect()
}

#[test]
fn an_outlines_cover_is_the_area_it_holds() {
    let Some(card) = card() else { return };
    let (w, h) = (96usize, 80usize);
    // Closed the way round: a star with thin points, a many-sided one near a
    // circle, a sliver less than a pixel wide, one that reaches past the frame.
    let round = |n: usize, at: (f32, f32), radius: &dyn Fn(usize) -> f32, turned: f32| -> Vec<[f32; 2]> {
        (0..n).map(|k| (k as f32 / n as f32 * std::f32::consts::TAU + turned, radius(k))).map(|(a, r)| [at.0 + a.cos() * r, at.1 + a.sin() * r]).collect()
    };
    let outlines = [
        round(14, (31.3, 40.2), &|k| if k % 2 == 0 { 28.0 } else { 7.3 }, 0.21),
        round(90, (48.6, 37.7), &|_| 21.4, 0.0),
        vec![[10.2, 5.1], [80.7, 60.9], [80.4, 61.3], [9.9, 5.5]],
        round(5, (90.0, 74.0), &|_| 25.0, 0.4),
    ];
    for (n, points) in outlines.iter().enumerate() {
        let lines: Vec<[f32; 4]> = points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| [a[0], a[1], b[0], b[1]]).collect();
        let truth = counted(&lines, w, h);
        let place = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let plots = Plots::of(Some(&lines), None, Stroked::Over, true, [0.6; 2]).expect("something");
        let what = What::Shape { plots: Arc::new(plots), place, fill: Paint::Colour([1.0; 4]), stroke: Paint::Colour([0.0; 4]), stroked: Stroked::Over };
        let thing = Thing { what, covers: [0, 0, w as u32, h as u32], opacity: 1.0, fog: None, lit: None };
        let made = card.stage(vec![act(vec![thing])], Pixmap::new(w as u32, h as u32).unwrap()).expect("drawn").0;
        let off: Vec<f32> = made.data().chunks_exact(4).zip(&truth).map(|(p, t)| (f32::from(p[3]) / 255.0 - t).abs()).collect();
        let (mean, most) = (off.iter().sum::<f32>() / off.len() as f32, off.iter().fold(0.0f32, |m, v| m.max(*v)));
        println!("outline {n}: {mean:.5} in the mean, {most:.4} at most");
        assert!(mean < 0.001 && most < 0.05, "outline {n}: {mean} in the mean, {most} at most");
    }
}

/// What is drawn into a part of a picture leaves the rest of it as it was, wherever the part
/// ends: cleared, drawn over, or drawn on.
#[test]
fn a_part_drawn_into_leaves_the_rest() {
    const SIZE: (i32, i32) = (333, 217);
    // SAFETY: calls to a context of this thread's own.
    unsafe {
        let Ok((gl, _beside)) = context::make() else { return };
        let plain = "#version 330 core\nuniform vec4 colour;\nout vec4 result;\nvoid main(){result=colour;}\n";
        let plain = Named::new(&gl, &[(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, plain)], &["colour"]).unwrap();
        let (vao, fbo) = (gl.create_vertex_array().unwrap(), gl.create_framebuffer().unwrap());
        gl.bind_vertex_array(Some(vao));
        for off in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::DITHER] {
            gl.disable(off);
        }
        let texture = plain_texture(&gl, glow::RGBA8, SIZE).unwrap();
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
        let mut expected = vec![[0u8; 4]; (SIZE.0 * SIZE.1) as usize];
        let mut fill = |[x, y, w, h]: [i32; 4], colour: [u8; 4]| {
            for (k, c) in expected.iter_mut().enumerate() {
                let (px, py) = (k as i32 % SIZE.0, k as i32 / SIZE.0);
                if px >= x && py >= y && px < x + w && py < y + h {
                    *c = colour;
                }
            }
        };
        // Each a part: made clear, or drawn all over, or drawn over what a scissor leaves.
        let parts: [(i32, [i32; 4], [u8; 4]); 9] = [
            (0, [0, 0, SIZE.0, SIZE.1], [10, 20, 30, 40]),
            (0, [0, 0, 101, 57], [200, 0, 0, 255]),
            (1, [0, 0, 133, 91], [0, 200, 0, 255]),
            (2, [40, 30, 150, 101], [0, 0, 200, 255]),
            (0, [7, 9, 64, 33], [50, 60, 70, 80]),
            (1, [100, 70, 77, 140], [90, 0, 90, 255]),
            (2, [0, 0, 65, 31], [1, 2, 3, 4]),
            (0, [0, 0, 1, 1], [5, 6, 7, 8]),
            (1, [0, 0, 333, 3], [9, 9, 9, 9]),
        ];
        for (how, part @ [x, y, w, h], colour) in parts {
            let [r, g, b, a] = colour.map(|v| f32::from(v) / 255.0);
            if how != 1 {
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(x, y, w, h);
            }
            if how == 0 {
                gl.clear_color(r, g, b, a);
                gl.clear(glow::COLOR_BUFFER_BIT);
            } else {
                gl.use_program(Some(plain.program));
                gl.uniform_4_f32(plain.at.get("colour"), r, g, b, a);
                let [x, y, w, h] = if how == 1 { part } else { [0, 0, SIZE.0, SIZE.1] };
                gl.viewport(x, y, w, h);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            gl.disable(glow::SCISSOR_TEST);
            // (Each in a pass of its own.)
            gl.flush();
            fill(part, colour);
        }
        let mut packs = down::Packs::default();
        let pack = packs.ask(&gl, SIZE, false).unwrap();
        let mut made = vec![0u8; (SIZE.0 * SIZE.1 * 4) as usize];
        packs.take(&gl, pack, &mut made).unwrap();
        let wrong = made.chunks_exact(4).zip(&expected).position(|(got, wanted)| got != wanted);
        assert_eq!(wrong.map(|k| (k as i32 % SIZE.0, k as i32 / SIZE.0)), None);
    }
}
