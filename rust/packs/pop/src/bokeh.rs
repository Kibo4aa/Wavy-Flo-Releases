// ---- Bokeh Lights --------------------------------------------------------------------
// Soft, out-of-focus lights drifting over the layer at three depths. Each depth
// is a grid of cells, one light to a cell, that rides along with the drift and
// wraps round a field a little larger than the box.
use super::*;
use wavy_sdk::{angle, max_list, WFX_CONTROL_DIMMED};

const BK_SIZE: usize = 1;
const BK_VARIATION: usize = 2;
const BK_SHAPE: usize = 3;
const BK_ROTATION: usize = 4;
const BK_SOFTNESS: usize = 5;
const BK_RIM: usize = 6;
const BK_CAT_EYE: usize = 7;
const BK_COLOUR: usize = 8;
const BK_COLOUR2: usize = BK_COLOUR + 4;
const BK_BRIGHTNESS: usize = BK_COLOUR2 + 4;
const BK_TWINKLE: usize = BK_BRIGHTNESS + 1;
const BK_DIRECTION: usize = BK_BRIGHTNESS + 2;
const BK_SPEED: usize = BK_BRIGHTNESS + 3;
const BK_DEPTH: usize = BK_BRIGHTNESS + 4;
const BK_SWAY: usize = BK_BRIGHTNESS + 5;
const BK_BLEND: usize = BK_BRIGHTNESS + 6;
const BK_SEED: usize = BK_BRIGHTNESS + 7;
const BK_CIRCLE: i32 = 0;
const BK_HEXAGON: i32 = 1;
const BK_OCTAGON: i32 = 2;
const BK_HEART: i32 = 3;
const BK_ADD: i32 = 0;
const BK_SCREEN: i32 = 1;
const BK_BEHIND: i32 = 2;
const BK_ALONE: i32 = 3;
const BOKEH_DEPTHS: usize = 3;

/// An angle in turns, taken round to one turn first, as the card's is.
fn bokeh_turn(turns: f32) -> f32 {
    TAU * (turns - turns.floor())
}
/// A heart's signed distance in pixels from a light's middle (y down),
/// negative inside, for a light whose farthest point lies r away.
fn bokeh_heart(qx: f32, qy: f32, r: f32) -> f32 {
    let s = 0.65588 / r;
    let (x, y) = (qx.abs() * s, 0.58 - qy * s);
    let d = if y + x > 1.0 {
        ((x - 0.25) * (x - 0.25) + (y - 0.75) * (y - 0.75)).sqrt() - 0.35355339
    } else {
        let ay = y - 1.0;
        let m = 0.5 * max(x + y, 0.0);
        let (bx, by) = (x - m, y - m);
        min(x * x + ay * ay, bx * bx + by * by).sqrt() * (i32::from(x > y) - i32::from(x < y)) as f32
    };
    d / s
}
/// A five-pointed star's, a point up and its inner corners at half r.
fn bokeh_star(qx: f32, qy: f32, r: f32) -> f32 {
    let (mut x, mut y) = (qx.abs(), -qy);
    let mut t = 2.0 * max(0.809016994 * x - 0.587785252 * y, 0.0);
    x -= t * 0.809016994;
    y += t * 0.587785252;
    t = 2.0 * max(-0.809016994 * x - 0.587785252 * y, 0.0);
    x += t * 0.809016994;
    y += t * 0.587785252;
    x = x.abs();
    y -= r;
    let h = clamp(
        (x * 0.293892626 - y * 0.595491503) / (0.293892626 * 0.293892626 + 0.595491503 * 0.595491503),
        0.0,
        r,
    );
    let (ex, ey) = (x - 0.293892626 * h, y + 0.595491503 * h);
    let side = y * 0.293892626 + x * 0.595491503;
    (ex * ex + ey * ey).sqrt() * (i32::from(side > 0.0) - i32::from(side < 0.0)) as f32
}
pub(crate) unsafe extern "C" fn bokeh_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(clamp(whole(v, BK_BLEND, BK_ADD), 0, 3) != BK_ALONE && clamp(divided(v, BK_BRIGHTNESS, 70.0, 100.0), 0.0, 4.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn bokeh_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        clamp(value(v, BK_SPEED, 20.0), -2000.0, 2000.0) != 0.0
            || clamp(value(v, BK_TWINKLE, 0.3), -20.0, 20.0) != 0.0
            || clamp(value(v, BK_SWAY, 12.0), 0.0, 1000.0) > 0.0,
    )
}
pub(crate) unsafe extern "C" fn bokeh_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // The controls by their place in the panel, where a colour is one.
    let dimmed = match parameter {
        4 => clamp(whole(v, BK_SHAPE, BK_CIRCLE), 0, 4) == BK_CIRCLE,
        12 | 14 => clamp(value(v, BK_SPEED, 20.0), -2000.0, 2000.0) == 0.0,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
#[derive(Clone, Copy, Default)]
struct Light {
    x: f32,
    y: f32,
    r: f32,
    w: f32,
    bound: f32,
    level: f32,
    cr: f32,
    cg: f32,
    cb: f32,
}
#[derive(Default)]
struct Depth {
    across: i32,
    down: i32,
    cell_w: f32,
    cell_h: f32,
    off_x: f32,
    off_y: f32,
    reach: f32,
    lights: Vec<Light>,
}
pub(crate) unsafe extern "C" fn bokeh_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let blend = clamp(whole(v, BK_BLEND, BK_ADD), 0, 3);
    let brightness = clamp(divided(v, BK_BRIGHTNESS, 70.0, 100.0), 0.0, 4.0);
    if brightness <= 0.0 && blend != BK_ALONE {
        return 0;
    }
    let area = box_of(&context, width, height);
    if area.w < 1.0 || area.h < 1.0 {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let count = clamp(whole(v, 0, 30), 1, 1000);
    let size = clamp(value(v, BK_SIZE, 90.0), 1.0, 4000.0) * scale;
    let variation = clamp(divided(v, BK_VARIATION, 60.0, 100.0), 0.0, 1.0);
    let shape = clamp(whole(v, BK_SHAPE, BK_CIRCLE), 0, 4);
    let rotation = bokeh_turn(value(v, BK_ROTATION, 0.0) / 360.0);
    let (cs, sn) = (rotation.cos(), rotation.sin());
    let softness = clamp(divided(v, BK_SOFTNESS, 15.0, 100.0), 0.0, 1.0);
    let rim = clamp(divided(v, BK_RIM, 35.0, 100.0), 0.0, 1.0);
    let cat_eye = clamp(divided(v, BK_CAT_EYE, 0.0, 100.0), 0.0, 1.0);
    let a = colour_at(v, BK_COLOUR, Colour { r: 1.0, g: 0.86, b: 0.55, a: 1.0 });
    let b = colour_at(v, BK_COLOUR2, Colour { r: 1.0, g: 0.55, b: 0.8, a: 1.0 });
    let twinkle = clamp(value(v, BK_TWINKLE, 0.3), -20.0, 20.0);
    let direction = bokeh_turn(value(v, BK_DIRECTION, 0.0) / 360.0);
    let (dir_x, dir_y) = (direction.sin(), -direction.cos());
    let speed = clamp(value(v, BK_SPEED, 20.0), -2000.0, 2000.0) * scale;
    let depth = clamp(divided(v, BK_DEPTH, 60.0, 100.0), 0.0, 1.0);
    let sway = clamp(value(v, BK_SWAY, 12.0), 0.0, 1000.0) * scale;
    let seed = max(0, whole(v, BK_SEED, 1)) as u32;
    let seconds = context.seconds as f32;
    // The field the lights wrap round: the box and room for the biggest light
    // to leave it whole on every side.
    let margin = 0.6 * size;
    let (field_w, field_h) = (area.w + 2.0 * margin, area.h + 2.0 * margin);
    let (mid_x, mid_y) = (area.x + 0.5 * area.w, area.y + 0.5 * area.h);
    let half_diagonal = 0.5 * (area.w * area.w + area.h * area.h).sqrt();
    let sides: usize = if shape == BK_HEXAGON { 6 } else { 8 };
    let apothem = (3.14159265f32 / sides as f32).cos();
    let mut normals = [[0.0f32; 2]; 8];
    if shape == BK_HEXAGON || shape == BK_OCTAGON {
        for (m, normal) in normals.iter_mut().enumerate() {
            let angle = -1.57079633 + (2.0 * m as f32 + 1.0) * 3.14159265 / sides as f32;
            normal[0] = angle.cos();
            normal[1] = angle.sin();
        }
    }
    // Every light worked out once, before the rows.
    let mut depths: [Depth; BOKEH_DEPTHS] = Default::default();
    for (k, d) in depths.iter_mut().enumerate() {
        let lights = (count + k as i32) / BOKEH_DEPTHS as i32;
        if lights < 1 {
            continue;
        }
        let far = (2 - k as i32) as f32;
        d.across = max(1, trunc_i32(((lights as f32 * field_w / field_h).sqrt() + 0.5).floor()));
        d.down = max(1, trunc_i32((lights as f32 / d.across as f32 + 0.5).floor()));
        d.cell_w = field_w / d.across as f32;
        d.cell_h = field_h / d.down as f32;
        let drift = speed * (1.0 - depth * far / 3.0);
        let (mut off_x, mut off_y) = (drift * seconds * dir_x, drift * seconds * dir_y);
        off_x -= field_w * (off_x / field_w).floor();
        off_y -= field_h * (off_y / field_h).floor();
        d.off_x = off_x;
        d.off_y = off_y;
        let biggest = max(0.5, 0.5 * size * (1.0 - variation * far / 3.0));
        d.reach = biggest * (1.0 + 0.6 * cat_eye) + 0.6 * max(1.0, softness * biggest) + 1.0 + sway;
        d.lights = vec![Light::default(); (d.across as usize).saturating_mul(d.down as usize)];
        let base = k as u32 * 16;
        for j in 0..d.down {
            for i in 0..d.across {
                let r = max(0.5, 0.5 * size * (1.0 - variation * (far + hashed(i, j, seed, base + 3)) / 3.0));
                let w = max(1.0, softness * r);
                let mut x = (i as f32 + 0.05 + 0.9 * hashed(i, j, seed, base + 1)) * d.cell_w;
                let mut y = (j as f32 + 0.05 + 0.9 * hashed(i, j, seed, base + 2)) * d.cell_h;
                if sway > 0.0 {
                    x += sway
                        * bokeh_turn(seconds * (0.08 + 0.12 * hashed(i, j, seed, base + 8)) + hashed(i, j, seed, base + 9)).sin();
                    y += sway
                        * bokeh_turn(seconds * (0.08 + 0.12 * hashed(i, j, seed, base + 10)) + hashed(i, j, seed, base + 11)).sin();
                }
                let mut level = (0.55 + 0.45 * hashed(i, j, seed, base + 5)) * brightness;
                if twinkle != 0.0 {
                    level *= 0.55
                        + 0.45
                            * bokeh_turn(seconds * twinkle * (0.6 + 0.8 * hashed(i, j, seed, base + 7)) + hashed(i, j, seed, base + 6))
                                .cos();
                }
                let t = hashed(i, j, seed, base + 4);
                d.lights[j as usize * d.across as usize + i as usize] = Light {
                    x,
                    y,
                    r,
                    w,
                    bound: r * (1.0 + 0.6 * cat_eye) + 0.6 * w + 1.0,
                    level,
                    cr: a.r * a.a * (1.0 - t) + b.r * b.a * t,
                    cg: a.g * a.a * (1.0 - t) + b.g * b.a * t,
                    cb: a.b * a.a * (1.0 - t) + b.b * b.a * t,
                };
            }
        }
    }
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let py = (place.y + y) as f32 + 0.5;
        // Each depth's place in its field for this row, and the rows of cells near it.
        let mut fy = [0.0f32; BOKEH_DEPTHS];
        let (mut cj0, mut cj1) = ([0i32; BOKEH_DEPTHS], [0i32; BOKEH_DEPTHS]);
        for (k, d) in depths.iter().enumerate() {
            if d.across < 1 {
                continue;
            }
            let mut f = py - area.y + margin - d.off_y;
            f -= field_h * (f / field_h).floor();
            fy[k] = f;
            cj0[k] = trunc_i32(((f - d.reach) / d.cell_h).floor());
            cj1[k] = trunc_i32(((f + d.reach) / d.cell_h).floor());
        }
        for (x, o) in p.chunks_exact_mut(4).enumerate() {
            let px = (place.x + x as i32) as f32 + 0.5;
            let mut acc = [0.0f32; 3];
            for (k, d) in depths.iter().enumerate() {
                if d.across < 1 {
                    continue;
                }
                let mut fx = px - area.x + margin - d.off_x;
                fx -= field_w * (fx / field_w).floor();
                let ci0 = trunc_i32(((fx - d.reach) / d.cell_w).floor());
                let ci1 = trunc_i32(((fx + d.reach) / d.cell_w).floor());
                for cj in cj0[k]..=cj1[k] {
                    // The cell's light, in whichever copy of the field lies here.
                    let wraps_y = (cj as f32 / d.down as f32).floor();
                    let j = cj.wrapping_sub(d.down.wrapping_mul(trunc_i32(wraps_y)));
                    let shift_y = wraps_y * field_h;
                    for ci in ci0..=ci1 {
                        let wraps_x = (ci as f32 / d.across as f32).floor();
                        let i = ci.wrapping_sub(d.across.wrapping_mul(trunc_i32(wraps_x)));
                        let at = j as isize * d.across as isize + i as isize;
                        let Some(l) = usize::try_from(at).ok().and_then(|at| d.lights.get(at)) else { continue };
                        let qx = fx - (l.x + wraps_x * field_w);
                        let qy = fy[k] - (l.y + shift_y);
                        if qx.abs() > l.bound || qy.abs() > l.bound {
                            continue;
                        }
                        // Cat's Eye: toward the box's edges the lens's opening is
                        // clipped by a circle set off outward.
                        let (mut ex, mut ey) = (0.0f32, 0.0f32);
                        if cat_eye > 0.0 {
                            let (mx, my) = ((px - qx) - mid_x, (py - qy) - mid_y);
                            let reach_out = cat_eye * 1.2 * l.r / max(half_diagonal, (mx * mx + my * my).sqrt());
                            ex = mx * reach_out;
                            ey = my * reach_out;
                        }
                        let (sx, sy) = (qx - 0.5 * ex, qy - 0.5 * ey);
                        let (rx, ry) = (sx * cs + sy * sn, -sx * sn + sy * cs);
                        let dist = if shape == BK_CIRCLE {
                            (rx * rx + ry * ry).sqrt() - l.r
                        } else if shape == BK_HEXAGON || shape == BK_OCTAGON {
                            let mut most = -1e30f32;
                            for normal in &normals[..sides] {
                                most = max(most, rx * normal[0] + ry * normal[1]);
                            }
                            most - l.r * apothem
                        } else if shape == BK_HEART {
                            bokeh_heart(rx, ry, l.r)
                        } else {
                            bokeh_star(rx, ry, l.r)
                        };
                        let mut cover = smooth01(0.5 - dist / l.w);
                        if cover <= 0.0 {
                            continue;
                        }
                        if cat_eye > 0.0 {
                            let (cx, cy) = (qx + 0.5 * ex, qy + 0.5 * ey);
                            cover *= smooth01(0.5 - ((cx * cx + cy * cy).sqrt() - (l.r + 1.1 * l.w)) / l.w);
                        }
                        // Brighter at the rim than in the middle, as a real one is.
                        let body = 1.0 - 0.7 * rim * smooth01(-dist / (0.2 * l.r + 0.5 * l.w));
                        let amount = l.level * cover * body;
                        acc[0] += l.cr * amount;
                        acc[1] += l.cg * amount;
                        acc[2] += l.cb * amount;
                    }
                }
            }
            if blend != BK_ALONE && acc[0] <= 0.0 && acc[1] <= 0.0 && acc[2] <= 0.0 {
                continue;
            }
            let light = [min(acc[0], 1.0), min(acc[1], 1.0), min(acc[2], 1.0)];
            let light_alpha = max_list(&[light[0], light[1], light[2]]);
            // Premultiplied throughout, so the lights show over clear parts too.
            if blend == BK_ADD {
                for c in 0..3 {
                    o[c] = min(1.0, o[c] + acc[c]);
                }
                o[3] = min(1.0, max_list(&[o[3], o[0], o[1], o[2]]));
            } else if blend == BK_SCREEN {
                for c in 0..3 {
                    o[c] = o[c] + light[c] - o[c] * light[c];
                }
                o[3] = o[3] + light_alpha - o[3] * light_alpha;
            } else if blend == BK_BEHIND {
                let under = 1.0 - o[3];
                for c in 0..3 {
                    o[c] += light[c] * under;
                }
                o[3] += light_alpha * under;
            } else {
                o[0] = light[0];
                o[1] = light[1];
                o[2] = light[2];
                o[3] = light_alpha;
            }
        }
    });
    0
}

pub(crate) static BOKEH_PARAMETERS: Shared<[Parameter; 18]> = Shared([
    number(c"count", c"Count", 1.0, 1000.0, 30.0, 1.0, None, None),
    number(c"size", c"Size", 1.0, 4000.0, 90.0, 0.5, Some(c" px"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    choice(c"shape", c"Shape", c"Circle\nHexagon\nOctagon\nHeart\nStar", 5, 0),
    angle(c"rotation", c"Rotation", 0.0, None),
    number(c"softness", c"Softness", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    number(c"rim", c"Bright Rim", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"catEye", c"Cat's Eye", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 0.86, 0.55, 1.0),
    color(c"color2", c"Second Colour", 1.0, 0.55, 0.8, 1.0),
    number(c"brightness", c"Brightness", 0.0, 400.0, 70.0, 1.0, Some(c" %"), None),
    number(c"twinkle", c"Twinkle", -20.0, 20.0, 0.3, 0.05, Some(c" /s"), None),
    angle(c"direction", c"Drift Direction", 0.0, None),
    number(c"speed", c"Drift Speed", -2000.0, 2000.0, 20.0, 0.5, Some(c" px/s"), None),
    number(c"depth", c"Depth", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"sway", c"Sway", 0.0, 1000.0, 12.0, 0.5, Some(c" px"), None),
    choice(c"blend", c"Blend", c"Add\nScreen\nBehind\nAlone", 4, 0),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);
pub(crate) static BOKEH_HELP: Shared<[*const c_char; 18]> = Shared([
    c"About how many lights there are, spread over three depths".as_ptr(),
    c"How wide the biggest lights are, in layer pixels".as_ptr(),
    c"How much smaller the far lights are than the near ones".as_ptr(),
    c"The shape of the lens's opening, which every light takes".as_ptr(),
    c"How the shapes are turned".as_ptr(),
    c"How soft the lights' edges are: 0 is a crisp edge".as_ptr(),
    c"How much brighter a light's edge is than its middle, as real out-of-focus lights are".as_ptr(),
    c"How much the lights toward the box's edges are squeezed into a cat's-eye shape, as a wide-open lens does".as_ptr(),
    c"The colour of some lights".as_ptr(),
    c"The colour of the others: each light is somewhere between the two".as_ptr(),
    c"How bright the lights are".as_ptr(),
    c"How many times a second each light swells and dims (0 holds them steady)".as_ptr(),
    c"Which way the lights drift: 0 up, 90 to the right".as_ptr(),
    c"How fast the near lights drift, in layer pixels a second".as_ptr(),
    c"How much slower the far lights drift than the near ones".as_ptr(),
    c"How far each light wanders about its path".as_ptr(),
    c"How the lights meet the layer: added to it, screened over it, behind it, or alone without it".as_ptr(),
    c"Another scatter of lights".as_ptr(),
]);
pub(crate) const BOKEH_SHADER: &str = concat!(
    pop_glsl!(),
    "float bkHeart(vec2 q,float r){float s=.65588/r;float x=abs(q.x)*s,y=.58-q.y*s;float d;",
    "if(y+x>1.)d=sqrt((x-.25)*(x-.25)+(y-.75)*(y-.75))-.35355339;",
    "else{float ay=y-1.,m=.5*max(x+y,0.);float bx=x-m,by=y-m;d=sqrt(min(x*x+ay*ay,bx*bx+by*by))*sign(x-y);}",
    "return d/s;}",
    "float bkStar(vec2 q,float r){float x=abs(q.x),y=-q.y;float t=2.*max(.809016994*x-.587785252*y,0.);",
    "x-=t*.809016994;y+=t*.587785252;t=2.*max(-.809016994*x-.587785252*y,0.);x+=t*.809016994;y+=t*.587785252;",
    "x=abs(x);y-=r;float h=clamp((x*.293892626-y*.595491503)/(.293892626*.293892626+.595491503*.595491503),0.,r);",
    "float ex=x-.293892626*h,ey=y+.595491503*h;return sqrt(ex*ex+ey*ey)*sign(y*.293892626+x*.595491503);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "int blend=clamp(popWhole(values[22]),0,3);float bright=clamp(values[16]/100.,0.,4.);",
    "if(bright<=0.&&blend!=3)return v;",
    "vec4 box=popBox(s);if(box.z<1.||box.w<1.)return v;",
    "float scale=wavyScale>0.?wavyScale:1.;int count=clamp(popWhole(values[0]),1,1000);",
    "float size=clamp(values[1],1.,4000.)*scale;float variation=clamp(values[2]/100.,0.,1.);",
    "int shape=clamp(popWhole(values[3]),0,4);float rot=popTurn(values[4]/360.);float cs=cos(rot),sn=sin(rot);",
    "float soft=clamp(values[5]/100.,0.,1.),rim=clamp(values[6]/100.,0.,1.),cat=clamp(values[7]/100.,0.,1.);",
    "vec4 a=clamp(vec4(values[8],values[9],values[10],values[11]),0.,1.);",
    "vec4 b=clamp(vec4(values[12],values[13],values[14],values[15]),0.,1.);",
    "vec3 ca=a.rgb*a.a,cb=b.rgb*b.a;float twinkle=clamp(values[17],-20.,20.);",
    "float dir=popTurn(values[18]/360.);float dx=sin(dir),dy=-cos(dir);",
    "float speed=clamp(values[19],-2000.,2000.)*scale;float depth=clamp(values[20]/100.,0.,1.);",
    "float sway=clamp(values[21],0.,1000.)*scale;uint seed=uint(max(0,popWhole(values[23])));",
    "float margin=.6*size;float fw=box.z+2.*margin,fh=box.w+2.*margin;",
    "vec2 mid=box.xy+.5*box.zw;float hd=.5*sqrt(box.z*box.z+box.w*box.w);",
    "int sides=shape==1?6:8;float apo=cos(3.14159265/float(sides));vec2 nrm[8];",
    "if(shape==1||shape==2)for(int m=0;m<8;++m){",
    "float an=-1.57079633+(2.*float(m)+1.)*3.14159265/float(sides);nrm[m]=vec2(cos(an),sin(an));}",
    "vec3 acc=vec3(0.);",
    "for(int k=0;k<3;++k){int nk=(count+k)/3;if(nk<1)continue;",
    "int across=max(1,int(floor(sqrt(float(nk)*fw/fh)+.5)));int down=max(1,int(floor(float(nk)/float(across)+.5)));",
    "float cw=fw/float(across),ch=fh/float(down);",
    "float drift=speed*(1.-depth*float(2-k)/3.);float ox=drift*wavySeconds*dx,oy=drift*wavySeconds*dy;",
    "ox-=fw*floor(ox/fw);oy-=fh*floor(oy/fh);",
    "float fx=p.x-box.x+margin-ox,fy=p.y-box.y+margin-oy;fx-=fw*floor(fx/fw);fy-=fh*floor(fy/fh);",
    "float biggest=max(.5,.5*size*(1.-variation*float(2-k)/3.));",
    "float reach=biggest*(1.+.6*cat)+.6*max(1.,soft*biggest)+1.+sway;",
    "int cj0=int(floor((fy-reach)/ch)),cj1=int(floor((fy+reach)/ch));",
    "int ci0=int(floor((fx-reach)/cw)),ci1=int(floor((fx+reach)/cw));uint base=uint(k)*16u;",
    "for(int cj=cj0;cj<=cj1;++cj){float wy=floor(float(cj)/float(down));int j=cj-down*int(wy);float shy=wy*fh;",
    "for(int ci=ci0;ci<=ci1;++ci){float wx=floor(float(ci)/float(across));int i=ci-across*int(wx);float shx=wx*fw;",
    "float r=max(.5,.5*size*(1.-variation*(float(2-k)+popHashed(i,j,seed,base+3u))/3.));float w=max(1.,soft*r);",
    "float bound=r*(1.+.6*cat)+.6*w+1.;",
    "float lx=(float(i)+.05+.9*popHashed(i,j,seed,base+1u))*cw,ly=(float(j)+.05+.9*popHashed(i,j,seed,base+2u))*ch;",
    "if(abs(fx-(lx+shx))>bound+sway||abs(fy-(ly+shy))>bound+sway)continue;",
    "if(sway>0.){lx+=sway*sin(popTurn(wavySeconds*(.08+.12*popHashed(i,j,seed,base+8u))+popHashed(i,j,seed,base+9u)));",
    "ly+=sway*sin(popTurn(wavySeconds*(.08+.12*popHashed(i,j,seed,base+10u))+popHashed(i,j,seed,base+11u)));}",
    "float qx=fx-(lx+shx),qy=fy-(ly+shy);if(abs(qx)>bound||abs(qy)>bound)continue;",
    "float ex=0.,ey=0.;",
    "if(cat>0.){float mx=(p.x-qx)-mid.x,my=(p.y-qy)-mid.y;float out1=cat*1.2*r/max(hd,sqrt(mx*mx+my*my));",
    "ex=mx*out1;ey=my*out1;}",
    "float sx=qx-.5*ex,sy=qy-.5*ey;float rx=sx*cs+sy*sn,ry=-sx*sn+sy*cs;float dist;",
    "if(shape==0)dist=sqrt(rx*rx+ry*ry)-r;",
    "else if(shape<3){float most=-1e30;for(int m=0;m<sides;++m)most=max(most,rx*nrm[m].x+ry*nrm[m].y);dist=most-r*apo;}",
    "else if(shape==3)dist=bkHeart(vec2(rx,ry),r);else dist=bkStar(vec2(rx,ry),r);",
    "float cover=popSmooth(.5-dist/w);if(cover<=0.)continue;",
    "if(cat>0.){float cx=qx+.5*ex,cy=qy+.5*ey;cover*=popSmooth(.5-(sqrt(cx*cx+cy*cy)-(r+1.1*w))/w);}",
    "float body=1.-.7*rim*popSmooth(-dist/(.2*r+.5*w));",
    "float level=(.55+.45*popHashed(i,j,seed,base+5u))*bright;",
    "if(twinkle!=0.)level*=.55+.45*cos(popTurn(wavySeconds*twinkle*(.6+.8*popHashed(i,j,seed,base+7u))+",
    "popHashed(i,j,seed,base+6u)));",
    "float t=popHashed(i,j,seed,base+4u);float amount=level*cover*body;",
    "acc+=vec3(ca.r*(1.-t)+cb.r*t,ca.g*(1.-t)+cb.g*t,ca.b*(1.-t)+cb.b*t)*amount;}}}",
    "if(blend!=3&&acc.r<=0.&&acc.g<=0.&&acc.b<=0.)return v.a>0.?v:vec4(0.);",
    "vec4 d=vec4(v.rgb*v.a,v.a);vec3 light=min(acc,vec3(1.));float la=max(max(light.r,light.g),light.b);",
    "if(blend==0){d.rgb=min(vec3(1.),d.rgb+acc);d.a=min(1.,max(max(d.a,d.r),max(d.g,d.b)));}",
    "else if(blend==1){d.rgb=d.rgb+light-d.rgb*light;d.a=d.a+la-d.a*la;}",
    "else if(blend==2){float under=1.-d.a;d.rgb+=light*under;d.a+=la*under;}",
    "else d=vec4(light,la);",
    "return popStraight(d);}",
    "\0"
);
