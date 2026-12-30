//! A chain of which no more is looked at than a part (`Step::seen`): what is made of it
//! then is, bit for bit, what the whole has there. (But for a blur that is computed: a
//! sum runs along its line, and begins elsewhere. `NEAR`.)

use std::sync::Arc;

use crate::chain::made_of;
use crate::{Card, Laid, Part, Picture, Rows, Shader, Soft, Source, Step, Still, Uniforms, Within, Work};

/// The head and the end every effect of a pack is given (wfxs.rs), in short.
const HEAD: &str = "#version 330 core
uniform sampler2D src;uniform sampler2D wavyOriginalTexture;uniform float values[256];uniform vec2 sourceSize;
uniform int wavyPass;uniform ivec2 wavyFrom;uniform ivec2 wavyHas;uniform ivec2 wavyAt;
out vec4 result;
vec4 wavyPixel(ivec2 p){p-=wavyFrom;if(p.x<0||p.y<0||p.x>=wavyHas.x||p.y>=wavyHas.y)return vec4(0.);return texelFetch(src,p,0);}
vec4 wavyOriginal(ivec2 p){p-=wavyFrom;if(p.x<0||p.y<0||p.x>=wavyHas.x||p.y>=wavyHas.y)return vec4(0.);return texelFetch(wavyOriginalTexture,p,0);}
vec4 made(ivec2 p,vec2 at){";
const TAIL: &str = "}
void main(){ivec2 p=ivec2(gl_FragCoord.xy)+wavyAt;result=made(p,gl_FragCoord.xy+vec2(wavyAt));}
";

/// How far what is computed of a part may be from what the whole has there: what the
/// rounding of single floats comes to, a four-hundredth of a step of 255. (By a half-width of
/// 3 to 21 it was 0.8 to 2.6 millionths, worked out by hand to the last bit.)
const NEAR: f32 = 1e-5;

fn dice(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 33) as f64) / (1u64 << 31) as f64
}

fn wider(part: Part, by: i32, (w, h): (i32, i32)) -> Part {
    let (x, y) = ((part.at.0 - by).max(0), (part.at.1 - by).max(0));
    Part { at: (x, y), size: ((part.at.0 + part.size.0 + by).min(w) - x, (part.at.1 + part.size.1 + by).min(h) - y) }
}

/// Every kind of step, and how far from a pixel it reads.
fn kinds() -> Vec<(Step, i32)> {
    let step = |work: Work, halves: bool| Step { work, through: 1.0, expected: None, halves, exact: false, seen: None };
    let shader = |body: &str, rounds: i32, halves: bool| step(Work::Shader { shader: Shader::new(format!("{HEAD}{body}{TAIL}")), uniforms: Uniforms { values: vec![0.7], ..Default::default() }, rounds, part: None }, halves);
    let soft = |half: i32, smaller: i32, laid: Laid| step(Work::Soft(Soft { half, smaller, across: true, down: true, laid }), true);
    let one_way = |across: bool| step(Work::Soft(Soft { half: 11, smaller: 1, across, down: !across, laid: Laid::Instead }), true);
    let shadow = |alone: bool| Laid::Shadow { color: [0.2, 0.1, 0.4, 0.8], offset: (7.25, -5.5), alone };
    vec![
        // By where it is on the picture, and by how large that is.
        (shader("vec4 v=wavyPixel(p);return vec4(mix(v.rgb,vec3(at/sourceSize,values[0]),.3),v.a);", 1, false), 0),
        // Rounds that read further and further, and what came to the first of them.
        (shader("int f=2<<wavyPass;return .3*wavyPixel(p+ivec2(f,0))+.3*wavyPixel(p-ivec2(0,f))+.2*wavyPixel(p+ivec2(-f,f))+.2*wavyOriginal(p+3);", 3, true), 17),
        // The edge of the picture held.
        (shader("ivec2 e=ivec2(sourceSize)-1;return .5*wavyPixel(clamp(p+ivec2(9,-4),ivec2(0),e))+.5*wavyPixel(clamp(p-ivec2(9,-4),ivec2(0),e));", 1, true), 9),
        (soft(3, 1, Laid::Instead), 9),
        (soft(17, 1, Laid::Instead), 51),
        (one_way(true), 33),
        (one_way(false), 33),
        (soft(5, 4, Laid::Instead), 1 << 20),
        (soft(6, 1, Laid::Behind), 18),
        (soft(21, 1, Laid::Behind), 63),
        (soft(4, 1, shadow(false)), 12 + 9),
        (soft(19, 1, shadow(true)), 57 + 9),
        (soft(3, 5, shadow(false)), 1 << 20),
    ]
}

/// The rows of a part that are looked at: from where to where on the picture, each of them.
type Askew = Vec<Option<(i32, i32)>>;

/// Some of a part's rows, each a little farther to one side than the one before it, some of
/// them none at all: as what a floor in perspective shows of its picture lies in its box.
fn askew(part: Part, seed: &mut u64) -> Askew {
    let mut of = |most: i32| (dice(seed) * f64::from(most)) as i32;
    let (from, end) = (part.at.0, part.at.0 + part.size.0);
    let (mut left, mut right) = (from + of(part.size.0), from + of(part.size.0));
    let (lean, none) = ([of(5) - 2, of(5) - 2], of(part.size.1));
    let (first, last) = (of(1 + part.size.1 / 4), part.size.1 - of(1 + part.size.1 / 4));
    (0..part.size.1)
        .map(|y| {
            (left, right) = ((left + lean[0]).clamp(from, end), (right + lean[1]).clamp(from, end));
            (y >= first && y < last && y != none && left != right).then_some((left.min(right), left.max(right)))
        })
        .collect()
}

/// The same with all that lies within so many pixels of them, of a part that much wider.
fn askew_wider(rows: &Askew, part: Part, wide: Part, by: i32) -> Askew {
    (0..wide.size.1)
        .map(|y| {
            let at = y + wide.at.1 - part.at.1;
            let near = rows.iter().enumerate().filter(|(k, _)| (*k as i32 - at).abs() <= by).filter_map(|(_, row)| *row);
            let (left, right) = near.fold((i32::MAX, i32::MIN), |(left, right), row| (left.min(row.0), right.max(row.1)));
            (left < right).then(|| ((left.saturating_sub(by)).max(wide.at.0), (right.saturating_add(by)).min(wide.at.0 + wide.size.0)))
        })
        .collect()
}

/// As the card is told of them: those alike together.
fn told(rows: &Askew, part: Part) -> Rows {
    let mut told: Vec<Part> = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let (Some((left, right)), at) = (*row, part.at.1 + y as i32) else { continue };
        match told.last_mut().filter(|last| last.at == (left, last.at.1) && last.size.0 == right - left && last.at.1 + last.size.1 == at) {
            Some(last) => last.size.1 += 1,
            None => told.push(Part { at: (left, at), size: (right - left, 1) }),
        }
    }
    told.into()
}

/// The steps told that no more than `last` of what comes out is looked at, or these rows
/// of it.
fn seen(steps: &[(Step, i32)], last: Part, rows: Option<&Askew>, size: (i32, i32)) -> Vec<Step> {
    let (mut made, mut rows) = (last, rows.cloned());
    let mut all: Vec<Step> = steps
        .iter()
        .rev()
        .map(|(step, reads)| {
            let given = wider(made, *reads, size);
            let before = rows.as_ref().map(|rows| askew_wider(rows, made, given, *reads));
            let of = |rows: &Option<Askew>, part: Part| rows.as_ref().map(|rows| told(rows, part)).unwrap_or_default();
            let within = Within { given, made, given_rows: of(&before, given), made_rows: of(&rows, made) };
            (made, rows) = (given, before);
            Step { seen: Some(within), ..step.clone() }
        })
        .collect();
    all.reverse();
    all
}

/// What the whole has there, and nothing beside the rows that are looked at.
fn shown<T: Copy + Default>(of: &[T], wide: i32, part: Part, rows: Option<&Askew>) -> Vec<T> {
    let mut there = cut(of, wide, part);
    if let Some(rows) = rows {
        for (row, looked) in there.chunks_exact_mut(part.size.0 as usize * 4).zip(rows) {
            let (left, right) = looked.map_or((0, 0), |(left, right)| (left - part.at.0, right - part.at.0));
            row[..left as usize * 4].fill(T::default());
            row[right as usize * 4..].fill(T::default());
        }
    }
    there
}

fn floats(card: &Card, given: Picture, (w, h): (i32, i32), steps: &[Step]) -> Vec<f32> {
    match card.chain(given, w, h, steps, false) {
        Ok((Picture::Floats(made), _)) => made,
        Ok(_) => panic!("bytes for floats"),
        Err((_, why)) => panic!("{why}"),
    }
}

fn bytes(card: &Card, given: Picture, (w, h): (i32, i32), steps: &[Step]) -> Vec<u8> {
    match card.chain(given, w, h, steps, true) {
        Ok((Picture::Bytes(made), _)) => made,
        Ok(_) => panic!("floats for bytes"),
        Err((_, why)) => panic!("{why}"),
    }
}

/// The part of a picture, four of something a pixel.
fn cut<T: Copy>(of: &[T], wide: i32, part: Part) -> Vec<T> {
    (part.at.1..part.at.1 + part.size.1).flat_map(|y| of[((y * wide + part.at.0) * 4) as usize..][..(part.size.0 * 4) as usize].iter().copied()).collect()
}

/// Whichever steps there are, in floats, in 8 bits, and from and to a picture that stays
/// there: what is made of a part of them is what all of it has there.
#[test]
fn what_is_made_of_a_part_is_what_the_whole_has_there() {
    let Some(card) = crate::card() else { return };
    let size = (211, 173);
    let (w, h) = size;
    let mut seed = 20_261_228;
    let mut farthest = 0f32;
    let kinds = kinds();
    let still = || {
        // (Laid 6 to the right and 4 up of the picture's corner, a few pixels short of it.)
        let mut own = tiny_skia::Pixmap::new(200, 160).unwrap();
        own.data_mut().iter_mut().enumerate().for_each(|(k, v)| *v = if k % 4 == 3 { 255 } else { (k * 73 % 251) as u8 });
        Arc::new(Still::from(own))
    };
    for round in 0..160 {
        // (Another every time: of one that came before what was kept of it would be drawn,
        // which comes by way of half floats to 8 bits.)
        let picture: Vec<u8> = (0..w * h)
            .flat_map(|k| {
                let a = if k % 7 == 0 { 0 } else if k % 5 == 0 { 140 } else { 255 };
                [(k * 37 + round as i32) % 256, k * 101 % 255, k * 13 % 241, 255].map(|v| (v * a / 255) as u8)
            })
            .collect();
        let straight: Vec<f32> = picture.iter().map(|&v| f32::from(v) / 255.0).collect();
        // Each by itself, and then a few one after another.
        let steps: Vec<(Step, i32)> = if round < 4 * kinds.len() {
            vec![kinds[round / 4].clone()]
        } else {
            (0..2 + round % 3).map(|_| kinds[(dice(&mut seed) * kinds.len() as f64) as usize].clone()).collect()
        };
        let whole: Vec<Step> = steps.iter().map(|(step, _)| step.clone()).collect();
        let running = card.able.computes && steps.iter().any(|(step, _)| matches!(step.work, Work::Soft(_)));
        let (x, y) = ((dice(&mut seed) * 180.0) as i32, (dice(&mut seed) * 150.0) as i32);
        let last = Part { at: (x, y), size: (1 + (dice(&mut seed) * f64::from(w - x)) as i32, 1 + (dice(&mut seed) * f64::from(h - y)) as i32) };
        let last = Part { size: (last.size.0.min(w - x), last.size.1.min(h - y)), ..last };
        // Every other time all of that, and else some rows of it.
        let rows = (round % 4 > 1).then(|| askew(last, &mut seed)).filter(|rows| rows.iter().any(Option::is_some));
        let part = seen(&steps, last, rows.as_ref(), size);
        let first = made_of(&part, size)[0];
        assert_eq!(*made_of(&part, size).last().unwrap(), last);
        let (a, b) = (floats(card, Picture::Floats(straight.clone()), size, &whole), floats(card, Picture::Floats(cut(&straight, w, first)), size, &part));
        assert_eq!(b.len(), (last.size.0 * last.size.1 * 4) as usize);
        let a = shown(&a, w, last, rows.as_ref());
        let off = a.iter().zip(&b).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
        if running {
            // (As it is laid: what there is next to nothing of may have any colour.)
            let laid = |p: &[f32]| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
            let far = a.chunks_exact(4).zip(b.chunks_exact(4)).flat_map(|(a, b)| laid(a).into_iter().zip(laid(b))).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            farthest = farthest.max(far);
            assert!(far <= NEAR, "floats, round {round}, {last:?} from {first:?}: {far:e} apart");
        } else {
            assert_eq!(off, 0, "floats, round {round}, {last:?} from {first:?}");
        }
        let (a, b) = (bytes(card, Picture::Bytes(picture.clone()), size, &whole), bytes(card, Picture::Bytes(cut(&picture, w, first)), size, &part));
        let off = shown(&a, w, last, rows.as_ref()).iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(off <= Some(u8::from(running)), "bytes, round {round}, {last:?} from {first:?}: {off:?}");
        let from = |less: i32| Source::Still { still: still(), at: (6, -4), less };
        for less in [1, 2] {
            let (a, b) = (card.chain_staying(from(less), w, h, whole.clone(), None), card.chain_staying(from(less), w, h, part.clone(), None));
            let (Ok(a), Ok(b)) = (a, b) else { panic!("not taken") };
            assert_eq!((b.width() as i32, b.height() as i32), last.size);
            let off = shown(a.pixels().data(), w, last, rows.as_ref()).iter().zip(b.pixels().data()).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(off <= Some(u8::from(steps.len() > 1 || running)), "there, {less} times smaller, round {round}, {last:?} from {first:?}: {off:?}");
        }
    }
    println!("{}: computed {}, {farthest:e} apart at the most", card.description(), card.able.computes);
}

/// A picture that comes again, its first steps the same: what those came to is kept of all
/// of it, whichever part or rows of it were looked at, and gone on from for others.
#[test]
fn what_is_kept_is_all_of_it() {
    let Some(card) = crate::card() else { return };
    let size = (211, 173);
    let mut seed = 20_261_229;
    let kinds = kinds();
    let (mut spared, mut askew_ones) = (0, 0);
    for picture in 0..6u8 {
        let given: Vec<u8> = (0..size.0 * size.1).flat_map(|k| [k * 29 % 256, k * 83 % 255, i32::from(picture) * 40, 255].map(|v| v as u8)).collect();
        let mut again = given.clone();
        again[..4].copy_from_slice(&[0, 0, 0, 255]);
        let still = Arc::new(Still::from(tiny_skia::Pixmap::from_vec(again.clone(), tiny_skia::IntSize::from_wh(size.0 as u32, size.1 as u32).unwrap()).unwrap()));
        for round in 0..8 {
            let mut steps: Vec<(Step, i32)> = [1, 3, 0].map(|k| kinds[k].clone()).to_vec();
            let Work::Shader { uniforms, .. } = &mut steps[2].0.work else { unreachable!() };
            uniforms.values[0] = round as f32 / 8.0;
            let whole: Vec<Step> = steps.iter().map(|(step, _)| step.clone()).collect();
            let (x, y) = ((dice(&mut seed) * 100.0) as i32, (dice(&mut seed) * 90.0) as i32);
            // (All of it now and then, but for what lies beside the rows.)
            let last = if round % 3 == 2 { Part::all(size) } else { Part { at: (x, y), size: (size.0 - x, size.1 - y - 20) } };
            let rows = (round % 2 == 1).then(|| askew(last, &mut seed)).filter(|rows| rows.iter().any(Option::is_some));
            askew_ones += usize::from(rows.is_some());
            let part = seen(&steps, last, rows.as_ref(), size);
            let first = made_of(&part, size)[0];
            // (The whole by itself, from a picture that never comes again.)
            let mut other = given.clone();
            other[3] = 255 - round as u8 - 8 * picture;
            other[..3].fill(0);
            let whole = bytes(card, Picture::Bytes(other), size, &whole);
            let (tell, told) = std::sync::mpsc::channel();
            let told_of = Box::new(move |took: crate::Took| {
                let _ = tell.send(took);
            });
            let source = if round % 4 == 3 { Source::Given(Picture::Bytes(cut(&again, size.0, first))) } else { Source::Still { still: still.clone(), at: (0, 0), less: 1 } };
            let Ok(made) = card.chain_staying(source, size.0, size.1, part, Some(told_of)) else { panic!("not taken") };
            let there = made.pixels();
            let off: Vec<(usize, u8)> = shown(&whole, size.0, last, rows.as_ref()).iter().zip(there.data()).map(|(a, b)| a.abs_diff(*b)).enumerate().filter(|(_, off)| *off > 1).collect();
            // (But where the two pictures are apart, and what reads that.)
            let near = |k: usize| {
                let pixel = k as i32 / 4;
                pixel % last.size.0 + last.at.0 < 40 && pixel / last.size.0 + last.at.1 < 40
            };
            assert!(off.iter().all(|(k, _)| near(*k)), "picture {picture}, round {round}, {last:?}: {} apart", off.len());
            if let Ok(took) = told.recv() {
                spared += usize::from(took.steps.first().is_some_and(|ms| ms.is_nan()));
            }
        }
    }
    println!("{spared} times some of its steps spared, {askew_ones} times rows alone");
    assert!(spared > 12 && askew_ones > 12, "{spared} {askew_ones}");
}
