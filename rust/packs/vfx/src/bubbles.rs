// ---- Soap Bubbles ------------------------------------------------------------------------
// Soap bubbles drifting through the layer's box. Each is blown -- anywhere in
// the box, from beyond its bottom, or from a Point, shot out along Direction
// and slowing in the air -- carried up by Rise Speed and across by the Wind,
// swaying from side to side and jiggling out of round as it goes. After its
// Life it pops, the film tearing open from one side and flicking off a spray
// of droplets, or fades; and another is blown in its place. Bubbles not blown
// from a Point that float out of the box come back in on its far side.
//
// The film shows a thin film's colours (Iridescence): the light it reflects
// from its two faces adds up or cancels by wavelength as it thickens, so the
// colours band with its thickness -- thinnest at the top, where the soap
// drains away, and swirling with time (Swirl Speed). It reflects most where it
// is seen edge on, so a bubble is nearly clear in the middle with a bright,
// coloured rim (Rim), and it catches the light as two highlights, the larger
// toward Light Angle. Where every bubble is follows from the values and the
// time alone, and each pixel from where it lies, so any frame comes out the
// same on its own and the host may hand the picture over a strip at a time;
// nothing is drawn outside the box.
use super::*;
use std::sync::OnceLock;

const SB_FROM: usize = 0;
const SB_AMOUNT: usize = 1;
const SB_POINT: usize = 2;
const SB_DIRECTION: usize = SB_POINT + 2;
const SB_SPREAD: usize = SB_DIRECTION + 1;
const SB_BLOW: usize = SB_SPREAD + 1;
const SB_SIZE: usize = SB_BLOW + 1;
const SB_VARIATION: usize = SB_SIZE + 1;
const SB_LIFE: usize = SB_VARIATION + 1;
const SB_RISE: usize = SB_LIFE + 1;
const SB_WIND: usize = SB_RISE + 1;
const SB_SWAY: usize = SB_WIND + 1;
const SB_JIGGLE: usize = SB_SWAY + 1;
const SB_IRIDESCENCE: usize = SB_JIGGLE + 1;
const SB_SWIRL: usize = SB_IRIDESCENCE + 1;
const SB_RIM: usize = SB_SWIRL + 1;
const SB_HIGHLIGHT: usize = SB_RIM + 1;
const SB_LIGHT: usize = SB_HIGHLIGHT + 1;
const SB_OPACITY: usize = SB_LIGHT + 1;
const SB_POP: usize = SB_OPACITY + 1;
const SB_SEED: usize = SB_POP + 1;
const SB_ALONE: usize = SB_SEED + 1;
// The controls' own places, the groups counted, for bubble_controls().
const SBP_POINT: i32 = 2;
const SBP_DIRECTION: i32 = 3;
const SBP_SPREAD: i32 = 4;
const SBP_BLOW: i32 = 5;
const SBP_SWIRL: i32 = 17;
const SBP_LIGHT: i32 = 20;
const BUBBLE_DROPLETS: usize = 9;
/// One bubble at the moment drawn.
#[derive(Clone, Copy)]
struct Bubble {
    x: f64, // its middle, in raster pixels
    y: f64,
    radius: f32, // round, before it jiggles
    a: f32, // its jiggled half axes, and how they are turned
    b: f32,
    turn_cos: f32,
    turn_sin: f32,
    fade: f32,   // how much of it shows
    drain: f32,  // how far through its life: the top's film thins
    swirl_a: f32, // the film's swirl, by now
    swirl_b: f32,
    tear: f32, // popping: 0 whole, 1 gone
    hole_x: f32, // where the film tears, on the unit disc
    hole_y: f32,
    drops: [[f32; 3]; BUBBLE_DROPLETS], // popping: each droplet's place from the middle and its radius
    id: u32,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
pub(crate) unsafe extern "C" fn bubble_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, SB_ALONE, 0.0) > 0.5 {
        return 0;
    }
    i32::from(whole(v, SB_AMOUNT, 30) <= 0 || divided(v, SB_OPACITY, 100.0, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn bubble_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(v, SB_AMOUNT, 30) > 0 && divided(v, SB_OPACITY, 100.0, 100.0) > 0.0)
}
pub(crate) unsafe extern "C" fn bubble_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let point = whole(v, SB_FROM, 0) == 2;
    match parameter {
        SBP_POINT | SBP_DIRECTION | SBP_SPREAD | SBP_BLOW => {
            if point {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        SBP_SWIRL => {
            if divided(v, SB_IRIDESCENCE, 80.0, 100.0) <= 0.0 {
                WFX_CONTROL_DIMMED
            } else {
                0
            }
        }
        SBP_LIGHT => {
            if divided(v, SB_HIGHLIGHT, 80.0, 100.0) <= 0.0 {
                WFX_CONTROL_DIMMED
            } else {
                0
            }
        }
        _ => 0,
    }
}
/// A soap film's colour by the way the light goes through it and back -- twice
/// its thickness times its index, at the angle it is seen -- from 0 to 3000 nm:
/// each channel the mean over a band of wavelengths of sin^2 of the phase
/// between the two faces' reflections, so the colours wash out as the film
/// thickens, as they do, and a film thinner than the light is black.
struct FilmColours {
    rgb: Vec<[f32; 3]>,
}
const FILM_STEPS: i32 = 1024;
const FILM_LONGEST: f64 = 3000.0;
impl FilmColours {
    fn new() -> FilmColours {
        let middles = [620.0f64, 540.0, 460.0];
        let mut rgb = vec![[0.0f32; 3]; FILM_STEPS as usize + 2];
        for i in 0..=FILM_STEPS + 1 {
            let path = FILM_LONGEST * f64::from(min(i, FILM_STEPS)) / f64::from(FILM_STEPS);
            for c in 0..3 {
                let mut sum = 0.0f64;
                for k in -3..=3 {
                    let s = (PI * path / (middles[c] + 15.0 * f64::from(k))).sin();
                    sum += s * s;
                }
                rgb[i as usize][c] = (sum / 7.0) as f32;
            }
        }
        FilmColours { rgb }
    }
    fn at(&self, path: f32, out: &mut [f32; 3]) {
        let t = clamp(path * (f64::from(FILM_STEPS) / FILM_LONGEST) as f32, 0.0, FILM_STEPS as f32);
        // On purpose: a number that is not one gives the thinnest film, where C++ would index at random.
        let i = if t.is_nan() { 0 } else { trunc_i32(t) as usize };
        let f = if t.is_nan() { 0.0 } else { t - i as f32 };
        for c in 0..3 {
            out[c] = self.rgb[i][c] + (self.rgb[i + 1][c] - self.rgb[i][c]) * f;
        }
    }
}
fn film_colours() -> &'static FilmColours {
    static TABLE: OnceLock<FilmColours> = OnceLock::new();
    TABLE.get_or_init(FilmColours::new)
}
fn bubble_list(v: &[f32], context: &Context, area: &Rect) -> Vec<Bubble> {
    let mut bubbles: Vec<Bubble> = Vec::new();
    let amount = clamp(whole(v, SB_AMOUNT, 30), 0, 5000);
    let opacity = clamp(divided(v, SB_OPACITY, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0 || opacity <= 0.0 || area.w < 1.0 || area.h < 1.0 {
        return bubbles;
    }
    let scale = scale_of(context);
    let from = clamp(whole(v, SB_FROM, 0), 0, 2);
    let point_x = area.x + f64::from(value(v, SB_POINT, 50.0)) / 100.0 * area.w;
    let point_y = area.y + f64::from(value(v, SB_POINT + 1, 80.0)) / 100.0 * area.h;
    let direction = f64::from(value(v, SB_DIRECTION, 30.0)) * PI / 180.0;
    let spread = clamp(f64::from(value(v, SB_SPREAD, 40.0)), 0.0, 360.0) * PI / 180.0;
    let blow = clamp(f64::from(value(v, SB_BLOW, 250.0)), 0.0, 10000.0) * scale;
    let size = clamp(f64::from(value(v, SB_SIZE, 60.0)), 1.0, 4000.0) * scale;
    let variation = f64::from(clamp(divided(v, SB_VARIATION, 50.0, 100.0), 0.0, 1.0));
    let life = clamp(f64::from(value(v, SB_LIFE, 5.0)), 0.2, 600.0);
    let rise = clamp(f64::from(value(v, SB_RISE, 70.0)), -10000.0, 10000.0) * scale;
    let wind = clamp(f64::from(value(v, SB_WIND, 0.0)), -10000.0, 10000.0) * scale;
    let sway = clamp(f64::from(value(v, SB_SWAY, 14.0)), 0.0, 5000.0) * scale;
    let jiggle = f64::from(clamp(divided(v, SB_JIGGLE, 35.0, 100.0), 0.0, 1.0));
    let swirl = clamp(f64::from(value(v, SB_SWIRL, 1.0)), 0.0, 20.0);
    let pop = value(v, SB_POP, 1.0) > 0.5;
    let seed = scramble((max(0, whole(v, SB_SEED, 1)) as u32).wrapping_mul(4513).wrapping_add(29));
    let seconds = context.seconds;
    bubbles.reserve(amount as usize);
    for i in 0..amount {
        let slot = i as u32;
        // Each slot blows a bubble every life of its own, from a moment of its own.
        let lasts = life * (0.75 + 0.5 * f64::from(hashed(seed, slot, 1)));
        let shifted = seconds + f64::from(hashed(seed, slot, 2)) * lasts;
        let round = (shifted / lasts).floor();
        let age = clamp(shifted - round * lasts, 0.0, lasts);
        // From a Point, nothing was blown before the layer began.
        if from == 2 && seconds - age < -1e-9 {
            continue;
        }
        let id = scramble(slot.wrapping_mul(0x9E3779B1) ^ (trunc_f64_i32(clamp(round, -2e9, 2e9)) as u32).wrapping_mul(0x85EBCA77).wrapping_add(0x27D4EB2F));
        let pick = |k: u32| f64::from(hashed(seed, id, k));
        let radius = max(0.75, size / 2.0 * (1.0 - variation * pick(3)));
        let (mut x, mut y);
        if from == 0 {
            x = area.x + pick(4) * area.w;
            y = area.y + pick(5) * area.h;
        } else if from == 1 {
            // From beyond the edge the bubbles rise from: the bottom, or the top if they sink.
            x = area.x + pick(4) * area.w;
            y = if rise >= 0.0 { area.y + area.h + radius + 2.0 } else { area.y - radius - 2.0 };
        } else {
            x = point_x + (pick(4) - 0.5) * radius * 0.4;
            y = point_y + (pick(5) - 0.5) * radius * 0.4;
            // Shot out along Direction (0 up, 90 the right), slowing in the air.
            let way = direction + (pick(6) - 0.5) * spread;
            let speed = blow * (0.6 + 0.4 * pick(7));
            let travelled = speed * (1.0 - (-1.6 * age).exp()) / 1.6;
            x += way.sin() * travelled;
            y -= way.cos() * travelled;
        }
        x += wind * (0.8 + 0.4 * pick(9)) * age;
        y -= rise * (0.75 + 0.5 * pick(8)) * age;
        x += sway * (0.6 + 0.4 * pick(12)) * (2.0 * PI * (0.3 + 0.35 * pick(10)) * age + 2.0 * PI * pick(11)).sin();
        if from != 2 {
            // Carried out of the box, it comes back in on the far side, as weather
            // does, so a long Life never empties the box: it goes and comes back
            // wholly out of sight.
            let pad_x = radius + sway + 4.0;
            let pad_y = radius + 4.0;
            x = area.x - pad_x + wrapped(x - (area.x - pad_x), area.w + 2.0 * pad_x);
            y = area.y - pad_y + wrapped(y - (area.y - pad_y), area.h + 2.0 * pad_y);
        }
        // Blown up from small at a point; elsewhere it swells into view.
        let grow = min(0.3, 0.25 * lasts);
        let grown = star_ease(age / grow);
        let b_radius = (radius * (if from == 2 { 0.15 + 0.85 * grown } else { 0.55 + 0.45 * grown })) as f32;
        let mut b_fade = (if from == 2 { min(1.0, 3.0 * grown) } else { grown }) as f32;
        let mut b_tear = 0.0f32;
        let left_over = lasts - age;
        if pop {
            let popping = min(0.16, 0.35 * lasts);
            if left_over < popping {
                b_tear = (1.0 - left_over / popping) as f32;
            }
        } else {
            let fading = min(0.5, 0.3 * lasts);
            if left_over < fading {
                b_fade *= star_ease(left_over / fading) as f32;
            }
        }
        // Jiggling: squeezed along an axis that turns slowly, as much as it is stretched across it.
        let squeeze = jiggle * 0.14 * (2.0 * PI * (1.3 + 1.2 * pick(13)) * age + 2.0 * PI * pick(14)).sin();
        let turn = 2.0 * PI * pick(15) + 0.5 * age;
        let hole = 2.0 * PI * pick(17);
        let b_a = (f64::from(b_radius) * (1.0 + squeeze)) as f32;
        let b_b = (f64::from(b_radius) / (1.0 + squeeze)) as f32;
        let mut b = Bubble {
            x,
            y,
            radius: b_radius,
            a: b_a,
            b: b_b,
            turn_cos: turn.cos() as f32,
            turn_sin: turn.sin() as f32,
            fade: b_fade,
            drain: (age / lasts) as f32,
            swirl_a: ((swirl * age * 1.3) % (2.0 * PI) + 2.0 * PI * pick(18)) as f32,
            swirl_b: ((swirl * age * 0.8) % (2.0 * PI) + 2.0 * PI * pick(19)) as f32,
            tear: b_tear,
            hole_x: (0.8 * hole.cos()) as f32,
            hole_y: (0.8 * hole.sin()) as f32,
            drops: [[0.0; 3]; BUBBLE_DROPLETS],
            id,
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let mut reach = f64::from(max(b.a, b.b)) + 2.0;
        if b.tear > 0.0 {
            // The droplets fly out, most of them from the side that tore, and fall a little.
            for j in 0..BUBBLE_DROPLETS {
                let k = 30 + j as u32 * 3;
                let way = hole + (pick(k) - 0.5) * 3.2;
                let far = f64::from(b.radius) * (1.0 + (1.1 + 1.3 * pick(k + 1)) * f64::from(b.tear));
                b.drops[j][0] = (way.cos() * far) as f32;
                b.drops[j][1] = (way.sin() * far + 0.6 * f64::from(b.radius) * f64::from(b.tear) * f64::from(b.tear)) as f32;
                b.drops[j][2] = max(0.6, f64::from(b.radius) * (0.03 + 0.03 * pick(k + 2))) as f32;
                reach = max(reach, f64::from(b.drops[j][0]).hypot(f64::from(b.drops[j][1])) + f64::from(b.drops[j][2]) + 2.0);
            }
        }
        b.left = x - reach;
        b.right = x + reach;
        b.top = y - reach;
        b.bottom = y + reach;
        if b.right < area.x || b.left > area.x + area.w || b.bottom < area.y || b.top > area.y + area.h || b.fade <= 0.0 {
            continue;
        }
        bubbles.push(b);
    }
    // The small ones, as the far ones, first: the near ones go over them.
    bubbles.sort_by(|p, q| {
        if p.radius != q.radius {
            p.radius.partial_cmp(&q.radius).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            p.id.cmp(&q.id)
        }
    });
    bubbles
}
pub(crate) unsafe extern "C" fn bubble_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let alone = value(v, SB_ALONE, 0.0) > 0.5;
    let area = box_of(&context, width, height);
    let bubbles = bubble_list(v, &context, &area);
    if bubbles.is_empty() && !alone {
        return 0;
    }
    let opacity = clamp(divided(v, SB_OPACITY, 100.0, 100.0), 0.0, 1.0);
    let iridescence = clamp(divided(v, SB_IRIDESCENCE, 80.0, 100.0), 0.0, 1.0);
    let rim = clamp(divided(v, SB_RIM, 70.0, 100.0), 0.0, 1.0);
    let highlight = clamp(divided(v, SB_HIGHLIGHT, 80.0, 100.0), 0.0, 1.0);
    let light = f64::from(value(v, SB_LIGHT, 315.0)) * PI / 180.0;
    let light_x = light.sin() as f32;
    let light_y = (-light.cos()) as f32;
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let (box_left, box_top, box_right, box_bottom) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let film = film_colours();
    let white = Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        if alone {
            // SAFETY: these rows are this worker's alone.
            unsafe { clear_rows(&rows, width, begin, end) };
        }
        let top = f64::from(place.y + begin);
        let bottom = f64::from(place.y + end);
        for b in &bubbles {
            if b.bottom < top || b.top > bottom {
                continue;
            }
            let y0 = max(begin, trunc_f64_i32(max(b.top, box_top).floor()) - place.y);
            let y1 = min(end - 1, trunc_f64_i32(min(b.bottom, box_bottom).ceil()) - place.y);
            let x0 = max(0, trunc_f64_i32(max(b.left, box_left).floor()) - place.x);
            let x1 = min(width - 1, trunc_f64_i32(min(b.right, box_right).ceil()) - place.x);
            let narrow = min(b.a, b.b);
            let shows = opacity * b.fade;
            // The film's edge as far out as it reaches, on the unit disc.
            let outer = (1.0 + 1.0 / narrow) * (1.0 + 1.0 / narrow);
            let open = b.tear * 2.4;
            for y in y0..=y1 {
                let py = f64::from(place.y + y) + 0.5;
                if py < box_top || py > box_bottom {
                    continue;
                }
                // SAFETY: row y of the picture, this worker's alone.
                let p = unsafe { rows.floats(y, w * 4) };
                for x in x0..=x1 {
                    let px = f64::from(place.x + x) + 0.5;
                    if px < box_left || px > box_right {
                        continue;
                    }
                    let d = &mut p[x as usize * 4..x as usize * 4 + 4];
                    let dx = (px - b.x) as f32;
                    let dy = (py - b.y) as f32;
                    // Into the jiggle's frame, onto the unit disc there, and back.
                    let ru = (dx * b.turn_cos + dy * b.turn_sin) / b.a;
                    let rv = (dy * b.turn_cos - dx * b.turn_sin) / b.b;
                    let qx = ru * b.turn_cos - rv * b.turn_sin;
                    let qy = ru * b.turn_sin + rv * b.turn_cos;
                    let rho2 = qx * qx + qy * qy;
                    if rho2 >= outer || b.tear >= 1.0 {
                        continue;
                    }
                    let rho = rho2.sqrt();
                    let mut cover = clamp((1.0 - rho) * narrow + 0.5, 0.0, 1.0);
                    // Popping: the film gone within the widening tear, its torn edge
                    // rolling up into a bright rim a few pixels wide.
                    let mut curl = 0.0f32;
                    if open > 0.0 {
                        let past = ((qx - b.hole_x).hypot(qy - b.hole_y) - open) * narrow;
                        cover *= clamp(past + 0.5, 0.0, 1.0);
                        if past < 3.0 {
                            curl = (1.0 - max(0.0, past) / 3.0) * (1.0 - max(0.0, past) / 3.0) * 0.7;
                        }
                    }
                    if cover <= 0.0 {
                        continue;
                    }
                    let z = max(0.0, 1.0 - rho2).sqrt();
                    // The film's thickness: thin at the top, the more so as the soap drains, swirling.
                    let mut thick = 150.0 + 620.0 * (0.5 + 0.5 * qy);
                    if qy < 0.0 {
                        thick *= 1.0 + 0.6 * b.drain * qy;
                    }
                    let warp = qx + 0.35 * (3.0 * qy + b.swirl_a).sin();
                    thick = max(0.0, thick + 130.0 * (3.3 * warp + 2.2 * qy * qy + b.swirl_b).sin());
                    // Seen at a slant the light goes a shorter way through it (index 1.33).
                    let through = max(0.0, 1.0 - (1.0 - z * z) / 1.7689).sqrt();
                    let mut tint = [0.0f32; 3];
                    film.at(2.66 * thick * through, &mut tint);
                    // What the film reflects: the room's light, taken as half white and
                    // half what is behind it, so over a bright sky it reflects sky and
                    // stays clear, and over the dark it still shows -- coloured by the
                    // film, twice its share where its faces' reflections add up.
                    let behind_alpha = d[3];
                    let keep = if behind_alpha > 1e-4 { 0.45 / behind_alpha } else { 0.0 };
                    let colour = Colour {
                        r: min(1.0, (0.55 + d[0] * keep) * (1.0 + (2.0 * tint[0] - 1.0) * iridescence)),
                        g: min(1.0, (0.55 + d[1] * keep) * (1.0 + (2.0 * tint[1] - 1.0) * iridescence)),
                        b: min(1.0, (0.55 + d[2] * keep) * (1.0 + (2.0 * tint[2] - 1.0) * iridescence)),
                        a: 1.0,
                    };
                    // Most reflected where the film is seen edge on.
                    let edge = 1.0 - z;
                    let reflect = rim * (0.06 + 0.94 * edge * edge * edge.sqrt()) + 0.04;
                    lay_over(d, &colour, min(1.0, reflect) * shows * cover);
                    if curl > 0.0 {
                        lay_over(d, &colour, curl * shows * cover);
                    }
                    if highlight > 0.0 {
                        // A window of light toward Light Angle, and a smaller one across from it.
                        let h1 = (qx - 0.46 * light_x).hypot(qy - 0.46 * light_y) / 0.24;
                        let h2 = (qx + 0.6 * light_x).hypot(qy + 0.6 * light_y) / 0.12;
                        let mut spot = 0.0f32;
                        if h1 < 1.0 {
                            spot += (1.0 - h1 * h1) * (1.0 - h1 * h1);
                        }
                        if h2 < 1.0 {
                            spot += 0.55 * (1.0 - h2 * h2) * (1.0 - h2 * h2);
                        }
                        if spot > 0.0 {
                            lay_over(d, &white, min(1.0, spot) * highlight * shows * cover);
                        }
                    }
                }
            }
            // The droplets of a bursting bubble, each a small bright dot.
            if b.tear > 0.0 {
                let glint = (1.0 - b.tear) * 0.9 * opacity;
                for j in 0..BUBBLE_DROPLETS {
                    let cx = b.x + f64::from(b.drops[j][0]);
                    let cy = b.y + f64::from(b.drops[j][1]);
                    let size = b.drops[j][2];
                    let dy0 = max(y0, trunc_f64_i32((cy - f64::from(size) - 1.0).floor()) - place.y);
                    let dy1 = min(y1, trunc_f64_i32((cy + f64::from(size) + 1.0).ceil()) - place.y);
                    let dx0 = max(x0, trunc_f64_i32((cx - f64::from(size) - 1.0).floor()) - place.x);
                    let dx1 = min(x1, trunc_f64_i32((cx + f64::from(size) + 1.0).ceil()) - place.x);
                    for y in dy0..=dy1 {
                        let py = f64::from(place.y + y) + 0.5;
                        if py < box_top || py > box_bottom {
                            continue;
                        }
                        // SAFETY: row y of the picture, this worker's alone.
                        let p = unsafe { rows.floats(y, w * 4) };
                        for x in dx0..=dx1 {
                            let px = f64::from(place.x + x) + 0.5;
                            if px < box_left || px > box_right {
                                continue;
                            }
                            let cover = clamp(size + 0.5 - (px - cx).hypot(py - cy) as f32, 0.0, 1.0);
                            if cover > 0.0 {
                                lay_over(&mut p[x as usize * 4..x as usize * 4 + 4], &white, cover * glint);
                            }
                        }
                    }
                }
            }
        }
    });
    0
}
pub(crate) static BUBBLE_PARAMETERS: Shared<[Parameter; 26]> = Shared([
    choice(c"from", c"Blown From", c"Anywhere\nBelow\nA Point", 3, 0),
    number(c"amount", c"Bubbles", 0.0, 5000.0, 30.0, 1.0, None, None),
    point(c"point", c"Point", 50.0, 80.0, None),
    angle(c"direction", c"Direction", 30.0, None),
    number(c"spread", c"Spread", 0.0, 360.0, 40.0, 1.0, Some(c"°"), None),
    number(c"blow", c"Blow Speed", 0.0, 10000.0, 250.0, 1.0, Some(c" px/s"), None),
    group(c"Motion", false),
    number(c"size", c"Size", 1.0, 4000.0, 60.0, 0.5, Some(c" px"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"life", c"Life", 0.2, 600.0, 5.0, 0.1, Some(c" s"), None),
    number(c"rise", c"Rise Speed", -10000.0, 10000.0, 70.0, 1.0, Some(c" px/s"), None),
    number(c"wind", c"Wind", -10000.0, 10000.0, 0.0, 1.0, Some(c" px/s"), None),
    number(c"sway", c"Sway", 0.0, 5000.0, 14.0, 1.0, Some(c" px"), None),
    number(c"jiggle", c"Jiggle", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Film", false),
    number(c"iridescence", c"Iridescence", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    number(c"swirl", c"Swirl Speed", 0.0, 20.0, 1.0, 0.05, None, None),
    number(c"rim", c"Rim", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    angle(c"lightAngle", c"Light Angle", 315.0, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    toggle(c"pop", c"Pop at End", true, None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Bubbles Alone", false, None),
]);

pub(crate) static BUBBLE_HELP: Shared<[*const c_char; 26]> = Shared([
    c"Where the bubbles are blown: anywhere in the layer, from beyond its bottom edge to rise through it, or from Point".as_ptr(),
    c"How many bubbles there are at once".as_ptr(),
    c"Where the bubbles are blown from".as_ptr(),
    c"Which way they are blown: 0 up, 90 to the right".as_ptr(),
    c"How far either side of Direction they may go".as_ptr(),
    c"How fast they leave the Point; the air slows them".as_ptr(),
    std::ptr::null(),
    c"How wide the largest bubbles are, in layer pixels".as_ptr(),
    c"How much smaller some bubbles are than others".as_ptr(),
    c"How long each bubble lasts before it pops, in seconds; each lasts a little more or less".as_ptr(),
    c"How fast the bubbles float up, in layer pixels a second. Below nought they sink".as_ptr(),
    c"How fast the bubbles drift sideways: above nought to the right".as_ptr(),
    c"How far each bubble sways from side to side as it floats".as_ptr(),
    c"How much the bubbles wobble out of round".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How much the film shows a soap film's colours; at nought it is clear and white".as_ptr(),
    c"How fast the colours swirl over the film".as_ptr(),
    c"How bright the film is round its edge, where it is seen edge on".as_ptr(),
    c"How bright the light's reflections on each bubble are".as_ptr(),
    c"Where the light comes from: 0 above, 90 the right".as_ptr(),
    c"How much the bubbles show".as_ptr(),
    std::ptr::null(),
    c"Each bubble bursts at the end of its life, with a spray of droplets; off, it fades away".as_ptr(),
    c"Another number, other bubbles".as_ptr(),
    c"Leaves the bubbles on their own, with the layer's picture taken away: a layer of bubbles to lay over others".as_ptr(),
]);

