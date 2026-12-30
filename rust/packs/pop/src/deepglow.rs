// ---- Deep Glow -----------------------------------------------------------------------
// A glow made of many: the light blurred a little, then twice as wide, and
// twice again, out to the Radius, all of them added together. So laid, the glow
// fades as light does -- a quarter as bright twice as far out -- from a hot
// core to a wide, faint haze, and nothing is clipped on the way: what is
// brighter than white stays so for the effects after it. Each wider blur is
// made on a copy of the light half the size of the one before, so a glow
// hundreds of pixels wide costs little more than a small one.
use super::*;
use wavy_lanes::*;
use wavy_sdk::toggle;

const DG_RADIUS: usize = 0;
const DG_EXPOSURE: usize = 1;
const DG_THRESHOLD: usize = 2;
const DG_SOFTNESS: usize = 3;
const DG_FALLOFF: usize = 4;
const DG_TINT: usize = 5;
const DG_TINT_AMOUNT: usize = DG_TINT + 4;
const DG_GLOW_ONLY: usize = DG_TINT + 5;

/// How wide the narrowest blur is, in the pixels of its own copy.
const SIGMA: f32 = 1.2;
/// The blur's taps either side.
const TAPS: usize = 4;
/// How wide each copy's blur comes out in the picture's own pixels, for every
/// time it was halved: what the halving adds to the blur itself.
const OCTAVE_WIDTH: f32 = 1.15;

fn radius_of(v: &[f32]) -> f32 {
    clamp(value(v, DG_RADIUS, 200.0), 0.0, 2000.0)
}

pub(crate) unsafe extern "C" fn deep_glow_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!(radius_of(v) > 0.0) && value(v, DG_GLOW_ONLY, 0.0) < 0.5)
}

/// The widest blur fades to nothing about a Radius out.
pub(crate) unsafe extern "C" fn deep_glow_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let radius = f64::from(radius_of(values(v, n)));
    if !(radius > 0.0) {
        return 0.0;
    }
    (radius * 1.25 / 16.0).ceil() * 16.0
}

/// How far off the light that a pixel glows with may lie: as far as a side of
/// the picture all alight still adds a step of 255. The widest copy is the one
/// that reaches farthest, and fades as a bell does, a third of a Radius wide by
/// the time it is all in; the copies being halvings, it is up to twice as wide
/// before that, and as much fainter. Its blur ends four of its pixels away, and
/// spreading it back over the finer ones reads two and a half more. And a Radius
/// at the least, however faint: a picture that shows so little of the layer that
/// it could not be halved as often as all of it would be a copy short.
pub(crate) unsafe extern "C" fn deep_glow_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let radius = f64::from(radius_of(v));
    if !(radius > 0.0) {
        return 0.0;
    }
    let gain = f64::from(clamp(value(v, DG_EXPOSURE, 0.0), -8.0, 8.0)).exp2();
    let falloff = clamp(divided(v, DG_FALLOFF, 50.0, 100.0), 0.0, 1.0);
    let width = f64::from(OCTAVE_WIDTH * SIGMA);
    // The finer the picture, the more copies there are, and the wider ones' share
    // is other the more there are: of a picture eight times as fine as the
    // layer or as coarse, whichever leaves the widest the most.
    let fine = if falloff < 0.5 { 8.0 } else { 0.125 };
    let mut far = radius;
    for part in 1..=10 {
        let part = f64::from(part) / 10.0;
        // So many times as wide as when it is all in.
        let wide = (1.0 - part).exp2();
        let copies = (radius / 3.0 * wide * fine / width).max(1.0).log2().ceil() as usize;
        let light = shares(copies + 1, falloff, part as f32).last().map_or(1.0, |s| f64::from(*s));
        let seen = (2.0 * (127.5 * gain * light).max(1.0).ln()).sqrt();
        far = max(far, radius / 3.0 * wide * min(seen, (TAPS as f64 + 2.5) / width));
    }
    far
}

/// Rows of `out`, `row` floats each, on the host's workers, each of which makes
/// itself what it works with.
fn by_rows<S, F: Fn(&mut S, usize, &mut [f32]) + Sync>(context: &Context, out: &mut [f32], row: usize, own: impl Fn() -> S + Sync, f: F) {
    if row == 0 {
        return;
    }
    let height = out.len() / row;
    let shared = Shared32(out.as_mut_ptr());
    for_rows(context, height as i32, #[inline(always)] |begin, end| {
        let mut own = own();
        for y in begin..end {
            // SAFETY: row y of `out`, this worker's alone.
            let r = unsafe { std::slice::from_raw_parts_mut(shared.at(y as usize * row), row) };
            f(&mut own, y as usize, r);
        }
    });
}

/// Light three floats a pixel, `w` by `h`.
struct Plane {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

/// Half the size, each pixel the mean of the four it covers (what lies past
/// the edge is dark): the light's sum kept.
fn halved(context: &Context, from: &Plane) -> Plane {
    let (w, h) = (from.w.div_ceil(2), from.h.div_ceil(2));
    let mut px = vec![0f32; w * h * 3];
    let line = from.w * 3;
    let dark = vec![0f32; line];
    by_rows(context, &mut px, w * 3, || (), #[inline(always)] |_, y, row| {
        let above = &from.px[2 * y * line..][..line];
        let below = if 2 * y + 1 < from.h { &from.px[(2 * y + 1) * line..][..line] } else { &dark[..] };
        for ((o, a), b) in row.chunks_exact_mut(3).zip(above.chunks_exact(6)).zip(below.chunks_exact(6)) {
            for c in 0..3 {
                o[c] = (0.0 + a[c] + a[c + 3] + b[c] + b[c + 3]) * 0.25;
            }
        }
        // The last of an odd number has nothing beside it.
        if from.w % 2 == 1 {
            let (o, a, b) = (&mut row[w * 3 - 3..], &above[line - 3..], &below[line - 3..]);
            for c in 0..3 {
                o[c] = (0.0 + a[c] + b[c]) * 0.25;
            }
        }
    });
    Plane { w, h, px }
}

/// All the blur's taps.
const ALL: usize = 2 * TAPS + 1;
/// The sum of as many lines, each times its tap: eight numbers at a time.
#[inline(always)]
fn summed(lines: &[&[f32]; ALL], taps: &[f32; ALL], out: &mut [f32]) {
    const LANES: usize = 8;
    let whole = out.len() / LANES * LANES;
    for (at, o) in (0..whole).step_by(LANES).zip(out.chunks_exact_mut(LANES)) {
        let mut sum = [0f32; LANES];
        for k in 0..ALL {
            let line = &lines[k][at..at + LANES];
            for i in 0..LANES {
                sum[i] += taps[k] * line[i];
            }
        }
        o.copy_from_slice(&sum);
    }
    for (i, o) in out.iter_mut().enumerate().skip(whole) {
        let mut sum = 0.0;
        for k in 0..ALL {
            sum += taps[k] * lines[k][i];
        }
        *o = sum;
    }
}

/// The plane blurred by the narrow blur, along its rows and then down its
/// columns, each scaled by `weight`; past the edge is dark.
///
/// A row that is blurred along itself is laid down with the eight about it at once,
/// and forgotten: kept until all were, they would have to be fetched again.
fn blurred(context: &Context, from: &Plane, taps: &[f32; ALL], weight: f32) -> Plane {
    /// The rows at hand, each at its number's rest by as many; the one after them all;
    /// and a row with the dark beside it.
    struct Own {
        across: [Vec<f32>; ALL],
        next: isize,
        padded: Vec<f32>,
    }
    let (w, h) = (from.w, from.h);
    let line = w * 3;
    let dark = vec![0f32; line];
    let mut down = *taps;
    for t in &mut down {
        *t *= weight;
    }
    let mut px = vec![0f32; w * h * 3];
    let own = || Own { across: std::array::from_fn(|_| vec![0f32; line]), next: isize::MIN, padded: vec![0f32; line + 2 * TAPS * 3] };
    by_rows(context, &mut px, line, own, #[inline(always)] |own, y, row| {
        let (first, last) = (y as isize - TAPS as isize, y as isize + TAPS as isize);
        for yy in first.max(own.next)..=last {
            if yy >= 0 && (yy as usize) < h {
                own.padded[TAPS * 3..][..line].copy_from_slice(&from.px[yy as usize * line..][..line]);
                let mut beside: [&[f32]; ALL] = [&[]; ALL];
                for (k, beside) in beside.iter_mut().enumerate() {
                    *beside = &own.padded[k * 3..][..line];
                }
                summed(&beside, taps, &mut own.across[yy as usize % ALL]);
            }
        }
        own.next = last + 1;
        let mut about: [&[f32]; ALL] = [&dark; ALL];
        for (k, about) in about.iter_mut().enumerate() {
            let yy = first + k as isize;
            if yy >= 0 && (yy as usize) < h {
                *about = &own.across[yy as usize % ALL];
            }
        }
        summed(&about, &down, row);
    });
    Plane { w, h, px }
}

/// `coarse` (half the size) spread back over `fine` and added to it, each
/// fine pixel read between the four coarse ones about it.
fn add_doubled(context: &Context, coarse: &Plane, fine: &mut Plane) {
    /// Two rows spread along themselves, which ones they are, and a row with the dark
    /// beside it.
    struct Own {
        spread: [Vec<f32>; 2],
        of: [isize; 2],
        padded: Vec<f32>,
    }
    let line = coarse.w * 3;
    let floats = fine.w * 3;
    // (With a number to spare: pixels of three are read and written as four.)
    let own = || Own { spread: std::array::from_fn(|_| vec![0f32; 2 * line + 1]), of: [isize::MIN; 2], padded: vec![0f32; line + 7] };
    by_rows(context, &mut fine.px, floats, own, #[inline(always)] |own, y, row| {
        // Between which two rows it lies, and how far on: a quarter or three.
        let v = (y as f32 + 0.5) * 0.5 - 0.5;
        let y0 = v.floor();
        let fy = v - y0;
        let y0 = y0 as isize;
        for yy in [y0, y0 + 1] {
            let k = yy.rem_euclid(2) as usize;
            if own.of[k] == yy {
                continue;
            }
            own.of[k] = yy;
            if yy < 0 || yy as usize >= coarse.h {
                own.spread[k].fill(0.0);
                continue;
            }
            own.padded[3..][..line].copy_from_slice(&coarse.px[yy as usize * line..][..line]);
            // SAFETY: a pixel of three floats and one more read and written at a time,
            // within both; SSE is part of x86-64.
            unsafe {
                let (from, to) = (own.padded.as_ptr(), own.spread[k].as_mut_ptr());
                let (near, far) = (_mm_set1_ps(0.75), _mm_set1_ps(0.25));
                let (mut left, mut here) = (_mm_loadu_ps(from), _mm_loadu_ps(from.add(3)));
                for x in 0..coarse.w {
                    let right = _mm_loadu_ps(from.add(x * 3 + 6));
                    let most = _mm_mul_ps(here, near);
                    _mm_storeu_ps(to.add(x * 6), _mm_add_ps(_mm_mul_ps(left, far), most));
                    _mm_storeu_ps(to.add(x * 6 + 3), _mm_add_ps(most, _mm_mul_ps(right, far)));
                    (left, here) = (here, right);
                }
            }
        }
        let above = &own.spread[y0.rem_euclid(2) as usize][..floats];
        let below = &own.spread[(y0 + 1).rem_euclid(2) as usize][..floats];
        for ((o, a), b) in row.iter_mut().zip(above).zip(below) {
            *o += a * (1.0 - fy) + b * fy;
        }
    });
}

/// Each copy's share of the glow, the narrowest's the whole light: every
/// one the same at Falloff 50 % (light's own fall-off), each wider one up to
/// half as much again below it and down to half above, the widest coming in
/// by `last_part` so the glow grows smoothly with the Radius. A wider Radius
/// adds haze outside and leaves the glow inside it as it was.
fn shares(count: usize, falloff: f32, last_part: f32) -> Vec<f32> {
    let lean = if falloff < 0.5 { 0.5 - falloff } else { (0.5 - falloff) * 2.0 };
    let mut w: Vec<f32> = (0..count).map(|k| (k as f32 * lean).exp2()).collect();
    if let Some(last) = w.last_mut() {
        if count > 1 {
            *last *= last_part;
        }
    }
    w
}

pub(crate) unsafe extern "C" fn deep_glow_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let glow_only = value(v, DG_GLOW_ONLY, 0.0) >= 0.5;
    let radius = radius_of(v) * scale_of(&context) as f32;
    if !(radius > 0.0) && !glow_only {
        return 0;
    }
    let gain = clamp(value(v, DG_EXPOSURE, 0.0), -8.0, 8.0).exp2();
    let threshold = clamp(divided(v, DG_THRESHOLD, 0.0, 100.0), 0.0, 1.0);
    let softness = clamp(divided(v, DG_SOFTNESS, 25.0, 100.0), 0.0, 1.0);
    let falloff = clamp(divided(v, DG_FALLOFF, 50.0, 100.0), 0.0, 1.0);
    let tint = colour_at(v, DG_TINT, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let tint_amount = clamp(divided(v, DG_TINT_AMOUNT, 0.0, 100.0), 0.0, 1.0) * tint.a;
    let src = Pixels::new(pixels, stride);
    let (w0, h0) = (width as usize, height as usize);
    // The light: each pixel's colour as far as it is past the threshold
    // (premultiplied: a faint pixel gives faint light).
    let shine = |p: &[f32]| -> f32 {
        if !(p[3] > 0.0) {
            return 0.0;
        }
        let luma = (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) / p[3];
        if softness > 0.0 {
            smooth01((luma - threshold) / softness)
        } else if luma >= threshold {
            1.0
        } else {
            0.0
        }
    };
    let mut light = Plane { w: w0, h: h0, px: vec![0f32; w0 * h0 * 3] };
    by_rows(&context, &mut light.px, w0 * 3, || (), #[inline(always)] |_, y, row| {
        // SAFETY: row y of the host's picture, only read here.
        let p = unsafe { src.floats(y as i32, w0 * 4) };
        for (o, p) in row.chunks_exact_mut(3).zip(p.chunks_exact(4)) {
            let s = shine(p);
            o[0] = p[0] * s;
            o[1] = p[1] * s;
            o[2] = p[2] * s;
        }
    });
    // How many halvings the widest blur needs (in part: the last comes in
    // as the Radius grows toward it), no more than the picture allows.
    let widest = (radius / 3.0 / (OCTAVE_WIDTH * SIGMA)).max(1.0).log2();
    let room = ((w0.min(h0) as f32).max(1.0).log2() - 1.0).max(0.0).floor();
    let wanted = widest.min(room);
    let octaves = wanted.ceil() as usize;
    let last_part = if octaves == 0 { 1.0 } else { (wanted - (octaves as f32 - 1.0)).clamp(0.0, 1.0) };
    let share = shares(octaves + 1, falloff, last_part);
    let mut taps = [0f32; 2 * TAPS + 1];
    let mut total = 0.0;
    for (k, t) in taps.iter_mut().enumerate() {
        let d = k as f32 - TAPS as f32;
        *t = (-d * d / (2.0 * SIGMA * SIGMA)).exp();
        total += *t;
    }
    for t in &mut taps {
        *t /= total;
    }
    // The copies, each half the one before; then from the widest in, each
    // blurred, given its share and the wider ones spread back over it.
    let mut copies = vec![light];
    for _ in 0..octaves {
        let next = halved(&context, copies.last().expect("the light"));
        copies.push(next);
    }
    let mut glow: Option<Plane> = None;
    for (k, copy) in copies.iter().enumerate().rev() {
        let mut here = blurred(&context, copy, &taps, share[k]);
        if let Some(wider) = &glow {
            add_doubled(&context, wider, &mut here);
        }
        glow = Some(here);
    }
    let Some(glow) = glow else { return 0 };
    let tint = [tint.r, tint.g, tint.b];
    each_row(src, width, height, &context, #[inline(always)] |y, p| {
        let g = &glow.px[y as usize * w0 * 3..(y as usize + 1) * w0 * 3];
        for (p, g) in p.chunks_exact_mut(4).zip(g.chunks_exact(3)) {
            let mut c = [g[0] * gain, g[1] * gain, g[2] * gain];
            if tint_amount > 0.0 {
                let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                for i in 0..3 {
                    c[i] += (luma * tint[i] - c[i]) * tint_amount;
                }
            }
            let a = min(1.0, max(c[0], max(c[1], c[2])).max(0.0));
            if glow_only {
                p[..3].copy_from_slice(&c);
                p[3] = a;
            } else {
                for i in 0..3 {
                    p[i] += c[i];
                }
                p[3] += a * (1.0 - p[3]);
            }
        }
    });
    0
}

pub(crate) static DEEP_GLOW_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    number(c"radius", c"Radius", 0.0, 2000.0, 200.0, 1.0, Some(c" px"), None),
    number(c"exposure", c"Exposure", -8.0, 8.0, 0.0, 0.1, None, None),
    number(c"threshold", c"Threshold", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Threshold Softness", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"falloff", c"Falloff", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    color(c"tint", c"Tint", 1.0, 1.0, 1.0, 1.0),
    number(c"tintAmount", c"Tint Amount", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"glowOnly", c"Glow Only", false, None),
]);
pub(crate) static DEEP_GLOW_HELP: Shared<[*const c_char; 8]> = Shared([
    c"How far the glow reaches, in layer pixels: a hot core always, a wider haze the larger this is".as_ptr(),
    c"How bright the glow is, in stops: each one up doubles it. Nothing is clipped, so a strong glow burns toward white".as_ptr(),
    c"How bright a part must be to glow: at 0 % the whole layer glows, higher only its brightest parts".as_ptr(),
    c"How gently parts just past the Threshold start to glow; 0 % switches them on at once".as_ptr(),
    c"How the glow fades: 50 % as light does, lower for a wider, flatter haze, higher for a tighter glow round a bright core".as_ptr(),
    c"The colour the glow is turned toward by Tint Amount".as_ptr(),
    c"How far the glow takes on the Tint; 0 % keeps the colours of the light it comes from".as_ptr(),
    c"Show only the glow, on clear, to lay over something else".as_ptr(),
]);

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c
    }

    /// One white pixel in the middle of a clear picture, its glow alone.
    fn dot_glow(size: usize, values: &[f32]) -> Vec<f32> {
        let mut px = vec![0f32; size * size * 4];
        let middle = (size / 2 * size + size / 2) * 4;
        px[middle..middle + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
        let c = context();
        let failed = unsafe { deep_glow_process(px.as_mut_ptr().cast(), size as i32, size as i32, (size * 16) as i32, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(failed, 0);
        px
    }

    fn values(radius: f32, falloff: f32) -> Vec<f32> {
        vec![radius, 0.0, 0.0, 0.0, falloff, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0]
    }

    /// Each blur gives back the light it was made of, spread out: a quarter
    /// as bright twice as far, as light fades, at Falloff 50 %.
    #[test]
    fn a_deep_glow_keeps_the_light_and_fades_as_light_does() {
        let size = 257;
        let glow = dot_glow(size, &values(120.0, 50.0));
        let total: f32 = glow.chunks_exact(4).map(|p| p[1]).sum();
        // Radius 120: four halvings and most of a fifth (120 / 3 / 1.38 is
        // 2 to the 4.86), each copy the whole light.
        let shared: f32 = shares(6, 0.5, 0.86).iter().sum();
        assert!((total / shared - 1.0).abs() < 0.03, "the glow's light {total} of {shared}");
        let at = |dx: usize| glow[(size / 2 * size + size / 2 + dx) * 4 + 1];
        for dx in [0, 1, 2, 4, 8, 16, 32] {
            assert!(at(dx) > at(dx * 2 + 1), "brighter nearer: {dx}");
        }
        for dx in [4usize, 8, 16] {
            let ratio = at(2 * dx) / at(dx);
            assert!((0.12..0.45).contains(&ratio), "twice as far at {dx}: {ratio}");
        }
    }

    /// A larger Radius widens the glow a little at a time, with no jump, and
    /// leaves its core as it was.
    #[test]
    fn a_deep_glow_grows_smoothly_with_its_radius() {
        let size = 129;
        let middle = (size / 2 * size + size / 2) * 4 + 1;
        let mut last: Option<Vec<f32>> = None;
        for r in [40.0, 44.0, 48.0, 52.0, 56.0, 64.0, 72.0] {
            let glow = dot_glow(size, &values(r, 50.0));
            if let Some(before) = &last {
                let most = glow.iter().zip(before).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                assert!(most < 0.02, "radius {r}: {most}");
                assert!(glow[middle] >= before[middle] && glow[middle] < before[middle] * 1.02, "the core at radius {r}");
            }
            last = Some(glow);
        }
    }

    /// A lower Falloff spreads more of the light far out.
    #[test]
    fn a_deep_glows_falloff_moves_its_light_outward() {
        let size = 257;
        let far = |falloff: f32| {
            let glow = dot_glow(size, &values(120.0, falloff));
            glow[(size / 2 * size + size / 2 + 40) * 4 + 1]
        };
        assert!(far(20.0) > far(50.0) && far(50.0) > far(80.0));
    }
}
