// ---- Constellation ----------------------------------------------------------------------
// Points drifting in a slowly turning cloud, each joined by a fine line to every
// other within Link Distance. The light is added up apart from the picture and
// laid over, under or instead of it; dots and lines are drawn a tile at a time.
use super::*;
use wavy_sdk::{max_list, trunc_f64_i32, SoundRequest};

const CN_COUNT: usize = 0;
const CN_PLACE: usize = 1;
const CN_DEPTH: usize = 2;
const CN_DRIFT: usize = 3;
const CN_TURN: usize = 4;
const CN_TILT: usize = 5;
const CN_PERSPECTIVE: usize = 6;
const CN_LINK: usize = 7;
const CN_LINE_WIDTH: usize = 8;
const CN_LINE_STRENGTH: usize = 9;
const CN_DOT_SIZE: usize = 10;
const CN_DOT_STRENGTH: usize = 11;
const CN_COLOUR: usize = 12;
const CN_FAR_COLOUR: usize = CN_COLOUR + 4;
const CN_PULSE: usize = CN_FAR_COLOUR + 4;
const CN_BLEND: usize = 21;
const CN_SEED: usize = 22;
const CN_ADD: i32 = 0;
const CN_SCREEN: i32 = 1;
const CN_BEHIND: i32 = 2;
const CN_ALONE: i32 = 3;
const SOUND_LEVEL: i32 = 2;

pub(crate) unsafe extern "C" fn constellation_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        clamp(whole(v, CN_BLEND, CN_ADD), 0, 3) != CN_ALONE
            && !(clamp(value(v, CN_LINE_STRENGTH, 70.0), 0.0, 400.0) > 0.0)
            && !(clamp(value(v, CN_DOT_STRENGTH, 100.0), 0.0, 400.0) > 0.0),
    )
}
pub(crate) unsafe extern "C" fn constellation_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        clamp(value(v, CN_DRIFT, 25.0), 0.0, 1000.0) > 0.0
            || clamp(value(v, CN_TURN, 8.0), -360.0, 360.0) != 0.0
            || clamp(value(v, CN_PULSE, 0.0), 0.0, 400.0) > 0.0,
    )
}
/// Room past the box for a point wandering out of it.
pub(crate) unsafe extern "C" fn constellation_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    let v = values(v, n);
    let drift = clamp(f64::from(value(v, CN_DRIFT, 25.0)), 0.0, 1000.0);
    let marks = clamp(f64::from(value(v, CN_DOT_SIZE, 4.0)), 0.0, 60.0) + clamp(f64::from(value(v, CN_LINE_WIDTH, 1.2)), 0.0, 20.0);
    min(2000.0, (4.0 * drift + marks + 8.0) * (if scale > 0.0 { scale } else { 1.0 }))
}
/// A dot (a == b) or a line from a to b, `half` its half width, its colour at
/// each end already times its strength, and the pixels it can touch.
struct Mark {
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    half: f32,
    ca: [f32; 3],
    cb: [f32; 3],
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
/// How much of the pixel centred on (x, y) the mark covers, and how far along
/// it the nearest point lies.
#[inline(always)]
fn cover_of(m: &Mark, x: f32, y: f32) -> (f32, f32) {
    let (dx, dy) = (m.bx - m.ax, m.by - m.ay);
    let l2 = dx * dx + dy * dy;
    let along = if l2 > 1e-12 { clamp(((x - m.ax) * dx + (y - m.ay) * dy) / l2, 0.0, 1.0) } else { 0.0 };
    let (ex, ey) = (x - (m.ax + dx * along), y - (m.ay + dy * along));
    let d = (ex * ex + ey * ey).sqrt();
    let width = 2.0 * m.half;
    if width >= 1.0 {
        return (clamp(m.half + 0.5 - d, 0.0, 1.0), along);
    }
    (width * max(0.0, 1.0 - d), along)
}
struct Star {
    x: f64,
    y: f64,
    z: f64,
    sx: f64,
    sy: f64,
    s: f64,
    c: [f32; 3],
    shown: bool,
}
const CN_TILE: i32 = 32;
const MOST_LINKS: usize = 60000;
pub(crate) unsafe extern "C" fn constellation_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let blend = clamp(whole(v, CN_BLEND, CN_ADD), 0, 3);
    let area = box_of(&context, width, height);
    if area.w < 1.0 || area.h < 1.0 {
        return 0;
    }
    let scale = scale_of(&context);
    let seconds = context.seconds;
    // The Main's sound, 0..1, swelling the marks.
    let mut loud = 0.0f32;
    let pulse = clamp(value(v, CN_PULSE, 0.0), 0.0, 400.0) / 100.0;
    if pulse > 0.0 {
        if let Some(sound) = context.sound {
            let request = SoundRequest {
                struct_size: std::mem::size_of::<SoundRequest>() as u32,
                kind: SOUND_LEVEL,
                layer: -1,
                reserved: 0,
                offset: 0.0,
                span: 0.05,
                low_hz: 0.0,
                high_hz: 0.0,
                range: 48.0,
                tilt: 0.0,
                fall: 0.0,
            };
            let mut level = 0.0f32;
            if sound(raw, &request, &mut level, 1) > 0 && level.is_finite() {
                loud = clamp(level, 0.0, 1.0);
            }
        }
    }
    let swell = 1.0 + pulse * loud;
    let line_strength = clamp(value(v, CN_LINE_STRENGTH, 70.0), 0.0, 400.0) / 100.0 * swell;
    let dot_strength = clamp(value(v, CN_DOT_STRENGTH, 100.0), 0.0, 400.0) / 100.0 * swell;
    if line_strength <= 0.0 && dot_strength <= 0.0 && blend != CN_ALONE {
        return 0;
    }
    let at = |index: usize, fallback: f32| f64::from(value(v, index, fallback));
    let count = clamp(whole(v, CN_COUNT, 150), 2, 2000);
    let on_shape = clamp(whole(v, CN_PLACE, 0), 0, 1) == 1;
    let (box_x, box_y) = (f64::from(area.x), f64::from(area.y));
    let (box_w, box_h) = (f64::from(area.w), f64::from(area.h));
    let depth = clamp(at(CN_DEPTH, 60.0), 0.0, 300.0) / 100.0 * box_w;
    let drift = clamp(at(CN_DRIFT, 25.0), 0.0, 1000.0) * scale;
    let turn = clamp(at(CN_TURN, 8.0), -360.0, 360.0) * PI / 180.0;
    let tilt = clamp(at(CN_TILT, 15.0), -90.0, 90.0) * PI / 180.0;
    let perspective = clamp(at(CN_PERSPECTIVE, 50.0), 0.0, 100.0) / 100.0;
    let link = clamp(at(CN_LINK, 160.0), 0.0, 2000.0) * scale;
    let line_half = (clamp(at(CN_LINE_WIDTH, 1.2), 0.0, 20.0) * scale * 0.5) as f32;
    let dot_half = (clamp(at(CN_DOT_SIZE, 4.0), 0.0, 60.0) * scale * 0.5) as f32;
    let near_colour = colour_at(v, CN_COLOUR, Colour { r: 0.55, g: 0.85, b: 1.0, a: 1.0 });
    let far_colour = colour_at(v, CN_FAR_COLOUR, Colour { r: 0.55, g: 0.35, b: 1.0, a: 1.0 });
    let seed = max(0, whole(v, CN_SEED, 1)) as u32;
    let (cx, cy) = (box_x + 0.5 * box_w, box_y + 0.5 * box_h);
    // The points' homes: anywhere in the box, or where the layer is solid.
    let rows = Pixels::new(pixels, stride);
    let alpha_at = |x: f64, y: f64| -> f32 {
        let (px, py) = (trunc_f64_i32(x.floor()), trunc_f64_i32(y.floor()));
        if px < 0 || py < 0 || px >= width || py >= height {
            return 0.0;
        }
        // SAFETY: a pixel of the picture, read before anything is written.
        unsafe { *rows.row_ptr(py).add(px as usize * 4 + 3) }
    };
    let homes: Vec<[f64; 3]> = (0..count)
        .map(|i| {
            let z = (f64::from(hashed(i, 3, seed, 2)) - 0.5) * depth;
            let mut x = box_x + f64::from(hashed(i, 1, seed, 0)) * box_w;
            let mut y = box_y + f64::from(hashed(i, 2, seed, 1)) * box_h;
            if on_shape {
                let mut best = -1.0f32;
                let (mut bx, mut by) = (x, y);
                for t in 0..64 {
                    let tx = box_x + f64::from(hashed(i, 10 + 2 * t, seed, 3)) * box_w;
                    let ty = box_y + f64::from(hashed(i, 11 + 2 * t, seed, 3)) * box_h;
                    let a = alpha_at(tx, ty);
                    if a > best {
                        best = a;
                        bx = tx;
                        by = ty;
                    }
                    if a >= 0.5 {
                        break;
                    }
                }
                if best > 0.0 {
                    x = bx;
                    y = by;
                }
            }
            [x, y, z]
        })
        .collect();
    // Where each point is now: swayed round its home, the cloud turned and
    // tilted about the box's middle, then seen in perspective.
    let turned = turn * seconds;
    let (ct, st) = (turned.cos(), turned.sin());
    let (cl, sl) = (tilt.cos(), tilt.sin());
    let focal = if perspective > 0.0 { box_w * (0.4 + 2.6 * (1.0 - perspective)) } else { 0.0 };
    let farthest = 0.5 * max(max(box_w, box_h), depth);
    let stars: Vec<Star> = (0..count)
        .map(|i| {
            let [mut x, mut y, mut z] = homes[i as usize];
            if drift > 0.0 {
                for k in 0..3 {
                    let rate = 0.6 + 0.9 * f64::from(hashed(i, 20 + k, seed, 4));
                    let phase = 2.0 * PI * f64::from(hashed(i, 30 + k, seed, 5));
                    let sway = drift / rate * (rate * seconds + phase).sin();
                    match k {
                        0 => x += sway,
                        1 => y += sway,
                        _ => z += sway,
                    }
                }
            }
            let (rx, ry) = (x - cx, y - cy);
            let (x1, z1) = (rx * ct + z * st, -rx * st + z * ct);
            let (y2, z2) = (ry * cl - z1 * sl, ry * sl + z1 * cl);
            let mut s = 1.0f64;
            let mut shown = true;
            if focal > 0.0 {
                let d = focal + z2;
                shown = d > 0.05 * focal;
                s = if shown { focal / d } else { 0.0 };
            }
            let t = clamp(0.5 + 0.5 * z2 / max(farthest, 1.0), 0.0, 1.0) as f32;
            let mut c = [
                near_colour.r + t * (far_colour.r - near_colour.r),
                near_colour.g + t * (far_colour.g - near_colour.g),
                near_colour.b + t * (far_colour.b - near_colour.b),
            ];
            let a = near_colour.a + t * (far_colour.a - near_colour.a);
            for c in &mut c {
                *c *= a;
            }
            Star { x: x1, y: y2, z: z2, sx: cx + x1 * s, sy: cy + y2 * s, s, c, shown }
        })
        .collect();
    // The marks: a line for every two points near enough, then a dot for every
    // point. Past 60000 lines the faintest are left out.
    let mut marks: Vec<Mark> = Vec::new();
    let mut add_mark = |ax: f32, ay: f32, bx: f32, by: f32, half: f32, ca: [f32; 3], cb: [f32; 3]| {
        let pad = max(half, 0.5) + 1.0;
        let x0 = max(0, trunc_i32((min(ax, bx) - pad).floor()));
        let y0 = max(0, trunc_i32((min(ay, by) - pad).floor()));
        let x1 = min(width - 1, trunc_i32((max(ax, bx) + pad).ceil()));
        let y1 = min(height - 1, trunc_i32((max(ay, by) + pad).ceil()));
        if x0 <= x1 && y0 <= y1 {
            marks.push(Mark { ax, ay, bx, by, half, ca, cb, x0, y0, x1, y1 });
        }
    };
    if line_strength > 0.0 && line_half > 0.0 && link > 0.0 {
        let mut links: Vec<(f32, i32, i32)> = Vec::new();
        let link2 = link * link;
        for i in 0..count {
            let a = &stars[i as usize];
            if !a.shown {
                continue;
            }
            for j in i + 1..count {
                let b = &stars[j as usize];
                if !b.shown {
                    continue;
                }
                let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2 >= link2 {
                    continue;
                }
                let fade = 1.0 - d2.sqrt() / link;
                links.push(((fade * fade) as f32, i, j));
            }
        }
        if links.len() > MOST_LINKS {
            links.sort_by(|l, r| r.0.partial_cmp(&l.0).unwrap_or(std::cmp::Ordering::Equal));
            links.truncate(MOST_LINKS);
        }
        for &(strength, i, j) in &links {
            let (a, b) = (&stars[i as usize], &stars[j as usize]);
            let k = strength * line_strength;
            let ca = [a.c[0] * k, a.c[1] * k, a.c[2] * k];
            let cb = [b.c[0] * k, b.c[1] * k, b.c[2] * k];
            let half = (f64::from(line_half) * 0.5 * (a.s + b.s)) as f32;
            add_mark(a.sx as f32, a.sy as f32, b.sx as f32, b.sy as f32, half, ca, cb);
        }
    }
    if dot_strength > 0.0 && dot_half > 0.0 {
        for s in &stars {
            if !s.shown {
                continue;
            }
            let c = [s.c[0] * dot_strength, s.c[1] * dot_strength, s.c[2] * dot_strength];
            let half = (f64::from(dot_half) * s.s) as f32;
            add_mark(s.sx as f32, s.sy as f32, s.sx as f32, s.sy as f32, half, c, c);
        }
    }
    // Each mark listed on the tiles it can touch.
    let tiles_across = (width + CN_TILE - 1) / CN_TILE;
    let tiles_down = (height + CN_TILE - 1) / CN_TILE;
    let mut tiles: Vec<Vec<u32>> = vec![Vec::new(); tiles_across as usize * tiles_down as usize];
    for (k, m) in marks.iter().enumerate() {
        let (dx, dy) = (m.bx - m.ax, m.by - m.ay);
        let length = (dx * dx + dy * dy).sqrt();
        let reach_of = m.half + 1.5 + 0.7072 * CN_TILE as f32;
        for ty in m.y0 / CN_TILE..=m.y1 / CN_TILE {
            for tx in m.x0 / CN_TILE..=m.x1 / CN_TILE {
                if length > CN_TILE as f32 {
                    let mx = (tx as f32 + 0.5) * CN_TILE as f32;
                    let my = (ty as f32 + 0.5) * CN_TILE as f32;
                    if ((mx - m.ax) * dy - (my - m.ay) * dx).abs() > reach_of * length {
                        continue;
                    }
                }
                tiles[ty as usize * tiles_across as usize + tx as usize].push(k as u32);
            }
        }
    }
    for_rows(&context, tiles_across * tiles_down, #[inline(always)] |from_tile, to_tile| {
        let tile = CN_TILE as usize;
        let mut light = vec![0.0f32; tile * tile * 3];
        for t in from_tile..to_tile {
            let (tx, ty) = (t % tiles_across, t / tiles_across);
            let (x0, y0) = (tx * CN_TILE, ty * CN_TILE);
            let (x1, y1) = (min(width, x0 + CN_TILE), min(height, y0 + CN_TILE));
            let list = &tiles[t as usize];
            if list.is_empty() && blend != CN_ALONE {
                continue;
            }
            light.fill(0.0);
            for &k in list {
                let m = &marks[k as usize];
                let (mx0, mx1) = (max(x0, m.x0), min(x1 - 1, m.x1));
                let (my0, my1) = (max(y0, m.y0), min(y1 - 1, m.y1));
                for y in my0..=my1 {
                    for x in mx0..=mx1 {
                        let (cover, along) = cover_of(m, x as f32 + 0.5, y as f32 + 0.5);
                        if cover <= 0.0 {
                            continue;
                        }
                        let l = &mut light[((y - y0) as usize * tile + (x - x0) as usize) * 3..][..3];
                        for c in 0..3 {
                            l[c] += cover * (m.ca[c] + along * (m.cb[c] - m.ca[c]));
                        }
                    }
                }
            }
            let run = (x1 - x0) as usize;
            for y in y0..y1 {
                // SAFETY: this tile's pixels of row y, this worker's alone.
                let o = unsafe { std::slice::from_raw_parts_mut(rows.row_ptr(y).add(x0 as usize * 4), run * 4) };
                let l = &light[(y - y0) as usize * tile * 3..][..run * 3];
                for (o, l) in o.chunks_exact_mut(4).zip(l.chunks_exact(3)) {
                    if blend != CN_ALONE && l[0] <= 0.0 && l[1] <= 0.0 && l[2] <= 0.0 {
                        continue;
                    }
                    let shine = [min(l[0], 1.0), min(l[1], 1.0), min(l[2], 1.0)];
                    let shine_alpha = max_list(&[shine[0], shine[1], shine[2]]);
                    // Premultiplied throughout, so the light shows over clear parts too.
                    if blend == CN_ADD {
                        for c in 0..3 {
                            o[c] = min(1.0, o[c] + l[c]);
                        }
                        o[3] = min(1.0, max_list(&[o[3], o[0], o[1], o[2]]));
                    } else if blend == CN_SCREEN {
                        for c in 0..3 {
                            o[c] = o[c] + shine[c] - o[c] * shine[c];
                        }
                        o[3] = o[3] + shine_alpha - o[3] * shine_alpha;
                    } else if blend == CN_BEHIND {
                        let under = 1.0 - o[3];
                        for c in 0..3 {
                            o[c] += shine[c] * under;
                        }
                        o[3] += shine_alpha * under;
                    } else {
                        o[0] = shine[0];
                        o[1] = shine[1];
                        o[2] = shine[2];
                        o[3] = shine_alpha;
                    }
                }
            }
        }
    });
    0
}

pub(crate) static CONSTELLATION_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    number(c"count", c"Points", 2.0, 2000.0, 150.0, 1.0, None, None),
    choice(c"place", c"Place", c"In the Box\nOn the Shape", 2, 0),
    number(c"depth", c"Depth", 0.0, 300.0, 60.0, 1.0, Some(c" %"), None),
    number(c"drift", c"Drift", 0.0, 1000.0, 25.0, 1.0, Some(c" px/s"), None),
    number(c"turn", c"Turn", -360.0, 360.0, 8.0, 0.5, Some(c"°/s"), None),
    number(c"tilt", c"Tilt", -90.0, 90.0, 15.0, 1.0, Some(c"°"), None),
    number(c"perspective", c"Perspective", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"link", c"Link Distance", 0.0, 2000.0, 160.0, 1.0, Some(c" px"), None),
    number(c"lineWidth", c"Line Width", 0.0, 20.0, 1.2, 0.1, Some(c" px"), None),
    number(c"lineStrength", c"Line Strength", 0.0, 400.0, 70.0, 1.0, Some(c" %"), None),
    number(c"dotSize", c"Dot Size", 0.0, 60.0, 4.0, 0.1, Some(c" px"), None),
    number(c"dotStrength", c"Dot Strength", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    color(c"color", c"Color", 0.55, 0.85, 1.0, 1.0),
    color(c"farColor", c"Far Color", 0.55, 0.35, 1.0, 1.0),
    number(c"pulse", c"Pulse with Sound", 0.0, 400.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"blend", c"Blend", c"Add\nScreen\nBehind\nAlone", 4, 0),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
]);
pub(crate) static CONSTELLATION_HELP: Shared<[*const c_char; 17]> = Shared([
    c"How many points float in the cloud".as_ptr(),
    c"Where the points gather: anywhere in the layer's box, or on the layer's own picture where it is solid".as_ptr(),
    c"How deep the cloud is, against the box's width: 0 lays every point in one plane".as_ptr(),
    c"How far each point wanders, in layer pixels a second: it sways round its own place, never leaving for good".as_ptr(),
    c"How fast the cloud turns about the upright through the box's middle, in degrees a second".as_ptr(),
    c"How far the cloud leans toward the viewer or away, in degrees".as_ptr(),
    c"How much nearer points are drawn larger and farther ones smaller: 0 draws them all one size".as_ptr(),
    c"How near two points must be, in the cloud's own space, to be joined by a line; the line fades out as they draw apart".as_ptr(),
    c"How wide the lines are, in layer pixels, for points at the box's own depth".as_ptr(),
    c"How bright the lines are: a line is brightest between two points close together".as_ptr(),
    c"How wide each point's dot is, in layer pixels, at the box's own depth".as_ptr(),
    c"How bright the dots are".as_ptr(),
    c"The colour of the nearest points and their lines".as_ptr(),
    c"The colour the farthest points take, and lines toward them".as_ptr(),
    c"How much the Main's sound swells the lines and the dots: louder, brighter".as_ptr(),
    c"Laid over the layer's picture, as light added or screened; under it; or alone, the layer's own picture gone".as_ptr(),
    c"Another cloud: the points in other places, swaying in other ways".as_ptr(),
]);
